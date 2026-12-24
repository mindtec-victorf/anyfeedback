window.Compare = (() => {
  const MAX = 10, PARTS = 24, SLICE = 16, BLOCK = 16, NEAR = 24, BAND = 320, WORDS = ["button", "link", "text"];

  const right = (b) => b[0] + b[2], bottom = (b) => b[1] + b[3];
  const overX = (a, b) => Math.min(right(a), right(b)) - Math.max(a[0], b[0]);
  const overY = (a, b) => Math.min(bottom(a), bottom(b)) - Math.max(a[1], b[1]);
  const sameBand = (a, b) => overY(a, b) >= Math.min(a[3], b[3]) / 2;
  const slide = (a, b) => Math.min(Math.abs(a[0] - b[0]), Math.abs(right(a) - right(b)), Math.abs(a[0] + a[2] / 2 - b[0] - b[2] / 2));
  const far = (a, b) => Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]);
  /** The part of box `b` left of the first of `pieces` that starts inside it, at least 12 px wide: the place of what is missing, without its neighbours. */
  const clear = (b, pieces) => {
    const ends = pieces.filter((p) => p.b[0] > b[0] && p.b[0] < b[0] + b[2] && overY(p.b, b) > 0).map((p) => p.b[0] - b[0] - 8);
    return [b[0], b[1], Math.max(12, Math.min(b[2], ...ends)), b[3]];
  };
  const around = (list) => {
    const x = Math.min(...list.map((b) => b[0])), y = Math.min(...list.map((b) => b[1]));
    return [x, y, Math.max(...list.map(right)) - x, Math.max(...list.map(bottom)) - y];
  };
  const tint = (a, b) => (!a && !b ? 0 : !a || !b ? 255 : Math.max(...a.map((v, i) => Math.abs(v - b[i]))));

  /**
   * Group the numbers 0 to `n` - 1 that `joined` links, directly or through others.
   * @param {number} n how many
   * @param {function(number, number): boolean} joined whether two of them belong together
   * @returns {number[][]} the groups
   */
  const groups = (n, joined) => {
    const root = Array.from({ length: n }, (_, i) => i), top = (i) => { while (root[i] !== i) i = root[i] = root[root[i]]; return i; };
    for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) if (top(i) !== top(j) && joined(i, j)) root[top(j)] = top(i);
    const out = new Map();
    for (let i = 0; i < n; i++) out.set(top(i), [...(out.get(top(i)) || []), i]);
    return [...out.values()];
  };

  /**
   * Pair the pieces of two pages: first those of the same kind and name, then those of the same name among buttons, links and
   * texts, then those of the same kind at the place where the pieces around them went, whatever their name.
   * @param {Object[]} a pieces of the approved page, see `readPieces` in pieces.js
   * @param {Object[]} b pieces of the built page
   * @returns {{pairs: Object[][], gone: Object[], fresh: Object[], shift: function(number[]): number}} the pairs, the pieces only
   * `a` has, those only `b` has, and how many pixels down a box of `a` moved, taken from the nearest pair above or beside it
   */
  const pairUp = (a, b) => {
    const left = new Set(a), free = new Set(b), pairs = [];
    const take = (x, y) => { left.delete(x); free.delete(y); pairs.push([x, y]); };
    const byKey = (key) => {
      const rest = new Map();
      for (const y of free) { const k = key(y); if (k) rest.set(k, [...(rest.get(k) || []), y]); }
      const mine = new Map();
      for (const x of left) { const k = key(x); if (k && rest.has(k)) mine.set(k, [...(mine.get(k) || []), x]); }
      for (const [k, xs] of mine) {
        const ys = rest.get(k);
        if (xs.length === ys.length) { xs.forEach((x, i) => take(x, ys[i])); continue; }
        const all = xs.flatMap((x) => ys.map((y) => [far(x.b, y.b), x, y])).sort((p, q) => p[0] - q[0]);
        for (const [, x, y] of all) if (left.has(x) && free.has(y)) take(x, y);
      }
    };
    byKey((p) => p.n && `${p.k}|${p.n.toLowerCase()}`);
    byKey((p) => p.n && WORDS.includes(p.k) && p.n.toLowerCase());
    const known = [...pairs];
    const shift = (box) => {
      let best = null, cost = Infinity;
      for (const [x, y] of known) {
        const up = box[1] - x.b[1], c = (up < -4 ? 4000 - up : up) + (overX(box, x.b) > 0 ? 0 : 2000);
        if (c < cost) { cost = c; best = y.b[1] - x.b[1]; }
      }
      return best || 0;
    };
    for (const x of [...left]) {
      const dy = shift(x.b);
      let best = null, cost = 13;
      for (const y of free) {
        if (y.k !== x.k) continue;
        const c = Math.max(slide(x.b, y.b), Math.abs(x.b[1] + dy - y.b[1]));
        if (c < cost) { cost = c; best = y; }
      }
      if (best) take(x, best);
    }
    return { pairs, gone: [...left], fresh: [...free], shift };
  };

  /**
   * Return the pairs that changed places up or down with others of their column, the fewest that explain the new order.
   * @param {Object[][]} pairs see `pairUp`
   * @returns {Set<Object[]>} the pairs that moved
   */
  const jumped = (pairs) => {
    const cross = new Map(pairs.map((p) => [p, new Set()])), out = new Set();
    for (let i = 0; i < pairs.length; i++) for (let j = i + 1; j < pairs.length; j++) {
      const [a, b] = pairs[i], [c, d] = pairs[j];
      if (overX(a.b, c.b) <= 0 || overX(b.b, d.b) <= 0) continue;
      const was = bottom(a.b) <= c.b[1] + 2 ? 1 : bottom(c.b) <= a.b[1] + 2 ? -1 : 0, is = bottom(b.b) <= d.b[1] + 2 ? 1 : bottom(d.b) <= b.b[1] + 2 ? -1 : 0;
      if (was * is < 0) { cross.get(pairs[i]).add(pairs[j]); cross.get(pairs[j]).add(pairs[i]); }
    }
    for (;;) {
      const [worst, with_] = [...cross].reduce((m, e) => (e[1].size > m[1].size ? e : m), [null, new Set()]);
      if (!with_.size) return out;
      out.add(worst);
      for (const o of with_) cross.get(o).delete(worst);
      cross.set(worst, new Set());
    }
  };

  /**
   * Return how the two pieces of a pair differ. What data alone changes does not count: the words of a text, a text that moved
   * less than 24 px sideways, a piece pushed down, and the records of a list.
   * @param {Object} x piece of the approved page
   * @param {Object} y piece of the built page
   * @param {boolean} jump whether the pair changed places, see `jumped`
   * @returns {Object} the changes, each present only when it happened: moved, rows [was, is], columns, name, size [was, is],
   * color, font
   */
  const changed = (x, y, jump) => {
    const d = {}, control = x.k !== "text" && x.k !== "list" && x.k !== "picture", side = slide(x.b, y.b);
    if (x.k === "list") {
      if (Math.abs(x.r - y.r) >= 2) d.rows = [x.r, y.r];
      if (x.h.join("|").toLowerCase() !== y.h.join("|").toLowerCase()) d.columns = true;
    }
    if (jump || side > (control ? 8 : NEAR)) d.moved = true;
    if (control && x.n && y.n && x.n.toLowerCase() !== y.n.toLowerCase()) d.name = true;
    const grew = (i, min) => Math.abs(x.b[i] - y.b[i]) > Math.max(min, x.b[i] * 0.1);
    if ((control && !d.name && (grew(2, 8) || grew(3, 4))) || (x.k === "picture" && (grew(2, 16) || grew(3, 16)))) d.size = [x.b.slice(2), y.b.slice(2)];
    if (tint(x.c, y.c) > 24 || tint(x.g, y.g) > 24) d.color = true;
    if (Math.abs(x.f - y.f) >= 2 || Math.abs(x.w - y.w) >= 200) d.font = true;
    return d;
  };

  /**
   * Return what differs between the pieces of two pages, one entry per difference: pieces side by side that moved, came or went
   * together count once, and so do a missing block and what closed its gap, and the pieces that took the same new look.
   * @param {Object[]} a pieces of the approved page
   * @param {Object[]} b pieces of the built page
   * @returns {Object[]} differences {t, k, n, a, b}, `t` being swap, gone, new, rows, columns, name, moved, size, color or font, `k`
   * the kind of piece, `n` the names involved (none when there is no reliable one), `a` and `b` their boxes on each page,
   * `off` "a" or "b" for the page that does not have it, `from` and `to` for rows, name and size, `count` the pieces of a shared new look and
   * `color` true when it changed colour as well
   */
  const byPieces = (a, b) => {
    const { pairs, gone, fresh, shift } = pairUp(a, b), jumps = jumped(pairs), list = [];
    for (const p of pairs) { const d = changed(p[0], p[1], jumps.has(p)); if (Object.keys(d).length) list.push({ x: p[0], y: p[1], d }); }
    for (const x of gone) list.push({ x, d: { gone: true } });
    for (const y of fresh) list.push({ y, d: { fresh: true } });
    const placed = (e) => e.d.gone || e.d.fresh || e.d.moved, look = (e) => !placed(e) && !e.d.rows && !e.d.columns && !e.d.name && !e.d.size;
    const sign = (e) => JSON.stringify([e.d, e.x.c, e.y.c, e.x.g, e.y.g, e.x.f, e.y.f]);
    const together = (i, j) => {
      const p = list[i], q = list[j];
      if (look(p) && look(q)) return sign(p) === sign(q);
      if ([p, q].some((e) => (e.x || e.y).k === "list")) return false;
      return [[p.x, q.x], [p.y, q.y]].some(([u, v]) => {
        if (!u || !v) return false;
        if (overX(u.b, v.b) > 0 && overY(u.b, v.b) > 0) return true;
        if (!placed(p) || !placed(q)) return false;
        if (sameBand(u.b, v.b)) return -overX(u.b, v.b) <= BAND;
        return !!p.d.gone === !!q.d.gone && !!p.d.fresh === !!q.d.fresh && !p.d.moved && !q.d.moved && overX(u.b, v.b) > 0 && -overY(u.b, v.b) <= NEAR;
      });
    };
    return groups(list.length, together).map((g) => {
      const es = g.map((i) => list[i]), has = (k) => es.filter((e) => e.d[k]);
      const controls = has("moved").filter((e) => e.x.k !== "text" && sameBand(e.x.b, e.y.b));
      const swap = controls.flatMap((p, i) => controls.slice(i + 1).map((q) => [p, q])).find(([p, q]) => (p.x.b[0] - q.x.b[0]) * (p.y.b[0] - q.y.b[0]) < 0);
      const t = swap ? "swap" : ["gone", "fresh", "rows", "columns", "name", "moved", "size", "color", "font"].find((k) => has(k).length);
      const who = swap || has(t).sort((p, q) => (p.x || p.y).b[1] - (q.x || q.y).b[1] || (p.x || p.y).b[0] - (q.x || q.y).b[0]);
      const one = who[0], piece = one.x || one.y, as = es.filter((e) => e.x).map((e) => e.x.b), bs = es.filter((e) => e.y).map((e) => e.y.b);
      const out = { t: t === "fresh" ? "new" : t, k: piece.k, n: (swap || [one]).map((e) => (e.x || e.y).n).filter((n) => /\p{L}/u.test(n)) };
      if (t === "gone") { const words = who.find((e) => /\p{L}/u.test(e.x.n)); out.n = words ? [words.x.n] : []; }
      const only = (side) => who.filter((e) => e[side]).map((e) => e[side].b);
      out.a = t !== "fresh" && as.length ? around(t === "gone" ? only("x") : as) : null;
      out.b = t !== "gone" && bs.length ? around(t === "fresh" ? only("y") : bs) : null;
      if (!out.b) { out.b = clear([out.a[0], out.a[1] + shift(out.a), out.a[2], out.a[3]], b); out.off = "b"; }
      if (!out.a) { out.a = clear(out.b, a); out.off = "a"; }
      if (t === "rows") [out.from, out.to] = one.d.rows;
      if (t === "size") [out.from, out.to] = one.d.size;
      if (t === "name") [out.from, out.to] = [one.x.n, one.y.n];
      if (t !== "color" && has("color").length) out.color = true;
      if (who.length > 1 && (t === "color" || t === "font")) out.count = who.length;
      return out;
    });
  };

  /**
   * Return the pixels of a picture.
   * @param {string} src its address
   * @returns {Promise<{width: number, height: number, data: Uint32Array}>} its pixels at full size, one number each
   */
  const pixels = async (src) => {
    const img = new Image();
    img.src = src;
    await img.decode();
    const c = document.createElement("canvas");
    c.width = img.naturalWidth;
    c.height = img.naturalHeight;
    const g = c.getContext("2d", { willReadFrequently: true });
    g.drawImage(img, 0, 0);
    return { width: c.width, height: c.height, data: new Uint32Array(g.getImageData(0, 0, c.width, c.height).data.buffer) };
  };

  /**
   * Return the distances, in rows, that parts of picture `a` moved down in picture `b`, the most common first, 0 always among
   * them: what a taller row or a new block pushes down is found again at one of them.
   * @param {{width: number, height: number, data: Uint32Array}} a see `pixels`
   * @param {{width: number, height: number, data: Uint32Array}} b
   * @returns {number[]} at most 32 distances
   */
  const pushes = (a, b) => {
    const votes = new Map([[0, 1]]), wide = Math.min(a.width, b.width), strip = Math.max(BLOCK, Math.floor(wide / 8));
    const rows = (m, x0) => {
      const seen = new Map();
      for (let y = 0; y < m.height; y++) {
        let h = 0, first = -1, plain = true;
        for (let x = x0; x < x0 + strip; x++) {
          const v = m.data[y * m.width + x] & 0xf0f0f0;
          if (first < 0) first = v; else if (v !== first) plain = false;
          h = (Math.imul(h, 31) + v) | 0;
        }
        if (!plain) seen.set(h, seen.has(h) ? -1 : y);
      }
      return seen;
    };
    for (let x = 0; x + strip <= wide; x += strip) {
      const was = rows(a, x), is = rows(b, x);
      for (const [h, y] of was) { const at = is.get(h); if (y >= 0 && at >= 0) votes.set(at - y, (votes.get(at - y) || 0) + 1); }
    }
    return [...votes].sort((p, q) => q[1] - p[1]).slice(0, 32).map((v) => v[0]);
  };

  /**
   * Let the page paint and answer, then go on.
   * @returns {Promise<void>}
   */
  const breathe = () => new Promise((ok) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => { port1.close(); ok(); };
    port2.postMessage(0);
  });

  /**
   * Return the parts of picture `a` that picture `b` shows nowhere in the same column, as joined boxes, each with the distance that
   * most of the page beside it, or else just above and below it, moved in `b`. The soft edges of letters
   * do not count: a 16 px square differs when half of it changed at all, or an eighth of it changed clearly.
   * @param {{width: number, height: number, data: Uint32Array}} a see `pixels`
   * @param {{width: number, height: number, data: Uint32Array}} b
   * @param {number[]} moves see `pushes`, negated when `a` is the built page
   * @param {number[][]} skip boxes of `a` not to look at
   * @param {function(): ?Promise<void>} row called before each row of squares, which waits for what it returns, if anything
   * @param {number} least squares a box needs to count
   * @returns {Promise<Array<{box: number[], dy: number}>>} boxes, with the rows from each to its place in `b`
   */
  const lost = async (a, b, moves, skip, row, least) => {
    const wide = Math.min(a.width, b.width), cols = Math.floor(wide / BLOCK), marks = [];
    const same = (x0, y0, dy) => {
      if (y0 + dy < 0 || y0 + dy + BLOCK > b.height) return false;
      let any = 0, much = 0;
      for (let y = y0; y < y0 + BLOCK; y++) for (let x = x0; x < x0 + BLOCK; x++) {
        const p = a.data[y * a.width + x], q = b.data[(y + dy) * b.width + x];
        if (p === q) continue;
        const v = Math.max(Math.abs((p & 255) - (q & 255)), Math.abs((p >> 8 & 255) - (q >> 8 & 255)), Math.abs((p >> 16 & 255) - (q >> 16 & 255)));
        if ((v > 5 && ++any === 128) || (v > 64 && ++much === 32)) return false;
      }
      return true;
    };
    const grid = new Uint8Array(cols * Math.ceil(a.height / BLOCK)), went = new Array(grid.length);
    const beside = (from, to) => {
      const votes = new Map();
      for (const dy of went.slice(Math.max(0, from) * cols, to * cols)) if (dy !== undefined) votes.set(dy, (votes.get(dy) || 0) + 1);
      return [...votes].sort((p, q) => q[1] - p[1]).map((v) => v[0])[0];
    };
    let last = 0;
    for (let y = 0; y + BLOCK <= a.height; y += BLOCK) {
      const rest = row();
      if (rest) await rest;
      for (let c = 0; c < cols; c++) {
        const box = [c * BLOCK, y, BLOCK, BLOCK], at = (y / BLOCK) * cols + c;
        if (skip.some((s) => overX(s, box) > 0 && overY(s, box) > 0)) continue;
        const found = same(box[0], y, last) ? last : moves.find((dy) => same(box[0], y, dy));
        if (found === undefined) grid[at] = 1; else went[at] = last = found;
      }
    }
    for (let i = 0; i < grid.length; i++) {
      if (!grid[i]) continue;
      const todo = [i], got = [];
      grid[i] = 0;
      while (todo.length) {
        const k = todo.pop(), cx = k % cols, cy = (k - cx) / cols;
        got.push([cx * BLOCK, cy * BLOCK, BLOCK, BLOCK]);
        for (let dy = -2; dy <= 2; dy++) for (let dx = -2; dx <= 2; dx++) {
          const n = (cy + dy) * cols + cx + dx;
          if (cx + dx >= 0 && cx + dx < cols && n >= 0 && n < grid.length && grid[n]) { grid[n] = 0; todo.push(n); }
        }
      }
      if (got.length < least) continue;
      const box = around(got), top = box[1] / BLOCK, end = bottom(box) / BLOCK;
      marks.push({ box, dy: beside(top, end) ?? beside(top - 2, end + 2) ?? 0 });
    }
    return marks;
  };

  /**
   * Find what differs between the approved page and the built one: by their pieces when both have them, and by their pictures for
   * the rest of the page, or for all of it without pieces. The page paints at least every SLICE ms of the work.
   * @param {{img: string, pieces: ?Object[]}} a approved page: the address of its picture and its pieces
   * @param {{img: string, pieces: ?Object[]}} b built page
   * @param {function({pictures: boolean[], part: number}): void} [told] called as the work goes on, with which of the two pictures
   *   arrived and how many of the PARTS parts of the screen were compared
   * @param {number} [least] 16 px squares a change found by the pictures needs to count: six leave out what two browsers draw apart,
   *   one keeps a changed digit, for two pictures drawn by the same browser
   * @returns {Promise<{total: number, list: Object[]}>} how many there are and the ten largest, largest first, each as `byPieces`
   * returns it, with `t` "look" and no name for one found by the pictures only
   */
  const find = async (a, b, told = () => {}, least = 6) => {
    const named = a.pieces && b.pieces && a.pieces.length && b.pieces.length ? byPieces(a.pieces, b.pieces) : null;
    const pictures = [false, false];
    const [p, q] = await Promise.all([a, b].map((x, i) => pixels(x.img).then((m) => { pictures[i] = true; told({ pictures, part: 0 }); return m; })));
    await breathe();
    const moves = pushes(p, q), rows = Math.floor(p.height / BLOCK) + Math.floor(q.height / BLOCK);
    let done = 0, since = performance.now();
    const row = () => {
      const part = Math.floor(done++ / rows * PARTS);
      if (performance.now() - since < SLICE) return null;
      told({ pictures, part });
      return breathe().then(() => { since = performance.now(); });
    };
    const gone = (await lost(p, q, moves, named ? a.pieces.map((x) => x.b) : [], row, least)).map(({ box, dy }) => ({ own: "a", a: box, b: [box[0], box[1] + dy, box[2], box[3]] }));
    const come = (await lost(q, p, moves.map((v) => -v), named ? b.pieces.map((x) => x.b) : [], row, least)).map(({ box, dy }) => ({ own: "b", a: [box[0], box[1] + dy, box[2], box[3]], b: box }));
    const near = (u, v, wide = NEAR) => !!u && !!v && -overX(u, v) <= wide && -overY(u, v) <= NEAR;
    const list = named || [], spots = [...gone, ...come].filter((s) => !list.some((d) => near(d[s.own], s[s.own])));
    for (const g of groups(spots.length, (i, j) => near(spots[i].b, spots[j].b, named ? NEAR : 10 * BLOCK))) {
      list.push({ t: "look", k: "", n: [], a: around(g.map((i) => spots[i].a)), b: around(g.map((i) => spots[i].b)) });
    }
    const size = (d) => Math.max(d.a[2] * d.a[3], d.b[2] * d.b[3]);
    return { total: list.length, list: list.sort((x, y) => size(y) - size(x)).slice(0, MAX) };
  };

  return { find, byPieces, PARTS };
})();
