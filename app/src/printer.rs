use std::cell::RefCell;
use std::collections::VecDeque;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, NavigationCompletedEventHandler};
use windows::core::HSTRING;

struct Job {
    to: ICoreWebView2,
    id: serde_json::Value,
    url: String,
    w: f64,
    h: f64,
    scale: f64,
    clip: [f64; 4],
}

struct Slot {
    core: ICoreWebView2,
    job: Option<Job>,
}

struct Printer {
    slots: Vec<Slot>,
    jobs: VecDeque<Job>,
}

thread_local! {
    static PRINTER: RefCell<Printer> = const { RefCell::new(Printer { slots: Vec::new(), jobs: VecDeque::new() }) };
}

/// Add the webview of window `win`, kept off screen, to the printers of this thread (the UI thread), which picture pages in
/// parallel, one page each: each time a printer finishes opening the page of its picture, it lets the page settle (see
/// `anyfeedback::shot::settle()`) and takes the picture (see `shoot`).
pub fn attach(win: &tauri::WebviewWindow) {
    let _ = win.with_webview(|wv| unsafe {
        let Ok(core) = wv.controller().CoreWebView2() else { return };
        let me = core.clone();
        let slot = PRINTER.with(|p| { let mut p = p.borrow_mut(); p.slots.push(Slot { core: core.clone(), job: None }); p.slots.len() - 1 });
        let mut token = 0;
        let _ = core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                if PRINTER.with(|p| p.borrow().slots[slot].job.is_some()) {
                    devtools(slot, &me, "Runtime.evaluate", &serde_json::json!({"expression": anyfeedback::shot::settle(), "awaitPromise": true}), move |_| shoot(slot));
                }
                Ok(())
            })),
            &mut token,
        );
    });
}

/// Queue the picture asked for by `msg`, `{"anyfeedback": "print", "id", "url", "w", "h", "scale", "clip"}` sent by webview
/// `to`, and start it when the printer is free. The answer is the web message `{"anyfeedback": "print", "id", "data"}` posted
/// to `to`: `data` holds the base64 JPEG (quality 85) of the page `url` laid out `w` CSS px wide (100 to 4000) in a window `h`
/// px high (100 to 20000), the area `clip` {x, y, w, h} in CSS px of the page (the whole `w` × `h` area when `clip` is
/// missing) scaled by `scale` (0.05 to 2), or null when the picture fails. Each free printer takes the next picture in the
/// order asked. A message without a url, or sent before a printer is attached, is answered with null data at once.
pub fn add(to: &ICoreWebView2, msg: &serde_json::Value) {
    let job = Job {
        to: to.clone(),
        id: msg["id"].clone(),
        url: msg["url"].as_str().unwrap_or("").to_string(),
        w: msg["w"].as_f64().unwrap_or(1100.0).clamp(100.0, 4000.0),
        h: msg["h"].as_f64().unwrap_or(700.0).clamp(100.0, 20000.0),
        scale: msg["scale"].as_f64().unwrap_or(0.5).clamp(0.05, 2.0),
        clip: [0.0; 4],
    };
    let c = &msg["clip"];
    let job = Job { clip: match (c["x"].as_f64(), c["y"].as_f64(), c["w"].as_f64(), c["h"].as_f64()) {
        (Some(x), Some(y), Some(cw), Some(ch)) => [x.max(0.0), y.max(0.0), cw.max(1.0).min(job.w), ch.max(1.0).min(job.h)],
        _ => [0.0, 0.0, job.w, job.h],
    }, ..job };
    if job.url.is_empty() { return reply(&job, None); }
    let left = PRINTER.with(|p| {
        let mut p = p.borrow_mut();
        if p.slots.is_empty() { return Some(job); }
        p.jobs.push_back(job);
        None
    });
    match left {
        Some(j) => reply(&j, None),
        None => next(),
    }
}

/// Give each free printer the next queued picture: lay its page out at its size, then open it.
fn next() {
    loop {
        let start = PRINTER.with(|p| {
            let mut p = p.borrow_mut();
            let slot = p.slots.iter().position(|s| s.job.is_none())?;
            let j = p.jobs.pop_front()?;
            let size = serde_json::json!({"width": j.w as i64, "height": j.h as i64, "deviceScaleFactor": 1, "mobile": false});
            let url = j.url.clone();
            p.slots[slot].job = Some(j);
            Some((slot, p.slots[slot].core.clone(), url, size))
        });
        let Some((slot, core, url, size)) = start else { return };
        let nav = core.clone();
        devtools(slot, &core, "Emulation.setDeviceMetricsOverride", &size, move |_| unsafe {
            if nav.Navigate(&HSTRING::from(url.as_str())).is_err() { finish(slot, None); }
        });
    }
}

/// Picture the page of the job of printer `slot`, answer it and give that printer the next job.
fn shoot(slot: usize) {
    let Some((core, params)) = PRINTER.with(|p| { let p = p.borrow(); let s = &p.slots[slot]; s.job.as_ref().map(|j| (s.core.clone(),
        serde_json::json!({"format": "jpeg", "quality": 85, "captureBeyondViewport": true,
                           "clip": {"x": j.clip[0], "y": j.clip[1], "width": j.clip[2], "height": j.clip[3], "scale": j.scale}}))) }) else { return };
    devtools(slot, &core, "Page.captureScreenshot", &params, move |r| finish(slot, r.as_ref().and_then(|r| r["data"].as_str()).map(str::to_string)));
}

/// Answer the job of printer `slot` with `data` (base64 JPEG, None for null), free that printer and start the next jobs.
fn finish(slot: usize, data: Option<String>) {
    let j = PRINTER.with(|p| p.borrow_mut().slots[slot].job.take());
    if let Some(j) = j { reply(&j, data.as_deref()); }
    next();
}

/// Post the answer of job `j` to the webview that asked, with `data` (base64 JPEG) or null.
fn reply(j: &Job, data: Option<&str>) {
    let text = serde_json::json!({"anyfeedback": "print", "id": j.id, "data": data}).to_string();
    unsafe { let _ = j.to.PostWebMessageAsJson(&HSTRING::from(text)); }
}

/// Call DevTools method `method` with `params` on webview `core` of printer `slot` and pass its result to `done`, None when the
/// call fails; a call that cannot be made ends the job of that printer with null data (see `finish`).
fn devtools(slot: usize, core: &ICoreWebView2, method: &str, params: &serde_json::Value, done: impl FnOnce(Option<serde_json::Value>) + 'static) {
    let mut done = Some(done);
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, result| {
        let r = if hr.is_ok() { serde_json::from_str(&result).ok() } else { None };
        if let Some(f) = done.take() { f(r); }
        Ok(())
    }));
    unsafe {
        if core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params.to_string()), &handler).is_err() {
            finish(slot, None);
        }
    }
}
