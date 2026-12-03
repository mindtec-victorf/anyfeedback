import json
import os
import socket
import subprocess
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HOOK = ROOT / "hooks" / "user_prompt.py"
CLI = ROOT / "skills" / "anyfeedback" / "scripts" / "anyfeedback.py"


def _env(tmp_path):
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return dict(os.environ, ANYFEEDBACK_HOME=str(tmp_path), ANYFEEDBACK_PORT=str(port))


def _cli(env, *args):
    cmd = [os.environ["ANYFEEDBACK_BIN"]] if os.environ.get("ANYFEEDBACK_BIN") else [sys.executable, str(CLI)]
    return json.loads(subprocess.run(cmd + list(args), env=env, capture_output=True, text=True, timeout=60).stdout)


def _hook(env, stdin):
    bin_ = os.environ.get("ANYFEEDBACK_BIN")
    cmd = [bin_, "hook-user-prompt"] if bin_ else [sys.executable, str(HOOK)]
    return subprocess.run(cmd, input=stdin, env=env, capture_output=True, text=True, timeout=15)


def test_prompt_brings_new_comments_once(tmp_path):
    env = _env(tmp_path)
    c = _cli(env, "create-canvas", "--title", "T", "--chat", "s1", "--label", "l")
    try:
        base = c["url"].split("/c/")[0]
        body = json.dumps({"artboard_id": None, "anchor": {"kind": "release", "artboards": []}, "text": "Ship it", "author": "V"}).encode()
        urllib.request.urlopen(urllib.request.Request(f"{base}/api/canvas/{c['id']}/comments", body, {"Content-Type": "application/json"}), timeout=5).read()
        r = _hook(env, json.dumps({"session_id": "s1", "prompt": "hi"}))
        out = json.loads(r.stdout)["hookSpecificOutput"]
        assert out["hookEventName"] == "UserPromptSubmit"
        assert "1 new comment(s)" in out["additionalContext"] and "kind=release" in out["additionalContext"] and ":: Ship it" in out["additionalContext"]
        assert _hook(env, json.dumps({"session_id": "s1"})).stdout.strip() == ""
        assert _hook(env, json.dumps({"session_id": "other"})).stdout.strip() == ""
    finally:
        pid = json.loads((tmp_path / "server.json").read_text())["pid"]
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(pid), "/F"], capture_output=True)
        else:
            os.kill(pid, 9)


def test_no_server_prints_nothing(tmp_path):
    r = _hook(_env(tmp_path), json.dumps({"session_id": "s1"}))
    assert r.returncode == 0 and r.stdout.strip() == ""
