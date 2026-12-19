//! Talks to GRBL 1.1 or FluidNC: serial, or FluidNC's telnet port over WiFi. Jobs stream with
//! GRBL's character-counting protocol, which FluidNC speaks too.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Firmware {
    Grbl,
    FluidNc,
}

pub enum Target {
    Serial { port: String, baud: u32 },
    /// host or host:port (FluidNC's telnet server, port 23 by default).
    Tcp(String),
}

#[derive(Default)]
pub struct Machine {
    pub connected: bool,
    /// The last `<...>` status report.
    pub status: String,
    pub log: VecDeque<String>,
    /// (lines acknowledged, lines in the job) while a job streams.
    pub progress: Option<(usize, usize)>,
}

impl Machine {
    fn note(&mut self, s: impl Into<String>) {
        self.log.push_back(s.into());
        while self.log.len() > 500 {
            self.log.pop_front();
        }
    }

    /// `Idle`, `Run`, `Hold:0`, `Alarm`... from the status report.
    pub fn state(&self) -> &str {
        self.status.trim_start_matches('<').split(['|', '>']).next().unwrap_or("")
    }
}

enum Msg {
    Line(String),
    Gone(String),
    Send(String),
    Stream(Vec<String>),
    Realtime(u8),
    Close,
}

pub struct Link {
    tx: Sender<Msg>,
    pub machine: Arc<Mutex<Machine>>,
}

impl Link {
    /// `rx_buffer`: the controller's serial receive buffer in bytes (GRBL: 128, less one).
    pub fn open(target: &Target, rx_buffer: usize) -> std::io::Result<Link> {
        let (reader, writer): (Box<dyn Read + Send>, Box<dyn Write + Send>) = match target {
            Target::Serial { port, baud } => {
                let p = serialport::new(port, *baud).timeout(Duration::from_millis(100)).open()?;
                (p.try_clone()?, p)
            }
            Target::Tcp(addr) => {
                use std::net::ToSocketAddrs;
                let addr = if addr.contains(':') { addr.clone() } else { format!("{addr}:23") };
                let sa = addr.to_socket_addrs()?.next().ok_or(std::io::ErrorKind::AddrNotAvailable)?;
                let s = std::net::TcpStream::connect_timeout(&sa, Duration::from_secs(3))?;
                s.set_read_timeout(Some(Duration::from_millis(100)))?;
                s.set_nodelay(true)?;
                (Box::new(s.try_clone()?), Box::new(s))
            }
        };
        let (tx, rx) = channel();
        let machine = Arc::new(Mutex::new(Machine { connected: true, ..Default::default() }));
        let lines = tx.clone();
        std::thread::spawn(move || read_lines(reader, lines));
        let m = machine.clone();
        std::thread::spawn(move || run(rx, writer, m, rx_buffer));
        Ok(Link { tx, machine })
    }

    /// A line of G-code or a `$` command, sent when the controller has room.
    pub fn send(&self, line: impl Into<String>) {
        let _ = self.tx.send(Msg::Send(line.into()));
    }

    pub fn stream(&self, gcode: &str) {
        let lines = gcode.lines().map(strip).filter(|l| !l.is_empty()).map(String::from).collect();
        let _ = self.tx.send(Msg::Stream(lines));
    }

    /// `!` feed hold, `~` resume, `0x18` soft reset (also drops the rest of the job).
    pub fn realtime(&self, byte: u8) {
        let _ = self.tx.send(Msg::Realtime(byte));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Close);
    }
}

/// G-code without its comments and whitespace at the ends.
fn strip(line: &str) -> &str {
    let line = line.split(';').next().unwrap_or("");
    if line.trim_start().starts_with('(') { "" } else { line.trim() }
}

fn read_lines(mut r: Box<dyn Read + Send>, tx: Sender<Msg>) {
    let (mut buf, mut acc) = ([0u8; 512], Vec::new());
    loop {
        match r.read(&mut buf) {
            Ok(0) => {
                let _ = tx.send(Msg::Gone("connection closed".into()));
                return;
            }
            Ok(n) => {
                acc.extend_from_slice(&buf[..n]);
                while let Some(i) = acc.iter().position(|&b| b == b'\n') {
                    let line = String::from_utf8_lossy(&acc[..i]).trim().to_string();
                    acc.drain(..=i);
                    if !line.is_empty() && tx.send(Msg::Line(line)).is_err() {
                        return;
                    }
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => {}
            Err(e) => {
                let _ = tx.send(Msg::Gone(e.to_string()));
                return;
            }
        }
    }
}

fn run(rx: Receiver<Msg>, mut w: Box<dyn Write + Send>, m: Arc<Mutex<Machine>>, rx_buffer: usize) {
    let (mut job, mut manual) = (VecDeque::<String>::new(), VecDeque::<String>::new());
    // Bytes of each line the controller holds, and whether it came from the job.
    let mut inflight = VecDeque::<(usize, bool)>::new();
    let mut polled = Instant::now();
    let lock = || m.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Msg::Line(l)) => {
                if l.starts_with('<') {
                    lock().status = l;
                } else if l == "ok" || l.starts_with("error") {
                    let (_, from_job) = inflight.pop_front().unwrap_or_default();
                    let mut st = lock();
                    if from_job && let Some((done, _)) = st.progress.as_mut() {
                        *done += 1;
                    }
                    if l != "ok" {
                        st.note(format!("{l} (job stopped)"));
                        if from_job {
                            job.clear();
                        }
                    }
                } else {
                    if l.starts_with("ALARM") {
                        job.clear();
                    }
                    lock().note(l);
                }
            }
            Ok(Msg::Gone(e)) => {
                let mut st = lock();
                st.connected = false;
                st.note(format!("disconnected: {e}"));
                return;
            }
            Ok(Msg::Send(l)) => manual.push_back(l),
            Ok(Msg::Stream(lines)) => {
                lock().progress = Some((0, lines.len()));
                job = lines.into();
            }
            Ok(Msg::Realtime(b)) => {
                let _ = w.write_all(&[b]);
                if b == 0x18 {
                    // the controller drops its buffer on reset
                    job.clear();
                    manual.clear();
                    inflight.clear();
                    lock().progress = None;
                }
            }
            Ok(Msg::Close) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if polled.elapsed() > Duration::from_millis(200) {
            let _ = w.write_all(b"?");
            polled = Instant::now();
        }
        // Fill the controller's receive buffer, typed lines first.
        loop {
            let used: usize = inflight.iter().map(|(n, _)| n).sum();
            let (q, from_job) = if manual.is_empty() { (&mut job, true) } else { (&mut manual, false) };
            let Some(line) = q.front() else { break };
            let n = line.len() + 1;
            if used + n > rx_buffer && !inflight.is_empty() {
                break;
            }
            if let Err(e) = w.write_all(format!("{line}\n").as_bytes()) {
                lock().note(format!("write failed: {e}"));
                break;
            }
            if !from_job {
                lock().note(format!("> {line}"));
            }
            inflight.push_back((n, from_job));
            q.pop_front();
        }
        let mut st = lock();
        if let Some((done, total)) = st.progress
            && done == total
        {
            st.progress = None;
            st.note(format!("job done: {total} lines"));
        }
    }
}

/// Load a job into gSender (Remote Mode on, at `host` or host:port, port 8000 by default): the
/// machine port comes from gSender's own preferences, then the file goes to `POST /api/file`.
/// gSender then runs it, tool changes (`M6`) included, from its own screen.
pub fn gsender_upload(host: &str, name: &str, gcode: &str) -> Result<String, String> {
    let host = if host.contains(':') { host.to_string() } else { format!("{host}:8000") };
    let prefs = http(&host, "GET", "/api/preferences", "", &[])?;
    let prefs: serde_json::Value = serde_json::from_slice(&prefs).map_err(|e| format!("gSender preferences: {e}"))?;
    let state = prefs.get("state").unwrap_or(&prefs);
    let port = state.pointer("/widgets/connection/port").and_then(|p| p.as_str()).filter(|p| !p.is_empty());
    let port = port.ok_or("gSender has no machine port yet: connect to the machine in gSender first")?;
    let boundary = format!("slicercam-{}", std::process::id());
    let name = name.replace(['"', '\r', '\n'], "");
    let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"port\"\r\n\r\n{port}\r\n");
    body += &format!("--{boundary}\r\nContent-Disposition: form-data; name=\"gcode\"; filename=\"{name}\"\r\nContent-Type: text/plain\r\n\r\n");
    let mut bytes = body.into_bytes();
    bytes.extend_from_slice(gcode.as_bytes());
    bytes.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    http(&host, "POST", "/api/file", &format!("multipart/form-data; boundary={boundary}"), &bytes)?;
    Ok(port.to_string())
}

/// One HTTP/1.1 request; the response body on a 2xx.
fn http(host: &str, method: &str, path: &str, content_type: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    use std::net::ToSocketAddrs;
    let addr = host.to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.next().ok_or(format!("{host}: no address"))?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("gSender at {host}: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if !content_type.is_empty() {
        req += &format!("Content-Type: {content_type}\r\n");
    }
    req += "\r\n";
    s.write_all(req.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or("gSender: bad HTTP response")?;
    let head = String::from_utf8_lossy(&resp[..split]).to_string();
    let status: u32 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut payload = resp[split + 4..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        payload = unchunk(&payload);
    }
    if !(200..300).contains(&status) {
        return Err(format!("gSender: HTTP {status} {}", String::from_utf8_lossy(&payload).chars().take(200).collect::<String>()));
    }
    Ok(payload)
}

fn unchunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&b[..i]).trim(), 16).unwrap_or(0);
        if n == 0 || b.len() < i + 2 + n {
            break;
        }
        out.extend_from_slice(&b[i + 2..i + 2 + n]);
        b = &b[(i + 4 + n).min(b.len())..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake controller with a 64-byte buffer that acknowledges slowly: the sender must never
    /// hold more than 64 unacknowledged bytes there, and must deliver every job line in order.
    #[test]
    fn streams_within_the_buffer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let fake = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let (mut held, mut most, mut got, mut acc) = (VecDeque::new(), 0usize, Vec::new(), Vec::new());
            let mut buf = [0u8; 256];
            s.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
            while got.len() < 40 {
                if let Ok(n) = s.read(&mut buf) {
                    acc.extend(buf[..n].iter().filter(|&&b| b != b'?'));
                }
                while let Some(i) = acc.iter().position(|&b| b == b'\n') {
                    held.push_back(i + 1);
                    got.push(String::from_utf8(acc.drain(..=i).collect()).unwrap());
                }
                most = most.max(held.iter().sum());
                if held.pop_front().is_some() {
                    s.write_all(b"ok\n").unwrap();
                }
            }
            (most, got)
        });
        let link = Link::open(&Target::Tcp(addr), 64).unwrap();
        let job: String = (0..40).map(|i| format!("G1 X{i}.000 Y{i}.000 ; move {i}\n")).collect();
        link.stream(&job);
        let (most, got) = fake.join().unwrap();
        assert!(most <= 64, "controller held {most} bytes");
        assert_eq!(got.len(), 40);
        assert!(got.iter().enumerate().all(|(i, l)| l == &format!("G1 X{i}.000 Y{i}.000\n")));
    }

    /// A fake gSender: preferences name the port, and the upload carries it and the file.
    #[test]
    fn uploads_to_gsender() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let fake = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in [r#"{"state":{"widgets":{"connection":{"port":"/dev/ttyUSB0"}}}}"#, "{}"] {
                let (mut s, _) = listener.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                while let Ok(n) = s.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                }
                seen.push(String::from_utf8_lossy(&req).to_string());
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).as_bytes()).unwrap();
            }
            seen
        });
        let port = gsender_upload(&addr, "job.nc", "G0 X1\n").unwrap();
        assert_eq!(port, "/dev/ttyUSB0");
        let seen = fake.join().unwrap();
        assert!(seen[0].starts_with("GET /api/preferences"));
        assert!(seen[1].starts_with("POST /api/file") && seen[1].contains("/dev/ttyUSB0") && seen[1].contains("G0 X1") && seen[1].contains("filename=\"job.nc\""));
    }
}
