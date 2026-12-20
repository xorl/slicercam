//! A network camera watching the machine: ONVIF to find cameras and their stream address, RTSP
//! for the picture. The stream is decoded by ffmpeg (run as a separate process, scaled down and
//! sent back as raw RGBA frames), so no video codec is built in here.

use base64::Engine;
use sha1::{Digest, Sha1};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

pub const W: usize = 640;
pub const H: usize = 360;

#[derive(Default)]
struct Shared {
    frame: Option<Vec<u8>>,
    /// Counts frames, so the texture is only re-uploaded when a new one came.
    seq: u64,
    error: Option<String>,
    ended: bool,
}

/// A running RTSP stream.
pub struct Stream {
    child: Child,
    shared: Arc<Mutex<Shared>>,
    seen: u64,
    pub texture: Option<egui::TextureHandle>,
    pub url: String,
}

/// The ffmpeg to run: the configured path, else the one the installer puts next to SlicerCam
/// (in the .app's MacOS folder, or the install folder on Windows), else "ffmpeg" from the PATH.
pub fn ffmpeg_path(configured: &str) -> std::path::PathBuf {
    if !configured.trim().is_empty() {
        return configured.trim().into();
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
        let bundled = dir.join(name);
        if bundled.is_file() {
            return bundled;
        }
    }
    "ffmpeg".into()
}

impl Stream {
    /// Starts ffmpeg on `url`. `ffmpeg` is its path; empty means the copy installed with SlicerCam,
    /// or else the one on the PATH.
    pub fn open(ffmpeg: &str, url: &str) -> Result<Stream, String> {
        let vf = format!("scale={W}:{H}:force_original_aspect_ratio=decrease,pad={W}:{H}:(ow-iw)/2:(oh-ih)/2,fps=12");
        let exe = ffmpeg_path(ffmpeg);
        let mut cmd = Command::new(&exe);
        cmd.args(["-loglevel", "error", "-fflags", "nobuffer", "-flags", "low_delay"]);
        if url.starts_with("rtsp") {
            cmd.args(["-rtsp_transport", "tcp"]);
        }
        cmd.args(["-i", url, "-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "-"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up
        }
        let mut child = cmd.spawn().map_err(|e| format!("Could not start ffmpeg ({}): {e}. Set its path in the camera settings.", exe.display()))?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut out = child.stdout.take().ok_or("ffmpeg gave no output")?;
        let s = shared.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; W * H * 4];
            while out.read_exact(&mut buf).is_ok() {
                if let Ok(mut s) = s.lock() {
                    s.frame = Some(buf.clone());
                    s.seq += 1;
                }
            }
            if let Ok(mut s) = s.lock() {
                s.ended = true;
            }
        });
        if let Some(mut err) = child.stderr.take() {
            let s = shared.clone();
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = err.read_to_string(&mut text);
                if let (Ok(mut s), Some(line)) = (s.lock(), text.lines().rfind(|l| !l.trim().is_empty())) {
                    s.error = Some(line.trim().to_string());
                }
            });
        }
        Ok(Stream { child, shared, seen: 0, texture: None, url: url.into() })
    }

    /// Uploads a new frame if one came; the error once it has stopped.
    pub fn update(&mut self, ctx: &egui::Context) -> Option<String> {
        let s = self.shared.lock().ok()?;
        if s.seq != self.seen
            && let Some(f) = &s.frame
        {
            let img = egui::ColorImage::from_rgba_unmultiplied([W, H], f);
            match &mut self.texture {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("camera", img, egui::TextureOptions::LINEAR)),
            }
            self.seen = s.seq;
        }
        s.ended.then(|| s.error.clone().unwrap_or_else(|| "the stream ended".into()))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The text inside the first `<…:tag …>…</…:tag>`, any namespace prefix.
fn inner<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = xml[from..].find(tag).map(|i| i + from) {
        let before = xml[..i].chars().last();
        let after = xml[i + tag.len()..].chars().next();
        if matches!(before, Some('<' | ':')) && matches!(after, Some('>' | ' ')) && xml[..i].rfind('<').is_some_and(|lt| !xml[lt..i].contains('/')) {
            let open_end = xml[i..].find('>')? + i + 1;
            // the matching close: `</tag>` or `</ns:tag>`
            let mut at = open_end;
            while let Some(j) = xml[at..].find(&format!("{tag}>")).map(|j| j + at) {
                if let Some(lt) = xml[..j].rfind('<')
                    && xml[lt..j].starts_with("</")
                    && !xml[lt + 2..j].contains(['<', '>', ' '])
                {
                    return Some(xml[open_end..lt].trim());
                }
                at = j + tag.len();
            }
            return None;
        }
        from = i + tag.len();
    }
    None
}

/// An attribute's value in the first element that has it.
fn attr<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let i = xml.find(&format!(" {name}=\""))? + name.len() + 3;
    Some(&xml[i..i + xml[i..].find('"')?])
}

/// ONVIF cameras that answer a WS-Discovery probe on the local network within `wait`: their
/// device-service addresses.
pub fn discover(wait: std::time::Duration) -> Result<Vec<String>, String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(std::time::Duration::from_millis(200))).map_err(|e| e.to_string())?;
    let id = nonce_hex();
    let probe = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>uuid:{id}</w:MessageID><w:To e:mustUnderstand="true">urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action e:mustUnderstand="true">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#
    );
    sock.send_to(probe.as_bytes(), "239.255.255.250:3702").map_err(|e| e.to_string())?;
    let end = std::time::Instant::now() + wait;
    let mut found = Vec::new();
    let mut buf = vec![0u8; 65536];
    while std::time::Instant::now() < end {
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]);
            if let Some(x) = inner(&text, "XAddrs") {
                for a in x.split_whitespace().filter(|a| a.starts_with("http://")) {
                    if !found.iter().any(|f| f == a) {
                        found.push(a.to_string());
                    }
                }
            }
        }
    }
    Ok(found)
}

fn nonce_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        out += &format!("{:016x}", h.finish());
    }
    format!("{}-{}-{}-{}-{}", &out[0..8], &out[8..12], &out[12..16], &out[16..20], &out[20..32])
}

/// A WS-UsernameToken header (password digest), as ONVIF cameras ask for.
fn security(user: &str, pass: &str) -> String {
    if user.is_empty() {
        return String::new();
    }
    let nonce: Vec<u8> = nonce_hex().bytes().take(16).collect();
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86400, secs % 86400);
    // days since 1970 to a civil date (Howard Hinnant's algorithm)
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let created = format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60);
    let mut sha = Sha1::new();
    sha.update(&nonce);
    sha.update(created.as_bytes());
    sha.update(pass.as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD;
    let user = user.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"<s:Header><Security s:mustUnderstand="1" xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd"><UsernameToken><Username>{user}</Username><Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{}</Password><Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</Nonce><Created xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">{created}</Created></UsernameToken></Security></s:Header>"#,
        b64.encode(sha.finalize()),
        b64.encode(&nonce)
    )
}

fn soap(url: &str, user: &str, pass: &str, body: &str) -> Result<String, String> {
    let rest = url.strip_prefix("http://").ok_or("only http:// ONVIF addresses are supported")?;
    let (host, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
    let host = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    let env = format!(r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">{}<s:Body>{body}</s:Body></s:Envelope>"#, security(user, pass));
    let bytes = crate::sender::http_as("camera", &host, "POST", &path, "application/soap+xml; charset=utf-8", env.as_bytes())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The RTSP address of a camera's first media profile, asked of its ONVIF device service; the
/// user and password go into the address so ffmpeg can log in too.
pub fn stream_uri(device: &str, user: &str, pass: &str) -> Result<String, String> {
    let caps = soap(device, user, pass, r#"<GetCapabilities xmlns="http://www.onvif.org/ver10/device/wsdl"><Category>Media</Category></GetCapabilities>"#)?;
    let media = inner(&caps, "Media").and_then(|m| inner(m, "XAddr")).unwrap_or(device).to_string();
    let profiles = soap(&media, user, pass, r#"<GetProfiles xmlns="http://www.onvif.org/ver10/media/wsdl"/>"#)?;
    let token = inner(&profiles, "Profiles").and(attr(&profiles, "token")).ok_or("the camera listed no media profiles (wrong user or password?)")?;
    let body = format!(
        r#"<GetStreamUri xmlns="http://www.onvif.org/ver10/media/wsdl"><StreamSetup><Stream xmlns="http://www.onvif.org/ver10/schema">RTP-Unicast</Stream><Transport xmlns="http://www.onvif.org/ver10/schema"><Protocol>RTSP</Protocol></Transport></StreamSetup><ProfileToken>{token}</ProfileToken></GetStreamUri>"#
    );
    let uri = soap(&media, user, pass, &body)?;
    let uri = inner(&uri, "Uri").ok_or("the camera gave no stream address")?.replace("&amp;", "&");
    Ok(with_login(&uri, user, pass))
}

/// `rtsp://host/...` with `user:pass@` put in, encoded.
pub fn with_login(uri: &str, user: &str, pass: &str) -> String {
    if user.is_empty() || uri.contains('@') {
        return uri.to_string();
    }
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    match uri.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://{}:{}@{rest}", enc(user), enc(pass)),
        None => uri.to_string(),
    }
}

/// The address with any password hidden, for showing.
pub fn masked(uri: &str) -> String {
    match (uri.find("://"), uri.find('@')) {
        (Some(s), Some(at)) if at > s => match uri[s + 3..at].split_once(':') {
            Some((u, _)) => format!("{}{u}:•••{}", &uri[..s + 3], &uri[at..]),
            None => uri.to_string(),
        },
        _ => uri.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_soap() {
        let x = r#"<s:Body><trt:GetProfilesResponse><trt:Profiles fixed="true" token="prof_1"><tt:Name>main</tt:Name></trt:Profiles></trt:GetProfilesResponse><tt:Media><tt:XAddr>http://10.0.0.5/onvif/media</tt:XAddr></tt:Media></s:Body>"#;
        assert_eq!(attr(x, "token"), Some("prof_1"));
        assert_eq!(inner(x, "Media").and_then(|m| inner(m, "XAddr")), Some("http://10.0.0.5/onvif/media"));
        assert_eq!(inner(x, "Name"), Some("main"));
    }

    #[test]
    fn puts_login_in() {
        assert_eq!(with_login("rtsp://10.0.0.5:554/s1", "admin", "p@ss"), "rtsp://admin:p%40ss@10.0.0.5:554/s1");
        assert_eq!(masked("rtsp://admin:secret@10.0.0.5/s1"), "rtsp://admin:•••@10.0.0.5/s1");
    }
}
