import re
from pathlib import Path

SKILLS = Path(__file__).resolve().parents[2]
SOURCE = SKILLS.parent / "src" / "cli.rs"
DOCS = sorted([*(SKILLS / "anyfeedback").glob("*.md"), *(SKILLS / "anyfeedback" / "references").glob("*.md"), SKILLS / "flow" / "SKILL.md"])
FOREIGN = {"--remote-debugging-port"}


def body(text: str, start: int) -> str:
    """Return the text between the brace at `start` and the one that closes it, braces inside strings left out of the count."""
    depth, quoted, i = 0, False, start
    while True:
        c = text[i]
        if quoted and c == "\\":
            i += 1
        elif c == '"':
            quoted = not quoted
        elif not quoted and c in "{}":
            depth += 1 if c == "{" else -1
            if depth == 0:
                return text[start + 1:i]
        i += 1


def options(fields: str) -> dict[str, set[str]]:
    """Return the options the Rust fields `fields` declare, each with the values it accepts, an empty set when any goes."""
    out = {}
    for m in re.finditer(r"#\[arg\((long.*?)\)\]\s*(?:pub )?(\w+):", fields, re.S):
        named, values = re.search(r'long = "([^"]+)"', m[1]), re.search(r"value_parser = \[([^\]]*)\]", m[1])
        out["--" + (named[1] if named else m[2].replace("_", "-"))] = set(re.findall(r'"([^"]*)"', values[1])) if values else set()
    return out


def verbs() -> dict[str, dict[str, set[str]]]:
    """Return every verb the CLI declares in src/cli.rs with its options (see `options`)."""
    source = SOURCE.read_text(encoding="utf-8")
    at = options(body(source, source.index("{", source.index("pub struct FlowAt"))))
    enum = body(source, source.index("{", source.index("pub enum Verb")))
    enum = re.sub(r"#\[command\((?:hide = true, )?about = \"(?:[^\"\\]|\\.)*\"\)\]", "", enum)
    out, i = {}, 0
    while m := re.compile(r"\s*([A-Z]\w*)\s*([{,])").match(enum, i):
        name, fields = re.sub(r"(?<!^)(?=[A-Z])", "-", m[1]).lower(), ""
        i = m.end()
        if m[2] == "{":
            fields = body(enum, m.end() - 1)
            i += len(fields) + 1
            i += len(re.compile(r"\s*,?").match(enum, i)[0])
        out[name] = options(fields) | (at if "FlowAt" in fields else {}) | {"--ignore-warning": set()}
    assert not enum[i:].strip(), enum[i:i + 80]
    return out


def calls(text: str, known: set[str]) -> list[tuple[str, list[tuple[str, str]]]]:
    """Return each command line of the Markdown `text` as (verb, [(option, value)]): what follows `$RF`, and each code span that starts
    with a verb of `known`. A code span that starts with an option has the verb "", to be found on any of them."""
    text = text.replace("\\\n", " ")
    spans = re.findall(r"`((?:--)?[a-z][^`\n]*)`", text)
    lines = re.findall(r"\$RF\s+([^`\n]+)", text) + [s for s in spans if s.startswith("--") or s.split()[0] in known]
    out = []
    for line in lines:
        line = re.sub(r"\s#\s.*", "", line)
        verb = "" if line.startswith("--") else line.split()[0]
        bare = re.sub(r'"[^"]*"', '""', line)
        out.append((verb, re.findall(r"(?<![\w-])(--[a-z][a-z-]*)(?:[ =]([^\s\]]+))?", bare)))
    return out


def test_the_skills_name_only_verbs_options_and_values_the_cli_has():
    known, wrong, seen = verbs(), [], 0
    for doc in DOCS:
        for verb, opts in calls(doc.read_text(encoding="utf-8"), set(known)):
            if verb.startswith("--") or (verb and verb not in known):
                wrong.append(f"{doc.name}: {verb}")
                continue
            for opt, value in opts:
                seen += 1
                homes = [known[verb]] if verb else list(known.values())
                homes = [h for h in homes if opt in h]
                if not homes and opt not in FOREIGN and opt != "--version":
                    wrong.append(f"{doc.name}: {verb} {opt}")
                for v in value.split("|") if re.fullmatch(r"[a-z|]+", value or "") else []:
                    if homes and all(h[opt] and v not in h[opt] for h in homes):
                        wrong.append(f"{doc.name}: {verb} {opt} {v}")
    assert not wrong and seen > 200, wrong


def test_the_skill_is_short_and_cites_each_reference():
    text = (SKILLS / "anyfeedback" / "SKILL.md").read_text(encoding="utf-8")
    assert len(text.split()) <= 2000
    table = text.split("## Read when the task needs it")[1]
    for ref in (SKILLS / "anyfeedback" / "references").glob("*.md"):
        assert f"](references/{ref.name})" in table, ref.name
    for doc in DOCS:
        for link in re.findall(r"\]\(((?!http)[^)#]+)\)", doc.read_text(encoding="utf-8")):
            assert (doc.parent / link).is_file(), f"{doc.name}: {link}"
