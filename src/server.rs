use crate::store::{now, Store};
use crate::{flow, home, shelf, Error, Result};
use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, Response};
use axum::Router;
use base64::Engine;
use regex::Regex;
use rust_embed::RustEmbed;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Notify};

pub const MAX_BODY: usize = 22 * 1024 * 1024;
pub const MAX_IMPORT: usize = crate::anyc::MAX_ANYC / 3 * 4 + 8 * 1024 * 1024;
pub const MAX_HTML: usize = 20 * 1024 * 1024;
pub const DEFAULT_PORT: u16 = 4780;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const PRESENCE_TTL: f64 = 30.0;
const VIEW_H: f64 = 900.0;
const EMBED: &str = "'self' http://127.0.0.1:* http://localhost:*";
const QUOTE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~').remove(b'/');
const AGENT_COLORS: [&str; 8] = ["#7c5cff", "#ff7a1a", "#ff4d8d", "#12b5cb", "#2f7bf5", "#e5484d", "#f2b705", "#0bb37a"];

#[derive(RustEmbed)]
#[folder = "skills/anyfeedback/assets"]
struct Assets;

pub struct App {
    pub store: Store,
    port: u16,
    events: broadcast::Sender<(String, String)>,
    chat: Notify,
    presence: Mutex<HashMap<String, HashMap<String, Value>>>,
    lan: Mutex<Option<Lan>>,
    views: Mutex<HashMap<String, usize>>,
    watchers: Mutex<HashMap<String, (u128, u32)>>,
    kept: Mutex<std::collections::VecDeque<(String, String)>>,
    quit: Notify,
    cuts: std::sync::mpsc::Sender<(String, String)>,
}

const CUTS: (Duration, Duration) = (Duration::from_millis(1500), Duration::from_secs(20));

/// How many pages left by the person the server holds for their pictures, and the most bytes each may have.
const KEPT: usize = 16;
const MAX_KEPT: usize = 8 << 20;

struct ViewGuard {
    app: Arc<App>,
    canvas: String,
}

impl Drop for ViewGuard {
    fn drop(&mut self) {
        let mut v = self.app.views.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = v.get_mut(&self.canvas) {
            *n -= 1;
            if *n == 0 { v.remove(&self.canvas); }
        }
    }
}

/// The local network access while it is on: the secret `key` of its links, the `port` it listens on at every address of the
/// computer, the addresses of the devices that opened a link with the key, and the task serving it.
struct Lan {
    key: String,
    port: u16,
    until: f64,
    allowed: HashMap<IpAddr, Device>,
    sites: HashSet<u16>,
    task: tokio::task::JoinHandle<()>,
}

/// What the local network access knows of a device it admitted: the name its person writes with, empty until one is given, and what it asked for in the minute that began at `since`.
struct Device { name: String, since: Instant, reads: u32, writes: u32 }

/// How long the local network access stays on, in seconds: 8 hours, a day of work.
const LAN_TTL: f64 = 8.0 * 3600.0;
/// Most reads of one device in a minute: twice what the largest page (120 artboards) asks for when it opens, with its pictures and their files.
const LAN_READS: u32 = 3000;
/// Most writes of one device in a minute: one a second, more than a person does by hand.
const LAN_WRITES: u32 = 60;

impl Device {
    /// Return a device that asked for nothing yet.
    fn new() -> Device { Device { name: String::new(), since: Instant::now(), reads: 0, writes: 0 } }

    /// Count one more request, a write or a read, and return the seconds to wait when it is over the limit of the minute, or None when it may go on.
    fn count(&mut self, write: bool) -> Option<u64> {
        if self.since.elapsed() >= Duration::from_secs(60) { (self.since, self.reads, self.writes) = (Instant::now(), 0, 0); }
        let (n, most) = if write { (&mut self.writes, LAN_WRITES) } else { (&mut self.reads, LAN_READS) };
        *n = n.saturating_add(1);
        (*n > most).then(|| 60u64.saturating_sub(self.since.elapsed().as_secs()).max(1))
    }

    /// Put in the write body `b` the name of this device: the first one it wrote with, which it keeps while the access is on; until then, and while the page
    /// sends the name of a person who gave none ("You" or "Você"), the body keeps what it has.
    fn sign(&mut self, b: &mut Value) {
        let given = b["author"].as_str().unwrap_or("").trim().to_string();
        if self.name.is_empty() && !["", "You", "Você"].contains(&given.as_str()) { self.name = given; }
        if !self.name.is_empty() && b.is_object() { b["author"] = json!(self.name); }
    }
}

type Resp = Response<Body>;

/// Return the stable cursor color of an agent name, picked from AGENT_COLORS by the sum of its code points.
pub fn agent_color(name: &str) -> &'static str {
    AGENT_COLORS[name.chars().map(|c| c as usize).sum::<usize>() % AGENT_COLORS.len()]
}

/// Return the CSS text `css` (a stylesheet or the declarations of a style attribute) with every viewport-height length (`vh`,
/// `dvh`, `svh`, `lvh`) of its declarations written as pixels of a `view_h`-pixel viewport, so a screen keeps the layout of a
/// browser window however tall its frame on the canvas grows. What comes before a `{` (selectors, whose class names may hold
/// `vh`, and the conditions of at-rules), names, strings, `url()` and comments stay as they are; `view_h` 0 returns `css` as it is.
fn fixed_vh(css: &str, view_h: f64) -> String {
    if view_h <= 0.0 { return css.to_string(); }
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r##"(?is)/\*.*?(?:\*/|$)|"(?:\\.|[^"\\\n])*"?|'(?:\\.|[^'\\\n])*'?|&quot;.*?(?:&quot;|$)|url\(\s*(?:"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')?(?:\\.|[^)\\])*\)?|(?:--|#|-?(?:[a-z_]|[^\x00-\x7f]|\\.))(?:[\w-]|[^\x00-\x7f]|\\.)*|(-?\d*\.?\d+(?:e[+-]?\d+)?)(%|-{0,2}[a-z_][\w-]*)?|[{};]"##).unwrap());
    let (mut out, mut part, mut start, mut last) = (String::with_capacity(css.len()), String::new(), 0, 0);
    for c in TOKEN.captures_iter(css) {
        let Some(m) = c.get(0) else { continue };
        match (c.get(1), c.get(2), m.as_str()) {
            (Some(n), Some(unit), _) if ["vh", "dvh", "svh", "lvh"].iter().any(|u| unit.as_str().eq_ignore_ascii_case(u)) => {
                let px = n.as_str().parse::<f64>().unwrap_or(0.0) * view_h / 100.0;
                part.push_str(&css[last..m.start()]);
                part.push_str(&format!("{}px", (px * 100.0).round() / 100.0));
            }
            (_, _, "{") => { out.push_str(&css[start..m.end()]); part.clear(); start = m.end(); }
            (_, _, "}" | ";") => { out.push_str(&part); out.push_str(&css[last..m.end()]); part.clear(); start = m.end(); }
            _ => continue,
        }
        last = m.end();
    }
    out + &part + &css[last..]
}

/// Inline script that cancels every Ctrl or Cmd wheel event of the page, a touchpad pinch included, from the first moment the
/// page parses, so a pinch over an artboard that is still loading never scales the window around it.
const PINCH_GUARD: &str = "<script data-af>addEventListener('wheel',e=>{if(e.ctrlKey||e.metaKey)e.preventDefault()},{passive:false,capture:true})</script>";

/// Inline script that forces `overscroll-behavior: auto` on the root of the page before its first paint. In Chromium, a root with
/// any other value, over a body with overflow hidden and a filtered nested svg, sends the renderer into an endless loop, and the
/// page can be painted before the bridge script at its end arrives.
const OVERSCROLL_AUTO: &str = "<script data-af>document.documentElement.style.setProperty('overscroll-behavior','auto','important')</script>";

/// Return the address `addr` of a stylesheet with `vh=<view_h>` in its query, which makes this server answer that file for a
/// viewport `view_h` px tall; one that is not relative to its page is returned as it is.
fn sized(addr: &str, view_h: f64) -> String {
    if addr.is_empty() || addr.starts_with(['/', '#']) || addr.contains(':') { return addr.to_string(); }
    let (path, frag) = addr.split_at(addr.find('#').unwrap_or(addr.len()));
    format!("{path}{}vh={view_h}{frag}", if path.contains('?') { '&' } else { '?' })
}

/// Return the stylesheet text `css` as a viewport `view_h` px tall shows it: see `fixed_vh`, with the stylesheets it imports
/// asked for that height (see `sized`) when it is not VIEW_H, the one a file is answered for without a height.
fn sheet(css: &str, view_h: f64) -> String {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(@import\s+(?:url\(\s*)?["']?)([^"')\s;]+)"#).unwrap());
    let css = fixed_vh(css, view_h);
    if view_h == VIEW_H { return css; }
    IMPORT.replace_all(&css, |c: &regex::Captures| format!("{}{}", &c[1], sized(&c[2], view_h))).into_owned()
}

/// Return the page `html` as a viewport `view_h` px tall shows it, however tall its frame is: `sheet` applied to the content of
/// its <style> elements, `fixed_vh` to its style attributes, and the stylesheets it links asked for that height (see `sized`)
/// when it is not VIEW_H.
pub(crate) fn at_height(html: &str, view_h: f64) -> String {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)(<style\b[^>]*>)(.*?)(</style>)|(\sstyle\s*=\s*)("[^"]*"|'[^']*')"#).unwrap());
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<link\b[^>]*\bstylesheet\b[^>]*>").unwrap());
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(\shref\s*=\s*["']?)([^"'\s>]+)"#).unwrap());
    let html = BLOCK.replace_all(html, |c: &regex::Captures| match c.get(1) {
        Some(open) => format!("{}{}{}", open.as_str(), sheet(&c[2], view_h), &c[3]),
        None => { let (q, v) = c[5].split_at(1); format!("{}{q}{}{q}", &c[4], fixed_vh(&v[..v.len() - 1], view_h)) }
    });
    if view_h == VIEW_H { return html.into_owned(); }
    LINK.replace_all(&html, |c: &regex::Captures| HREF.replace(&c[0], |h: &regex::Captures| format!("{}{}", &h[1], sized(&h[2], view_h))).into_owned()).into_owned()
}

/// Return `html` as `at_height` shows it at viewport height `view_h`, with `PINCH_GUARD` and `OVERSCROLL_AUTO` placed right after its leading doctype, <html> and <head> tags (at the start when it has none),
/// and the bridge script tag for `artboard_id` placed before the last </body>, or appended when there is none.
fn inject(html: &str, artboard_id: &str, view_h: f64) -> String {
    let html = at_height(html, view_h);
    static LEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)^(\s*<!doctype[^>]*>)?(\s*<html\b[^>]*>)?(\s*<head\b[^>]*>)?").unwrap());
    let at = LEAD.find(&html).map_or(0, |m| m.end());
    let html = format!("{}{PINCH_GUARD}{OVERSCROLL_AUTO}{}", &html[..at], &html[at..]);
    let tag = format!(r#"<script src="/bridge.js" data-artboard="{artboard_id}"></script>"#);
    match html.to_lowercase().rfind("</body>") {
        Some(i) if html.is_char_boundary(i) => format!("{}{tag}{}", &html[..i], &html[i..]),
        _ => format!("{html}{tag}"),
    }
}

/// Build a complete response with status `code`, content type `ctype`, `Cache-Control: no-store`, the Content-Security-Policy
/// `csp` when given, and `body`.
fn send(code: u16, body: impl Into<Body>, ctype: &str, csp: Option<&str>) -> Resp {
    let mut r = Response::builder().status(code).header(header::CONTENT_TYPE, ctype).header(header::CACHE_CONTROL, "no-store");
    if let Some(c) = csp { r = r.header("Content-Security-Policy", c); }
    r.body(body.into()).unwrap()
}

/// Return the screen page `r` with `Cache-Control: private, max-age=31536000, immutable` when the query `q` names its revision
/// (`r=`), so the browser keeps each revision of a screen and a new revision gets a new URL; unchanged (`no-store`) otherwise.
fn by_revision(mut r: Resp, q: &str) -> Resp {
    if !param(q, "r").is_empty() {
        r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=31536000, immutable"));
    }
    r
}

/// Build a 200 response of `data` that the browser keeps and asks again with If-None-Match: `Cache-Control: no-cache` and an ETag
/// made of the SHA-256 of `data`, so an unchanged file comes back as an empty 304 and keeps its parsed copy.
fn reusable(data: Vec<u8>, ctype: &str, csp: Option<&str>) -> Resp {
    let tag = format!("\"{}\"", &format!("{:x}", Sha256::digest(&data))[..16]);
    let mut r = send(200, data, ctype, csp);
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    r.headers_mut().insert(header::ETAG, HeaderValue::from_str(&tag).unwrap());
    r
}

/// Return `r` as an empty 304 Not Modified, with the Access-Control-Allow-Origin of `r` so a copy the browser kept without one gets
/// it, when its ETag matches the request's If-None-Match `seen`; unchanged otherwise.
fn unchanged(r: Resp, seen: Option<&HeaderValue>) -> Resp {
    match (r.headers().get(header::ETAG), seen) {
        (Some(t), Some(s)) if t == s => {
            let mut n = Response::builder().status(304).body(Body::empty()).unwrap();
            for k in [header::ETAG, header::CACHE_CONTROL, header::ACCESS_CONTROL_ALLOW_ORIGIN] { if let Some(v) = r.headers().get(&k) { n.headers_mut().insert(k, v.clone()); } }
            n
        }
        _ => r,
    }
}

/// Build a JSON response with status `code`.
fn js(code: u16, v: &Value) -> Resp {
    typed(send(code, v.to_string(), "application/json; charset=utf-8", None))
}

/// Build the JSON error response of `e`: 404, 400, 409, 413 or 500 with {"error": message}, and 413 with
/// {"error": message, "limit": {kind, max, value}} for a `Limit`.
fn fail(e: Error) -> Resp {
    let code = match e { Error::NotFound(_) => 404, Error::Bad(_) => 400, Error::Conflict(_) => 409, Error::TooLarge | Error::Limit { .. } => 413, Error::Internal(_) | Error::Copy { .. } => 500 };
    let mut v = json!({"error": e.to_string()});
    if matches!(e, Error::Limit { .. }) { v["limit"] = e.limit(); }
    js(code, &v)
}

/// Serve the embedded asset `name` as a revalidated file (see `reusable`) with content type `ctype`, which the browser never guesses again, or 404.
fn asset(name: &str, ctype: &str) -> Resp {
    match Assets::get(name) {
        Some(f) => typed(reusable(f.data.into_owned(), ctype, None)),
        None => js(404, &json!({"error": "not found"})),
    }
}

/// Serve the embedded page `name` as `asset` does, with the policy of `page_policy`, `ancestors` being the origins that may frame it.
fn page(name: &str, ancestors: &str) -> Resp {
    let mut r = asset(name, "text/html; charset=utf-8");
    if let Some(p) = Assets::get(name).and_then(|f| HeaderValue::from_str(&page_policy(&String::from_utf8_lossy(&f.data), ancestors)).ok()) { r.headers_mut().insert(header::CONTENT_SECURITY_POLICY, p); }
    r
}

/// Return `r` with the header that keeps the browser to its content type.
fn typed(mut r: Resp) -> Resp {
    r.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    r
}

/// Return the Content-Security-Policy of the page `html` of this server, framed only by `ancestors`: it runs the scripts of this server and the ones written in it, each by the hash of its text as the
/// browser reads it, and no other; it loads and calls only this server, plus the Google font its style sheet names. An artboard comes in a frame with a policy of its own, so this one does not reach it.
fn page_policy(html: &str, ancestors: &str) -> String {
    static OWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<script>(.*?)</script>").unwrap());
    let own: String = OWN.captures_iter(&html.replace("\r\n", "\n")).map(|c| format!(" 'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&c[1])))).collect();
    format!("default-src 'self'; script-src 'self'{own}; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src 'self' https://fonts.gstatic.com data:; img-src 'self' data: blob:; \
             object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors {ancestors}")
}

/// Return the text at `key` of the request body `b`, "" when it is missing or null; other values become their JSON text.
fn text(b: &Value, key: &str) -> String {
    match b.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// Return the text at `key` of `b`, failing with `Bad` naming the key when it is missing.
fn need(b: &Value, key: &str) -> Result<String> {
    if b.get(key).is_none_or(Value::is_null) { return Err(Error::Bad(format!("missing {key}"))); }
    Ok(text(b, key))
}

/// Return the text at `key` of `b` when it is present and not empty.
fn some(b: &Value, key: &str) -> Option<String> {
    Some(text(b, key)).filter(|s| !s.is_empty())
}

/// Return the first `n` characters of `s`.
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Return the value at `key` of `b` as a finite number, or None when it is missing or null; fail with `Bad` when it is anything
/// else.
fn num(b: &Value, key: &str) -> Result<Option<f64>> {
    match b.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()).map(Some).ok_or_else(|| Error::Bad(format!("not a number: {n}"))),
        Some(v) => Err(Error::Bad(format!("not a number: {v}"))),
    }
}

/// Return the first value of the query parameter `key` in the query string `q`, percent-decoded, or "".
fn param(q: &str, key: &str) -> String {
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            let v = v.replace('+', " ");
            return percent_encoding::percent_decode_str(&v).decode_utf8_lossy().into_owned();
        }
    }
    String::new()
}

static RE: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [("file", r"^/api/files/([a-z0-9]+)$"), ("download", r"^/api/files/([a-z0-9]+)/download$"), ("rename", r"^/api/files/([a-z0-9]+)/rename$"),
     ("fbin", r"^/api/files/([a-z0-9]+)/(trash|restore|purge|archive|unarchive)$"), ("fmove", r"^/api/files/([a-z0-9]+)/move$"), ("fstatus", r"^/api/files/([a-z0-9]+)/status$"),
     ("folder", r"^/api/folders/([a-z0-9]+)/(rename|delete)$"), ("freview", r"^/api/folders/([a-z0-9]+)/review$"),
     ("page", r"^/c/([a-z0-9]+)$"), ("art", r"^/a/([a-z0-9]+)$"), ("artv", r"^/a/([a-z0-9]+)/v/(\d{1,9})$"), ("blob", r"^/b/([0-9a-f]{64})$"), ("flowfile", r"^/f/([a-z0-9]+)/(.+)$"), ("canvas", r"^/api/canvas/([a-z0-9]+)$"),
     ("cv", r"^/api/canvas/([a-z0-9]+)/([a-z]+)$"), ("abstate", r"^/api/artboards/([a-z0-9]+)/(state|delete)$"), ("comment", r"^/api/comments/(\d+)$"),
     ("cverb", r"^/api/comments/(\d+)/(answer|claim|hear|reply|resolve|fail|delete|step|reopen|state|stop|order)$"), ("brief", r"^/api/(files|canvas|artboards)/([a-z0-9]+)/brief$"), ("sbrief", r"^/api/canvas/([a-z0-9]+)/artboards/([a-z0-9][a-z0-9-]{0,62})/brief$"),
     ("cart", r"^/api/canvas/([a-z0-9]+)/artboards/([a-z0-9][a-z0-9-]{0,62})/(state|verify|check|delete)$"),
     ("dup", r"^/api/canvas/([a-z0-9]+)/duplicate$"),
     ("verify", r"^/api/artboards/([a-z0-9]+)/verify$"), ("source", r"^/api/artboards/([a-z0-9]+)/source$")]
        .into_iter().map(|(k, r)| (k, Regex::new(r).unwrap())).collect()
});

/// Return the route that `method` on `path` asks for as the API documents it, such as `GET /api/canvas/{id}`, or, outside the API, its
/// first part alone, such as `GET /c/…`, and `/f/… page` for a page of a flow; `other` when it is neither. No part of `path`
/// that names something of the person is in it.
fn template(method: &str, path: &str) -> String {
    static PATHS: LazyLock<Vec<String>> = LazyLock::new(|| {
        let doc: Value = Assets::get("openapi.json").and_then(|f| serde_json::from_slice(&f.data).ok()).unwrap_or(Value::Null);
        doc["paths"].as_object().map(|p| p.keys().cloned().collect()).unwrap_or_default()
    });
    let parts: Vec<&str> = path.split('/').collect();
    let fits = |t: &&String| t.split('/').count() == parts.len() && t.split('/').zip(&parts).all(|(a, b)| a == *b || a.starts_with('{'));
    let known = PATHS.iter().filter(fits).min_by_key(|t| t.matches('{').count()).cloned();
    let route = known.unwrap_or_else(|| match (parts.get(1).copied().unwrap_or(""), path.ends_with(".html")) {
        ("", _) => "/".into(),
        ("f", true) => "/f/… page".into(),
        (first @ ("a" | "c" | "f" | "i"), _) => format!("/{first}/…"),
        _ => "other".into(),
    });
    format!("{method} {route}")
}

/// Run `f`, which answers `method` on `path`, counting it under its route (see `template`) with the bytes of its answer.
fn counted(method: &str, path: &str, f: impl FnOnce() -> Resp) -> Resp {
    crate::meter::run(&template(method, path), |r: &Resp| axum::body::HttpBody::size_hint(r.body()).exact().unwrap_or(0), f)
}

/// Return a new runtime for the server (see `run`). Its threads for blocking work end after half a second without any, so the memory
/// each one holds goes away after a burst even while watches keep asking.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread().thread_keep_alive(Duration::from_millis(500)).enable_all().build()
}

/// Return the brief kind (file, page or artboard) that the collection `segment` of a brief route (files, canvas or artboards) names.
fn brief_kind(segment: &str) -> &'static str {
    match segment { "files" => "file", "canvas" => "page", _ => "artboard" }
}

/// Match `path` against the route named `name` and return its captured groups.
fn route<'a>(name: &str, path: &'a str) -> Option<Vec<&'a str>> {
    let re = &RE.iter().find(|(k, _)| *k == name)?.1;
    re.captures(path).map(|c| c.iter().skip(1).map(|m| m.map(|m| m.as_str()).unwrap_or("")).collect())
}

/// Return the HTML of artboard `aid` of canvas `cid` as the canvas shows it (a flow screen with its parts placed), with the
/// store's source of it (see `Store::artboard_source`).
fn shown(st: &Store, cid: &str, aid: &str) -> Result<(String, (String, String, Option<(std::path::PathBuf, std::path::PathBuf)>))> {
    let src = st.artboard_source(cid, aid)?;
    let html = match &src.2 { Some((_, dir)) => flow::assemble(dir, &src.0).0, None => src.0.clone() };
    Ok((html, src))
}

/// Give each comment of `items` on an artboard of a flow its `artboard_label`, and each that sits on an element of an artboard its `element`, as the artboard has it now: {selector, text: what
/// it says, cut to 120 characters, null when it cannot be read, gone: true when the artboard no longer has it}. A comment on
/// an area gets the element that fills most of it, and the last decision of the person on each canvas `page`: {approved, of, left}, how many artboards of that page are
/// approved, out of how many, and the labels of the others.
fn with_elements(st: &Store, items: &mut [Value]) {
    let mut flows: HashMap<String, Option<(std::path::PathBuf, Value)>> = HashMap::new();
    let mut pages: HashMap<(String, String), Option<String>> = HashMap::new();
    let mut last: HashMap<String, usize> = HashMap::new();
    for (i, it) in items.iter_mut().enumerate() {
        let at = (text(it, "canvas_id"), text(it, "artboard_id"));
        if it["artboard_label"].is_null() && !at.1.is_empty() {
            let flow = flows.entry(at.0.clone()).or_insert_with(|| st.flow_data(&at.0).ok().flatten());
            let of = |v: &Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
            let screens = flow.iter().flat_map(|(_, d)| of(d, "screens"));
            if let Some(s) = screens.flat_map(|s| of(&s, "variants").into_iter().chain([s])).find(|s| s["id"] == at.1) { it["artboard_label"] = s["label"].clone(); }
        }
        if it["anchor"]["kind"] == "verdict" {
            last.insert(at.0, i);
            continue;
        }
        let sel = it["anchor"]["selector"].as_str().or(it["anchor"]["base"]["selector"].as_str()).unwrap_or("").to_string();
        if sel.is_empty() || sel == "body" || at.1.is_empty() { continue; }
        let flow = flows.entry(at.0.clone()).or_insert_with(|| st.flow_data(&at.0).ok().flatten());
        let Some(html) = pages.entry(at.clone()).or_insert_with(|| {
            let html = st.page(&at.0, flow, &at.1).ok()?.0;
            Some(match flow { Some((dir, _)) => flow::assemble(dir, &html).0, None => html })
        }) else { continue };
        it["element"] = match crate::node::get(html, &sel, true) {
            Ok((h, _)) => json!({"selector": sel, "text": crate::node::cut(&crate::node::text_of(&h), 120)}),
            Err(Error::NotFound(_)) => json!({"selector": sel, "text": null, "gone": true}),
            Err(_) => json!({"selector": sel, "text": null}),
        };
    }
    for (cid, i) in last {
        let Ok(c) = st.get_canvas(&cid) else { continue };
        let r = crate::store::review(&c);
        let of = |k: &str| r[k].as_array().cloned().unwrap_or_default();
        let left: Vec<Value> = ["rejected", "commented", "to_see"].into_iter().flat_map(of).map(|a| a["label"].clone()).collect();
        items[i]["page"] = json!({"approved": of("approved").len(), "of": of("approved").len() + left.len(), "left": left});
    }
}

/// Return the files of the JSON object `v`, {path: base64 bytes, or null for a deleted file}, as changes of a flow; fail with
/// `Bad` when one is not base64.
fn sent_files(v: &Value) -> Result<Vec<shelf::Change>> {
    v.as_object().into_iter().flatten().map(|(rel, b)| Ok((rel.clone(), match b.as_str() {
        Some(t) => Some(base64::engine::general_purpose::STANDARD.decode(t).map_err(|e| Error::Bad(format!("{rel} is not base64: {e}")))?),
        None => None,
    }))).collect()
}

/// Return the change the body `b` of a patch asks for: exactly one of `html`, `text` and `attr` ("name=value" sets it, a bare
/// "name" removes it); fail with `Bad` otherwise.
fn op_of(b: &Value) -> Result<crate::node::Op> {
    let given: Vec<&str> = ["html", "text", "attr"].into_iter().filter(|k| b.get(*k).is_some_and(|v| !v.is_null())).collect();
    if given.len() != 1 { return Err(Error::Bad("give exactly one of html, text or attr".into())); }
    Ok(match given[0] {
        "html" => crate::node::Op::Html(text(b, "html")),
        "text" => crate::node::Op::Text(text(b, "text")),
        _ => {
            let a = text(b, "attr");
            match a.split_once('=') { Some((k, v)) => crate::node::Op::Attr(k.trim().to_string(), Some(v.to_string())), None => crate::node::Op::Attr(a.trim().to_string(), None) }
        }
    })
}

impl App {
    /// Return the root of the flow of canvas `cid`; fail with `Bad` when it shows no flow.
    fn root_of(&self, cid: &str) -> Result<std::path::PathBuf> {
        self.store.flow_dir(cid)?.map(Into::into).ok_or_else(|| Error::Bad(format!("canvas {cid} shows no flow, so it has no parts")))
    }

    /// Answer `POST /api/canvas/<cid>/parts`, where `do` is extract ({artboard, selector, name?}, see `crate::parts::extract`), patch
    /// ({file, selector?} and one change, see `op_of` and `crate::parts::patch`) or detach ({artboard, file}, see
    /// `crate::parts::detach`), one at a time. Fail with `Bad` for any other `do` and as those fail.
    fn change_part(&self, cid: &str, b: &Value) -> Result<Value> {
        let root = self.root_of(cid)?;
        let _g = flow::lock();
        let r = match text(b, "do").as_str() {
            "extract" => crate::parts::extract(&root, &need(b, "artboard")?, &need(b, "selector")?, some(b, "name").as_deref())?,
            "patch" => crate::parts::patch(&root, &need(b, "file")?, some(b, "selector").as_deref(), &op_of(b)?)?,
            "detach" => crate::parts::detach(&root, &need(b, "artboard")?, &need(b, "file")?)?,
            _ => return Err(Error::Bad("do is extract, patch or detach".into())),
        };
        self.emit(cid, "artboard");
        Ok(r)
    }

    /// Answer `GET /api/canvas/<cid>/changes` for the screen `aid` of the flow canvas `cid`: what changed in it since it was
    /// frozen from the running system, see `crate::flow::changes`. Fail with `Bad` for a canvas that shows no flow and as
    /// `crate::flow::changes` fails.
    fn read_changes(&self, cid: &str, aid: &str) -> Result<Value> {
        let (_, _, flow) = self.store.artboard_source(cid, aid)?;
        let (_, dir) = flow.ok_or_else(|| Error::Bad("only a screen of a flow canvas has changes to list".into()))?;
        flow::changes(&dir, aid)
    }

    /// Answer `GET /api/canvas/<cid>/outline` (`what` "outline") or `/node` ("node") for the artboard of query `artboard`, read
    /// as the canvas shows it: the outline of its blocks from the element of query `selector` down (the whole body when
    /// empty) in at most `budget` bytes (2048 by default), see `crate::node::outline`; or the element query `selector` picks
    /// with its outer HTML, see `crate::node::node_json`, and, with `styles=1`, `styles`, its computed style as Chrome draws
    /// the artboard at its own size, see `crate::shot::computed`. Both carry `artboard`. Fail with `Bad` when `artboard`, or
    /// `selector` for a node, is missing.
    fn read_node(&self, cid: &str, what: &str, q: &str) -> Result<Value> {
        let aid = param(q, "artboard");
        if aid.is_empty() { return Err(Error::Bad("missing artboard".into())); }
        let (html, _) = shown(&self.store, cid, &aid)?;
        let sel = param(q, "selector");
        let mut r = if what == "outline" {
            crate::node::outline(&html, Some(sel.as_str()).filter(|s| !s.trim().is_empty()), param(q, "budget").parse().unwrap_or(2048))?
        } else {
            if sel.trim().is_empty() { return Err(Error::Bad("missing selector".into())); }
            let mut r = crate::node::node_json(&html, &sel)?;
            if param(q, "styles") == "1" {
                let cv = self.store.get_canvas(cid)?;
                let art = cv["artboards"].as_array().and_then(|l| l.iter().find(|x| x["id"] == aid.as_str()).cloned()).unwrap_or(Value::Null);
                let rev = art["rev"].as_str().map(String::from).unwrap_or_else(|| art["rev"].to_string());
                let src = format!("{}?r={rev}", art["src"].as_str().unwrap_or(""));
                let (w, h) = (art["width"].as_u64().unwrap_or(1100) as u32, art["height"].as_u64().filter(|h| *h > 0).unwrap_or(900) as u32);
                r["styles"] = crate::shot::computed(&home(), self.port, &src, w, h, &sel)?;
            }
            r
        };
        r["artboard"] = json!(aid);
        Ok(r)
    }

    /// Change one element of artboard `artboard` of canvas `cid` for `POST /api/canvas/<cid>/patch`: the element the body's
    /// `selector` picks in the artboard as the canvas shows it gets exactly one of `html` (the whole element replaced), `text`
    /// (its content set to that text) or `attr` ("name=value" sets it, a bare "name" removes it), see `crate::node::patch`.
    /// A published artboard is republished with the new HTML (a new revision, so the canvas shows it). On a flow canvas the
    /// change is written to the screen file, or, when the element comes from a part, to the one file of `parts/` that holds
    /// its old HTML exactly once, and the canvas follows the file. Answer {artboard, file (the flow file written, relative to
    /// the flow folder, null for a published artboard), matches, bytes_before, bytes_after}. Fail with `Bad` when not exactly
    /// one change is given or the element's old HTML cannot be traced to one file, and as `crate::node::patch` fails.
    fn patch_node(&self, cid: &str, b: &Value) -> Result<Value> {
        let st = &self.store;
        let (aid, sel) = (need(b, "artboard")?, need(b, "selector")?);
        let op = op_of(b)?;
        let _g = flow::lock();
        let (html, (src, label, flow)) = shown(st, cid, &aid)?;
        let (page, old, new, n) = crate::node::patch(&html, &sel, &op)?;
        let file = match flow {
            None => {
                st.publish(cid, &label, Some(&page), Some(&aid), None, None, None, None, None)?;
                Value::Null
            }
            Some((path, dir)) => {
                let (target, body) = if html == src { (path, page) } else if src.matches(&old).count() == 1 { (path, src.replacen(&old, &new, 1)) } else {
                    let mut hits = Vec::new();
                    for (p, _) in shelf::list(&dir.join("parts")).unwrap_or_default() {
                        if let Ok(t) = shelf::text(&p) { if t.matches(&old).count() == 1 { hits.push((p, t)); } }
                    }
                    if hits.len() != 1 { return Err(Error::Bad(format!("the element {:?} picks is not written once in the screen file or in one part: edit the file by hand", sel.trim()))); }
                    let (p, t) = hits.remove(0);
                    let body = t.replacen(&old, &new, 1);
                    (p, body)
                };
                flow::grows(&dir, &target, body.len() as u64)?;
                shelf::write(&target, body.as_bytes())?;
                json!(target.strip_prefix(&dir).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| target.to_string_lossy().into_owned()))
            }
        };
        self.emit(cid, "artboard");
        let f = st.flow_data(cid)?.map(|f| f.1).unwrap_or_default();
        let list = |v: &Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
        let from = list(&f, "screens").iter().find(|s| s["id"] == aid || list(s, "variants").iter().any(|v| v["id"] == aid)).map(|s| s["id"].clone());
        if from.is_some_and(|id| list(&f, "edges").iter().any(|e| e["from"] == id && !text(e, "from_selector").is_empty())) { let _ = self.cuts.send((cid.to_string(), aid.clone())); }
        Ok(json!({"artboard": aid, "file": file, "matches": n, "bytes_before": old.len(), "bytes_after": new.len()}))
    }

    /// Capture artboard `aid` of canvas `canvas_id` again in the background with the command line of AnyFeedback (see `command_line`) and
    /// return {id}: a screen its import could not bring is imported again, with what that import was given (see `Store::retry`), and one already there
    /// is refreshed, its last failure forgotten; how it ends reaches the canvas as any import does. Fail with `Bad` when this
    /// program has no command line beside it.
    fn capture(&self, canvas_id: &str, aid: &str) -> Result<Value> {
        let mut cmd = std::process::Command::new(command_line().ok_or_else(|| Error::Bad("the command line of AnyFeedback is not installed with this app".into()))?);
        let mut spec = None;
        if let Some(r) = self.store.retry(canvas_id, aid) {
            let file = std::env::temp_dir().join(format!("anyfeedback-retry-{:016x}.json", rand::random::<u64>()));
            std::fs::write(&file, json!([r["page"]]).to_string())?;
            cmd.args(["flow-import", "--canvas", canvas_id, "--pages"]).arg(&file);
            for u in r["before"].as_array().into_iter().flatten().filter_map(Value::as_str) { cmd.args(["--before", u]); }
            if let Some(s) = r["state"].as_str() { cmd.args(["--state", s]); }
            spec = Some(file);
        } else {
            self.store.recaptured(canvas_id, &json!({"settled": [aid]}))?;
            cmd.args(["flow-refresh", "--canvas", canvas_id, "--id", aid]);
        }
        let null = std::process::Stdio::null;
        cmd.current_dir(crate::home()).stdin(null()).stdout(null()).stderr(null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
            if let Some(f) = spec { let _ = std::fs::remove_file(f); }
        });
        Ok(json!({"id": aid}))
    }

    /// Return as warnings (`cut-text: ...`) the cut texts of canvas `cid` its agent has not heard of, which count as heard from now on, so
    /// a watch and a publish never tell the same one twice.
    fn missed_cuts(&self, cid: &str) -> Result<Vec<Value>> {
        Ok(self.store.take_cuts(cid, "")?.iter()
            .map(|c| json!(format!("cut-text: artboard {} {}: {}", text(c, "artboard_id"), c["label"], crate::cuts::said(c)))).collect())
    }

    /// Send `event` to every live page of canvas `canvas_id` and wake every inbox long-poll.
    pub fn emit(&self, canvas_id: &str, event: &str) {
        let _ = self.events.send((canvas_id.to_string(), event.to_string()));
        self.chat.notify_waiters();
    }

    /// Send an "artboard" event to every other canvas of each release for development that covers canvas `canvas_id`, or was made on
    /// it, whose pages show how much of what was released there is delivered.
    fn emit_release(&self, canvas_id: &str) -> Result<()> {
        let list = self.store.releases(canvas_id)?;
        let mut told = vec![canvas_id];
        for r in list.as_array().into_iter().flatten() {
            let on: Vec<&str> = r["pages"].as_array().into_iter().flatten().map(|p| &p["canvas_id"]).chain([&r["canvas_id"]]).filter_map(Value::as_str).collect();
            if !on.contains(&canvas_id) { continue; }
            for c in on { if !told.contains(&c) { told.push(c); self.emit(c, "artboard"); } }
        }
        Ok(())
    }

    /// Return the agent cursors of canvas `canvas_id` reported in the last PRESENCE_TTL seconds, oldest first.
    fn live_presence(&self, canvas_id: &str) -> Value {
        let t = now();
        let mut p = self.presence.lock().unwrap_or_else(|e| e.into_inner());
        let room = p.entry(canvas_id.to_string()).or_default();
        room.retain(|_, v| t - v["at"].as_f64().unwrap_or(0.0) <= PRESENCE_TTL);
        let mut list: Vec<Value> = room.values().cloned().collect();
        list.sort_by(|a, b| a["since"].as_f64().partial_cmp(&b["since"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
        Value::Array(list)
    }

    /// Record that the known chat `chat` is waiting for comments now; see `Store::hear`.
    fn hear(&self, chat: &str) { self.store.hear(chat) }

    /// Return false when a watch of `chat` newer than `watcher` (start time in nanoseconds, process id) has polled the inbox;
    /// otherwise record `watcher` as the newest watch of `chat`, waking every inbox long-poll when it replaces an older one, and
    /// return true.
    fn current_watch(&self, chat: &str, watcher: (u128, u32)) -> bool {
        let mut w = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        let newest = w.entry(chat.to_string()).or_insert(watcher);
        if watcher < *newest { return false; }
        if watcher > *newest { *newest = watcher; self.chat.notify_waiters(); }
        true
    }

    /// Return true when the chat `chat` runs `watch` (or `wait`) now; see `Store::listening`.
    fn listening(&self, chat: &str) -> bool { self.store.listening(chat) }

    /// Answer a GET for `path` with query `q` (everything but the live event stream and the inbox long-poll): the home page of
    /// files (framable by this server's own pages), the desktop app's frame page (`/app`, which shows in a full-window frame the
    /// local path held in its address fragment), the canvas page, the bridge, canvas and interface scripts, the style sheet of the home and canvas pages (`/style.css`), the script of this machine (`/local.js`, the file
    /// `local.js` of the state directory, empty when there is none, which the home and canvas pages run last), artboard HTML, files of a flow folder (screens get the bridge; fonts are readable from the sandboxed screens, as blobs are),
    /// embedded blobs (`/b/<sha>`, kept by the browser for good and readable from sandboxed screens), canvas, file and comment JSON, the agents (`/api/agents`, each with its cursor `color`), presence, health, config, `/api/shot` (a picture of a page of this server taken with the installed Chrome or Edge, scaled by `s` when given, PNG, WebP or JPEG as its content type says, see `crate::shot::cached`; with `only=1` only a picture already cached, 404 when none is) and
    /// `/api/render` (the page `src` as Chrome draws it now in a `w`×`h` viewport, the part `x`, `y`, `cw`, `ch` at `scale` when
    /// given, JPEG for `fmt=jpeg` and PNG otherwise, with the header `x-animated` set to 1 while it runs animations, see
    /// `crate::shot::render`) and `/api/cast` (the latest JPEG frame Chrome streams of the part `x`, `y`, `cw`, `ch` at `scale` of
    /// the page `src` in a `w`×`h` viewport, newer than the sequence number `since`, with that number in `x-seq`, or 204 when
    /// none came; with `gpu=1` Chrome draws it on the GPU, see `crate::shot::cast`).
    fn get(&self, path: &str, q: &str) -> Result<Resp> {
        if path == "/" { return Ok(page("home.html", "'self'")); }
        if path == "/app" { return Ok(page("app.html", "'none'")); }
        if path == "/api/files" && param(q, "places") == "1" { return Ok(js(200, &self.store.places(&param(q, "q"))?)); }
        if path == "/api/files" { return Ok(js(200, &self.store.list_files(&param(q, "q"), param(q, "trash") == "1")?)); }
        if path == "/api/waiting" { return Ok(js(200, &self.store.waiting()?)); }
        if path == "/api/canvases/trash" { return Ok(js(200, &self.store.trashed_canvases()?)); }
        if let Some(m) = route("brief", path) { return Ok(js(200, &self.store.brief_of(brief_kind(m[0]), m[1])?)); }
        if let Some(m) = route("sbrief", path) { return Ok(js(200, &self.store.screen_brief(m[0], m[1])?)); }
        if let Some(m) = route("cart", path).filter(|m| m[2] == "verify") {
            let art = self.store.ref_of(m[0], m[1])?;
            return Ok(js(200, &json!({"approved": self.store.approved(&art)?, "latest": self.store.last_verify(&art)?, "proof": self.store.delivery_proof(&art)?, "versions": self.store.due(&art)?, "builder": self.store.builder(&art)?, "held": self.store.held_delivery(&art)?})));
        }
        if let Some(m) = route("verify", path) { return Ok(js(200, &json!({"approved": self.store.approved(m[0])?, "latest": self.store.last_verify(m[0])?}))); }
        if let Some(m) = route("source", path) { return Ok(js(200, &json!({"source": self.store.source(m[0])?}))); }
        if path == "/api/folders" { return Ok(js(200, &self.store.list_folders()?)); }
        if let Some(m) = route("freview", path) { return Ok(js(200, &self.store.review_folder(m[0])?)); }
        if path == "/api/agents" {
            let mut list = self.store.agents()?;
            for a in list.as_array_mut().into_iter().flatten() {
                let chat = a["chat_id"].as_str().unwrap_or("").to_string();
                a["color"] = json!(agent_color(&chat));
                a["listening"] = json!(self.listening(&chat));
                a["avatar"] = json!(self.store.avatar(&chat)?);
            }
            return Ok(js(200, &list));
        }
        if let Some(m) = route("file", path) { return Ok(js(200, &self.store.get_file(m[0])?)); }
        if let Some(m) = route("download", path) {
            let (title, data) = self.store.export_file(m[0])?;
            let clean = Regex::new(r#"[\\/:*?"<>|\x00-\x1f]+"#).unwrap().replace_all(&title, " ").trim().to_string();
            let name = format!("{}.anyc", if clean.is_empty() { "file" } else { &clean });
            let enc = percent_encoding::utf8_percent_encode(&name, QUOTE).to_string();
            let mut r = send(200, data, "application/vnd.anyfeedback.anyc", None);
            r.headers_mut().insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&format!("attachment; filename=\"file.anyc\"; filename*=UTF-8''{enc}")).unwrap());
            return Ok(r);
        }
        if route("page", path).is_some() { return Ok(page("canvas.html", EMBED)); }
        if path == "/bridge.js" { return Ok(asset("anyfeedback-bridge.js", "text/javascript; charset=utf-8")); }
        if path == "/anycanvas.js" { return Ok(asset("anycanvas.js", "text/javascript; charset=utf-8")); }
        if path == "/ui.js" { return Ok(asset("ui.js", "text/javascript; charset=utf-8")); }
        if path == "/send.js" { return Ok(asset("send.js", "text/javascript; charset=utf-8")); }
        if path == "/motion.js" { return Ok(asset("motion.js", "text/javascript; charset=utf-8")); }
        if path == "/compare.js" { return Ok(asset("compare.js", "text/javascript; charset=utf-8")); }
        if path == "/checks.js" { return Ok(asset("checks.js", "text/javascript; charset=utf-8")); }
        if path == "/review.js" { return Ok(asset("review.js", "text/javascript; charset=utf-8")); }
        if path == "/approval.js" { return Ok(asset("approval.js", "text/javascript; charset=utf-8")); }
        if path == "/waves.js" { return Ok(asset("waves.js", "text/javascript; charset=utf-8")); }
        if path == "/style.css" { return Ok(asset("style.css", "text/css; charset=utf-8")); }
        if path == "/local.js" { return Ok(typed(send(200, std::fs::read(home().join("local.js")).unwrap_or_default(), "text/javascript; charset=utf-8", None))); }
        if path == "/api/openapi.json" { return Ok(asset("openapi.json", "application/json")); }
        if !param(q, "kept").is_empty() && (path.starts_with("/a/") || path.starts_with("/f/")) {
            let html = self.left(&format!("{path}?kept={}", param(q, "kept")))?;
            return Ok(send(200, html, "text/html; charset=utf-8", Some("sandbox allow-scripts")));
        }
        if let Some(m) = route("art", path) {
            let (html, view_h) = self.store.artboard_html(m[0])?;
            return Ok(by_revision(send(200, inject(&html, m[0], view_h), "text/html; charset=utf-8", Some("sandbox allow-scripts")), q));
        }
        if let Some(m) = route("artv", path) {
            let (html, view_h) = self.store.version_html(m[0], m[1].parse().map_err(|_| Error::NotFound(m[1].into()))?)?;
            return Ok(by_revision(send(200, inject(&html, m[0], view_h), "text/html; charset=utf-8", Some("sandbox allow-scripts")), q));
        }
        if let Some(m) = route("blob", path) {
            let (mime, data) = self.store.blob(m[0])?;
            let ctype = if HeaderValue::from_str(&mime).is_ok() { mime.as_str() } else { "application/octet-stream" };
            let mut r = send(200, data, ctype, Some("sandbox"));
            let h = r.headers_mut();
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
            h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            return Ok(r);
        }
        if let Some(m) = route("flowfile", path) {
            let rel = percent_encoding::percent_decode_str(m[1]).decode_utf8_lossy().into_owned();
            let (p, screen, dir) = self.store.flow_file(m[0], &rel)?;
            if let Some((sid, view_h)) = screen {
                let (html, _) = flow::assemble(&dir, &shelf::text(&p)?);
                return Ok(by_revision(send(200, inject(&html, &sid, view_h), "text/html; charset=utf-8", Some("sandbox allow-scripts")), q));
            }
            let mime = mime_guess::from_path(&p).first_or_octet_stream().to_string();
            let ctype = if mime.starts_with("text/") { format!("{mime}; charset=utf-8") } else { mime.clone() };
            let view_h = param(q, "vh").parse::<f64>().ok().filter(|h| h.is_finite() && *h >= 0.0).unwrap_or(VIEW_H);
            let body = if mime == "text/css" { sheet(&shelf::text(&p)?, view_h).into_bytes() } else { flow::clean(&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), shelf::read(&p)?)? };
            let mut r = reusable(body, &ctype, Some(if mime == "image/svg+xml" { "sandbox" } else { "sandbox allow-scripts" }));
            if mime.starts_with("font/") || mime.starts_with("application/font-") { r.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*")); }
            return Ok(r);
        }
        if let Some(m) = route("canvas", path) {
            let mut c = self.store.get_canvas(m[0])?;
            let on = self.listening(c["chat_id"].as_str().unwrap_or(""));
            c["listening"] = json!(on);
            return Ok(js(200, &c));
        }
        if let Some(m) = route("cv", path) {
            if m[1] == "changes" { return Ok(js(200, &self.read_changes(m[0], &param(q, "artboard"))?)); }
            if m[1] == "outline" || m[1] == "node" { return Ok(js(200, &self.read_node(m[0], m[1], q)?)); }
            if m[1] == "presence" { return Ok(js(200, &self.live_presence(m[0]))); }
            if m[1] == "cuts" {
                self.store.drop_cuts(m[0], &param(q, "new"))?;
                return Ok(js(200, &json!(self.missed_cuts(m[0])?)));
            }
            if m[1] == "page" {
                let r = self.store.page_report(m[0])?;
                for a in r["reading"].as_array().into_iter().flatten().filter_map(Value::as_str) { let _ = self.cuts.send((m[0].to_string(), a.to_string())); }
                return Ok(js(200, &r));
            }
            if m[1] == "sent" { return Ok(js(200, &self.store.sent(m[0])?)); }
            if m[1] == "notes" { return Ok(js(200, &self.store.notes(m[0])?)); }
            if m[1] == "handover" {
                let plan = |scope: &str| self.store.handover_plan(m[0], scope);
                return Ok(js(200, &json!({"approved": plan("approved")?, "page": plan("page")?, "file": plan("file")?})));
            }
            if m[1] == "parts" {
                let (root, file) = (self.root_of(m[0])?, param(q, "file"));
                return Ok(js(200, &if file.is_empty() { crate::parts::list(&root)? } else { crate::parts::get(&root, &file)? }));
            }
            if m[1] == "files" {
                let (files, new) = self.store.flow_files(m[0])?;
                let files: serde_json::Map<String, Value> = files.into_iter().map(|(rel, b)| (rel, json!(base64::engine::general_purpose::STANDARD.encode(b)))).collect();
                return Ok(js(200, &json!({"files": files, "new": new})));
            }
        }
        if let Some(m) = route("comment", path) {
            return Ok(js(200, &self.store.comment(m[0].parse().map_err(|_| Error::NotFound(m[0].into()))?)?));
        }
        if path == "/api/shot" {
            let size = |k: &str, d: u32| param(q, k).parse().unwrap_or(d);
            let (src, rev, w, h, scale) = (param(q, "src"), param(q, "r"), size("w", 1280), size("h", 800), param(q, "s").parse().unwrap_or(1.0));
            let kept = src.contains("?kept=");
            if kept { self.left(&src)?; }
            let (p, old) = if param(q, "only") == "1" {
                crate::shot::stored(&crate::home(), &src, &rev, w, h, scale)?.ok_or_else(|| Error::NotFound("no picture cached".into()))?
            } else { (crate::shot::cached(&crate::home(), self.port, &src, &rev, w, h, scale)?, false) };
            let img = std::fs::read(&p)?;
            if kept { let _ = std::fs::remove_file(&p); }
            let kind = if img.starts_with(b"\x89PNG") { "image/png" } else if img.starts_with(b"\xFF\xD8") { "image/jpeg" } else { "image/webp" };
            let mut r = reusable(img, kind, None);
            if old { r.headers_mut().insert("x-old", HeaderValue::from_static("1")); }
            return Ok(r);
        }
        if path == "/api/render" {
            if param(q, "src").contains("?kept=") { self.left(&param(q, "src"))?; }
            let num = |k: &str| param(q, k).parse::<f64>().ok();
            let clip = match (num("x"), num("y"), num("cw"), num("ch")) { (Some(x), Some(y), Some(cw), Some(ch)) => Some((x, y, cw, ch)), _ => None };
            let jpeg = param(q, "fmt") == "jpeg";
            let (img, busy) = crate::shot::render(&crate::home(), self.port, &param(q, "src"), num("w").unwrap_or(1280.0) as u32, num("h").unwrap_or(800.0) as u32, clip, num("scale").unwrap_or(1.0), jpeg)?;
            let mut r = send(200, img, if jpeg { "image/jpeg" } else { "image/png" }, None);
            r.headers_mut().insert("x-animated", HeaderValue::from_static(if busy { "1" } else { "0" }));
            return Ok(r);
        }
        if path == "/api/cast" {
            let num = |k: &str| param(q, k).parse::<f64>().unwrap_or(0.0);
            let clip = (num("x"), num("y"), num("cw").max(1.0), num("ch").max(1.0));
            let since = param(q, "since").parse().unwrap_or(0);
            return Ok(match crate::shot::cast(&crate::home(), self.port, &param(q, "src"), num("w") as u32, num("h") as u32, clip, num("scale"), since, param(q, "gpu") == "1")? {
                Some((img, seq)) => {
                    let mut r = send(200, img, "image/jpeg", None);
                    r.headers_mut().insert("x-seq", HeaderValue::from_str(&seq.to_string()).unwrap());
                    r
                }
                None => send(204, Vec::new(), "image/jpeg", None),
            });
        }
        if path == "/api/health" { return Ok(js(200, &json!({"ok": true, "pid": std::process::id(), "version": VERSION}))); }
        if path == "/api/config" {
            let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
            let lang = self.store.lang().unwrap_or_else(|| env("ANYFEEDBACK_LANG", "en"));
            return Ok(js(200, &json!({"lang": lang, "dither": env("ANYFEEDBACK_DITHER", "scan")})));
        }
        Ok(js(404, &json!({"error": "not found"})))
    }

    /// Return the page held under the address `at` that `/api/kept` answered; fails with NotFound once KEPT newer ones came.
    fn left(&self, at: &str) -> Result<String> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| k == at).map(|(_, h)| h.clone()).ok_or_else(|| Error::NotFound("this page is no longer kept".into()))
    }

    /// Answer a POST that changes state at `path` with the JSON body `b`, emitting the matching live event after each write.
    /// `/api/shot` caches `data`, a base64 picture of the page `src` as the person left it, under the same `r`, `w`, `h` and
    /// `s` a GET of `/api/shot` asks with (see `crate::shot::keep`), and answers {"ok": true}. `/api/kept` holds `html`, the page `src` as the person left it (MAX_KEPT bytes at most),
    /// in memory with the last KEPT ones, and answers {"src"}, the address `/api/shot` and `/api/render` take its pictures from.
    fn post(&self, path: &str, b: &Value) -> Result<Value> {
        let st = &self.store;
        if let Some(m) = route("brief", path) {
            let out = st.annotate(brief_kind(m[0]), m[1], b)?;
            for c in st.brief_canvases(brief_kind(m[0]), m[1])? { self.emit(&c, "artboard"); }
            return Ok(out);
        }
        if let Some(m) = route("sbrief", path) {
            let out = st.annotate_screen(m[0], m[1], b)?;
            self.emit(m[0], "artboard");
            return Ok(out);
        }
        if let Some(m) = route("dup", path) {
            st.not_in_trash(m[0])?;
            let out = st.duplicate_artboard(m[0], &need(b, "artboard_id")?, b.get("x").and_then(Value::as_f64), b.get("y").and_then(Value::as_f64))?;
            self.emit(m[0], "artboard");
            return Ok(out);
        }
        if let Some(m) = route("cart", path).filter(|m| m[2] == "delete" && st.forget_arrival(m[0], m[1])) {
            self.emit(m[0], "artboard");
            return Ok(json!({"id": m[1], "canvas_id": m[0]}));
        }
        if let Some(m) = route("cart", path) {
            let art = st.ref_of(m[0], m[1])?;
            let out = match m[2] {
                "verify" => st.record_verify(&art, b)?,
                "check" => st.record_check(&art, b)?,
                "delete" => st.drop_artboard(m[0], m[1])?,
                _ => {
                    let a = st.set_artboard_state(&art, &need(b, "state")?)?;
                    if let (Some(chat), "developing") = (some(b, "chat_id"), text(b, "state").as_str()) { st.set_builder(&art, &chat)?; }
                    a
                }
            };
            self.emit(m[0], "artboard");
            if m[2] == "state" { self.emit_release(m[0])?; }
            return Ok(out);
        }
        if let Some(m) = route("verify", path) { st.approved(m[0])?; return st.record_verify(m[0], b); }
        if let Some(m) = route("source", path) { return st.set_source(m[0], b); }
        if path == "/api/kept" {
            let (src, html) = (need(b, "src")?, need(b, "html")?);
            crate::shot::page_src(&src)?;
            if src.contains('?') || src.starts_with("/a/check/") { return Err(Error::Bad("src must be a page of this server (/a/... or /f/...)".into())); }
            if html.len() > MAX_KEPT { return Err(Error::TooLarge); }
            let at = format!("{src}?kept={:016x}", rand::random::<u64>());
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            kept.push_back((at.clone(), html));
            if kept.len() > KEPT { kept.pop_front(); }
            return Ok(json!({"src": at}));
        }
        if path == "/api/shot" {
            let img = base64::engine::general_purpose::STANDARD.decode(need(b, "data")?.as_bytes()).map_err(|e| Error::Bad(format!("data is not base64: {e}")))?;
            let n = |k: &str, d: f64| b.get(k).and_then(Value::as_f64).unwrap_or(d);
            crate::shot::keep(&crate::home(), &need(b, "src")?, &text(b, "r"), n("w", 1280.0) as u32, n("h", 800.0) as u32, n("s", 1.0), &img)?;
            return Ok(json!({"ok": true}));
        }
        if path == "/api/canvas" || path == "/api/flows" {
            let twin = if b["once"] == true { st.twin(&text(b, "title"), &text(b, "chat_id"), &text(b, "file"), true)? } else { None };
            let mut r = if let Some(t) = twin {
                t
            } else if path == "/api/canvas" {
                st.open_app(&need(b, "title")?, "", Vec::new(), &need(b, "chat_id")?, &text(b, "chat_label"), &text(b, "file"), b.get("new_file") == Some(&Value::Bool(true)))?
            } else if b.get("dir").is_some() {
                st.open_flow(&need(b, "dir")?, &need(b, "chat_id")?, &text(b, "chat_label"), &text(b, "file"), b.get("new_file") == Some(&Value::Bool(true)))?
            } else {
                let title = if b["files"].is_object() { text(b, "title") } else { need(b, "title")? };
                st.open_app(&title, &text(b, "from"), sent_files(&b["files"])?, &need(b, "chat_id")?, &text(b, "chat_label"), &text(b, "file"), b.get("new_file") == Some(&Value::Bool(true)))?
            };
            let chat = text(b, "chat_id");
            if !self.listening(&chat) { r["listen"] = json!(listen_hint(&chat)); }
            r["folder_id"] = st.file_to_folder(r["file_id"].as_str().unwrap_or(""), &text(b, "folder"))?;
            return Ok(r);
        }
        if path == "/api/files/import" {
            let data = base64::engine::general_purpose::STANDARD.decode(need(b, "data")?.as_bytes())
                .map_err(|e| Error::Bad(format!("data is not base64: {e}")))?;
            return st.import_file(&data, &text(b, "chat_id"), &text(b, "title"));
        }
        if path == "/api/agents/avatar" { return st.set_avatar(&need(b, "chat_id")?, &text(b, "avatar")); }
        if let Some(m) = route("rename", path) { return st.rename_file(m[0], &need(b, "title")?); }
        if let Some(m) = route("fmove", path) { return st.move_file(m[0], &text(b, "folder_id")); }
        if let Some(m) = route("fstatus", path) { return st.set_file_status(m[0], &text(b, "status")); }
        if path == "/api/folders" { return st.create_folder(&text(b, "name")); }
        if let Some(m) = route("freview", path) {
            let pages: Vec<String> = b["pages"].as_array().ok_or_else(|| Error::Bad("missing pages".into()))?.iter().filter_map(|p| p.as_str().map(String::from)).collect();
            return st.set_review_order(m[0], &pages);
        }
        if let Some(m) = route("folder", path) {
            return if m[1] == "rename" { st.rename_folder(m[0], &text(b, "name")) } else { st.delete_folder(m[0]) };
        }
        if let Some(m) = route("fbin", path) {
            return match m[1] { "trash" => st.trash_file(m[0]), "restore" => st.restore_file(m[0]), "archive" => st.archive_file(m[0], true),
                "unarchive" => st.archive_file(m[0], false), _ => st.purge_file(m[0]) };
        }
        if let Some(m) = route("abstate", path) {
            let r = if m[1] == "delete" { st.delete_artboard(m[0])? } else {
                let a = st.set_artboard_state(m[0], &need(b, "state")?)?;
                if let (Some(chat), "developing") = (some(b, "chat_id"), text(b, "state").as_str()) { st.set_builder(m[0], &chat)?; }
                a
            };
            self.emit(r["canvas_id"].as_str().unwrap_or(""), "artboard");
            if m[1] == "state" { self.emit_release(r["canvas_id"].as_str().unwrap_or(""))?; }
            return Ok(r);
        }
        if let Some(m) = route("cverb", path) {
            let cid: i64 = m[0].parse().map_err(|_| Error::NotFound(m[0].into()))?;
            let imgs = Store::images(b.get("images").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]))?;
            if m[1] == "resolve" && b["agent"] == true { st.caught_up(cid)?; }
            if m[1] == "answer" || m[1] == "reopen" { st.not_in_trash(st.comment(cid)?["canvas_id"].as_str().unwrap_or(""))?; }
            let mut r = match m[1] {
                "answer" => st.answer_with(cid, &need(b, "text")?, &cut(&text(b, "author"), 80), b["held"] == true || (b["lan"] == true && st.comment(cid)?["state"] == "held"), &imgs, some(b, "key").as_deref())?,
                "claim" => st.claim(cid, &text(b, "chat_id"))?,
                "step" => st.set_step(cid, &text(b, "text"))?,
                "reply" => st.reply(cid, &need(b, "text")?, b.get("files").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]))?,
                "hear" => st.caught_up(cid)?,
                "resolve" => st.resolve(cid, b.get("answered").is_some_and(|v| v.as_bool().unwrap_or(false) || v.as_i64().unwrap_or(0) != 0))?,
                "delete" => st.delete(cid)?,
                "stop" => st.stop(cid)?,
                "order" => match (b["before"].as_i64(), b["after"].as_i64()) {
                    (Some(o), _) => st.order(cid, o, false)?,
                    (_, Some(o)) => st.order(cid, o, true)?,
                    _ => return Err(Error::Bad("missing before or after".into())),
                },
                "reopen" => st.reopen_comment(cid, &text(b, "text"))?,
                "state" => st.set_comment_state(cid, &text(b, "state"), &text(b, "text"))?,
                _ => st.fail(cid, &text(b, "reason"))?,
            };
            if !imgs.is_empty() && m[1] == "reply" {
                let rid = r["id"].as_i64().unwrap_or(0);
                st.attach(rid, &imgs)?;
                r = st.comment(rid)?;
            }
            self.emit(r["canvas_id"].as_str().unwrap_or(""), "comment");
            if r["anchor"]["kind"] == "release" {
                if m[1] == "resolve" && b["agent"] == true && r["state"] == "resolved" { for c in st.close_approvals(&r)? { self.emit(&c, "comment"); } }
                self.emit_release(r["canvas_id"].as_str().unwrap_or(""))?;
            }
            return Ok(r);
        }
        let Some(m) = route("cv", path) else { return Err(Error::NotFound(path.into())) };
        let (id, verb) = (m[0], m[1]);
        if ["artboards", "patch", "parts", "files", "pins", "capture", "shapes", "comments", "ask", "diverge", "handover"].contains(&verb) { st.not_in_trash(id)?; }
        if verb == "patch" { return self.patch_node(id, b); }
        if verb == "parts" { return self.change_part(id, b); }
        let (r, ev) = match verb {
            "artboards" => {
                let (html, warnings) = match b.get("html").and_then(Value::as_str) {
                    Some(h) => { let (h, w) = crate::freeze::freeze(h, &text(b, "base")); (Some(h), w) }
                    None => (None, Vec::new()),
                };
                if html.as_ref().is_some_and(|h| h.len() > MAX_HTML) { return Err(Error::TooLarge); }
                let int = |k: &str| b.get(k).and_then(Value::as_i64).filter(|n| *n != 0);
                if some(b, "artboard_id").is_none() { need(b, "label")?; }
                let mut r = st.publish(id, &text(b, "label"), html.as_deref(), some(b, "artboard_id").as_deref(), int("width"), int("height"),
                                       num(b, "x")?, num(b, "y")?, num(b, "viewport_height")?)?;
                if let (Some(f), Some(h), Some(aid)) = (some(b, "file"), &html, r["id"].as_str()) { st.set_sent(id, &f, aid, h)?; }
                let aid = text(&r, "id");
                let mut warnings: Vec<Value> = warnings.into_iter().map(Value::String).collect();
                if html.is_some() { st.drop_cuts(id, &aid)?; }
                warnings.extend(self.missed_cuts(id)?);
                if html.is_some() { let _ = self.cuts.send((id.to_string(), aid)); }
                r["warnings"] = json!(warnings);
                (r, "artboard")
            }
            "positions" => {
                let (x, y) = (num(b, "x")?, num(b, "y")?);
                if x.is_none() || y.is_none() { return Err(Error::Bad("x and y are required".into())); }
                (st.move_to(id, &need(b, "artboard_id")?, &b["x"], &b["y"])?, "artboard")
            }
            "arrivals" => {
                st.recaptured(id, b)?;
                let r = st.announce(id, b)?;
                if ["screens", "failed", "error", "done", "stop", "unfrozen", "settled"].iter().all(|k| b[*k].is_null()) { return Ok(r); }
                (r, "artboard")
            }
            "pins" if b["pins"].is_array() => {
                let mut pages: HashMap<String, String> = HashMap::new();
                let mut pins = Vec::new();
                for (i, p) in b["pins"].as_array().into_iter().flatten().enumerate() {
                    let (aid, sel) = (text(p, "artboard_id"), text(p, "selector"));
                    let wrong = |e: Error| Error::Bad(format!("pin {}: {e}; nothing was pinned", i + 1));
                    if aid.is_empty() && !sel.is_empty() { return Err(wrong(Error::Bad("a selector needs its artboard".into()))); }
                    if !aid.is_empty() && !pages.contains_key(&aid) { pages.insert(aid.clone(), shown(st, id, &aid).map_err(wrong)?.0); }
                    if !sel.is_empty() { crate::node::get(&pages[&aid], &sel, true).map_err(wrong)?; }
                    let anchor = if aid.is_empty() { json!({"kind": "canvas"}) }
                        else { json!({"selector": if sel.is_empty() { "body" } else { sel.as_str() }, "rel": {"x": 0.5, "y": 0.5}}) };
                    pins.push(((!aid.is_empty()).then_some(aid), anchor, need(p, "text")?));
                }
                (st.pin_said(id, &need(b, "chat_id")?, &pins)?, "comment")
            }
            "pins" => {
                let of = text(b, "from_canvas");
                let r = st.take_pins(id, &need(b, "artboard_id")?, if of.is_empty() { id } else { &of }, &need(b, "from")?)?;
                if !of.is_empty() && of != id { self.emit(&of, "artboard"); }
                (r, "artboard")
            }
            "capture" => (self.capture(id, &need(b, "artboard_id")?)?, "artboard"),
            "arrange" => {
                let list = |k: &str| b[k].as_array().cloned().unwrap_or_default();
                (st.arrange(id, &list("places"), &list("shapes"))?, "artboard")
            }
            "visit" => return st.visit(id),
            "notes" => return st.note(id, &text(b, "text"), &text(b, "artboard_id"), b.get("drop").and_then(Value::as_i64)),
            "width" => (st.resize(id, &need(b, "artboard_id")?, b.get("width").unwrap_or(&Value::Null))?, "artboard"),
            "choose" => (st.choose(id, &need(b, "artboard_id")?, &cut(&text(b, "author"), 80), b["rev"].as_i64())?, "artboard"),
            "approve" => {
                let arts: Vec<(String, Option<i64>)> = b["artboards"].as_array().ok_or_else(|| Error::Bad("missing artboards".into()))?
                    .iter().map(|a| (a.as_str().map_or_else(|| text(a, "id"), str::to_string), a["rev"].as_i64())).collect();
                let comment = b["comment"].as_i64().ok_or_else(|| Error::Bad("missing comment".into()))?;
                let (who, say) = (cut(&text(b, "author"), 80), text(b, "text"));
                (st.approve_by(id, comment, &arts, (!who.is_empty()).then_some((who.as_str(), say.as_str())))?, "artboard")
            }
            "layout" => (st.layout(id, &need(b, "artboard_id")?, &need(b, "layout")?)?, "artboard"),
            "label" => (st.relabel(id, &need(b, "artboard_id")?, &need(b, "label")?)?, "artboard"),
            "shapes" => {
                let mut put: Vec<Value> = b.get("shapes").and_then(Value::as_array).cloned().unwrap_or_default();
                put.extend(b.get("shape").filter(|s| !s.is_null()).cloned());
                let drop: Vec<String> = match b.get("drop") { Some(Value::Array(l)) => l.iter().filter_map(Value::as_str).map(str::to_string).collect(), Some(Value::String(d)) => vec![d.clone()], _ => Vec::new() };
                let by = if text(b, "by") == "agent" { "agent" } else { "person" };
                (json!({"shapes": st.draw(id, &put, &drop, by, &cut(&text(b, "author"), 80))?}), "artboard")
            }
            "links" => {
                let pairs: Vec<(String, String)> = b.get("pairs").and_then(Value::as_array).ok_or_else(|| Error::Bad("missing pairs".into()))?
                    .iter().map(|x| (text(x, "artboard"), text(x, "selector"))).collect();
                (st.link(id, &need(b, "key")?, &pairs)?, "link")
            }
            "diverge" => (st.diverge(id, &need(b, "artboard_id")?, &need(b, "text")?)?, "comment"),
            "ask" => {
                let opts: Vec<String> = b.get("options").and_then(Value::as_array).map(|l| l.iter().map(|o| o.as_str().map(str::to_string).unwrap_or_else(|| o.to_string())).collect()).unwrap_or_default();
                let suggest = match b.get("suggest") { None | Some(Value::Null) => None, Some(v) => Some(v.as_i64().ok_or_else(|| Error::Bad(format!("suggest must be an integer: {v}")))?) };
                (st.ask(id, &need(b, "text")?, some(b, "artboard_id").as_deref(), some(b, "selector").as_deref(), some(b, "edge").as_deref(),
                        num(b, "t")?.filter(|t| *t != 0.0).unwrap_or(0.5), some(b, "node").as_deref(), some(b, "wire").as_deref(), &opts, suggest)?, "comment")
            }
            "comments" => {
                let meta = b.get("meta").filter(|m| m.is_object()).cloned().unwrap_or_else(|| json!({}));
                let anchor = b.get("anchor").filter(|a| !a.is_null()).cloned().unwrap_or_else(|| json!({}));
                let held = b.get("held").is_some_and(|v| v.as_bool().unwrap_or(false) || v.as_i64().unwrap_or(0) != 0);
                let imgs = Store::images(b.get("images").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]))?;
                let c = st.add_comment_with(id, some(b, "artboard_id").as_deref(), &anchor, &need(b, "text")?, &cut(&text(b, "author"), 80), held, &meta, &imgs, some(b, "key").as_deref())?;
                (c, "comment")
            }
            "presence" => {
                let agent = cut(&need(b, "agent")?, 40);
                let mut p = self.presence.lock().unwrap_or_else(|e| e.into_inner());
                let room = p.entry(id.to_string()).or_default();
                let new = !room.contains_key(&agent);
                let r = if b.get("leave").is_some_and(|v| v.as_bool().unwrap_or(false)) {
                    room.remove(&agent);
                    json!({"agent": agent, "left": true})
                } else {
                    let since = room.get(&agent).and_then(|v| v["since"].as_f64()).unwrap_or_else(now);
                    let action = some(b, "action").unwrap_or_else(|| "point".into());
                    let r = json!({"agent": agent, "color": agent_color(&agent), "artboard": text(b, "artboard"), "selector": text(b, "selector"),
                                   "action": action, "text": cut(&text(b, "text"), 120), "at": now(), "since": since});
                    room.insert(agent.clone(), r.clone());
                    r
                };
                drop(p);
                if new && r["left"].is_null() { st.set_agent(id, &agent)?; }
                (r, "presence")
            }
            "release" => {
                let r = json!({"released": st.release(id, some(b, "artboard_id").as_deref())?});
                for c in st.siblings(id)? { if c != id { self.emit(&c, "comment"); } }
                (r, "comment")
            }
            "handover" => {
                let r = st.hand_over(id, &need(b, "scope")?, &b["pages"], &need(b, "text")?, &cut(&text(b, "author"), 80))?;
                for c in st.siblings(id)? { if c != id { self.emit(&c, "artboard"); } }
                (r, "comment")
            }
            "status" => {
                st.get_canvas(id)?;
                let arts = b.get("artboards").and_then(Value::as_array).cloned().unwrap_or_default();
                let ttl = b.get("ttl").and_then(Value::as_i64).filter(|n| *n != 0).unwrap_or(120);
                (st.set_status(id, &text(b, "text"), &arts, ttl)?, "status")
            }
            "adopt" => (st.adopt(id, &need(b, "chat_id")?, &text(b, "chat_label"))?, "comment"),
            "rename" => (st.rename_canvas(id, &need(b, "title")?)?, "artboard"),
            "files" => {
                let files = sent_files(b.get("files").ok_or_else(|| Error::Bad("missing files".into()))?)?;
                for (rel, _) in files.iter().filter(|(rel, d)| d.is_some() && rel.ends_with(".html")) { let _ = self.cuts.send((id.to_string(), format!("/{rel}"))); }
                let r = if b["app"] == true { st.into_app(id, files)? } else { st.apply_files(id, &b["base"], &b["flow"], files)? };
                let c = st.get_canvas(id)?;
                let arts = c["artboards"].as_array().map(Vec::as_slice).unwrap_or_default();
                let new: HashSet<String> = c["edges"].as_array().into_iter().flatten().filter(|e| e["port"].is_null() && !text(e, "from_selector").is_empty()).map(|e| crate::store::lead(arts, e["from"].as_str().unwrap_or(""))).collect();
                for a in new { let _ = self.cuts.send((id.to_string(), a)); }
                (r, "artboard")
            }
            "relink" => (st.relink_flow(id, &need(b, "dir")?)?, "artboard"),
            "move" => (st.move_canvas(id, &text(b, "file"), b.get("position").and_then(Value::as_i64))?, "artboard"),
            "trash" => (st.trash_canvas(id)?, "artboard"),
            "restore" => (st.restore_canvas(id)?, "artboard"),
            "purge" => (st.purge_canvas(id)?, "artboard"),
            _ => return Err(Error::NotFound("route".into())),
        };
        self.emit(id, ev);
        Ok(r)
    }
}

/// Answer one request on the computer itself (127.0.0.1 or localhost on the server port), local network access included:
/// GET `/api/lan?path=<path>` tells whether the local network access is on and, when it is, the address of `<path>` for other
/// devices, with its key, and that address as an SVG QR code; POST `/api/lan` `{"on": bool}`, from a page of this server (see `refused`), turns it on with a new key or off.
/// `/api/app` goes to `in_app`, and every other request to `serve`.
async fn handle(State(app): State<Arc<App>>, req: Request) -> Resp {
    let nets = [format!("127.0.0.1:{}", app.port), format!("localhost:{}", app.port)];
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if req.uri().path() == "/api/lan" && nets.iter().any(|n| n == host) {
        if req.method() == Method::GET {
            let q = req.uri().query().unwrap_or("").to_string();
            return js(200, &lan_info(&app, &param(&q, "path")));
        }
        if req.method() == Method::POST {
            if let Some(no) = refused(req.headers(), &nets) { return no; }
            let on = to_bytes(req.into_body(), 1024).await.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).is_some_and(|v| v["on"] == true);
            let r = if on { lan_start(&app, None).await } else { lan_stop(&app); Ok(()) };
            return match r { Ok(()) => js(200, &lan_info(&app, "/")), Err(e) => fail(e) };
        }
    }
    if req.uri().path() == "/api/quit" && req.method() == Method::POST && nets.iter().any(|n| n == host) {
        if let Some(no) = refused(req.headers(), &nets) { return no; }
        app.quit.notify_waiters();
        return js(200, &json!({"ok": true}));
    }
    if req.uri().path() == "/api/usage" && req.method() == Method::GET && nets.iter().any(|n| n == host) { return js(200, &crate::meter::report()); }
    if req.uri().path() == "/mcp" && req.method() == Method::POST && nets.iter().any(|n| n == host) { return mcp(req, &nets).await; }
    if req.uri().path() == "/api/config" && req.method() == Method::POST && nets.iter().any(|n| n == host) { return set_config(app, req, &nets).await; }
    if req.uri().path() == "/api/app" { return in_app(app, req, &nets).await; }
    serve(app, req, &nets, None).await
}

/// Answer one MCP message over HTTP (`POST /mcp`, JSON-RPC in the body, as `crate::mcp::answer` does over stdio): 403 for a
/// request from a page of another origin, 415 for a non-JSON body, 202 with no body for a notification. Only the local
/// addresses in `nets` reach it, never the phone's network link.
async fn mcp(req: Request, nets: &[String]) -> Resp {
    let (parts, body) = req.into_parts();
    if let Some(no) = refused(&parts.headers, nets) { return no; }
    let Ok(raw) = to_bytes(body, MAX_BODY).await else { return fail(Error::TooLarge) };
    let v: Value = match serde_json::from_slice(&raw) { Ok(v) => v, Err(e) => return js(200, &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})) };
    match tokio::task::spawn_blocking(move || crate::meter::run("POST /mcp", |_| 0, || crate::mcp::answer(&v))).await {
        Ok(Some(r)) => js(200, &r),
        Ok(None) => js(202, &json!({})),
        Err(e) => fail(Error::Internal(e.to_string())),
    }
}

/// Return the refusal of a write meant only for this computer: 403 when `headers` carry an Origin whose host is not one of
/// `nets`, 415 when the body is not JSON, or None when it may go on.
fn refused(headers: &axum::http::HeaderMap, nets: &[String]) -> Option<Resp> {
    if let Some(o) = headers.get(header::ORIGIN) {
        let o = o.to_str().unwrap_or("");
        if !nets.iter().any(|n| o.split_once("://").is_some_and(|(_, r)| r.split('/').next() == Some(n.as_str()))) { return Some(js(403, &json!({"error": "bad origin"}))); }
    }
    if !headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json")) {
        return Some(js(415, &json!({"error": "application/json required"})));
    }
    None
}

/// Answer `POST /api/config` `{"lang": "en" or "pt-BR"}` from this computer (see `refused`): keep the language and answer
/// {lang}; 400 for any other value.
async fn set_config(app: Arc<App>, req: Request, nets: &[String]) -> Resp {
    let (parts, body) = req.into_parts();
    if let Some(no) = refused(&parts.headers, nets) { return no; }
    let Ok(raw) = to_bytes(body, 1024).await else { return fail(Error::TooLarge) };
    let v: Value = serde_json::from_slice(&raw).unwrap_or_default();
    let Some(lang) = v["lang"].as_str().filter(|l| ["en", "pt-BR"].contains(l)) else { return fail(Error::Bad("lang must be en or pt-BR".into())) };
    match app.store.set_lang(lang) { Ok(()) => js(200, &json!({"lang": lang})), Err(e) => fail(e) }
}

/// Answer `/api/app` on this computer only, 403 for another Host: GET tells whether the desktop app is installed, {"app"}, and
/// POST `{"canvas": <id>}`, from a page of this server (see `refused`), opens that canvas in the app, whose window comes
/// forward, and answers {"opened": bool}; 404 for an unknown canvas. The address opened is always `/c/<id>` of this server.
async fn in_app(app: Arc<App>, req: Request, nets: &[String]) -> Resp {
    let (parts, body) = req.into_parts();
    let host = parts.headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !nets.iter().any(|n| n == host) { return js(403, &json!({"error": "bad host"})); }
    if parts.method == Method::GET {
        return js(200, &json!({"app": tokio::task::spawn_blocking(crate::cli::has_app).await.unwrap_or(false)}));
    }
    if parts.method != Method::POST { return js(404, &json!({"error": "not found"})); }
    if let Some(no) = refused(&parts.headers, nets) { return no; }
    let Ok(raw) = to_bytes(body, 1024).await else { return fail(Error::TooLarge) };
    let v: Value = serde_json::from_slice(&raw).unwrap_or_default();
    let path = format!("/c/{}", v["canvas"].as_str().unwrap_or(""));
    let Some(id) = route("page", &path).map(|m| m[0].to_string()) else { return fail(Error::Bad("canvas must be the id of a canvas".into())) };
    tokio::task::spawn_blocking(move || match app.store.get_canvas(&id) {
        Ok(_) => js(200, &json!({"opened": crate::cli::in_app(&format!("http://127.0.0.1:{}{path}", app.port))})),
        Err(e) => fail(e),
    }).await.unwrap_or_else(|e| fail(Error::Internal(e.to_string())))
}

/// Return whether a write from page origin `o` (the Origin header) may reach the API: its host is one of `nets`, or `o` is
/// listed exactly in `ANYFEEDBACK_ORIGINS` (comma-separated, for example `chrome-extension://<id>` of an extension the user
/// trusts). The list is empty unless set.
fn origin_ok(o: &str, nets: &[String]) -> bool {
    let net = o.split_once("://").map(|(_, r)| r.split('/').next().unwrap_or("")).unwrap_or("");
    nets.iter().any(|n| n == net) || std::env::var("ANYFEEDBACK_ORIGINS").unwrap_or_default().split(',').any(|x| !x.trim().is_empty() && x.trim() == o)
}

/// Return whether a GET with `headers` may come from a page of this server or from no page at all, and not from one of another site, an artboard included: its Origin
/// is one `origin_ok` accepts, or, without one, the browser does not call it cross-site or same-site and its Referer, when it has one, is one of `nets`.
fn own_request(headers: &axum::http::HeaderMap, nets: &[String]) -> bool {
    let of = |k: &str| headers.get(k).map(|v| v.to_str().unwrap_or("").to_string());
    if let Some(o) = of("origin") { return origin_ok(&o, nets); }
    !of("sec-fetch-site").is_some_and(|s| s == "cross-site" || s == "same-site")
        && of("referer").is_none_or(|r| r.split_once("://").is_some_and(|(_, r)| nets.iter().any(|n| r.split(['/', '?', '#']).next() == Some(n.as_str()))))
}

/// Answer one request whose Host must be one of `nets`, sent by the device `lan` of the local network or, with None, by this computer: 403 for another Host, 403 for a write from an origin `origin_ok`
/// refuses (including the opaque "null") and for a picture asked by a page of another site (see `own_request`), 415 for a non-JSON write, then the live event stream, the inbox long-poll, any other GET or a POST;
/// other methods get 404.
async fn serve(app: Arc<App>, req: Request, nets: &[String], lan: Option<IpAddr>) -> Resp {
    let (parts, body) = req.into_parts();
    let (path, q) = (parts.uri.path().to_string(), parts.uri.query().unwrap_or("").to_string());
    let host = parts.headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !nets.iter().any(|n| n == host) { return js(403, &json!({"error": "bad host"})); }
    if parts.method == Method::POST {
        if let Some(o) = parts.headers.get(header::ORIGIN) {
            if !origin_ok(o.to_str().unwrap_or(""), nets) {
                return js(403, &json!({"error": "bad origin"}));
            }
        }
        if !parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json")) {
            return js(415, &json!({"error": "application/json required"}));
        }
        let limit = if path == "/api/files/import" || path == "/api/flows" || (path.starts_with("/api/canvas/") && path.ends_with("/files")) { MAX_IMPORT } else { MAX_BODY };
        if parts.headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| n > limit) {
            return fail(Error::TooLarge);
        }
        let raw = match to_bytes(body, limit).await { Ok(b) => b, Err(_) => return fail(Error::TooLarge) };
        let mut b: Value = if raw.is_empty() { json!({}) } else {
            match serde_json::from_slice(&raw) { Ok(v) => v, Err(e) => return fail(Error::Bad(e.to_string())) }
        };
        if let Some(ip) = lan {
            if !from_person(&mut b) { return js(403, &json!({"error": "not allowed from the local network"})); }
            if let Some(d) = app.lan.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|l| l.allowed.get_mut(&ip)) { d.sign(&mut b); }
            if let (true, Some(o)) = (path.ends_with("/answer"), b.as_object_mut()) { o.insert("lan".into(), json!(true)); }
        }
        let a = app.clone();
        return tokio::task::spawn_blocking(move || counted("POST", &path, || match a.post(&path, &b) { Ok(v) => js(200, &v), Err(e) => fail(e) }))
            .await.unwrap_or_else(|e| fail(Error::Internal(e.to_string())));
    }
    if parts.method != Method::GET { return js(404, &json!({"error": "not found"})); }
    if ["/api/shot", "/api/render", "/api/cast"].contains(&path.as_str()) && !own_request(&parts.headers, nets) { return js(403, &json!({"error": "bad origin"})); }
    if path == "/api/inbox" { return inbox(app, &q).await; }
    if let Some(m) = route("cv", &path) {
        if m[1] == "events" { return events(app, m[0].to_string()).await; }
    }
    let a = app.clone();
    let seen = parts.headers.get(header::IF_NONE_MATCH).cloned();
    let r = tokio::task::spawn_blocking(move || counted("GET", &path, || a.get(&path, &q).unwrap_or_else(fail))).await.unwrap_or_else(|e| fail(Error::Internal(e.to_string())));
    unchanged(r, seen.as_ref())
}

/// Stream the live events of canvas `canvas_id` as Server-Sent Events ("event: <name>" with data {"canvas": id}), starting with
/// an ": ok" comment and sending a ping comment every 15 s; 404 for an unknown canvas. While the stream is open the canvas counts
/// as watched (see `background`), and the count drops when it ends.
async fn events(app: Arc<App>, canvas_id: String) -> Resp {
    let (a, c) = (app.clone(), canvas_id.clone());
    if let Ok(Err(e)) = tokio::task::spawn_blocking(move || crate::meter::run("events: open", |_| 0, || a.store.get_canvas(&c))).await { return fail(e); }
    let mut rx = app.events.subscribe();
    *app.views.lock().unwrap_or_else(|e| e.into_inner()).entry(canvas_id.clone()).or_insert(0) += 1;
    let guard = ViewGuard { app: app.clone(), canvas: canvas_id.clone() };
    let stream = async_stream::stream! {
        let _guard = guard;
        yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b": ok\n\n"));
        loop {
            match tokio::time::timeout(Duration::from_secs(15), rx.recv()).await {
                Ok(Ok((cid, ev))) if cid == canvas_id => {
                    yield Ok(axum::body::Bytes::from(format!("event: {ev}\ndata: {}\n\n", json!({"canvas": canvas_id}))));
                }
                Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
                Ok(Err(_)) => break,
                Err(_) => yield Ok(axum::body::Bytes::from_static(b": ping\n\n")),
            }
        }
    };
    let mut r = Response::new(Body::from_stream(stream));
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// Answer the inbox long-poll: return as soon as `chat` has open comments after `since`, or [] after `wait` seconds (30 at most);
/// each comment on an element carries it (see `with_elements`), and with mark=1 a release its agent answered does not come back (see `crate::store::answered_release`) and the returned comments are marked as received by the agent and their canvases get a live comment event. With cuts=1 the cut texts nobody told of come too, after the comments (see `Store::take_cuts`). With
/// `watcher=<start time in nanoseconds>-<process id>` the poll belongs to that watch process: the newest watcher seen for the
/// chat wins, and a poll of an older one (waiting or new) is answered at once with 410 {error, superseded: true} and marks nothing.
async fn inbox(app: Arc<App>, q: &str) -> Resp {
    let chat = param(q, "chat");
    let watcher = param(q, "watcher").split_once('-').and_then(|(t, p)| Some((t.parse::<u128>().ok()?, p.parse::<u32>().ok()?)));
    let since: i64 = param(q, "since").parse().unwrap_or(0);
    let wait: f64 = param(q, "wait").parse::<f64>().unwrap_or(0.0).clamp(0.0, 30.0);
    let (mark, cuts) = (param(q, "mark") == "1", param(q, "cuts") == "1");
    if wait > 0.0 { let (a, c) = (app.clone(), chat.clone()); let _ = tokio::task::spawn_blocking(move || crate::meter::run("inbox: request", |_| 0, || a.hear(&c))).await; }
    let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(wait);
    loop {
        let notified = app.chat.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let (a, c) = (app.clone(), chat.clone());
        let items = match tokio::task::spawn_blocking(move || crate::meter::run("inbox: look", |_| 0, || a.store.inbox(&c, since))).await {
            Ok(Ok(mut i)) => { if mark { i.retain(|c| !crate::store::answered_release(c)); } i }
            Ok(Err(e)) => return fail(e),
            Err(e) => return fail(Error::Internal(e.to_string())),
        };
        if watcher.is_some_and(|w| !app.current_watch(&chat, w)) {
            return js(410, &json!({"error": format!("a newer watch of chat {chat} took over"), "superseded": true}));
        }
        let mut news = Vec::new();
        if cuts {
            let (a, c) = (app.clone(), chat.clone());
            if let Ok(Ok(l)) = tokio::task::spawn_blocking(move || crate::meter::run("inbox: cuts", |_| 0, || a.store.take_cuts("", &c))).await { news = l; }
        }
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if !items.is_empty() || !news.is_empty() || left.is_zero() {
            if mark && !items.is_empty() {
                let ids: Vec<i64> = items.iter().filter_map(|i| i["id"].as_i64()).collect();
                let a = app.clone();
                if let Ok(Ok(changed)) = tokio::task::spawn_blocking(move || crate::meter::run("inbox: deliver", |_| 0, || a.store.deliver(&ids))).await {
                    for c in changed { app.emit(&c, "comment"); }
                }
            }
            let a = app.clone();
            let items = tokio::task::spawn_blocking(move || crate::meter::run("inbox: answer", |_| 0, || { let mut items = items; with_elements(&a.store, &mut items); items.extend(news); items })).await.unwrap_or_default();
            return js(200, &Value::Array(items));
        }
        let _ = tokio::time::timeout(left.min(Duration::from_secs(1)), notified).await;
    }
}

/// Answer one request from another device of the local network. The Host must be an IP address on the local network port.
/// The access ends by itself at its deadline (see `lan_expire`), and the key with it.
/// A link carrying the key (`?k=<key>`) stores the key in the `afk` cookie until then, admits the address of the device and redirects
/// to the same address without the key; afterwards the cookie or the admitted address lets the requests of `lan_allows` through
/// to `serve`, whose writes are those of a person (see `from_person`), under the one name of the device (see `Device::sign`), a reply sending nothing the person at the computer held, and within its limit of requests, over which it gets 429 with `Retry-After`. Anything else gets 403. For an admitted device, screen
/// pages (`/a/`, `/f/`) come with their addresses of sites on this computer turned into `/lh/` paths, so screens styled from
/// `localhost` look the same, and a GET of `/lh/<port>/<path>` is forwarded to the site on that port of this computer only when a
/// screen served here named it (never the ports of this server), and comes in a sandbox, so its scripts reach nothing of this server.
async fn lan_handle(State(app): State<Arc<App>>, axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>, mut req: Request) -> Resp {
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let q = req.uri().query().unwrap_or("").to_string();
    let path = req.uri().path().to_string();
    let cookie = req.headers().get(header::COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    lan_expire(&app);
    let (key, port, until) = {
        let lan = app.lan.lock().unwrap_or_else(|e| e.into_inner());
        match lan.as_ref() { Some(l) => (l.key.clone(), l.port, l.until), None => return js(404, &json!({"error": "not found"})) }
    };
    let ip_host = host.parse::<SocketAddr>().is_ok_and(|a| a.port() == port);
    if !ip_host { return js(403, &json!({"error": "bad host"})); }
    let admit = |app: &App| { if let Some(l) = app.lan.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { l.allowed.entry(peer.ip()).or_insert_with(Device::new); } };
    if param(&q, "k") == key {
        admit(&app);
        let rest: Vec<&str> = q.split('&').filter(|p| !p.starts_with("k=") && !p.is_empty()).collect();
        let to = if rest.is_empty() { path } else { format!("{path}?{}", rest.join("&")) };
        return Response::builder().status(302).header(header::LOCATION, to).header(header::CACHE_CONTROL, "no-store")
            .header(header::SET_COOKIE, format!("afk={key}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax", (until - now()).max(0.0) as u64)).body(Body::empty()).unwrap();
    }
    let by_cookie = cookie.split(';').any(|c| c.trim() == format!("afk={key}"));
    if by_cookie { admit(&app); }
    let wait = app.lan.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|l| l.allowed.get_mut(&peer.ip())).map(|d| d.count(req.method() != Method::GET));
    if let Some(Some(s)) = wait {
        let mut r = js(429, &json!({"error": format!("too many requests from this device: wait {s} s")}));
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(s));
        return r;
    }
    if wait.is_none() {
        return send(403, "<!doctype html><meta name=viewport content=\"width=device-width\"><p style=\"font:16px system-ui;padding:24px\">AnyFeedback: open the link from the QR code on the computer again.</p>", "text/html; charset=utf-8", None);
    }
    if let Some(c) = Regex::new(r"^/lh/(\d{1,5})(/.*)?$").unwrap().captures(&path) {
        let named = |p: &u16| app.lan.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|l| l.sites.contains(p));
        let local = c[1].parse::<u16>().ok().filter(|p| *p != app.port && *p != port && named(p));
        let Some(local) = local.filter(|_| req.method() == Method::GET) else { return js(403, &json!({"error": "not allowed"})) };
        let target = format!("http://127.0.0.1:{local}{}{}", c.get(2).map_or("/", |m| m.as_str()), if q.is_empty() { String::new() } else { format!("?{q}") });
        return tokio::task::spawn_blocking(move || local_site(&target, local)).await.unwrap_or_else(|_| js(502, &json!({"error": "local site"})));
    }
    if !lan_allows(req.method(), &path) { return js(403, &json!({"error": "not allowed from the local network"})); }
    if !path.starts_with("/a/") && !path.starts_with("/f/") { return serve(app, req, &[host], Some(peer.ip())).await; }
    req.headers_mut().remove(header::IF_NONE_MATCH);
    let (r, sites) = localize(serve(app.clone(), req, &[host], Some(peer.ip())).await).await;
    if let Some(l) = app.lan.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { l.sites.extend(sites); }
    r
}

/// Tell whether another device of the local network may ask `method` on `path`: the pages, artboards and data the canvas and the
/// home page read, and the writes of a person who comments, replies, closes or reopens a comment, orders or stops what waits, ticks a
/// list, picks a version, approves, rejects and releases. Nothing else passes: no publishing, deleting, importing, exporting, folder,
/// setting or agent route.
fn lan_allows(method: &Method, path: &str) -> bool {
    static READ: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(r"^/(?:|style\.css|(?:bridge|anycanvas|ui|send|motion|compare|checks|review|approval|waves|local)\.js",
        r"|c/[a-z0-9]+|a/[a-z0-9]+(?:/v/\d+)?|b/[0-9a-f]{64}|f/[a-z0-9]+/.+",
        r"|api/(?:files|folders|waiting|agents|config|health|shot|render|canvases/trash)|api/files/[a-z0-9]+|api/folders/[a-z0-9]+/review",
        r"|api/canvas/[a-z0-9]+(?:/(?:events|presence|handover))?|api/(?:files|canvas|artboards)/[a-z0-9]+/brief|api/artboards/[a-z0-9]+/verify",
        r"|api/canvas/[a-z0-9]+/artboards/[a-z0-9-]+/(?:brief|verify|check))$")).unwrap());
    static WRITE: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(r"^/api/(?:canvas/[a-z0-9]+/(?:comments|release|choose|approve|handover|shapes|visit)",
        r"|comments/\d+/(?:answer|resolve|reopen|order|stop))$")).unwrap());
    if *method == Method::GET { READ.is_match(path) } else { *method == Method::POST && WRITE.is_match(path) }
}

/// Make the write body `b`, sent by another device of the local network, that of a person: an author named as the agent becomes
/// nameless, and `by` and the mark of an agent's question in `meta` go away. Return false when the body asks for what only the
/// computer may do: `drop` shapes, or make a comment that stands for a release or a question.
fn from_person(b: &mut Value) -> bool {
    let agent = |v: &Value| v.as_str().is_some_and(|a| a.trim().eq_ignore_ascii_case("agent"));
    if agent(&b["author"]) { b["author"] = json!(""); }
    if let Some(o) = b.as_object_mut() { o.remove("by"); }
    if agent(&b["meta"]["via"]) { if let Some(m) = b["meta"].as_object_mut() { m.remove("via"); } }
    let none = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty);
    none(&b["drop"]) && !["release", "question"].iter().any(|k| b["anchor"]["kind"] == *k)
}

/// Fetch `url` from a site running on port `local` of this computer and answer with its status, content type and body
/// (at most 50 MB), in the sandbox of the screens; HTML and CSS bodies are rewritten by `relink` for that port. Answer 502 when the site does not answer.
fn local_site(url: &str, local: u16) -> Resp {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).try_proxy_from_env(false).redirects(0).build();
    let r = match agent.get(url).call() {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(_) => return js(502, &json!({"error": "the site on this computer did not answer"})),
    };
    let (code, ctype) = (r.status(), r.content_type().to_string());
    let full = r.header("content-type").unwrap_or("application/octet-stream").to_string();
    let mut body = Vec::new();
    if std::io::Read::read_to_end(&mut std::io::Read::take(r.into_reader(), 50 << 20), &mut body).is_err() {
        return js(502, &json!({"error": "the site on this computer did not answer"}));
    }
    if ctype == "text/html" || ctype == "text/css" {
        body = relink(&String::from_utf8_lossy(&body), Some(local)).into_bytes();
    }
    send(code, body, &full, Some("sandbox allow-scripts"))
}

static SITE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:https?:)?//(?:localhost|127\.0\.0\.1|\[::1\]):(\d{1,5})").unwrap());

/// Return `text` with every address of a site on this computer (`http://localhost:<port>`, `//127.0.0.1:<port>`,
/// `http://[::1]:<port>`) turned into `/lh/<port>`, the path the local network listener forwards to that site. With `local`,
/// root-relative addresses in `url(...)`, `src=` and `href=` also get `/lh/<local>`, so a page or style sheet fetched from that
/// site keeps loading its own files.
fn relink(text: &str, local: Option<u16>) -> String {
    static ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(url\(\s*['"]?|(?:src|href)\s*=\s*['"])/([^/])"#).unwrap());
    let text = match local { Some(p) => ROOT.replace_all(text, format!("${{1}}/lh/{p}/${{2}}").as_str()), None => text.into() };
    SITE.replace_all(&text, "/lh/$1").into_owned()
}

/// Return the screen response `r` with its HTML or CSS body rewritten by `relink` (no port of its own), keeping its status and
/// headers, and the ports of the sites on this computer it names; any other response is returned unchanged, and a body over 50 MB
/// gets a 502 instead.
async fn localize(r: Resp) -> (Resp, Vec<u16>) {
    let ctype = r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if !ctype.starts_with("text/html") && !ctype.starts_with("text/css") { return (r, Vec::new()); }
    let (mut parts, body) = r.into_parts();
    let Ok(bytes) = to_bytes(body, 50 << 20).await else { return (js(502, &json!({"error": "screen too large"})), Vec::new()) };
    parts.headers.remove(header::CONTENT_LENGTH);
    let text = String::from_utf8_lossy(&bytes);
    let sites = SITE.captures_iter(&text).filter_map(|c| c[1].parse().ok()).collect();
    (Response::from_parts(parts, Body::from(relink(&text, None))), sites)
}

/// Return the address of this computer on the local network: the one its default route leaves from, found without sending
/// anything; None when it has no network.
fn lan_ip() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    Some(s.local_addr().ok()?.ip())
}

/// Describe the local network access: `{"on": false}` when it is off, else `{"on": true, "port", "ip", "url", "qr", "until"}`, where
/// `until` is when it ends by itself (Unix seconds), `url` opens `path` (`/` when empty) from another device with the key, and `qr` is that address as an SVG QR code.
fn lan_info(app: &App, path: &str) -> Value {
    lan_expire(app);
    let lan = app.lan.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(l), Some(ip)) = (lan.as_ref(), lan_ip()) else { return json!({"on": false}) };
    let path = if path.starts_with('/') { path.to_string() } else { "/".to_string() };
    let sep = if path.contains('?') { '&' } else { '?' };
    let url = format!("http://{ip}:{}{path}{sep}k={}", l.port, l.key);
    let qr = qrcode::QrCode::new(url.as_bytes()).map(|c| c.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build()).unwrap_or_default();
    json!({"on": true, "port": l.port, "ip": ip.to_string(), "url": url, "qr": qr, "until": l.until})
}

/// Turn the local network access on, replacing a running one: listen on every address of the computer (the recorded port, else
/// 4880 and the next 20 ports, else any free one), with the key and the deadline `kept` when given, or a new random key and a deadline LAN_TTL from now, and record `{"on": true, "key",
/// "port", "until"}` in `lan.json` of the state directory so a server restarted before the deadline turns it on again with the same links, until the same time.
async fn lan_start(app: &Arc<App>, kept: Option<(String, f64)>) -> Result<()> {
    lan_stop(app);
    let saved: Value = std::fs::read_to_string(home().join("lan.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let first = saved["port"].as_u64().map(|p| p as u16).unwrap_or(4880);
    let mut listener = None;
    for p in std::iter::once(first).chain(4880..=4900).chain(std::iter::once(0)) {
        if let Ok(l) = tokio::net::TcpListener::bind(("0.0.0.0", p)).await { listener = Some(l); break; }
    }
    let listener = listener.ok_or_else(|| Error::Internal("no free port for the local network".into()))?;
    let port = listener.local_addr()?.port();
    let (key, until) = kept.unwrap_or_else(|| (rand::random::<[u8; 16]>().iter().map(|b| format!("{b:02x}")).collect(), now() + LAN_TTL));
    let router = Router::new().fallback(lan_handle).with_state(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let task = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
    std::fs::write(home().join("lan.json"), json!({"on": true, "key": key, "port": port, "until": until}).to_string())?;
    *app.lan.lock().unwrap_or_else(|e| e.into_inner()) = Some(Lan { key, port, until, allowed: HashMap::new(), sites: HashSet::new(), task });
    Ok(())
}

/// Turn the local network access off when its deadline passed.
fn lan_expire(app: &App) {
    if app.lan.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|l| now() >= l.until) { lan_stop(app); }
}

/// Return the key and the deadline to turn the local network access on again with, from `saved`, the content of `lan.json`, at the time `now`: None when it was off, its deadline passed, is
/// further than LAN_TTL away or was never kept.
fn lan_kept(saved: &Value, now: f64) -> Option<(String, f64)> {
    let until = saved["until"].as_f64().filter(|u| *u > now && *u <= now + LAN_TTL)?;
    (saved["on"] == true).then_some((saved["key"].as_str().filter(|k| k.len() == 32)?.to_string(), until))
}

/// Return what an agent runs so that the comments reach the chat `chat`, for the answer of a command it runs anyway while nobody listens there.
pub fn listen_hint(chat: &str) -> String { format!("nobody listens for this chat: run in the background, with no time limit, watch --chat {chat} --once") }

/// Turn the local network access off: stop listening, forget the admitted devices and record `{"on": false, "port"}` in
/// `lan.json`, so the next links get a new key on the same port.
fn lan_stop(app: &App) {
    if let Some(l) = app.lan.lock().unwrap_or_else(|e| e.into_inner()).take() {
        l.task.abort();
        let _ = std::fs::write(home().join("lan.json"), json!({"on": false, "port": l.port}).to_string());
    }
}

/// Bind the server on 127.0.0.1, trying `start` and the next 20 ports, and return the listener with the port it got; fail with
/// the last bind error when none is free.
async fn bind(start: u16) -> std::io::Result<(tokio::net::TcpListener, u16)> {
    let mut last = None;
    for p in start..=start.saturating_add(20) {
        match tokio::net::TcpListener::bind(("127.0.0.1", p)).await {
            Ok(l) => { let port = l.local_addr()?.port(); return Ok((l, port)); }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free port")))
}

/// Read the cut texts and where the arrows leave from (see `crate::cuts::measure`) of each artboard just published or whose arrows changed, named by `due` as its canvas and its id, or the
/// end of its page's address, one page at a time once no publish came for the first time of `CUTS`, or after its second at most, and wake the watch of its chat when there are new
/// ones. A page that cannot be read, or a computer with no browser, gives no warning.
fn read_cuts(app: &App, due: &std::sync::mpsc::Receiver<(String, String)>) {
    while let Ok(one) = due.recv() {
        let start = std::time::Instant::now();
        let mut now: std::collections::BTreeMap<String, HashSet<String>> = std::collections::BTreeMap::new();
        now.entry(one.0).or_default().insert(one.1);
        while start.elapsed() < CUTS.1 {
            let Ok((cid, at)) = due.recv_timeout(CUTS.0) else { break };
            now.entry(cid).or_default().insert(at);
        }
        for (cid, at) in now { crate::meter::run("background: arrows", |_| 0, || {
            let Ok(c) = app.store.get_canvas(&cid) else { return };
            let arts = c["artboards"].as_array().map(Vec::as_slice).unwrap_or_default();
            for a in arts {
                let (id, src) = (text(a, "id"), text(a, "src"));
                if src.is_empty() || !at.iter().any(|k| *k == id || (k.starts_with('/') && src.ends_with(k.as_str()))) { continue; }
                let url = format!("http://127.0.0.1:{}{src}?r={}", app.port, text(a, "rev"));
                let mut leave: Vec<String> = c["edges"].as_array().into_iter().flatten().filter(|e| crate::store::lead(arts, e["from"].as_str().unwrap_or("")) == id).map(|e| text(e, "from_selector")).filter(|s| !s.is_empty()).collect();
                leave.sort();
                leave.dedup();
                let Ok(cuts) = crate::cuts::measure(&home(), &url, a["width"].as_i64().unwrap_or(1440), a["height"].as_i64().unwrap_or(900), &leave) else { continue };
                if app.store.set_read(&cid, &id, &a["rev"], &cuts["ports"]).unwrap_or(false) && !leave.is_empty() { app.emit(&cid, "artboard"); }
                if app.store.set_cuts(&cid, &id, &cuts).unwrap_or(false) { app.chat.notify_waiters(); }
            }
        }); }
    }
}

/// Start the background loops of `app`: the reading of cut texts of what `due` names (see `read_cuts`); every 5 s the local network access past its deadline goes off, expired claims reopen and their canvases get a live comment event,
/// the screens of an import that went silent stop waiting and their canvases get a live artboard event, and every
/// second each watched canvas (one with an open live event stream, see `events`) whose flow folder changed (or is seen for the
/// first time while watched) gets a live artboard event; a canvas no page watches is not walked. Every hour the pictures over
/// the limit go away (see `crate::shot::trim`). The counts of the work done (see `crate::meter`) are taken from the state directory now and kept there every 5 minutes.
fn background(app: Arc<App>, due: std::sync::mpsc::Receiver<(String, String)>) {
    crate::meter::load(&home());
    tokio::spawn(async {
        loop {
            let _ = tokio::task::spawn_blocking(|| crate::shot::trim(&home(), crate::shot::SHOTS_MOST)).await;
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
    tokio::spawn(async {
        loop {
            tokio::time::sleep(Duration::from_secs(300)).await;
            let _ = tokio::task::spawn_blocking(|| crate::meter::save(&home())).await;
        }
    });
    let a = app.clone();
    std::thread::spawn(move || read_cuts(&a, &due));
    let a = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let b = a.clone();
            if let Ok(Ok(changed)) = tokio::task::spawn_blocking(move || crate::meter::run("background: claims", |_| 0, || b.store.expire_claims())).await {
                for c in changed { a.emit(&c, "comment"); }
            }
            for c in a.store.expire_arrivals() { a.emit(&c, "artboard"); }
            lan_expire(&a);
        }
    });
    tokio::spawn(async move {
        let mut seen: HashMap<String, (u128, usize)> = HashMap::new();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let watched: std::collections::HashSet<String> = app.views.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
            if watched.is_empty() { continue; }
            let b = app.clone();
            let Ok(Ok(list)) = tokio::task::spawn_blocking(move || crate::meter::run("background: flows", |_| 0, || {
                b.store.flow_canvases().map(|l| l.into_iter().filter(|(c, _)| watched.contains(c)).map(|(c, f)| { let s = flow::signature(Path::new(&f)); (c, s) }).collect::<Vec<_>>())
            })).await else { continue };
            for (cid, sig) in list {
                if seen.get(&cid) != Some(&sig) { app.emit(&cid, "artboard"); }
                seen.insert(cid, sig);
            }
        }
    });
}

/// Return the `/api/health` answer of an AnyFeedback server on 127.0.0.1:`port` (`{ok: true, pid, version?}`, `version`
/// absent when the server does not report one), or None when nothing answers within 1 s or the answer lacks `ok: true`.
pub fn probe(port: u16) -> Option<Value> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(1)).try_proxy_from_env(false).build();
    let v: Value = agent.get(&format!("http://127.0.0.1:{port}/api/health")).call().ok()?.into_json().ok()?;
    (v["ok"] == true).then_some(v)
}

/// Return the `/api/health` answer of the server on 127.0.0.1:`port` like `probe`, but wait for a busy one: while the port
/// accepts connections and the answer is late, ask again, each try allowed twice the time of the last (1 s up to 15 s). None as
/// soon as nothing accepts connections on the port or what answers is not an AnyFeedback server. Fails with `Conflict` when the
/// port keeps accepting connections without an answer for 300 s.
pub fn answer(port: u16) -> Result<Option<Value>> {
    let t0 = std::time::Instant::now();
    let mut secs = 1;
    loop {
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(secs)).try_proxy_from_env(false).build();
        match agent.get(&format!("http://127.0.0.1:{port}/api/health")).call() {
            Ok(r) => return Ok(r.into_json::<Value>().ok().filter(|v| v["ok"] == true)),
            Err(ureq::Error::Status(..)) => return Ok(None),
            Err(_) => {}
        }
        if std::net::TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(1)).is_err() { return Ok(None); }
        if t0.elapsed() > Duration::from_secs(300) {
            return Err(Error::Conflict(format!("the server on port {port} accepts connections but has not answered /api/health for 300 s")));
        }
        secs = (secs * 2).min(15);
    }
}

/// Return whether release tag or version `tag` (`v2.1.14` or `2.1.14`) is above `current` (`2.1.13`), comparing the
/// dot-separated numbers in order; a part that is not a number counts as 0.
pub fn is_newer(tag: &str, current: &str) -> bool {
    let parts = |v: &str| v.trim_start_matches('v').split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(tag) > parts(current)
}

/// Return whether the `/api/health` answer `v` comes from a server older than this program: it reports a lower version or none.
fn older(v: &Value) -> bool {
    v["version"].as_str().is_none_or(|x| is_newer(VERSION, x))
}

/// Return the pid reported by an AnyFeedback server answering on 127.0.0.1:`port` that is not older than this program, or None
/// when none answers within 1 s or the one answering is older.
pub fn health(port: u16) -> Option<u64> {
    let v = probe(port)?;
    (!older(&v)).then(|| v["pid"].as_u64()).flatten()
}

/// Ask the server on 127.0.0.1:`port` to stop: it takes no new connection, finishes the requests in progress for up to 10 s and
/// stops serving. Return whether it accepted.
pub fn quit(port: u16) -> bool {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(2)).try_proxy_from_env(false).build();
    agent.post(&format!("http://127.0.0.1:{port}/api/quit")).set("Content-Type", "application/json").send_string("{}").is_ok()
}

pub enum Claim {
    Mine(std::fs::File),
    Theirs(u16),
}

/// Make the caller the only server of the state directory `dir`, by an exclusive lock on `engine.lock` that the system releases
/// when the holding process ends; the holder writes its pid to `engine.pid`. Returns `Claim::Mine` with the locked file, held
/// for as long as the caller keeps it, or `Claim::Theirs` with the port of the server that keeps the place. A holder that server.json records and that is not
/// older than this program keeps the place. An older one is asked to stop (see `quit`) and waited for. A holder that is still
/// there after `bound` (older and not stopping, or not answering) has its process ended when it is another process and an
/// AnyFeedback one (see `is_anyfeedback`). The time it copies an older database (see `crate::cli::copying`), when it cannot answer yet, does not count, so its copy is never cut. Fails with `Conflict` when the lock is still held 10 s after `bound`.
pub fn claim(dir: &Path, bound: Duration) -> Result<Claim> {
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("engine.lock"))?;
    let mut t0 = std::time::Instant::now();
    let (mut asked, mut ended) = (false, false);
    loop {
        if crate::cli::copying(dir) { t0 = std::time::Instant::now(); }
        if lock.try_lock().is_ok() {
            std::fs::write(dir.join("engine.pid"), std::process::id().to_string())?;
            return Ok(Claim::Mine(lock));
        }
        let pid = std::fs::read_to_string(dir.join("engine.pid")).ok().and_then(|t| t.trim().parse::<u64>().ok());
        let r: Value = std::fs::read_to_string(dir.join("server.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if let Some(port) = r["port"].as_u64().map(|p| p as u16).filter(|_| pid.is_some() && r["pid"].as_u64() == pid) {
            if let Some(v) = probe(port).filter(|v| v["pid"].as_u64() == pid) {
                if !older(&v) { return Ok(Claim::Theirs(port)); }
                asked = asked || quit(port);
            }
        }
        if t0.elapsed() > bound + Duration::from_secs(10) {
            return Err(Error::Conflict(format!("another AnyFeedback server holds {} and did not stop; end its process and try again", dir.display())));
        }
        if !ended && t0.elapsed() > bound {
            if let Some(pid) = pid.filter(|p| *p != u64::from(std::process::id()) && is_anyfeedback(*p)) { end_process(pid, false); ended = true; }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Return the program that runs the command line of AnyFeedback: this one, or, from the desktop app, the `anyfeedback` installed beside
/// it; None when there is none.
fn command_line() -> Option<std::path::PathBuf> {
    let me = std::env::current_exe().ok()?;
    if me.file_stem()? == "anyfeedback" { return Some(me); }
    Some(me.with_file_name(format!("anyfeedback{}", std::env::consts::EXE_SUFFIX))).filter(|p| p.is_file())
}

/// Ask the system to end process `pid`, with `tree` also the ones it started: at once on Windows, with SIGTERM elsewhere, which
/// AnySnap answers by closing its browser.
pub(crate) fn end_process(pid: u64, tree: bool) {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("taskkill");
        c.args(["/F", "/PID", &pid.to_string()]).args(tree.then_some("/T")).creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let _ = tree;
        let mut c = std::process::Command::new("kill");
        c.arg(pid.to_string());
        c
    };
    let _ = cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

/// Return whether the running process `pid` is an AnyFeedback program, by its name; false when there is no such process or its
/// name cannot be read.
fn is_anyfeedback(pid: u64) -> bool {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("tasklist");
        c.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]).creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = std::process::Command::new("ps");
        c.args(["-p", &pid.to_string(), "-o", "comm="]);
        c
    };
    cmd.output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("anyfeedback"))
}

/// Stop the server recorded in server.json of the state directory `dir` when it still answers on its recorded port with its
/// recorded pid and is older than this program (see `older`): ends that process and waits up to 5 s for the port to stop
/// answering. Nothing else is ever stopped: a server of this version or a newer one, a server answering with another pid, and a
/// server that is not the recorded one are left running. Fails with `Conflict` naming the port and pid when the recorded older
/// server still answers after 5 s; the caller then starts no server of its own on the same database.
pub fn retire(dir: &Path) -> Result<()> {
    let Some(r) = std::fs::read_to_string(dir.join("server.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return Ok(()) };
    let (Some(port), Some(pid)) = (r["port"].as_u64().map(|p| p as u16), r["pid"].as_u64()) else { return Ok(()) };
    let Some(v) = probe(port) else { return Ok(()) };
    if v["pid"].as_u64() != Some(pid) || !older(&v) { return Ok(()); }
    end_process(pid, false);
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        if probe(port).and_then(|v| v["pid"].as_u64()) != Some(pid) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Error::Conflict(format!("the AnyFeedback server of another version on port {port} (pid {pid}) did not stop; end that process and try again")))
}

/// Serve AnyFeedback on 127.0.0.1 until the process ends, on `port` (or ANYFEEDBACK_PORT, or 4780) or the first free port of the
/// next 20, backed by the database in the state directory, and record {port, pid} in server.json. One server serves a state
/// directory at a time (see `claim`): when another one keeps the place, return its port without starting. A server recorded in
/// server.json that holds no lock is kept when server.json records the first port and it answers there, waited for while busy
/// (see `answer`), and is not older than this program; an older one is stopped first (see `retire`), and this fails when it does
/// not stop. Any other server on the port is left alone, so this one takes the next free port. `ready` is called with the port
/// once the server listens. Returns when asked to stop (see `quit`).
pub async fn run(port: Option<u16>, ready: impl FnOnce(u16)) -> Result<u16> {
    let start = port.or_else(|| std::env::var("ANYFEEDBACK_PORT").ok().and_then(|p| p.parse().ok())).unwrap_or(DEFAULT_PORT);
    let dir = home();
    let d = dir.clone();
    let _engine = match tokio::task::spawn_blocking(move || claim(&d, Duration::from_secs(60))).await.map_err(|e| Error::Internal(e.to_string()))?? {
        Claim::Theirs(port) => return Ok(port),
        Claim::Mine(lock) => lock,
    };
    let d = dir.clone();
    tokio::task::spawn_blocking(move || retire(&d)).await.map_err(|e| Error::Internal(e.to_string()))??;
    let mine = std::fs::read_to_string(dir.join("server.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|r| r["port"] == start);
    let found = tokio::task::spawn_blocking(move || if mine { answer(start) } else { Ok(None) }).await.map_err(|e| Error::Internal(e.to_string()))??;
    if let Some(pid) = found.filter(|v| !older(v)).and_then(|v| v["pid"].as_u64()) {
        std::fs::write(dir.join("server.json"), json!({"port": start, "pid": pid}).to_string())?;
        return Ok(start);
    }
    let store = Store::open(&dir.join("anyfeedback.db"))?;
    if let Err(e) = store.shrink(100 << 20) { eprintln!("anyfeedback: the database file was not shrunk: {e}"); }
    let (listener, real) = bind(start).await?;
    let (tx, _) = broadcast::channel(1024);
    let (cuts, due) = std::sync::mpsc::channel();
    let app = Arc::new(App { store, cuts, port: real, events: tx, chat: Notify::new(), presence: Mutex::new(HashMap::new()), lan: Mutex::new(None), views: Mutex::new(HashMap::new()), watchers: Mutex::new(HashMap::new()), kept: Mutex::default(), quit: Notify::new() });
    std::fs::write(dir.join("server.json"), json!({"port": real, "pid": std::process::id()}).to_string())?;
    background(app.clone(), due);
    let kept = app.clone();
    std::thread::spawn(move || match kept.store.compact() {
        Ok(0) => {}
        Ok(n) => eprintln!("anyfeedback: {n} pages did not read back the same and were left uncompressed"),
        Err(e) => eprintln!("anyfeedback: the database was not compacted: {e}"),
    });
    let saved: Value = std::fs::read_to_string(dir.join("lan.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if let Some(kept) = lan_kept(&saved, now()) { let _ = lan_start(&app, Some(kept)).await; }
    ready(real);
    let router = Router::new().fallback(handle).with_state(app.clone());
    let (stopping, late) = (app.clone(), app);
    tokio::select! {
        r = axum::serve(listener, router).with_graceful_shutdown(async move { stopping.quit.notified().await }) => r?,
        _ = async { late.quit.notified().await; tokio::time::sleep(Duration::from_secs(10)).await } => {}
    }
    Ok(real)
}

#[cfg(test)]
mod claim_tests {
    use super::*;

    #[test]
    fn the_local_network_access_has_a_deadline_a_limit_and_one_name_per_device() {
        let key = "0".repeat(32);
        let kept = |v: Value| lan_kept(&v, 1000.0);
        assert_eq!(kept(json!({"on": true, "key": key, "until": 1500.0})), Some((key.clone(), 1500.0)));
        for no in [json!({"on": true, "key": key}), json!({"on": true, "key": key, "until": 999.0}), json!({"on": true, "key": key, "until": 1e12}), json!({"on": false, "key": key, "until": 1500.0}), json!({"on": true, "key": "", "until": 1500.0})] { assert!(kept(no).is_none()); }
        let mut d = Device::new();
        assert!((0..LAN_WRITES).all(|_| d.count(true).is_none()) && d.count(true).is_some_and(|s| (1..=60).contains(&s)));
        assert!((0..LAN_READS).all(|_| d.count(false).is_none()) && d.count(false).is_some());
        d.since = Instant::now().checked_sub(Duration::from_secs(61)).unwrap_or(d.since);
        assert!(d.count(true).is_none());
        let mut say = |name: Value| { let mut b = json!({"author": name, "text": "x"}); d.sign(&mut b); b["author"].clone() };
        assert_eq!([say(json!("Você")), say(json!("Ana")), say(json!("Rui")), say(json!("You")), say(json!(null))], [json!("Você"), json!("Ana"), json!("Ana"), json!("Ana"), json!("Ana")]);
    }

    #[test]
    fn a_page_of_this_server_runs_only_its_own_scripts() {
        let p = page_policy("<script src=\"/a.js\"></script>\r\n<script>\r\nlet a;\r\n</script>", "'none'");
        assert!(p.contains(&format!("script-src 'self' 'sha256-{}';", base64::engine::general_purpose::STANDARD.encode(Sha256::digest("\nlet a;\n")))) && p.ends_with("frame-ancestors 'none'"), "{p}");
        for (name, own) in [("home.html", 1), ("canvas.html", 3), ("app.html", 1)] {
            let r = page(name, "'self'");
            let p = r.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
            assert!(p.matches("'sha256-").count() == own && !p.split(';').any(|d| d.trim().starts_with("script-src") && d.contains("unsafe")), "{name}: {p}");
            assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        }
    }

    #[test]
    fn a_page_of_another_site_asks_for_no_picture() {
        let nets = ["127.0.0.1:4995".to_string()];
        let ask = |list: &[(&'static str, &str)]| { let mut h = axum::http::HeaderMap::new(); for (k, v) in list { h.insert(*k, HeaderValue::from_str(v).unwrap()); } own_request(&h, &nets) };
        assert!(ask(&[]) && ask(&[("sec-fetch-site", "same-origin"), ("referer", "http://127.0.0.1:4995/c/ab1")]) && ask(&[("sec-fetch-site", "none")]) && ask(&[("origin", "http://127.0.0.1:4995")]));
        for no in [("sec-fetch-site", "cross-site"), ("sec-fetch-site", "same-site"), ("origin", "null"), ("origin", "https://evil.example"), ("referer", "https://evil.example/x"), ("referer", "http://127.0.0.1:4995.evil.example/")] { assert!(!ask(&[no]), "{no:?}"); }
    }

    #[test]
    fn a_route_is_counted_by_its_shape_and_never_by_what_it_names() {
        for (path, want) in [("/api/files", "GET /api/files"), ("/api/canvas/abc12", "GET /api/canvas/{id}"), ("/f/abc12/screens/client.html", "GET /f/… page"),
                             ("/f/abc12/shared/client.css", "GET /f/…"), ("/a/abc12", "GET /a/…"), ("/", "GET /"), ("/client/secret", "GET other"), ("/api/client", "GET other")] {
            assert_eq!(template("GET", path), want);
        }
    }

    /// Serve `/api/health` with `version` for a stand-in holder of `dir`, which gives its lock up when asked to stop.
    fn holder(dir: &Path, version: &'static str) -> u16 {
        let mut lock = Some(match claim(dir, Duration::from_secs(1)).unwrap() { Claim::Mine(f) => f, Claim::Theirs(_) => panic!("taken") });
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::fs::write(dir.join("server.json"), json!({"port": port, "pid": std::process::id()}).to_string()).unwrap();
        std::thread::spawn(move || for s in server.incoming() {
            let Ok(mut s) = s else { continue };
            let mut got = [0u8; 1024];
            let n = std::io::Read::read(&mut s, &mut got).unwrap_or(0);
            if got[..n].starts_with(b"POST /api/quit") { lock.take(); }
            let body = json!({"ok": true, "pid": std::process::id(), "version": version}).to_string();
            let _ = std::io::Write::write_all(&mut s, format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        });
        port
    }

    #[test]
    fn a_state_directory_has_one_server_and_only_a_newer_one_takes_its_place() {
        let at = |name: &str| std::env::temp_dir().join(format!("anyfeedback-claim-{name}-{}", rand::random::<u64>()));
        let same = at("same");
        let port = holder(&same, VERSION);
        assert!(matches!(claim(&same, Duration::from_secs(5)).unwrap(), Claim::Theirs(p) if p == port));
        let old = at("old");
        holder(&old, "0.0.1");
        assert!(matches!(claim(&old, Duration::from_secs(5)).unwrap(), Claim::Mine(_)));
    }
}

#[cfg(test)]
mod lan_tests {
    use super::*;

    /// A phone that opens the link with the key gets in until the deadline, writes under its first name, sends nothing that was held here, is told to wait past its limit, and gets the pages of a site of this computer in a sandbox.
    #[test]
    fn a_phone_gets_in_with_the_key_and_stays_within_its_name_its_limit_and_its_sandbox() {
        let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let there = site.local_addr().unwrap().port();
        std::thread::spawn(move || for s in site.incoming() {
            let Ok(mut s) = s else { continue };
            let _ = std::io::Read::read(&mut s, &mut [0u8; 1024]);
            let _ = std::io::Write::write_all(&mut s, b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi");
        });
        tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
            let store = Store::open(&std::env::temp_dir().join(format!("anyfeedback-lan-{}", rand::random::<u64>())).join("a.db")).unwrap();
            let cid = store.create_canvas("Orders", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
            let lan = Lan { key: "k".repeat(32), port: 4996, until: now() + 100.0, allowed: HashMap::new(), sites: HashSet::from([there]), task: tokio::spawn(async {}) };
            let app = Arc::new(App { store, cuts: std::sync::mpsc::channel().0, port: 4995, events: broadcast::channel(8).0, chat: Notify::new(), presence: Mutex::default(), lan: Mutex::new(Some(lan)), views: Mutex::default(),
                                     watchers: Mutex::default(), kept: Mutex::default(), quit: Notify::new() });
            let ask = |ip: u8, method: &str, path: &str, body: Value| {
                let req = Request::builder().method(method).uri(path).header(header::HOST, "192.168.0.2:4996").header(header::CONTENT_TYPE, "application/json").body(Body::from(body.to_string())).unwrap();
                lan_handle(State(app.clone()), axum::extract::ConnectInfo(SocketAddr::from(([192, 168, 0, ip], 5000))), req)
            };
            assert_eq!(ask(9, "GET", "/api/files", Value::Null).await.status(), 403);
            let r = ask(9, "GET", &format!("/?k={}", "k".repeat(32)), Value::Null).await;
            let cookie = r.headers()[header::SET_COOKIE].to_str().unwrap().to_string();
            let age: u64 = cookie.split("Max-Age=").nth(1).unwrap().split(';').next().unwrap().parse().unwrap();
            assert!(r.status() == 302 && (90..=100).contains(&age), "{cookie}");
            let page = ask(9, "GET", &format!("/lh/{there}/x"), Value::Null).await;
            assert_eq!((page.status().as_u16(), page.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap()), (200, "sandbox allow-scripts"));
            for name in ["Ana", "Rui"] { assert_eq!(ask(9, "POST", &format!("/api/canvas/{cid}/comments"), json!({"text": "x", "author": name})).await.status(), 200); }
            assert!(app.store.get_canvas(&cid).unwrap()["comments"].as_array().unwrap().iter().all(|c| c["author"] == "Ana"));
            let id = app.store.get_canvas(&cid).unwrap()["comments"][0]["id"].as_i64().unwrap();
            app.store.answer(id, "later", "Bia", true).unwrap();
            assert_eq!(ask(9, "POST", &format!("/api/comments/{id}/answer"), json!({"text": "go", "held": false, "lan": false})).await.status(), 200);
            assert_eq!(app.store.comment(id).unwrap()["state"], "held");
            app.post(&format!("/api/comments/{id}/answer"), &json!({"text": "now", "author": "Bia"})).unwrap();
            assert_eq!(app.store.comment(id).unwrap()["state"], "open");
            for _ in 3..LAN_WRITES { ask(9, "POST", "/api/comments/0/resolve", json!({})).await; }
            let r = ask(9, "POST", &format!("/api/canvas/{cid}/comments"), json!({"text": "x"})).await;
            assert!(r.status() == 429 && r.headers().contains_key(header::RETRY_AFTER));
            assert_eq!(ask(9, "GET", "/api/files", Value::Null).await.status(), 200, "reading has a limit of its own");
            assert_eq!(app.store.get_canvas(&cid).unwrap()["comments"].as_array().unwrap().len(), 2);
        });
    }

    /// A phone reads what the pages show and writes what a person says or decides; every other route is refused.
    #[test]
    fn the_local_network_reaches_only_what_a_person_does_on_the_phone() {
        for p in ["/", "/c/ab1", "/a/ab1", "/a/ab1/v/2", "/f/ab1/screens/x.html", "/style.css", "/bridge.js", "/api/files", "/api/files/ab1", "/api/canvas/ab1", "/api/canvas/ab1/events", "/api/canvas/ab1/handover", "/api/shot"] {
            assert!(lan_allows(&Method::GET, p), "GET {p}");
        }
        for p in ["/api/files/ab1/download", "/api/canvas/ab1/files", "/api/canvas/ab1/outline", "/api/inbox", "/api/lan", "/api/usage", "/mcp", "/api/cast", "/api/openapi.json"] {
            assert!(!lan_allows(&Method::GET, p), "GET {p}");
        }
        for p in ["/api/canvas/ab1/comments", "/api/canvas/ab1/release", "/api/canvas/ab1/approve", "/api/canvas/ab1/choose", "/api/comments/7/answer", "/api/comments/7/resolve"] {
            assert!(lan_allows(&Method::POST, p), "POST {p}");
        }
        for p in ["/api/canvas/ab1/artboards", "/api/canvas/ab1/files", "/api/canvas/ab1/adopt", "/api/canvas/ab1/ask", "/api/canvas/ab1/pins", "/api/canvas/ab1/trash", "/api/canvas/ab1/patch", "/api/comments/7/delete", "/api/comments/7/reply",
                  "/api/comments/7/claim", "/api/comments/7/state", "/api/artboards/ab1/delete", "/api/artboards/ab1/state", "/api/files/import", "/api/files/ab1/purge", "/api/folders", "/api/config", "/api/lan", "/api/kept", "/api/shot", "/api/canvas/ab1/comments/x"] {
            assert!(!lan_allows(&Method::POST, p), "POST {p}");
        }
        assert!(!lan_allows(&Method::DELETE, "/api/files/ab1"));
    }

    /// What comes from the network never speaks as the agent, and neither removes shapes nor stands for a release.
    #[test]
    fn a_write_from_the_local_network_is_never_the_agents() {
        for name in ["agent", " Agent "] {
            let mut b = json!({"author": name, "by": "agent", "text": "x", "meta": {"via": "agent", "options": ["a"]}});
            assert!(from_person(&mut b));
            assert_eq!(b, json!({"author": "", "text": "x", "meta": {"options": ["a"]}}));
        }
        let mut b = json!({"author": "Ana", "meta": {"via": "click"}, "anchor": {"kind": "verdict"}});
        assert!(from_person(&mut b) && b["author"] == "Ana" && b["meta"]["via"] == "click");
        for mut b in [json!({"drop": ["s1"]}), json!({"drop": "s1"}), json!({"anchor": {"kind": "release"}}), json!({"anchor": {"kind": "question"}})] { assert!(!from_person(&mut b), "{b}"); }
        assert!(from_person(&mut json!({"shapes": [], "drop": []})));
    }

    /// The ports a phone may reach are the ones the screen it was given names.
    #[tokio::test]
    async fn a_screen_opens_only_the_sites_it_names() {
        let page = r#"<link href="http://localhost:5173/a.css"><img src="//127.0.0.1:8010/i.png"><p>port 3306</p>"#;
        let (r, sites) = localize(send(200, page.as_bytes().to_vec(), "text/html; charset=utf-8", None)).await;
        assert_eq!((r.status().as_u16(), sites), (200, vec![5173, 8010]));
        assert!(localize(send(200, b"http://localhost:9".to_vec(), "image/png", None)).await.1.is_empty());
    }
}

#[cfg(test)]
mod pinch_guard_tests {
    use super::*;

    #[test]
    fn guard_comes_first_inside_head_and_keeps_the_doctype_first() {
        let out = inject("<!DOCTYPE html><html lang=pt><head><title>x</title></head><body>a</body></html>", "ab", 900.0);
        assert!(out.starts_with(&format!("<!DOCTYPE html><html lang=pt><head>{PINCH_GUARD}{OVERSCROLL_AUTO}<title>")));
        assert!(inject("<p>a</p>", "ab", 900.0).starts_with(PINCH_GUARD));
    }

    #[test]
    fn a_page_asks_its_local_stylesheets_for_its_own_viewport_height() {
        let page = r#"<link rel="stylesheet" href="../shared/a.css"><link rel="stylesheet" href="https://example.com/b.css"><link rel="icon" href="i.png"><style>@import url("c.css");p{height:50vh}</style>"#;
        let out = at_height(page, 844.0);
        for part in [r#""../shared/a.css?vh=844""#, r#""https://example.com/b.css""#, r#""i.png""#, r#"url("c.css?vh=844")"#, "height:422px"] { assert!(out.contains(part), "{part}: {out}"); }
        assert!(at_height(page, 900.0).contains(r#""../shared/a.css""#) && at_height(page, 0.0).contains("height:50vh"));
    }

    /// Only the lengths of declarations become pixels, nested rules included; selectors, conditions, names, strings, addresses
    /// and comments with `vh` in them stay.
    #[test]
    fn vh_becomes_pixels_in_declarations_only() {
        for (css, want) in [
            (r".min-h-\[70vh\]{min-height:70vh}", r".min-h-\[70vh\]{min-height:630px}"),
            (r".h-\[calc\(100vh-4rem\)\]{height:calc(100vh - 4rem)}.b{top:-10SVH;margin:.5lvh 1e1dvh}", r".h-\[calc\(100vh-4rem\)\]{height:calc(900px - 4rem)}.b{top:-90px;margin:4.5px 90px}"),
            (r#"[class="h-50vh"],#a-50vh{height:50vh!important}"#, r#"[class="h-50vh"],#a-50vh{height:450px!important}"#),
            ("@media (min-height:50vh){.a{height:50vh;&:hover .x-50vh{top:1vh}bottom:2vh}}", "@media (min-height:50vh){.a{height:450px;&:hover .x-50vh{top:9px}bottom:18px}}"),
            (r#".a{background:url(i-50vh.png) 0 1vh,url("a)50vh.png");content:"50vh;";/* 50vh; */--h-50vh:50vh;height:var(--h-50vh)}"#,
             r#".a{background:url(i-50vh.png) 0 9px,url("a)50vh.png");content:"50vh;";/* 50vh; */--h-50vh:450px;height:var(--h-50vh)}"#),
        ] { assert_eq!(fixed_vh(css, 900.0), want); }
        let page = r#"<p class="min-h-[70vh]" style="height:70vh;background:url(&quot;a50vh.png&quot;)">70vh</p><i style='top:1vh'></i>"#;
        assert_eq!(at_height(page, 900.0), r#"<p class="min-h-[70vh]" style="height:630px;background:url(&quot;a50vh.png&quot;)">70vh</p><i style='top:9px'></i>"#);
    }
}
