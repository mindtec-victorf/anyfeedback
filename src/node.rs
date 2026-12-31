use crate::{Error, Result};
use lol_html::html_content::ContentType;
use lol_html::{ElementContentHandlers, RewriteStrSettings, Selector};
use regex::Regex;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;

pub(crate) static BODY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<body[\s>/]").unwrap());
/// Return `html` with the `<body>` the browser implies written where the browser starts it, and the place and the length of what was added (0 when the page has
/// its own): after the doctype, the comments, `<html>` and everything that goes in the head.
pub(crate) fn bodied(html: &str) -> (Cow<'_, str>, usize, usize) {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(r#"(?is)^(?:\s+|<!--.*?-->|<!doctype[^>]*>|</?(?:html|head|meta|link|base)(?:\s(?:"[^"]*"|'[^']*'|[^'">])*)?/?>"#,
        r"|<title[^>]*>.*?</title\s*>|<style[^>]*>.*?</style\s*>|<script[^>]*>.*?</script\s*>|<noscript[^>]*>.*?</noscript\s*>|<template[^>]*>.*?</template\s*>)*")).unwrap());
    if BODY.is_match(html) { return (Cow::Borrowed(html), 0, 0); }
    let at = HEAD.find(html).map_or(0, |m| m.end());
    (Cow::Owned(format!("{}<body>{}", &html[..at], &html[at..])), at, "<body>".len())
}

static DATA_URI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(data:[^,"'\s)]*,)[^"'\s)]{200,}"#).unwrap());
const ELIDED: &str = "…elided-";

#[derive(Debug, Clone)]
pub enum Op {
    Html(String),
    Text(String),
    Attr(String, Option<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub count: usize,
}

/// Parse `sel` as a selector of the streaming rewriter lol_html, which understands tag, `#id`, `.class`, `[attr]`,
/// `[attr="v"]`, the child (`>`) and descendant combinators, `:nth-child`, `:nth-of-type`, `:first-child`, `:first-of-type`
/// and `:not`. Fail with `Bad` naming the selector when it is empty, malformed or uses anything else (such as `:last-child`,
/// `:nth-last-*`, `+` or `~`).
fn parse(sel: &str) -> Result<Selector> {
    let s = sel.trim();
    if s.is_empty() { return Err(Error::Bad("the selector is empty".into())); }
    s.parse::<Selector>().map_err(|e| Error::Bad(format!("selector {s:?} is not supported: {e}")))
}

/// Run lol_html over `html` (with the `<body>` it implies, see `bodied`, so the `body > …` paths of the pins match
/// as in the browser) and wrap the first element `sel` matches between two unique comment markers, applying `op` to it when
/// given: `Op::Text` sets its content to the text (escaped), `Op::Attr` sets the attribute or, with no value, removes it;
/// `Op::Html` changes nothing here. Return the output, the two markers, the place and the length of the `<body>` added and the number of
/// elements `sel` matches. Fail with `Bad` for an unsupported selector, HTML lol_html cannot parse unambiguously, text on a
/// void element or an invalid attribute name.
fn marked(html: &str, sel: &str, op: Option<&Op>) -> Result<(String, String, String, (usize, usize), usize)> {
    let selector = parse(sel)?;
    let nonce = loop {
        let n = format!("{:016x}", rand::random::<u64>());
        if !html.contains(&n) { break n; }
    };
    let (a, b) = (format!("<!--af{nonce}-->"), format!("<!--/af{nonce}-->"));
    let (input, at, added) = bodied(html);
    let count = Rc::new(RefCell::new(0usize));
    let problem: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let (c, p, ma, mb, op) = (count.clone(), problem.clone(), a.clone(), b.clone(), op.cloned());
    let handlers = ElementContentHandlers::default().element(move |el: &mut lol_html::html_content::Element| {
        *c.borrow_mut() += 1;
        if *c.borrow() > 1 { return Ok(()); }
        el.before(&ma, ContentType::Html);
        match &op {
            Some(Op::Text(t)) if el.can_have_content() => el.set_inner_content(t, ContentType::Text),
            Some(Op::Text(_)) => *p.borrow_mut() = Some(format!("<{}> has no content to set text in", el.tag_name())),
            Some(Op::Attr(k, Some(v))) => if el.set_attribute(k, v).is_err() { *p.borrow_mut() = Some(format!("{k:?} is not a valid attribute name")) },
            Some(Op::Attr(k, None)) => el.remove_attribute(k),
            _ => {}
        }
        let (mb2, tag) = (mb.clone(), el.tag_name());
        match el.end_tag_handlers() {
            Some(h) => h.push(Box::new(move |end: &mut lol_html::html_content::EndTag| {
                if end.name().eq_ignore_ascii_case(&tag) { end.after(&mb2, ContentType::Html); }
                Ok(())
            })),
            None => el.after(&mb, ContentType::Html),
        }
        Ok(())
    });
    let out = lol_html::rewrite_str(&input, RewriteStrSettings {
        element_content_handlers: vec![(Cow::Owned(selector), handlers)],
        ..RewriteStrSettings::new()
    }).map_err(|e| Error::Bad(format!("the page could not be read: {e}")))?;
    if let Some(m) = problem.borrow_mut().take() { return Err(Error::Bad(m)); }
    let n = *count.borrow();
    Ok((out, a, b, (at, added), n))
}

/// Return the selector that picks in the source `html` the element `sel` picks in the browser: `sel` itself when it matches
/// something, else, when it walks through `tbody:nth-of-type(1)` steps, the first variant without some of them that matches
/// (the browser adds the `<tbody>` a table without one in the source implies), else `sel`. Fail with `Bad` for an
/// unsupported selector.
fn resolved(html: &str, sel: &str) -> Result<String> {
    const STEP: &str = " > tbody:nth-of-type(1)";
    if marked(html, sel, None)?.4 > 0 || !sel.contains(STEP) { return Ok(sel.to_string()); }
    let parts: Vec<&str> = sel.split(STEP).collect();
    let k = (parts.len() - 1).min(4);
    for mask in 1..(1u32 << k) {
        let mut s = parts[0].to_string();
        for (i, p) in parts[1..].iter().enumerate() {
            if i >= k || mask & (1 << i) == 0 { s.push_str(STEP); }
            s.push_str(p);
        }
        if marked(html, &s, None)?.4 > 0 { return Ok(s); }
    }
    Ok(sel.to_string())
}

/// Find the first element `sel` matches in `html` and return its byte range (`start` where its start tag begins, `end` just
/// past its end tag, or past the start tag of a void element) and `count`, the number of elements `sel` matches. Fail with
/// `NotFound` when nothing matches, and with `Bad` when the selector is not supported (see `parse`), when the match is the
/// body a page without `<body>` tag only implies, or when the element has no end tag in the source (its end is implied, as
/// for an unclosed `<p>` or `<li>`), whose range is unknown.
pub fn find(html: &str, sel: &str) -> Result<Found> {
    let (out, a, b, (at, added), count) = marked(html, &resolved(html, sel)?, None)?;
    let Some(pa) = out.find(&a) else { return Err(Error::NotFound(format!("no element matches {:?}", sel.trim()))) };
    let pb = out.find(&b).ok_or_else(|| Error::Bad(format!("the element {:?} matches has no end tag in the source; use its parent or a child", sel.trim())))?;
    let pb = pb - a.len();
    if added > 0 && pa == at { return Err(Error::Bad("the page has no <body> tag: pick an element inside it".into())); }
    let back = |p: usize| if added > 0 && p > at { p - added } else { p };
    Ok(Found { start: back(pa), end: back(pb), count })
}

/// Return `html` with every `data:` URI of 200 characters or more cut to its header plus `…elided-<n>-bytes`, so a node read
/// back stays small; `patch` refuses HTML that still carries that marker.
pub fn elide(html: &str) -> String {
    DATA_URI.replace_all(html, |c: &regex::Captures| format!("{}{ELIDED}{}-bytes", &c[1], c[0].len() - c[1].len())).into_owned()
}

/// Return the number of elements of the HTML fragment `frag`.
fn elements(frag: &str) -> usize {
    let n = Rc::new(RefCell::new(0usize));
    let c = n.clone();
    let _ = lol_html::rewrite_str(frag, RewriteStrSettings {
        element_content_handlers: vec![(Cow::Owned("*".parse().unwrap()), ElementContentHandlers::default().element(move |_: &mut lol_html::html_content::Element| { *c.borrow_mut() += 1; Ok(()) }))],
        strict: false,
        ..RewriteStrSettings::new()
    });
    let v = *n.borrow();
    v
}

/// Return whether `html` shows an element `sel` matches: false when it has none, or when the first one or an element around it is hidden or disabled in the page itself
/// (`hidden`, `display:none` in its style, a template or a closed dialog); a style sheet that hides it is not seen. None when
/// `sel` cannot be looked for (see `find`).
pub fn shown(html: &str, sel: &str) -> Option<bool> {
    static OFF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)^<[^>]*?\s(?:hidden(?:[\s=>/])|style\s*=\s*["'][^"']*display\s*:\s*none)"#).unwrap());
    static DISABLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)^<[^>]*?\s(?:disabled(?:[\s=>/])|aria-disabled\s*=\s*["']?true)"#).unwrap());
    let at = match find(html, sel) { Ok(f) => f, Err(Error::NotFound(_)) => return Some(false), Err(_) => return None };
    let around = ["[hidden]", "[style*='display:none']", "[style*='display: none']", "template:not([shadowrootmode])", "dialog:not([open])"];
    if DISABLED.is_match(&html[at.start..at.end]) { return Some(false); }
    let within = !sel.contains(',') && around.iter().any(|a| find(html, &format!("{a} {sel}")).is_ok_and(|f| f.start == at.start));
    Some(!OFF.is_match(&html[at.start..at.end]) && !within)
}

/// Return the outer HTML of the first element `sel` matches in `html`, exactly as its bytes are in the page (with long
/// `data:` URIs elided, see `elide`, when `short` is set), and the number of elements `sel` matches; fails as `find`.
pub fn get(html: &str, sel: &str, short: bool) -> Result<(String, usize)> {
    let f = find(html, sel)?;
    let outer = &html[f.start..f.end];
    Ok((if short { elide(outer) } else { outer.to_string() }, f.count))
}

/// Apply `op` to the first element `sel` matches in `html` and return the new page, the element's outer HTML before and after,
/// and the number of elements `sel` matches. `Op::Html` replaces the whole element, tags included, with its HTML; `Op::Text`
/// replaces its content with the text, escaped; `Op::Attr` sets the attribute, or removes it when the value is None. Every
/// byte outside the element stays as it was. Fails as `find`, and with `Bad` when the new HTML carries an elided `data:` URI
/// (see `elide`), when `Op::Text` targets an element with child elements or a void element, or when an attribute name is
/// invalid.
pub fn patch(html: &str, sel: &str, op: &Op) -> Result<(String, String, String, usize)> {
    let f = find(html, sel)?;
    let old = &html[f.start..f.end];
    let new = match op {
        Op::Html(h) => {
            if h.contains(ELIDED) { return Err(Error::Bad("the HTML still has an elided data: URI; read the node with its full data or keep that attribute out".into())); }
            h.clone()
        }
        Op::Text(_) if elements(old) > 1 => {
            return Err(Error::Bad(format!("{:?} has child elements: set its html, or the text of the child that holds it", sel.trim())));
        }
        _ => {
            let (out, a, b, _, _) = marked(html, &resolved(html, sel)?, Some(op))?;
            let pa = out.find(&a).map(|i| i + a.len()).unwrap_or(0);
            let pb = out[pa..].find(&b).map(|i| i + pa).unwrap_or(pa);
            out[pa..pb].to_string()
        }
    };
    let page = format!("{}{}{}", &html[..f.start], new, &html[f.end..]);
    Ok((page, old.to_string(), new, f.count))
}

/// Return the JSON answer of `get` for the element `sel` picks in `html`: {selector, matches, html}, the HTML with long
/// `data:` URIs elided; fails as `find`.
pub fn node_json(html: &str, sel: &str) -> Result<Value> {
    let (outer, count) = get(html, sel, true)?;
    Ok(json!({"selector": sel.trim(), "matches": count, "html": outer}))
}

/// Return the text a person reads in the HTML fragment `html`, on one line with no control character: that of its elements, or,
/// when they have none, the value, placeholder or alt of the first one that carries it.
pub(crate) fn text_of(html: &str) -> String {
    static OFF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<script\b.*?</script>|<style\b.*?</style>|<template\b.*?</template>|<!--.*?-->|<[^>]*>").unwrap());
    static SAID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\s(?:value|placeholder|alt)\s*=\s*"([^"]+)""#).unwrap());
    let shown = squash(&OFF.replace_all(html, " "));
    let said = if shown.is_empty() { SAID.captures(html).map(|c| squash(&c[1])).unwrap_or_default() } else { shown };
    said.chars().filter(|c| !c.is_control()).collect()
}

pub(crate) const SKIP: [&str; 9] = ["head", "script", "style", "template", "noscript", "svg", "math", "iframe", "object"];
const BLOCK: [&str; 15] = ["header", "nav", "main", "aside", "footer", "section", "article", "form", "dialog", "table", "ul", "ol", "figure", "fieldset", "details"];
const CONTROL: [&str; 6] = ["a", "button", "input", "select", "textarea", "img"];

#[derive(Default)]
pub(crate) struct Node {
    pub tag: String,
    pub sel: String,
    pub attrs: Vec<(String, String)>,
    pub runs: String,
    pub at: usize,
    pub open: usize,
    pub end: usize,
    pub kids: Vec<usize>,
    hint: String,
    text: String,
    skip: bool,
    counts: std::collections::HashMap<String, usize>,
}

/// Return `s` escaped as a CSS identifier the way the browser's `CSS.escape` writes it, so an id selector built here is the
/// same text the canvas pins record.
fn css_ident(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let code = c as u32;
        if c == '\0' { out.push('\u{FFFD}'); }
        else if (1..=0x1f).contains(&code) || code == 0x7f || (i == 0 && c.is_ascii_digit()) || (i == 1 && c.is_ascii_digit() && chars[0] == '-') { out.push_str(&format!("\\{code:x} ")); }
        else if i == 0 && c == '-' && chars.len() == 1 { out.push_str("\\-"); }
        else if code >= 0x80 || c == '-' || c == '_' || c.is_ascii_alphanumeric() { out.push(c); }
        else { out.push('\\'); out.push(c); }
    }
    out
}

/// Return the stable selector of an element with these attributes, as `ownSelector` of anyfeedback-bridge.js builds it:
/// `#<id>` for a non-empty id, else `[data-testid="…"]`, else `[data-rf="…"]`; None when it has none of them.
fn own_selector(attr: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(id) = attr("id").filter(|v| !v.is_empty()) { return Some(format!("#{}", css_ident(&id))); }
    ["data-testid", "data-rf"].iter().find_map(|a| attr(a).map(|v| format!("[{a}=\"{}\"]", v.replace('"', "\\\""))))
}

/// Read `html` into a light tree of its body: one node per element outside head, script, style, template, noscript, svg,
/// math, iframe and object, each with its pin selector (built as `selectorOf` of anyfeedback-bridge.js builds it, with the
/// `tbody:nth-of-type(1)` step the browser adds above a `tr` written straight inside a `table`), a hint
/// (aria-label, role, alt, placeholder or name), its attributes, its own text (`runs` whole, with U+0001 where each child
/// element stands, and `text` its first 200 bytes or so) and the byte range from its start tag to its end tag, or to the end of
/// its start tag (`open`) when it has no end tag in the source. Node 0 is the body, explicit or implied. Fail with `Bad` when lol_html cannot parse the page unambiguously.
pub(crate) fn tree(html: &str) -> Result<Vec<Node>> {
    let st = Rc::new(RefCell::new((vec![Node { tag: "body".into(), sel: "body".into(), ..Node::default() }], Vec::<usize>::new())));
    let (s1, s2) = (st.clone(), st.clone());
    let elements = ElementContentHandlers::default().element(move |el: &mut lol_html::html_content::Element| {
        let tag = el.tag_name();
        if tag == "html" { return Ok(()); }
        let (at, end) = (el.source_location().bytes().start, el.source_location().bytes().end);
        let attrs: Vec<(String, String)> = el.attributes().iter().map(|a| (a.name(), a.value())).collect();
        let idx = {
            let mut g = s1.borrow_mut();
            let (nodes, stack) = &mut *g;
            if tag == "body" {
                nodes[0].at = at;
                nodes[0].attrs = attrs;
                stack.push(0);
                0
            } else {
                let parent = *stack.last().unwrap_or(&0);
                let skip = nodes[parent].skip || SKIP.contains(&tag.as_str());
                let attr = |k: &str| el.get_attribute(k);
                let sel = if nodes[parent].skip { String::new() } else {
                    let n = { let c = nodes[parent].counts.entry(tag.clone()).or_insert(0); *c += 1; *c };
                    let via = if nodes[parent].tag == "table" && tag == "tr" { " > tbody:nth-of-type(1)" } else { "" };
                    own_selector(&attr).unwrap_or_else(|| format!("{}{via} > {tag}:nth-of-type({n})", nodes[parent].sel))
                };
                let hint = ["aria-label", "role", "alt", "placeholder", "name"].iter().find_map(|k| attr(k).filter(|v| !v.trim().is_empty())).unwrap_or_default();
                let idx = nodes.len();
                nodes.push(Node { tag: tag.clone(), sel, hint, attrs, at, open: end, end, skip, ..Node::default() });
                if !nodes[parent].skip {
                    nodes[parent].kids.push(idx);
                    nodes[parent].runs.push('\u{1}');
                }
                if el.can_have_content() && !el.is_self_closing() { stack.push(idx); }
                idx
            }
        };
        let s = s1.clone();
        if let Some(h) = el.end_tag_handlers() {
            h.push(Box::new(move |close: &mut lol_html::html_content::EndTag| {
                let mut g = s.borrow_mut();
                let (nodes, stack) = &mut *g;
                if close.name() == nodes[idx].tag { nodes[idx].end = close.source_location().bytes().end; }
                if let Some(p) = stack.iter().rposition(|&i| i == idx) { stack.truncate(p); }
                Ok(())
            }));
        }
        Ok(())
    });
    let text = lol_html::DocumentContentHandlers::default().text(move |t: &mut lol_html::html_content::TextChunk| {
        let mut g = s2.borrow_mut();
        let (nodes, stack) = &mut *g;
        let top = *stack.last().unwrap_or(&0);
        if !nodes[top].skip {
            nodes[top].runs.push_str(t.as_str());
            if nodes[top].text.len() < 200 { nodes[top].text.push_str(t.as_str()); }
        }
        Ok(())
    });
    lol_html::rewrite_str(html, RewriteStrSettings {
        element_content_handlers: vec![(Cow::Owned("*".parse().unwrap()), elements)],
        document_content_handlers: vec![text],
        ..RewriteStrSettings::new()
    }).map_err(|e| Error::Bad(format!("the page could not be read: {e}")))?;
    let nodes = Rc::try_unwrap(st).map(|c| c.into_inner().0).unwrap_or_default();
    Ok(nodes)
}

/// Return `t` with its whitespace collapsed and HTML entities for quotes, angle brackets, ampersand and no-break space
/// decoded.
pub(crate) fn squash(t: &str) -> String {
    t.replace("&nbsp;", " ").replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">")
        .split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Return the first `n` characters of `t`, with "…" when it was longer.
pub(crate) fn cut(t: &str, n: usize) -> String {
    if t.chars().count() <= n { t.to_string() } else { t.chars().take(n - 1).collect::<String>() + "…" }
}

/// Summarize the page `html` as an outline of its blocks, from the element `under` picks (the whole body when None) down, in
/// at most `budget` bytes. Each line is one block, indented one space per level: its selector (the same text a pin on it
/// records, which `get` and `patch` take), its tag, the aria-label, role, alt, placeholder or name it carries, its first
/// heading or text in quotes, the number of links, buttons, fields and images inside it, and `+N` when N blocks inside it
/// are left out. A block is a landmark (header, nav, main, aside, footer, section, article, form, dialog, table, lists,
/// figure, fieldset, details), a heading, or any other element with two or more children that hold text or controls; an
/// element with a single such child gives way to it. Levels are shown whole from the top while they fit, then the next
/// level in page order until the budget runs out. Return {outline, blocks, shown}. Fails as `find` when `under` picks
/// nothing, and with `Bad` when lol_html cannot parse the page.
pub fn outline(html: &str, under: Option<&str>, budget: usize) -> Result<Value> {
    let (page, open, added) = bodied(html);
    let nodes = tree(&page)?;
    let n = nodes.len();
    let (mut agg, mut head, mut ctl) = (vec![String::new(); n], vec![String::new(); n], vec![0usize; n]);
    for i in (0..n).rev() {
        let nd = &nodes[i];
        if nd.skip { continue; }
        let mut t = squash(&nd.text);
        ctl[i] = CONTROL.contains(&nd.tag.as_str()) as usize;
        let heading = nd.tag.len() == 2 && nd.tag.starts_with('h') && nd.tag.as_bytes()[1].is_ascii_digit();
        for &k in &nd.kids {
            ctl[i] += ctl[k];
            if t.len() < 120 && !agg[k].is_empty() { if !t.is_empty() { t.push(' '); } t.push_str(&agg[k]); }
            if head[i].is_empty() && !heading { head[i] = head[k].clone(); }
        }
        agg[i] = cut(&t, 120);
        if heading { head[i] = cut(&agg[i], 50); }
    }
    let filled = |k: usize| !nodes[k].skip && (!agg[k].is_empty() || ctl[k] > 0);
    let mut listed = vec![false; n];
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in (0..n).rev() {
        let nd = &nodes[i];
        if nd.skip { continue; }
        for &k in &nd.kids { if listed[k] { kids[i].push(k); } else { let more = kids[k].clone(); kids[i].extend(more); } }
        let heading = nd.tag.len() == 2 && nd.tag.starts_with('h') && nd.tag.as_bytes()[1].is_ascii_digit();
        listed[i] = filled(i) && (BLOCK.contains(&nd.tag.as_str()) || heading || nd.kids.iter().filter(|&&k| filled(k)).count() >= 2);
    }
    let root = match under {
        None => 0,
        Some(sel) => {
            let f = find(html, sel)?;
            let at = if f.start >= open { f.start + added } else { f.start };
            nodes.iter().position(|x| x.at == at && !x.skip).unwrap_or(0)
        }
    };
    let line = |i: usize, depth: usize| -> String {
        let nd = &nodes[i];
        let mut s = format!("{}{} {}", " ".repeat(depth), nd.sel, nd.tag);
        if !nd.hint.is_empty() { s += &format!("[{}]", cut(&squash(&nd.hint), 30)); }
        let label = if head[i].is_empty() { cut(&agg[i], 40) } else { head[i].clone() };
        if !label.is_empty() { s += &format!(" \"{label}\""); }
        if ctl[i] > 1 { s += &format!(" {}c", ctl[i]); }
        s
    };
    let mut shown = vec![false; n];
    shown[root] = true;
    let mut used = line(root, 0).len() + 1;
    let mut level = kids[root].clone();
    let mut depth = 1;
    'fill: while !level.is_empty() {
        for &i in &level {
            let len = line(i, depth).len() + 4;
            if used + len > budget { break 'fill; }
            used += len;
            shown[i] = true;
        }
        level = level.iter().flat_map(|&i| kids[i].clone()).collect();
        depth += 1;
    }
    let mut out = String::new();
    let mut stack = vec![(root, 0usize)];
    while let Some((i, d)) = stack.pop() {
        let hidden = kids[i].iter().filter(|&&k| !shown[k]).count();
        out += &line(i, d);
        if hidden > 0 { out += &format!(" +{hidden}"); }
        out.push('\n');
        for &k in kids[i].iter().rev() { if shown[k] { stack.push((k, d + 1)); } }
    }
    let total = { let mut c = 0; let mut q = vec![root]; while let Some(i) = q.pop() { c += 1; q.extend(kids[i].iter().copied()); } c };
    Ok(json!({"outline": out, "blocks": total, "shown": shown.iter().filter(|&&s| s).count()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<!doctype html><html><head><title>t</title></head><body>\n<div id=\"root\"><header><a href=\"/\">Home</a></header>\n<main><section><h2>Orders</h2><p>None yet</p></section><section><h2>Address</h2><p>Rua A, 1</p><button>Edit</button></section></main></div>\n</body></html>";

    #[test]
    fn get_returns_the_exact_bytes_of_the_element_a_pin_path_picks() {
        let (h, n) = get(PAGE, "#root > main:nth-of-type(1) > section:nth-of-type(2) > p:nth-of-type(1)", false).unwrap();
        assert_eq!((h.as_str(), n), ("<p>Rua A, 1</p>", 1));
        let (h, _) = get(PAGE, "body > div:nth-of-type(1) > main:nth-of-type(1) > section:nth-of-type(2)", false).unwrap();
        assert!(h.starts_with("<section><h2>Address</h2>") && h.ends_with("</section>"));
    }

    #[test]
    fn patch_changes_only_the_element_and_keeps_every_other_byte() {
        let sel = "#root > main:nth-of-type(1) > section:nth-of-type(2)";
        let (page, old, new, _) = patch(PAGE, sel, &Op::Attr("class".into(), Some("card".into()))).unwrap();
        assert_eq!(page.replacen(&new, &old, 1), PAGE);
        assert!(new.starts_with("<section class=\"card\">"));
        let (page, _, _, _) = patch(PAGE, "#root > main:nth-of-type(1) > section:nth-of-type(2) > p:nth-of-type(1)", &Op::Text("Rua <B>, 2".into())).unwrap();
        assert_eq!(page, PAGE.replace("<p>Rua A, 1</p>", "<p>Rua &lt;B&gt;, 2</p>"));
        let (page, _, _, _) = patch(PAGE, "#root > main:nth-of-type(1) > section:nth-of-type(1)", &Op::Html("<aside>x</aside>".into())).unwrap();
        assert_eq!(page, PAGE.replace("<section><h2>Orders</h2><p>None yet</p></section>", "<aside>x</aside>"));
    }

    #[test]
    fn patch_refuses_text_on_a_container_and_elided_data() {
        let e = patch(PAGE, "#root > main:nth-of-type(1) > section:nth-of-type(1)", &Op::Text("x".into())).unwrap_err();
        assert!(e.to_string().contains("child elements"));
        let img = format!("<body><img src=\"data:image/png;base64,{}\"></body>", "A".repeat(300));
        let (short, _) = get(&img, "img", true).unwrap();
        assert!(short.contains("…elided-300-bytes") && short.len() < 80);
        assert!(patch(&img, "img", &Op::Html(short)).is_err());
    }

    #[test]
    fn find_reports_missing_unsupported_and_implied_ends() {
        assert!(matches!(find(PAGE, "#nope"), Err(Error::NotFound(_))));
        assert!(matches!(find(PAGE, "li:last-child"), Err(Error::Bad(_))));
        assert!(matches!(find("<body><ul><li>a<li>b</ul></body>", "ul > li:nth-of-type(1)"), Err(Error::Bad(_))));
        assert_eq!(find(PAGE, "section").unwrap().count, 2);
    }

    #[test]
    fn a_page_without_body_tag_still_answers_body_paths() {
        let frag = "<div><p>a</p><p>b</p></div>";
        assert_eq!(get(frag, "body > div:nth-of-type(1) > p:nth-of-type(2)", false).unwrap().0, "<p>b</p>");
        let (page, _, _, _) = patch(frag, "body > div:nth-of-type(1) > p:nth-of-type(2)", &Op::Text("c".into())).unwrap();
        assert_eq!(page, "<div><p>a</p><p>c</p></div>");
        for head in ["<!doctype html><html lang=\"pt\"><head><title>x > y</title><style>p{color:red}</style></head>\n", "<!DOCTYPE html>\n<!-- a --><title>x</title><meta content=\"a>b\"><link rel=x>\n", "<html>", "<style>a{}</style>", "<head></head>"] {
            let html = format!("{head}{frag}{}", if head.contains("<html") { "</html>" } else { "" });
            assert_eq!(get(&html, "body > div:nth-of-type(1) > p:nth-of-type(2)", false).unwrap().0, "<p>b</p>", "{head}");
            assert_eq!(patch(&html, "body > div:nth-of-type(1) > p:nth-of-type(2)", &Op::Text("c".into())).unwrap().0, html.replace("<p>b</p>", "<p>c</p>"));
            assert!(find(&html, "body").is_err());
            assert!(outline(&html, None, 4000).unwrap()["outline"].as_str().unwrap().contains("body > div"), "{head}");
        }
    }

    #[test]
    fn a_table_without_tbody_in_the_source_answers_the_browser_path() {
        let t = "<body><table><tr><td>a</td><td><table><tbody><tr><td>b</td></tr></tbody></table></td></tr></table></body>";
        let sel = "body > table:nth-of-type(1) > tbody:nth-of-type(1) > tr:nth-of-type(1) > td:nth-of-type(2) > table:nth-of-type(1) > tbody:nth-of-type(1) > tr:nth-of-type(1) > td:nth-of-type(1)";
        assert_eq!(get(t, sel, false).unwrap().0, "<td>b</td>");
        assert_eq!(patch(t, sel, &Op::Text("c".into())).unwrap().0, t.replace(">b<", ">c<"));
    }

    #[test]
    fn twenty_real_pins_pick_in_lol_html_the_element_chromium_picked() {
        let fx: Value = serde_json::from_str(include_str!("testdata/pins20.json")).unwrap();
        let pins = fx["pins"].as_array().unwrap();
        assert_eq!(pins.len(), 20);
        for p in pins {
            let page = fx["pages"][p["page"].as_u64().unwrap() as usize].as_str().unwrap();
            let sel = p["selector"].as_str().unwrap();
            let (h, _) = get(page, sel, false).unwrap_or_else(|e| panic!("{sel}: {e}"));
            let k = Regex::new(r#"^<([a-zA-Z0-9-]+)[^>]*?data-k="(\d+)""#).unwrap().captures(&h).map(|c| (c[1].to_lowercase(), c[2].to_string()));
            assert_eq!(k, Some((p["tag"].as_str().unwrap().to_string(), p["k"].as_str().unwrap().to_string())), "{sel}");
        }
    }

    #[test]
    fn outline_lists_blocks_with_pin_selectors_within_the_budget() {
        let page = "<body><div id=\"root\"><header><nav aria-label=\"Main\"><a href=\"/\">Home</a><a href=\"/b\">Blog</a></nav></header>\
            <main><section><h2>Orders</h2><p>None yet</p></section><section><h2>Address</h2><table><tr><td>Rua A</td><td><button>Edit</button></td></tr></table></section></main></div></body>";
        let o = outline(page, None, 2048).unwrap();
        let text = o["outline"].as_str().unwrap();
        for want in ["#root > header:nth-of-type(1) > nav:nth-of-type(1) nav[Main]", "#root > main:nth-of-type(1) > section:nth-of-type(2) section \"Address\"",
                     " #root > main:nth-of-type(1) > section:nth-of-type(2) > h2:nth-of-type(1) h2 \"Address\"",
                     "#root > main:nth-of-type(1) > section:nth-of-type(2) > table:nth-of-type(1) > tbody:nth-of-type(1) > tr:nth-of-type(1)"] {
            assert!(text.contains(want), "{want} in\n{text}");
        }
        let line_sel = Regex::new(r#"^\s*(.+?) [a-z][a-z0-9]*(\[[^\]]*\])?( "| \d+c| \+\d|$)"#).unwrap();
        for line in text.lines() {
            let sel = &line_sel.captures(line).unwrap_or_else(|| panic!("{line}"))[1];
            assert!(find(page, sel).is_ok(), "{sel}");
        }
        let small = outline(page, None, 200).unwrap();
        assert!(small["outline"].as_str().unwrap().len() <= 260 && small["outline"].as_str().unwrap().contains(" +"));
        let inner = outline(page, Some("#root > main:nth-of-type(1) > section:nth-of-type(1)"), 2048).unwrap();
        assert!(inner["outline"].as_str().unwrap().starts_with("#root > main:nth-of-type(1) > section:nth-of-type(1) section \"Orders\""));
    }
}
