use crate::node::{cut, elide, squash, tree, Node, BODY, SKIP};
use crate::Result;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::LazyLock;

pub const MAX_SNIPPET: usize = 2000;
const MAX_PAIRS: usize = 4_000_000;
const GROUPS: [&str; 6] = ["@media", "@supports", "@layer", "@container", "@scope", "@starting-style"];
static SHEET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<style\b([^>]*)>(.*?)</style\s*>|<link\b((?:[^>"']|"[^"]*"|'[^']*')*)>"#).unwrap());
static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)([a-z][a-z0-9:_-]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?"#).unwrap());
static HTML_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<html\b((?:[^>"']|"[^"]*"|'[^']*')*)>"#).unwrap());

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub file: Option<String>,
    pub media: String,
    pub css: String,
}

#[derive(Debug, Default)]
pub struct Page {
    pub html: String,
    pub sheets: Vec<Sheet>,
    pub parts: Vec<(Range<usize>, String)>,
}

/// Return the attributes written in `text`, the inside of a start tag, by lowercase name; one without a value is "".
fn attrs(text: &str) -> BTreeMap<String, String> {
    ATTR.captures_iter(text).map(|c| (c[1].to_lowercase(), c.get(2).or(c.get(3)).or(c.get(4)).map_or(String::new(), |m| m.as_str().to_string()))).collect()
}

/// Return the href of a `<link>` with the attribute text `text` when it is a stylesheet, else None.
fn linked(text: &str) -> Option<String> {
    let mut a = attrs(text);
    let sheet = a.get("rel").is_some_and(|r| r.split_whitespace().any(|r| r.eq_ignore_ascii_case("stylesheet")));
    a.remove("href").filter(|h| sheet && !h.is_empty())
}

/// Return the stylesheets of `html` in page order: each `<style>` (its `file` None), and each `<link rel=stylesheet>` whose href
/// `load` turns into (path, CSS); a link `load` gives None for is left out. `media` is the condition the tag sets, empty for
/// all.
pub fn sheets(html: &str, load: &dyn Fn(&str) -> Option<(String, String)>) -> Vec<Sheet> {
    let media = |a: &str| attrs(a).remove("media").filter(|m| !m.eq_ignore_ascii_case("all")).unwrap_or_default();
    SHEET.captures_iter(html).filter_map(|c| match c.get(2) {
        Some(css) => Some(Sheet { file: None, media: media(&c[1]), css: css.as_str().to_string() }),
        None => linked(&c[3]).and_then(|href| load(&href)).map(|(file, css)| Sheet { file: Some(file), media: media(&c[3]), css }),
    }).collect()
}

/// Return `html` with the href of each `<link rel=stylesheet>` replaced by what `to` gives for it; a link `to` gives None for
/// stays as it is.
pub fn relink(html: &str, to: &dyn Fn(&str) -> Option<String>) -> String {
    SHEET.replace_all(html, |c: &regex::Captures| {
        match c.get(3).and_then(|a| linked(a.as_str())).and_then(|href| to(&href).map(|new| (href, new))) {
            Some((href, new)) => c[0].replacen(&href, &new, 1),
            None => c[0].to_string(),
        }
    }).into_owned()
}

type Rule = (String, String, String, Option<String>);

/// Append to `out` the rules of the stylesheet text `css`, in order, as (condition, selector, declarations, `file`): the
/// condition is `ctx` followed by the at-rules of GROUPS around the rule. Any other at-rule is one rule, a statement such as
/// `@import` having no declarations. Comments are dropped and whitespace is collapsed.
fn rules(css: &str, ctx: &str, file: &Option<String>, out: &mut Vec<Rule>) {
    let b = css.as_bytes();
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (mut i, mut head, mut body, mut depth, mut paren) = (0, String::new(), String::new(), 0usize, 0usize);
    let close = |head: &mut String, body: &mut String, out: &mut Vec<Rule>| {
        let name = flat(head);
        if GROUPS.iter().any(|a| name.to_ascii_lowercase().starts_with(a)) {
            rules(body, &if ctx.is_empty() { name } else { format!("{ctx} {name}") }, file, out);
        } else {
            out.push((ctx.to_string(), name, flat(body).trim_end_matches([';', ' ']).to_string(), file.clone()));
        }
        head.clear();
        body.clear();
    };
    while i < b.len() {
        let from = i;
        i += css[i..].chars().next().map_or(1, char::len_utf8);
        match b[from] {
            b'/' if b.get(i) == Some(&b'*') => { i = css[i + 1..].find("*/").map_or(b.len(), |n| i + n + 3); continue; }
            b'\\' => i += css[i..].chars().next().map_or(0, char::len_utf8),
            q @ (b'"' | b'\'') => {
                while i < b.len() && b[i] != q { i += if b[i] == b'\\' { 2 } else { 1 }; }
                i = (i + 1).min(b.len());
                while !css.is_char_boundary(i) { i += 1; }
            }
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'{' if paren == 0 => { depth += 1; if depth == 1 { continue; } }
            b'}' if paren == 0 => {
                depth = depth.saturating_sub(1);
                if depth == 0 { close(&mut head, &mut body, out); continue; }
            }
            b';' if paren == 0 && depth == 0 => {
                out.push((ctx.to_string(), flat(&head), String::new(), file.clone()));
                head.clear();
                continue;
            }
            _ => {}
        }
        if depth == 0 { head.push_str(&css[from..i]); } else { body.push_str(&css[from..i]); }
    }
    if depth > 0 { close(&mut head, &mut body, out); }
}

type Numbered = ((String, String, usize), String, Option<String>);

/// Return the rules of every stylesheet of `list` in order (see `rules`) as ((condition, selector, occurrence), declarations,
/// file), the occurrence counting from 1 the rules with the same condition and selector.
fn numbered(list: &[Sheet]) -> Vec<Numbered> {
    let mut out = Vec::new();
    for s in list {
        let ctx = if s.media.is_empty() { String::new() } else { format!("@media {}", s.media) };
        rules(&crate::images::named(&s.css), &ctx, &s.file, &mut out);
    }
    let mut seen: BTreeMap<(String, String), usize> = BTreeMap::new();
    out.into_iter().map(|(ctx, sel, body, file)| {
        let n = seen.entry((ctx.clone(), sel.clone())).or_insert(0);
        *n += 1;
        ((ctx, sel, *n), body, file)
    }).collect()
}

/// Return `t` with long `data:` URIs elided and cut to MAX_SNIPPET characters.
fn snippet(t: &str) -> String {
    cut(&elide(t), MAX_SNIPPET)
}

/// Return the pairs (index in `a`, index in `b`) of a longest common subsequence of the two lists under `eq`, both indexes
/// rising; past MAX_PAIRS comparisons, each item of `b` in turn takes the next item of `a` equal to it instead.
fn common(a: &[usize], b: &[usize], eq: &dyn Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    let lead = a.iter().zip(b).take_while(|(x, y)| eq(**x, **y)).count();
    let tail = a[lead..].iter().rev().zip(b[lead..].iter().rev()).take_while(|(x, y)| eq(**x, **y)).count();
    let (ma, mb) = (&a[lead..a.len() - tail], &b[lead..b.len() - tail]);
    let mut out: Vec<(usize, usize)> = (0..lead).map(|i| (i, i)).collect();
    let (n, m) = (ma.len(), mb.len());
    if n * m > MAX_PAIRS {
        let mut at = 0;
        for (j, y) in mb.iter().enumerate() {
            if let Some(i) = (at..n).find(|&i| eq(ma[i], *y)) { out.push((lead + i, lead + j)); at = i + 1; }
        }
    } else {
        let w = m + 1;
        let same: Vec<bool> = ma.iter().flat_map(|x| mb.iter().map(move |y| (*x, *y))).map(|(x, y)| eq(x, y)).collect();
        let mut len = vec![0u32; (n + 1) * w];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                len[i * w + j] = if same[i * m + j] { len[(i + 1) * w + j + 1] + 1 } else { len[(i + 1) * w + j].max(len[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if same[i * m + j] { out.push((lead + i, lead + j)); i += 1; j += 1; }
            else if len[(i + 1) * w + j] >= len[i * w + j + 1] { i += 1; } else { j += 1; }
        }
    }
    out.extend((0..tail).map(|k| (a.len() - tail + k, b.len() - tail + k)));
    out
}

struct Side<'a> {
    page: &'a Page,
    html: String,
    pad: usize,
    nodes: Vec<Node>,
    sigs: Vec<u64>,
}

impl<'a> Side<'a> {
    /// Read `page` into its tree with, for each element, a signature equal for two elements that have the same tag, attributes,
    /// text and content.
    fn new(page: &'a Page) -> Result<Side<'a>> {
        let wrap = if BODY.is_match(&page.html) { "" } else { "<body>" };
        let html = format!("{wrap}{}", page.html);
        let mut nodes = tree(&html)?;
        for n in nodes.iter_mut().filter(|n| n.tag == "head") { n.sel = "head".into(); }
        let mut s = Side { page, html, pad: wrap.len(), sigs: vec![0; nodes.len()], nodes };
        for i in (0..s.nodes.len()).rev() {
            let mut h = DefaultHasher::new();
            (&s.nodes[i].tag, s.attrs(i), s.own(i), s.raw(i)).hash(&mut h);
            for k in s.kids(i) { s.sigs[k].hash(&mut h); }
            s.sigs[i] = h.finish();
        }
        Ok(s)
    }

    /// Return the children of element `i` that are compared: all but `<style>` and `<link>`, whose rules are compared apart.
    fn kids(&self, i: usize) -> Vec<usize> {
        self.nodes[i].kids.iter().copied().filter(|&k| !["style", "link"].contains(&self.nodes[k].tag.as_str())).collect()
    }

    /// Return the attributes of element `i` by name, the classes sorted, the inline style with its whitespace collapsed and every
    /// image or font named by its content (see `crate::images::named`).
    fn attrs(&self, i: usize) -> BTreeMap<String, String> {
        self.nodes[i].attrs.iter().map(|(k, v)| (k.clone(), match k.as_str() {
            "class" => v.split_whitespace().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(" "),
            "style" => crate::images::named(v).split(';').map(|d| d.split_once(':').map_or(squash(d), |(p, v)| format!("{}: {}", p.trim(), squash(v))))
                .filter(|d| !d.is_empty()).collect::<Vec<_>>().join("; "),
            _ => crate::images::named(v),
        })).collect()
    }

    /// Return the text directly inside element `i` with whitespace collapsed, cut where each child element stands.
    fn own(&self, i: usize) -> Vec<String> {
        self.nodes[i].runs.split('\u{1}').map(squash).collect()
    }

    /// Return the source inside element `i` with whitespace collapsed and without its stylesheets when its content is read as a
    /// whole (see SKIP), "" for any other element.
    fn raw(&self, i: usize) -> String {
        if !SKIP.contains(&self.nodes[i].tag.as_str()) { return String::new(); }
        let inside = &self.html[self.nodes[i].open..self.nodes[i].end.max(self.nodes[i].open)];
        let inside = inside.rfind("</").map_or("", |p| &inside[..p]);
        squash(&crate::images::named(&SHEET.replace_all(inside, |c: &regex::Captures| {
            if c.get(2).is_some() || linked(&c[3]).is_some() { String::new() } else { c[0].to_string() }
        }))).replace("> <", "><")
    }

    /// Return the HTML of element `i`, tags included, or only its start tag when it has no end tag.
    fn outer(&self, i: usize) -> &str {
        &self.html[self.nodes[i].at..self.nodes[i].end.max(self.nodes[i].at)]
    }

    /// Return whether element `i` has a selector of its own (an id, data-testid or data-rf) instead of a path.
    fn named(&self, i: usize) -> bool {
        self.nodes[i].attrs.iter().any(|(k, v)| (k == "id" && !v.is_empty()) || k == "data-testid" || k == "data-rf")
    }

    /// Return the item {change, selector, tag, part (when element `i` is placed from a part), …`more`} for element `i`.
    fn item(&self, i: usize, change: &str, more: Value) -> Value {
        let n = &self.nodes[i];
        let mut it = json!({"change": change, "selector": n.sel, "tag": n.tag});
        if let Some((_, f)) = self.page.parts.iter().find(|(r, _)| n.at >= self.pad && r.contains(&(n.at - self.pad))) { it["part"] = json!(f); }
        for (k, v) in more.as_object().into_iter().flatten() { it[k] = v.clone(); }
        it
    }
}

/// Append to `out` what turns element `x` of `a` into element `y` of `b`: its own attributes and text first, then its children in
/// page order. Children are paired in order when they are equal, then by tag and own selector, then by tag alone; one left
/// without a pair is removed or added as a whole.
fn walk(a: &Side, b: &Side, x: usize, y: usize, out: &mut Vec<Value>) {
    if a.sigs[x] == b.sigs[y] { return; }
    let mut push = |change: &str, mut more: Value| {
        if a.nodes[x].sel != b.nodes[y].sel { more["base_selector"] = json!(a.nodes[x].sel); }
        out.push(b.item(y, change, more));
    };
    let (pa, pb) = (a.attrs(x), b.attrs(y));
    for k in pa.keys().chain(pb.keys()).collect::<BTreeSet<_>>() {
        let (from, to) = (pa.get(k), pb.get(k));
        if from == to { continue; }
        let mut more = json!({"from": from.map(|v| snippet(v)), "to": to.map(|v| snippet(v))});
        let change = match k.as_str() { "class" => "class", "style" => "style", _ => { more["name"] = json!(k); "attribute" } };
        push(change, more);
    }
    let whole = |t: &[String], sep: &str| t.iter().filter(|r| !r.is_empty()).cloned().collect::<Vec<_>>().join(sep);
    let (ta, tb) = (a.own(x), b.own(y));
    if ta != tb && (ta.len() == tb.len() || whole(&ta, " ") != whole(&tb, " ")) {
        push("text", json!({"from": snippet(&whole(&ta, " … ")), "to": snippet(&whole(&tb, " … "))}));
    }
    let (ra, rb) = (a.raw(x), b.raw(y));
    if ra != rb { push("content", json!({"from": snippet(&ra), "to": snippet(&rb)})); }
    let tag = |i: usize, j: usize| a.nodes[i].tag == b.nodes[j].tag;
    align(a, b, (x, y), &a.kids(x), &b.kids(y), &[
        &|i, j| a.sigs[i] == b.sigs[j],
        &|i, j| tag(i, j) && a.named(i) == b.named(j) && (!a.named(i) || a.nodes[i].sel == b.nodes[j].sel),
        &|i, j| tag(i, j) && !(a.named(i) && b.named(j)),
    ], out);
}

type Test<'t> = &'t dyn Fn(usize, usize) -> bool;

/// Pair the children `ka` of element `at.0` of `a` with the children `kb` of element `at.1` of `b` by the first test of `tests`,
/// what lies between two pairs by the tests after it, and append to `out` the changes of each pair (see `walk`), with
/// "removed" and "added" for the children no test pairs.
fn align(a: &Side, b: &Side, at: (usize, usize), ka: &[usize], kb: &[usize], tests: &[Test], out: &mut Vec<Value>) {
    let Some((test, rest)) = tests.split_first() else {
        out.extend(ka.iter().map(|&k| a.item(k, "removed", json!({"parent": b.nodes[at.1].sel, "html": snippet(a.outer(k))}))));
        out.extend(kb.iter().map(|&k| b.item(k, "added", json!({"parent": a.nodes[at.0].sel, "html": snippet(b.outer(k))}))));
        return;
    };
    let (mut i, mut j) = (0, 0);
    for (p, q) in common(ka, kb, *test).into_iter().chain(std::iter::once((ka.len(), kb.len()))) {
        if i < p || j < q { align(a, b, at, &ka[i..p], &kb[j..q], rest, out); }
        if p < ka.len() { walk(a, b, ka[p], kb[q], out); }
        (i, j) = (p + 1, q + 1);
    }
}

/// Return the list of what changed from the page `base` to the page `now`, the same for the same two pages and in the same
/// order: the attributes of `<html>`, then the elements in page order, then the stylesheet rules. Each item is one of:
/// - {change: "text", "class", "style", "attribute" (with its `name`) or "content" (an svg, script, iframe or other element read
///   as a whole), selector, tag, from, to}, `from` or `to` null for an attribute one side does not have;
/// - {change: "added", selector, tag, parent, html}, `parent` being the selector of its parent in `base`;
/// - {change: "removed", selector, tag, parent, html}, `selector` picking it in `base` and `parent` its parent in `now`;
/// - {change: "css", selector (of the rule), media (the conditions around it, when any), file (its stylesheet, absent for a
///   `<style>` of the screen), from, to}, `from` null for a new rule and `to` null for a removed one;
/// - {change: "css_order", selector: "html"} when the same rules come in another order.
///
/// `selector` is the one `crate::node::outline` prints, for the element in `now`; `base_selector` is added when it differs in
/// `base`, and `part` when the element comes from a part. An element moved elsewhere is one removed and one added. HTML,
/// texts and rules are cut to MAX_SNIPPET characters. Whitespace, comments, the order of attributes and classes, and whether an
/// image or font is inline or a file of shared/assets/ do not count as changes. Fail with `Bad` when a page cannot be parsed.
pub fn between(base: &Page, now: &Page) -> Result<Vec<Value>> {
    let (a, b) = (Side::new(base)?, Side::new(now)?);
    let mut out = Vec::new();
    let root = |p: &Page| HTML_TAG.captures(&p.html).map(|c| attrs(&c[1])).unwrap_or_default();
    let (ra, rb) = (root(base), root(now));
    for k in ra.keys().chain(rb.keys()).collect::<BTreeSet<_>>() {
        if ra.get(k) == rb.get(k) { continue; }
        let mut it = json!({"change": "attribute", "selector": "html", "tag": "html", "from": ra.get(k), "to": rb.get(k)});
        if k == "class" || k == "style" { it["change"] = json!(k); } else { it["name"] = json!(k); }
        out.push(it);
    }
    walk(&a, &b, 0, 0, &mut out);
    let (sa, sb) = (numbered(&base.sheets), numbered(&now.sheets));
    let old: BTreeMap<_, _> = sa.iter().map(|(k, v, _)| (k, v)).collect();
    let new: BTreeSet<_> = sb.iter().map(|(k, _, _)| k).collect();
    let before = out.len();
    let mut rule = |k: &(String, String, usize), file: &Option<String>, from: Option<&String>, to: Option<&String>| {
        let mut it = json!({"change": "css", "selector": k.1, "from": from.map(|v| snippet(v)), "to": to.map(|v| snippet(v))});
        if !k.0.is_empty() { it["media"] = json!(k.0); }
        if let Some(f) = file { it["file"] = json!(f); }
        out.push(it);
    };
    for (k, v, f) in &sb {
        let was = old.get(k).copied();
        if was != Some(v) { rule(k, f, was, Some(v)); }
    }
    for (k, v, _) in sa.iter().filter(|r| !new.contains(&r.0)) { rule(k, &None, Some(v), None); }
    if out.len() == before && sa.iter().zip(&sb).any(|(x, y)| x.0 != y.0) { out.push(json!({"change": "css_order", "selector": "html"})); }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(html: &str) -> Page {
        Page { html: html.into(), sheets: sheets(html, &|_| None), parts: Vec::new() }
    }

    #[test]
    fn an_edited_screen_gives_the_expected_list_in_the_same_order_twice() {
        let fx: Value = serde_json::from_str(include_str!("testdata/changes.json")).unwrap();
        let (base, now) = (page(fx["base"].as_str().unwrap()), page(fx["edited"].as_str().unwrap()));
        let first = between(&base, &now).unwrap();
        let text = |v: &[Value]| serde_json::to_string_pretty(v).unwrap();
        assert_eq!(text(&first), text(fx["expected"].as_array().unwrap()));
        assert_eq!(text(&between(&base, &now).unwrap()), text(&first));
        for it in first.iter().filter(|i| !["css", "removed"].contains(&i["change"].as_str().unwrap()) && i["selector"] != "html") {
            assert!(crate::node::find(&now.html, it["selector"].as_str().unwrap()).is_ok(), "{it}");
        }
    }

    #[test]
    fn the_list_is_empty_when_nothing_changed() {
        let fx: Value = serde_json::from_str(include_str!("testdata/changes.json")).unwrap();
        let base = fx["base"].as_str().unwrap();
        assert_eq!(between(&page(base), &page(base)).unwrap(), Vec::<Value>::new());
        let spaced = base.replace("><", ">\n  <").replace("class=\"btn main\"", "class=\"main  btn\"").replace("{", " {\n").replace("</main>", "<!-- note --></main>");
        assert_eq!(between(&page(base), &page(&spaced)).unwrap(), Vec::<Value>::new());
    }

    #[test]
    fn css_rules_are_told_apart_by_selector_and_condition() {
        let read = |css: &str| { let mut v = Vec::new(); rules(css, "", &None, &mut v); v.into_iter().map(|r| format!("{}|{}|{}", r.0, r.1, r.2)).collect::<Vec<_>>() };
        assert_eq!(read("@import url(a;b.css);/* {x} */a{b:url(data:x;y,{z})}@media (min-width:1px){@supports (d:e){.é{content:\"}\\\"\"}}}@font-face{f:g;}i{j:k"),
                   ["|@import url(a;b.css)|", "|a|b:url(data:x;y,{z})", "@media (min-width:1px) @supports (d:e)|.é|content:\"}\\\"\"", "|@font-face|f:g", "|i|j:k"]);
    }

    #[test]
    fn an_svg_reports_its_attributes_and_its_drawing_apart() {
        let svg = |c: &str, d: &str| page(&format!("<svg class=\"{c}\"><path d=\"{d}\"/></svg>"));
        let kinds = |a: &Page, b: &Page| between(a, b).unwrap().iter().map(|i| i["change"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(kinds(&svg("a b", "M0"), &svg("a c", "M1")), ["class", "content"]);
        assert_eq!(kinds(&svg("a b", "M0"), &svg("b a", "M0")), Vec::<String>::new());
    }

    #[test]
    fn swapping_two_rules_or_moving_text_around_a_child_is_not_an_empty_list() {
        let c = between(&page("<style>a{x:1}b{x:2}</style>"), &page("<style>b{x:2}a{x:1}</style>")).unwrap();
        assert_eq!(c, [json!({"change": "css_order", "selector": "html"})]);
        let c = between(&page("<p>a <b>x</b></p>"), &page("<p><b>x</b> a</p>")).unwrap();
        assert_eq!((c.len(), c[0]["change"].as_str()), (1, Some("text")));
    }
}
