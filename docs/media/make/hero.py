import base64
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
from acme import screen

ROOT = Path(__file__).resolve().parents[3]
CLI = os.environ.get("ANYFEEDBACK", str(Path.home() / ".anyfeedback" / "bin" / "anyfeedback"))
OUT = Path(os.environ.get("OUT", ROOT / "docs" / "media" / "anyfeedback.gif"))
FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
VIEW = {"width": 1280, "height": 720}
CURSOR = """(() => {
  const c = document.createElement('div');
  c.id = 'demo-cursor';
  c.innerHTML = '<svg width="26" height="26" viewBox="0 0 24 24"><path d="M4 2l15 9.5-6.6 1.4L9 19.5z" fill="#111" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg>';
  c.style.cssText = 'position:fixed;left:0;top:0;z-index:2147483647;pointer-events:none;transform:translate(640px,360px);transition:none';
  const k = document.createElement('div');
  k.id = 'demo-keys';
  k.style.cssText = 'position:fixed;left:60px;bottom:28px;z-index:2147483647;pointer-events:none;background:rgba(30,30,30,.92);color:#fff;font:600 15px Inter,system-ui,sans-serif;padding:8px 14px;border-radius:8px;opacity:0;transition:opacity .2s';
  document.body.append(c, k);
})()"""


def free_port() -> int:
    """Return a free TCP port on 127.0.0.1."""
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def cli(env: dict, *args: str) -> dict | list:
    """Run one verb of the AnyFeedback binary (the installed one, or the one ANYFEEDBACK names) with `env` and return its decoded JSON line."""
    out = subprocess.run([CLI, *args], env=env, check=True, capture_output=True, text=True, encoding="utf-8").stdout
    return json.loads(out)


class Cursor:
    def __init__(self, page: object) -> None:
        """Install a visible cursor overlay on `page` (headless pages draw none) and start it at the centre of the viewport."""
        self.page, self.x, self.y = page, 640.0, 360.0
        page.evaluate(CURSOR)

    def move(self, x: float, y: float, ms: int = 700) -> None:
        """Glide the overlay and the real mouse together to (x, y) in about `ms` milliseconds with an ease-in-out curve."""
        x0, y0, t0 = self.x, self.y, time.time()
        t = 0.0
        while t < 1:
            t = min(1.0, (time.time() - t0) * 1000 / ms)
            e = t * t * (3 - 2 * t)
            self.x, self.y = x0 + (x - x0) * e, y0 + (y - y0) * e
            self.page.mouse.move(self.x, self.y)
            self.page.evaluate(f"document.getElementById('demo-cursor').style.transform='translate({self.x - 4}px,{self.y - 2}px)'")
            self.page.wait_for_timeout(16)

    def to(self, locator: object, ms: int = 700) -> None:
        """Glide to the centre of `locator`."""
        b = locator.bounding_box()
        self.move(b["x"] + b["width"] / 2, b["y"] + b["height"] / 2, ms)

    def click(self) -> None:
        """Click at the current position with a short press animation."""
        self.page.evaluate("document.querySelector('#demo-cursor svg').style.transform='scale(.82)'")
        self.page.mouse.click(self.x, self.y)
        self.page.wait_for_timeout(120)
        self.page.evaluate("document.querySelector('#demo-cursor svg').style.transform=''")

    def keys(self, text: str) -> None:
        """Show `text` in the keystroke caption, or hide it when empty."""
        self.page.evaluate(f"(() => {{ const k = document.getElementById('demo-keys'); k.textContent = {json.dumps(text)}; k.style.opacity = {1 if text else 0}; }})()")


def agent(env: dict, work: Path, canvas: str, artboard: str) -> None:
    """Play the agent with the real CLI: wait for the comment, answer it, start it, change the table on the artboard, then finish it."""
    item = str(cli(env, "wait", "--chat", "demo-chat", "--timeout", "120")[0]["id"])
    time.sleep(0.8)
    cli(env, "reply", "--comment", item, "--text", "I will turn the status column into colored badges.")
    time.sleep(0.8)
    cli(env, "start", "--comment", item, "--chat", "demo-chat", "--text", "Editing the status column")
    time.sleep(3.2)
    page = screen(badges=True)
    (work / "rows.html").write_text(page[page.index("<tbody>"):page.index("</table>")], encoding="utf-8")
    cli(env, "patch", "--canvas", canvas, "--artboard", artboard, "--selector", "tbody", "--html-file", str(work / "rows.html"))
    cli(env, "finish", "--comment", item, "--text", "Status is now a green, amber or gray badge.")


class Screencast:
    def __init__(self, page: object, folder: Path) -> None:
        """Start a Chrome screencast of `page` that saves every lossless PNG frame with its timestamp in `folder`."""
        self.folder, self.frames, self.cdp = folder, [], page.context.new_cdp_session(page)
        folder.mkdir(parents=True, exist_ok=True)
        self.cdp.on("Page.screencastFrame", self._frame)
        self.cdp.send("Page.startScreencast", {"format": "png", "maxWidth": VIEW["width"], "maxHeight": VIEW["height"], "everyNthFrame": 1})

    def _frame(self, ev: dict) -> None:
        """Save one screencast frame and acknowledge it so Chrome sends the next."""
        f = self.folder / f"{len(self.frames):05d}.png"
        f.write_bytes(base64.b64decode(ev["data"]))
        self.frames.append((ev["metadata"]["timestamp"], f))
        self.cdp.send("Page.screencastFrameAck", {"sessionId": ev["sessionId"]})

    def stop(self, start: float, end: float) -> Path:
        """Stop the screencast and write an ffmpeg concat list of the frames between the wall-clock times `start` and `end`, each shown until the next one."""
        self.cdp.send("Page.stopScreencast")
        shots = [(t, f) for t, f in self.frames if t <= end]
        first = max([i for i, (t, _) in enumerate(shots) if t <= start] or [0])
        shots = shots[first:]
        lines = []
        for i, (t, f) in enumerate(shots):
            nxt = shots[i + 1][0] if i + 1 < len(shots) else end
            lines += [f"file '{f.as_posix()}'", f"duration {max(nxt - max(t, start), 0.001):.3f}"]
        lines.append(f"file '{shots[-1][1].as_posix()}'")
        out = self.folder / "frames.txt"
        out.write_text("\n".join(lines) + "\n")
        return out


def to_gif(frames: Path, gif: Path) -> None:
    """Encode the ffmpeg concat list `frames` as a looping 960 px, 12 fps GIF with a generated palette."""
    pal = frames.with_name("pal.png")
    vf = "fps=12,scale=960:-1:flags=lanczos"
    cut = ["-f", "concat", "-safe", "0", "-i", str(frames)]
    subprocess.run([FFMPEG, "-y", "-loglevel", "error", *cut, "-vf", f"{vf},palettegen=max_colors=256:stats_mode=full", str(pal)], check=True)
    subprocess.run([FFMPEG, "-y", "-loglevel", "error", *cut, "-i", str(pal), "-lavfi", f"{vf}[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle",
                    "-loop", "0", str(gif)], check=True)


def main() -> None:
    """Record the hero GIF: a person groups two places in one comment and sends it, the agent works on it and the screen updates."""
    tmp = Path(tempfile.mkdtemp(prefix="anyfeedback-media-"))
    env = dict({k: v for k, v in os.environ.items() if not k.startswith("CLAUDE")}, ANYFEEDBACK_HOME=str(tmp / "home"), ANYFEEDBACK_PORT=str(free_port()))
    work = tmp / "screens"
    work.mkdir()
    (work / "customers.html").write_text(screen(badges=False), encoding="utf-8")
    try:
        canvas = cli(env, "open", "--title", "Acme CRM · Customers", "--chat", "demo-chat", "--label", "customers")
        board = cli(env, "publish", "--canvas", canvas["id"], "--label", "Customers · list", "--file", str(work / "customers.html"), "--width", "1000", "--height", "520")
        with sync_playwright() as p:
            browser = p.chromium.launch()
            ctx = browser.new_context(viewport=VIEW, color_scheme="light")
            page = ctx.new_page()
            threading.Thread(target=agent, args=(env, work, canvas["id"], board["id"]), daemon=True).start()
            page.goto(canvas["url"])
            frame = page.frame_locator(f'iframe[data-artboard="{board["id"]}"]')
            frame.locator("th.sh").wait_for()
            page.wait_for_timeout(2500)
            cur = Cursor(page)
            cast = Screencast(page, tmp / "frames")
            page.wait_for_timeout(300)
            begin = time.time()
            page.wait_for_timeout(600)
            cur.to(page.locator("#t-com"), 800)
            cur.keys("C")
            page.keyboard.press("KeyC")
            page.wait_for_timeout(900)
            cur.keys("Shift + click")
            page.keyboard.down("Shift")
            cur.to(frame.locator("th.sh"), 900)
            cur.click()
            page.wait_for_timeout(400)
            cur.to(frame.locator("td.st").nth(1), 700)
            cur.click()
            page.wait_for_timeout(400)
            page.keyboard.up("Shift")
            cur.keys("")
            box = page.locator(".composer textarea")
            box.wait_for()
            page.wait_for_timeout(300)
            box.press_sequentially("Show the status as colored badges", delay=30)
            page.wait_for_timeout(400)
            cur.keys("Ctrl + Enter")
            box.press("Control+Enter")
            page.wait_for_timeout(900)
            cur.keys("")
            cur.move(1180, 640, 900)
            page.locator(".pin.ok").first.wait_for(state="attached", timeout=30000)
            page.wait_for_timeout(5500)
            end = time.time()
            frames = cast.stop(begin, end)
            ctx.close()
            browser.close()
        to_gif(frames, OUT)
        print(OUT, f"{OUT.stat().st_size / 1024:.0f} KB", f"{end - begin:.1f} s")
    finally:
        try:
            pid = json.loads((tmp / "home" / "server.json").read_text())["pid"]
            os.kill(pid, 15)
        except (OSError, ValueError, KeyError):
            pass
        if not os.environ.get("KEEP"):
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
