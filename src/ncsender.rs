//! ncSender: a CNC sender with a server of its own (its desktop app, or headless), port 8090 by
//! default, with remote control turned on in its settings. Jobs go over its HTTP API (upload,
//! start, stop); its state comes back over its WebSocket ('server-state-updated'), so a job's
//! tab and the overview follow the machine as ncSender drives it.

use crate::sender::{http_as, ws_frame, ws_send};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `host`, with ncSender's port if none is given.
pub fn host_of(host: &str) -> String {
    let host = host.trim();
    if host.contains(':') { host.to_string() } else { format!("{host}:8090") }
}

/// A job ncSender has loaded, as it reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NcJob {
    pub file: String,
    pub line: u64,
    pub total: u64,
    /// ncSender's word for it: running, paused, completed…
    pub status: String,
    pub remaining_s: Option<f64>,
}

/// What ncSender says it is doing.
#[derive(Clone, Debug, Default)]
pub struct NcState {
    /// Its WebSocket is up.
    pub connected: bool,
    /// The controller's state, as ncSender reports it: idle, run, hold, alarm, door, check.
    pub status: String,
    pub job: Option<NcJob>,
    /// The file this app last sent it, ready to start.
    pub sent: Option<String>,
    pub error: Option<String>,
    /// Alarms mid-job and failed requests, for the log.
    pub alerts: Vec<String>,
}

impl NcState {
    /// A job going: running or held, by the machine's state or the job's own.
    pub fn running(&self) -> bool {
        let s = self.status.to_lowercase();
        s.starts_with("run") || s.starts_with("hold") || self.job.as_ref().is_some_and(|j| matches!(j.status.to_lowercase().as_str(), "running" | "paused" | "hold"))
    }

    /// Free to take a job: connected, the machine idle, nothing running.
    pub fn idle(&self) -> bool {
        self.connected && self.status.eq_ignore_ascii_case("idle") && !self.running()
    }

    /// Takes in one WebSocket message.
    fn take(&mut self, msg: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(msg) else { return };
        if v.get("type").and_then(|t| t.as_str()) != Some("server-state-updated") {
            return;
        }
        let d = v.get("data").cloned().unwrap_or_default();
        let was = self.running();
        if let Some(s) = d.pointer("/machineState/status").and_then(|s| s.as_str()) {
            self.status = s.to_string();
        }
        self.job = d.get("jobLoaded").filter(|j| j.is_object()).map(|j| {
            let n = |k: &str| j.get(k).and_then(|x| x.as_f64());
            NcJob {
                file: j.get("filename").and_then(|f| f.as_str()).unwrap_or("").to_string(),
                line: n("currentLine").unwrap_or(0.0) as u64,
                total: n("totalLines").unwrap_or(0.0) as u64,
                status: j.get("status").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                remaining_s: n("remainingSec"),
            }
        });
        let s = self.status.to_lowercase();
        if was && (s.starts_with("alarm") || s.starts_with("door")) {
            let at = self.job.as_ref().map_or(String::new(), |j| format!(" at line {} of {}", j.line, j.total));
            self.alerts.push(format!("ncSender: {}{at}. Clear it in ncSender; it can start again from a line a few before.", self.status));
        }
    }
}

/// A watch on ncSender over its WebSocket, and its job controls over HTTP. Controls run on
/// threads of their own; what fails lands in the alerts.
pub struct NcWatch {
    pub state: Arc<Mutex<NcState>>,
    host: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for NcWatch {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl NcWatch {
    pub fn start(host: &str) -> NcWatch {
        let host = host_of(host);
        let state = Arc::new(Mutex::new(NcState::default()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (st, sp, h) = (state.clone(), stop.clone(), host.clone());
        std::thread::spawn(move || {
            let r = watch(&h, &st, &sp);
            let mut g = st.lock().unwrap();
            g.connected = false;
            if let Err(e) = r {
                g.error = Some(e);
            }
        });
        NcWatch { state, host, stop }
    }

    pub fn state(&self) -> NcState {
        self.state.lock().unwrap().clone()
    }

    /// Runs `f` against ncSender on a thread; its error, if any, goes to the alerts.
    fn call(&self, f: impl FnOnce(&str) -> Result<(), String> + Send + 'static) {
        let (host, state) = (self.host.clone(), self.state.clone());
        std::thread::spawn(move || {
            if let Err(e) = f(&host) {
                state.lock().unwrap().alerts.push(e);
            }
        });
    }

    /// Uploads `gcode` as `name`; once there, it is the one to start.
    pub fn send(&self, name: &str, gcode: &str) {
        let (name, gcode, state) = (name.to_string(), gcode.to_string(), self.state.clone());
        self.call(move |host| {
            upload(host, &name, &gcode)?;
            state.lock().unwrap().sent = Some(name);
            Ok(())
        });
    }

    /// Starts the job last sent.
    pub fn run(&self, name: &str) {
        let body = serde_json::json!({ "filename": name }).to_string();
        self.call(move |host| http_as("ncSender", host, "POST", "/api/gcode-job", "application/json", body.as_bytes()).map(|_| ()));
    }

    /// Ends the job, as ncSender's own Stop does.
    pub fn end(&self) {
        self.call(|host| http_as("ncSender", host, "POST", "/api/gcode-job/stop", "application/json", b"{}").map(|_| ()));
    }

    /// A real-time byte to the controller through ncSender: `!` feed hold, `~` resume.
    pub fn realtime(&self, byte: u8) {
        let body = serde_json::json!({ "command": (byte as char).to_string() }).to_string();
        self.call(move |host| http_as("ncSender", host, "POST", "/api/cnc/send-command", "application/json", body.as_bytes()).map(|_| ()));
    }
}

/// `POST /api/gcode`, the file as multipart field "file".
pub fn upload(host: &str, name: &str, gcode: &str) -> Result<(), String> {
    let boundary = format!("slicercam-{}", std::process::id());
    let name = name.replace(['"', '\r', '\n', '/', '\\'], "");
    let mut bytes = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: text/plain\r\n\r\n").into_bytes();
    bytes.extend_from_slice(gcode.as_bytes());
    bytes.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    http_as("ncSender", host, "POST", "/api/gcode", &format!("multipart/form-data; boundary={boundary}"), &bytes).map(|_| ())
}

fn watch(host: &str, state: &Mutex<NcState>, stop: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    use std::net::ToSocketAddrs;
    let addr = host.to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.next().ok_or(format!("{host}: no address"))?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("ncSender at {host}: {e}"))?;
    let req = format!("GET / HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: c2xpY2VyY2FtLXdhdGNoIQ==\r\nSec-WebSocket-Version: 13\r\n\r\n");
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut b).map_err(|e| format!("ncSender handshake: {e}"))?;
        head.push(b[0]);
    }
    if !String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101") {
        return Err("ncSender did not take the connection: is remote control on in its settings, at this address?".into());
    }
    {
        let mut g = state.lock().unwrap();
        (g.connected, g.error) = (true, None);
    }
    s.set_read_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
    let (mut buf, mut text) = (Vec::new(), Vec::new());
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        let mut chunk = [0u8; 8192];
        match s.read(&mut chunk) {
            Ok(0) => return Err("ncSender closed the connection".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(e) => return Err(format!("ncSender: {e}")),
        }
        while let Some((fin, op, payload, used)) = ws_frame(&buf) {
            buf.drain(..used);
            match op {
                0x8 => return Err("ncSender closed the connection".into()),
                0x9 => ws_send(&mut s, 0xA, &payload)?,
                0x0 | 0x1 => {
                    text.extend_from_slice(&payload);
                    if fin {
                        let msg = String::from_utf8_lossy(&std::mem::take(&mut text)).to_string();
                        state.lock().unwrap().take(&msg);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server's unmasked text frame.
    fn frame(text: &str) -> Vec<u8> {
        let mut f = vec![0x81];
        match text.len() {
            n if n < 126 => f.push(n as u8),
            n => {
                f.push(126);
                f.extend_from_slice(&(n as u16).to_be_bytes());
            }
        }
        f.extend_from_slice(text.as_bytes());
        f
    }

    /// A fake ncSender: the watch takes the job's progress from its state messages, and an alarm
    /// mid-job becomes an alert naming the line.
    #[test]
    fn follows_ncsender_and_its_job() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            assert!(String::from_utf8_lossy(&head).starts_with("GET / HTTP/1.1"));
            s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").unwrap();
            let run = r#"{"type":"server-state-updated","data":{"machineState":{"status":"Run"},"jobLoaded":{"filename":"a.nc","currentLine":40,"totalLines":100,"status":"running","remainingSec":90}}}"#;
            s.write_all(&frame(r#"{"type":"client-id","data":"x"}"#)).unwrap();
            s.write_all(&frame(run)).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            let alarm = run.replace("\"Run\"", "\"Alarm\"").replace("40", "41");
            s.write_all(&frame(&alarm)).unwrap();
            std::thread::sleep(Duration::from_millis(1500));
        });
        let w = NcWatch::start(&addr);
        let t = std::time::Instant::now();
        while w.state().job.is_none() && t.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let g = w.state();
        assert!(g.connected && g.running() && !g.idle());
        assert_eq!(g.job, Some(NcJob { file: "a.nc".into(), line: 40, total: 100, status: "running".into(), remaining_s: Some(90.0) }));
        while w.state().alerts.is_empty() && t.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let g = w.state();
        assert_eq!(g.status, "Alarm");
        assert!(g.alerts[0].contains("line 41 of 100"), "{:?}", g.alerts);
    }

    /// A job goes up as a multipart file named "file", to /api/gcode.
    #[test]
    fn uploads_the_job() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let got = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut all = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = s.read(&mut buf) {
                if n == 0 {
                    break;
                }
                all.extend_from_slice(&buf[..n]);
                if all.windows(4).any(|w| w == b"--\r\n") {
                    break;
                }
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").unwrap();
            String::from_utf8_lossy(&all).to_string()
        });
        upload(&addr, "part.nc", "G0 X1\nM30\n").unwrap();
        let req = got.join().unwrap();
        assert!(req.starts_with("POST /api/gcode HTTP/1.1"));
        assert!(req.contains("name=\"file\"; filename=\"part.nc\"") && req.contains("G0 X1\nM30\n"));
        assert_eq!(host_of("10.0.0.5"), "10.0.0.5:8090");
    }
}
