#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use anyfeedback::server::is_newer;
use anyfeedback::Error;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

static WAITING: AtomicUsize = AtomicUsize::new(0);
static PORT: AtomicU16 = AtomicU16::new(0);
static ASKED: Mutex<Option<String>> = Mutex::new(None);

static TURN: AtomicU64 = AtomicU64::new(0);

const LINGER: Duration = Duration::from_secs(30);

const REST: &str = r#"(() => {
  const typed = (d) => [...d.querySelectorAll('textarea, input')].some((e) => /^(textarea|text|url|email)$/.test(e.type) && e.value.trim() && e.value !== e.defaultValue)
    || !!d.querySelector('[contenteditable]:not([contenteditable="false"]), .att > *');
  return [...document.querySelectorAll('iframe')].some((f) => typed(f.contentDocument) || (f.contentWindow.unsent && f.contentWindow.unsent())) ? null : location.hash;
})()"#;

struct Place {
    path: String,
    frame: Option<(PhysicalPosition<i32>, PhysicalSize<u32>, bool)>,
}

static PLACE: Mutex<Option<Place>> = Mutex::new(None);

/// Starts AnyFeedback as a desktop app: uses the AnyFeedback server already recorded in the state directory (`ANYFEEDBACK_HOME`,
/// else `~/.anyfeedback`) when it answers, else serves it inside this process; opens its home page in a window, always inside
/// the server's frame page (`/app#<path>`, a full-window frame, so a touchpad's scroll and pinch reach every part of a page as
/// they reach a frame, which the webview does not do for its top page) (created only when it is first asked for when
/// started with `--hidden`, as the system does at login; the page always stays at 100%: the webview's zoom and pinch stay on,
/// so a touchpad pinch reaches the page as Ctrl+wheel events, which the canvas turns into its own zoom, while the webview
/// honours the viewport meta tag of each page, which every page sets to a scale of exactly 1, so the pinch cannot scale the
/// interface; Ctrl+wheel and Ctrl+plus, minus and zero are cancelled in every frame, and any pinch scale left on the page is
/// set back to 100% (see `capture`)) and adds a tray icon that counts the agents' questions waiting for a
/// person (see `watch`, which keeps that count in `WAITING`). Closing the window hides it to the tray and, after a while, frees
/// its memory (see `rest`); the server goes on. Starting the app again brings the window forward; links to other sites open in the default browser. While no server can be reached or started, the
/// window says it is starting and keeps trying (see `open_when_served`). An argument holding an AnyFeedback address (`http://127.0.0.1:<any port>/c/<id>`, as `anyfeedback
/// open-canvas` passes it) opens that path of the server instead of the home page, also when the app already runs: the running
/// window goes there and comes forward; while it is still starting, the last address asked for is the one it opens. On start the app records where it is installed in `app.json` of the state directory
/// (`{"exe": <path of this executable>}`), so the CLI can open canvases in it. Started after an update that did not happen (see
/// `update_failed`), it says so in a dialog and removes the `installing` file the setup may have left in the state directory.
fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(move |app, args, _cwd| {
            match target(&args) {
                Some(p) => bring(app, Some(p)),
                None => show(app),
            }
        }))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .setup(move |app| {
            record();
            let args: Vec<String> = std::env::args().collect();
            if let Some(tag) = update_failed(&args, env!("CARGO_PKG_VERSION")) {
                let _ = std::fs::remove_file(anyfeedback::home().join("installing"));
                let v = env!("CARGO_PKG_VERSION");
                warn(if portuguese() {
                    format!("A atualização para {tag} não terminou. Você continua na versão {v}.\n\nBaixe o instalador em {RELEASES}")
                } else {
                    format!("The update to {tag} did not finish. You are still on version {v}.\n\nDownload the setup from {RELEASES}")
                });
            }
            if !args.iter().any(|a| a == "--hidden") {
                build(app.handle(), target(&args))?;
            }
            open_when_served(app.handle().clone());
            tray(app.handle())?;
            let handle = app.handle().clone();
            std::thread::spawn(move || watch(handle));
            Ok(())
        })
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
                rest(w.app_handle());
            }
        })
        .build(tauri::generate_context!())
        .expect("anyfeedback app")
        .run(|_, e| {
            if let RunEvent::ExitRequested { code: None, api, .. } = e {
                api.prevent_exit();
            }
        });
}

/// Creates the window on the path `path` of the server, else on the page the last window let go showed, else on the home page,
/// with the position and size of that window when they are still on a screen. While no server answers yet, the path is left in
/// `ASKED` for `open_when_served`. The window shows at once, empty, while its page loads.
fn build(app: &AppHandle, path: Option<String>) -> tauri::Result<WebviewWindow> {
    let last = PLACE.lock().unwrap_or_else(|e| e.into_inner()).take();
    let path = path.or_else(|| last.as_ref().map(|p| p.path.clone())).unwrap_or_else(|| "/".into());
    let frame = last.and_then(|p| p.frame).and_then(|f| {
        let on = app.monitor_from_point(f64::from(f.0.x + 40), f64::from(f.0.y + 10)).ok().flatten()?;
        Some((f, on.scale_factor()))
    });
    let size = frame.map_or((1440.0, 900.0), |((_, s, _), scale)| (f64::from(s.width) / scale, f64::from(s.height) / scale));
    let mut win = WebviewWindowBuilder::new(app, "main", WebviewUrl::External("about:blank".parse().map_err(|_| tauri::Error::WindowNotFound)?))
        .title(format!("AnyFeedback {}", app.package_info().version))
        .inner_size(size.0, size.1)
        .min_inner_size(800.0, 560.0)
        .zoom_hotkeys_enabled(true)
        .background_color(tauri::window::Color(11, 11, 15, 255))
        .additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --blink-settings=viewportEnabled=true,viewportMetaEnabled=true")
        .initialization_script_for_all_frames(
            "addEventListener('wheel', (e) => { if (e.ctrlKey) e.preventDefault(); }, { passive: false, capture: true });
             addEventListener('keydown', (e) => { if ((e.ctrlKey || e.metaKey) && /^(Equal|Minus|Digit0|NumpadAdd|NumpadSubtract|Numpad0)$/.test(e.code)) e.preventDefault(); }, true);
             if (window === top) addEventListener('DOMContentLoaded', () => { const m = document.querySelector('meta[name=viewport]') || document.head.appendChild(Object.assign(document.createElement('meta'), { name: 'viewport' })); if (!/maximum-scale=1/.test(m.content)) m.content = 'width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no'; });
             if (window === top && window.chrome && chrome.webview) visualViewport.addEventListener('resize', () => { if (visualViewport.scale !== 1) chrome.webview.postMessage(JSON.stringify({ anyfeedback: 'unpinch' })); });",
        )
        .on_navigation(move |u| {
            let local = u.host_str() == Some("127.0.0.1") && u.port() == Some(PORT.load(Ordering::Relaxed));
            if !local && matches!(u.scheme(), "http" | "https" | "mailto" | "claude") {
                open_browser(u.as_str());
            }
            local || u.as_str() == "about:blank"
        });
    if let Some(((at, _, maximized), scale)) = frame {
        win = win.position(f64::from(at.x) / scale, f64::from(at.y) / scale).maximized(maximized);
    }
    let win = win.build()?;
    #[cfg(windows)]
    {
        capture(&win);
        recover(&win);
        reconnect(&win);
    }
    if let Some(((at, size, false), _)) = frame {
        let _ = win.set_position(at);
        let _ = win.set_size(size);
    }
    go(&win, path);
    Ok(win)
}

/// Opens the path `path` of the server in the window `win`, or leaves it in `ASKED` while no server answers yet.
fn go(win: &WebviewWindow, path: String) {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    match PORT.load(Ordering::Relaxed) {
        0 => *asked = Some(path),
        port => if let Ok(u) = format!("http://127.0.0.1:{port}/app#{path}").parse() {
            let _ = win.navigate(u);
        },
    }
}

/// Brings the window forward, on the path `path` of the server when given: restores it when minimized, makes it visible and gives
/// it the focus. When there is none it is created (see `build`) from a thread of its own, one at a time.
fn bring(app: &AppHandle, path: Option<String>) {
    TURN.fetch_add(1, Ordering::SeqCst);
    let front = |w: &WebviewWindow| {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    };
    if let Some(w) = app.get_webview_window("main") {
        if let Some(p) = path { go(&w, p); }
        return front(&w);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock();
        match app.get_webview_window("main") {
            Some(w) => {
                if let Some(p) = path { go(&w, p); }
                front(&w);
            }
            None => match build(&app, path) {
                Ok(w) => front(&w),
                Err(e) => eprintln!("anyfeedback: the window did not open: {e}"),
            },
        }
    });
}

/// Frees the memory of the closed window: `LINGER` after this call, and while nobody asked for it or closed it since, keeps its
/// page, size and position in `PLACE` and destroys it, page included. While the page holds something typed and not sent (a text
/// field that differs from what it opened with, a text being edited in place, an attached image, or a draft its `unsent` tells of;
/// see `REST`), or does not answer, it stays loaded and is looked at again every `LINGER`.
fn rest(app: &AppHandle) {
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(LINGER);
        let Some(w) = app.get_webview_window("main").filter(|_| TURN.load(Ordering::SeqCst) == turn) else { return };
        let (tx, rx) = mpsc::channel();
        let _ = w.eval_with_callback(REST, move |v| drop(tx.send(v)));
        let hash = rx.recv_timeout(Duration::from_secs(5)).ok().and_then(|v| serde_json::from_str::<Option<String>>(&v).ok().flatten());
        let Some(hash) = hash else { continue };
        let _ = app.run_on_main_thread(move || {
            if TURN.load(Ordering::SeqCst) == turn { let _ = let_go(&w, &hash); }
        });
        return;
    });
}

/// Keeps the place of the window `w`, whose frame page is at the fragment `hash`, in `PLACE` and destroys it.
fn let_go(w: &WebviewWindow, hash: &str) -> tauri::Result<()> {
    let path = Some(hash.trim_start_matches('#')).filter(|p| p.starts_with('/')).unwrap_or("/").to_string();
    let frame = if w.is_minimized()? { None } else { Some((w.outer_position()?, w.inner_size()?, w.is_maximized()?)) };
    *PLACE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Place { path, frame });
    w.destroy()
}

/// Returns what the window says while no server answers, in Portuguese with `pt`: that the files are being prepared while the database is copied (`copying`), else why the last copy
/// failed (`failed`), else that AnyFeedback is starting.
fn opening(copying: bool, failed: Option<&Error>, pt: bool) -> String {
    match failed {
        _ if copying && pt => "Preparando seus arquivos para esta versão. Acontece uma vez e pode levar alguns minutos.".into(),
        _ if copying => "Preparing your files for this version. It happens once and can take a few minutes.".into(),
        Some(Error::Copy { needs: Some(n), to, .. }) => {
            let (n, at) = (anyfeedback::gb(*n), to.parent().unwrap_or(to).display());
            if pt { format!("Falta espaço no disco para preparar seus arquivos para esta versão. É preciso ter {} GB livres no disco de {at}. Nada foi alterado, e o AnyFeedback tenta de novo a cada 30 segundos.", n.replace('.', ",")) }
            else { format!("There is not enough disk space to prepare your files for this version. It takes {n} GB free on the disk of {at}. Nothing was changed, and AnyFeedback tries again every 30 seconds.") }
        }
        Some(Error::Copy { why, .. }) if pt => format!("Não foi possível preparar seus arquivos para esta versão: {why}. Nada foi alterado, e o AnyFeedback tenta de novo a cada 30 segundos."),
        Some(Error::Copy { why, .. }) => format!("Your files could not be prepared for this version: {why}. Nothing was changed, and AnyFeedback tries again every 30 seconds."),
        _ if pt => "Iniciando o AnyFeedback…".into(),
        _ => "Starting AnyFeedback…".into(),
    }
}

/// Writes in the window, when there is one, what `opening` returns now, and forgets the failure in `failed` once a copy moves again.
fn say_opening(app: &AppHandle, failed: &mut Option<Error>) {
    let copying = anyfeedback::cli::copying(&anyfeedback::home());
    if copying { *failed = None; }
    let Some(win) = app.get_webview_window("main") else { return };
    let text = serde_json::json!(opening(copying, failed.as_ref(), portuguese()));
    let _ = win.eval(format!("document.documentElement.style.cssText = 'background:#0b0b0f;color:#c9c9d1;font:15px system-ui'; if (document.body) document.body.textContent = {text}"));
}

/// Finds or starts the server (see `serve`), trying again 2 s after a failure, or 30 s after one of the copy of the database, and then opens in the window, when there is one, the
/// path of the server left in `ASKED`. Until then the window says what goes on (see `opening`), written again every 500 ms.
fn open_when_served(app: AppHandle) {
    std::thread::spawn(move || {
        let mut failed = None;
        loop {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || drop(tx.send(serve())));
            let served = loop {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Err(mpsc::RecvTimeoutError::Timeout) => say_opening(&app, &mut failed),
                    got => break got.unwrap_or_else(|e| Err(Error::Internal(e.to_string()))),
                }
            };
            match served {
                Ok(p) => {
                    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
                    PORT.store(p, Ordering::Relaxed);
                    if let (Some(win), Some(path)) = (app.get_webview_window("main"), asked.take()) {
                        if let Ok(u) = format!("http://127.0.0.1:{p}/app#{path}").parse() {
                            let _ = win.navigate(u);
                        }
                    }
                    return;
                }
                Err(e) => {
                    eprintln!("anyfeedback: the server did not start: {e}");
                    let copy = matches!(e, Error::Copy { .. });
                    if copy { failed = Some(e); }
                    let turns = if copy { 60 } else { 4 };
                    for _ in 0..turns {
                        say_opening(&app, &mut failed);
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        }
    });
}

/// Answers the page's requests for a picture of the window: a web message holding the text `{"anyfeedback": "capture", "id": n}`
/// gets back `{"anyfeedback": "capture", "id": n, "data": <base64 JPEG of the window as drawn>}` (data null when the capture
/// fails), taken through the DevTools protocol of the webview without a debugging port; a web message holding
/// `{"anyfeedback": "unpinch"}` sets the pinch scale of the page back to 1 through the same protocol; a web message holding
/// `{"anyfeedback": "computer", "op": <operation>}` runs `computer`. Other web messages are left to Tauri.
#[cfg(windows)]
fn capture(win: &WebviewWindow) {
    use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, WebMessageReceivedEventHandler};
    use windows::core::{HSTRING, PWSTR};
    let app = win.app_handle().clone();
    let _ = win.with_webview(move |wv| unsafe {
        let Ok(core) = wv.controller().CoreWebView2() else { return };
        let me = core.clone();
        let mut token = 0;
        let _ = core.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut raw = PWSTR::null();
                if args.TryGetWebMessageAsString(&mut raw).is_err() {
                    return Ok(());
                }
                let msg: serde_json::Value = serde_json::from_str(&webview2_com::take_pwstr(raw)).unwrap_or_default();
                if msg["anyfeedback"] == "unpinch" {
                    return me.CallDevToolsProtocolMethod(
                        &HSTRING::from("Emulation.setPageScaleFactor"),
                        &HSTRING::from(r#"{"pageScaleFactor":1}"#),
                        &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
                    );
                }
                if msg["anyfeedback"] == "computer" {
                    computer(&app, msg["op"].as_str().unwrap_or(""));
                    return Ok(());
                }
                if msg["anyfeedback"] != "capture" {
                    return Ok(());
                }
                let id = msg["id"].clone();
                let back = me.clone();
                me.CallDevToolsProtocolMethod(
                    &HSTRING::from("Page.captureScreenshot"),
                    &HSTRING::from(r#"{"format":"jpeg","quality":92}"#),
                    &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, result| {
                        let data = if hr.is_ok() { serde_json::from_str::<serde_json::Value>(&result).ok().and_then(|r| r["data"].as_str().map(str::to_string)) } else { None };
                        let reply = serde_json::json!({"anyfeedback": "capture", "id": id, "data": data}).to_string();
                        let _ = back.PostWebMessageAsJson(&HSTRING::from(reply));
                        Ok(())
                    })),
                )
            })),
            &mut token,
        );
    });
}

/// Runs operation `op` of a page on this computer: `autostart` turns starting with the system on or off (and
/// keeps the check mark of the tray in step), `folder` opens the state directory, `restart` starts the server again (see `restart`),
/// `update` looks for a newer release and
/// installs it (see `install`), answering `looking` and then `latest`, `downloading` or `error`. Every call then answers
/// `{"auto": <starts with the system>, "size": <bytes of the database>}` (see `tell`).
#[cfg(windows)]
fn computer(app: &AppHandle, op: &str) {
    match op {
        "autostart" => {
            let l = app.autolaunch();
            let on = l.is_enabled().unwrap_or(false);
            let _ = if on { l.disable() } else { l.enable() };
            if let Some(i) = app.try_state::<CheckMenuItem<tauri::Wry>>() {
                let _ = i.set_checked(l.is_enabled().unwrap_or(!on));
            }
        }
        "restart" => restart(app),
        "folder" => open_browser(&anyfeedback::home().to_string_lossy()),
        "update" => {
            let app = app.clone();
            std::thread::spawn(move || {
                let say = |s: &str| tell(&app, serde_json::json!({"update": s}));
                say("looking");
                match newer_release() {
                    Ok(None) => say("latest"),
                    Ok(Some(tag)) => {
                        say("downloading");
                        if install(&app, &tag).is_err() {
                            say("error");
                        }
                    }
                    Err(_) => say("error"),
                }
            });
        }
        _ => {}
    }
    let dir = anyfeedback::home();
    let size: u64 = ["anyfeedback.db", "anyfeedback.db-wal"].iter().filter_map(|f| std::fs::metadata(dir.join(f)).ok()).map(|m| m.len()).sum();
    tell(app, serde_json::json!({"auto": app.autolaunch().is_enabled().unwrap_or(false), "size": size}));
}

/// Starts the server again on a background thread when none answers (see `serve`) and, when it took another port, opens the same path of it
/// in the window; on the same port the page finds it by itself.
#[cfg(windows)]
fn restart(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(p) = serve() else { return };
        if p == PORT.swap(p, Ordering::Relaxed) { return; }
        let Some(w) = app.get_webview_window("main") else { return };
        if let Ok(mut u) = w.url() {
            if u.set_port(Some(p)).is_ok() { let _ = w.navigate(u); }
        }
    });
}

/// Posts `message`, marked `"anyfeedback": "computer"`, to the page shown inside the frame page of the window.
#[cfg(windows)]
fn tell(app: &AppHandle, mut message: serde_json::Value) {
    message["anyfeedback"] = "computer".into();
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval(format!("document.getElementById('page')?.contentWindow.postMessage({message}, location.origin)"));
    }
}

/// Brings the window `win` back to the AnyFeedback server when a page of it fails to load (the server stopped, or moved to
/// another port): finds the running server again, or starts one (see `serve`), records its port as the one the window may
/// browse, and opens the same path, query and fragment there.
#[cfg(windows)]
fn reconnect(win: &WebviewWindow) {
    use webview2_com::NavigationCompletedEventHandler;
    use windows::core::PWSTR;
    let me = win.clone();
    let _ = win.with_webview(move |wv| unsafe {
        let Ok(core) = wv.controller().CoreWebView2() else { return };
        let src = core.clone();
        let mut token = 0;
        let _ = core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut ok = windows::core::BOOL(1);
                args.IsSuccess(&mut ok)?;
                if ok.as_bool() {
                    return Ok(());
                }
                let mut raw = PWSTR::null();
                src.Source(&mut raw)?;
                let path = webview2_com::take_pwstr(raw).parse::<tauri::Url>().map(|u| format!("{}{}{}", u.path(), u.query().map(|q| format!("?{q}")).unwrap_or_default(), u.fragment().map(|f| format!("#{f}")).unwrap_or_default())).unwrap_or_else(|_| "/app".into());
                let win = me.clone();
                std::thread::spawn(move || {
                    let Ok(p) = serve() else { return };
                    if p == PORT.swap(p, Ordering::Relaxed) {
                        return;
                    }
                    if let Ok(u) = format!("http://127.0.0.1:{p}{path}").parse() {
                        let _ = win.navigate(u);
                    }
                });
                Ok(())
            })),
            &mut token,
        );
    });
}

/// Reloads the page of the window `win` when its page process exits or stops answering, so a crashed or hung page comes back
/// by itself instead of staying blank.
#[cfg(windows)]
fn recover(win: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
    };
    use webview2_com::ProcessFailedEventHandler;
    let _ = win.with_webview(|wv| unsafe {
        let ctl = wv.controller();
        let Ok(core) = ctl.CoreWebView2() else { return };
       
        let me = core.clone();
        let mut token = 0;
        let _ = core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                args.ProcessFailedKind(&mut kind)?;
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                    let _ = me.Reload();
                }
                Ok(())
            })),
            &mut token,
        );
    });
}

/// Returns the path and query of the first argument that is the address of a canvas on a local AnyFeedback server
/// (`http://127.0.0.1:<port>/c/<id>`, where `<id>` has only lowercase letters and digits), or None when no argument is one.
fn target(args: &[String]) -> Option<String> {
    args.iter().find_map(|a| {
        let rest = a.strip_prefix("http://127.0.0.1:")?;
        let i = rest.find('/')?;
        rest[..i].parse::<u16>().ok()?;
        let path = rest[i..].split('#').next()?;
        let id = path.strip_prefix("/c/")?.split('?').next()?;
        (!id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())).then(|| path.to_string())
    })
}

/// Writes `{"exe": <path of this executable>}` to `app.json` of the state directory, ignoring a failure to write it.
fn record() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::write(anyfeedback::home().join("app.json"), serde_json::json!({"exe": exe}).to_string());
    }
}

/// Returns the port of the server recorded in `server.json` of the state directory when it answers with the recorded pid.
fn live() -> Option<u16> {
    let text = std::fs::read_to_string(anyfeedback::home().join("server.json")).ok()?;
    let r: serde_json::Value = serde_json::from_str(&text).ok()?;
    let port = r["port"].as_u64()? as u16;
    (anyfeedback::server::health(port)? == r["pid"].as_u64()?).then_some(port)
}

/// Returns the port of a running AnyFeedback server: the recorded one when it answers, else one started on a background thread
/// of this process (see `anyfeedback::server::run`). Holds `server.lock` of the state directory while it decides, as the CLI
/// does, so only one server starts. Fails with the reason when the server does not listen within 90 seconds, which covers
/// the wait for an older server to stop; the time the database is copied (see `anyfeedback::cli::copying`) does not count, so only a copy that stopped moving fails, with `Copy`.
fn serve() -> Result<u16, Error> {
    let dir = anyfeedback::home();
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("server.lock"))?;
    lock.lock()?;
    if let Some(p) = live() {
        return Ok(p);
    }
    let (tx, rx) = mpsc::channel::<Result<u16, Error>>();
    let ready = tx.clone();
    std::thread::spawn(move || {
        let rt = match anyfeedback::server::runtime() {
            Ok(rt) => rt,
            Err(e) => return drop(tx.send(Err(e.into()))),
        };
        let r = rt.block_on(anyfeedback::server::run(None, move |p| drop(ready.send(Ok(p)))));
        let _ = tx.send(r);
    });
    let mut t0 = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(r) => return r,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Internal("the server ended".into())),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if anyfeedback::cli::copying(&dir) { t0 = Instant::now(); }
        if t0.elapsed() > Duration::from_secs(90) {
            let part = dir.join("anyfeedback.db.bak-format.part");
            return Err(if part.exists() { Error::Copy { needs: None, to: part, why: "the copy stopped moving".into() } } else { Error::Internal("no answer in 90 s".into()) });
        }
    }
}

/// Opens `url`, a web address, an address of another app (such as `claude://`) or a folder, in the program the system has for
/// it, ignoring a failure to start it.
fn open_browser(url: &str) {
    #[cfg(windows)]
    let cmd = unsafe {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    #[cfg(target_os = "macos")]
    let cmd = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = std::process::Command::new("xdg-open").arg(url).spawn();
    let _ = cmd;
}

/// Shows the window (see `bring`). When it was closed and questions wait, it opens the home page, where each file shows how many
/// questions wait in it.
fn show(app: &AppHandle) {
    let closed = app.get_webview_window("main").is_none_or(|w| !w.is_visible().unwrap_or(true));
    bring(app, (closed && WAITING.load(Ordering::Relaxed) > 0).then(|| "/".to_string()));
}

#[derive(Default)]
struct Questions {
    store: Option<anyfeedback::store::Store>,
    last: Option<(i64, usize)>,
}

impl Questions {
    /// Returns how many agents' questions wait for a person across every file of the database in the state directory, or 0 when
    /// it cannot be read or the server has not brought it to this format yet. They are counted again only when the database changed since the last call.
    fn waiting(&mut self) -> usize {
        self.count().unwrap_or_else(|| {
            *self = Self::default();
            0
        })
    }

    /// Returns the count of `waiting`, or None when the database cannot be read.
    fn count(&mut self) -> Option<usize> {
        if self.store.is_none() {
            let db = anyfeedback::home().join("anyfeedback.db");
            if !db.exists() { return None; }
            self.store = anyfeedback::store::Store::open_ready(&db).ok();
        }
        let st = self.store.as_ref()?;
        let version = st.version().ok()?;
        if self.last.is_none_or(|(v, _)| v != version) { self.last = Some((version, st.asking().ok()?)); }
        self.last.map(|(_, n)| n)
    }
}

/// Counts the agents' questions waiting for a person every 5 seconds, keeps the count in `WAITING` and mirrors it on the tray:
/// the tooltip says how many wait, and the icon carries a red dot while at least one does.
fn watch(app: AppHandle) {
    let icon = tray_icon();
    let (base, w, h) = (icon.rgba().to_vec(), icon.width(), icon.height());
    let marked = dotted(&base, w, h);
    let mut shown = usize::MAX;
    let mut questions = Questions::default();
    loop {
        let n = anyfeedback::meter::run("tray: questions", |_| 0, || questions.waiting());
        WAITING.store(n, Ordering::Relaxed);
        if n != shown {
            if let Some(t) = app.tray_by_id("main") {
                let rgba = if n > 0 { marked.clone() } else { base.clone() };
                let _ = t.set_icon(Some(Image::new_owned(rgba, w, h)));
                let _ = t.set_tooltip(Some(tooltip(n)));
            }
            shown = n;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Returns true when `ANYFEEDBACK_LANG` starts with `pt`.
fn portuguese() -> bool {
    std::env::var("ANYFEEDBACK_LANG").unwrap_or_default().to_lowercase().starts_with("pt")
}

/// Returns the tray tooltip for `n` waiting questions: `AnyFeedback` alone at zero, else `AnyFeedback — <n> question(s) waiting
/// for you`, in Portuguese when `ANYFEEDBACK_LANG` starts with `pt`.
fn tooltip(n: usize) -> String {
    if n == 0 {
        return "AnyFeedback".into();
    }
    match (portuguese(), n) {
        (true, 1) => "AnyFeedback — 1 pergunta esperando você".into(),
        (true, _) => format!("AnyFeedback — {n} perguntas esperando você"),
        (false, 1) => "AnyFeedback — 1 question waiting for you".into(),
        (false, _) => format!("AnyFeedback — {n} questions waiting for you"),
    }
}

/// Returns a copy of a `w`×`h` RGBA image with an opaque red dot in its top-right corner, ringed in white so it reads on dark
/// and light taskbars.
fn dotted(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let r = w as f32 * 0.22;
    let (cx, cy) = (w as f32 - r - 1.0, r + 1.0);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let px = if d <= r * 0.78 { [239, 68, 68, 255] } else if d <= r { [255, 255, 255, 255] } else { continue };
            let i = ((y * w + x) * 4) as usize;
            out[i..i + 4].copy_from_slice(&px);
        }
    }
    out
}

/// Returns the tray menu labels (open, start with the system, update, quit) in Portuguese when `ANYFEEDBACK_LANG` starts with
/// `pt`, else in English.
fn labels() -> [&'static str; 4] {
    if portuguese() {
        ["Abrir o AnyFeedback", "Iniciar com o sistema", "Atualizar o AnyFeedback", "Sair"]
    } else {
        ["Open AnyFeedback", "Start with the system", "Update AnyFeedback", "Quit"]
    }
}

const RELEASES: &str = "https://github.com/mindtec-victorf/anyfeedback/releases";
const SETUP: &str = "AnyFeedback-x86_64-pc-windows-msvc-setup.exe";

/// Fetches `url` with the system's curl (following redirects, failing on an HTTP error, at most 5 minutes) and returns the
/// body, or writes it to `out` when given and returns nothing; fails with curl's message.
fn fetch(url: &str, out: Option<&std::path::Path>) -> Result<Vec<u8>, String> {
    let mut c = std::process::Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    c.args(["-fsSL", "--max-time", "300", "-H", "User-Agent: AnyFeedback"]);
    if let Some(p) = out { c.arg("-o").arg(p); }
    c.arg(url);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    let o = c.output().map_err(|e| e.to_string())?;
    if !o.status.success() { return Err(String::from_utf8_lossy(&o.stderr).trim().to_string()); }
    Ok(o.stdout)
}

/// Returns the tag of the latest AnyFeedback release on GitHub when it is newer than this app, else `None`.
fn newer_release() -> Result<Option<String>, String> {
    let body = fetch("https://api.github.com/repos/mindtec-victorf/anyfeedback/releases/latest", None)?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().ok_or("the latest release has no tag")?.to_string();
    Ok(is_newer(&tag, env!("CARGO_PKG_VERSION")).then_some(tag))
}

const KEY: &str = include_str!("../updater.pub");

/// Returns the setup of release `tag`, published under `base`, downloaded into a temporary folder. It is returned only when the
/// release's `SHA256SUMS.sig` is a signature of its `SHA256SUMS` by `key`, a PEM `PUBLIC KEY` of an ECDSA P-256 pair, and `SHA256SUMS` lists the SHA-256 of
/// this setup and, for `VERSION`, of `tag` itself, so that the files of another release are refused. Fails when `key` holds no
/// public key, a download fails or any of these does not hold. The app gives `app/updater.pub` as compiled into it as `key`.
fn signed_setup(base: &str, tag: &str, key: &str) -> Result<std::path::PathBuf, String> {
    use base64::Engine;
    use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
    let body: String = key.lines().map(str::trim).skip_while(|l| *l != "-----BEGIN PUBLIC KEY-----").skip(1).take_while(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(body).map_err(|e| e.to_string())?;
    let point = der.len().checked_sub(65).map(|i| &der[i..]).ok_or("this build has no update key: download the setup from the release page")?;
    let from = format!("{base}/download/{tag}");
    let sums = fetch(&format!("{from}/SHA256SUMS"), None)?;
    let sig = fetch(&format!("{from}/SHA256SUMS.sig"), None)?;
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point).verify(&sums, &sig).map_err(|_| "the release's signature does not match")?;
    let sums = String::from_utf8(sums).map_err(|e| e.to_string())?;
    let listed = |name: &str, bytes: &[u8]| {
        let got: String = ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        sums.lines().filter_map(|l| l.split_once(char::is_whitespace)).any(|(sum, file)| file.trim_start().trim_start_matches('*') == name && sum.eq_ignore_ascii_case(&got))
    };
    if !listed("VERSION", tag.as_bytes()) { return Err("the signed files are not the ones of this release".into()); }
    let dir = std::env::temp_dir().join(format!("anyfeedback-update-{tag}"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let setup = dir.join(SETUP);
    fetch(&format!("{from}/{SETUP}"), Some(&setup))?;
    if !listed(SETUP, &std::fs::read(&setup).map_err(|e| e.to_string())?) { return Err("the setup's checksum does not match SHA256SUMS".into()); }
    Ok(setup)
}

/// Returns the hidden command that waits two seconds, runs `setup` silently and then, whether or not it succeeded, opens the app
/// at `exe` with `--updated-to <tag>` (see `update_failed`).
#[cfg(windows)]
fn relaunch(setup: &std::path::Path, exe: &std::path::Path, tag: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("cmd");
    c.arg("/C")
        .raw_arg(format!("\"ping -n 3 127.0.0.1 >nul & \"{}\" /S & start \"\" \"{}\" --updated-to {tag}\"", setup.display(), exe.display()))
        .creation_flags(0x0800_0000);
    c
}

/// Returns the release tag of the `--updated-to <tag>` argument in `args` when it is newer than version `current`, meaning the
/// update to it did not happen, else `None`.
fn update_failed<'a>(args: &'a [String], current: &str) -> Option<&'a str> {
    let tag = args.iter().skip_while(|a| *a != "--updated-to").nth(1)?;
    is_newer(tag, current).then_some(tag.as_str())
}

/// On Windows, shows `text` in a warning dialog of its own, without blocking the caller. Does nothing elsewhere.
fn warn(text: String) {
    #[cfg(windows)]
    std::thread::spawn(move || unsafe {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND};
        MessageBoxW(None, PCWSTR(HSTRING::from(text).as_ptr()), PCWSTR(HSTRING::from("AnyFeedback").as_ptr()), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    });
    #[cfg(not(windows))]
    drop(text);
}

/// On Windows, gets the signed setup of release `tag` (see `signed_setup`), then starts the command of `relaunch`, which runs the
/// setup (it also updates the CLI in `~/.anyfeedback/bin`) and opens the app again, and quits this app so the setup can replace
/// it. Fails, leaving the app running and running nothing, when the setup cannot be got. Elsewhere, opens the
/// release page in the browser.
fn install(app: &AppHandle, tag: &str) -> Result<(), String> {
    if !cfg!(windows) {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        std::process::Command::new(opener).arg(format!("{RELEASES}/tag/{tag}")).spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    let setup = signed_setup(RELEASES, tag, KEY)?;
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        relaunch(&setup, &exe, tag).spawn().map_err(|e| e.to_string())?;
    }
    anyfeedback::cli::stop();
    app.exit(0);
    Ok(())
}

/// Runs the tray's update item on a background thread, showing each step in the item's own text: looking for a release,
/// downloading it, and then either the update (see `install`), "up to date" or the failure; the item's label comes back
/// 8 seconds after an "up to date" or a failure. A failed update is also told in a dialog (see `warn`).
fn update(app: AppHandle, item: MenuItem<tauri::Wry>) {
    let pt = portuguese();
    let label = labels()[2];
    std::thread::spawn(move || {
        let say = |t: String| { let _ = item.set_text(t); };
        let _ = item.set_enabled(false);
        say(if pt { "Procurando atualização…".into() } else { "Looking for an update…".into() });
        let done = match newer_release() {
            Ok(None) => if pt { format!("Já está na versão mais nova ({})", env!("CARGO_PKG_VERSION")) } else { format!("Up to date ({})", env!("CARGO_PKG_VERSION")) },
            Ok(Some(tag)) => {
                say(if pt { format!("Baixando {tag}…") } else { format!("Downloading {tag}…") });
                match install(&app, &tag) {
                    Ok(()) => label.to_string(),
                    Err(e) => {
                        let t = if pt { format!("Não deu para atualizar: {e}") } else { format!("Could not update: {e}") };
                        warn(t.clone());
                        t
                    }
                }
            }
            Err(e) => if pt { format!("Não deu para procurar: {e}") } else { format!("Could not look: {e}") },
        };
        say(done.chars().take(90).collect());
        let _ = item.set_enabled(true);
        std::thread::sleep(Duration::from_secs(8));
        say(label.to_string());
    });
}

/// Returns the tray icon as an `Image`: the AnyFeedback speech bubble, 64×64 RGBA, embedded at compile time from `icons/tray.png`.
fn tray_icon() -> Image<'static> {
    tauri::include_image!("icons/tray.png")
}

/// Adds the tray icon: a left click opens the window; its menu opens the window, turns starting at login on or off (the check
/// mark follows the system setting), updates the app to the latest release (see `update`) and quits the app.
fn tray(app: &AppHandle) -> tauri::Result<()> {
    let [open_l, auto_l, update_l, quit_l] = labels();
    let open = MenuItem::with_id(app, "open", open_l, true, None::<&str>)?;
    let at_login = app.autolaunch().is_enabled().unwrap_or(false);
    let auto = CheckMenuItem::with_id(app, "autostart", auto_l, true, at_login, None::<&str>)?;
    let upd = MenuItem::with_id(app, "update", update_l, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit_l, true, None::<&str>)?;
    app.manage(auto.clone());
    let menu = Menu::with_items(app, &[&open, &auto, &upd, &PredefinedMenuItem::separator(app)?, &quit])?;
    TrayIconBuilder::with_id("main")
        .tooltip("AnyFeedback")
        .icon(tray_icon())
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, ev| match ev.id().as_ref() {
            "open" => show(app),
            "autostart" => {
                let l = app.autolaunch();
                let on = l.is_enabled().unwrap_or(false);
                let _ = if on { l.disable() } else { l.enable() };
                let _ = auto.set_checked(l.is_enabled().unwrap_or(!on));
            }
            "update" => update(app.clone(), upd.clone()),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|t, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show(t.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{dotted, is_newer, opening, Error, signed_setup, target, tooltip, update_failed, Questions, SETUP};

    #[test]
    fn the_window_says_what_holds_the_opening() {
        let say = |copying: bool, needs: Option<Option<u64>>, pt: bool| {
            let e = needs.map(|needs| Error::Copy { needs, to: std::path::Path::new("home").join("a.db"), why: "the copy stopped moving".into() });
            opening(copying, e.as_ref(), pt)
        };
        assert_eq!((say(false, None, false), say(false, None, true)), ("Starting AnyFeedback…".into(), "Iniciando o AnyFeedback…".into()));
        assert!(say(true, Some(None), false).starts_with("Preparing your files") && say(true, None, true).starts_with("Preparando seus arquivos"));
        let full = Some(Some(2_345_000_000));
        assert!(say(false, full, false).contains("2.2 GB free on the disk of home.") && say(false, full, true).contains("2,2 GB livres no disco de home."));
        assert!(say(false, Some(None), false).contains("the copy stopped moving") && say(false, Some(None), true).starts_with("Não foi possível"));
        assert_eq!(opening(false, Some(&Error::Internal("x".into())), false), "Starting AnyFeedback…");
    }

    #[test]
    fn only_a_higher_release_tag_is_newer() {
        assert!(is_newer("v2.1.14", "2.1.13"));
        assert!(is_newer("v2.2.0", "2.1.13"));
        assert!(is_newer("v10.0.0", "9.9.9"));
        assert!(!is_newer("v2.1.13", "2.1.13"));
        assert!(!is_newer("v2.1.9", "2.1.13"));
    }

    #[test]
    fn only_a_signed_release_gives_a_setup() {
        let root = std::env::temp_dir().join(format!("anyfeedback-sign-{}", std::process::id()));
        let tag = "v9.9.9";
        let files = root.join("download").join(tag);
        std::fs::create_dir_all(&files).unwrap();
        let openssl = |args: &[&str]| assert!(std::process::Command::new("openssl").current_dir(&root).args(args).status().unwrap().success(), "openssl {args:?}");
        for name in ["mine", "other"] {
            openssl(&["genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256", "-out", &format!("{name}.key")]);
            openssl(&["pkey", "-in", &format!("{name}.key"), "-pubout", "-out", &format!("{name}.pub")]);
        }
        let key = |name: &str| std::fs::read_to_string(root.join(format!("{name}.pub"))).unwrap();
        let sum = |b: &[u8]| ring::digest::digest(&ring::digest::SHA256, b).as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>();
        std::fs::write(files.join(SETUP), b"setup").unwrap();
        std::fs::write(files.join("SHA256SUMS"), format!("{}  {SETUP}\n{}  VERSION\n", sum(b"setup"), sum(tag.as_bytes()))).unwrap();
        let sig = format!("download/{tag}/SHA256SUMS.sig");
        openssl(&["dgst", "-sha256", "-sign", "mine.key", "-out", &sig, &format!("download/{tag}/SHA256SUMS")]);
        let base = format!("file:///{}", root.display().to_string().replace('\\', "/").trim_start_matches('/'));
        let got = |tag: &str, key: &str| signed_setup(&base, tag, key);

        assert_eq!(std::fs::read(got(tag, &key("mine")).unwrap()).unwrap(), b"setup");
        assert!(got(tag, &key("other")).unwrap_err().contains("signature"));
        assert!(got(tag, "").unwrap_err().contains("no update key"));
        std::fs::rename(&files, root.join("download").join("v10.0.0")).unwrap();
        assert!(got("v10.0.0", &key("mine")).unwrap_err().contains("not the ones"));
        std::fs::rename(root.join("download").join("v10.0.0"), &files).unwrap();
        std::fs::write(files.join(SETUP), b"swapped").unwrap();
        assert!(got(tag, &key("mine")).unwrap_err().contains("checksum"));
        std::fs::write(files.join(SETUP), b"setup").unwrap();
        std::fs::remove_file(root.join(&sig)).unwrap();
        assert!(got(tag, &key("mine")).is_err());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("anyfeedback-update-{tag}")));
    }

    #[test]
    fn only_an_older_app_reports_a_failed_update() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(update_failed(&args(&["app.exe", "--updated-to", "v2.12.0"]), "2.11.2"), Some("v2.12.0"));
        assert_eq!(update_failed(&args(&["app.exe", "--updated-to", "v2.12.0"]), "2.12.0"), None);
        assert_eq!(update_failed(&args(&["app.exe", "--updated-to"]), "2.11.2"), None);
        assert_eq!(update_failed(&args(&["app.exe", "--hidden"]), "2.11.2"), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_app_opens_again_whether_the_setup_worked_or_not() {
        let dir = std::env::temp_dir().join(format!("anyfeedback relaunch {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (setup, app, opened) = (dir.join("setup.cmd"), dir.join("app.cmd"), dir.join("opened.txt"));
        std::fs::write(&app, "@echo off\r\necho %*>\"%~dp0opened.txt\"\r\nexit\r\n").unwrap();
        for code in [0, 1] {
            let _ = std::fs::remove_file(&opened);
            std::fs::write(&setup, format!("@exit /b {code}\r\n")).unwrap();
            super::relaunch(&setup, &app, "v9.9.9").status().unwrap();
            for _ in 0..100 {
                if std::fs::read_to_string(&opened).is_ok_and(|t| !t.is_empty()) { break; }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            assert_eq!(std::fs::read_to_string(&opened).unwrap().trim(), "--updated-to v9.9.9", "setup exit {code}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canvas_address_in_the_arguments_becomes_the_path_to_open() {
        let a = |v: &[&str]| target(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["app.exe", "http://127.0.0.1:4795/c/abc?x=1#p"]), Some("/c/abc?x=1".into()));
        for other in ["/", "/api/canvas/abc", "/c/", "/c/../a/abc", "/c/abc/x", "/c/%2e%2e"] {
            assert_eq!(a(&["app.exe", &format!("http://127.0.0.1:4795{other}")]), None, "{other}");
        }
        assert_eq!(a(&["app.exe", "--hidden"]), None);
        assert_eq!(a(&["app.exe", "http://example.com/c/abc"]), None);
    }

    #[test]
    fn dot_sits_in_the_top_right_corner() {
        let (w, h) = (32u32, 32u32);
        let out = dotted(&vec![0u8; (w * h * 4) as usize], w, h);
        let px = |x: u32, y: u32| out[((y * w + x) * 4) as usize..][..4].to_vec();
        assert_eq!(px(w - 8, 8), vec![239, 68, 68, 255]);
        assert_eq!(px(2, h - 2), vec![0, 0, 0, 0]);
    }

    #[test]
    fn tooltip_and_count_follow_the_questions() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-app-{}", std::process::id()));
        std::env::set_var("ANYFEEDBACK_HOME", &dir);
        std::env::remove_var("ANYFEEDBACK_LANG");
        let mut q = Questions::default();
        assert_eq!(q.waiting(), 0);
        let st = anyfeedback::store::Store::open(&dir.join("anyfeedback.db")).unwrap();
        let c = st.create_canvas("Customers", "s1", "proto", "", true).unwrap()["id"].as_str().unwrap().to_string();
        st.ask(&c, "Which region?", None, None, None, 0.5, None, None, &[], None).unwrap();
        st.ask(&c, "Cancel after 8 s?", None, None, None, 0.5, None, None, &[], None).unwrap();
        assert_eq!(q.waiting(), 2);
        let other = st.create_canvas("Orders", "s1", "proto", "", true).unwrap()["id"].as_str().unwrap().to_string();
        st.ask(&other, "Which bank?", None, None, None, 0.5, None, None, &[], None).unwrap();
        assert_eq!(q.waiting(), 3);
        let of_files = |st: &anyfeedback::store::Store| st.list_files("", false).unwrap().as_array().unwrap().iter().map(|f| f["asking"].as_u64().unwrap()).sum::<u64>() as usize;
        st.trash_canvas(&other).unwrap();
        assert_eq!(q.waiting(), of_files(&st));
        st.purge_canvas(&other).unwrap();
        assert_eq!(q.waiting(), 2);
        assert_eq!(tooltip(0), "AnyFeedback");
        assert_eq!(tooltip(1), "AnyFeedback — 1 question waiting for you");
        assert_eq!(tooltip(q.waiting()), "AnyFeedback — 2 questions waiting for you");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
