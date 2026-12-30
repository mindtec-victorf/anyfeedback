import json
import os
import subprocess

BIN = os.environ.get("ANYFEEDBACK_BIN") or "ANYFEEDBACK_BIN is not set"


def run(home, stdin):
    env = dict(os.environ, ANYFEEDBACK_HOME=str(home))
    return subprocess.run([BIN, "hook-session-start"], input=stdin, env=env, capture_output=True, text=True, timeout=10)


def test_always_prints_chat_id(tmp_path):
    r = run(tmp_path, json.dumps({"session_id": "s1", "source": "startup"}))
    ctx = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
    assert ctx.startswith("AnyFeedback chat id: s1")


def test_bad_input_exit_zero(tmp_path):
    r = run(tmp_path, "oops")
    assert r.returncode == 0
