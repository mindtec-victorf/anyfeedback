import json
import os
import re
import shutil
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
BIN = os.environ.get("ANYFEEDBACK_BIN") or "ANYFEEDBACK_BIN is not set"
HOOKS = {event: rule[0]["hooks"][0]["command"] for event, rule in json.loads((ROOT / "hooks" / "hooks.json").read_text(encoding="utf-8"))["hooks"].items()}
SETUP = re.search(r"```bash\n(.*?)```", (ROOT / "skills" / "anyfeedback" / "SKILL.md").read_text(encoding="utf-8"), re.S)[1]


def found(sh: str) -> str | None:
    """Return the path of the shell `sh`, on Windows the one Git brings, or None when there is none."""
    if os.name != "nt":
        return shutil.which(sh)
    near = [p / "bin" / f"{sh}.exe" for p in Path(shutil.which("git") or "git").parents]
    return next((str(p) for p in near if p.is_file()), None)


@pytest.fixture
def plugin(tmp_path: Path) -> Path:
    """Return a copy of the plugin's launcher in a folder whose path has a space."""
    to = tmp_path / "my plugins" / "any feedback"
    (to / "skills" / "anyfeedback").mkdir(parents=True)
    shutil.copytree(ROOT / "skills" / "anyfeedback" / "scripts", to / "skills" / "anyfeedback" / "scripts")
    return to


def shell(sh: str, line: str, plugin: Path, home: Path, stdin: str = "") -> subprocess.CompletedProcess:
    """Run `line` in the shell `sh` as Claude Code does, with the plugin in `plugin`, the person's folder in `home` and the state in `home`/state."""
    exe = found(sh)
    if not exe:
        pytest.skip(f"no {sh} here")
    env = {k: v for k, v in os.environ.items() if k != "WSL_DISTRO_NAME"}
    env.update(HOME=str(home), ANYFEEDBACK_HOME=str(home / "state"), CLAUDE_PLUGIN_ROOT=plugin.as_posix())
    return subprocess.run([exe, "-c", line], input=stdin, env=env, capture_output=True, text=True, encoding="utf-8", timeout=30)


def installed(home: Path, text: str | None = None) -> Path:
    """Put the binary, or a script with `text`, where the installer leaves it under `home`, and return `home`."""
    exe = home / ".anyfeedback" / "bin" / ("anyfeedback.exe" if os.name == "nt" and text is None else "anyfeedback")
    exe.parent.mkdir(parents=True)
    if text is None:
        shutil.copy2(BIN, exe)
    else:
        exe.write_bytes(text.encode())
    exe.chmod(0o755)
    return home


@pytest.mark.parametrize("event", list(HOOKS))
def test_a_hook_without_the_program_says_how_to_install_it_and_never_fails(event, plugin, tmp_path):
    r = shell("sh", HOOKS[event], plugin, tmp_path / "my home", json.dumps({"session_id": "s1"}))
    out = json.loads(r.stdout)
    assert r.returncode == 0 and "not installed" in out["systemMessage"]
    assert ("setup.exe" if os.name == "nt" else f'sh "{plugin}/install.sh"') in out["systemMessage"]
    if event == "SessionStart":
        assert out["hookSpecificOutput"] == {"hookEventName": "SessionStart", "additionalContext": out["systemMessage"]}


@pytest.mark.parametrize("code", [1, 2, 101])
@pytest.mark.parametrize("event", list(HOOKS))
def test_a_hook_whose_program_fails_lets_the_session_go_on(event, code, plugin, tmp_path):
    home = installed(tmp_path / "my home", f"#!/bin/sh\necho broken >&2\nexit {code}\n")
    r = shell("sh", HOOKS[event], plugin, home, "{}")
    assert (r.returncode, r.stdout) == (0, "")


@pytest.mark.parametrize("event", list(HOOKS))
def test_a_hook_without_the_launcher_lets_the_session_go_on(event, tmp_path):
    r = shell("sh", HOOKS[event], tmp_path / "gone", tmp_path, "{}")
    assert (r.returncode, r.stdout) == (0, "")


def test_the_session_hook_runs_the_program_from_a_path_with_a_space(plugin, tmp_path):
    r = shell("sh", HOOKS["SessionStart"], plugin, installed(tmp_path / "my home"), json.dumps({"session_id": "s1"}))
    assert json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"].startswith("AnyFeedback chat id: s1")


@pytest.mark.parametrize("sh", ["sh", "bash", "zsh"])
def test_the_command_of_the_skill_runs_from_a_path_with_a_space_and_keeps_each_argument(sh, plugin, tmp_path):
    home = installed(tmp_path / "my home", '#!/bin/sh\nprintf "[%s]" "$@"\n')
    r = shell(sh, SETUP + '$RF reply --comment 1 --text "two words"', plugin, home)
    assert (r.returncode, r.stdout) == (0, "[reply][--comment][1][--text][two words]"), r.stderr


@pytest.mark.parametrize("sh", ["sh", "bash", "zsh"])
def test_the_command_of_the_skill_without_the_program_answers_with_how_to_install_it(sh, plugin, tmp_path):
    r = shell(sh, SETUP + "$RF inbox --chat x", plugin, tmp_path / "my home")
    out = json.loads(r.stdout)
    assert r.returncode == 127 and out["error"] == "not_installed" and "not installed" in out["message"] and out["saved"] is False
