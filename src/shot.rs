use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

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
/// load; one picture at a time, each giving up after 30 s. The browser keeps its profile in `home/chrome`, apart from the
/// person's own. Fails with NotFound when no browser is installed and with Internal when the browser makes no picture.
pub fn shot(home: &Path, url: &str, w: u32, h: u32, out: &Path) -> Result<()> {
    let exe = browser().ok_or_else(|| Error::NotFound("Chrome or Edge (set ANYFEEDBACK_CHROME)".into()))?;
    let (w, h) = (w.clamp(100, 4000), h.clamp(100, 4000));
    if let Some(d) = out.parent() { std::fs::create_dir_all(d)?; }
    let part = out.with_extension("part.png");
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::fs::remove_file(&part);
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
    if !out.is_file() { shot(home, &format!("http://127.0.0.1:{port}{src}?r={}", percent_encoding::utf8_percent_encode(rev, percent_encoding::NON_ALPHANUMERIC)), w, h, &out)?; }
    Ok(out)
}
