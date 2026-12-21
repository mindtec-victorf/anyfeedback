import json
import os
import sys
from collections import Counter
from pathlib import Path

import pytest

TIMES = Path(__file__).with_name("times.json")
ran: dict[str, float] = {}


def split(ids: list[str], times: dict[str, float], parts: int) -> list[set[str]]:
    """Return `parts` sets that hold each of `ids` once, giving the longest tests first to the part with the least time so far; a
    test without a time in `times` counts as the average one."""
    usual = sum(times.values()) / len(times) if times else 1.0
    out, load = [set() for _ in range(parts)], [0.0] * parts
    for i in sorted(ids, key=lambda x: (-times.get(x, usual), x)):
        n = load.index(min(load))
        out[n].add(i)
        load[n] += times.get(i, usual)
    return out


def pytest_collection_modifyitems(config: pytest.Config, items: list[pytest.Item]) -> None:
    """Keep only the tests of part SUITE_PART (from 1) of SUITE_PARTS, in their order, split by the times in times.json."""
    times = json.loads(TIMES.read_text(encoding="utf-8")) if TIMES.exists() else {}
    mine = split([i.nodeid for i in items], times, int(os.environ["SUITE_PARTS"]))[int(os.environ["SUITE_PART"]) - 1]
    config.hook.pytest_deselected(items=[i for i in items if i.nodeid not in mine])
    items[:] = [i for i in items if i.nodeid in mine]


def pytest_runtest_logreport(report: pytest.TestReport) -> None:
    """Add the seconds of each phase of a test (setup, call, teardown) to its total."""
    ran[report.nodeid] = round(ran.get(report.nodeid, 0) + report.duration, 2)


def pytest_sessionfinish() -> None:
    """Write the seconds of every test that ran, {id: seconds}, to the file SUITE_OUT."""
    Path(os.environ["SUITE_OUT"]).write_text(json.dumps(ran, indent=0), encoding="utf-8")


def problems(files: list[dict[str, float]], parts: int, listed: list[str]) -> list[str]:
    """Return what keeps `files`, the tests each part ran, from being the suite `listed` run once: a wrong number of parts, and
    every test that is missing, repeated or not listed."""
    out = [] if len(files) == parts else [f"{len(files)} parts instead of {parts}"]
    count, want = Counter(i for f in files for i in f), set(listed)
    out += [f"missing: {i}" for i in sorted(want - set(count))]
    out += [f"repeated: {i}" for i, n in sorted(count.items()) if n > 1]
    return out + [f"not listed: {i}" for i in sorted(set(count) - want)]


def main() -> int:
    """Run the command in the arguments. `check <folder> <parts> <list> <system>...` compares the part-*.json files that
    <folder>/<system> holds for each system with the tests in <list>, the output of `pytest --collect-only -q`, prints what differs
    and returns 1 when a system did not run each test exactly once. `times <folder>` joins the part-*.json files of one system in
    times.json, which the split reads."""
    folder = Path(sys.argv[2])
    read = lambda d: [json.loads(f.read_text(encoding="utf-8")) for f in sorted(d.rglob("part-*.json"))]
    if sys.argv[1] == "times":
        TIMES.write_text(json.dumps({k: v for f in read(folder) for k, v in f.items()}, indent=0, sort_keys=True) + "\n", encoding="utf-8", newline="\n")
        return 0
    listed, bad = [x.strip() for x in Path(sys.argv[4]).read_text(encoding="utf-8").splitlines() if "::" in x], not sys.argv[5:]
    for system in sys.argv[5:]:
        files = read(folder / system)
        wrong = problems(files, int(sys.argv[3]), listed)
        print(f"{system}: {len(listed)} listed, {' + '.join(str(len(f)) for f in files)} = {sum(map(len, files))} ran, in {[round(sum(f.values())) for f in files]} s")
        print("\n".join(wrong) or "each test ran once")
        bad = bad or bool(wrong) or not listed
    return int(bad)


if __name__ == "__main__":
    sys.exit(main())
