import argparse
import json
import os
import re
import shutil
import subprocess
from concurrent.futures import ThreadPoolExecutor
import sys
from pathlib import Path

ID = re.compile(r"^[a-z0-9][a-z0-9-]{0,62}$")
MIN_ANYFEEDBACK = (1, 1, 0)
KINDS = ("request", "server", "service", "queue", "worker", "db", "external")


class Fail(Exception):
    pass


def _version(text: str) -> tuple[int, ...]:
    """Return the numeric parts of a version string such as "1.1.0" as a tuple, ignoring anything that is not a digit group."""
    return tuple(int(x) for x in re.findall(r"\d+", text)[:3])


def anyfeedback_cli() -> Path:
    """Return the path of the AnyFeedback CLI (anyfeedback.py) to use: `ANYFEEDBACK_CLI` when set, otherwise the one of the plugin
    this skill ships in (skills/anyfeedback beside skills/flow), otherwise the newest AnyFeedback plugin installed under
    ~/.claude/plugins/cache; raise Fail when none is found or its plugin.json reports a version below 1.1.0."""
    env = os.environ.get("ANYFEEDBACK_CLI")
    own = Path(__file__).resolve().parents[2] / "anyfeedback" / "scripts" / "anyfeedback.py"
    found = [Path(env)] if env else [own] if own.is_file() else sorted(Path.home().glob(".claude/plugins/cache/*/anyfeedback/*/skills/anyfeedback/scripts/anyfeedback.py"))
    best: tuple[tuple[int, ...], Path] | None = None
    for cli in found:
        meta = cli.parents[3] / ".claude-plugin" / "plugin.json"
        try:
            v = _version(json.loads(meta.read_text(encoding="utf-8"))["version"])
        except (OSError, ValueError, KeyError):
            continue
        if cli.is_file() and (best is None or v > best[0]):
            best = (v, cli)
    if best is None or best[0] < MIN_ANYFEEDBACK:
        raise Fail("AnyFlow needs the AnyFeedback plugin 1.1.0 or newer: /plugin install anyfeedback "
                   "(from github.com/mindtec-victorf/anyfeedback), or set ANYFEEDBACK_CLI to its anyfeedback.py")
    return best[1]


def _engine(*args: str) -> dict:
    """Run the AnyFeedback CLI with `args` and return its JSON answer; raise Fail with its error when it fails."""
    r = subprocess.run([sys.executable, str(anyfeedback_cli()), *args], check=False, capture_output=True, text=True, encoding="utf-8")
    try:
        out = json.loads(r.stdout.strip().splitlines()[-1])
    except (IndexError, ValueError):
        raise Fail((r.stderr or r.stdout).strip() or f"anyfeedback {args[0]} failed")
    if r.returncode or "error" in out:
        raise Fail(out.get("message") or out.get("error") or f"anyfeedback {args[0]} failed")
    return out


def _id(value: str, what: str) -> str:
    """Return `value` when it is a valid id (lowercase letters, digits and hyphens, at most 63 characters); raise Fail otherwise."""
    if not ID.match(value):
        raise Fail(f"{what} id must match {ID.pattern}: {value!r}")
    return value


def _read(folder: Path) -> dict:
    """Return the parsed flow.json of `folder`; raise Fail when it is missing or is not valid JSON."""
    try:
        return json.loads((folder / "flow.json").read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise Fail(f"no flow.json in {folder}; run init first")
    except ValueError as e:
        raise Fail(f"flow.json is not valid JSON: {e}")


def _write(folder: Path, data: dict) -> None:
    """Write `data` as `folder`/flow.json through a temporary file renamed over it, so readers never see a partial file."""
    tmp = folder / f".flow.json.{os.getpid()}.tmp"
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, folder / "flow.json")


def _versions(data: dict) -> list[dict]:
    """Return every screen and variant of the flow `data`, each screen followed by its variants."""
    return [v for s in data.get("screens") or [] for v in [s, *(s.get("variants") or [])]]


def _place(folder: Path, sub: str, vid: str, file: str | None, url: str | None, args: argparse.Namespace) -> str:
    """Put the HTML of version `vid` at `folder`/`sub`/`vid`.html, copied from `file` or frozen from `url` by AnyFeedback's snapshot
    (with the folder's shared/ stylesheet folder and the `before`, `state`, `click` and `wait` options), and return its path
    relative to `folder` with / separators; raise Fail when the file is missing or the snapshot fails."""
    rel = f"{sub}/{vid}.html"
    out = folder / rel
    out.parent.mkdir(parents=True, exist_ok=True)
    if file:
        src = Path(file)
        if not src.is_file():
            raise Fail(f"file not found: {file}")
        if src.resolve() != out.resolve():
            shutil.copyfile(src, out)
    else:
        opts = ["--url", url, "--out", str(out), "--width", str(args.width), "--css-dir", str(folder / "shared")]
        for b in args.before:
            opts += ["--before", b]
        for c in args.click:
            opts += ["--click", c]
        if args.state:
            opts += ["--state", args.state]
        if args.wait:
            opts += ["--wait", args.wait]
        _engine("snapshot", *opts)
    return rel


def _source(url: str | None, args: argparse.Namespace) -> dict:
    """Return how a version frozen from `url` was taken, for `refresh`: the url, the width and the before, click, state and wait
    options that were given; an empty dict for a version copied from a file."""
    if not url:
        return {}
    src = {"url": url, "width": args.width}
    for k in ("before", "click", "state", "wait"):
        v = getattr(args, k, None)
        if v:
            src[k] = v
    return {"source": src}


def refresh(folder: Path, only: str | None) -> dict:
    """Freeze again every screen and variant of the flow in `folder` that was taken from a URL (only version `only` when given),
    with the options it was first taken with, up to four at a time, and return {refreshed: [ids], failed: [{id, error}]} in the
    order of flow.json; a version that fails keeps its old file. Raise Fail when `only` names no version taken from a URL."""
    data = _read(folder)
    todo = [v for v in _versions(data) if v.get("source") and (only is None or v.get("id") == only)]
    if only is not None and not todo:
        raise Fail(f"no version {only!r} taken from a URL")

    def one(v: dict) -> str | None:
        """Freeze version `v` again into its file and return None, or return the error and leave its file as it was."""
        src = v["source"]
        ns = argparse.Namespace(width=src.get("width", 1440), before=src.get("before", []), click=src.get("click", []), state=src.get("state"), wait=src.get("wait"))
        sub, name = v["file"].rsplit("/", 1)
        tmp = name[:-5] + ".refresh"
        try:
            _place(folder, sub, tmp, None, src["url"], ns)
        except Fail as e:
            return str(e)
        (folder / sub / f"{tmp}.html").replace(folder / v["file"])
        return None

    with ThreadPoolExecutor(max_workers=4) as pool:
        errors = list(pool.map(one, todo))
    return {"refreshed": [v["id"] for v, e in zip(todo, errors) if e is None],
            "failed": [{"id": v["id"], "error": e} for v, e in zip(todo, errors) if e is not None]}


def init(folder: Path, title: str) -> dict:
    """Create `folder` with an empty flow.json titled `title` and return {flow, title}; raise Fail when it already has a flow.json."""
    if (folder / "flow.json").exists():
        raise Fail(f"{folder} already has a flow.json")
    folder.mkdir(parents=True, exist_ok=True)
    _write(folder, {"version": 1, "title": title, "screens": [], "edges": []})
    return {"flow": str(folder.resolve()), "title": title}


def add_screen(folder: Path, sid: str, label: str, file: str | None, url: str | None, args: argparse.Namespace) -> dict:
    """Add screen `sid` labelled `label` to the flow in `folder`, its HTML in screens/`sid`.html (see _place), with the given width and
    height, and return the new screen; raise Fail for an invalid or taken id."""
    data = _read(folder)
    if any(v.get("id") == _id(sid, "screen") for v in _versions(data)):
        raise Fail(f"id {sid!r} is taken")
    screen = {"id": sid, "label": label, "file": _place(folder, "screens", sid, file, url, args), "width": args.width, "height": args.height, **_source(url, args)}
    data.setdefault("screens", []).append(screen)
    _write(folder, data)
    return screen


def add_variant(folder: Path, screen_id: str, vid: str, label: str, file: str | None, url: str | None, args: argparse.Namespace) -> dict:
    """Add variant `vid` labelled `label` to screen `screen_id` of the flow in `folder`, its HTML in variants/`vid`.html (see _place),
    and return it; the screen itself stays the chosen version until someone chooses another; raise Fail for an unknown screen or
    an invalid or taken id."""
    data = _read(folder)
    screen = next((s for s in data.get("screens") or [] if s.get("id") == screen_id), None)
    if screen is None:
        raise Fail(f"no screen {screen_id!r}")
    if any(v.get("id") == _id(vid, "variant") for v in _versions(data)):
        raise Fail(f"id {vid!r} is taken")
    variant = {"id": vid, "label": label, "file": _place(folder, "variants", vid, file, url, args), **_source(url, args)}
    screen.setdefault("variants", []).append(variant)
    _write(folder, data)
    return variant


def add_edge(folder: Path, src: str, dst: str, label: str, logic: str | None, selector: str | None, eid: str | None, color: str | None = None) -> dict:
    """Add an arrow from screen or decision `src` to screen or decision `dst` to the flow in `folder` and return it: id `eid` or
    "<src>-<dst>" (with -2, -3… when taken), `label` shown on hover, optional `logic` (the condition) and `selector` (the element of
    the source screen it leaves from); raise Fail when an end is unknown or the id is invalid or taken."""
    data = _read(folder)
    screens = {s.get("id") for s in data.get("screens") or []} | {d.get("id") for d in data.get("decisions") or []}
    for s in (src, dst):
        if s not in screens:
            raise Fail(f"no screen or decision {s!r}")
    taken = {e.get("id") for e in data.get("edges") or []}
    if eid:
        if _id(eid, "edge") in taken:
            raise Fail(f"edge id {eid!r} is taken")
    else:
        eid, n = f"{src}-{dst}", 2
        while eid in taken:
            eid, n = f"{src}-{dst}-{n}", n + 1
    edge = {"id": eid, "from": src, "to": dst, "label": label}
    if logic:
        edge["logic"] = logic
    if color:
        edge["color"] = color
    if selector:
        edge["from_selector"] = selector
    data.setdefault("edges", []).append(edge)
    _write(folder, data)
    return edge


def add_decision(folder: Path, did: str, label: str, src: str, selector: str | None) -> dict:
    """Add a decision to the flow in `folder` and return it: a diamond where the flow splits, drawn after screen `src` (leaving
    from the element `selector` when given) with the question `label` (at most 120 characters). Its id shares the namespace of the
    screens; the branches are arrows added with `add_edge` from the decision. Raise Fail when the screen is unknown or the id is
    invalid or taken."""
    data = _read(folder)
    screens = {s.get("id") for s in data.get("screens") or []}
    if src not in screens:
        raise Fail(f"no screen {src!r}")
    if _id(did, "decision") in screens | {d.get("id") for d in data.get("decisions") or []}:
        raise Fail(f"id {did!r} is taken")
    d = {"id": did, "label": label[:120], "from": src}
    if selector:
        d["from_selector"] = selector
    data.setdefault("decisions", []).append(d)
    _write(folder, data)
    return d


def _backend(data: dict) -> dict:
    """Return the `backend` section of the flow `data`, creating it with empty nodes, wires and steps when missing."""
    b = data.setdefault("backend", {})
    for key in ("nodes", "wires", "steps"):
        b.setdefault(key, [])
    return b


def add_node(folder: Path, nid: str, kind: str, title: str, rows: list[str], code: str | None, join: str | None = None) -> dict:
    """Add the back-end node `nid` of `kind` (one of KINDS) titled `title` to the flow in `folder` and return it: each item of `rows`
    is "key=value" and becomes a [key, value] pair, and `code` is shown in monospace; raise Fail for an unknown kind, a row without
    "=", or an invalid or taken id. `join` says how the node waits for its incoming wires: "all" of them or "any" one."""
    if kind not in KINDS:
        raise Fail(f"kind must be one of {', '.join(KINDS)}: {kind!r}")
    if any("=" not in r for r in rows):
        raise Fail("each --row must be key=value")
    data = _read(folder)
    b = _backend(data)
    if any(n.get("id") == _id(nid, "node") for n in b["nodes"]):
        raise Fail(f"node id {nid!r} is taken")
    node = {"id": nid, "kind": kind, "title": title, "rows": [r.split("=", 1) for r in rows]}
    if code:
        node["code"] = code
    if join:
        node["join"] = join
    b["nodes"].append(node)
    _write(folder, data)
    return node


def add_wire(folder: Path, src: str, dst: str, label: str, step: int | None, wid: str | None, color: str | None = None) -> dict:
    """Add a back-end wire from node `src` to node `dst` to the flow in `folder` and return it: id `wid` or "<src>-<dst>" (with -2,
    -3… when taken), `label` shown on it and `step` the number (from 1) of the step it belongs to; raise Fail when a node is
    unknown, the step is below 1 or the id is invalid or taken."""
    data = _read(folder)
    b = _backend(data)
    nodes = {n.get("id") for n in b["nodes"]}
    for n in (src, dst):
        if n not in nodes:
            raise Fail(f"no node {n!r}")
    if step is not None and step < 1:
        raise Fail("--step must be 1 or more")
    taken = {w.get("id") for w in b["wires"]}
    if wid:
        if _id(wid, "wire") in taken:
            raise Fail(f"wire id {wid!r} is taken")
    else:
        wid, n = f"{src}-{dst}", 2
        while wid in taken:
            wid, n = f"{src}-{dst}-{n}", n + 1
    wire = {"id": wid, "from": src, "to": dst, "label": label}
    if step is not None:
        wire["step"] = step
    if color:
        wire["color"] = color
    b["wires"].append(wire)
    _write(folder, data)
    return wire


def add_step(folder: Path, title: str, text: str) -> dict:
    """Append a step titled `title` explaining `text` to the back-end steps of the flow in `folder` and return it with its
    `number` (from 1), the value wires of that step carry in `step`."""
    data = _read(folder)
    steps = _backend(data)["steps"]
    steps.append({"title": title, "text": text})
    _write(folder, data)
    return {"number": len(steps), "title": title, "text": text}


def check(folder: Path) -> dict:
    """Validate the flow in `folder` with AnyFeedback's own loader (unique valid ids, arrows between existing screens, files inside
    the folder and at most 20 MB, `chosen` naming a version) and return {ok, screens, edges}; raise Fail with the first problem."""
    sys.path.insert(0, str(anyfeedback_cli().parent))
    import flow
    try:
        loaded = flow.load(folder)
    except (ValueError, KeyError, OSError) as e:
        raise Fail(f"invalid flow: {e}")
    return {"ok": True, "screens": len(loaded["screens"]), "edges": len(loaded["edges"])}


def main(argv: list[str] | None = None) -> int:
    """Parse `argv` (init, add-screen, add-variant, add-edge, add-node, add-wire, add-step, check, refresh or open), run the verb, print its answer as one JSON line and
    return 0; on a Fail, print {"error": message} and return 1."""
    ap = argparse.ArgumentParser(prog="anyflow", description="Build a flow folder and open it on an AnyFeedback canvas.")
    sub = ap.add_subparsers(dest="verb", required=True)
    s = sub.add_parser("init", help="create a flow folder with an empty flow.json")
    s.add_argument("--flow", required=True); s.add_argument("--title", required=True)
    for name, extra in (("add-screen", "screen"), ("add-variant", "variant")):
        s = sub.add_parser(name, help=f"add a {extra}, copied from --file or frozen from --url with AnySnap")
        s.add_argument("--flow", required=True); s.add_argument("--id", required=True); s.add_argument("--label", required=True)
        if extra == "variant":
            s.add_argument("--screen", required=True)
        g = s.add_mutually_exclusive_group(required=True); g.add_argument("--file"); g.add_argument("--url")
        s.add_argument("--width", type=int, default=1440); s.add_argument("--height", type=int, default=900)
        s.add_argument("--before", action="append", default=[]); s.add_argument("--state"); s.add_argument("--wait")
        s.add_argument("--click", action="append", default=[])
    s = sub.add_parser("add-edge", help="add an arrow between two screens")
    s.add_argument("--flow", required=True); s.add_argument("--from", dest="src", required=True); s.add_argument("--to", dest="dst", required=True)
    s.add_argument("--label", required=True); s.add_argument("--logic"); s.add_argument("--selector"); s.add_argument("--id")
    s.add_argument("--color", help="fixed color of this arrow, #rgb or #rrggbb")
    s = sub.add_parser("add-decision", help="add a decision diamond after a screen; its branches are arrows from it (add-edge --from <decision>)")
    s.add_argument("--flow", required=True); s.add_argument("--id", required=True); s.add_argument("--label", required=True)
    s.add_argument("--from", dest="src", required=True); s.add_argument("--selector")
    s = sub.add_parser("add-node", help="add a back-end node (request, server, service, queue, worker, db or external)")
    s.add_argument("--flow", required=True); s.add_argument("--id", required=True); s.add_argument("--kind", required=True, choices=KINDS)
    s.add_argument("--title", required=True); s.add_argument("--row", action="append", default=[], help="key=value, repeatable"); s.add_argument("--code")
    s.add_argument("--join", choices=("all", "any"), help="the node waits for all incoming wires (AND) or any one (OR)")
    s = sub.add_parser("add-wire", help="add a back-end wire between two nodes")
    s.add_argument("--flow", required=True); s.add_argument("--from", dest="src", required=True); s.add_argument("--to", dest="dst", required=True)
    s.add_argument("--label", default=""); s.add_argument("--step", type=int); s.add_argument("--id")
    s.add_argument("--color", help="fixed color of this wire, #rgb or #rrggbb")
    s = sub.add_parser("add-step", help="append a step to the back-end step-by-step")
    s.add_argument("--flow", required=True); s.add_argument("--title", required=True); s.add_argument("--text", default="")
    s = sub.add_parser("refresh", help="freeze again the screens and variants taken from a URL")
    s.add_argument("--flow", required=True); s.add_argument("--id", help="only this screen or variant")
    s = sub.add_parser("check", help="validate flow.json and its files")
    s.add_argument("--flow", required=True)
    s = sub.add_parser("open", help="open the flow on an AnyFeedback canvas linked to a chat and print its URL")
    s.add_argument("--flow", required=True); s.add_argument("--chat", required=True); s.add_argument("--label", default="")
    s.add_argument("--file", default="", help="id of the AnyFeedback file the canvas joins when it is new (default: this chat's file)")
    a = ap.parse_args(argv)
    folder = Path(a.flow)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    try:
        if a.verb == "init":
            out = init(folder, a.title)
        elif a.verb == "add-screen":
            out = add_screen(folder, a.id, a.label, a.file, a.url, a)
        elif a.verb == "add-variant":
            out = add_variant(folder, a.screen, a.id, a.label, a.file, a.url, a)
        elif a.verb == "add-edge":
            out = add_edge(folder, a.src, a.dst, a.label, a.logic, a.selector, a.id, a.color)
        elif a.verb == "add-decision":
            out = add_decision(folder, a.id, a.label, a.src, a.selector)
        elif a.verb == "add-node":
            out = add_node(folder, a.id, a.kind, a.title, a.row, a.code, a.join)
        elif a.verb == "add-wire":
            out = add_wire(folder, a.src, a.dst, a.label, a.step, a.id, a.color)
        elif a.verb == "add-step":
            out = add_step(folder, a.title, a.text)
        elif a.verb == "check":
            out = check(folder)
        elif a.verb == "refresh":
            out = refresh(folder, a.id)
        else:
            check(folder)
            out = _engine("open", "--flow", str(folder.resolve()), "--chat", a.chat, "--label", a.label, *(["--file", a.file] if a.file else []))
    except Fail as e:
        print(json.dumps({"error": str(e)}, ensure_ascii=False))
        return 1
    print(json.dumps(out, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
