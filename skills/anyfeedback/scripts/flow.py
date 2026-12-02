import json
import os
import re
import threading
from collections.abc import Callable
from pathlib import Path

ID = re.compile(r"^[a-z0-9][a-z0-9-]{0,62}$")
MAX_HTML = 20 * 1024 * 1024
WRITE = threading.Lock()


def _file(root: Path, rel: object) -> Path:
    """Return the resolved path of the HTML file `rel` inside the flow folder `root`; raise ValueError when `rel` is not a relative path, points outside `root`, does not exist or is larger than MAX_HTML."""
    if not isinstance(rel, str) or not rel.strip():
        raise ValueError(f"screen file must be a relative path: {rel!r}")
    if re.match(r"^([a-zA-Z]:)?[\\/]", rel) or re.match(r"^[a-zA-Z]:", rel):
        raise ValueError(f"screen file outside the flow folder: {rel}")
    p = (root / rel).resolve()
    if not p.is_relative_to(root):
        raise ValueError(f"screen file outside the flow folder: {rel}")
    if not p.is_file():
        raise ValueError(f"screen file missing: {rel}")
    if p.stat().st_size > MAX_HTML:
        raise ValueError(f"screen file larger than 20 MB: {rel}")
    return p


def resolve(folder: str | Path, rel: str) -> Path:
    """Return the resolved path of the file `rel` (a path relative to `folder`, with / separators) when it is a file inside
    `folder` of at most MAX_HTML bytes; raise KeyError otherwise, including for paths that climb out of `folder`."""
    root = Path(folder).resolve()
    p = (root / rel).resolve()
    if not p.is_relative_to(root) or p == root or not p.is_file() or p.stat().st_size > MAX_HTML:
        raise KeyError(rel)
    return p


def _assets_mtime(root: Path) -> int:
    """Return the newest modification time in ns of the files under `root` that are neither HTML nor flow.json (stylesheets,
    images, fonts shared by the screens), or 0 when there are none."""
    return max((p.stat().st_mtime_ns for p in root.rglob("*")
                if p.is_file() and p.suffix.lower() not in (".html", ".htm") and not p.name.startswith((".flow.json", "flow.json"))), default=0)


def _id(value: object, seen: set[str], what: str) -> str:
    """Return `value` as an id of `what` after checking it matches ID and is not in `seen`, adding it to `seen`; raise ValueError otherwise."""
    if not isinstance(value, str) or not ID.match(value):
        raise ValueError(f"{what} id must match {ID.pattern}: {value!r}")
    if value in seen:
        raise ValueError(f"duplicate {what} id: {value}")
    seen.add(value)
    return value


def _size(value: object, default: int) -> int:
    """Return `value` as a positive pixel size, or `default` when it is missing; raise ValueError when it is not a positive integer."""
    if value is None:
        return default
    if not isinstance(value, int) or isinstance(value, bool) or value <= 0:
        raise ValueError(f"width and height must be positive integers: {value!r}")
    return value


def _coord(value: object) -> float | None:
    """Return `value` as a world coordinate, or None when it is missing; raise ValueError when it is not a number."""
    if value is None:
        return None
    if not isinstance(value, (int, float)) or isinstance(value, bool):
        raise ValueError(f"x and y must be numbers: {value!r}")
    return value


def load(folder: str | Path) -> dict:
    """Read and validate `folder`/flow.json (version 1) and return {"title", "screens", "edges", "files"}. `screens` lists every
    screen followed by its variants as {id, label, path, width, height, x, y, group, state, rev}: `path` is the file's path
    inside the folder with / separators; `x` and `y` are the position set in
    flow.json, or None to let the canvas lay it out; a variant has `group` set to its screen id and
    takes the screen's size unless it sets its own; in a screen with variants, the version named by `chosen` (the screen itself when
    absent) is "chosen" and the others "archived", and a screen without variants is "active"; `rev` is the newest modification time,
    in milliseconds, of the screen's file and of the folder's other files (stylesheets, images), so a change to a shared asset
    raises the rev of every screen. `edges` lists {id, from, to, label, logic, from_selector} between screens. `files` maps every screen and variant
    id to its resolved HTML path. Raise ValueError naming the problem when the file is missing or is not JSON, when an id is invalid
    or repeated, when a file lies outside the folder, is missing or is larger than 20 MB, when `chosen` names no version of its
    screen, or when an edge names a screen that does not exist."""
    root = Path(folder).resolve()
    try:
        data = json.loads((root / "flow.json").read_text(encoding="utf-8"))
    except OSError as e:
        raise ValueError(f"cannot read flow.json: {e}") from e
    except json.JSONDecodeError as e:
        raise ValueError(f"flow.json is not valid JSON: {e}") from e
    if not isinstance(data, dict) or data.get("version") != 1:
        raise ValueError("flow.json version must be 1")
    seen: set[str] = set()
    screens, files, heads = [], {}, set()
    assets = _assets_mtime(root)
    for s in data.get("screens") or []:
        sid = _id(s.get("id"), seen, "screen")
        heads.add(sid)
        width, height = _size(s.get("width"), 1440), _size(s.get("height"), 900)
        variants = s.get("variants") or []
        chosen = s.get("chosen") or sid
        versions = [(sid, s, None)] + [(_id(v.get("id"), seen, "variant"), v, sid) for v in variants]
        if chosen not in [v[0] for v in versions]:
            raise ValueError(f"chosen {chosen!r} is not a version of screen {sid}")
        for vid, v, group in versions:
            files[vid] = _file(root, v.get("file"))
            screens.append({"id": vid, "label": str(v.get("label") or vid), "path": files[vid].relative_to(root).as_posix(), "width": _size(v.get("width"), width),
                            "height": _size(v.get("height"), height), "x": _coord(v.get("x")), "y": _coord(v.get("y")), "group": group,
                            "state": ("chosen" if vid == chosen else "archived") if variants else "active",
                            "rev": max(files[vid].stat().st_mtime_ns, assets) // 1_000_000})
    edges, eseen = [], set()
    for e in data.get("edges") or []:
        eid = _id(e.get("id"), eseen, "edge")
        for end in ("from", "to"):
            if e.get(end) not in heads:
                raise ValueError(f"edge {eid} points to a screen that does not exist: {e.get(end)!r}")
        edges.append({"id": eid, "from": e["from"], "to": e["to"], "label": str(e.get("label") or ""),
                      "logic": str(e.get("logic") or ""), "from_selector": str(e.get("from_selector") or "")})
    return {"title": str(data.get("title") or root.name), "screens": screens, "edges": edges, "files": files}


def _rewrite(folder: str | Path, version_id: str, change: Callable[[dict, dict], None]) -> None:
    """Apply `change(screen, version)` to the screen holding version `version_id` (the screen itself or one of its variants) and
    to that version in `folder`/flow.json, keeping every other field, by writing a temporary file and renaming it over flow.json
    under a process-wide lock; raise KeyError when flow.json has no such version and ValueError when it cannot be read as JSON."""
    path = Path(folder) / "flow.json"
    with WRITE:
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as e:
            raise ValueError(f"cannot read flow.json: {e}") from e
        found = next(((s, v) for s in data.get("screens") or [] for v in [s, *(s.get("variants") or [])] if v.get("id") == version_id), None)
        if found is None:
            raise KeyError(version_id)
        change(*found)
        tmp = path.with_name(f".flow.json.{os.getpid()}.tmp")
        tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        os.replace(tmp, path)


def unplace(folder: str | Path) -> None:
    """Remove `x` and `y` from every screen and variant in `folder`/flow.json, so the canvas lays them all out again, keeping every
    other field, with the same atomic write as `place`; raise ValueError when flow.json cannot be read as JSON."""
    path = Path(folder) / "flow.json"
    with WRITE:
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as e:
            raise ValueError(f"cannot read flow.json: {e}") from e
        for s in data.get("screens") or []:
            for v in [s, *(s.get("variants") or [])]:
                v.pop("x", None)
                v.pop("y", None)
        tmp = path.with_name(f".flow.json.{os.getpid()}.tmp")
        tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        os.replace(tmp, path)


def place(folder: str | Path, version_id: str, x: float, y: float) -> None:
    """Set the `x` and `y` of the screen or variant `version_id` in `folder`/flow.json, keeping every other field, by writing a
    temporary file and renaming it over flow.json under a process-wide lock; raise KeyError when flow.json has no such version and
    ValueError when flow.json cannot be read as JSON."""
    _rewrite(folder, version_id, lambda s, v: v.update(x=x, y=y))


def resize(folder: str | Path, version_id: str, width: int) -> None:
    """Set the `width` of the screen or variant `version_id` in `folder`/flow.json, keeping every other field, with the same atomic
    write as `place`; raise KeyError when flow.json has no such version and ValueError when it cannot be read as JSON."""
    _rewrite(folder, version_id, lambda s, v: v.update(width=width))


def choose(folder: str | Path, version_id: str) -> None:
    """Make `version_id` the chosen version of its screen in `folder`/flow.json by setting the screen's `chosen`, keeping every
    other field, with the same atomic write as `place`; raise KeyError when flow.json has no such version or its screen has no
    variants, and ValueError when flow.json cannot be read as JSON."""
    def change(screen: dict, version: dict) -> None:
        if not screen.get("variants"):
            raise KeyError(version_id)
        screen["chosen"] = version_id
    _rewrite(folder, version_id, change)


def signature(folder: str | Path) -> tuple[int, int]:
    """Return (newest modification time in ns, file count) over every file under `folder`, so any change to the flow, its screens
    or their shared assets shows as a different value; (0, 0) when the folder cannot be read."""
    root = Path(folder)
    try:
        times = [p.stat().st_mtime_ns for p in root.rglob("*") if p.is_file()]
    except OSError:
        return (0, 0)
    return (max(times, default=0), len(times))
