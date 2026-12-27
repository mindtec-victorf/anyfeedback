import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills" / "anyfeedback" / "scripts"))


def context(session_id: str) -> str:
    """Return the AnyFeedback session context: the chat id line, plus one line per canvas of this chat that has pending comments."""
    lines = [f"AnyFeedback chat id: {session_id}"]
    try:
        from store import Store, home
        db = home() / "anyfeedback.db"
        if not db.exists():
            return lines[0]
        try:
            port = json.loads((home() / "server.json").read_text())["port"]
        except (OSError, ValueError, KeyError):
            port = 4780
        for c in Store(db).canvases_for_chat(session_id):
            if c["pending"] > 0:
                lines.append(f'AnyFeedback: {c["pending"]} pending comment(s) on canvas "{c["title"]}" (http://127.0.0.1:{port}/c/{c["id"]}). '
                             "Use the anyfeedback skill: read the inbox and listen again (watch --once).")
    except Exception:
        return lines[0]
    return "\n".join(lines)


def main() -> None:
    """Read the SessionStart hook input from stdin and print the hook output JSON; never fails the session."""
    try:
        sid = str(json.loads(sys.stdin.read() or "{}").get("session_id") or "")
    except (ValueError, AttributeError):
        sid = ""
    if not sid:
        return
    print(json.dumps({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": context(sid)}}, ensure_ascii=False))


if __name__ == "__main__":
    main()
