"""Edit the test file in the first argument: `late` slows the last read of the canvas past the end of its test, `raise` makes that read fail on its own, `unfixed` takes the wait out of the fixture."""
import sys
from pathlib import Path

path, modes = Path(sys.argv[1]), sys.argv[2:]
s = path.read_text(encoding="utf-8")


def once(a, b):
    """Replace the only `a` of the file by `b`."""
    global s
    assert s.count(a) == 1, (a, s.count(a))
    s = s.replace(a, b)


if "unfixed" in modes:
    once('    page.unroute_all(behavior="wait")\n    page.close()\n', "    page.close()\n")
if "late" in modes or "raise" in modes:
    once("        data = route.fetch().json()\n        data.pop", '        got = route.fetch()\n        if late:\n            idle.wait_for_timeout(800)\n' + ('            raise ValueError("the handler broke")\n' if "raise" in modes else "") + "        data = got.json()\n        data.pop")
    once('    page.route(f"**/api/canvas/{c}", old)\n', '    late, idle = [], page.context.browser.new_page()\n    page.route(f"**/api/canvas/{c}", old)\n')
    i = s.index("def test_a_canvas_from_an_engine_without_releases_opens(")
    j = s.index("    assert errors == []\n", i) + len("    assert errors == []\n")
    s = s[:j] + '    late.append(1)\n    page.evaluate("(u) => { fetch(u); }", f"/api/canvas/{c}")\n    page.wait_for_timeout(200)\n' + s[j:]
path.write_text(s, encoding="utf-8")
