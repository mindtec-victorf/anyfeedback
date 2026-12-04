import base64
import mimetypes
import re
import urllib.request
from pathlib import Path

MAX_ASSET = 4 * 1024 * 1024
SKIP = re.compile(r"(?i)^(?:data:|#|about:|javascript:|blob:|mailto:|tel:)")


def join(base: str, ref: str) -> str | None:
    """Return the address of `ref` read from a page at `base` (an http(s) URL, or the absolute path of the folder holding the
    page, or of a file in it): an absolute http(s) URL as it is, a protocol-relative one with https, a root-relative one under the
    origin of an http(s) base, and any other relative one under the folder of the base; None when it cannot be resolved."""
    ref = ref.strip()
    if re.match(r"(?i)^https?://", ref):
        return ref
    if ref.startswith("//"):
        return "https:" + ref
    if not base:
        return None
    if re.match(r"(?i)^https?://", base):
        origin = re.match(r"(?i)^https?://[^/?#]+", base)[0]
        if ref.startswith("/"):
            return origin + ref
        path = re.sub(r"[?#].*$", "", base)[len(origin):] or "/"
        parts: list[str] = []
        for p in (path[: path.rfind("/") + 1] + ref).split("/"):
            if p == "..":
                parts = parts[:-1] if len(parts) > 1 else parts
            elif p != ".":
                parts.append(p)
        return origin + "/".join(parts)
    if ref.startswith("/"):
        return None
    folder = Path(base).parent if Path(base).is_file() else Path(base)
    return str((folder / re.sub(r"[?#].*$", "", ref)).resolve())


def fetch(address: str) -> tuple[bytes, str] | None:
    """Return the bytes and content type of `address` (an http(s) URL, read with a 10-second timeout, or a file path), or None
    when it cannot be read or is larger than MAX_ASSET bytes."""
    try:
        if re.match(r"(?i)^https?://", address):
            with urllib.request.urlopen(urllib.request.Request(address, headers={"User-Agent": "AnyFeedback"}), timeout=10) as r:
                data, ctype = r.read(MAX_ASSET + 1), r.headers.get_content_type()
        else:
            data = Path(address).read_bytes()
            ctype = mimetypes.guess_type(address)[0] or "application/octet-stream"
    except (OSError, ValueError):
        return None
    return None if len(data) > MAX_ASSET else (data, ctype)


def data_uri(data: bytes, ctype: str) -> str:
    """Return `data` as a base64 data: URI of type `ctype`."""
    return f"data:{ctype};base64,{base64.b64encode(data).decode()}"


def freeze_css(css: str, base: str, missed: list[str], depth: int = 0) -> str:
    """Return the CSS text `css`, read from `base`, with each @import replaced by the CSS it names (frozen the same way, up to 4
    levels deep) and each url(...) replaced by a data: URI; every address that cannot be read is kept and added to `missed`."""
    def imp(m: re.Match) -> str:
        """Return the frozen CSS of one @import, or the rule itself when it cannot be read."""
        ref = m[1] or m[2] or m[3]
        address = join(base, ref) if depth < 4 else None
        got = fetch(address) if address else None
        if not got:
            missed.append(ref)
            return m[0]
        return freeze_css(got[0].decode("utf-8", "replace"), address, missed, depth + 1)

    def url(m: re.Match) -> str:
        """Return one url(...) as a data: URI, or as it was when it cannot be read."""
        ref = m[2]
        if SKIP.match(ref.strip()):
            return m[0]
        address = join(base, ref)
        got = fetch(address) if address else None
        if not got:
            missed.append(ref)
            return m[0]
        return f'url("{data_uri(*got)}")'

    css = re.sub(r"""(?i)@import\s+(?:url\(\s*['"]?([^'")]+)['"]?\s*\)|"([^"]+)"|'([^']+)')[^;]*;""", imp, css)
    return re.sub(r"""(?i)url\(\s*(['"]?)([^'")]+)\1\s*\)""", url, css)


def attr(tag: str, name: str) -> str | None:
    """Return the value of attribute `name` in the start tag `tag`, or None when it has none."""
    m = re.search(rf"""(?i)\s{name}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))""", tag)
    return None if not m else (m[1] if m[1] is not None else m[2] if m[2] is not None else m[3])


def freeze(html: str, base: str = "") -> tuple[str, list[str]]:
    """Return `html`, read from `base` (an http(s) URL or the folder of the file, "" when unknown), as one self-contained file,
    and the warnings about what could not be inlined: each <link rel=stylesheet> becomes a <style> with its frozen CSS, each
    <script src> an inline script, each <img src> and every url(...) in the other <style> elements and in style attributes a
    data: URI.
    Addresses that cannot be read stay as they are and are named in one warning."""
    missed: list[str] = []

    def read(ref: str | None) -> tuple[str, bytes, str] | None:
        """Return the address, bytes and type of `ref`, or None (adding `ref` to `missed`) when it cannot be read."""
        if not ref or SKIP.match(ref):
            return None
        address = join(base, ref)
        got = fetch(address) if address else None
        if not got:
            missed.append(ref)
            return None
        return address, got[0], got[1]

    def link(m: re.Match) -> str:
        """Return one <link> as a <style> with its frozen CSS when it is a stylesheet that can be read."""
        tag = m[0]
        if not re.search(r"""(?i)\srel\s*=\s*["']?[^"'>]*stylesheet""", tag):
            return tag
        got = read(attr(tag, "href"))
        if not got:
            return tag
        media = attr(tag, "media")
        css = freeze_css(got[1].decode("utf-8", "replace"), got[0], missed).replace("</style", "<\\/style")
        return (f'<style data-frozen media="{media}">' if media else "<style data-frozen>") + css + "</style>"

    def script(m: re.Match) -> str:
        """Return one <script src> with the script written inside it, when it can be read."""
        got = read(attr(m[1], "src"))
        if not got:
            return m[0]
        tag = re.sub(r"""(?i)\ssrc\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)""", "", m[1])
        return tag + got[1].decode("utf-8", "replace").replace("</script", "<\\/script") + "</script>"

    def img(m: re.Match) -> str:
        """Return one <img> with its src as a data: URI, when it can be read."""
        got = read(attr(m[0], "src"))
        if not got:
            return m[0]
        return re.sub(r"""(?i)(\ssrc\s*=\s*)(?:"[^"]*"|'[^']*'|[^\s>]+)""", lambda s: f'{s[1]}"{data_uri(got[1], got[2])}"', m[0], count=1)

    def style(m: re.Match) -> str:
        """Return one <style> element or style attribute with its CSS frozen."""
        if m[1]:
            return m[0] if "data-frozen" in m[1] else m[1] + freeze_css(m[2], base, missed) + m[3]
        q = m[5][0]
        return m[4] + q + freeze_css(m[5][1:-1], base, missed).replace(q, "'" if q == '"' else '"') + q

    html = re.sub(r"(?is)<link\b[^>]*>", link, html)
    html = re.sub(r"(?is)(<script\b[^>]*>)\s*</script>", script, html)
    html = re.sub(r"(?is)<img\b[^>]*>", img, html)
    html = re.sub(r"""(?is)(<style\b[^>]*>)(.*?)(</style>)|(\sstyle\s*=\s*)("[^"]*"|'[^']*')""", style, html)
    missed = list(dict.fromkeys(missed))
    return html, ([f"{len(missed)} file(s) could not be inlined ({missed[0]}): the screen shows without them; publish again with them reachable"] if missed else [])
