import json
import sys
import urllib.parse
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills" / "anyfeedback" / "scripts"))


def context(session_id: str) -> str:
    """Return the comments of the chat `session_id` that reached no agent yet, as an intro line and one watcher line each, marking
    them as received; an empty string when no AnyFeedback server is running (none is started) or no such comment waits."""
    try:
        from anyfeedback import _health, _line, _recorded
        rec = _recorded()
        if not rec or _health(rec["port"]) != rec.get("pid"):
            return ""
        url = f"http://127.0.0.1:{rec['port']}/api/inbox?chat={urllib.parse.quote(session_id)}&mark=1"
        with urllib.request.urlopen(url, timeout=3) as r:
            items = json.load(r)
        fresh = [_line(i) for i in items if not i.get("delivered_at")]
    except Exception:
        return ""
    if not fresh:
        return ""
    return (f"AnyFeedback: {len(fresh)} new comment(s) from the canvas for this chat. "
            "Handle them with the anyfeedback skill (start, then finish each one):\n" + "\n".join(fresh))


def main() -> None:
    """Read the UserPromptSubmit hook input from stdin and print the hook output JSON when comments wait; never fails the prompt."""
    try:
        sid = str(json.loads(sys.stdin.read() or "{}").get("session_id") or "")
    except (ValueError, AttributeError):
        sid = ""
    ctx = context(sid) if sid else ""
    if ctx:
        print(json.dumps({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": ctx}}, ensure_ascii=False))


if __name__ == "__main__":
    main()
