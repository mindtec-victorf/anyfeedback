use crate::cli::Cli;
use clap::{ArgAction, CommandFactory};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::process::Command;

const SKIP: [&str; 9] = ["stop", "stop-old-watches", "serve", "watch", "edit", "agent-guide", "hook-session-start", "hook-user-prompt", "mcp"];

/// Return the MCP tools of this binary: one per CLI verb except the server, the installer's own, the endless watcher, the editor, the hooks, the guide and
/// `mcp` itself, named like the verb with `_` for `-`. Each argument is the verb's flag of the same name with `_` for `-`:
/// a switch is a boolean, a repeatable flag an array of strings, any other a string or a number; required flags are required.
pub fn tools() -> Vec<Value> {
    Cli::command().get_subcommands().filter(|c| !SKIP.contains(&c.get_name())).map(|c| {
        let mut props = Map::new();
        let mut required = Vec::new();
        for a in c.get_arguments().filter(|a| a.get_long().is_some() && !["help", "version"].contains(&a.get_id().as_str())) {
            let name = a.get_long().unwrap_or_default().replace('-', "_");
            let kind = match a.get_action() {
                ArgAction::SetTrue => json!({"type": "boolean"}),
                ArgAction::Append => json!({"type": "array", "items": {"type": "string"}}),
                _ => json!({"type": ["string", "number"]}),
            };
            let mut p = kind;
            if let Some(h) = a.get_help() { p["description"] = json!(h.to_string()); }
            if a.is_required_set() { required.push(json!(name)); }
            props.insert(name, p);
        }
        json!({"name": c.get_name().replace('-', "_"), "description": c.get_about().map(|s| s.to_string()).unwrap_or_default(),
               "inputSchema": {"type": "object", "properties": props, "required": required}})
    }).collect()
}

/// Turn the MCP call of tool `name` with arguments `args` into the command line of its CLI verb: the verb, then `--flag value`
/// for each argument (a true boolean gives the bare flag, a false one nothing, an array one flag per item, null nothing).
/// Return None for a tool that is not offered.
pub fn argv(name: &str, args: &Map<String, Value>) -> Option<Vec<String>> {
    let verb = name.replace('_', "-");
    if SKIP.contains(&verb.as_str()) || Cli::command().find_subcommand(&verb).is_none() { return None; }
    let mut out = vec![verb];
    for (k, v) in args {
        let flag = format!("--{}", k.replace('_', "-"));
        let text = |v: &Value| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
        match v {
            Value::Bool(true) => out.push(flag),
            Value::Bool(false) | Value::Null => {}
            Value::Array(items) => for i in items { out.push(flag.clone()); out.push(text(i)); },
            _ => { out.push(flag); out.push(text(v)); }
        }
    }
    Some(out)
}

/// Run this binary with the arguments `cmd` and return whether it succeeded with the texts it gives the agent: stdout on success, what `failed` tells on
/// failure, trimmed. The output goes through temporary files, so a server the verb starts in the background never holds it open.
fn run(cmd: &[String]) -> std::io::Result<(bool, Vec<String>)> {
    let base = std::env::temp_dir().join(format!("anyfeedback-mcp-{}-{}", std::process::id(), rand::random::<u64>()));
    let (out, err) = (base.with_extension("out"), base.with_extension("err"));
    let exe = std::env::current_exe().unwrap_or_else(|_| "anyfeedback".into());
    let status = Command::new(exe).args(cmd).stdin(std::process::Stdio::null())
        .stdout(std::fs::File::create(&out)?).stderr(std::fs::File::create(&err)?).status()?;
    let read = |p| String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).trim().to_string();
    let text = if status.success() { vec![read(&out)] } else { failed(&read(&out), &read(&err)) };
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&err);
    Ok((status.success(), text))
}

/// Return the texts of a verb that failed: first the JSON it printed, `out`, or, when it printed none, {"error":"failed","message":`err`,"saved":"unknown"};
/// then what `err`, its stderr, has besides the error line that JSON already says, when anything is left.
fn failed(out: &str, err: &str) -> Vec<String> {
    if out.is_empty() { return vec![broken(err, json!("unknown"))]; }
    let said = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).and_then(|v| v["message"].as_str().map(|m| m.trim().to_string()));
    let rest = said.and_then(|m| err.strip_suffix(&format!("anyfeedback: {m}"))).unwrap_or(err).trim();
    [out, rest].into_iter().filter(|t| !t.is_empty()).map(str::to_string).collect()
}

/// Return the error JSON of the CLI for `message`, with `saved` as given.
fn broken(message: &str, saved: Value) -> String {
    json!({"error": "failed", "message": message, "saved": saved}).to_string()
}

/// Answer one JSON-RPC request of the MCP protocol: `initialize` (tools capability, the agent guide as instructions), `ping`,
/// `tools/list` and `tools/call`, which runs the verb as a child process of this binary and returns its output as text,
/// flagged as an error when the verb fails. Return None for a notification, which gets no answer.
pub fn answer(req: &Value) -> Option<Value> {
    let id = req.get("id")?.clone();
    let method = req["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": req["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "anyfeedback", "version": env!("CARGO_PKG_VERSION")},
            "instructions": format!("Each tool runs the AnyFeedback CLI verb of the same name, with its flags as arguments; in the guide below, `$AF <verb> --flag value` is the tool <verb> with argument flag.\n\n{}", crate::cli::guide("$AF")),
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let empty = Map::new();
            let args = req["params"]["arguments"].as_object().unwrap_or(&empty);
            let Some(cmd) = argv(req["params"]["name"].as_str().unwrap_or(""), args) else {
                return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "unknown tool"}}));
            };
            match run(&cmd) {
                Ok((ok, texts)) => json!({"content": texts.iter().map(|t| json!({"type": "text", "text": t})).collect::<Vec<_>>(), "isError": !ok}),
                Err(e) => json!({"content": [{"type": "text", "text": broken(&e.to_string(), json!(false))}], "isError": true}),
            }
        }
        _ => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not found: {method}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Serve MCP over stdio: read one JSON-RPC message per line from stdin and write each answer as one line to stdout, until
/// stdin closes. A line that is not JSON gets a parse error. The standard handles stay out of the verbs it runs, so a server
/// they start never holds the client's pipes open.
pub fn serve() {
    #[cfg(windows)]
    crate::cli::keep_std_handles();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() { continue; }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => answer(&req),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(r) = reply {
            let _ = writeln!(out, "{r}");
            let _ = out.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_verb_that_fails_tells_what_it_printed_once() {
        let verify = "{\"ok\":false,\"log\":[\"button: approved 48 px, page 40 px\"]}";
        assert_eq!(super::failed(verify, ""), [verify]);
        assert_eq!(super::failed("", "no server"), ["{\"error\":\"failed\",\"message\":\"no server\",\"saved\":\"unknown\"}"]);
        let out = "{\"error\":\"http_409\",\"message\":\"409 taken\",\"saved\":false}";
        assert_eq!(super::failed(out, "anyfeedback: 409 taken"), [out]);
        assert_eq!(super::failed(out, "a note\nanyfeedback: 409 taken"), [out, "a note"]);
    }
}
