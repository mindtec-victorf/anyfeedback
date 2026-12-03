import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HOOK = ROOT / "hooks" / "session_start.py"
sys.path.insert(0, str(ROOT / "skills" / "anyfeedback" / "scripts"))


def run(tmp_path, stdin):
    env = dict(os.environ, ANYFEEDBACK_HOME=str(tmp_path))
    bin_ = os.environ.get("ANYFEEDBACK_BIN")
    cmd = [bin_, "hook-session-start"] if bin_ else [sys.executable, str(HOOK)]
    return subprocess.run(cmd, input=stdin, env=env, capture_output=True, text=True, timeout=10)


def test_always_prints_chat_id(tmp_path):
    r = run(tmp_path, json.dumps({"session_id": "s1", "source": "startup"}))
    ctx = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
    assert ctx.startswith("AnyFeedback chat id: s1")


def test_lists_pending_on_resume(tmp_path):
    from store import Store
    st = Store(tmp_path / "anyfeedback.db")
    c = st.create_canvas("Customers", "s1", "proto")["id"]
    st.add_comment(c, None, {}, "a", "V")
    st.add_comment(c, None, {}, "b", "V")
    r = run(tmp_path, json.dumps({"session_id": "s1", "source": "resume"}))
    ctx = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
    assert '2 pending comment(s) on canvas "Customers"' in ctx
    assert f"/c/{c}" in ctx


def test_bad_input_exit_zero(tmp_path):
    r = run(tmp_path, "oops")
    assert r.returncode == 0
