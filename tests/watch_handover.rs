use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

struct Kids(Vec<Child>);

impl Drop for Kids {
    /// Kill and reap every process the test started that is still running.
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Return a TCP port of 127.0.0.1 free right now.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Return an `anyfeedback` command of the binary under test that uses the state directory `home`.
fn bin(home: &PathBuf) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_anyfeedback"));
    c.env("ANYFEEDBACK_HOME", home).env_remove("ANYFEEDBACK_PORT");
    c
}

/// Start `watch --chat <chat>` under `kids` and return the index of its process with a channel of its stdout lines.
fn watch(kids: &mut Kids, home: &PathBuf, chat: &str) -> (usize, Receiver<String>) {
    let mut c = bin(home).args(["watch", "--chat", chat]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let out = c.stdout.take().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || for l in BufReader::new(out).lines().map_while(Result::ok) { if tx.send(l).is_err() { break; } });
    kids.0.push(c);
    (kids.0.len() - 1, rx)
}

/// Return the first line of `rx` holding `needle` within `secs` seconds, or None.
fn line_with(rx: &Receiver<String>, needle: &str, secs: u64) -> Option<String> {
    let end = Instant::now() + Duration::from_secs(secs);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) { Ok(l) if l.contains(needle) => return Some(l), Ok(_) => {}, Err(_) => return None }
    }
    None
}

/// Post a top-level comment with `text` on canvas `canvas` of the server at `base` and return its id.
fn comment(base: &str, canvas: &str, text: &str) -> i64 {
    let body = json!({"artboard_id": null, "anchor": {}, "text": text, "author": "V"});
    let v: Value = ureq::post(&format!("{base}/api/canvas/{canvas}/comments")).send_json(body).unwrap().into_json().unwrap();
    v["id"].as_i64().unwrap()
}

/// Against a real server on a free port in a temporary state directory, a second `watch` of a chat ends the first, which
/// prints why and exits with 0, while the second stays alive, gets the open comment again with redelivered=1 and the comment
/// posted after the handover; a watch of another chat is left alone. Every process started here is killed at the end.
#[test]
fn a_new_watch_of_a_chat_ends_the_older_one() {
    let home = std::env::temp_dir().join(format!("af-watch-{}-{:x}", std::process::id(), rand::random::<u64>()));
    std::fs::create_dir_all(&home).unwrap();
    let mut kids = Kids(Vec::new());
    let port = free_port();
    kids.0.push(bin(&home).args(["serve", "--port", &port.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let base = format!("http://127.0.0.1:{port}");
    let t0 = Instant::now();
    while !home.join("server.json").exists() || ureq::get(&format!("{base}/api/health")).call().is_err() {
        assert!(t0.elapsed() < Duration::from_secs(15), "server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    let chat = format!("handover-{:x}", rand::random::<u32>());
    let other = format!("{chat}-other");
    let canvas = |chat: &str| -> String {
        let out = bin(&home).args(["create-canvas", "--title", "T", "--chat", chat, "--label", "l"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["id"].as_str().unwrap().to_string()
    };
    let (c, _) = (canvas(&chat), canvas(&other));

    let (wo, _ro) = watch(&mut kids, &home, &other);
    let (w1, r1) = watch(&mut kids, &home, &chat);
    std::thread::sleep(Duration::from_millis(800));
    let a = comment(&base, &c, "first");
    let got = line_with(&r1, &format!("comment={a} "), 10).expect("first watch got the comment");
    assert!(!got.contains("redelivered"), "{got}");

    let (w2, r2) = watch(&mut kids, &home, &chat);
    let again = line_with(&r2, &format!("comment={a} "), 10).expect("second watch got the open comment");
    assert!(again.contains("redelivered=1"), "{again}");
    let notice = line_with(&r1, "took over", 10).expect("first watch printed why it ends");
    assert_eq!(notice, format!("anyfeedback: a newer watch of chat {chat} took over; this watch ends"));
    let t1 = Instant::now();
    let status = loop {
        if let Some(s) = kids.0[w1].try_wait().unwrap() { break s; }
        assert!(t1.elapsed() < Duration::from_secs(10), "first watch is still running");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(status.success(), "{status}");

    let b = comment(&base, &c, "second");
    let got = line_with(&r2, &format!("comment={b} "), 10).expect("second watch got the comment posted after the handover");
    assert!(!got.contains("redelivered"), "{got}");
    assert!(kids.0[w2].try_wait().unwrap().is_none(), "second watch ended");
    assert!(kids.0[wo].try_wait().unwrap().is_none(), "watch of the other chat ended");
    drop(kids);
    let _ = std::fs::remove_dir_all(&home);
}
