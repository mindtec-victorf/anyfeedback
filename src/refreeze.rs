use crate::server::App;
use crate::store::now;
use crate::{Error, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime};

const GLOBALS: [&str; 8] = ["package.json", "index.html", "vite.config.ts", "vite.config.js", "vite.config.mjs", "vite.config.mts", "vite.config.cjs", "vite.config.cts"];

pub(crate) struct Dev {
    child: std::process::Child,
    _tie: crate::shot::Tie,
    last_seen: f64,
}

#[derive(Default)]
pub(crate) struct Watch {
    canvases: HashMap<String, Seen>,
}

pub(crate) struct Seen {
    mtimes: HashMap<PathBuf, Option<SystemTime>>,
    pending: HashSet<String>,
    changed: Instant,
}

/// Return the seconds a dev server this server started keeps running while no page watches a canvas of its project:
/// `ANYFEEDBACK_DEV_IDLE` when it is a positive number, else 600.
pub(crate) fn idle() -> f64 {
    std::env::var("ANYFEEDBACK_DEV_IDLE").ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0).unwrap_or(600.0)
}

/// Return the key of the project folder `dir`: its canonical path with `/` separators, lowercase on Windows, where paths
/// ignore case.
fn key(dir: &Path) -> String {
    let k = crate::flow::canon(dir).to_string_lossy().replace('\\', "/");
    if cfg!(windows) { k.to_lowercase() } else { k }
}

/// Return the origin (`scheme://host:port`) of `url` when its host is this computer (`127.0.0.1`, `localhost` or `[::1]`),
/// else None: pages of other hosts are never refrozen on their own and never get a dev server.
fn loopback(url: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(https?://(?:127\.0\.0\.1|localhost|\[::1\])(?::\d{1,5})?)(?:[/?#]|$)").unwrap());
    RE.captures(url).map(|c| c[1].to_string())
}

/// Return whether something answers HTTP at `origin` within 1 s; any status counts.
fn answers(origin: &str) -> bool {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(1)).try_proxy_from_env(false).redirects(0).build();
    match agent.get(&format!("{origin}/")).call() { Ok(_) | Err(ureq::Error::Status(..)) => true, Err(_) => false }
}

/// Check the project {dir, run} of the body `b` and return it as {dir, run} with `dir` canonical: `dir` must be an absolute
/// folder holding a package.json, and `run` (default `dev`) the name of one of its scripts, of 1 to 64 letters, digits and
/// `:_.-`; fail with `Bad` otherwise. No command line other than `npm run <script>` is ever accepted.
pub(crate) fn check(b: &Value) -> Result<Value> {
    let dir = b["dir"].as_str().unwrap_or("");
    let run = b["run"].as_str().filter(|r| !r.is_empty()).unwrap_or("dev");
    script(Path::new(dir), run)?;
    Ok(json!({"dir": crate::flow::canon(Path::new(dir)).to_string_lossy(), "run": run}))
}

/// Fail with `Bad` unless `dir` is an absolute folder whose package.json has a script named `run`, a name of 1 to 64 letters,
/// digits and `:_.-`.
fn script(dir: &Path, run: &str) -> Result<()> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9:_.-]{1,64}$").unwrap());
    if !NAME.is_match(run) { return Err(Error::Bad(format!("run must be the name of a package.json script: {run}"))); }
    if !dir.is_absolute() || !dir.is_dir() { return Err(Error::Bad(format!("dir must be an absolute folder: {}", dir.display()))); }
    let pkg: Value = std::fs::read_to_string(dir.join("package.json")).ok().and_then(|t| serde_json::from_str(&t).ok())
        .ok_or_else(|| Error::Bad(format!("no readable package.json in {}", dir.display())))?;
    if !pkg["scripts"][run].is_string() { return Err(Error::Bad(format!("package.json of {} has no script {run}", dir.display()))); }
    Ok(())
}

/// Return the project of canvas `canvas` with how its dev server runs: {dir, run, running, owned, log}, where `owned` says
/// this server started it and it still runs (only such a server is ever stopped here), `running` that it runs now (started
/// here, or answering at the origin of a page of the canvas frozen from this computer) and `log` the file its output goes
/// to; {"dir": null} when the canvas has no project.
pub(crate) fn info(app: &App, canvas: &str) -> Result<Value> {
    let p = app.store.project(canvas)?;
    let Some(dir) = p["dir"].as_str() else { return Ok(json!({"dir": null})) };
    let k = key(Path::new(dir));
    let owned = app.devs.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&k).is_some_and(|d| d.child.try_wait().ok().flatten().is_none());
    let running = owned || app.store.sources(canvas)?.iter().find_map(|s| loopback(s["source"]["url"].as_str().unwrap_or(""))).is_some_and(|o| answers(&o));
    Ok(json!({"dir": dir, "run": p["run"], "running": running, "owned": owned, "log": log_of(&k).to_string_lossy()}))
}

/// Return the log file of the dev server of the project whose key is `k`: `devservers/<hash of k>.log` in the state directory.
fn log_of(k: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    crate::home().join("devservers").join(format!("{}.log", &format!("{:x}", Sha256::digest(k.as_bytes()))[..16]))
}

/// Make the page `url` of canvas `canvas` answer: return Ok(true) as soon as its origin answers, and Ok(false) when its host
/// is not this computer, or when it does not answer and the canvas has no project. Otherwise start `npm run <run>` in the
/// project folder (once per folder, shared by the canvases of the same project, see [`start`]), its output in the log of
/// [`info`], and wait up to 60 s for the origin to answer, asking every 500 ms. Fail with `Internal` naming the log when it
/// does not answer in time, and with `Bad` when the project is no longer valid (see [`check`]).
pub(crate) fn up(app: &App, canvas: &str, url: &str) -> Result<bool> {
    let Some(origin) = loopback(url) else { return Ok(false) };
    let p = app.store.project(canvas)?;
    let (Some(dir), Some(run)) = (p["dir"].as_str(), p["run"].as_str()) else { return Ok(answers(&origin)) };
    let k = key(Path::new(dir));
    if answers(&origin) { seen(app, &k); return Ok(true); }
    let _one = app.starting.lock().unwrap_or_else(|e| e.into_inner());
    if answers(&origin) { seen(app, &k); return Ok(true); }
    let log = log_of(&k);
    let alive = app.devs.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&k).is_some_and(|d| d.child.try_wait().ok().flatten().is_none());
    if !alive {
        script(Path::new(dir), run)?;
        let dev = start(Path::new(dir), run, &log)?;
        app.devs.lock().unwrap_or_else(|e| e.into_inner()).insert(k.clone(), dev);
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(60) {
        if answers(&origin) { seen(app, &k); return Ok(true); }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(Error::Internal(format!("dev server did not answer in 60 s; see {}", log.display())))
}

/// Start `npm run <run>` in the folder `dir`, its output appended to `log`, tied to this server: on Windows through
/// `cmd.exe /d /s /c` in a job object, without a console window, so dropping the returned [`Dev`] or ending this server ends
/// npm and every process it started; elsewhere through `sh` as the leader of a new process group, which dropping the `Dev`
/// ends and which also ends itself as soon as this server's process is gone, however it ended.
fn start(dir: &Path, run: &str, log: &Path) -> Result<Dev> {
    if let Some(p) = log.parent() { std::fs::create_dir_all(p)?; }
    let out = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("cmd.exe");
        c.args(["/d", "/s", "/c", "npm", "run", run]).creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        use std::os::unix::process::CommandExt;
        let me = std::process::id().to_string();
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "npm run \"$1\" & while kill -0 \"$2\" 2>/dev/null; do sleep 1; done; kill -TERM 0", "anyfeedback-dev", run, me.as_str()])
            .process_group(0);
        c
    };
    let child = cmd.current_dir(dir).stdin(std::process::Stdio::null()).stdout(out.try_clone()?).stderr(out).spawn()?;
    #[cfg(windows)]
    let tie = crate::shot::tie(&child);
    #[cfg(not(windows))]
    let tie = crate::shot::Tie::group(child.id());
    Ok(Dev { child, _tie: tie, last_seen: now() })
}

/// Record that the dev server of the project whose key is `k`, when this server started it, was needed now.
fn seen(app: &App, k: &str) {
    if let Some(d) = app.devs.lock().unwrap_or_else(|e| e.into_inner()).get_mut(k) { d.last_seen = now(); }
}

/// Record that the dev server of the project of canvas `canvas`, when this server started it, was needed now.
fn used(app: &App, canvas: &str) {
    if let Some(k) = app.store.project(canvas).ok().and_then(|p| p["dir"].as_str().map(|d| key(Path::new(d)))) { seen(app, &k); }
}

/// Stop each dev server this server started whose process ended, or whose project no watched canvas (see `App::views`) has
/// used for [`idle`] seconds; a watched canvas of its project counts as using it now.
pub(crate) fn drop_idle(app: &App) {
    let watched: Vec<String> = app.views.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
    let used: HashSet<String> = watched.iter().filter_map(|c| app.store.project(c).ok()).filter_map(|p| p["dir"].as_str().map(|d| key(Path::new(d)))).collect();
    let (t, limit) = (now(), idle());
    let mut devs = app.devs.lock().unwrap_or_else(|e| e.into_inner());
    for (k, d) in devs.iter_mut() { if used.contains(k) { d.last_seen = t; } }
    devs.retain(|_, d| d.child.try_wait().ok().flatten().is_none() && t - d.last_seen < limit);
}

/// Return the file of the project folder `dir` that the path `dep` a page requested from its dev server names, or None:
/// `/@fs/<absolute path>` names that path, other `/@...` paths (virtual modules) and `/node_modules/.vite/...` (pre-bundled
/// dependencies) name none, and any other `/<rest>` names `<dir>/<rest>`, else `<dir>/public/<rest>`. `%xx` escapes are
/// decoded first, and a path that names no existing file names none.
fn file_of(dir: &Path, dep: &str) -> Option<PathBuf> {
    let dep = percent_encoding::percent_decode_str(dep).decode_utf8_lossy().into_owned();
    let p = if let Some(rest) = dep.strip_prefix("/@fs/") {
        let drive = rest.len() > 1 && rest.as_bytes()[0].is_ascii_alphabetic() && rest.as_bytes()[1] == b':';
        PathBuf::from(if drive { rest.to_string() } else { format!("/{rest}") })
    } else if dep.starts_with("/@") || dep.starts_with("/node_modules/.vite/") {
        return None;
    } else {
        let rest = dep.trim_start_matches('/');
        if rest.is_empty() { return None; }
        let own = dir.join(rest);
        if own.is_file() { own } else { dir.join("public").join(rest) }
    };
    p.is_file().then(|| crate::flow::canon(&p))
}

/// Return the files of the project folder `dir` that each change every artboard of the project when they change: its
/// package.json, index.html and vite.config.{ts,js,mjs,mts,cjs,cts}, existing or not.
fn globals(dir: &Path) -> Vec<PathBuf> {
    GLOBALS.iter().map(|g| crate::flow::canon(&dir.join(g))).collect()
}

/// Return the modification time of `p`, or None when it cannot be read.
fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Return the Unix time `t` in seconds.
fn secs(t: SystemTime) -> f64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Freeze again the artboards `ids` of canvas `canvas` (every artboard of it with a freeze-source when `ids` is empty) from
/// the pages they were frozen from, in one browser, and return one result per artboard in the order asked, one failure never
/// stopping the others: {id, status: "published", rev, deps} when its HTML changed (its rev grows by 1, its state, comments
/// and pins stay), {id, status: "unchanged", rev, deps} when the new HTML is the stored one (nothing is published; only its
/// freeze-source changes), {id, status: "skipped", reason} for an artboard with no freeze-source, archived, generating or
/// approved (see `Store::approved`), and {id, status: "error", error} when its page did not answer or could not be frozen.
/// Each artboard frozen again gets its new freeze-source with `deps`, `at` and `stale` null. An approved artboard keeps its
/// HTML and rev, since it is the reference `verify` compares against: its freeze-source gets `stale` (the time its code was
/// first seen changed) and the canvas status names it. A page of this computer that does not answer gets its project's dev
/// server first (see [`up`]). Only one refreeze of a canvas runs at a time; another waits for it. Each published artboard
/// sends the canvas a live artboard event. Fail with `NotFound` for an unknown canvas.
pub(crate) fn refreeze(app: &App, canvas: &str, ids: &[String]) -> Result<Value> {
    app.store.get_canvas(canvas)?;
    while !app.rounds.lock().unwrap_or_else(|e| e.into_inner()).insert(canvas.to_string()) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let out = round(app, canvas, ids);
    app.rounds.lock().unwrap_or_else(|e| e.into_inner()).remove(canvas);
    used(app, canvas);
    out
}

/// Run the refreeze of [`refreeze`] while the caller holds canvas `canvas` in `App::rounds`.
fn round(app: &App, canvas: &str, ids: &[String]) -> Result<Value> {
    let st = &app.store;
    let all = st.sources(canvas)?;
    let ids: Vec<String> = if ids.is_empty() { all.iter().filter_map(|a| a["id"].as_str().map(str::to_string)).collect() } else { ids.to_vec() };
    let mut results: Vec<Value> = Vec::new();
    let mut todo: Vec<(usize, Value)> = Vec::new();
    let mut stale: Vec<Value> = Vec::new();
    let mut origins: HashMap<String, std::result::Result<(), String>> = HashMap::new();
    for id in &ids {
        let Some(a) = all.iter().find(|a| a["id"] == id.as_str()) else {
            results.push(json!({"id": id, "status": "skipped", "reason": "not frozen from a page: publish it with --url first"}));
            continue;
        };
        let state = a["state"].as_str().unwrap_or("");
        let url = a["source"]["url"].as_str().unwrap_or("").to_string();
        if st.approved(id)? {
            if a["source"]["stale"].is_null() {
                let mut s = a["source"].clone();
                s["stale"] = json!(now());
                st.set_source(id, &s)?;
            }
            stale.push(json!(id));
            results.push(json!({"id": id, "status": "skipped", "reason": format!("approved: run anyfeedback verify --canvas {canvas} --artboard {id} --url {url}, or republish on purpose with anyfeedback publish --canvas {canvas} --artboard {id}")}));
            continue;
        }
        if state == "archived" || state == "generating" {
            results.push(json!({"id": id, "status": "skipped", "reason": state}));
            continue;
        }
        let ready = origins.entry(url.clone()).or_insert_with(|| up(app, canvas, &url).map(|_| ()).map_err(|e| e.to_string())).clone();
        if let Err(e) = ready {
            results.push(json!({"id": id, "status": "error", "error": e}));
            continue;
        }
        results.push(Value::Null);
        todo.push((results.len() - 1, a.clone()));
    }
    if !stale.is_empty() {
        st.set_status(canvas, "code changed since approval: run verify", &stale, 3600)?;
        app.emit(canvas, "status");
    }
    if todo.is_empty() { return Ok(Value::Array(results)); }
    let jobs: Vec<Value> = todo.iter().map(|(_, a)| {
        let s = &a["source"];
        let seed = s["label"].as_str().or(a["label"].as_str()).unwrap_or("");
        json!({"url": s["url"], "out": crate::home().join("snapshots").join(canvas).join(format!("refreeze-{}.html", a["id"].as_str().unwrap_or(""))).to_string_lossy(),
               "width": s["width"].as_i64().unwrap_or(1100), "maxAssetKb": 2048, "wait": s["wait"], "click": s["click"], "before": s["before"], "state": s["state"],
               "clip": s["clip"], "clipSeconds": s["clip_seconds"], "data": s["data"], "seed": seed, "scroll": s["scroll"]})
    }).collect();
    let at = now();
    let reports = match crate::cli::snapshot_batch(&jobs) {
        Ok(r) => r,
        Err(e) => {
            for (i, a) in &todo { results[*i] = json!({"id": a["id"], "status": "error", "error": e}); }
            return Ok(Value::Array(results));
        }
    };
    for ((i, a), rep) in todo.iter().zip(reports) {
        let id = a["id"].as_str().unwrap_or("");
        results[*i] = once(app, canvas, a, &rep, at).unwrap_or_else(|e| json!({"id": id, "status": "error", "error": e.to_string()}));
    }
    Ok(Value::Array(results))
}

/// Publish the freeze `rep` (an AnySnap report) of artboard `a` ({id, label, state, source}) of canvas `canvas`, started at
/// `at`, when its HTML, inlined like a publish and with its data: URIs stored apart, differs from the stored one; else keep
/// only its new freeze-source. Return its result line (see [`refreeze`]).
fn once(app: &App, canvas: &str, a: &Value, rep: &Value, at: f64) -> Result<Value> {
    let id = a["id"].as_str().unwrap_or("");
    if !rep["error"].is_null() {
        return Ok(json!({"id": id, "status": "error", "error": rep["message"].as_str().unwrap_or(rep["error"].as_str().unwrap_or("error"))}));
    }
    let url = a["source"]["url"].as_str().unwrap_or("");
    let html = std::fs::read_to_string(rep["file"].as_str().unwrap_or(""))?;
    let (frozen, _) = crate::freeze::freeze(&html, url);
    let source = crate::cli::source_of(a["source"].clone(), url, rep, at);
    let deps = source["deps"].as_array().map_or(0, Vec::len);
    let (stored, _) = app.store.artboard_html(id)?;
    if crate::blob::extract(&frozen).0 == stored {
        app.store.set_source(id, &source)?;
        let rev = app.store.get_canvas(canvas)?["artboards"].as_array().and_then(|l| l.iter().find(|x| x["id"] == id).map(|x| x["rev"].clone())).unwrap_or(Value::Null);
        return Ok(json!({"id": id, "status": "unchanged", "rev": rev, "deps": deps}));
    }
    if frozen.len() > crate::server::MAX_HTML { return Err(Error::TooLarge); }
    let r = app.store.publish_with(canvas, a["label"].as_str().unwrap_or(""), Some(&frozen), Some(id), None, None, None, None, None, Some(&source))?;
    app.emit(canvas, "artboard");
    Ok(json!({"id": id, "status": "published", "rev": r["rev"], "deps": deps}))
}

/// Look once at the files of every watched canvas (see `App::views`) bound to a project, and refreeze the artboards whose
/// files changed. An artboard's files are those its freeze-source `deps` map to (see [`file_of`]) plus the project's global
/// files (see [`globals`]); only artboards frozen from a page of this computer count. A canvas seen for the first time while
/// watched gets its project's dev server started (see [`up`]) and marks the artboards with a file changed after their
/// `at`; afterwards a file whose modification time changes marks the artboards that use it. Once no file of the canvas
/// changed for 500 ms, the marked artboards are refrozen in one [`refreeze`] in a thread of its own, at most one per canvas
/// at a time; changes seen meanwhile wait for the next one. Artboards whose `deps` map to no file change only with the
/// global files. A canvas no longer watched is forgotten, so watching it again catches up by `at`.
pub(crate) fn tick(app: &Arc<App>, w: &mut Watch) {
    let watched: HashSet<String> = app.views.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
    w.canvases.retain(|c, _| watched.contains(c));
    for canvas in watched {
        let Ok(project) = app.store.project(&canvas) else { continue };
        let Some(dir) = project["dir"].as_str().map(PathBuf::from) else { w.canvases.remove(&canvas); continue };
        let Ok(list) = app.store.sources(&canvas) else { continue };
        let list: Vec<&Value> = list.iter().filter(|a| loopback(a["source"]["url"].as_str().unwrap_or("")).is_some()).collect();
        let mut users: HashMap<PathBuf, Vec<(String, f64)>> = HashMap::new();
        let global = globals(&dir);
        for a in &list {
            let (id, at) = (a["id"].as_str().unwrap_or("").to_string(), a["source"]["at"].as_f64().unwrap_or(0.0));
            let own: Vec<PathBuf> = a["source"]["deps"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|d| file_of(&dir, d)).collect();
            for f in own.into_iter().chain(global.iter().cloned()) {
                let u = users.entry(f).or_default();
                if !u.iter().any(|(x, _)| *x == id) { u.push((id.clone(), at)); }
            }
        }
        let first = !w.canvases.contains_key(&canvas);
        let s = w.canvases.entry(canvas.clone()).or_insert_with(|| Seen { mtimes: HashMap::new(), pending: HashSet::new(), changed: Instant::now() });
        if first {
            if let Some(url) = list.first().and_then(|a| a["source"]["url"].as_str()).map(str::to_string) {
                let (a, c) = (app.clone(), canvas.clone());
                std::thread::spawn(move || { let _ = up(&a, &c, &url); });
            }
        }
        for (f, ids) in &users {
            let m = mtime(f);
            match s.mtimes.get(f) {
                Some(old) if *old != m => { s.pending.extend(ids.iter().map(|(i, _)| i.clone())); s.changed = Instant::now(); }
                Some(_) => {}
                None => {
                    let late: Vec<String> = ids.iter().filter(|(_, at)| m.is_some_and(|t| secs(t) > *at)).map(|(i, _)| i.clone()).collect();
                    if !late.is_empty() { s.pending.extend(late); s.changed = Instant::now(); }
                }
            }
            s.mtimes.insert(f.clone(), m);
        }
        s.mtimes.retain(|f, _| users.contains_key(f));
        if s.pending.is_empty() || s.changed.elapsed() < Duration::from_millis(500) { continue; }
        if !app.rounds.lock().unwrap_or_else(|e| e.into_inner()).insert(canvas.clone()) { continue; }
        let ids: Vec<String> = s.pending.drain().collect();
        let a = app.clone();
        std::thread::spawn(move || {
            let _ = round(&a, &canvas, &ids);
            a.rounds.lock().unwrap_or_else(|e| e.into_inner()).remove(&canvas);
            used(&a, &canvas);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paths map to the project's files, its public folder and absolute /@fs paths; virtual modules, pre-bundled
    /// dependencies, routes and missing files map to nothing.
    #[test]
    fn deps_map_to_existing_files_only() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-map-{}", rand::random::<u64>()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("public")).unwrap();
        std::fs::write(dir.join("src/a b.tsx"), "x").unwrap();
        std::fs::write(dir.join("public/logo.svg"), "x").unwrap();
        let abs = crate::flow::canon(&dir.join("src/a b.tsx")).to_string_lossy().replace('\\', "/");
        assert_eq!(file_of(&dir, "/src/a%20b.tsx"), Some(crate::flow::canon(&dir.join("src/a b.tsx"))));
        assert_eq!(file_of(&dir, "/logo.svg"), Some(crate::flow::canon(&dir.join("public/logo.svg"))));
        assert_eq!(file_of(&dir, &format!("/@fs/{}", abs.trim_start_matches('/'))), Some(crate::flow::canon(&dir.join("src/a b.tsx"))));
        assert_eq!(file_of(&dir, "/@vite/client"), None);
        assert_eq!(file_of(&dir, "/node_modules/.vite/deps/react.js"), None);
        assert_eq!(file_of(&dir, "/conta/seguranca"), None);
        assert_eq!(file_of(&dir, "/"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only http(s) pages of 127.0.0.1, localhost or [::1] have a loopback origin.
    #[test]
    fn loopback_origin_of_local_pages_only() {
        assert_eq!(loopback("http://127.0.0.1:5196/a?x"), Some("http://127.0.0.1:5196".into()));
        assert_eq!(loopback("http://localhost:3000"), Some("http://localhost:3000".into()));
        assert_eq!(loopback("http://[::1]:8080/"), Some("http://[::1]:8080".into()));
        assert_eq!(loopback("https://example.com/a"), None);
        assert_eq!(loopback("http://127.0.0.1.evil.com/"), None);
    }

    /// A script name is checked against package.json, and anything but a plain script name is refused.
    #[test]
    fn run_accepts_package_scripts_only() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-run-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), r#"{"scripts": {"dev": "vite"}}"#).unwrap();
        assert!(script(&dir, "dev").is_ok());
        assert!(script(&dir, "build").is_err());
        assert!(script(&dir, "dev && calc").is_err());
        assert!(script(Path::new("relative"), "dev").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only the paths of the page's own origin count, without query, each once and sorted.
    #[test]
    fn deps_keep_own_origin_paths_once() {
        let reqs = json!(["http://127.0.0.1:5196/src/main.tsx?t=1", "http://127.0.0.1:5196/@vite/client", "http://127.0.0.1:5196/src/main.tsx",
                          "https://fonts.example/x.woff2", "http://127.0.0.1:51960/other.js", "http://127.0.0.1:5196/a?popover"]);
        assert_eq!(crate::cli::deps("http://127.0.0.1:5196/a", &reqs), vec!["/@vite/client", "/a", "/src/main.tsx"]);
    }
}
