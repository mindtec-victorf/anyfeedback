"""Every time, curve and keyframe of the app lives in motion.js; a screen only names the movement it uses."""
import re
from collections import Counter
from pathlib import Path

import pytest

ASSETS = Path(__file__).resolve().parents[1] / "assets"
LOOSE = {
    "@keyframes": re.compile(r"@keyframes\b"),
    ".animate(": re.compile(r"\.animate\("),
    "curve": re.compile(r"cubic-bezier\("),
    "time": re.compile(r"\b(?:animation|transition)(?:-duration)?\s*[:=][^;}]*?(?<![\w.-])(?:\d+(?:\.\d+)?|\.\d+)(?<![ :,]0)m?s\b"),
    "Motion.play(": re.compile(r"\bMotion\.play\("),
}
ALLOWED = {
    "canvas.html": {".animate(": 4, "curve": 1, "Motion.play(": 5},
    "waves.js": {".animate(": 7, "curve": 2},
    "anycanvas.js": {"time": 2},
    "anyfeedback-bridge.js": {"time": 1},
}


def loose(text: str) -> dict[str, int]:
    """Count in `text` the keyframes, animations, curves, times and free-form movements a screen should take from motion.js by name."""
    return dict(Counter({name: len(rule.findall(text)) for name, rule in LOOSE.items() if rule.search(text)}))


@pytest.mark.parametrize("name", sorted(p.name for p in ASSETS.iterdir() if p.suffix in (".html", ".js", ".css") and p.name != "motion.js"))
def test_no_screen_makes_its_own_motion(name):
    """The exceptions are the pictures of the artboards (canvas.html), the waves over them (waves.js) and the scripts that run without
    motion.js: the canvas library (anycanvas.js) and the one inside each artboard (anyfeedback-bridge.js).
    """
    assert loose((ASSETS / name).read_text(encoding="utf-8")) == ALLOWED.get(name, {})


@pytest.mark.parametrize("line", ["a { transition: opacity .2s; }", "a { animation: x 1s; }", "@keyframes x {", "n.animate([])", 'n.style.transition = "opacity 120ms"', "a { transition: all .1s cubic-bezier(0,0,1,1); }"])
def test_the_check_sees_loose_motion(line):
    assert loose(line)


@pytest.mark.parametrize("line", ["a { transition: opacity var(--t-in), visibility 0s var(--t-in); }", "a { animation: var(--m-pop); }", 'n.style.transition = "none"'])
def test_the_check_lets_named_motion_through(line):
    assert not loose(line)
