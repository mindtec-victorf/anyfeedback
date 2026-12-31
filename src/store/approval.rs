use super::*;

pub(super) struct Said<'a> {
    pub at: Option<f64>,
    pub by: &'a str,
    pub words: &'a str,
    pub comment: Option<i64>,
}

/// Keep in `db` that the person approved version `rev` of artboard `id` of canvas `canvas_id`, with who gave it, when, in which words and in
/// which comment as `said` tells (null when none is known), in place of any earlier approval of it. A `rev` of 0 stands for a version that is no longer known, so the artboard counts as changed.
pub(super) fn stamp(db: &Connection, canvas_id: &str, id: &str, rev: i64, said: &Said) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO approvals VALUES (?,?,?,?,?,?,?)", params![canvas_id, id, rev, said.at, said.by, said.words, said.comment])?;
    Ok(())
}

/// Keep in `db` that artboard `id` of canvas `canvas_id` has no approval, as a row with the version -1.
pub(super) fn unstamp(db: &Connection, canvas_id: &str, id: &str) -> Result<()> {
    stamp(db, canvas_id, id, -1, &Said { at: None, by: "", words: "", comment: None })
}

/// Return the version of artboard `a` (as `get_canvas` gives it) that was on show at `at`: for a published artboard the last one
/// published until then, 0 when it is no longer kept; for a version of a flow, whose earlier pages are not kept, the one of now.
fn version_at(a: &Value, at: f64) -> i64 {
    let now = a["rev"].as_i64().unwrap_or(0);
    let Some(old) = a["versions"].as_array() else { return now };
    if a["updated_at"].as_f64().is_none_or(|t| t <= at) { return now; }
    old.iter().rev().find(|v| v["at"].as_f64().is_some_and(|t| t <= at)).and_then(|v| v["rev"].as_i64()).unwrap_or(0)
}

/// Return the comment of `comments` that last approved artboard `id` of canvas `canvas_id`, by a verdict on it or by a release that names it.
fn approved_by<'a>(comments: &'a [Value], canvas_id: &str, id: &str) -> Option<&'a Value> {
    comments.iter().rev().find(|c| match c["anchor"]["kind"].as_str() {
        Some("verdict") => c["artboard_id"] == id && c["anchor"]["verdict"] == "approved",
        Some("release") => named(&c["anchor"]["pages"]).iter().any(|(cid, a)| cid == canvas_id && a == id)
            || c["anchor"]["artboards"].as_array().is_some_and(|l| l.iter().any(|a| a == id)),
        _ => false,
    })
}

/// Return the words of the person in comment `c`: its text, or "" for a verdict or a release, whose text the button wrote.
fn words_of(c: &Value) -> &str {
    if matches!(c["anchor"]["kind"].as_str(), Some("verdict" | "release")) { "" } else { c["text"].as_str().unwrap_or("") }
}

impl Store {
    /// Give each artboard of `arts`, all of canvas `canvas_id` with the comments `comments`, its `approval`: {rev, at, by, words, comment,
    /// changed}, the version the person approved, when, who, their words ("" when a button gave it), the comment that holds it and
    /// whether the artboard shows another version now. An artboard with none has no `approval`. An approved artboard that changed
    /// is "active" again until the person approves it, and a chosen one stays chosen. An approved or chosen artboard with no
    /// approval kept gets the one its comments tell (see `approved_by`), on the version on show then. When no comment tells, an approved or a chosen one gets it on the version of now
    /// the first time a canvas made before approvals were kept is read (its meta has no `dated:<canvas>` yet); after that an approved one without any is "active", since a flow.json that says so approves nothing, and a chosen one has none.
    /// An approval that came in an .anyc file (see `restore_approvals`) is history: the artboard has it as `imported_approval`, shaped as `approval`, and no `approval`. A comment that came in one never tells an approval later,
    /// whatever state the artboard gets: meta keeps the last one of the canvas as `imported:<canvas>`.
    /// One in development keeps its state and the approval of the version it was given to, `changed` telling that it shows another one; a delivered one, which shows what was built, never counts as changed.
    pub(super) fn with_approvals(&self, canvas_id: &str, arts: &mut [Value], comments: &[Value]) -> Result<()> {
        let mut kept: HashMap<String, Map<String, Value>> = self.all("SELECT artboard_id, rev, at, author, words, comment_id, (canvas_id, artboard_id) IN (SELECT canvas_id, artboard_id FROM imported) imported FROM approvals WHERE canvas_id=?", params![canvas_id])?
            .into_iter().map(|r| (s(&r, "artboard_id"), r)).collect();
        let mut old: Vec<(String, i64, Said)> = Vec::new();
        let marks = self.all("SELECT k, v FROM meta WHERE k IN ('dated:'||?1, 'imported:'||?1)", params![canvas_id])?;
        let undated = !arts.is_empty() && !marks.iter().any(|m| s(m, "k").starts_with("dated:"));
        let past = marks.iter().find(|m| s(m, "k").starts_with("imported:")).and_then(|m| s(m, "v").parse::<i64>().ok()).unwrap_or(0);
        for a in arts.iter_mut() {
            let (id, state) = (a["id"].as_str().unwrap_or("").to_string(), a["state"].as_str().unwrap_or("").to_string());
            let decided = a.as_object_mut().and_then(|o| o.remove("decided")).is_none_or(|d| d == true);
            let c = approved_by(comments, canvas_id, &id).filter(|c| c["id"].as_i64().is_some_and(|n| n > past));
            if !kept.contains_key(&id) && (state == "approved" || state == "chosen" && decided) && (undated || c.is_some()) {
                let at = c.and_then(|c| c["created_at"].as_f64());
                let rev = at.map_or(a["rev"].as_i64().unwrap_or(0), |t| version_at(a, t));
                let said = Said { at, by: c.and_then(|c| c["author"].as_str()).unwrap_or(""), words: "", comment: c.and_then(|c| c["id"].as_i64()) };
                kept.insert(id.clone(), json!({"rev": rev, "at": said.at, "author": said.by, "words": "", "comment_id": said.comment, "imported": 0}).as_object().cloned().unwrap_or_default());
                old.push((id.clone(), rev, said));
            }
            let Some(r) = kept.remove(&id).filter(|r| r["rev"].as_i64() != Some(-1)) else {
                if state == "approved" { a["state"] = json!("active"); }
                continue;
            };
            if r["imported"] == 1 {
                if state == "approved" { a["state"] = json!("active"); }
                a["imported_approval"] = json!({"rev": r["rev"], "at": r["at"], "by": r["author"], "words": r["words"], "comment": r["comment_id"], "changed": r["rev"].as_i64() != a["rev"].as_i64()});
                continue;
            }
            let changed = match state.as_str() {
                "approved" | "chosen" | "active" | "developing" => r["rev"].as_i64() != a["rev"].as_i64(),
                "delivered" => false,
                _ => continue,
            };
            if state == "active" && !changed { continue; }
            if changed && state == "approved" { a["state"] = json!("active"); }
            a["approval"] = json!({"rev": r["rev"], "at": r["at"], "by": r["author"], "words": r["words"], "comment": r["comment_id"], "changed": changed});
        }
        if undated || !old.is_empty() {
            let mut db = self.db()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for (id, rev, said) in &old {
                tx.execute("INSERT OR IGNORE INTO approvals VALUES (?,?,?,?,?,?,?)", params![canvas_id, id, rev, said.at, said.by, said.words, said.comment])?;
            }
            tx.execute("INSERT OR IGNORE INTO meta VALUES ('dated:'||?, '1')", params![canvas_id])?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Return the version artboard `id` of canvas `canvas_id` shows now, or `NotFound` when the canvas has no such artboard.
    pub(super) fn rev_now(&self, canvas_id: &str, id: &str) -> Result<i64> {
        let rev = match self.flow_dir(canvas_id)? {
            Some(d) => self.flow_of(canvas_id, &d).0.and_then(|f| f.data["screens"].as_array()?.iter().find(|a| a["id"] == id)?["rev"].as_i64()),
            None => self.all("SELECT rev FROM artboards WHERE id=? AND canvas_id=?", params![id, canvas_id])?.first().and_then(|r| r["rev"].as_i64()),
        };
        rev.ok_or_else(|| Error::NotFound(id.into()))
    }

    /// Return the ids of the artboards of canvas `canvas_id` whose approval stands on the version they show now.
    pub(super) fn standing(&self, canvas_id: &str) -> Result<HashSet<String>> {
        Ok(self.get_canvas(canvas_id)?["artboards"].as_array().into_iter().flatten().filter(|a| a["approval"]["changed"] == false)
            .filter_map(|a| a["id"].as_str().map(String::from)).collect())
    }

    /// Put the approvals of canvas `canvas_id` on the versions its artboards have after its pages moved: those of `standing` on the
    /// version of now, with the verify made against them, the others on 0, so they still count as changed.
    pub(super) fn restamp(&self, canvas_id: &str, standing: &HashSet<String>) -> Result<()> {
        for r in self.all("SELECT artboard_id, rev FROM approvals WHERE canvas_id=? AND rev>=0", params![canvas_id])? {
            let id = s(&r, "artboard_id");
            let rev = if standing.contains(&id) { self.rev_now(canvas_id, &id).unwrap_or(0) } else { 0 };
            self.write("UPDATE approvals SET rev=? WHERE canvas_id=? AND artboard_id=?", params![rev, canvas_id, id])?;
            if rev > 0 {
                self.write("UPDATE meta SET v=json_set(v, '$.approved_version', ?) WHERE k=? AND json_valid(v) AND json_extract(v, '$.approved_version')=?",
                           params![rev, format!("verify:{}", self.ref_of(canvas_id, &id)?), r["rev"].as_i64()])?;
            }
        }
        Ok(())
    }

    /// Make the comment or reply `comment_id` of a person the approval of exactly the artboards `arts` of its canvas `canvas_id`, each with the version
    /// it covers or None for the one on show when the comment was written, and return {comment, canvas_id, approved: [{id, label, rev,
    /// changed}], undone: [id]}. Each becomes approved with the person, time and words of that comment; one chosen, in development or
    /// delivered keeps its state. The artboards the comment covered before and `arts` leaves out go back to active, and with `person` = (name, text)
    /// each of them gets a verdict comment by that name, `{label}` in the text being the artboard's, so the agent hears of it. An empty `arts` undoes the whole
    /// approval, and repeating a call changes nothing. Fail with `Bad` for a comment of the agent, naming the one of the person to give instead (see `not_a_person`), a verdict that is not an approval,
    /// an artboard still generating or, without a version, one the person decided on after that comment, and with `NotFound` for an
    /// unknown canvas, artboard or comment of that canvas, changing nothing.
    pub fn approve_by(&self, canvas_id: &str, comment_id: i64, arts: &[(String, Option<i64>)], person: Option<(&str, &str)>) -> Result<Value> {
        let c = self.comment(comment_id)?;
        if c["canvas_id"] != canvas_id { return Err(Error::NotFound(comment_id.to_string())); }
        if c["author"] == "agent" || c["meta"]["via"] == "agent" {
            let top = match c["parent_id"].as_i64() { Some(p) => self.comment(p)?, None => c };
            return Err(Error::Bad(not_a_person(comment_id, &top, &self.thread(top["id"].as_i64().unwrap_or(comment_id))?)));
        }
        if c["anchor"]["kind"] == "verdict" && c["anchor"]["verdict"] != "approved" { return Err(Error::Bad(format!("comment {comment_id} does not approve"))); }
        let at = c["created_at"].as_f64().unwrap_or(0.0);
        let canvas = self.get_canvas(canvas_id)?;
        let all = canvas["artboards"].as_array().cloned().unwrap_or_default();
        let flow = self.flow_dir(canvas_id)?.map(PathBuf::from);
        let label = |id: &str| all.iter().find(|a| a["id"] == id).and_then(|a| a["label"].as_str()).unwrap_or(id).to_string();
        let mut list = Vec::new();
        for (id, rev) in arts {
            let a = all.iter().find(|a| a["id"] == id.as_str()).ok_or_else(|| Error::NotFound(id.clone()))?;
            if a["state"] == "generating" { return Err(Error::Bad(format!("artboard {id} is still being made"))); }
            let mine = a["approval"]["comment"] == comment_id;
            let later = canvas["comments"].as_array().into_iter().flatten()
                .any(|v| v["anchor"]["kind"] == "verdict" && v["artboard_id"] == id.as_str() && v["id"].as_i64() > Some(comment_id));
            if rev.is_none() && !mine && later { return Err(Error::Bad(format!("the person decided on {:?} after comment {comment_id}: their last decision stands", label(id)))); }
            let rev = rev.or_else(|| a["approval"]["rev"].as_i64().filter(|_| mine)).unwrap_or_else(|| self.shown_at(flow.as_deref(), a, at));
            list.push((a, rev));
        }
        let gone: Vec<String> = self.all("SELECT artboard_id FROM approvals WHERE canvas_id=? AND comment_id=? AND rev>=0", params![canvas_id, comment_id])?
            .iter().map(|r| s(r, "artboard_id")).filter(|id| !arts.iter().any(|(a, _)| a == id) && all.iter().any(|a| a["id"] == id.as_str())).collect();
        let approve: Vec<String> = list.iter().filter(|(a, _)| !["chosen", "developing", "delivered"].contains(&a["state"].as_str().unwrap_or("")))
            .filter_map(|(a, _)| a["id"].as_str().map(String::from)).collect();
        if let Some(d) = &flow {
            if !approve.is_empty() { flow::approve(d, &approve)?; }
            for id in &gone { flow::set_state(d, id, "active")?; }
        }
        let key = |id: &str| if flow.is_some() { format!("approved:{canvas_id}/{id}") } else { format!("approved:{id}") };
        let said = Said { at: Some(at), by: c["author"].as_str().unwrap_or(""), words: words_of(&c), comment: Some(comment_id) };
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (a, rev) in &list {
            let id = a["id"].as_str().unwrap_or("");
            stamp(&tx, canvas_id, id, *rev, &said)?;
            if a["state"] == "rejected" { resume_requests(&tx, canvas_id, id)?; }
            if a["state"] == "developing" || a["state"] == "delivered" { tx.execute("INSERT OR REPLACE INTO meta VALUES (?, 'approved')", params![key(id)])?; }
        }
        for id in &approve { tx.execute("UPDATE artboards SET state='approved' WHERE id=? AND canvas_id=?", params![id, canvas_id])?; }
        for id in &gone {
            unstamp(&tx, canvas_id, id)?;
            tx.execute("UPDATE artboards SET state='active' WHERE id=? AND canvas_id=?", params![id, canvas_id])?;
            tx.execute("DELETE FROM meta WHERE k=?", params![key(id)])?;
            if let Some((by, text)) = person {
                insert_comment(&tx, canvas_id, Some(id), &json!({"kind": "verdict", "verdict": "active", "selector": "body"}), &text.replace("{label}", &label(id)), by, false, &json!({"via": "verdict"}), None)?;
            }
        }
        tx.commit()?;
        Ok(json!({"comment": comment_id, "canvas_id": canvas_id, "undone": gone,
                  "approved": list.iter().map(|(a, rev)| json!({"id": a["id"], "label": a["label"], "rev": rev, "changed": a["rev"].as_i64() != Some(*rev)})).collect::<Vec<_>>()}))
    }

    /// Return the version of artboard `a` on show at `at` (see `version_at`); for a version of the flow at `dir` whose page was
    /// written after that, 0, since the page the person saw is not kept.
    fn shown_at(&self, dir: Option<&Path>, a: &Value, at: f64) -> i64 {
        let page = dir.zip(a["path"].as_str()).and_then(|(d, p)| shelf::stat(&d.join(p)));
        if page.is_some_and(|p| p.ns as f64 / 1e9 > at) { 0 } else { version_at(a, at) }
    }

    /// Return the approvals of the canvases `ids`, for an .anyc file, as {canvas id: {artboard id: {rev, stands, at, by, words, comment}}},
    /// `stands` telling whether the artboard still shows the approved version, one that came in another file included; canvases with none are left out.
    pub(super) fn approvals_of(&self, ids: &[String]) -> Result<Map<String, Value>> {
        let mut out = Map::new();
        for cid in ids {
            let list: Map<String, Value> = self.get_canvas(cid)?["artboards"].as_array().into_iter().flatten().filter_map(|a| {
                let mut p = [&a["approval"], &a["imported_approval"]].into_iter().find(|p| p.is_object())?.clone();
                p["stands"] = json!(p["rev"].as_i64() == a["rev"].as_i64());
                Some((a["id"].as_str()?.to_string(), p))
            }).collect();
            if !list.is_empty() { out.insert(cid.clone(), Value::Object(list)); }
        }
        Ok(out)
    }

    /// Write the approvals `list` read from an .anyc file (shaped as `approvals_of` returns them) onto the imported canvases (old to new ids in
    /// `cmap`), artboards (`amap`; the ones of a flow keep their ids) and comments (`mmap`). One that stood goes on the version the
    /// imported artboard shows; ids the file does not hold are skipped. Every approval of these canvases, one their comments tell included, is kept as imported:
    /// it is on show as history and lets nothing be delivered until a person approves here.
    pub(super) fn restore_approvals(&self, list: &Map<String, Value>, cmap: &HashMap<String, String>, amap: &HashMap<String, String>, mmap: &HashMap<i64, i64>) -> Result<()> {
        for (old, arts) in list {
            let Some(cid) = cmap.get(old) else { continue };
            for (a, p) in arts.as_object().into_iter().flatten() {
                let id = amap.get(a).unwrap_or(a);
                let Ok(now) = self.rev_now(cid, id) else { continue };
                let rev = if p["stands"] == true { now } else { p["rev"].as_i64().filter(|r| *r >= 0 && *r != now).unwrap_or(0) };
                let said = Said { at: p["at"].as_f64(), by: p["by"].as_str().unwrap_or(""), words: p["words"].as_str().unwrap_or(""), comment: p["comment"].as_i64().and_then(|n| mmap.get(&n).copied()) };
                stamp(&self.db()?, cid, id, rev, &said)?;
            }
        }
        for cid in cmap.values() {
            self.get_canvas(cid)?;
            self.write("INSERT OR IGNORE INTO imported SELECT canvas_id, artboard_id FROM approvals WHERE canvas_id=?", params![cid])?;
            self.write("INSERT OR REPLACE INTO meta SELECT 'imported:'||?1, CAST(COALESCE(MAX(id), 0) AS TEXT) FROM comments WHERE canvas_id=?1", params![cid])?;
        }
        Ok(())
    }
}

/// Return why comment `id` of the agent approves nothing, with the id to give instead: the last reply of the person in `thread` (see `Store::thread`),
/// or else the comment `top` the thread hangs from when the person wrote it, or that the person has written nothing there yet.
fn not_a_person(id: i64, top: &Value, thread: &Value) -> String {
    let theirs = |v: &&Value| v["author"] != "agent" && v["meta"]["via"] != "agent";
    let said = thread.as_array().into_iter().flatten().rev().find(theirs).or(Some(top).filter(theirs)).and_then(|v| v["id"].as_i64());
    let next = said.map_or("the person has not written there yet".into(), |n| format!("the person's last words there are comment {n}; if they approve, give --comment {n}"));
    format!("comment {id} is the agent's: only a person's words approve an artboard; {next}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_by_the_agents_own_comment_names_the_persons_last_words() {
        let ask = json!({"id": 1, "author": "agent", "meta": {"via": "agent"}});
        let reply = |id: i64, who: &str| json!({"id": id, "author": who, "text": "x"});
        assert!(not_a_person(1, &ask, &json!([reply(2, "Ana"), reply(3, "Ana"), reply(4, "agent")])).ends_with("give --comment 3"));
        assert!(not_a_person(4, &reply(1, "Ana"), &json!([reply(4, "agent")])).ends_with("give --comment 1"));
        assert!(not_a_person(1, &ask, &json!([reply(4, "agent")])).ends_with("has not written there yet"));
    }

    /// Return a new store with a canvas and its id.
    fn canvas() -> (Store, String) {
        let st = Store::open(&std::env::temp_dir().join(format!("anyfeedback-approval-{}", rand::random::<u64>())).join("a.db")).unwrap();
        let cid = st.create_canvas("Orders", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        (st, cid)
    }

    /// Publish `html` as artboard `id` of canvas `cid`, or as a new one, and return its id.
    fn put(st: &Store, cid: &str, id: Option<&str>, html: &str) -> String {
        st.publish(cid, "List", Some(html), id, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string()
    }

    /// Return artboard `id` of canvas `cid` as the canvas shows it.
    fn seen(st: &Store, cid: &str, id: &str) -> Value {
        st.get_canvas(cid).unwrap()["artboards"].as_array().unwrap().iter().find(|a| a["id"] == id).unwrap().clone()
    }

    /// Approve artboard `id` with the button and return the comment it makes.
    fn press(st: &Store, cid: &str, id: &str, verdict: &str) -> i64 {
        st.add_comment(cid, Some(id), &json!({"kind": "verdict", "verdict": verdict}), "x", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap()
    }

    #[test]
    fn an_approval_stays_on_its_version_and_a_changed_artboard_leaves_the_release() {
        let (st, cid) = canvas();
        let a = put(&st, &cid, None, "<p>1</p>");
        press(&st, &cid, &a, "approved");
        put(&st, &cid, Some(&a), "<p>1</p>");
        assert_eq!((seen(&st, &cid, &a)["state"].clone(), seen(&st, &cid, &a)["approval"]["changed"].clone()), (json!("approved"), json!(false)));
        put(&st, &cid, Some(&a), "<p>2</p>");
        let now = seen(&st, &cid, &a);
        assert_eq!((now["state"].clone(), now["approval"]["rev"].clone(), now["rev"].clone(), now["approval"]["by"].clone()), (json!("active"), json!(2), json!(3), json!("Ana")));
        for scope in ["approved", "page", "file"] {
            let plan = st.handover_plan(&cid, scope).unwrap();
            assert_eq!((plan["total"].clone(), plan["pages"][0]["skipped"][0]["why"].clone()), (json!(0), json!("changed")), "{scope}");
        }
        assert!(!st.approved(&a).unwrap());
        press(&st, &cid, &a, "approved");
        assert_eq!(st.handover_plan(&cid, "approved").unwrap()["total"], json!(1));
        st.set_artboard_state(&a, "developing").unwrap();
        put(&st, &cid, Some(&a), "<p>3</p>");
        let built = seen(&st, &cid, &a);
        assert_eq!((built["state"].clone(), built["approval"]["changed"].clone(), built["approval"]["rev"].clone()), (json!("developing"), json!(true), json!(3)));
        assert!(crate::store::review(&st.get_canvas(&cid).unwrap())["approved"].as_array().unwrap().is_empty());
        assert_eq!(super::review::stand(&st.get_canvas(&cid).unwrap(), &Value::Null)["changed"], Value::Null);
    }

    #[test]
    fn a_delivery_takes_only_a_verify_of_the_version_the_person_approved() {
        let (st, cid) = canvas();
        let a = put(&st, &cid, None, "<p>1</p>");
        let check = |rev: i64| { st.record_verify(&a, &json!({"ok": true, "chat": "other", "approved_version": rev})).unwrap(); };
        press(&st, &cid, &a, "approved");
        check(1);
        assert!(!st.delivery_proof(&a).unwrap().is_null());
        put(&st, &cid, Some(&a), "<p>1</p>");
        assert_eq!(st.delivery_proof(&a).unwrap()["approved_version"], json!(2), "the same page keeps its proof");
        put(&st, &cid, Some(&a), "<p>2</p>");
        press(&st, &cid, &a, "approved");
        let why = st.set_artboard_state(&a, "delivered").unwrap_err();
        assert!(matches!(&why, Error::Bad(m) if m.contains("version 3") && m.contains("version 2") && m.contains(&format!("verify --canvas {cid} --artboard {a}"))), "{why}");
        st.set_artboard_state(&a, "developing").unwrap();
        put(&st, &cid, Some(&a), "<p>built</p>");
        check(4);
        assert!(st.set_artboard_state(&a, "delivered").is_err(), "the version put in development is no reference");
        check(3);
        assert_eq!(st.set_artboard_state(&a, "delivered").unwrap()["state"], json!("delivered"));
        put(&st, &cid, Some(&a), "<p>real</p>");
        assert_eq!(seen(&st, &cid, &a)["approval"]["changed"], json!(false));
        check(5);
        assert!(!st.delivery_proof(&a).unwrap().is_null(), "a delivered artboard is checked again against what it shows");
    }

    /// Return the canvas id and the ids of the two versions of the screen of a new flow, neither of them named as chosen.
    fn versions(st: &Store) -> (String, String, String) {
        let cid = st.open_app("Orders", "", Vec::new(), "chat", "", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let a = put(st, &cid, None, "<h1>1</h1>");
        flow::edit(Path::new(&st.flow_dir(&cid).unwrap().unwrap()), |d| {
            let mut v = d["screens"][0].clone();
            v["id"] = json!("b");
            d["screens"][0]["variants"] = json!([{"id": "b", "label": "B", "file": v["file"]}]);
            Ok(())
        }).unwrap();
        (cid, a, "b".into())
    }

    #[test]
    fn choosing_for_the_agent_approves_nothing_and_choosing_for_the_person_does() {
        let (st, cid) = canvas();
        let a = put(&st, &cid, None, "<p>1</p>");
        let (flow, one, two) = versions(&st);
        for (c, id) in [(&cid, &a), (&flow, &two), (&flow, &one)] {
            let art = st.ref_of(c, id).unwrap();
            assert_eq!(st.set_artboard_state(&art, "chosen").unwrap()["approved"], json!(false));
            let now = seen(&st, c, id);
            assert_eq!((now["state"].clone(), now["approval"].clone()), (json!("chosen"), Value::Null));
            st.record_verify(&art, &json!({"ok": true, "approved_version": now["rev"]})).unwrap();
            assert!(st.set_artboard_state(&art, "delivered").unwrap_err().to_string().contains("no approval of the person"));
            assert!(crate::store::review(&st.get_canvas(c).unwrap())["approved"].as_array().unwrap().is_empty());
            st.set_artboard_state(&art, "developing").unwrap();
            assert!(st.set_artboard_state(&art, "delivered").is_err());
            st.set_artboard_state(&art, "active").unwrap();
        }
        st.choose(&flow, &two, "Ana", None).unwrap();
        press(&st, &cid, &a, "approved");
        for (c, id) in [(&cid, &a), (&flow, &two)] {
            let art = st.ref_of(c, id).unwrap();
            let by = |st: &Store| seen(st, c, id)["approval"]["by"].clone();
            assert_eq!((st.set_artboard_state(&art, "chosen").unwrap()["approved"].clone(), by(&st)), (json!(true), json!("Ana")));
            st.record_verify(&art, &json!({"ok": true, "approved_version": seen(&st, c, id)["rev"]})).unwrap();
            assert_eq!(st.set_artboard_state(&art, "delivered").unwrap()["state"], json!("delivered"));
        }
    }

    #[test]
    fn a_chosen_version_from_before_the_table_is_approved_once_and_a_flow_that_names_one_is_not() {
        let st = canvas().0;
        let (cid, _, two) = versions(&st);
        flow::choose(Path::new(&st.flow_dir(&cid).unwrap().unwrap()), &two).unwrap();
        assert_eq!(seen(&st, &cid, &two)["approval"], Value::Null);
        st.write("DELETE FROM meta WHERE k='dated:'||?", params![cid]).unwrap();
        assert_eq!(seen(&st, &cid, &two)["approval"]["changed"], json!(false));
        st.write("DELETE FROM approvals", []).unwrap();
        assert_eq!(seen(&st, &cid, &two)["approval"], Value::Null);
    }

    #[test]
    fn an_approval_from_before_the_table_counts_on_the_version_of_its_time() {
        let (st, cid) = canvas();
        let (a, b) = (put(&st, &cid, None, "<p>1</p>"), put(&st, &cid, None, "<p>1</p>"));
        for id in [&a, &b] { press(&st, &cid, id, "approved"); }
        std::thread::sleep(Duration::from_millis(20));
        put(&st, &cid, Some(&b), "<p>2</p>");
        st.write("DELETE FROM approvals", []).unwrap();
        assert_eq!((seen(&st, &cid, &a)["state"].clone(), seen(&st, &cid, &a)["approval"]["by"].clone()), (json!("approved"), json!("Ana")));
        assert_eq!((seen(&st, &cid, &b)["state"].clone(), seen(&st, &cid, &b)["approval"]["rev"].clone()), (json!("active"), json!(1)));
    }

    #[test]
    fn the_words_of_a_person_approve_what_they_saw_and_the_agent_never_does() {
        let (st, cid) = canvas();
        let (a, b, c) = (put(&st, &cid, None, "<p>1</p>"), put(&st, &cid, None, "<p>1</p>"), put(&st, &cid, None, "<p>1</p>"));
        let ask = st.ask(&cid, "Is it good?", Some(&a), Some("p"), None, 0.5, None, None, &[], None).unwrap()["id"].as_i64().unwrap();
        assert!(st.approve_by(&cid, ask, &[(a.clone(), None)], None).is_err());
        let yes = st.answer_with(ask, "yes, these two", "Ana", false, &[], None).unwrap()["id"].as_i64().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        put(&st, &cid, Some(&b), "<p>2</p>");
        let out = st.approve_by(&cid, yes, &[(a.clone(), None), (b.clone(), None)], None).unwrap();
        assert_eq!(out["approved"].as_array().unwrap().iter().map(|x| x["changed"].clone()).collect::<Vec<_>>(), [json!(false), json!(true)]);
        let one = seen(&st, &cid, &a);
        assert_eq!((one["state"].clone(), one["approval"]["words"].clone(), one["approval"]["comment"].clone()), (json!("approved"), json!("yes, these two"), json!(yes)));
        assert_eq!(seen(&st, &cid, &b)["state"], json!("active"));
        assert_eq!(st.approve_by(&cid, yes, &[(c.clone(), None)], Some(("Ana", "Undone: {label}"))).unwrap()["undone"].as_array().unwrap().len(), 2);
        assert_eq!((seen(&st, &cid, &a)["state"].clone(), seen(&st, &cid, &a)["approval"].clone(), seen(&st, &cid, &c)["state"].clone()), (json!("active"), Value::Null, json!("approved")));
        assert!(st.approve_by(&cid, yes, &[(a.clone(), None)], None).is_err());
        st.approve_by(&cid, yes, &[(a.clone(), Some(1))], None).unwrap();
        assert_eq!(seen(&st, &cid, &a)["approval"]["words"], json!("yes, these two"));
        let no = press(&st, &cid, &c, "rejected");
        assert!(st.approve_by(&cid, no, &[(c, None)], None).is_err());
    }

    #[test]
    fn approvals_travel_in_the_file_for_pages_and_flows() {
        let (st, cid) = canvas();
        let (a, b) = (put(&st, &cid, None, "<p>1</p>"), put(&st, &cid, None, "<p>1</p>"));
        for id in [&a, &b] { press(&st, &cid, id, "approved"); }
        put(&st, &cid, Some(&b), "<p>2</p>");
        let file = st.get_canvas(&cid).unwrap()["file_id"].as_str().unwrap().to_string();
        let html = |t: &str| Some(format!("<html><body>{t}</body></html>").into_bytes());
        let page = |t: &str| ("screens/s.html".to_string(), html(t));
        let flow = json!({"version": 1, "title": "Flow", "screens": [{"id": "s", "label": "S", "file": "screens/s.html"}, {"id": "t", "label": "T", "file": "screens/t.html"}]});
        let fc = st.create_canvas("Flow", "chat", "", &file, false).unwrap()["id"].as_str().unwrap().to_string();
        st.into_app(&fc, vec![page("1"), ("screens/t.html".into(), html("1")), ("flow.json".into(), Some(flow.to_string().into_bytes()))]).unwrap();
        for id in ["s", "t"] { press(&st, &fc, id, "approved"); }
        assert_eq!(seen(&st, &fc, "t")["approval"]["changed"], json!(false));
        let dir = PathBuf::from(st.flow_dir(&fc).unwrap().unwrap());
        shelf::write_all(&dir, &[page("2")]).unwrap();
        assert_eq!((seen(&st, &fc, "s")["state"].clone(), seen(&st, &fc, "t")["state"].clone()), (json!("active"), json!("approved")));
        let new = st.import_file(&st.export_file(&file).unwrap().1, "chat", "").unwrap();
        let mut states: Vec<(String, bool, bool)> = Vec::new();
        for c in st.get_file(new["id"].as_str().unwrap()).unwrap()["canvases"].as_array().unwrap() {
            let c = st.get_canvas(c["id"].as_str().unwrap()).unwrap();
            for a in c["artboards"].as_array().unwrap() {
                let known = c["comments"].as_array().unwrap().iter().any(|m| m["id"] == a["imported_approval"]["comment"]);
                states.push((a["state"].as_str().unwrap().into(), a["imported_approval"]["changed"] == true, known && a["approval"].is_null()));
                let art = st.ref_of(c["id"].as_str().unwrap(), a["id"].as_str().unwrap()).unwrap();
                st.record_verify(&art, &json!({"ok": true, "approved_version": a["rev"]})).unwrap();
                assert!(st.set_artboard_state(&art, "delivered").is_err());
                press(&st, c["id"].as_str().unwrap(), a["id"].as_str().unwrap(), "approved");
                assert_eq!(st.set_artboard_state(&art, "delivered").unwrap()["state"], json!("delivered"));
            }
        }
        states.sort();
        assert_eq!(states, [("active".into(), false, true), ("active".into(), false, true), ("active".into(), true, true), ("active".into(), true, true)]);
    }

    #[test]
    fn a_comment_that_came_in_a_file_never_approves_and_one_written_here_does() {
        let (st, cid) = canvas();
        let a = put(&st, &cid, None, "<p>1</p>");
        press(&st, &cid, &a, "approved");
        st.write("DELETE FROM approvals", []).unwrap();
        st.write("UPDATE artboards SET state='active'", []).unwrap();
        let fid = st.get_canvas(&cid).unwrap()["file_id"].as_str().unwrap().to_string();
        let got = st.import_file(&st.export_file(&fid).unwrap().1, "to", "").unwrap();
        let new = st.get_file(got["id"].as_str().unwrap()).unwrap()["canvases"][0]["id"].as_str().unwrap().to_string();
        let id = st.get_canvas(&new).unwrap()["artboards"][0]["id"].as_str().unwrap().to_string();
        st.write("UPDATE artboards SET state='approved' WHERE id=?", params![id]).unwrap();
        let one = seen(&st, &new, &id);
        assert_eq!((one["state"].clone(), one["approval"].clone(), st.due(&id).unwrap()), (json!("active"), Value::Null, Some(vec![])));
        press(&st, &new, &id, "approved");
        assert_eq!(seen(&st, &new, &id)["approval"]["changed"], json!(false));
    }

    #[test]
    fn a_flow_json_that_is_sent_approves_and_delivers_nothing() {
        let (st, _) = canvas();
        let (cid, a, two) = versions(&st);
        let read = || { let (f, _) = st.flow_files(&cid).unwrap(); f.into_iter().find(|f| f.0 == "flow.json").unwrap().1 };
        let send = |state: &str| {
            let raw = read();
            let mut d: Value = serde_json::from_slice(&raw).unwrap();
            for v in [0, 1] { let x = if v == 0 { &mut d["screens"][0] } else { &mut d["screens"][0]["variants"][0] }; if state.is_empty() { x.as_object_mut().unwrap().remove("state"); } else { x["state"] = json!(state); } }
            st.apply_files(&cid, &json!({"flow.json": shelf::sha(&raw)}), &serde_json::from_slice(&raw).unwrap(), vec![("flow.json".into(), Some(d.to_string().into_bytes()))]).unwrap();
        };
        let plain = |cid: &str, id: &str| { let s = seen(&st, cid, id); s["state"] != "approved" && s["state"] != "delivered" && s["approval"].is_null() };
        for state in ["approved", "delivered"] {
            send(state);
            for id in [&a, &two] { assert!(plain(&cid, id), "{state}: {}", seen(&st, &cid, id)); }
        }
        press(&st, &cid, &two, "approved");
        send("approved");
        assert!(plain(&cid, &a) && seen(&st, &cid, &two)["state"] == "approved");
        assert!(st.approved(&st.ref_of(&cid, &two).unwrap()).unwrap());
        let opened = st.open_app("Copy", "", vec![("flow.json".into(), Some(read())), ("screens/list.html".into(), None)].into_iter().chain(st.flow_files(&cid).unwrap().0.into_iter().filter(|f| f.0 != "flow.json").map(|(r, b)| (r, Some(b)))).filter(|f: &shelf::Change| f.1.is_some()).collect(), "chat", "", "", true).unwrap()["id"].as_str().unwrap().to_string();
        assert!(plain(&opened, &two));
        flow::set_state(Path::new(&st.flow_dir(&cid).unwrap().unwrap()), &a, "approved").unwrap();
        assert!(plain(&cid, &a), "a state written in the folder is no approval either");
    }

    #[test]
    fn an_accepted_difference_counts_only_for_the_approved_version_it_was_asked_on() {
        let (st, cid) = canvas();
        for word in ["Accept", "Aceito", "aceitar."] {
            let a = put(&st, &cid, None, "<p>1</p>");
            let q = st.diverge(&cid, &a, "Title: serif kept").unwrap()["id"].as_i64().unwrap();
            st.answer(q, word, "Ana", false).unwrap();
            assert!(st.delivery_proof(&a).unwrap().is_null(), "never approved");
            press(&st, &cid, &a, "approved");
            assert_eq!(st.delivery_proof(&a).unwrap(), json!({"divergence": q}), "{word}");
            put(&st, &cid, Some(&a), "<p>2</p>");
            press(&st, &cid, &a, "approved");
            assert!(st.delivery_proof(&a).unwrap().is_null() && st.set_artboard_state(&a, "delivered").is_err());
            let again = st.diverge(&cid, &a, "Title: serif kept").unwrap()["id"].as_i64().unwrap();
            st.answer(again, "Recuso", "Ana", false).unwrap();
            assert!(st.delivery_proof(&a).unwrap().is_null());
            st.answer(again, word, "Ana", false).unwrap();
            assert_eq!(st.set_artboard_state(&a, "delivered").unwrap()["state"], json!("delivered"));
        }
        assert_eq!((decision("Refuse"), decision("aceito, mas mude"), decision("obrigado")), (Some(false), None, None));
    }
}
