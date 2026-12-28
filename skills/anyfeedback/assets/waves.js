window.Waves = (() => {
  const FULL_MS = 2400, LIGHT_MS = 900, SOFT_MS = 80, BLEED = 28, BUDGET = 3, REST_MS = 3000, WAIT_MS = 1500, SIDE_MAX = 2048, SIDE_MIN = 24, CORNER = 110;
  const GAP_MS = 680, GAP_MIN = 120, SPREAD_MS = 4000, SLOW_MS = 25, SAMPLES = 45, SAMPLES_MIN = 12, NOTICE_MS = 15000;
  const SWITCHED = "anyfeedback.effects.switched";

  const VERTEX = `attribute vec2 a; varying vec2 u; void main() { u = a * .5 + .5; gl_Position = vec4(a, 0., 1.); }`;
  const FRAGMENT = `precision highp float;
varying vec2 u; uniform sampler2D now, old; uniform vec2 size; uniform float p, v, t, seed, thru;
float sd(vec2 q, vec2 z) { vec2 h = z * .5, e = abs(q * z - h) - h; return length(max(e, 0.)) + min(max(e.x, e.y), 0.); }
vec3 mesh(vec2 q, float v, float p) {
  if (v > .5 && v < 1.5) q.x = 1. - q.x;
  if (v > 1.5) q = vec2(1. - q.x, 1. - q.y);
  q += .07 * vec2(sin(q.y * 5. + p * 4.), sin(q.x * 6. - p * 3.));
  vec3 c = vec3(0.); float n = 0., w;
  w = exp(-dot(q - vec2(.26, .32), q - vec2(.26, .32)) * 9.); c += w * vec3(.02, .42, .98); n += w;
  w = exp(-dot(q - vec2(.68, .34), q - vec2(.68, .34)) * 9.); c += w * vec3(1., .58, .05); n += w;
  w = exp(-dot(q - vec2(.18, .88), q - vec2(.18, .88)) * 7.); c += w * vec3(.20, .03, .50); n += w;
  w = exp(-dot(q - vec2(.78, .85), q - vec2(.78, .85)) * 7.); c += w * vec3(.98, .40, .48); n += w;
  w = exp(-dot(q - vec2(1.05, -.05), q - vec2(1.05, -.05)) * 7.); c += w * vec3(1., .90, .76); n += w;
  return c / n;
}
float corner(vec2 q) { return length(min(q, 1. - q) * vec2(size.x / size.y, 1.)); }
float dist(vec2 q, float p) {
  float s = min(q.x, 1. - q.x), n = sin(q.x * 5. + seed * 1.7 + p * 3.) + .5 * sin(q.x * 10. - seed * 2.3 - p * 4.) + .3 * sin(q.y * 6. + seed);
  return .36 + q.y * 1.2 + .06 * n - .24 * exp(-s * 7.);
}
float hs(vec2 q) { return fract(sin(dot(q, vec2(127.1, 311.7))) * 43758.5453); }
float front(float x) { return exp(-x * x); }
float dust(vec2 q0, float cell, float near, float rate, float k) {
  vec2 q = q0 * size / cell; q += vec2(sin(t * .7 + k) * .6, -t * (.7 + .3 * k));
  vec2 i = floor(q), f = fract(q); float r = hs(i + seed * 3. + k * 17.);
  vec2 o = vec2(.3 + .4 * hs(i + 3.1 + k), .3 + .4 * hs(i + 7.7 + k));
  float l = length(f - o) * cell, tw = .35 + .65 * pow(.5 + .5 * sin(t * (3. + 5. * r) + r * 60.), 2.);
  return (exp(-l * l * 2.6) + .16 * exp(-l * l * .32)) * step(1. - rate * near, r) * tw;
}
float sy() { return max(size.y, 110.); }
float hgt(vec2 q) {
  float d = dist(q, p), a = p * 4.1 - .15, life = smoothstep(0., .08, p) * (1. - smoothstep(.78, .98, p)), k = clamp(1. + sd(q, size) / min(9., size.y * .08), 0., 1.);
  return (front((d - a + .41) * 9.) * sy() * .045 + (1. - smoothstep(.22, .42, p)) * sqrt(max(0., 1. - k * k)) * min(8., size.y * .07)) * life;
}
vec4 scene(vec2 q) {
  float a = p * 4.1 - .15, sh = 1. - smoothstep(a - .52, a - .30, dist(q, p)); vec2 z = clamp(q, .001, .999);
  return mix(vec4(texture2D(old, z).rgb, 1.), vec4(texture2D(now, z).rgb, 1.) * (1. - thru), sh);
}
void main() {
  vec2 q = (u * (size + ${2 * BLEED}.) - ${BLEED}.) / size;
  float box = sd(q, size), mask = 1. - smoothstep(-.6, .4, box), lit = smoothstep(0., .12, p - .03 * q.y) * (1. - smoothstep(.5, .85, p)), fl = 1. + .9 * exp(-pow((p - .13) * 16., 2.));
  vec2 c = clamp(q, 0., 1.); float cp = length(min(c, 1. - c) * size); vec3 lm = mix(mesh(c, v, p), vec3(1., .96, .92), .3);
  if (mask < .01) {
    float g = clamp((exp(-box * .9) * (.45 + .55 * exp(-cp * .03)) + exp(-box * .16) * (.16 + .5 * exp(-cp * .03))) * lit * fl, 0., 1.);
    float nr = exp(-cp * .03) * 1.2 * smoothstep(.02, .1, p) * (1. - smoothstep(.34, .75, p)), d = (dust(c, 5., nr, .3, 1.) * .8 + dust(c, 9., nr, .24, 2.)) * smoothstep(14., 0., box);
    gl_FragColor = vec4(lm * g + vec3(1., .97, .92) * d, clamp(g + d * .9, 0., 1.));
    return;
  }
  vec2 e = 1.5 / size, n = vec2(hgt(q + vec2(e.x, 0.)) - hgt(q - vec2(e.x, 0.)), hgt(q + vec2(0., e.y)) - hgt(q - vec2(0., e.y))) / 3.;
  float m = length(n); n *= 1. / (1. + .35 * m);
  vec2 o = n * .8 * sy() * .17 / size; vec3 col = vec3(0.); float solid = 0.;
  for (int i = 0; i < 4; i++) { float f = float(i) / 3.; vec4 s = scene(q + o * (.72 + .6 * f)); solid += s.a * .25; col += s.rgb * vec3(max(0., 1. - 1.5 * f), 1. - abs(2. * f - 1.), max(0., 1.5 * f - .5)); }
  col /= vec3(1.5, 1.3333, 1.5);
  float d = dist(q, p), a = p * 4.1 - .15, body = (1. - smoothstep(a - .6, a, d)) * smoothstep(a - 2.4, a - 1.1, d) * (1. - smoothstep(.8, .98, p));
  vec3 tint = mesh(clamp(q + o * 2., 0., 1.), v, p); float slope = clamp(m * 1.1, 0., 1.); col = mix(col, tint, body * (.30 + .34 * slope)); solid = mix(solid, 1., body * (.30 + .34 * slope));
  vec3 nn = normalize(vec3(-n * 2.2, 1.)); float spec = pow(max(0., dot(nn, normalize(vec3(-.45, .62, .65)))), 14.), sp2 = pow(max(0., dot(nn, normalize(vec3(.55, -.5, .68)))), 30.);
  col += smoothstep(0., .35, m) * (spec * .34 + sp2 * .2 * tint); col *= 1. - .22 * slope * (1. - spec);
  float live = smoothstep(0., .08, p) * (1. - smoothstep(.75, .97, p)), x = d - a + .41; vec3 light = mix(tint, vec3(1., .95, .9), .45);
  col += light * (front(x * 3.) * .20 + front(x * 8.) * .16) * live;
  float cr = corner(q), cl = smoothstep(0., .12, p - .03 * q.y) * (1. - smoothstep(.36, .62, p)); vec3 lc = mix(tint, vec3(1., .96, .92), .35);
  col += lc * (exp(box * .5) * (.14 + 1.25 * exp(-cr * 4.5)) + .55 * exp(-cr * 8.) + .20 * exp(-cr * 3.2)) * cl * fl;
  float near = exp(-max(0., x) * max(0., x) * 9. - max(0., -x) * max(0., -x) * 26.) * live;
  near = max(near, exp(-cr * (9. - 14. * min(p, .4))) * 1.25 * smoothstep(.03, .1, p) * (1. - smoothstep(.34, .58, p)));
  col += (light * .5 + .5) * (dust(q, 5., near, .30, 1.) * .75 + dust(q, 8., near, .24, 2.) + dust(q, 15., near, .16, 3.) * 1.1);
  float al = (1. - smoothstep(.96, 1., p)) * mask;
  col = clamp(col, 0., 1.);
  gl_FragColor = vec4(col, max(solid, max(col.r, max(col.g, col.b)))) * al;
}`;

  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  const running = new Map(), queue = [];
  let texts = () => ({}), stage = null, gpu = null, compiled = null, full = null, used = 0, count = 0, ended = 0, burst = 0, queueTimer = 0, lastTurn = 0;

  /**
   * Return an element with class `cls` holding `kids`.
   * @param {string} tag element name
   * @param {string} cls class names
   * @param {...(Node|string)} kids content
   * @returns {HTMLElement} the element
   */
  const make = (tag, cls, ...kids) => {
    const n = document.createElement(tag);
    n.className = cls;
    n.append(...kids);
    return n;
  };

  /**
   * Compile the GPU program that draws the full wave and keep it in `gpu`, which stays null when this browser has no WebGL2, the
   * program does not compile or the GPU takes the context back. The GPU compiles it on its own threads where it can
   * (KHR_parallel_shader_compile) and the page only looks every 50 ms whether it is done, so nothing waits for it.
   * @returns {Promise<void>} resolved when `gpu` has its value
   */
  const compile = async () => {
    const canvas = make("canvas", "wave"), gl = canvas.getContext("webgl2", { alpha: true, premultipliedAlpha: true, antialias: false });
    if (!gl) return;
    const later = gl.getExtension("KHR_parallel_shader_compile"), pr = gl.createProgram();
    for (const [type, src] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]]) {
      const s = gl.createShader(type);
      gl.shaderSource(s, src);
      gl.compileShader(s);
      gl.attachShader(pr, s);
    }
    gl.linkProgram(pr);
    while (later && !gl.isContextLost() && !gl.getProgramParameter(pr, later.COMPLETION_STATUS_KHR)) await new Promise((ok) => setTimeout(ok, 50));
    if (!gl.getProgramParameter(pr, gl.LINK_STATUS)) return;
    gl.useProgram(pr);
    const at = {};
    for (const k of ["now", "old", "size", "p", "v", "t", "seed", "thru"]) at[k] = gl.getUniformLocation(pr, k);
    gl.uniform1i(at.now, 0);
    gl.uniform1i(at.old, 1);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const a = gl.getAttribLocation(pr, "a");
    gl.enableVertexAttribArray(a);
    gl.vertexAttribPointer(a, 2, gl.FLOAT, false, 0, 0);
    canvas.setAttribute("aria-hidden", "true");
    canvas.addEventListener("webglcontextlost", () => { gpu = null; if (full) full.end(); });
    gpu = { canvas, gl, at };
  };

  /**
   * Compile the full wave the first time it is asked for (see `compile`).
   * @returns {Promise<void>} resolved when `gpu` has its value
   */
  const ready = () => (compiled = compiled || compile());

  /**
   * Put picture `src` on texture unit `unit` of the full wave and return its texture. Rows go bottom first, so an ImageBitmap
   * must be made flipped, while a canvas is flipped here.
   * @param {number} unit 0 for the new picture, 1 for the old one
   * @param {TexImageSource} src picture
   * @returns {WebGLTexture} texture
   */
  const texture = (unit, src) => {
    const { gl } = gpu, tex = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, src);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE);
    return tex;
  };

  /**
   * Copy what `from` shows into a canvas with the shape of `node`: a loaded picture of its page, at the width of the node and cut or
   * completed with white at the bottom, or a placeholder, whose blocks are painted in their colors.
   * @param {HTMLElement} node artboard frame
   * @param {(HTMLImageElement|HTMLCanvasElement|HTMLElement)} from picture or placeholder
   * @returns {?HTMLCanvasElement} the copy, or null when the picture has not loaded
   */
  const copy = (node, from) => {
    const w = node.offsetWidth, h = node.offsetHeight, c = document.createElement("canvas"), g = c.getContext("2d");
    const pw = from.naturalWidth ?? from.width, ph = from.naturalHeight ?? from.height;
    if (from.tagName === "IMG" && !pw) return null;
    c.width = Math.max(1, Math.round(pw || w / 2));
    c.height = Math.max(1, Math.round(c.width * h / w));
    g.fillStyle = "#fff";
    g.fillRect(0, 0, c.width, c.height);
    if (pw) { g.drawImage(from, 0, 0, c.width, c.width * ph / pw); return c; }
    g.scale(c.width / w, c.height / h);
    g.fillStyle = getComputedStyle(from).backgroundColor;
    g.fillRect(0, 0, w, h);
    for (const b of from.children) {
      g.fillStyle = getComputedStyle(b).backgroundColor;
      g.fillRect(b.offsetLeft, b.offsetTop, b.offsetWidth, b.offsetHeight);
    }
    return c;
  };

  /**
   * Return the middle value of `list`, 0 for an empty one.
   * @param {number[]} list numbers
   * @returns {number} median
   */
  const median = (list) => [...list].sort((a, b) => a - b)[list.length >> 1] || 0;

  /**
   * Change the effects to light when the time between frames of a full wave had a median above SLOW_MS, and say so in a notice
   * whose button brings the full ones back. This happens once per browser: whoever goes back, there or in the settings, is not
   * changed again.
   * @param {number[]} gaps ms between the frames of the wave
   * @returns {void}
   */
  const judge = (gaps) => {
    if (gaps.length < SAMPLES_MIN || median(gaps) <= SLOW_MS || UI.effects() !== "full") return;
    try {
      if (localStorage.getItem(SWITCHED)) return;
      localStorage.setItem(SWITCHED, "1");
    } catch { return; }
    UI.effects("light");
    const { slow, back } = texts(), b = make("button", "b s"), box = make("div", "notice", make("span", "", slow), b);
    b.type = "button";
    b.innerHTML = UI.icon("redo");
    b.append(back);
    box.setAttribute("role", "status");
    document.body.append(box);
    Motion.enter(box, "rise");
    const leave = () => { Motion.leave(box, "rise"); };
    const timer = setTimeout(leave, NOTICE_MS);
    b.addEventListener("click", () => { clearTimeout(timer); UI.effects("full"); leave(); });
  };

  const seen = new IntersectionObserver((list) => {
    for (const { target, isIntersecting } of list) {
      const w = running.get(target), g = target.querySelector(":scope > .glow");
      if (w && !isIntersecting) w.end();
      if (g) g.classList.toggle("on", isIntersecting);
    }
  });

  /**
   * Stop watching whether `node` is in view once it has neither a wave nor a glow.
   * @param {HTMLElement} node artboard frame
   * @returns {void}
   */
  const unwatch = (node) => { if (!running.has(node) && !node.querySelector(":scope > .glow")) seen.unobserve(node); };

  /**
   * Record that the wave of `node` ended.
   * @param {HTMLElement} node artboard frame
   * @returns {void}
   */
  const over = (node) => {
    running.delete(node);
    ended = performance.now();
    unwatch(node);
  };

  /**
   * Whether nobody sees this page: its tab is hidden, or the app shows the home page over it (class `away` of its frame).
   * @returns {boolean} whether it is out of sight
   */
  const away = () => document.hidden || (!!window.frameElement && window.frameElement.classList.contains("away"));

  /**
   * Run the full wave over `node`: the picture bends under a front of light that rises from the bottom, with the corners lit and
   * dust around it, and shows the new picture behind the front or, when `soft`, the live page under it. The cover shows the old picture until the new one is ready, for
   * WAIT_MS at most, and then fades out. It lives inside the frame, so it moves with the camera and stays under the pins. It ends as soon as
   * nobody sees the page (see `away`): the browser goes on asking for its frames, and the GPU would owe them all when the page is back.
   * @param {HTMLElement} node artboard frame
   * @param {number} scale screen px per px of the frame
   * @param {HTMLCanvasElement} old picture shown until now
   * @param {Object} o options of `change`
   * @returns {void}
   */
  const runFull = (node, scale, old, { to, swap, soft }) => {
    const { canvas, gl, at } = gpu, w = node.offsetWidth * scale, h = node.offsetHeight * scale;
    const ratio = Math.min(devicePixelRatio || 1, 2, SIDE_MAX / (Math.max(w, h) + 2 * BLEED)), variant = count++;
    const tex = [texture(1, old)], gaps = [];
    const shown = performance.now();
    let start = 0, last = 0, raf = 0, stopped = false, put = () => { put = () => {}; swap(); };
    canvas.width = Math.round((w + 2 * BLEED) * ratio);
    canvas.height = Math.round((h + 2 * BLEED) * ratio);
    Object.assign(canvas.style, { inset: -BLEED / scale + "px", width: `calc(100% + ${2 * BLEED / scale}px)`, height: `calc(100% + ${2 * BLEED / scale}px)` });
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform2f(at.size, w, h);
    gl.uniform1f(at.v, variant % 3);
    gl.uniform1f(at.seed, 1 + variant % 7);
    gl.uniform1f(at.thru, soft ? 1 : 0);
    const draw = (p, now) => {
      gl.uniform1f(at.p, p);
      gl.uniform1f(at.t, (now - shown) / 1000);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    };
    const end = () => {
      if (stopped) return;
      stopped = true;
      full = null;
      cancelAnimationFrame(raf);
      put();
      canvas.remove();
      for (const x of tex) gl.deleteTexture(x);
      over(node);
    };
    const step = (now) => {
      if (away()) { end(); return; }
      if (!start) start = now;
      else if (now - start > 40) gaps.push(now - last);
      last = now;
      const p = (now - start) / FULL_MS;
      if (p < 1) { draw(p, now); raf = requestAnimationFrame(step); }
      if (gaps.length === SAMPLES || p >= 1) judge(gaps);
      if (p >= 1) end();
    };
    full = { end };
    running.set(node, full);
    seen.observe(node);
    tex.push(texture(0, old));
    draw(0, shown);
    node.append(canvas);
    const cover = soft ? canvas.animate([{ opacity: 0 }, { opacity: 1 }], { duration: SOFT_MS }).finished : Promise.resolve();
    if (!soft) put();
    const late = new Promise((ok) => setTimeout(ok, WAIT_MS));
    const picture = Promise.race([Promise.resolve(to), late]).then((x) => x && createImageBitmap(x, { imageOrientation: "flipY" })).catch(() => null);
    cover.catch(() => {}).then(() => { if (!stopped) put(); return picture; }).then((bmp) => {
      if (stopped) { if (bmp) bmp.close(); return; }
      if (!bmp && to) { canvas.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 180 }).onfinish = end; return; }
      if (bmp) { tex.push(texture(0, bmp)); bmp.close(); }
      raf = requestAnimationFrame(step);
    });
  };

  /**
   * Run the light wave over `node`: the old picture leaves from the bottom up behind a band of color, with the corners lit.
   * The light of a corner reaches CORNER px on screen, or 30% of the short side of the frame when that is less. Only transforms and
   * opacity move, so the browser draws it without scripts.
   * @param {HTMLElement} node artboard frame
   * @param {number} scale screen px per px of the frame
   * @param {HTMLCanvasElement} old picture shown until now
   * @param {Object} o options of `change`
   * @returns {void}
   */
  const runLight = (node, scale, old, { swap }) => {
    const past = make("div", "past", old), band = make("i", ""), light = make("div", "lit", make("div", "band", band)), box = make("div", "wave light", past, light);
    box.style.setProperty("--k", 1 / scale);
    box.style.setProperty("--c", Math.min(CORNER / scale, Math.min(node.offsetWidth, node.offsetHeight) * 0.3) + "px");
    box.setAttribute("aria-hidden", "true");
    node.append(box);
    const time = { duration: LIGHT_MS, easing: "cubic-bezier(.35,.05,.25,1)", fill: "both" };
    past.animate([{ transform: "none" }, { transform: "translateY(-100%)" }], time);
    old.animate([{ transform: "none" }, { transform: "translateY(100%)" }], time);
    band.animate([{ transform: "translateY(51%)" }, { transform: "translateY(-49%)" }], time);
    const last = light.animate([{ opacity: 0 }, { opacity: 1, offset: 0.2 }, { opacity: 1, offset: 0.7 }, { opacity: 0 }], time);
    let stopped = false;
    const end = () => { if (stopped) return; stopped = true; box.remove(); over(node); };
    running.set(node, { end });
    seen.observe(node);
    last.onfinish = end;
    swap();
  };

  /**
   * Change what the artboard frame `node` shows from picture `from` to the page under it with a wave, full or light. It is full while the effects
   * are full, its program is ready (see `compile`), none is running and fewer than BUDGET ran since the canvas was last quiet for REST_MS; light otherwise. A wave already
   * running on the frame ends first. Nothing happens, and the caller changes the page its own way, with reduced motion, effects
   * off, a page nobody sees (see `away`), a picture that has not loaded, or a frame out of view or smaller than SIDE_MIN px on screen.
   * @param {HTMLElement} node artboard frame
   * @param {Object} o
   * @param {(HTMLImageElement|HTMLCanvasElement|HTMLElement)} o.from picture or placeholder on screen now
   * @param {(ImageBitmapSource|Promise<ImageBitmapSource>)} [o.to] picture of the new page; none when it is the same as `from`
   * @param {function(): void} [o.swap] puts the new page in the frame, called once, when the old picture covers it or the wave is cut short
   * @param {boolean} [o.soft] whether the frame shows a live page: the full wave fades in over it before `swap` and uncovers the one under it, without `to`
   * @returns {boolean} whether a wave started
   */
  const change = (node, { from, to, swap = () => {}, soft = false }) => {
    const mode = UI.effects(), r = node.getBoundingClientRect(), s = stage.getBoundingClientRect();
    if (calm.matches || away() || mode === "off" || !from || Math.min(r.width, r.height) < SIDE_MIN) return false;
    if (r.right < s.left || r.left > s.right || r.bottom < s.top || r.top > s.bottom) return false;
    const old = copy(node, from);
    if (!old) return false;
    if (running.has(node)) running.get(node).end();
    if (!running.size && performance.now() - ended > REST_MS) used = 0;
    const heavy = mode === "full" && !full && used < BUDGET && ready() && gpu;
    if (heavy) used++;
    (heavy ? runFull : runLight)(node, r.width / node.offsetWidth, old, { to, swap, soft });
    return true;
  };

  /**
   * Start the turn of the arriving artboard nearest the centre of the view and set the time of the next one: GAP_MS later, or less
   * when many arrive together, so they all start within SPREAD_MS where GAP_MIN allows it.
   * @returns {void}
   */
  const turn = () => {
    queueTimer = 0;
    const s = stage.getBoundingClientRect(), far = ({ node }) => {
      const r = node.getBoundingClientRect();
      return Math.hypot(r.x + r.width / 2 - s.x - s.width / 2, r.y + r.height / 2 - s.y - s.height / 2);
    };
    const next = queue.reduce((a, b) => (far(b) < far(a) ? b : a));
    queue.splice(queue.indexOf(next), 1);
    lastTurn = performance.now();
    const gap = change(next.node, next) ? Math.max(GAP_MIN, Math.min(GAP_MS, SPREAD_MS / burst)) : (next.swap(), 0);
    if (queue.length) queueTimer = setTimeout(turn, gap);
    else burst = 0;
  };

  /**
   * Bring in an artboard that was waiting behind its placeholder, in its turn from the centre of the view outwards. The
   * placeholder stays until `swap`, which takes it away; `swap` is always called, with or without a wave.
   * @param {HTMLElement} node artboard frame
   * @param {Object} o options of `change`, with `from` the placeholder
   * @returns {void}
   */
  const arrive = (node, o) => {
    queue.push({ node, ...o });
    burst++;
    if (!queueTimer) queueTimer = setTimeout(turn, Math.max(GAP_MIN, lastTurn + GAP_MS - performance.now()));
  };

  /**
   * Turn on or off the soft light around the artboard frame `node`, the sign that the agent works on it. It moves only while the
   * frame is in view.
   * @param {HTMLElement} node artboard frame
   * @param {boolean} on whether the agent works on it
   * @returns {void}
   */
  const glow = (node, on) => {
    const was = node.querySelector(":scope > .glow");
    if (on === !!was) return;
    if (!on) { was.remove(); unwatch(node); return; }
    const ring = make("i", ""), box = make("div", "glow", make("div", "ring", ring));
    ring.style.setProperty("--d", Math.ceil(Math.hypot(node.offsetWidth, node.offsetHeight)) + "px");
    box.setAttribute("aria-hidden", "true");
    box.style.setProperty("--inv", node.offsetWidth / node.getBoundingClientRect().width || 1);
    node.append(box);
    seen.observe(node);
  };

  /**
   * Turn on or off, over `node`, the sign that something works on what it shows: the light of `glow` around it and the band of the
   * light wave going up it again and again. With reduced motion or the effects off only the light stays, and it does not move.
   * @param {HTMLElement} node element with a position of its own
   * @param {boolean} on whether the work goes on
   * @returns {void}
   */
  const work = (node, on) => {
    glow(node, on);
    const was = node.querySelector(":scope > .wave.work");
    if (on === !!was || (on && (calm.matches || UI.effects() === "off"))) return;
    if (!on) { was.remove(); return; }
    const box = make("div", "wave light work", make("div", "band", make("i", "")));
    box.setAttribute("aria-hidden", "true");
    node.append(box);
  };

  const expected = new Set();
  let bar = null, halt = null;

  /**
   * Show at the top of the canvas how many pages of the running import have arrived, among the ones seen waiting since the page of
   * the canvas opened, with the button that stops it. The bar leaves when none waits.
   * @param {string[]} waiting ids of the artboards whose page has not arrived
   * @returns {void}
   */
  const importing = (waiting) => {
    if (!waiting.length) {
      expected.clear();
      if (bar) { const box = bar; bar = null; Motion.leave(box, "rise"); }
      return;
    }
    for (const id of waiting) expected.add(id);
    if (!bar) {
      bar = make("div", "importing", make("i", "orb"), make("b", ""), make("span", "count"), make("span", "bar", make("i", "")), make("button", "b s"));
      const stop = bar.lastChild;
      stop.type = "button";
      stop.innerHTML = UI.icon("stop");
      stop.append(texts().stop);
      stop.setAttribute("aria-label", texts().stopLabel);
      stop.addEventListener("click", () => halt());
      bar.setAttribute("role", "status");
      stage.append(bar);
      Motion.enter(bar, "rise");
    }
    const n = expected.size, done = n - waiting.length, { one, many, count } = texts(), [, title, sum, line] = bar.children;
    title.textContent = n === 1 ? one : many.replace("{n}", n);
    sum.textContent = count.replace("{a}", done).replace("{n}", n);
    line.firstChild.style.transform = `scaleX(${done / n})`;
  };

  /**
   * Prepare the waves of a canvas. The program of the full wave compiles while the page is idle (see `compile`).
   * @param {HTMLElement} view element the artboards are seen through
   * @param {function(): {slow: string, back: string, one: string, many: string, count: string, stop: string, stopLabel: string}} words texts of the
   *   notice and of the import bar, read when they show
   * @param {function(): void} stop stops the running import
   * @returns {Promise<void>} resolved when the full wave can run, or is known not to
   */
  const mount = (view, words, stop) => {
    stage = view;
    halt = stop;
    texts = words;
    return new Promise((ok) => (window.requestIdleCallback || setTimeout)(() => ok(UI.effects() === "full" && !calm.matches ? ready() : undefined)));
  };

  return { mount, away, change, arrive, glow, work, copy, importing };
})();
