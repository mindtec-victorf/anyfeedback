use super::*;

/// Return whether artboard `a` (as `get_canvas` gives it) is approved in the version it shows: approved, in development, delivered, or chosen by a person.
fn approved(a: &Value) -> bool {
    match a["state"].as_str() {
        Some("approved" | "developing" | "delivered") => true,
        Some("chosen") => a["approval"]["changed"] == false,
        _ => false,
    }
}

/// Return the id and version of every artboard of `canvas` (as `get_canvas` gives it), as {id: rev}.
fn revs(canvas: &Value) -> Value {
    Value::Object(canvas["artboards"].as_array().into_iter().flatten().filter_map(|a| Some((a["id"].as_str()?.to_string(), a["rev"].clone()))).collect())
}

/// Return where the person stands on the page `canvas` (as `get_canvas` gives it), last opened with the versions `seen` ({id: rev}, null when
/// never recorded), as {state, approved, of, last, changed, requests, request, asked_at, fresh, cover}. The versions of one screen count as one
/// artboard, approved when one of them is; archived, rejected and generating ones and the copies a verify made do not count. `state` is
/// "approved" when all of them are, "commented" while the agent has requests of the person, else "to_see". `last` is the latest approval as {by, at, words},
/// `changed` the first artboard out of development that changed after its approval as {label, by, from, to}, `requests` how many comments wait for the agent, `request` the latest and
/// `asked_at` its time, `fresh` whether an artboard changed or came in since the person opened the page, and `cover` the first artboard as {src, rev, width, height}.
pub(super) fn stand(canvas: &Value, seen: &Value) -> Value {
    let arts: Vec<&Value> = canvas["artboards"].as_array().into_iter().flatten()
        .filter(|a| !["archived", "rejected", "generating"].contains(&a["state"].as_str().unwrap_or("")) && !a["label"].as_str().unwrap_or("").ends_with(" · Delivered")).collect();
    let mut kin: Vec<(&Value, bool)> = Vec::new();
    for a in &arts {
        let of = if a["group"].is_null() { &a["id"] } else { &a["group"] };
        match kin.iter_mut().find(|k| k.0 == of) { Some(k) => k.1 |= approved(a), None => kin.push((of, approved(a))) }
    }
    let ok = kin.iter().filter(|k| k.1).count();
    let waiting: Vec<&Value> = canvas["comments"].as_array().into_iter().flatten()
        .filter(|c| c["author"] != "agent" && c["meta"]["via"] != "agent" && !matches!(c["anchor"]["kind"].as_str(), Some("verdict" | "release")) && matches!(c["state"].as_str(), Some("open" | "claimed" | "doing"))).collect();
    let last = arts.iter().filter(|a| approved(a)).map(|a| &a["approval"]).filter(|p| p["at"].is_number())
        .max_by(|a, b| a["at"].as_f64().partial_cmp(&b["at"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
    let number = |r: &Value| if canvas["flow"] == true || r == 0 { Value::Null } else { r.clone() };
    json!({
        "state": if !kin.is_empty() && ok == kin.len() { "approved" } else if !waiting.is_empty() { "commented" } else { "to_see" },
        "approved": ok, "of": kin.len(), "last": last.map(|p| json!({"by": p["by"], "at": p["at"], "words": p["words"]})),
        "changed": arts.iter().find(|a| a["approval"]["changed"] == true && a["state"] != "developing")
            .map(|a| json!({"label": a["label"], "by": a["approval"]["by"], "from": number(&a["approval"]["rev"]), "to": number(&a["rev"])})),
        "requests": waiting.len(), "request": waiting.last().map(|c| crate::node::cut(c["text"].as_str().unwrap_or(""), 200)), "asked_at": waiting.last().map(|c| c["created_at"].clone()),
        "fresh": seen.is_object() && revs(canvas) != *seen,
        "cover": arts.first().map(|a| json!({"src": a["src"], "rev": a["rev"], "width": a["width"], "height": a["height"]})),
    })
}

impl Store {
    /// Return the pages of every file of folder `folder_id` out of the trash and the archive, in review order: the one kept by `set_review_order`, then the
    /// pages it does not name, by file, oldest first, in the order each file shows them. Each is {id, title, file_id, file_title, agent} with
    /// where the person stands on it (see `stand`). Fail with `NotFound` for an unknown folder.
    pub fn review_folder(&self, folder_id: &str) -> Result<Value> {
        self.one("SELECT id FROM folders WHERE id=?", params![folder_id], folder_id)?;
        let mut pages: Vec<(String, String, String)> = Vec::new();
        for f in self.all("SELECT id, title FROM files WHERE folder_id=? AND deleted_at IS NULL AND archived_at IS NULL ORDER BY created_at", params![folder_id])? {
            for id in self.ordered(&s(&f, "id"))? { pages.push((id, s(&f, "id"), s(&f, "title"))); }
        }
        let order: Vec<String> = self.kept(&format!("review:{folder_id}"))?.as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        pages.sort_by_key(|p| order.iter().position(|id| *id == p.0).unwrap_or(usize::MAX));
        pages.into_iter().map(|(id, file, title)| {
            let c = self.get_canvas(&id)?;
            let mut out = stand(&c, &self.kept(&format!("visit:{id}"))?);
            for (k, v) in [("id", json!(id)), ("title", c["title"].clone()), ("file_id", json!(file)), ("file_title", json!(title)), ("agent", c["agent"].clone())] { out[k] = v; }
            Ok(out)
        }).collect::<Result<Vec<_>>>().map(Value::Array)
    }

    /// Keep `pages` (canvas ids) as the review order of folder `folder_id` and return {id, pages}; fail with `NotFound` for an unknown folder.
    pub fn set_review_order(&self, folder_id: &str, pages: &[String]) -> Result<Value> {
        self.one("SELECT id FROM folders WHERE id=?", params![folder_id], folder_id)?;
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("review:{folder_id}"), json!(pages).to_string()])?;
        Ok(json!({"id": folder_id, "pages": pages}))
    }

    /// Keep that the person opened canvas `canvas_id` now, with the versions its artboards show, and return {id}; fail with `NotFound` for an unknown canvas.
    pub fn visit(&self, canvas_id: &str) -> Result<Value> {
        let seen = revs(&self.get_canvas(canvas_id)?);
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("visit:{canvas_id}"), seen.to_string()])?;
        Ok(json!({"id": canvas_id}))
    }

    /// Return the JSON kept in meta under `key`, or null.
    fn kept(&self, key: &str) -> Result<Value> {
        Ok(self.all("SELECT v FROM meta WHERE k=?", params![key])?.first().and_then(|r| serde_json::from_str(&s(r, "v")).ok()).unwrap_or(Value::Null))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_its_pages_in_order_with_where_the_person_stands() {
        let st = Store::open(&std::env::temp_dir().join(format!("anyfeedback-review-{}", rand::random::<u64>())).join("a.db")).unwrap();
        let folder = st.create_folder("Entreposto").unwrap()["id"].as_str().unwrap().to_string();
        let c = st.create_canvas("Orders", "chat", "", "", true).unwrap();
        let (one, file) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        let two = st.create_canvas("Stock", "chat", "", &file, false).unwrap()["id"].as_str().unwrap().to_string();
        st.move_file(&file, &folder).unwrap();
        let put = |cid: &str, id: Option<&str>, html: &str| st.publish(cid, "List", Some(html), id, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let (a, b) = (put(&one, None, "1"), put(&two, None, "1"));
        st.add_comment(&one, Some(&a), &json!({"kind": "verdict", "verdict": "approved"}), "x", "Ana", false, &json!({})).unwrap();
        st.add_comment(&two, Some(&b), &json!({"selector": "p"}), "bigger", "Ana", false, &json!({})).unwrap();
        st.visit(&one).unwrap();
        let states = || st.review_folder(&folder).unwrap().as_array().unwrap().iter().map(|p| (p["title"].as_str().unwrap().to_string(), p["state"].as_str().unwrap().to_string(), p["fresh"] == true)).collect::<Vec<_>>();
        assert_eq!(states(), [("Orders".into(), "approved".into(), false), ("Stock".into(), "commented".into(), false)]);
        put(&one, Some(&a), "2");
        st.set_review_order(&folder, &[two.clone(), one.clone()]).unwrap();
        assert_eq!(states(), [("Stock".into(), "commented".into(), false), ("Orders".into(), "to_see".into(), true)]);
        assert_eq!(st.review_folder(&folder).unwrap()[1]["changed"], json!({"label": "List", "by": "Ana", "from": 1, "to": 2}));
    }

    #[test]
    fn a_chosen_artboard_that_changed_is_to_see_again() {
        let of = |changed: bool| review(&json!({"comments": [], "artboards": [{"id": "a", "label": "List", "group": null, "state": "chosen", "approval": {"changed": changed}}]}));
        assert_eq!((of(false)["approved"].as_array().unwrap().len(), of(false)["to_see"].as_array().unwrap().len()), (1, 0));
        assert_eq!((of(true)["approved"].as_array().unwrap().len(), of(true)["to_see"].as_array().unwrap().len()), (0, 1));
    }
}
