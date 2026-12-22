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
    /// Errors, alarms, holds and stops in a job, with the line they hit, for the app's log.
    pub alerts: Vec<String>,
    /// The program line to resume from after a job stopped.
    pub stopped_at: Option<usize>,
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
    /// The job's lines with their line numbers in the program.
    Stream(Vec<(usize, String)>),
    Realtime(u8),
    Close,
}

pub struct Link {
    tx: Sender<Msg>,
    pub machine: Arc<Mutex<Machine>>,
    /// Set when the link is dropped, so the reading thread lets go of the port too.
    closed: Arc<std::sync::atomic::AtomicBool>,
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
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c = closed.clone();
        std::thread::spawn(move || read_lines(reader, lines, &c));
        let m = machine.clone();
        std::thread::spawn(move || run(rx, writer, m, rx_buffer));
        Ok(Link { tx, machine, closed })
    }

    /// A line of G-code or a `$` command, sent when the controller has room.
    pub fn send(&self, line: impl Into<String>) {
        let _ = self.tx.send(Msg::Send(line.into()));
    }

    pub fn stream(&self, gcode: &str) {
        let lines = gcode.lines().enumerate().map(|(i, l)| (i + 1, strip(l).to_string())).filter(|(_, l)| !l.is_empty()).collect();
        let _ = self.tx.send(Msg::Stream(lines));
    }

    /// Runs `gcode` again from line `from` with [`resume_from`]'s way in; errors still name
    /// the program's own line numbers.
    pub fn stream_from(&self, gcode: &str, from: usize) -> Result<(), String> {
        let r = resume_from(gcode, from)?;
        let way_in = r.lines().count() - (gcode.lines().count() - from + 1);
        let lines = r.lines().enumerate().map(|(i, l)| (if i < way_in { from } else { from + i - way_in }, strip(l).to_string())).filter(|(_, l)| !l.is_empty()).collect();
        let _ = self.tx.send(Msg::Stream(lines));
        Ok(())
    }

    /// `!` feed hold, `~` resume, `0x18` soft reset (also drops the rest of the job).
    pub fn realtime(&self, byte: u8) {
        let _ = self.tx.send(Msg::Realtime(byte));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.closed.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = self.tx.send(Msg::Close);
    }
}

/// G-code without its comments and whitespace at the ends.
fn strip(line: &str) -> &str {
    let line = line.split(';').next().unwrap_or("");
    if line.trim_start().starts_with('(') { "" } else { line.trim() }
}

fn read_lines(mut r: Box<dyn Read + Send>, tx: Sender<Msg>, closed: &std::sync::atomic::AtomicBool) {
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
            // the port is let go of once the link is closed: until then a quiet port times out often
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => {
                if closed.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
            }
            Err(e) => {
                let _ = tx.send(Msg::Gone(e.to_string()));
                return;
            }
        }
    }
}

fn run(rx: Receiver<Msg>, mut w: Box<dyn Write + Send>, m: Arc<Mutex<Machine>>, rx_buffer: usize) {
    let (mut job, mut manual) = (VecDeque::<(usize, String)>::new(), VecDeque::<(usize, String)>::new());
    // Bytes of each line the controller holds, and its job line (0: typed, not the job's).
    let mut inflight = VecDeque::<(usize, usize, String)>::new();
    // The last job line the controller took.
    let mut taken = 0;
    // ponytail: GRBL's planner holds ~16 taken lines ahead of the motion; read its Ln: field
    // (line numbers on) to resume exactly
    const PLANNER: usize = 16;
    let mut polled = Instant::now();
    let lock = || m.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Msg::Line(l)) => {
                if l.starts_with('<') {
                    lock().status = l;
                } else if l == "ok" || l.starts_with("error") {
                    let (_, n, text) = inflight.pop_front().unwrap_or_default();
                    let mut st = lock();
                    if n > 0 {
                        taken = n;
                        if let Some((done, _)) = st.progress.as_mut() {
                            *done += 1;
                        }
                    }
                    if l != "ok" {
                        st.note(format!("{l} (job stopped)"));
                        if n > 0 {
                            job.clear();
                            st.progress = None;
                            st.stopped_at = Some(n);
                            st.alerts.push(format!("{l} at program line {n}: {text}. The job stopped; fix that line's cause, then resume from line {n}."));
                        }
                    }
                } else {
                    let mut st = lock();
                    if l.starts_with("ALARM") && st.progress.is_some() {
                        job.clear();
                        st.progress = None;
                        let from = taken.saturating_sub(PLANNER).max(1);
                        st.stopped_at = Some(from);
                        st.alerts.push(format!("{l} during the job: the controller had taken up to program line {taken}; motion runs up to {PLANNER} lines behind, so resume from line {from}."));
                    }
                    st.note(l);
                }
            }
            Ok(Msg::Gone(e)) => {
                let mut st = lock();
                st.connected = false;
                st.note(format!("disconnected: {e}"));
                return;
            }
            Ok(Msg::Send(l)) => manual.push_back((0, l)),
            Ok(Msg::Stream(lines)) => {
                let mut st = lock();
                (st.progress, st.stopped_at) = (Some((0, lines.len())), None);
                job = lines.into();
            }
            Ok(Msg::Realtime(b)) => {
                let _ = w.write_all(&[b]);
                let mut st = lock();
                if st.progress.is_some() && (b == b'!' || b == 0x18) {
                    let from = taken.saturating_sub(PLANNER).max(1);
                    if b == b'!' {
                        st.alerts.push(format!("held at about program line {taken} (the controller had taken that far)"));
                    } else {
                        st.stopped_at = Some(from);
                        st.alerts.push(format!("stopped at about program line {taken}; motion runs up to {PLANNER} lines behind, so resume from line {from}"));
                    }
                }
                drop(st);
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
            let used: usize = inflight.iter().map(|(n, _, _)| n).sum();
            let (q, from_job) = if manual.is_empty() { (&mut job, true) } else { (&mut manual, false) };
            let Some((num, line)) = q.front() else { break };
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
            inflight.push_back((n, *num, line.clone()));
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

/// The program from line `from` (1-based) on, with a safe way in: the modes, feed and spindle
/// the lines before it set, up to the highest Z they reached, over to where they left the
/// tool, down at the last plunge feed, then the rest.
pub fn resume_from(gcode: &str, from: usize) -> Result<String, String> {
    let lines: Vec<&str> = gcode.lines().collect();
    if from < 1 || from > lines.len() {
        return Err(format!("line {from} is not in the program (1 to {})", lines.len()));
    }
    let mut modes = std::collections::BTreeMap::<u8, String>::new(); // group -> word
    let (mut pos, mut top, mut feed, mut plunge, mut speed) = ([None::<f64>; 3], None::<f64>, None::<f64>, None::<f64>, None::<f64>);
    for (i, l) in lines[..from - 1].iter().enumerate() {
        let words = words(l);
        let mut moved = [None; 3];
        for (c, v) in &words {
            match c {
                'G' => {
                    let g = *v;
                    let group = match g as u32 {
                        20 | 21 => 0,
                        90 | 91 => 1,
                        54..=59 => 2,
                        17..=19 => 3,
                        _ => continue,
                    };
                    if g == 91.0 {
                        return Err(format!("line {} switches to relative moves (G91): resume by hand", i + 1));
                    }
                    modes.insert(group, format!("G{g}"));
                }
                'M' if matches!(*v as u32, 3..=5) => _ = modes.insert(4, format!("M{v}")),
                'M' if matches!(*v as u32, 7..=9) => _ = modes.insert(5, format!("M{v}")),
                'F' => feed = Some(*v),
                'S' => speed = Some(*v),
                'X' => moved[0] = Some(*v),
                'Y' => moved[1] = Some(*v),
                'Z' => moved[2] = Some(*v),
                _ => {}
            }
        }
        if let (Some(z), Some(was)) = (moved[2], pos[2])
            && z < was
            && words.iter().any(|(c, v)| *c == 'G' && *v == 1.0)
        {
            plunge = feed;
        }
        for k in 0..3 {
            pos[k] = moved[k].or(pos[k]);
        }
        top = moved[2].map(|z| top.map_or(z, |t: f64| t.max(z))).or(top);
    }
    let mut out = format!("(resume from line {from})\n");
    let head: Vec<&String> = modes.range(0..4).map(|(_, w)| w).collect();
    if !head.is_empty() {
        out += &format!("{}\n", head.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" "));
    }
    if let Some(t) = top {
        out += &format!("G0 Z{t}\n");
    }
    if let (Some(x), Some(y)) = (pos[0], pos[1]) {
        out += &format!("G0 X{x} Y{y}\n");
    }
    if let Some(m) = modes.get(&4).filter(|m| *m != "M5") {
        out += &format!("{}{m}\nG4 P3\n", speed.map_or(String::new(), |s| format!("S{s} ")));
    }
    if let Some(m) = modes.get(&5) {
        out += &format!("{m}\n");
    }
    if let Some(z) = pos[2].filter(|z| top.is_some_and(|t| z < &t)) {
        out += &format!("G1 Z{z} F{}\n", plunge.or(feed).ok_or("no feed set before that line")?);
    }
    if let Some(f) = feed {
        out += &format!("F{f}\n");
    }
    for l in &lines[from - 1..] {
        out += l;
        out += "\n";
    }
    Ok(out)
}

/// A G-code line's words, comments left out: ('G', 1.0), ('X', 5.0)...
fn words(line: &str) -> Vec<(char, f64)> {
    let mut clean = String::new();
    let mut paren = false;
    for c in line.chars() {
        match c {
            ';' if !paren => break,
            '(' => paren = true,
            ')' => paren = false,
            c if !paren && !c.is_whitespace() => clean.push(c.to_ascii_uppercase()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut it = clean.chars().peekable();
    while let Some(c) = it.next() {
        if c.is_ascii_alphabetic() {
            let mut n = String::new();
            while let Some(&d) = it.peek().filter(|d| d.is_ascii_digit() || **d == '.' || **d == '-' || **d == '+') {
                n.push(d);
                it.next();
            }
            if let Ok(v) = n.parse() {
                out.push((c, v));
            }
        }
    }
    out
}

/// Load a job into gSender (Remote Mode on, at `host` or host:port, port 8000 by default): the
/// machine port comes from gSender's own preferences, then the file goes to `POST /api/file`.
/// gSender then runs it, tool changes (`M6`) included, from its own screen.
/// Load a job into gSender, for the machine on `port` (the one a [`GWatch`] attached to), or the
/// port gSender last used when there is no watch.
pub fn gsender_upload(host: &str, name: &str, gcode: &str, port: Option<&str>) -> Result<String, String> {
    let host = if host.contains(':') { host.to_string() } else { format!("{host}:8000") };
    let port = match port {
        Some(p) => p.to_string(),
        None => {
            let prefs = http(&host, "GET", "/api/preferences", "", &[])?;
            let prefs: serde_json::Value = serde_json::from_slice(&prefs).map_err(|e| format!("gSender preferences: {e}"))?;
            let state = prefs.get("state").unwrap_or(&prefs);
            let port = state.pointer("/widgets/connection/port").and_then(|p| p.as_str()).filter(|p| !p.is_empty());
            port.ok_or("gSender has no machine port yet: connect to the machine in gSender first")?.to_string()
        }
    };
    let port = port.as_str();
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

/// What gSender says it is doing, as its own UI hears it.
#[derive(Clone, Debug, Default)]
pub struct GState {
    pub connected: bool,
    /// The machine port gSender has open, once attached to it.
    pub port: Option<String>,
    /// idle, running or paused.
    pub workflow: String,
    /// The controller's state: Idle, Run, Hold, Alarm…
    pub active: String,
    pub error: Option<String>,
    /// Lines of the job gSender has had acknowledged, from its sender status.
    pub received: u64,
    /// Errors and alarms gSender's machine reported, with how far the job had got.
    pub alerts: Vec<String>,
}

impl GState {
    /// Free to take a new job: attached to the machine, no job running or paused, not moving.
    pub fn idle(&self) -> bool {
        let busy = ["run", "hold", "jog", "home", "door", "check"].iter().any(|b| self.active.to_lowercase().starts_with(b));
        self.connected && self.port.is_some() && self.workflow == "idle" && !busy
    }
}

/// A watch on gSender over its Socket.IO WebSocket. It attaches to the port gSender already has
/// open ('addclient'), so it never opens the machine itself and cannot get in gSender's way.
pub struct GWatch {
    pub state: Arc<Mutex<GState>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    /// Socket.IO messages for the watch to send, e.g. job controls.
    out: std::sync::mpsc::Sender<String>,
}

impl Drop for GWatch {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl GWatch {
    pub fn start(host: &str) -> GWatch {
        let host = if host.contains(':') { host.to_string() } else { format!("{host}:8000") };
        let state = Arc::new(Mutex::new(GState { workflow: "idle".into(), ..Default::default() }));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        let (out, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = gsender_watch(&host, &st, &sp, &rx);
            let mut g = st.lock().unwrap();
            g.connected = false;
            if let Err(e) = r {
                g.error = Some(e);
            }
        });
        GWatch { state, stop, out }
    }

    /// Runs one of gSender's job commands on its machine: gcode:pause (feed hold),
    /// gcode:resume, or gcode:stop (ends the job, as gSender's own Stop does).
    pub fn job(&self, cmd: &str) {
        let Some(port) = self.state().port else { return };
        let mut ev = serde_json::json!(["command", port, cmd]);
        if cmd == "gcode:stop" {
            ev.as_array_mut().unwrap().push(serde_json::json!({ "force": true }));
        }
        let _ = self.out.send(format!("42{ev}"));
    }

    pub fn state(&self) -> GState {
        self.state.lock().unwrap().clone()
    }
}

fn gsender_watch(host: &str, state: &Mutex<GState>, stop: &std::sync::atomic::AtomicBool, out: &std::sync::mpsc::Receiver<String>) -> Result<(), String> {
    use std::net::ToSocketAddrs;
    let addr = host.to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.next().ok_or(format!("{host}: no address"))?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("gSender at {host}: {e}"))?;
    let req = format!(
        "GET /socket.io/?EIO=4&transport=websocket HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: c2xpY2VyY2FtLXdhdGNoIQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut b).map_err(|e| format!("gSender handshake: {e}"))?;
        head.push(b[0]);
    }
    if !String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101") {
        return Err("gSender did not take the connection: is Remote Mode on, at this address?".into());
    }
    s.set_read_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
    let mut buf: Vec<u8> = Vec::new();
    let mut text: Vec<u8> = Vec::new(); // a message arriving in pieces
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        while let Ok(m) = out.try_recv() {
            ws_send(&mut s, 0x1, m.as_bytes())?;
        }
        let mut chunk = [0u8; 8192];
        match s.read(&mut chunk) {
            Ok(0) => return Err("gSender closed the connection".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(e) => return Err(format!("gSender: {e}")),
        }
        while let Some((fin, op, payload, used)) = ws_frame(&buf) {
            buf.drain(..used);
            match op {
                0x8 => return Err("gSender closed the connection".into()),
                0x9 => ws_send(&mut s, 0xA, &payload)?,
                0x0 | 0x1 => {
                    text.extend_from_slice(&payload);
                    if !fin {
                        continue;
                    }
                    let msg = String::from_utf8_lossy(&std::mem::take(&mut text)).to_string();
                    for out in engine_io(&msg, state) {
                        ws_send(&mut s, 0x1, out.as_bytes())?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// One Engine.IO / Socket.IO message in, what to answer with out.
fn engine_io(msg: &str, state: &Mutex<GState>) -> Vec<String> {
    let mut g = state.lock().unwrap();
    match msg.as_bytes().first() {
        Some(b'0') => return vec!["40".into()],         // open: join the main namespace
        Some(b'2') => return vec!["3".into()],          // ping
        _ if msg.starts_with("40") => {
            g.connected = true;
            g.error = None;
            return vec![r#"42["list"]"#.into()];
        }
        _ => {}
    }
    let Some(ev) = msg.strip_prefix("42").and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok()) else { return Vec::new() };
    let arg = |i: usize| ev.get(i).cloned().unwrap_or_default();
    match ev.get(0).and_then(|e| e.as_str()).unwrap_or("") {
        "serialport:list" => {
            let open = (1..=3).flat_map(|i| arg(i).as_array().cloned().unwrap_or_default()).find(|p| p.get("inuse").and_then(|u| u.as_bool()) == Some(true));
            match open.and_then(|p| p.get("port").and_then(|p| p.as_str()).map(String::from)) {
                Some(port) if g.port.as_deref() != Some(&port) => {
                    g.port = Some(port.clone());
                    return vec![serde_json::json!(["addclient", port]).to_string().replacen('[', "42[", 1)];
                }
                Some(_) => {}
                None => g.port = None,
            }
        }
        "serialport:open" => return vec![r#"42["list"]"#.into()],
        "serialport:close" => (g.port, g.workflow) = (None, "idle".into()),
        "workflow:state" => g.workflow = arg(1).as_str().unwrap_or("idle").to_string(),
        "sender:status" => g.received = arg(1).get("received").and_then(|r| r.as_u64()).unwrap_or(g.received),
        "serialport:read" => {
            let l = arg(1).as_str().unwrap_or("").trim().to_string();
            if (l.starts_with("error") || l.starts_with("ALARM")) && g.workflow != "idle" {
                let at = g.received;
                g.alerts.push(format!("gSender: {l} after job line {at} (the controller had taken {at} lines). Resume in gSender with Start from line, a few lines before {}.", at + 1));
            }
        }
        "controller:state" => g.active = arg(2).pointer("/status/activeState").and_then(|a| a.as_str()).unwrap_or("").to_string(),
        _ => {}
    }
    Vec::new()
}

/// A whole WebSocket frame at the start of `b`: (fin, opcode, payload, bytes used).
pub(crate) fn ws_frame(b: &[u8]) -> Option<(bool, u8, Vec<u8>, usize)> {
    if b.len() < 2 {
        return None;
    }
    let (fin, op, masked) = (b[0] & 0x80 != 0, b[0] & 0x0F, b[1] & 0x80 != 0);
    let (len, mut at) = match b[1] & 0x7F {
        126 => (u16::from_be_bytes([*b.get(2)?, *b.get(3)?]) as usize, 4),
        127 => (u64::from_be_bytes(b.get(2..10)?.try_into().ok()?) as usize, 10),
        n => (n as usize, 2),
    };
    let mask = if masked {
        let m = b.get(at..at + 4)?.to_vec();
        at += 4;
        Some(m)
    } else {
        None
    };
    let mut payload = b.get(at..at + len)?.to_vec();
    if let Some(m) = mask {
        payload.iter_mut().enumerate().for_each(|(i, x)| *x ^= m[i % 4]);
    }
    Some((fin, op, payload, at + len))
}

/// A client's frame: always masked.
pub(crate) fn ws_send(s: &mut impl Write, op: u8, payload: &[u8]) -> Result<(), String> {
    let mask = [0x5c, 0x1a, 0xe3, 0x77];
    let mut f = vec![0x80 | op];
    match payload.len() {
        n if n < 126 => f.push(0x80 | n as u8),
        n if n < 65536 => {
            f.push(0x80 | 126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            f.push(0x80 | 127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, x)| x ^ mask[i % 4]));
    s.write_all(&f).map_err(|e| format!("connection lost: {e}"))
}

/// One HTTP/1.1 request; the response body on a 2xx.
fn http(host: &str, method: &str, path: &str, content_type: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    http_as("gSender", host, method, path, content_type, body)
}

/// A plain HTTP/1.1 request; `who` names the server in errors.
pub(crate) fn http_as(who: &str, host: &str, method: &str, path: &str, content_type: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    use std::net::ToSocketAddrs;
    let addr = host.to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.next().ok_or(format!("{host}: no address"))?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("{who} at {host}: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if !content_type.is_empty() {
        req += &format!("Content-Type: {content_type}\r\n");
    }
    req += "\r\n";
    s.write_all(req.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or(format!("{who}: bad HTTP response"))?;
    let head = String::from_utf8_lossy(&resp[..split]).to_string();
    let status: u32 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut payload = resp[split + 4..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        payload = unchunk(&payload);
    }
    if !(200..300).contains(&status) {
        return Err(format!("{who}: HTTP {status} {}", String::from_utf8_lossy(&payload).chars().take(200).collect::<String>()));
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

    /// A fake gSender: the watch joins, lists ports, attaches to the open one, and follows the
    /// job's state; a running job is not idle, a finished one is.
    /// An error mid-job names the program line that caused it, counted as in the file (comments
    /// and all), also when the job was resumed from a line.
    #[test]
    fn errors_name_the_program_line() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let fake = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let (mut acc, mut buf, mut quiet) = (Vec::new(), [0u8; 256], false);
                // after the error it answers nothing more but reads on till the sender hangs up: closing
                // with lines unread would reset the connection, which can lose the error on its way
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    acc.extend(buf[..n].iter().filter(|&&b| b != b'?'));
                    while let Some(i) = acc.iter().position(|&b| b == b'\n') {
                        let l: Vec<u8> = acc.drain(..=i).collect();
                        if quiet {
                            continue;
                        }
                        quiet = l.starts_with(b"G1 X5");
                        s.write_all(if quiet { b"error:20\n" } else { b"ok\n" }).unwrap();
                    }
                }
            }
        });
        let job = "(T1)\nG21 G90\nG0 Z5\nS1000 M3\n\nG1 Z-1 F100\nG1 X5\nG1 X9\n";
        for resumed in [false, true] {
            let link = Link::open(&Target::Tcp(addr.clone()), 127).unwrap();
            if resumed {
                link.stream_from(job, 7).unwrap();
            } else {
                link.stream(job);
            }
            let t = Instant::now();
            loop {
                let m = link.machine.lock().unwrap();
                if let Some(a) = m.alerts.first() {
                    assert!(a.starts_with("error:20 at program line 7: G1 X5"), "{a}");
                    assert_eq!(m.stopped_at, Some(7));
                    break;
                }
                assert!(t.elapsed() < Duration::from_secs(3), "no alert (resumed {resumed}): {:?}", m.log);
                drop(m);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        fake.join().unwrap();
    }

    /// Resuming puts back the modes, climbs, goes over, spins up and plunges before going on.
    #[test]
    fn resumes_from_a_line() {
        let g = "(T1)\nG21 G90 G54\nG0 Z5\nS12000 M3\nG0 X1 Y1\nG1 Z-1 F100\nG1 X5 F300 ; cut\nG1 X9\nG0 Z5\nM5\n";
        let r = resume_from(g, 8).unwrap();
        assert_eq!(r, "(resume from line 8)\nG21 G90 G54\nG0 Z5\nG0 X5 Y1\nS12000 M3\nG4 P3\nG1 Z-1 F100\nF300\nG1 X9\nG0 Z5\nM5\n");
        assert!(resume_from(g, 99).is_err());
        assert!(resume_from("G91\nG1 X1\n", 2).is_err());
    }

    #[test]
    fn watches_gsender() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let (go_idle_tx, go_idle) = channel::<()>();
        let fake = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            assert!(String::from_utf8_lossy(&head).contains("Upgrade: websocket"));
            s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").unwrap();
            // server frames are unmasked: write them by hand
            let send = |s: &mut std::net::TcpStream, t: &str| {
                let mut f = vec![0x81, t.len() as u8];
                f.extend_from_slice(t.as_bytes());
                s.write_all(&f).unwrap();
            };
            let mut buf = Vec::new();
            let mut recv = |s: &mut std::net::TcpStream| loop {
                if let Some((_, _, p, used)) = ws_frame(&buf) {
                    buf.drain(..used);
                    return String::from_utf8(p).unwrap();
                }
                let mut c = [0u8; 1024];
                let n = s.read(&mut c).unwrap();
                buf.extend_from_slice(&c[..n]);
            };
            send(&mut s, r#"0{"sid":"x","pingInterval":25000}"#);
            assert_eq!(recv(&mut s), "40");
            send(&mut s, r#"40{"sid":"y"}"#);
            assert_eq!(recv(&mut s), r#"42["list"]"#);
            send(&mut s, r#"42["serialport:list",[{"port":"/dev/cu.usb1","inuse":true}],[],[]]"#);
            assert_eq!(recv(&mut s), r#"42["addclient","/dev/cu.usb1"]"#);
            send(&mut s, r#"42["workflow:state","running"]"#);
            send(&mut s, r#"42["controller:state","Grbl",{"status":{"activeState":"Run"}}]"#);
            send(&mut s, "2");
            assert_eq!(recv(&mut s), "3");
            assert_eq!(recv(&mut s), r#"42["command","/dev/cu.usb1","gcode:stop",{"force":true}]"#);
            go_idle.recv().unwrap();
            send(&mut s, r#"42["workflow:state","idle"]"#);
            send(&mut s, r#"42["controller:state","Grbl",{"status":{"activeState":"Idle"}}]"#);
            std::thread::sleep(Duration::from_millis(300));
        });
        let w = GWatch::start(&addr);
        let until = |f: &dyn Fn(&GState) -> bool| {
            let t = Instant::now();
            while !f(&w.state()) {
                assert!(t.elapsed() < Duration::from_secs(3), "{:?}", w.state());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        until(&|g| g.active == "Run");
        let g = w.state();
        assert_eq!((g.port.as_deref(), g.workflow.as_str()), (Some("/dev/cu.usb1"), "running"));
        assert!(!g.idle(), "a job is running: no sending");
        w.job("gcode:stop");
        go_idle_tx.send(()).unwrap();
        until(&|g| g.idle());
        fake.join().unwrap();
    }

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
        let port = gsender_upload(&addr, "job.nc", "G0 X1\n", None).unwrap();
        assert_eq!(port, "/dev/ttyUSB0");
        let seen = fake.join().unwrap();
        assert!(seen[0].starts_with("GET /api/preferences"));
        assert!(seen[1].starts_with("POST /api/file") && seen[1].contains("/dev/ttyUSB0") && seen[1].contains("G0 X1") && seen[1].contains("filename=\"job.nc\""));
    }
}
