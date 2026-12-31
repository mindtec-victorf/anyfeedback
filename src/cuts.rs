use crate::{node, Result};
use serde_json::{json, Value};
use std::path::Path;

const READ: &str = include_str!("cuts.js");
const SHOWN: usize = 5;

/// Return the texts the page `url` shows cut (see `cutTexts` in cuts.js) in a window 1440 px wide and, when the page adapts to a
/// narrow one, 390 px wide; an artboard less than 768 px wide, `width`, is read at 390 px only. The answer is null when nothing
/// is cut, else {ports, found: [{width, selector, text}], five at most, more: how many were left out}, `ports` telling, at the size of the artboard, `width` by `height`, where the arrows that leave from
/// each of the elements `leave` start (see `ports` in cuts.js). `home` holds the profile of
/// the browser, which is the one kept for pictures. Fail as `crate::shot::evaluate` does.
pub fn measure(home: &Path, url: &str, width: i64, height: i64, leave: &[String]) -> Result<Value> {
    let sizes: &[(u32, u32)] = if width < 768 { &[(390, 844)] } else { &[(1440, 900), (390, 844)] };
    let mut open = sizes.to_vec();
    if !leave.is_empty() { open.push((width.max(100) as u32, height.max(100) as u32)); }
    let mut pages = crate::shot::evaluate_at(home, url, &open, &format!("{}.then(() => {{ {READ}\n return {{ ...cutTexts(), ports: ports({}) }}; }})", crate::shot::settle(), json!(leave)))?;
    let ports = if leave.is_empty() { json!({}) } else { pages.pop().map_or(Value::Null, |mut p| p["ports"].take()) };
    let mut found = Vec::new();
    for ((w, _), p) in sizes.iter().zip(&pages) {
        if sizes.len() > 1 && *w == 390 && p["responsive"] != true { continue; }
        for f in p["found"].as_array().into_iter().flatten() {
            let clean: String = f["text"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
            found.push(json!({"width": w, "selector": f["selector"], "text": node::cut(&clean, 60)}));
        }
    }
    let more = found.len().saturating_sub(SHOWN);
    found.truncate(SHOWN);
    Ok(json!({"found": found, "more": more, "ports": ports}))
}

/// Return the cut texts of `item` ({found, more}, see `measure`) on one line, the selectors and texts quoted and escaped as in JSON
/// because the page wrote them.
pub fn said(item: &Value) -> String {
    let list: Vec<String> = item["found"].as_array().into_iter().flatten()
        .map(|f| format!("{}px at={} {}", f["width"], json!(node::cut(f["selector"].as_str().unwrap_or(""), 200)), f["text"])).collect();
    let more = item["more"].as_u64().filter(|n| *n > 0).map(|n| format!("; and {n} more")).unwrap_or_default();
    list.join("; ") + &more
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that sends Chrome into a layout loop only when it gets narrow (see calm.js) is read at both widths.
    #[test]
    fn a_page_that_loops_when_it_gets_narrow_is_read() {
        if crate::shot::browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-cuts-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&home).unwrap();
        let f = home.join("p.html");
        std::fs::write(&f, "<meta name=viewport content='width=device-width'><style>svg{filter:blur(1px)}h1{white-space:nowrap}@media(max-width:600px){.row{overflow-x:auto}h1{width:90px;overflow:hidden}}</style><div class=row><button><svg><svg><rect width=8 height=6 opacity=.5 /><rect y=12 width=8 height=6 /></svg></svg></button><p style='width:900px'>text</p></div><h1 id=t>A long title</h1>").unwrap();
        for _ in 0..4 {
            let got = measure(&home, &format!("file:///{}", f.display().to_string().replace('\\', "/")), 1440, 900, &[]).unwrap();
            assert_eq!(got["found"], json!([{"width": 390, "selector": "#t", "text": "A long title"}]));
        }
    }

    /// Cut text is found at the width where it is cut, and text that scrolls, is wholly hidden or fits is not.
    #[test]
    fn only_text_shown_in_part_counts() {
        if crate::shot::browser().is_none() { return; }
        let home = std::env::temp_dir().join(format!("anyfeedback-cuts-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&home).unwrap();
        let page = |css: &str, body: &str| {
            let f = home.join("p.html");
            std::fs::write(&f, format!("<meta name=viewport content='width=device-width'><style>body{{font:16px/1 Arial}}{css}</style><body>{body}")).unwrap();
            measure(&home, &format!("file:///{}", f.display().to_string().replace('\\', "/")), 1440, 900, &[]).unwrap()
        };
        let long = "a long title that does not fit its box at all";
        let one = "white-space:nowrap;width:120px;";
        assert_eq!(page("", &format!("<h1 id=t style='{one}overflow:hidden;text-overflow:ellipsis'>{long}</h1>"))["found"], json!([{"width": 1440, "selector": "#t", "text": long}]));
        assert_eq!(page("", &format!("<p style='height:20px;width:120px;overflow:hidden'>{long}</p>"))["found"][0]["selector"], "body > p:nth-of-type(1)");
        for fine in [format!("<div style='{one}overflow:auto'><p>{long}</p></div>"), "<h1 style='overflow:hidden'>Fits gjpq</h1>".into(),
                     format!("<span style='position:absolute;width:1px;height:1px;overflow:hidden'>{long}</span>"), format!("<div style='height:0;overflow:hidden'>{long}</div>"), format!("<p style='{one}'>{long}</p>")] {
            assert_eq!(page("", &fine)["found"], json!([]), "{fine}");
        }
        let narrow = page("@media (max-width:600px){#t{white-space:nowrap;overflow:hidden;width:90px}}", &format!("<h1 id=t>{long}</h1>"));
        assert_eq!(narrow["found"][0]["width"], 390);
        assert_eq!(narrow["found"].as_array().unwrap().len(), 1);
        std::fs::write(home.join("p.html"), "<body style='margin:0'><button id=wide style='display:none'>Send</button><button disabled style='position:absolute;left:10px;top:20px;width:80px;height:40px'>Send</button>\
            <x-a><template shadowrootmode=open><button class=in style='position:absolute;left:0;top:100px;width:50px;height:20px'>Pay</button></template></x-a>").unwrap();
        let url = format!("file:///{}", home.join("p.html").display().to_string().replace('\\', "/"));
        let got = measure(&home, &url, 390, 844, &["text=send".into(), ".in".into(), "#gone".into(), "#wide".into()]).unwrap()["ports"].take();
        assert_eq!(got["text=send"], json!({"x": 90, "y": 40, "off": true, "hidden": false}));
        assert_eq!((&got[".in"]["x"], &got["#gone"], &got["#wide"]["hidden"]), (&json!(50), &Value::Null, &json!(true)));
        let _ = std::fs::remove_dir_all(&home);
    }
}
