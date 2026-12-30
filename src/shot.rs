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
const ALONE: Duration = Duration::from_secs(30);
const NARROWEST: u32 = 500;
static TURNS: [Mutex<Option<Kept>>; 4] = [const { Mutex::new(None) }; 4];
static TURN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static WARM: Mutex<Option<(u16, String, Instant)>> = Mutex::new(None);
static LIVE: Mutex<Option<(u16, String, Instant)>> = Mutex::new(None);
static LIVE_GPU: Mutex<Option<(u16, String, Instant)>> = Mutex::new(None);
static CLOSER: std::sync::Once = std::sync::Once::new();
const IDLE: Duration = Duration::from_secs(120);

/// Script every tab opened here runs before the page's own, see the file.
const CALM: &str = include_str!("calm.js");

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
    /// Internal when the connection closes or the message tells that the tab's process ended or the tab closed (`Inspector.enable` asks for it).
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
            if !fin { continue; }
            let v: Value = serde_json::from_slice(&msg).map_err(|e| Error::Internal(e.to_string()))?;
            if v["method"] == "Inspector.targetCrashed" || v["method"] == "Inspector.detached" { return Err(Error::Internal("the tab ended".into())); }
            return Ok(v);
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
/// itself after two idle minutes. Fails with Internal when it does not start within 30 s.
fn warm(exe: &Path, home: &Path) -> Result<(u16, String)> {
    kept(&WARM, exe, &home.join("chrome-warm"), &["--disable-gpu"])
}

/// Return the DevTools port and browser WebSocket path of the browser kept in `slot`, starting `exe` headless with the
/// extra arguments `extra` and its profile in `dir` when none answers (a browser left from an earlier run is used again).
/// Of two processes that start it at the same time, the second uses the browser of the first, which holds the profile and writes the port file.
/// The browser closes itself after two idle minutes. Fails with Internal when it does not start within 30 s.
fn kept(slot: &Mutex<Option<(u16, String, Instant)>>, exe: &Path, dir: &Path, extra: &[&str]) -> Result<(u16, String)> {
    let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
    let dir = dir.to_path_buf();
    let file = dir.join("DevToolsActivePort");
    let read = || -> Option<(u16, String)> {
        let t = std::fs::read_to_string(&file).ok()?;
        let mut l = t.lines();
        let port = l.next()?.trim().parse().ok()?;
        let path = l.next()?.trim().to_string();
        ureq::AgentBuilder::new().timeout_connect(Duration::from_millis(200)).timeout(Duration::from_secs(2)).build()
            .get(&format!("http://127.0.0.1:{port}/json/version")).call().ok()?;
        Some((port, path))
    };
    let (port, path) = match read() {
        Some(p) => p,
        None => {
            std::fs::create_dir_all(&dir)?;
            let mut cmd = Command::new(exe);
            cmd.args(["--headless=new", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check", "--mute-audio", "--remote-debugging-port=0", "--remote-debugging-address=127.0.0.1"])
                .args(extra)
                .arg(format!("--user-data-dir={}", dir.display()))
                .arg("about:blank")
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            spawn_tied(cmd)?;
            let start = Instant::now();
            loop {
                if let Some(p) = read() { break p; }
                if start.elapsed() > Duration::from_secs(30) { return Err(Error::Internal("the browser did not start".into())); }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    *g = Some((port, path.clone(), Instant::now()));
    CLOSER.call_once(|| { std::thread::spawn(close_when_idle); });
    Ok((port, path))
}

/// Most memory one process of a browser started here may hold, in bytes. Only Windows holds it to that: a tab that asks for more ends,
/// and the browser and its other tabs go on.
#[cfg(windows)]
const TAB_MEMORY: usize = 2 << 30;

/// Start `cmd` so that it ends when this process ends, however it ends: on Windows in the job object of this process, which kills it when
/// this process ends and holds each of its processes to TAB_MEMORY, on Linux with a parent-death signal (SIGKILL) set from a thread that lives as long as this process. On other
/// systems it is started plainly and outlives a killed server; the next server on the same home uses it again or closes it
/// when idle.
#[cfg(windows)]
fn spawn_tied(mut cmd: Command) -> std::io::Result<std::process::Child> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::*;
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = TAB_MEMORY;
        if !job.is_null() { SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32); }
        job as usize
    });
    let child = cmd.spawn()?;
    if job != 0 { unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _); } }
    Ok(child)
}

/// Start `cmd` so that it ends when this process ends, however it ends: on Windows in a job object that kills it when this
/// process ends, on Linux with a parent-death signal (SIGKILL) set from a thread that lives as long as this process. On other
/// systems it is started plainly and outlives a killed server; the next server on the same home uses it again or closes it
/// when idle.
#[cfg(target_os = "linux")]
fn spawn_tied(cmd: Command) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    use std::sync::{mpsc, OnceLock};
    type Job = (Command, mpsc::Sender<std::io::Result<std::process::Child>>);
    static SPAWNER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let tx = SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for (mut c, back) in rx {
                let parent = std::process::id() as libc::pid_t;
                unsafe {
                    c.pre_exec(move || {
                        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 { return Err(std::io::Error::last_os_error()); }
                        if libc::getppid() != parent { libc::_exit(0); }
                        Ok(())
                    });
                }
                let _ = back.send(c.spawn());
            }
        });
        tx
    });
    let (back, got) = mpsc::channel();
    tx.send((cmd, back)).map_err(|_| std::io::Error::other("the browser spawner stopped"))?;
    got.recv().map_err(|_| std::io::Error::other("the browser spawner stopped"))?
}

/// Start `cmd` so that it ends when this process ends, however it ends: on Windows in a job object that kills it when this
/// process ends, on Linux with a parent-death signal (SIGKILL) set from a thread that lives as long as this process. On other
/// systems it is started plainly and outlives a killed server; the next server on the same home uses it again or closes it
/// when idle.
#[cfg(not(any(windows, target_os = "linux")))]
fn spawn_tied(mut cmd: Command) -> std::io::Result<std::process::Child> {
    cmd.spawn()
}

/// Every 15 s, close each kept browser (for pictures and for `render`) once it has been idle for two minutes.
fn close_when_idle() {
    loop {
        std::thread::sleep(Duration::from_secs(15));
        for slot in [&WARM, &LIVE, &LIVE_GPU] {
            let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
            let Some((port, path, used)) = g.clone() else { continue };
            if used.elapsed() < IDLE { continue; }
            *g = None;
            if let Ok(mut ws) = Ws::connect(&format!("ws://127.0.0.1:{port}{path}")) { let _ = ws.send(&json!({"id": 1, "method": "Browser.close"})); }
        }
    }
}

/// Return the DevTools port and browser WebSocket path of the browser kept for `render` and `cast`, started as [`kept`]
/// starts it: with `gpu`, one drawing on the GPU with its profile in `home/chrome-live-gpu`; otherwise one drawing on the
/// CPU only with its profile in `home/chrome-live`.
fn live_browser(exe: &Path, home: &Path, gpu: bool) -> Result<(u16, String)> {
    if gpu { kept(&LIVE_GPU, exe, &home.join("chrome-live-gpu"), &[]) } else { kept(&LIVE, exe, &home.join("chrome-live"), &["--disable-gpu"]) }
}

/// Return the script run in a page before its picture. A page that cannot change on its own any more is ready once its fonts
/// are loaded, its images decoded and four frames drawn. Any other page (one with a script or an event attribute of its own, an
/// animation, an SVG animation, a GIF, media, a frame, a canvas, a lazy image or an image that does not decode) gets 300 ms, and
/// then every running animation and transition that ends is taken to its end
/// state, so entrance effects show finished, waits two frames, and repeats while that started new ones (an effect that begins
/// when another ends), ten rounds at most; then waits two frames for the result to be drawn. The scripts this server adds to
/// a page (`data-af`, and the bridge) do not count as its own. The promise gives true when the page may still change on its own.
pub fn settle() -> &'static str {
    r"(async () => {
  const two = (f) => requestAnimationFrame(() => requestAnimationFrame(f)), drawn = () => new Promise(two);
  const moves = () => document.getAnimations().length > 0 || document.fonts.status === 'loading';
  const wait = () => new Promise((ok) => { let n = 0; const round = () => { let left = 0; for (const a of document.getAnimations()) { if (a.playState === 'running' && a.effect && a.effect.getComputedTiming().iterations !== Infinity) { left++; try { a.finish(); } catch (e) {} } } if (left && ++n < 10) two(round); else two(ok); }; setTimeout(round, 300); });
  const alive = () => [...document.scripts].some((s) => !s.hasAttribute('data-af') && s.getAttribute('src') !== '/bridge.js')
    || document.querySelector(`iframe,frame,video,audio,canvas,object,embed,marquee,animate,animateTransform,animateMotion,set,[loading=lazy],img[src*='.gif' i],img[src^='data:image/gif' i]`)
    || [...document.querySelectorAll('*')].some((e) => e.getAttributeNames().some((n) => n.startsWith('on')));
  try {
    if (alive() || !document.body) { await wait(); return true; }
    document.body.getBoundingClientRect();
    await document.fonts.ready;
    const shown = await Promise.all([...document.images].map((i) => i.decode().then(() => true, () => !i.currentSrc)));
    if (shown.includes(false) || moves()) { await wait(); return true; }
    await drawn();
    await drawn();
    if (moves()) { await wait(); return true; }
    return false;
  } catch (e) { await wait(); return true; }
})()"
}

/// Wait until the page in `ws`, `w`×`h` px, stops changing on screen: pauses the animations that never end, then takes small pictures of it
/// QUIET_STEP apart until QUIET_SAME in a row equal the one before, or `most` has passed, so a page moved by its own scripts, a canvas or a video is
/// seen at rest, and one that never rests costs a known time. Return whether it came to rest. Fails with Internal on any DevTools error.
fn quiet(ws: &mut Ws, w: u32, h: u32, most: Duration) -> Result<bool> {
    let mut seen = true;
    ws.call(7, "Runtime.evaluate", json!({"expression": "for (const a of document.getAnimations()) if (a.effect && a.effect.getComputedTiming().iterations === Infinity) a.pause()"}), "", &mut seen)?;
    let small = json!({"format": "webp", "quality": 60, "optimizeForSpeed": true, "clip": {"x": 0, "y": 0, "width": w, "height": h, "scale": 0.25}});
    let (start, mut last, mut same) = (Instant::now(), String::new(), 0);
    while same < QUIET_SAME && start.elapsed() < most {
        let now = ws.call(8, "Page.captureScreenshot", small.clone(), "", &mut seen)?["data"].as_str().unwrap_or("").to_string();
        same = if now == last { same + 1 } else { 0 };
        last = now;
        if same < QUIET_SAME { std::thread::sleep(QUIET_STEP); }
    }
    Ok(same >= QUIET_SAME)
}
const QUIET_STEP: Duration = Duration::from_millis(120);
const QUIET_SAME: u32 = 2;
const QUIET_MAX: Duration = Duration::from_secs(4);
const QUIET_KNOWN: Duration = Duration::from_millis(400);

/// A tab kept open between pictures: the WebSocket path of its browser, its id and its DevTools connection.
struct Kept { browser: String, id: String, ws: Ws }

/// Take a picture of `url` at `w`×`h` px in a tab of the browser kept running for pictures, the one in `slot` when that browser still has it
/// or a new one in a window of its own, which keeps drawing beside the others, waiting for the page to load
/// (30 s at most), its entrance effects to end (see `settle`) and a page that may change on its own to stop moving (see `quiet`), except one held as a person left it (`?kept=`), which run as in a visible tab however many are open: a PNG at `scale` 1, otherwise a WebP (quality 85) scaled by `scale`.
/// With `reuse` a page that did not come to rest is remembered by its address (an empty `.moves` file in `home/shots`) and its next pictures wait QUIET_KNOWN only, and
/// the tab stays open in `slot` for the next picture, so its process starts once; without it, or when the picture fails, the tab is closed. With `cookies` (DevTools cookie parameters, see `cookies`) a new tab opens in a browser context of its own that holds only
/// those cookies, which is disposed of with every cookie when the picture is taken or fails, and by the browser itself when
/// this process ends first; without them it opens in the browser's default context. Fails with Bad when the browser refuses
/// the cookies (without naming them) and with Internal on any other DevTools error.
fn warm_shot(exe: &Path, home: &Path, url: &str, w: u32, h: u32, scale: f64, cookies: &[Value], reuse: bool, slot: &mut Option<Kept>) -> Result<Vec<u8>> {
    let (port, path) = warm(exe, home)?;
    let mut seen = false;
    let mut session = if cookies.is_empty() { None } else {
        let mut b = Ws::connect(&format!("ws://127.0.0.1:{port}{path}"))?;
        let ctx = b.call(1, "Target.createBrowserContext", json!({"disposeOnDetach": true}), "", &mut seen)?["browserContextId"].as_str().unwrap_or("").to_string();
        Some((b, ctx))
    };
    let kept = if cookies.is_empty() { slot.take().filter(|k| k.browser == path) } else { None };
    let (id, ws) = match kept { Some(k) => (k.id, Some(k.ws)), None => (String::new(), None) };
    let id = match session.as_mut() {
        None if ws.is_some() => id,
        None => {
            Ws::connect(&format!("ws://127.0.0.1:{port}{path}"))?
                .call(1, "Target.createTarget", json!({"url": "about:blank", "newWindow": true}), "", &mut seen)?["targetId"].as_str().unwrap_or("").to_string()
        }
        Some((b, ctx)) => {
            b.call(2, "Storage.setCookies", json!({"cookies": cookies, "browserContextId": ctx}), "", &mut seen)
                .map_err(|_| Error::Bad("the browser refused the cookies of the session file".into()))?;
            b.call(3, "Target.createTarget", json!({"url": "about:blank", "browserContextId": ctx}), "", &mut seen)?["targetId"].as_str().unwrap_or("").to_string()
        }
    };
    let run = || -> Result<(Vec<u8>, Ws)> {
        let (new, mut loaded) = (ws.is_none(), false);
        let mut ws = match ws { Some(w) => w, None => Ws::connect(&format!("ws://127.0.0.1:{port}/devtools/page/{id}"))? };
        if new { ws.call(9, "Inspector.enable", json!({}), "", &mut loaded)?; }
        ws.call(1, "Emulation.setDeviceMetricsOverride", json!({"width": w, "height": h, "deviceScaleFactor": 1, "mobile": false}), "", &mut loaded)?;
        ws.call(6, "Emulation.setFocusEmulationEnabled", json!({"enabled": true}), "", &mut loaded)?;
        ws.call(2, "Page.enable", json!({}), "", &mut loaded)?;
        if new { ws.call(10, "Page.addScriptToEvaluateOnNewDocument", json!({"source": CALM}), "", &mut loaded)?; }
        ws.call(3, "Page.navigate", json!({"url": url}), "Page.loadEventFired", &mut loaded)?;
        let start = Instant::now();
        while !loaded {
            if start.elapsed() > Duration::from_secs(30) { return Err(Error::Internal("the page did not load".into())); }
            if ws.recv()?["method"] == "Page.loadEventFired" { loaded = true; }
        }
        let alive = ws.call(5, "Runtime.evaluate", json!({"awaitPromise": true, "returnByValue": true, "expression": settle()}), "", &mut loaded)?;
        if alive["result"]["value"] != false && !url.contains("?kept=") {
            let moves = home.join("shots").join(format!("{:x}.moves", Sha256::digest(url)));
            let known = reuse && moves.is_file();
            if !quiet(&mut ws, w, h, if known { QUIET_KNOWN } else { QUIET_MAX })? && reuse && !known { let _ = std::fs::write(&moves, b""); }
        }
        let how = if scale < 1.0 { json!({"format": "webp", "quality": 85, "clip": {"x": 0, "y": 0, "width": w, "height": h, "scale": scale}}) } else { json!({"format": "png"}) };
        let r = ws.call(4, "Page.captureScreenshot", how, "", &mut loaded)?;
        let img = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, r["data"].as_str().unwrap_or("")).map_err(|e| Error::Internal(e.to_string()))?;
        Ok((img, ws))
    };
    let out = run();
    match (session.as_mut(), out) {
        (Some((b, ctx)), out) => { b.call(4, "Target.disposeBrowserContext", json!({"browserContextId": ctx}), "", &mut seen)?; out.map(|o| o.0) }
        (None, Ok((img, ws))) if reuse => { *slot = Some(Kept { browser: path, id, ws }); Ok(img) }
        (None, out) => { close_tab(port, &id); out.map(|o| o.0) }
    }
}

/// Read the cookies of `state`, the text of a Playwright storageState file, as DevTools cookie parameters: each keeps its
/// name, value, domain, path, secure, httpOnly and sameSite, and its expiry unless it is a session cookie, so it is sent
/// only to the domain the file names; a cookie with no domain is left out, and so is the file's localStorage. Fails with Bad,
/// without quoting the file, when it is not such a file.
pub fn cookies(state: &str) -> Result<Vec<Value>> {
    let v: Value = serde_json::from_str(state).map_err(|_| Error::Bad("the session file is not a storageState JSON".into()))?;
    let list = v["cookies"].as_array().ok_or_else(|| Error::Bad("the session file has no cookies list".into()))?;
    Ok(list.iter().filter(|c| c["domain"].as_str().is_some_and(|d| !d.is_empty()) && c["name"].is_string()).map(|c| {
        let mut p = json!({"name": c["name"], "value": c["value"].as_str().unwrap_or(""), "domain": c["domain"], "path": c["path"].as_str().unwrap_or("/"),
                           "secure": c["secure"].as_bool().unwrap_or(false), "httpOnly": c["httpOnly"].as_bool().unwrap_or(false)});
        if let Some(s) = c["sameSite"].as_str().filter(|s| ["Strict", "Lax", "None"].contains(s)) { p["sameSite"] = json!(s); }
        if let Some(e) = c["expires"].as_f64().filter(|e| *e > 0.0) { p["expires"] = json!(e); }
        p
    }).collect())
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

/// Take a picture of `url` in a `w`×`h` px window (each clamped to 100–4000) and write it to `out`, waiting for the page to
/// load, each giving up after 30 s. When `keep` is true the picture comes from a tab of the browser
/// kept running for pictures (see `warm`), up to four tabs at a time, each left open for the next picture of this process with `reuse` and closed without it, as a PNG at `scale` 1 and a WebP scaled by `scale` below 1, and
/// once more in a new tab when the first fails within ALONE; otherwise, or when that
/// fails, it is a PNG at full size from a browser started for it alone with its profile in `home/chrome`, one at a time, in what the first failure left of ALONE; both profiles stay
/// apart from the person's own. A window narrower than NARROWEST gets no picture from that last one, which would cut the page on the right. `cookies` (see `cookies`) are loaded for this picture only, in a browser context of its own
/// (see `warm_shot`); with any, the picture always comes from the kept browser and its failure is returned. Fails with NotFound
/// when no browser is installed and with Internal when the browser makes no picture or would cut it.
pub fn shot(home: &Path, url: &str, w: u32, h: u32, scale: f64, out: &Path, keep: bool, reuse: bool, cookies: &[Value]) -> Result<()> {
    let exe = browser().ok_or_else(|| Error::NotFound("Chrome or Edge (set ANYFEEDBACK_CHROME)".into()))?;
    let (w, h) = (w.clamp(100, 4000), h.clamp(100, 4000));
    if let Some(d) = out.parent() { std::fs::create_dir_all(d)?; }
    let turn = TURN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = out.with_extension(format!("{}-{turn}.part.png", std::process::id()));
    let mut left = ALONE;
    if keep || !cookies.is_empty() {
        let mut slot = TURNS.iter().find_map(|t| t.try_lock().ok()).unwrap_or_else(|| TURNS[turn % TURNS.len()].lock().unwrap_or_else(|e| e.into_inner()));
        let start = Instant::now();
        let mut take = || warm_shot(&exe, home, url, w, h, scale, cookies, reuse, &mut slot);
        let made = take().or_else(|e| {
            left = ALONE.saturating_sub(start.elapsed());
            if left.is_zero() { Err(e) } else { take() }
        });
        match made {
            Ok(png) => {
                std::fs::write(&part, png)?;
                std::fs::rename(&part, out)?;
                return Ok(());
            }
            Err(e) if !cookies.is_empty() => return Err(e),
            Err(e) if w < NARROWEST || left.is_zero() => return Err(e),
            Err(_) => {}
        }
    }
    if w < NARROWEST { return Err(Error::Internal(format!("a browser window narrower than {NARROWEST} px would cut the page"))); }
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut cmd = Command::new(exe);
    cmd.args(["--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check", "--mute-audio"])
        .arg(format!("--user-data-dir={}", home.join("chrome").display()))
        .arg(format!("--window-size={w},{h}"))
        .arg(format!("--screenshot={}", part.display()))
        .arg(url)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = spawn_tied(cmd)?;
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > left { let _ = child.kill(); let _ = child.wait(); break; }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !part.is_file() { return Err(Error::Internal("the browser made no picture".into())); }
    std::fs::rename(&part, out)?;
    Ok(())
}

/// Take a picture of `url` at `w`×`h` px (each clamped to 100–4000) for a comparison and write it to `out`, a PNG at full size: always in a tab
/// of its own of the browser kept running for pictures (see `warm_shot`), so two pictures never differ by how they were taken, and once more in another
/// when that fails. Fails with NotFound when no browser is installed and with Internal when the second one fails too.
pub fn same_way(home: &Path, url: &str, w: u32, h: u32, out: &Path) -> Result<()> {
    let exe = browser().ok_or_else(|| Error::NotFound("Chrome or Edge (set ANYFEEDBACK_CHROME)".into()))?;
    let take = || warm_shot(&exe, home, url, w.clamp(100, 4000), h.clamp(100, 4000), 1.0, &[], false, &mut None);
    std::fs::write(out, take().or_else(|_| take())?)?;
    Ok(())
}

/// Accept `src`, the address of a page of this server as it was sent, only in the exact forms of one: `/a/<artboard>`, `/a/<artboard>/v/<version>`,
/// `/a/check/<canvas>/<artboard>` (the pictures of a check) or `/f/<canvas>/<file>`, with or without a query. The file is read as a browser reads it, and
/// again until nothing in it is encoded any more: a step "." or "..", an empty one, a backslash or a control character at any depth fails with Bad, as anything else does.
pub fn page_src(src: &str) -> Result<()> {
    static EXACT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^/(?:a/(?:check/[a-z0-9]+/[a-z0-9-]+|[a-z0-9]+(?:/v/[0-9]+)?)|f/[a-z0-9]+/([^?#]+))(?:\?[^#\s\\]*)?$").unwrap());
    let bad = || Error::Bad("src must be a page of this server (/a/... or /f/...)".into());
    let found = EXACT.captures(src).ok_or_else(bad)?;
    let mut file = found.get(1).map_or(String::new(), |m| m.as_str().to_string());
    while !file.is_empty() {
        if file.contains('\\') || file.chars().any(char::is_control) || file.split('/').any(|s| s.is_empty() || s == "." || s == "..") { return Err(bad()); }
        let next = percent_encoding::percent_decode_str(&file).decode_utf8_lossy().into_owned();
        if next == file { break; }
        file = next;
    }
    Ok(())
}

/// Return the id a picture of the page `src` belongs to, the start of its file name: the artboard, the canvas for a file of a flow, or the canvas and `-check` for the pictures of a check.
fn owner(src: &str) -> String {
    let mut steps = src.split(['/', '?']).skip(1);
    match (steps.next(), steps.next()) {
        (Some("a"), Some("check")) => format!("{}-check", steps.next().unwrap_or_default()),
        (_, id) => id.unwrap_or_default().to_string(),
    }
}

/// Remove from `home/shots` the pictures of the artboards and canvases `ids` (see `owner`), those of their checks included.
pub fn forget(home: &Path, ids: &[String]) {
    for f in std::fs::read_dir(home.join("shots")).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.split_once('-').is_some_and(|(id, _)| ids.iter().any(|i| i == id)) { let _ = std::fs::remove_file(f.path()); }
    }
}

/// Bring `home/shots` down to three quarters of `most` bytes when it holds more, removing the oldest files first; the pictures of a check (see `owner`), which
/// cannot be taken again, always stay.
pub fn trim(home: &Path, most: u64) {
    let mut all: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(home.join("shots")).into_iter().flatten().flatten()
        .filter_map(|f| { let m = f.metadata().ok()?; m.is_file().then_some((m.modified().ok()?, m.len(), f.path())) }).collect();
    let mut total: u64 = all.iter().map(|f| f.1).sum();
    if total <= most { return; }
    all.sort();
    for (_, len, path) in all {
        if total <= most / 4 * 3 { break; }
        if path.file_name().is_some_and(|n| n.to_string_lossy().contains("-check-")) { continue; }
        if std::fs::remove_file(&path).is_ok() { total -= len; }
    }
}

/// Most bytes of pictures kept in `home/shots`.
pub const SHOTS_MOST: u64 = 1 << 30;

/// Return the file in `home/shots` that holds the picture of the local page `src` (see `page_src`) at revision
/// `rev` in a `w`×`h` window at `scale` (clamped to 0.05–1), whether or not it exists yet, named after what it belongs to (see `owner`); one named without
/// that is renamed here;
/// the name starts from `version` of how pictures settle, SETTLED now (see `settle` and `quiet`) and SETTLED - 1 before it, so each version keeps its own pictures.
/// Fails with Bad for any other `src`.
fn shot_file(home: &Path, version: u32, src: &str, rev: &str, w: u32, h: u32, scale: f64) -> Result<PathBuf> {
    page_src(src)?;
    let scale = if scale.is_finite() { scale.clamp(0.05, 1.0) } else { 1.0 };
    let key = format!("{:x}", Sha256::digest(if scale < 1.0 { format!("{version}\n{src}\n{rev}\n{w}\n{h}\n{scale}") } else { format!("{version}\n{src}\n{rev}\n{w}\n{h}") }));
    let name = format!("{}.{}", &key[..24], if scale < 1.0 { "webp" } else { "png" });
    let out = home.join("shots").join(format!("{}-{name}", owner(src)));
    if !out.is_file() { let _ = std::fs::rename(home.join("shots").join(name), &out); }
    Ok(out)
}

const SETTLED: u32 = 4;

/// Return the cached picture of the local page `src` (a path starting with /a/ or /f/) at revision `rev` in a `w`×`h` window
/// at `scale` (clamped to 0.05–1, see `shot` for the format), taking it from the server at `port` when it is not in
/// `home/shots` yet, which removes the one of the version before (see `shot_file`). Fails with Bad for any other `src`.
pub fn cached(home: &Path, port: u16, src: &str, rev: &str, w: u32, h: u32, scale: f64) -> Result<PathBuf> {
    let out = shot_file(home, SETTLED, src, rev, w, h, scale)?;
    if !out.is_file() {
        shot(home, &format!("http://127.0.0.1:{port}{src}{}r={}", if src.contains('?') { '&' } else { '?' }, percent_encoding::utf8_percent_encode(rev, percent_encoding::NON_ALPHANUMERIC)), w, h, scale, &out, true, true, &[])?;
        let _ = std::fs::remove_file(shot_file(home, SETTLED - 1, src, rev, w, h, scale)?);
    }
    Ok(out)
}

/// Return the cached picture of the local page `src` at revision `rev` in a `w`×`h` window at `scale` (see `cached`) and
/// whether it is of the version before (see `shot_file`), which serves until a new one is taken, or None
/// when none is cached. Fails with Bad for a `src` that is not a page of this server.
pub fn stored(home: &Path, src: &str, rev: &str, w: u32, h: u32, scale: f64) -> Result<Option<(PathBuf, bool)>> {
    for version in [SETTLED, SETTLED - 1] {
        let out = shot_file(home, version, src, rev, w, h, scale)?;
        if out.is_file() { return Ok(Some((out, version != SETTLED))); }
    }
    Ok(None)
}

/// Cache `img`, a JPEG, WebP or PNG picture taken elsewhere (from the page a person saw, see `/api/kept`), as the picture of the local page `src` at
/// revision `rev` in a `w`×`h` window at `scale` (see `cached`), replacing the one cached before. Fails with Bad when `src` is
/// not a page of this server or `img` is none of those formats, and with TooLarge above 8 MB.
pub fn keep(home: &Path, src: &str, rev: &str, w: u32, h: u32, scale: f64, img: &[u8]) -> Result<()> {
    let out = shot_file(home, SETTLED, src, rev, w, h, scale)?;
    let known = img.starts_with(b"\xFF\xD8\xFF") || img.starts_with(b"\x89PNG") || (img.len() > 12 && &img[..4] == b"RIFF" && &img[8..12] == b"WEBP");
    if !known { return Err(Error::Bad("the picture must be a JPEG, WebP or PNG".into())); }
    if img.len() > 8 << 20 { return Err(Error::TooLarge); }
    std::fs::create_dir_all(home.join("shots"))?;
    let part = out.with_extension("part");
    std::fs::write(&part, img)?;
    std::fs::rename(&part, &out)?;
    let _ = std::fs::remove_file(shot_file(home, SETTLED - 1, src, rev, w, h, scale)?);
    Ok(())
}

struct Tab {
    ws: Ws,
    port: u16,
    id: String,
    next: u64,
    used: Instant,
}

static TABS: Mutex<Vec<((String, u32, u32), std::sync::Arc<Mutex<Tab>>)>> = Mutex::new(Vec::new());
static TAB_CLOSER: std::sync::Once = std::sync::Once::new();
const TAB_IDLE: Duration = Duration::from_secs(60);
const TABS_MOST: usize = 12;

/// Make room for one more in `all`, the tabs kept open by `render` or by `cast`: while TABS_MOST or more are there, take out the one used longest ago that is
/// not in use, as `used` tells (None while in use), and return them, for the caller to close.
fn make_room<K, T>(all: &mut Vec<(K, T)>, used: impl Fn(&T) -> Option<Instant>) -> Vec<T> {
    let mut out = Vec::new();
    while all.len() >= TABS_MOST {
        let Some((i, _)) = all.iter().enumerate().filter_map(|(i, (_, t))| Some((i, used(t)?))).min_by_key(|x| x.1) else { break };
        out.push(all.remove(i).1);
    }
    out
}

impl Tab {
    /// Send command `method` with `params` and return its result, skipping the events that arrive before it; fails with
    /// Internal when DevTools answers with an error or the connection breaks.
    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let mut seen = false;
        self.ws.call(self.next, method, params, "", &mut seen)
    }
}

/// Close the tab `id` of the browser at DevTools port `port`, also one that no longer answers, whose process ends with it.
fn close_tab(port: u16, id: &str) {
    let _ = ureq::get(&format!("http://127.0.0.1:{port}/json/close/{id}")).timeout(Duration::from_secs(5)).call();
}

/// Open `url` in a new tab of the browser kept for `render` and `cast` (see `live_browser`, which `gpu` is passed to) with a `w`×`h` px viewport, focus and
/// running animations as a visible tab has, wait for its load event and its fonts (30 s at most) and return the tab;
/// fails with Internal on any DevTools error, with the tab closed.
fn open_tab(exe: &Path, home: &Path, url: &str, w: u32, h: u32, gpu: bool) -> Result<Tab> {
    let (port, _) = live_browser(exe, home, gpu)?;
    let tab: Value = ureq::put(&format!("http://127.0.0.1:{port}/json/new?about:blank")).timeout(Duration::from_secs(5)).call()
        .map_err(|e| Error::Internal(e.to_string()))?.into_json()?;
    let id = tab["id"].as_str().unwrap_or("").to_string();
    load_tab(tab["webSocketDebuggerUrl"].as_str().unwrap_or(""), port, &id, url, w, h).inspect_err(|_| close_tab(port, &id))
}

/// Connect to the new tab `id` at its DevTools address `ws` and open `url` in it as `open_tab` tells; the tab stays open when this fails.
fn load_tab(ws: &str, port: u16, id: &str, url: &str, w: u32, h: u32) -> Result<Tab> {
    let mut t = Tab { ws: Ws::connect(ws)?, port, id: id.to_string(), next: 0, used: Instant::now() };
    t.call("Emulation.setDeviceMetricsOverride", json!({"width": w, "height": h, "deviceScaleFactor": 1, "mobile": false}))?;
    t.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true}))?;
    t.call("Inspector.enable", json!({}))?;
    t.call("Page.enable", json!({}))?;
    t.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": CALM}))?;
    t.call("Page.setWebLifecycleState", json!({"state": "active"}))?;
    t.next += 1;
    let mut loaded = false;
    t.ws.call(t.next, "Page.navigate", json!({"url": url}), "Page.loadEventFired", &mut loaded)?;
    let start = Instant::now();
    while !loaded {
        if start.elapsed() > Duration::from_secs(30) { return Err(Error::Internal("the page did not load".into())); }
        if t.ws.recv()?["method"] == "Page.loadEventFired" { loaded = true; }
    }
    t.call("Runtime.evaluate", json!({"expression": "document.fonts.ready.then(() => 1)", "awaitPromise": true}))?;
    Ok(t)
}

/// Every 15 s, close the tabs kept by `render` and by `cast` that went unused for a minute.
fn close_idle_tabs() {
    loop {
        std::thread::sleep(Duration::from_secs(15));
        let mut gone = Vec::new();
        CASTS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, c)| {
            if c.used.lock().unwrap_or_else(|e| e.into_inner()).elapsed() < TAB_IDLE { return true; }
            gone.push(c.id.clone());
            false
        });
        TABS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, t)| {
            let Ok(t) = t.try_lock() else { return true };
            if t.used.elapsed() < TAB_IDLE { return true; }
            gone.push(t.id.clone());
            false
        });
        for slot in [&LIVE, &LIVE_GPU] {
            let Some(port) = slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|w| w.0) else { continue };
            for id in &gone { close_tab(port, id); }
        }
    }
}

/// Picture of the local page `src` (a path starting with /a/ or /f/) as Chrome draws it now, from a tab of the browser
/// kept for it (see `live_browser`) that stays open, with its animations running, while asked for at least once a minute (one
/// tab per `src`, `w` and `h`, TABS_MOST at most, the one used longest ago giving way). The entrance effects of a page are taken to their end when its tab opens (see `settle`), so no picture shows
/// them halfway; an animation that never ends keeps running. The tab's viewport is `w`×`h` px (each clamped to 100–20000) and the picture covers the
/// rectangle `clip` (x, y, width, height in CSS px of the page, the whole viewport when none) at `scale` device pixels
/// per CSS px (clamped to 0.05–4), as JPEG at quality 90 when `jpeg` is true and PNG otherwise. Returns the picture and
/// whether the page runs animations right now. A tab whose browser went away is opened again once. Fails with Bad for
/// any other `src`, NotFound when no browser is installed and Internal on any DevTools error.
pub fn render(home: &Path, port: u16, src: &str, w: u32, h: u32, clip: Option<(f64, f64, f64, f64)>, scale: f64, jpeg: bool) -> Result<(Vec<u8>, bool)> {
    page_src(src)?;
    let exe = browser().ok_or_else(|| Error::NotFound("Chrome or Edge (set ANYFEEDBACK_CHROME)".into()))?;
    let (w, h, scale) = (w.clamp(100, 20000), h.clamp(100, 20000), scale.clamp(0.05, 4.0));
    let key = (src.to_string(), w, h);
    TAB_CLOSER.call_once(|| { std::thread::spawn(close_idle_tabs); });
    if let Some(g) = LIVE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { g.2 = Instant::now(); }
    let (x, y, cw, ch) = clip.unwrap_or((0.0, 0.0, w as f64, h as f64));
    let mut params = json!({"format": if jpeg { "jpeg" } else { "png" }, "optimizeForSpeed": true, "clip": {"x": x, "y": y, "width": cw, "height": ch, "scale": scale}});
    if jpeg { params["quality"] = json!(90); }
    for attempt in 0..2 {
        let found = TABS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key).map(|(_, t)| t.clone());
        let tab = match found {
            Some(t) => t,
            None => {
                let mut t = open_tab(&exe, home, &format!("http://127.0.0.1:{port}{src}"), w, h, false)?;
                t.call("Runtime.evaluate", json!({"awaitPromise": true, "expression": settle()})).inspect_err(|_| close_tab(t.port, &t.id))?;
                let t = std::sync::Arc::new(Mutex::new(t));
                let mut all = TABS.lock().unwrap_or_else(|e| e.into_inner());
                let gone = make_room(&mut all, |t| t.try_lock().ok().map(|t| t.used));
                all.push((key.clone(), t.clone()));
                drop(all);
                for g in gone { let g = g.lock().unwrap_or_else(|e| e.into_inner()); close_tab(g.port, &g.id); }
                t
            }
        };
        let mut t = tab.lock().unwrap_or_else(|e| e.into_inner());
        t.used = Instant::now();
        let shot = t.call("Page.captureScreenshot", params.clone()).and_then(|r| {
            let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, r["data"].as_str().unwrap_or("")).map_err(|e| Error::Internal(e.to_string()))?;
            let busy = t.call("Runtime.evaluate", json!({"expression": "document.getAnimations().some(a => a.playState === 'running')", "returnByValue": true}))?;
            Ok((png, busy["result"]["value"].as_bool().unwrap_or(false)))
        });
        let e = match shot { Ok(v) => return Ok(v), Err(e) => e };
        close_tab(t.port, &t.id);
        drop(t);
        TABS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(k, o)| *k != key || !std::sync::Arc::ptr_eq(o, &tab));
        if attempt == 1 { return Err(e); }
    }
    unreachable!()
}

const STYLE_PROPS: [&str; 26] = ["display", "position", "box-sizing", "width", "height", "margin", "padding", "gap", "flex-direction", "flex-wrap",
    "justify-content", "align-items", "grid-template-columns", "color", "background-color", "background-image", "font-family", "font-size",
    "font-weight", "line-height", "letter-spacing", "text-align", "border", "border-radius", "box-shadow", "opacity"];

/// Evaluate the JavaScript expression `expr` in the page `url` with a `w`×`h` px viewport and return its value; see `evaluate_at`.
pub fn evaluate(home: &Path, url: &str, w: u32, h: u32, expr: &str) -> Result<Value> {
    Ok(evaluate_at(home, url, &[(w, h)], expr)?.remove(0))
}

/// Evaluate the JavaScript expression `expr` in the page `url`, opened with a viewport of each of `sizes` in px in turn (each side clamped to 100–20000)
/// in one new tab of the browser kept for `render` that is closed afterwards, and return its value at each as JSON, or that of the
/// promise it gives. A first attempt that fails on a DevTools error or timeout is made once more in a new tab. Fails with
/// NotFound when no browser is installed and Internal when both attempts fail or the expression throws.
pub fn evaluate_at(home: &Path, url: &str, sizes: &[(u32, u32)], expr: &str) -> Result<Vec<Value>> {
    let sizes: Vec<(u32, u32)> = sizes.iter().map(|(w, h)| ((*w).clamp(100, 20000), (*h).clamp(100, 20000))).collect();
    let exe = browser().ok_or_else(|| Error::NotFound("Chrome or Edge (set ANYFEEDBACK_CHROME)".into()))?;
    let attempt = || -> Result<Vec<Value>> {
        let mut t = open_tab(&exe, home, url, sizes[0].0, sizes[0].1, false)?;
        let got = sizes.iter().enumerate().map(|(i, (w, h))| {
            if i > 0 { t.call("Emulation.setDeviceMetricsOverride", json!({"width": w, "height": h, "deviceScaleFactor": 1, "mobile": false}))?; }
            t.call("Runtime.evaluate", json!({"expression": expr, "returnByValue": true, "awaitPromise": true}))
        }).collect();
        close_tab(t.port, &t.id);
        got
    };
    attempt().or_else(|_| attempt())?.into_iter().map(|got| {
        if !got["exceptionDetails"].is_null() { return Err(Error::Internal(got["exceptionDetails"]["exception"]["description"].as_str().unwrap_or("the page threw").into())); }
        Ok(got["result"]["value"].clone())
    }).collect()
}

/// Computed style of the element `selector` picks in the local page `src` (a path starting with /a/ or /f/), as Chrome draws
/// it in a new tab of the browser kept for `render` with a `w`×`h` px viewport (each clamped to 100–20000), closed afterwards:
/// an object of the properties display, position, box-sizing, width, height, margin, padding, gap, flex-direction, flex-wrap,
/// justify-content, align-items, grid-template-columns, color, background-color, background-image, font-family, font-size,
/// font-weight, line-height, letter-spacing, text-align, border, border-radius, box-shadow and opacity whose value is not one
/// of none, normal, auto, 0px, static, visible, rgba(0, 0, 0, 0) or empty, plus `box`, its rectangle "x y width height" in
/// CSS px. A first attempt that fails on a DevTools error or timeout is made once more in a new tab. Fails with Bad for any
/// other `src`, NotFound when no browser is installed or the selector picks nothing there, and Internal when DevTools
/// fails both times.
pub fn computed(home: &Path, port: u16, src: &str, w: u32, h: u32, selector: &str) -> Result<Value> {
    page_src(src)?;
    let expr = format!("(() => {{ let e = null; try {{ e = document.querySelector({}); }} catch (x) {{ return null; }} if (!e) return null; \
        const c = getComputedStyle(e), r = e.getBoundingClientRect(), o = {{}}; \
        for (const k of {}) {{ const v = c.getPropertyValue(k).trim(); if (v && !['none', 'normal', 'auto', '0px', 'static', 'visible', 'rgba(0, 0, 0, 0)'].includes(v)) o[k] = v; }} \
        o.box = [r.left, r.top, r.width, r.height].map(Math.round).join(' '); return o; }})()", json!(selector), json!(STYLE_PROPS));
    let v = evaluate(home, &format!("http://127.0.0.1:{port}{src}"), w, h, &expr)?;
    if v.is_null() { return Err(Error::NotFound(format!("no element matches {selector:?} in the page as Chrome draws it"))); }
    Ok(v)
}

struct Cast {
    out: Mutex<Ws>,
    latest: Mutex<(u64, Vec<u8>)>,
    fresh: std::sync::Condvar,
    view: Mutex<Option<(f64, f64, f64, f64, f64)>>,
    valid_from: std::sync::atomic::AtomicU64,
    next: std::sync::atomic::AtomicU64,
    ended: std::sync::atomic::AtomicBool,
    id: String,
    used: Mutex<Instant>,
}

static CASTS: Mutex<Vec<((String, u32, u32, bool), std::sync::Arc<Cast>)>> = Mutex::new(Vec::new());
const CAST_WAIT: Duration = Duration::from_millis(250);

impl Cast {
    /// Send command `method` with `params` without waiting for its answer, which the reading thread drops.
    fn send(&self, method: &str, params: Value) -> Result<()> {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.out.lock().unwrap_or_else(|e| e.into_inner()).send(&json!({"id": id, "method": method, "params": params}))
    }
}

/// Open `url` as [`open_tab`] does and start the thread that reads the tab's screencast frames: each frame is
/// acknowledged and kept, decoded, as the latest with the next sequence number, waking those waiting in [`cast`]; when the
/// tab's process ends, its connection breaks or nobody holds the cast any more, the thread marks the cast `ended`, closes the tab and ends.
fn open_cast(exe: &Path, home: &Path, url: &str, w: u32, h: u32, gpu: bool) -> Result<std::sync::Arc<Cast>> {
    let t = open_tab(exe, home, url, w, h, gpu)?;
    let (mut reader, port, tab) = (Ws(t.ws.0.try_clone()?), t.port, t.id.clone());
    reader.0.set_read_timeout(None)?;
    let c = std::sync::Arc::new(Cast {
        out: Mutex::new(t.ws),
        latest: Mutex::new((0, Vec::new())),
        fresh: std::sync::Condvar::new(),
        view: Mutex::new(None),
        valid_from: std::sync::atomic::AtomicU64::new(u64::MAX),
        next: std::sync::atomic::AtomicU64::new(t.next + 1),
        ended: std::sync::atomic::AtomicBool::new(false),
        id: t.id,
        used: Mutex::new(Instant::now()),
    });
    let me = std::sync::Arc::downgrade(&c);
    std::thread::spawn(move || {
        while let Ok(v) = reader.recv() {
            if v["method"] != "Page.screencastFrame" { continue; }
            let Some(c) = me.upgrade() else { break };
            let _ = c.send("Page.screencastFrameAck", json!({"sessionId": v["params"]["sessionId"]}));
            let Ok(img) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, v["params"]["data"].as_str().unwrap_or("")) else { continue };
            let mut l = c.latest.lock().unwrap_or_else(|e| e.into_inner());
            *l = (l.0 + 1, img);
            c.fresh.notify_all();
        }
        if let Some(c) = me.upgrade() { c.ended.store(true, std::sync::atomic::Ordering::Relaxed); }
        close_tab(port, &tab);
    });
    Ok(c)
}

/// The latest frame Chrome streams of the local page `src` (a path starting with /a/ or /f/), laid out in a `w`×`h` px
/// viewport (each clamped to 100–20000), showing the rectangle `clip` (x, y, width, height in CSS px of the page) at
/// `scale` device pixels per CSS px (clamped to 0.05–4), as JPEG. One tab per `src`, `w` and `h` stays open and streams
/// while asked for at least once a minute; a new `clip` or `scale` moves its visible area, and frames from before the
/// move are not given. Waits up to `CAST_WAIT` for a frame newer than `since` and returns it with its sequence number,
/// or none when the page did not change in that time. With `gpu` the tab draws on the GPU, otherwise on the CPU only. A tab that ended, or whose browser went away, is opened again, its frames numbered on from `since`. Fails with
/// Bad for any other `src`, NotFound when no browser is installed and Internal on any DevTools error.
pub fn cast(home: &Path, port: u16, src: &str, w: u32, h: u32, clip: (f64, f64, f64, f64), scale: f64, since: u64, gpu: bool) -> Result<Option<(Vec<u8>, u64)>> {
    page_src(src)?;
    let exe = browser().ok_or_else(|| Error::NotFound("Chrome or Edge (set ANYFEEDBACK_CHROME)".into()))?;
    let (w, h, scale) = (w.clamp(100, 20000), h.clamp(100, 20000), scale.clamp(0.05, 4.0));
    let key = (src.to_string(), w, h, gpu);
    TAB_CLOSER.call_once(|| { std::thread::spawn(close_idle_tabs); });
    if let Some(g) = if gpu { &LIVE_GPU } else { &LIVE }.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { g.2 = Instant::now(); }
    for attempt in 0..2 {
        let found = {
            let mut all = CASTS.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|(_, c)| !c.ended.load(std::sync::atomic::Ordering::Relaxed));
            all.iter().find(|(k, _)| *k == key).map(|(_, c)| c.clone())
        };
        let c = match found {
            Some(c) => c,
            None => {
                let c = open_cast(&exe, home, &format!("http://127.0.0.1:{port}{src}"), w, h, gpu)?;
                c.latest.lock().unwrap_or_else(|e| e.into_inner()).0 += since;
                let mut all = CASTS.lock().unwrap_or_else(|e| e.into_inner());
                let gone = make_room(&mut all, |c| Some(*c.used.lock().unwrap_or_else(|e| e.into_inner())));
                all.push((key.clone(), c.clone()));
                drop(all);
                let port = if gpu { &LIVE_GPU } else { &LIVE }.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|w| w.0);
                for (g, p) in gone.iter().flat_map(|g| port.map(|p| (g, p))) { close_tab(p, &g.id); }
                c
            }
        };
        *c.used.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        let want = (clip.0, clip.1, clip.2, clip.3, scale);
        let moved = {
            let mut v = c.view.lock().unwrap_or_else(|e| e.into_inner());
            let moved = *v != Some(want);
            *v = Some(want);
            moved
        };
        let sent = if moved {
            c.valid_from.store(c.latest.lock().unwrap_or_else(|e| e.into_inner()).0 + 1, std::sync::atomic::Ordering::Relaxed);
            let (cw, ch) = ((clip.2 * scale).ceil().max(1.0), (clip.3 * scale).ceil().max(1.0));
            c.send("Emulation.setDeviceMetricsOverride", json!({"width": w, "height": h, "deviceScaleFactor": 1, "mobile": false, "viewport": {"x": clip.0, "y": clip.1, "width": clip.2, "height": clip.3, "scale": scale}}))
                .and_then(|_| c.send("Page.stopScreencast", json!({})))
                .and_then(|_| c.send("Page.startScreencast", json!({"format": "jpeg", "quality": 85, "maxWidth": cw, "maxHeight": ch, "everyNthFrame": 2})))
        } else { Ok(()) };
        if let Err(e) = sent {
            CASTS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, o)| !std::sync::Arc::ptr_eq(o, &c));
            if attempt == 1 { return Err(e); }
            continue;
        }
        let floor = since.max(c.valid_from.load(std::sync::atomic::Ordering::Relaxed).saturating_sub(1));
        let l = c.latest.lock().unwrap_or_else(|e| e.into_inner());
        let (l, _) = c.fresh.wait_timeout_while(l, CAST_WAIT, |l| l.0 <= floor).unwrap_or_else(|e| e.into_inner());
        return Ok((l.0 > floor).then(|| (l.1.clone(), l.0)));
    }
    unreachable!()
}

struct Bits<'a> { d: &'a [u8], pos: usize }

impl Bits<'_> {
    /// Read `n` bits, least significant first, as DEFLATE packs them; fails with `Bad` past the end of the data.
    fn get(&mut self, n: u32) -> Result<u32> {
        let mut v = 0;
        for i in 0..n {
            let byte = *self.d.get(self.pos / 8).ok_or_else(|| Error::Bad("truncated picture data".into()))?;
            v |= (((byte >> (self.pos % 8)) & 1) as u32) << i;
            self.pos += 1;
        }
        Ok(v)
    }

    /// Decode one symbol of the canonical Huffman code given by `counts` (codes per length) and `symbols` (in code order).
    fn sym(&mut self, counts: &[i32; 16], symbols: &[u16]) -> Result<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for count in counts.iter().skip(1) {
            code |= self.get(1)? as i32;
            if code - count < first { return Ok(symbols[(index + code - first) as usize]); }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::Bad("bad picture data".into()))
    }
}

/// Build the canonical Huffman code (codes per length, symbols in code order) of the code `lengths`.
fn huff(lengths: &[u8]) -> ([i32; 16], Vec<u16>) {
    let mut counts = [0i32; 16];
    for &l in lengths { counts[l as usize] += 1; }
    counts[0] = 0;
    let mut symbols = Vec::new();
    for len in 1..16u8 { for (s, &l) in lengths.iter().enumerate() { if l == len { symbols.push(s as u16); } } }
    (counts, symbols)
}

/// Inflate the zlib stream `data` (RFC 1950 around RFC 1951 DEFLATE) and return its bytes; fails with `Bad` on broken data.
fn inflate(data: &[u8]) -> Result<Vec<u8>> {
    const LBASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const LEXT: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
    const DBASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    const DEXT: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
    let bad = || Error::Bad("bad picture data".into());
    let mut b = Bits { d: data, pos: 16 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = b.get(1)?;
        match b.get(2)? {
            0 => {
                b.pos = b.pos.div_ceil(8) * 8;
                let n = b.get(16)? as usize;
                b.get(16)?;
                let at = b.pos / 8;
                out.extend_from_slice(data.get(at..at + n).ok_or_else(bad)?);
                b.pos += n * 8;
            }
            kind @ (1 | 2) => {
                let (lit, dist) = if kind == 1 {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    (huff(&l), huff(&[5u8; 30]))
                } else {
                    let (nlen, ndist, ncode) = (b.get(5)? as usize + 257, b.get(5)? as usize + 1, b.get(4)? as usize + 4);
                    let mut cl = [0u8; 19];
                    for &i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].iter().take(ncode) { cl[i] = b.get(3)? as u8; }
                    let (cc, cs) = huff(&cl);
                    let mut lens = Vec::with_capacity(nlen + ndist);
                    while lens.len() < nlen + ndist {
                        let (v, n) = match b.sym(&cc, &cs)? {
                            s @ 0..=15 => (s as u8, 1),
                            16 => (*lens.last().ok_or_else(bad)?, 3 + b.get(2)? as usize),
                            17 => (0, 3 + b.get(3)? as usize),
                            _ => (0, 11 + b.get(7)? as usize),
                        };
                        lens.extend(std::iter::repeat_n(v, n));
                    }
                    (huff(&lens[..nlen]), huff(&lens[nlen..nlen + ndist]))
                };
                loop {
                    let s = b.sym(&lit.0, &lit.1)? as usize;
                    if s < 256 { out.push(s as u8); continue; }
                    if s == 256 { break; }
                    let i = s - 257;
                    let len = *LBASE.get(i).ok_or_else(bad)? as usize + b.get(LEXT[i] as u32)? as usize;
                    let d = b.sym(&dist.0, &dist.1)? as usize;
                    let back = *DBASE.get(d).ok_or_else(bad)? as usize + b.get(DEXT[d] as u32)? as usize;
                    if back > out.len() { return Err(bad()); }
                    let from = out.len() - back;
                    for k in 0..len { out.push(out[from + k]); }
                }
            }
            _ => return Err(bad()),
        }
        if last == 1 { return Ok(out); }
    }
}

/// Return the CRC-32 (IEEE) of `data`, as PNG chunks carry it.
fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &x in data {
        c ^= x as u32;
        for _ in 0..8 { c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; }
    }
    !c
}

/// Decode the 8-bit, non-interlaced PNG `data` (gray, gray with alpha, RGB, RGBA or palette) and return its width, height and
/// pixels as RGBA bytes, row by row; fails with `Bad` for anything else.
pub fn png_read(data: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") { return Err(Error::Bad("not a PNG".into())); }
    let (mut pos, mut idat, mut pal, mut head) = (8, Vec::new(), Vec::new(), [0u8; 13]);
    while pos + 8 <= data.len() {
        let n = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let body = data.get(pos + 8..pos + 8 + n).ok_or_else(|| Error::Bad("truncated PNG".into()))?;
        match &data[pos + 4..pos + 8] {
            b"IHDR" => head.copy_from_slice(&body[..13]),
            b"PLTE" => pal = body.to_vec(),
            b"IDAT" => idat.extend_from_slice(body),
            _ => {}
        }
        pos += n + 12;
    }
    let (w, h) = (u32::from_be_bytes(head[0..4].try_into().unwrap()) as usize, u32::from_be_bytes(head[4..8].try_into().unwrap()) as usize);
    let (depth, kind, lace) = (head[8], head[9], head[12]);
    let chans = match kind { 0 | 3 => 1, 2 => 3, 4 => 2, 6 => 4, _ => 0 };
    if depth != 8 || lace != 0 || chans == 0 { return Err(Error::Bad("only 8-bit non-interlaced PNG pictures are read".into())); }
    let raw = inflate(&idat)?;
    let stride = w * chans;
    if raw.len() < h * (stride + 1) { return Err(Error::Bad("truncated PNG".into())); }
    let (mut out, mut prev) = (Vec::with_capacity(w * h * 4), vec![0u8; stride]);
    for y in 0..h {
        let f = raw[y * (stride + 1)];
        let mut row = raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)].to_vec();
        for i in 0..stride {
            let a = if i >= chans { row[i - chans] as i32 } else { 0 };
            let (b, c) = (prev[i] as i32, if i >= chans { prev[i - chans] as i32 } else { 0 });
            let add = match f {
                1 => a, 2 => b, 3 => (a + b) / 2,
                4 => { let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs()); if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c } }
                _ => 0,
            };
            row[i] = (row[i] as i32 + add) as u8;
        }
        for x in 0..w {
            let p = &row[x * chans..(x + 1) * chans];
            match kind {
                3 => { let i = p[0] as usize * 3; out.extend_from_slice(pal.get(i..i + 3).unwrap_or(&[0, 0, 0])); out.push(255); }
                6 => out.extend_from_slice(p),
                2 => { out.extend_from_slice(p); out.push(255); }
                4 => out.extend_from_slice(&[p[0], p[0], p[0], p[1]]),
                _ => out.extend_from_slice(&[p[0], p[0], p[0], 255]),
            }
        }
        prev = row;
    }
    Ok((w, h, out))
}

/// Encode `rgba`, `w`×`h` pixels as RGBA bytes row by row, as a PNG (stored, uncompressed DEFLATE blocks) and return it.
pub fn png_write(w: usize, h: usize, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(h * (w * 4 + 1));
    for y in 0..h { raw.push(0); raw.extend_from_slice(&rgba[y * w * 4..(y + 1) * w * 4]); }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = if raw.is_empty() { vec![&[][..]] } else { raw.chunks(65535).collect() };
    for (i, part) in blocks.iter().enumerate() {
        z.push((i + 1 == blocks.len()) as u8);
        z.extend_from_slice(&(part.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(part.len() as u16)).to_le_bytes());
        z.extend_from_slice(part);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &x in &raw { s1 = (s1 + x as u32) % 65521; s2 = (s2 + s1) % 65521; }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut head = Vec::new();
    head.extend_from_slice(&(w as u32).to_be_bytes());
    head.extend_from_slice(&(h as u32).to_be_bytes());
    head.extend_from_slice(&[8, 6, 0, 0, 0]);
    for (tag, body) in [(&b"IHDR"[..], &head[..]), (b"IDAT", &z[..]), (b"IEND", &[][..])] {
        png.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let mut c = tag.to_vec();
        c.extend_from_slice(body);
        png.extend_from_slice(&c);
        png.extend_from_slice(&crc32(&c).to_be_bytes());
    }
    png
}

/// Compare the PNG pictures `approved` and `delivered` pixel by pixel and return the fraction of pixels that differ (a channel
/// apart by more than 16, or a pixel only one picture has when their sizes differ), writing to `out` a PNG with the approved
/// picture on the left and the delivered one on the right, its differing pixels tinted red.
pub fn compare(approved: &[u8], delivered: &[u8], out: &Path) -> Result<f64> {
    let ((aw, ah, a), (bw, bh, b)) = (png_read(approved)?, png_read(delivered)?);
    let (w, h) = (aw.max(bw), ah.max(bh));
    let (mut pic, mut bad) = (vec![0u8; w * 2 * h * 4], 0usize);
    const WHITE: [u8; 4] = [255; 4];
    for y in 0..h {
        for x in 0..w {
            let pa = (x < aw && y < ah).then(|| &a[(y * aw + x) * 4..(y * aw + x) * 4 + 4]);
            let pb = (x < bw && y < bh).then(|| &b[(y * bw + x) * 4..(y * bw + x) * 4 + 4]);
            let differs = match (pa, pb) { (Some(p), Some(q)) => (0..3).any(|i| p[i].abs_diff(q[i]) > 16), _ => true };
            bad += differs as usize;
            let o = (y * w * 2 + x) * 4;
            pic[o..o + 4].copy_from_slice(pa.unwrap_or(&WHITE));
            let q = pb.unwrap_or(&WHITE);
            let r = if differs { [((q[0] as u16 + 255) / 2) as u8, q[1] / 2, q[2] / 2, 255] } else { [q[0], q[1], q[2], q[3]] };
            pic[o + w * 4..o + w * 4 + 4].copy_from_slice(&r);
        }
    }
    if let Some(d) = out.parent() { std::fs::create_dir_all(d)?; }
    std::fs::write(out, png_write(w * 2, h, &pic))?;
    Ok(if w * h == 0 { 0.0 } else { bad as f64 / (w * h) as f64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_taken_only_of_the_exact_address_of_a_page() {
        for ok in ["/a/ab1", "/a/ab1/v/2", "/a/ab1?vh=900", "/a/ab1?kept=00ff", "/a/check/c1/new-b", "/f/c1/screens/a.html", "/f/c1/screens/Nova%20tela.html?r=2", "/f/c1/50%25.html"] { assert!(page_src(ok).is_ok(), "{ok}"); }
        for no in ["/api/inbox", "/a/", "/a/ab1/x", "/a/../api/inbox", "/a/%2e%2e/api/inbox", "/a/%252e%252e/api/inbox", "/f/c1/../../api/inbox", "/f/c1/%2e%2e/%2E%2e/api/inbox?chat=x&mark=1", "/f/c1/.%2e/x",
                   "/f/c1/%252e%252e/x", "/f/c1/a%2f..%2fb", "/f/c1/a%5cb", "/f/c1/a\\b", "/f/c1//x", "/f/c1/x#y", "/f/c1/x%00", "//evil/a/ab1", "http://x/a/ab1", "/a/ab1?x\n"] { assert!(page_src(no).is_err(), "{no}"); }
    }

    #[test]
    fn pictures_are_named_after_their_owner_forgotten_with_it_and_trimmed_by_age() {
        let home = std::env::temp_dir().join(format!("anyfeedback-shots-{}", rand::random::<u64>()));
        let shots = home.join("shots");
        std::fs::create_dir_all(&shots).unwrap();
        let img = [b"\xFF\xD8\xFF".as_slice(), &[0u8; 997]].concat();
        for src in ["/a/one", "/a/one/v/2", "/f/two/screens/a.html", "/a/check/two/a", "/a/three"] { keep(&home, src, "1", 100, 100, 0.5, &img).unwrap(); std::thread::sleep(Duration::from_millis(15)); }
        let named = shot_file(&home, SETTLED, "/a/three", "1", 100, 100, 0.5).unwrap();
        let plain = shots.join(named.file_name().unwrap().to_string_lossy().split_once('-').unwrap().1);
        std::fs::rename(&named, &plain).unwrap();
        assert!(stored(&home, "/a/three", "1", 100, 100, 0.5).unwrap().is_some() && !plain.exists());
        let left = || { let mut l: Vec<String> = std::fs::read_dir(&shots).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().split('-').next().unwrap().to_string()).collect(); l.sort(); l };
        trim(&home, 5000);
        assert_eq!(left().len(), 5);
        trim(&home, 4000);
        assert_eq!(left(), ["three", "two", "two"]);
        trim(&home, 0);
        assert_eq!(left(), ["two"], "the pictures of a check stay");
        forget(&home, &["two".into()]);
        assert!(left().is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn the_tab_used_longest_ago_gives_way_and_one_in_use_stays() {
        let start = Instant::now();
        let mut all: Vec<(usize, Option<Instant>)> = (0..TABS_MOST).map(|i| (i, (i != 0).then(|| start + Duration::from_secs(i as u64)))).collect();
        assert_eq!(make_room(&mut all, |t| *t).len(), 1);
        assert!(all.len() == TABS_MOST - 1 && all[0].0 == 0 && all[1].0 == 2);
        assert!(make_room(&mut all, |t| *t).is_empty());
    }

    #[test]
    fn compare_counts_differing_pixels_and_draws_them_side_by_side() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-cmp-{}", rand::random::<u64>()));
        let a = [255u8; 16];
        let mut b = [255u8; 16];
        b[12..15].fill(0);
        let (pa, pb) = (png_write(2, 2, &a), png_write(2, 2, &b));
        assert_eq!(png_read(&pa).unwrap(), (2, 2, a.to_vec()));
        assert_eq!(compare(&pa, &pa, &dir.join("same.png")).unwrap(), 0.0);
        assert_eq!(compare(&pa, &pb, &dir.join("sbs.png")).unwrap(), 0.25);
        let (w, h, px) = png_read(&std::fs::read(dir.join("sbs.png")).unwrap()).unwrap();
        assert_eq!((w, h, &px[(4 + 3) * 4..(4 + 3) * 4 + 4]), (4, 2, &[127u8, 0, 0, 255][..]));
        assert_eq!(compare(&pa, &png_write(1, 2, &[255u8; 8]), &dir.join("x.png")).unwrap(), 0.5);
        let fixed = [120u8, 218, 99, 96, 96, 0, 0, 0, 3, 0, 1];
        assert_eq!(inflate(&fixed).unwrap(), vec![0, 0, 0]);
    }

    #[test]
    fn a_kept_picture_is_found_again_and_other_data_is_refused() {
        let home = std::env::temp_dir().join(format!("anyfeedback-keep-{}", rand::random::<u64>()));
        assert!(stored(&home, "/a/x", "1", 1100, 900, 0.5).unwrap().is_none());
        keep(&home, "/a/x", "1", 1100, 900, 0.5, b"\xFF\xD8\xFFjpeg").unwrap();
        let (p, old) = stored(&home, "/a/x", "1", 1100, 900, 0.5).unwrap().unwrap();
        assert!(!old);
        assert_eq!(std::fs::read(p).unwrap(), b"\xFF\xD8\xFFjpeg");
        assert!(stored(&home, "/a/x", "2", 1100, 900, 0.5).unwrap().is_none());
        assert!(keep(&home, "/a/x", "1", 1100, 900, 0.5, b"<html>").is_err());
        assert!(keep(&home, "https://x", "1", 1100, 900, 0.5, b"\xFF\xD8\xFF").is_err());
    }

    #[test]
    fn a_picture_of_the_version_before_serves_until_a_new_one_is_kept() {
        let home = std::env::temp_dir().join(format!("anyfeedback-old-{}", rand::random::<u64>()));
        let before = shot_file(&home, SETTLED - 1, "/a/x", "1", 1100, 900, 0.5).unwrap();
        std::fs::create_dir_all(home.join("shots")).unwrap();
        std::fs::write(&before, b"old").unwrap();
        assert_eq!(stored(&home, "/a/x", "1", 1100, 900, 0.5).unwrap().unwrap(), (before.clone(), true));
        keep(&home, "/a/x", "1", 1100, 900, 0.5, b"\xFF\xD8\xFFjpeg").unwrap();
        assert!(!stored(&home, "/a/x", "1", 1100, 900, 0.5).unwrap().unwrap().1 && !before.is_file());
    }

    #[test]
    fn a_picture_that_would_be_cut_is_refused() {
        if browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-narrow-{}", rand::random::<u64>()));
        let out = home.join("a.png");
        assert!(shot(&home, "data:text/html,x", NARROWEST - 1, 844, 1.0, &out, false, false, &[]).unwrap_err().to_string().contains("cut"));
        assert!(!out.exists());
    }

    #[test]
    fn a_page_that_changes_after_it_loads_keeps_its_time_to_settle() {
        if browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-alive-{}", rand::random::<u64>()));
        let look = format!("{}.then(() => document.getElementById('m').textContent)", settle());
        for page in ["<b id=m>old</b><script>setTimeout(() => { m.textContent = 'new' }, 150)</script>", "<body onload=\"setTimeout(() => { m.textContent = 'new' }, 150)\"><b id=m>old</b>"] {
            assert_eq!(evaluate(&home, &format!("data:text/html,{page}"), 300, 200, &look).unwrap(), "new", "{page}");
        }
        assert_eq!(evaluate(&home, "data:text/html,<b id=m>old</b>", 300, 200, &look).unwrap(), "old");
    }

    #[test]
    fn a_filtered_svg_inside_another_in_a_box_that_scrolls_gets_its_picture() {
        let Some(exe) = browser() else { return };
        let home = std::env::temp_dir().join(format!("anyfeedback-calm-{}", rand::random::<u64>()));
        let page = "data:text/html,<style>svg{filter:blur(1px)}.row{overflow-x:auto}</style><div class=row><button><svg><svg><rect width=8 height=6 opacity=.5 /><rect y=12 width=8 height=6 /></svg></svg></button><p style='width:900px'>text</p></div>";
        warm_shot(&exe, &home, page, 390, 844, 1.0, &[], false, &mut None).unwrap();
        let read = "new Promise((ok) => setTimeout(() => ok(getComputedStyle(document.querySelector('svg svg')).overflow), 500))";
        let narrow = page.replace(".row{overflow-x:auto}", "@media(max-width:600px){.row{overflow-x:auto}}");
        assert_eq!(evaluate_at(&home, &narrow, &[(1440, 900), (390, 844)], read).unwrap(), ["hidden", "visible"]);
        assert_eq!(evaluate(&home, &page.replace("svg{", "div{"), 390, 844, read).unwrap(), "hidden", "a page outside that case is drawn as it is");
    }

    #[test]
    fn a_picture_for_a_comparison_fails_rather_than_come_from_another_browser() {
        if browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-same-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&home).unwrap();
        same_way(&home, "data:text/html,<body style=background:green>", 390, 300, &home.join("a.png")).unwrap();
        assert_eq!(&std::fs::read(home.join("a.png")).unwrap()[16..24], &[0, 0, 1, 134, 0, 0, 1, 44]);
        assert!(same_way(&home, "chrome://crash", 390, 300, &home.join("b.png")).is_err());
        assert!(!home.join("b.png").exists() && !home.join("chrome").exists());
    }

    #[test]
    fn a_cast_whose_tab_ended_goes_on_in_another() {
        if browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-cast-{}", rand::random::<u64>()));
        let port = pages();
        let next = |since: u64| {
            let start = Instant::now();
            loop {
                if let Some((_, n)) = cast(&home, port, "/a/moving", 300, 200, (0.0, 0.0, 300.0, 200.0), 1.0, since, false).unwrap() { return n; }
                assert!(start.elapsed() < Duration::from_secs(20), "no frame after {since}");
            }
        };
        let seen = next(0) + 1000;
        let first = CASTS.lock().unwrap().iter().find(|(k, _)| k.0 == "/a/moving").unwrap().1.clone();
        first.send("Page.navigate", json!({"url": "chrome://crash"})).unwrap();
        while !first.ended.load(std::sync::atomic::Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(20)); }
        assert!(next(seen) > seen);
        assert!(CASTS.lock().unwrap().iter().all(|(_, c)| !std::sync::Arc::ptr_eq(c, &first)));
    }

    #[test]
    fn a_tab_that_fails_to_open_is_closed() {
        let Some(exe) = browser() else { return };
        let home = std::env::temp_dir().join(format!("anyfeedback-closed-{}", rand::random::<u64>()));
        let (port, _) = live_browser(&exe, &home, false).unwrap();
        let tabs = || ureq::get(&format!("http://127.0.0.1:{port}/json")).call().unwrap().into_json::<Vec<Value>>().unwrap().iter().filter(|t| t["type"] == "page").count();
        let before = tabs();
        assert!(open_tab(&exe, &home, "chrome://crash", 300, 200, false).is_err());
        let start = Instant::now();
        while tabs() > before && start.elapsed() < Duration::from_secs(5) { std::thread::sleep(Duration::from_millis(50)); }
        assert_eq!(tabs(), before);
    }

    #[cfg(windows)]
    #[test]
    fn a_tab_that_takes_too_much_memory_ends_and_the_browser_goes_on() {
        if browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-cap-{}", rand::random::<u64>()));
        let take = "(() => { const a = []; try { for (;;) a.push(new Uint8Array(1 << 26).fill(1)); } catch { for (let n = 0; ; n++) a.push(Array(1 << 17).fill(n)); } })()";
        assert!(evaluate(&home, "data:text/html,x", 300, 200, take).unwrap_err().to_string().contains("the tab ended"));
        assert_eq!(evaluate(&home, "data:text/html,x", 300, 200, "1 + 1").unwrap(), 2);
    }

    /// Serve on a new local port the pages of the sharp picture test, chosen by the path of the request line, and return the
    /// port: `/a/entrance` has a 4 s entrance animation, `/a/endless` an animation without end and any other path one that
    /// restarts whenever it finishes. Each connection is answered on its own thread.
    fn pages() -> u16 {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || for s in server.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut line = String::new();
                let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(&s), &mut line);
                let body = if line.contains("/a/entrance") { "<body style='margin:0;animation:x 4s linear forwards'><style>@keyframes x{from{background:#f00}to{background:#0f0}}</style>" }
                    else if line.contains("/a/moving") { "<body><script>let n = 0; setInterval(() => document.body.style.background = n++ % 2 ? '#0f0' : '#00f', 100)</script>" }
                    else if line.contains("/a/endless") { "<body style='margin:0;background:#0f0'><style>@keyframes s{to{rotate:360deg}}</style><i style='position:fixed;right:0;bottom:0;width:9px;height:9px;animation:s 1s infinite'></i>" }
                    else { "<body style='margin:0;background:#0f0'><script>const go=()=>{document.body.animate([{opacity:1},{opacity:1}],60000).onfinish=go};go()</script>" };
                let _ = std::io::Write::write_all(&mut s, format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            });
        });
        port
    }

    #[test]
    fn a_page_of_the_sharp_picture_test_is_served_while_another_connection_stays_silent() {
        let port = pages();
        let _silent = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        std::io::Write::write_all(&mut s, b"GET /a/warm HTTP/1.1\r\n\r\n").unwrap();
        let mut got = String::new();
        std::io::Read::read_to_string(&mut s, &mut got).unwrap();
        assert!(got.starts_with("HTTP/1.1 200"), "{got}");
    }

    #[test]
    fn a_sharp_picture_asked_as_the_page_opens_shows_its_entrance_finished_and_never_waits_for_one_without_end() {
        if browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-sharp-{}", rand::random::<u64>()));
        let port = pages();
        render(&home, port, "/a/warm", 300, 200, None, 1.0, false).unwrap();
        for page in ["/a/entrance", "/a/endless", "/a/again"] {
            let start = Instant::now();
            let (png, _) = render(&home, port, page, 300, 200, None, 1.0, false).unwrap();
            assert!(start.elapsed() < Duration::from_secs(10), "{page}: {:?}", start.elapsed());
            assert_eq!(png_read(&png).unwrap().2[..3], [0, 255, 0], "{page}");
        }
    }

    #[test]
    fn settling_finishes_an_entrance_effect_that_the_end_of_another_starts() {
        let Some(exe) = browser() else { return };
        let home = std::env::temp_dir().join(format!("anyfeedback-settle-{}", rand::random::<u64>()));
        let (port, _) = warm(&exe, &home).unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let tab: Value = ureq::put(&format!("{base}/json/new?about:blank")).call().unwrap().into_json().unwrap();
        let mut ws = Ws::connect(tab["webSocketDebuggerUrl"].as_str().unwrap()).unwrap();
        let mut seen = false;
        let page = "data:text/html,<div id=m style='width:50px;height:50px;background:red'></div><script>m.animate([{transform: 'scale(.9)'}, {transform: 'none'}], 2000).onfinish = () => m.animate([{opacity: 0}, {opacity: 1}], 5000)</script>";
        ws.call(1, "Page.enable", json!({}), "", &mut seen).unwrap();
        ws.call(2, "Page.navigate", json!({"url": page}), "Page.loadEventFired", &mut seen).unwrap();
        while !seen { if ws.recv().unwrap()["method"] == "Page.loadEventFired" { seen = true; } }
        ws.call(3, "Runtime.evaluate", json!({"awaitPromise": true, "expression": settle()}), "", &mut seen).unwrap();
        let r = ws.call(4, "Runtime.evaluate", json!({"returnByValue": true, "expression": "getComputedStyle(m).opacity"}), "", &mut seen).unwrap();
        let _ = ureq::get(&format!("{base}/json/close/{}", tab["id"].as_str().unwrap())).call();
        assert_eq!(r["result"]["value"], "1");
    }
}
