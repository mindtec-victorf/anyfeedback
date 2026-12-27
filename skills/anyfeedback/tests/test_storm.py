import os

import test_backend
from test_backend import *  # noqa
from test_canvas_e2e import browser


def test_storm(browser, base, tmp_path):
    seen = []

    class Slow:
        def new_page(self, **k):
            p = browser.new_page(**k)
            p.on("console", lambda m: seen.append(m.text))
            if os.environ.get("SLOW", "1") != "1":
                p.context.new_cdp_session(p).send("Emulation.setCPUThrottlingRate", {"rate": int(os.environ["SLOW"])})
            return p
    try:
        test_backend.test_question_options_answer_with_one_click_and_comments_land_on_nodes(Slow(), base, tmp_path)
    finally:
        r = [t for t in seen if t.startswith("RENDER")]
        who = {}
        for t in r:
            k = t.split(" cam ")[1].split(" ", 1)[-1][:150].replace("\n", " < ")
            who[k] = who.get(k, 0) + 1
        print("RENDERS", len(r), "UNSCROLLS", len([t for t in seen if t.startswith("UNSCROLL")]))
        for k, n in sorted(who.items(), key=lambda x: -x[1]):
            print("WHO", n, k)
        for t in r[-14:]:
            print("LAST", t[:420].replace("\n", " < "))
