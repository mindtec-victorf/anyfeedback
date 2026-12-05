use crate::{Error, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

static WARM: Mutex<Option<(u16, String, Instant)>> = Mutex::new(None);
static CLOSER: std::sync::Once = std::sync::Once::new();
const IDLE: Duration = Duration::from_secs(120);

struct Ws(TcpStream);

impl Ws {
    /// Open the WebSocket (RFC 6455, text frames only) at `url` (ws://host:port/path) of the Chrome DevTools protocol, each
    /// read giving up after 30 s; fails with Internal when the server does not switch protocols.
    fn connect(url: &str) -> Result<Ws> {
        let rest = url.strip_prefix("ws://").ok_or_else(|| Error::Internal(format!("not a ws URL: {url}")))?;
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let mut s = TcpStream::connect(host)?;
        s.set_read_timeout(Some(Duration::from_secs(30)))?;
        write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: YW55ZmVlZGJhY2std2FybQ==\r\nSec-WebSocket-Version: 13\r\n\r\n")?;
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if s.read(&mut b)? == 0 { return Err(Error::Internal("DevTools closed the connection".into())); }
            head.push(b[0]);
        }
        if !head.starts_with(b"HTTP/1.1 101") { return Err(Error::Internal("DevTools refused the WebSocket".into())); }
        Ok(Ws(s))
    }

    /// Send `v` as one masked text frame.
    fn send(&mut self, v: &Value) -> Result<()> {
        let p = v.to_string().into_bytes();
        let mut f = vec![0x81u8];
        match p.len() {
            n if n < 126 => f.push(0x80 | n as u8),
            n if n < 65536 => { f.push(0x80 | 126); f.extend((n as u16).to_be_bytes()); }
            n => { f.push(0x80 | 127); f.extend((n as u64).to_be_bytes()); }
        }
        let mask: [u8; 4] = rand::random();
        f.extend(mask);
        f.extend(p.iter().enumerate().map(|(i, c)| c ^ mask[i % 4]));
        self.0.write_all(&f)?;
        Ok(())
    }

    /// Read the next whole text message (joining continuation frames, skipping pings and pongs) as JSON; fails with
    /// Internal when the connection closes.
    fn recv(&mut self) -> Result<Value> {
        let mut msg = Vec::new();
        loop {
            let mut h = [0u8; 2];
            self.0.read_exact(&mut h)?;
            let (fin, op) = (h[0] & 0x80 != 0, h[0] & 0x0f);
            let mut len = (h[1] & 0x7f) as u64;
            if len == 126 { let mut x = [0u8; 2]; self.0.read_exact(&mut x)?; len = u16::from_be_bytes(x) as u64; }
            if len == 127 { let mut x = [0u8; 8]; self.0.read_exact(&mut x)?; len = u64::from_be_bytes(x); }
            let mut body = vec![0u8; len as usize];
            self.0.read_exact(&mut body)?;
            match op {
                8 => return Err(Error::Internal("DevTools closed the connection".into())),
                9 | 10 => continue,
                _ => msg.extend(body),
            }
            if fin { return serde_json::from_slice(&msg).map_err(|e| Error::Internal(e.to_string())); }
        }
    }

    /// Send command `method` with `params` as message `id` and return its result, setting `seen` when the event `event`
    /// arrives first; fails with Internal when DevTools answers with an error.
    fn call(&mut self, id: u64, method: &str, params: Value, event: &str, seen: &mut bool) -> Result<Value> {
        self.send(&json!({"id": id, "method": method, "params": params}))?;
        loop {
            let v = self.recv()?;
            if v["method"] == event { *seen = true; }
            if v["id"] == id {
                if let Some(e) = v.get("error") { return Err(Error::Internal(format!("{method}: {e}"))); }
                return Ok(v["result"].clone());
            }
        }
    }
}

/// Return the DevTools port and browser WebSocket path of the browser kept running for pictures, starting `exe` headless with
/// its profile in `home/chrome-warm` when none answers (a browser left from an earlier run is used again). The browser closes
/// itself after two idle minutes. Fails with Internal when it does not start within 10 s.
fn warm(exe: &Path, home: &Path) -> Result<(u16, String)> {
    let mut g = WARM.lock().unwrap_or_else(|e| e.into_inner());
    let dir = home.join("chrome-warm");
    let file = dir.join("DevToolsActivePort");
    let read = || -> Option<(u16, String)> {
        let t = std::fs::read_to_string(&file).ok()?;
        let mut l = t.lines();
        let port = l.next()?.trim().parse().ok()?;
        let path = l.next()?.trim().to_string();
        ureq::get(&format!("http://127.0.0.1:{port}/json/version")).timeout(Duration::from_secs(2)).call().ok()?;
        Some((port, path))
    };
    let (port, path) = match read() {
        Some(p) => p,
        None => {
            std::fs::create_dir_all(&dir)?;
            let _ = std::fs::remove_file(&file);
            let child = Command::new(exe)
                .args(["--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check", "--mute-audio", "--remote-debugging-port=0", "--remote-debugging-address=127.0.0.1"])
                .arg(format!("--user-data-dir={}", dir.display()))
                .arg("about:blank")
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
                .spawn()?;
            tie(&child);
            let start = Instant::now();
            loop {
                if let Some(p) = read() { break p; }
                if start.elapsed() > Duration::from_secs(10) { return Err(Error::Internal("the browser did not start".into())); }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    *g = Some((port, path.clone(), Instant::now()));
    CLOSER.call_once(|| { std::thread::spawn(close_when_idle); });
    Ok((port, path))
}

/// On Windows, put `child` in a job object that kills it when this process ends, however it ends; elsewhere do nothing, so
/// a browser left by a server that was killed is used again (or closed when idle) by the next server on the same home.
#[cfg(windows)]
fn tie(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::*;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() { return; }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32);
        AssignProcessToJobObject(job, child.as_raw_handle() as _);
    }
}

/// On Windows, put `child` in a job object that kills it when this process ends, however it ends; elsewhere do nothing, so
/// a browser left by a server that was killed is used again (or closed when idle) by the next server on the same home.
#[cfg(not(windows))]
fn tie(_child: &std::process::Child) {}

/// Every 15 s, close the browser kept for pictures once it has been idle for two minutes.
fn close_when_idle() {
    loop {
        std::thread::sleep(Duration::from_secs(15));
        let mut g = WARM.lock().unwrap_or_else(|e| e.into_inner());
        let Some((port, path, used)) = g.clone() else { continue };
        if used.elapsed() < IDLE { continue; }
        *g = None;
        if let Ok(mut ws) = Ws::connect(&format!("ws://127.0.0.1:{port}{path}")) { let _ = ws.send(&json!({"id": 1, "method": "Browser.close"})); }
    }
}

/// Take a PNG of `url` at `w`×`h` px in a new tab of the browser kept running for pictures, waiting for the page to load
/// (30 s at most), and close the tab; fails with Internal on any DevTools error.
fn warm_shot(exe: &Path, home: &Path, url: &str, w: u32, h: u32) -> Result<Vec<u8>> {
    let (port, _) = warm(exe, home)?;
    let base = format!("http://127.0.0.1:{port}");
    let tab: Value = ureq::put(&format!("{base}/json/new?about:blank")).timeout(Duration::from_secs(5)).call()
        .map_err(|e| Error::Internal(e.to_string()))?.into_json()?;
    let id = tab["id"].as_str().unwrap_or("").to_string();
    let run = || -> Result<Vec<u8>> {
        let mut ws = Ws::connect(tab["webSocketDebuggerUrl"].as_str().unwrap_or(""))?;
        let mut loaded = false;
        ws.call(1, "Emulation.setDeviceMetricsOverride", json!({"width": w, "height": h, "deviceScaleFactor": 1, "mobile": false}), "", &mut loaded)?;
        ws.call(2, "Page.enable", json!({}), "", &mut loaded)?;
        ws.call(3, "Page.navigate", json!({"url": url}), "Page.loadEventFired", &mut loaded)?;
        let start = Instant::now();
        while !loaded {
            if start.elapsed() > Duration::from_secs(30) { return Err(Error::Internal("the page did not load".into())); }
            if ws.recv()?["method"] == "Page.loadEventFired" { loaded = true; }
        }
        let r = ws.call(4, "Page.captureScreenshot", json!({"format": "png"}), "", &mut loaded)?;
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, r["data"].as_str().unwrap_or("")).map_err(|e| Error::Internal(e.to_string()))
    };
    let out = run();
    let _ = ureq::get(&format!("{base}/json/close/{id}")).timeout(Duration::from_secs(5)).call();
    out
}

/// Return the browser to run: the ANYFEEDBACK_CHROME path when set, otherwise the first Chrome, Chromium or Edge found in the
/// usual install places of this system (and, outside Windows and macOS, on the PATH); None when there is none.
pub fn browser() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ANYFEEDBACK_CHROME").filter(|v| !v.is_empty()) { return Some(PathBuf::from(p)); }
    let mut list: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for base in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os) {
            let b = PathBuf::from(base);
            list.push(b.join(r"Google\Chrome\Application\chrome.exe"));
            list.push(b.join(r"Microsoft\Edge\Application\msedge.exe"));
        }
    } else if cfg!(target_os = "macos") {
        for app in ["Google Chrome.app/Contents/MacOS/Google Chrome", "Chromium.app/Contents/MacOS/Chromium", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge"] {
            list.push(Path::new("/Applications").join(app));
        }
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for name in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge"] {
            list.extend(std::env::split_paths(&path).map(|d| d.join(name)));
        }
    }
    list.into_iter().find(|p| p.is_file())
}

/// Take a PNG picture of `url` in a `w`×`h` px window (each clamped to 100–4000) and write it to `out`, waiting for the page to
/// load; one picture at a time, each giving up after 30 s. When `keep` is true the picture comes from a tab of the browser
/// kept running for pictures (see `warm`); otherwise, or when that fails, it comes from a browser started for it alone with its profile in `home/chrome`; both
/// profiles stay apart from the person's own. Fails with NotFound when no browser is installed and with Internal when the browser makes no picture.
pub fn shot(home: &Path, url: &str, w: u32, h: u32, out: &Path, keep: bool) -> Result<()> {
    let exe = browser().ok_or_else(|| Error::NotFound("Chrome or Edge (set ANYFEEDBACK_CHROME)".into()))?;
    let (w, h) = (w.clamp(100, 4000), h.clamp(100, 4000));
    if let Some(d) = out.parent() { std::fs::create_dir_all(d)?; }
    let part = out.with_extension("part.png");
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::fs::remove_file(&part);
    if let Some(Ok(png)) = keep.then(|| warm_shot(&exe, home, url, w, h)) {
        std::fs::write(&part, png)?;
        std::fs::rename(&part, out)?;
        return Ok(());
    }
    let mut child = Command::new(exe)
        .args(["--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check", "--mute-audio"])
        .arg(format!("--user-data-dir={}", home.join("chrome").display()))
        .arg(format!("--window-size={w},{h}"))
        .arg(format!("--screenshot={}", part.display()))
        .arg(url)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(30) { let _ = child.kill(); let _ = child.wait(); break; }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !part.is_file() { return Err(Error::Internal("the browser made no picture".into())); }
    std::fs::rename(&part, out)?;
    Ok(())
}

/// Return the cached picture of the local page `src` (a path starting with /a/ or /f/) at revision `rev` in a `w`×`h` window,
/// taking it from the server at `port` when it is not in `home/shots` yet. Fails with Bad for any other `src`.
pub fn cached(home: &Path, port: u16, src: &str, rev: &str, w: u32, h: u32) -> Result<PathBuf> {
    if !(src.starts_with("/a/") || src.starts_with("/f/")) || src.contains("..") || src.contains("//") {
        return Err(Error::Bad("src must be a page of this server (/a/... or /f/...)".into()));
    }
    let key = format!("{:x}", Sha256::digest(format!("{src}\n{rev}\n{w}\n{h}")));
    let out = home.join("shots").join(format!("{}.png", &key[..24]));
    if !out.is_file() { shot(home, &format!("http://127.0.0.1:{port}{src}?r={}", percent_encoding::utf8_percent_encode(rev, percent_encoding::NON_ALPHANUMERIC)), w, h, &out, true)?; }
    Ok(out)
}
