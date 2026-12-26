"""Abre a janela do AnyFeedback com uma loja fictícia, confere a versão no título, a linha da revisão e a origem do pino, e guarda as fotos."""
import contextlib, ctypes, json, os, pathlib, shutil, subprocess, sys, time, urllib.request
from ctypes import wintypes
import psutil
from PIL import Image
from playwright.sync_api import sync_playwright

AQUI = pathlib.Path(__file__).parent; WT = AQUI.parent; FOTOS = AQUI / "fotos"; FOTOS.mkdir(exist_ok=True)
EXE, CLI = WT / "app/target/release/anyfeedback-app.exe", WT / "target/release/anyfeedback.exe"
PORTA, RAIZ, CHAT = 4921, "http://127.0.0.1:4921", "00000000-0000-4000-8000-000000000211"
VERSAO = json.loads((WT / "app/tauri.conf.json").read_text("utf-8"))["version"]
FALA = "Call it Orders to ship, and make the button green."
falhas = []


def ok(nome, certo, *resto):
    """Escreve o resultado de uma conferência e guarda a que falhou."""
    print("ok   " if certo else "FALHA", nome, *resto, flush=True)
    if not certo: falhas.append(nome)


def api(metodo, caminho, corpo=None):
    """Faz um pedido JSON ao servidor da janela."""
    r = urllib.request.Request(RAIZ + caminho, method=metodo, data=json.dumps(corpo).encode() if corpo is not None else None, headers={"Content-Type": "application/json"})
    return json.loads(urllib.request.urlopen(r, timeout=30).read())


def pagina(titulo, texto, botao):
    """Devolve uma página inventada da loja Entreposto."""
    linhas = "".join(f"<tr><td>#{1040 + i}</td><td>{n}</td><td>{e}</td></tr>" for i, (n, e) in enumerate([("Oak shelf", "Late"), ("Desk lamp", "Packed"), ("Wool rug", "Packed"), ("Cork board", "New")]))
    return f'<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>Entreposto</title><style>body{{margin:0;padding:64px;background:#fff;color:#1c2128;font:16px system-ui}}h1{{font-size:32px;margin:0 0 16px}}table{{width:100%;border-collapse:collapse;margin:32px 0}}td{{padding:14px 8px;border-bottom:1px solid #d5dae1}}button{{font:inherit;padding:12px 20px;background:#22519c;color:#fff;border:0;border-radius:6px}}</style></head><body><h1>{titulo}</h1><p>{texto}</p><table>{linhas}</table><button>{botao}</button></body></html>'


def semear():
    """Cria a pasta Entreposto com quatro páginas em situações diferentes e devolve o canvas e a prancheta de cada uma."""
    pasta, feito = api("POST", "/api/folders", {"name": "Entreposto"})["id"], {}
    for t, x, b in (("Late orders", "Two orders passed 24 h without shipping.", "View late orders"), ("Stock", "Twelve products are running low.", "Count again"), ("Order detail", "Packed this morning.", "Mark as shipped"), ("Returns", "Three returns to check.", "Accept return")):
        c = api("POST", "/api/canvas", {"title": t, "chat_id": CHAT, "chat_label": "Shop", "new_file": True})
        api("POST", f"/api/files/{c['file_id']}/rename", {"title": t}); api("POST", f"/api/files/{c['file_id']}/move", {"folder_id": pasta})
        feito[t] = (c["id"], api("POST", f"/api/canvas/{c['id']}/artboards", {"label": "List", "html": pagina(t, x, b), "width": 1440, "height": 900})["id"])
    comenta = lambda t, x: api("POST", f"/api/canvas/{feito[t][0]}/comments", {"artboard_id": feito[t][1], "anchor": {"selector": "h1", "tag": "h1", "text": "", "rel": {"x": .5, "y": .5}}, "text": x, "author": "Ana"})["id"]
    comenta("Stock", "Show the shelf of each product.")
    subprocess.run([CLI, "approve", "--comment", str(comenta("Order detail", "This one is good.")), "--artboards", feito["Order detail"][1]], check=True, env=AMB, capture_output=True)
    return feito


def janela(pid):
    """Devolve o título da janela visível do processo e fotografa a tela inteira com a janela na frente."""
    u, achou = ctypes.windll.user32, []
    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def ve(h, _):
        d, t = wintypes.DWORD(), ctypes.create_unicode_buffer(200); u.GetWindowThreadProcessId(h, ctypes.byref(d)); u.GetWindowTextW(h, t, 200)
        if d.value == pid and u.IsWindowVisible(h) and t.value: achou.append((h, t.value))
        return True
    u.EnumWindows(ve, 0)
    return achou[0] if achou else (None, "")


def foto_janela(h, nome):
    """Fotografa a janela `h`, com a barra de título."""
    from PIL import ImageGrab
    u, r = ctypes.windll.user32, wintypes.RECT(); u.SetProcessDPIAware(); u.SetWindowPos(wintypes.HWND(h), wintypes.HWND(-1), 0, 0, 0, 0, 0x41); time.sleep(1)
    u.GetWindowRect(wintypes.HWND(h), ctypes.byref(r)); ImageGrab.grab((max(r.left, 0), max(r.top, 0), r.right, r.bottom)).save(FOTOS / nome)


def provar(lingua, abrir, do_chat):
    """Prova os três pontos com a interface em `lingua`, em que o link da linha se chama `abrir` e a origem do pino `do_chat`."""
    casa, conversa = AQUI / f"casa-{lingua}", AQUI / f"conversa-{lingua}"
    for d in (casa, conversa): shutil.rmtree(d, ignore_errors=True); d.mkdir()
    AMB.update({"ANYFEEDBACK_HOME": str(casa), "ANYFEEDBACK_PORT": str(PORTA), "ANYFEEDBACK_LANG": lingua, "CLAUDE_CONFIG_DIR": str(conversa)})
    p = subprocess.Popen([EXE], env=AMB, stdin=subprocess.DEVNULL)
    try:
        for _ in range(240):
            try: vivo = api("GET", "/api/health"); break
            except OSError: time.sleep(.5)
        ok(f"{lingua}: a janela serve sozinha", vivo["pid"] == p.pid and vivo.get("version") == VERSAO, vivo.get("version")); feito = semear(); time.sleep(3)
        h, t = janela(p.pid); ok(f"{lingua}: versão no título", t == f"AnyFeedback {VERSAO}", repr(t)); foto_janela(h, f"{lingua}-0-janela.png")
        for _ in range(120):
            try: urllib.request.urlopen("http://127.0.0.1:9421/json/version", timeout=5); break
            except OSError: time.sleep(.5)
        with sync_playwright() as pw:
            nav = pw.chromium.connect_over_cdp("http://127.0.0.1:9421"); pg = nav.contexts[0].pages[0]; erros = []; pg.on("pageerror", lambda e: erros.append(str(e)))
            quadro = lambda c: next((x for x in pg.frames if x.url.split("?")[0].endswith(f"/c/{c}") and "/app" not in x.url), None)
            def espera(certo):
                for _ in range(80):
                    if certo(): return True
                    pg.wait_for_timeout(250)
                return False
            def revisao():
                pg.goto(f"{RAIZ}/app#/"); pg.reload(); achou = lambda: next((x for x in pg.frames if "/app" not in x.url and "/c/" not in x.url and x.get_by_text("Entreposto", exact=True).count()), None)
                espera(achou); f = achou(); f.get_by_text("Entreposto", exact=True).first.click(); f.locator(".seg button").nth(1).click(); f.locator(".rw .go").first.wait_for(); pg.wait_for_timeout(1500); return f
            f = revisao(); foto_janela(h, f"{lingua}-1-titulo.png"); go = f.locator(".rw .go"); nomes = go.evaluate_all("l => l.map((x) => x.ariaLabel)")
            ok(f"{lingua}: só o chevron, com nome acessível", go.count() == 4 and not "".join(go.all_inner_texts()).strip() and all(n.startswith(abrir + " ") for n in nomes), nomes)
            linha = f.locator(".rw").nth(1); espera(lambda: f.locator(".rw .th img").count() == 4); linha.hover(); pg.wait_for_timeout(400); pg.screenshot(path=str(FOTOS / f"{lingua}-2-revisao-hover.png")); ok(f"{lingua}: a linha acende no hover", linha.evaluate("x => getComputedStyle(x).backgroundColor") != "rgba(0, 0, 0, 0)")
            ordem = lambda: f.locator(".rw").evaluate_all("l => l.map((x) => x.dataset.id)"); o = ordem(); f.locator(".rw .th").first.drag_to(f.locator(".rw .th").nth(1), force=True); ok(f"{lingua}: arrastar pela miniatura reordena", espera(lambda: ordem() == [o[1], o[0], *o[2:]]))
            f.locator(".rw .dg").nth(1).focus(); pg.keyboard.press("ArrowUp"); ok(f"{lingua}: a seta no pegador reordena", espera(lambda: ordem() == o)); pg.wait_for_timeout(800)
            for onde in (".th", "h3", "p", ".rw-s", ".nu", ".go"):
                f = revisao(); k = f.locator(".rw").first; alvo = k.get_attribute("data-id"); b = k.locator(onde).first.bounding_box(); pg.mouse.click(b["x"] + b["width"] / 2, b["y"] + b["height"] / 2); ok(f"{lingua}: clique em {onde} abre a página", espera(lambda: quadro(alvo)))
            f = revisao(); alvo = f.locator(".rw").first.get_attribute("data-id"); f.locator(".rw .dg").first.focus(); pg.keyboard.press("Tab"); ok(f"{lingua}: Tab chega à linha", f.evaluate("document.activeElement.matches('.rw .go')")); pg.screenshot(path=str(FOTOS / f"{lingua}-3-revisao-foco.png")); pg.keyboard.press("Enter"); ok(f"{lingua}: Enter abre a página", espera(lambda: quadro(alvo)))
            (conversa / "projects/loja").mkdir(parents=True); (conversa / f"projects/loja/{CHAT}.jsonl").write_text(json.dumps({"type": "user", "promptSource": "typed", "message": {"role": "user", "content": FALA}}) + "\n", "utf-8")
            c, art = feito["Late orders"]; subprocess.run([EXE, f"{RAIZ}/c/{c}"], env=AMB, timeout=60); espera(lambda: quadro(c)); f = quadro(c); espera(lambda: f.locator(".ab-lab").count())
            r = subprocess.run([CLI, "pin", "--canvas", c, "--chat", CHAT, "--pins", json.dumps([{"quote": "Call it Orders to ship", "artboard": art, "selector": "h1"}])], env=AMB, capture_output=True, text=True, encoding="utf-8")
            ok(f"{lingua}: o pino do chat nasce", r.returncode == 0 and espera(lambda: f.locator(".pin").count() == 1), r.stdout[:200], r.stderr[:200]); pg.wait_for_timeout(1500); f.locator(".pin").first.click(); cab = f.locator(".thread .m .who").first; cab.wait_for(); pg.wait_for_timeout(800)
            partes = cab.evaluate("x => [...x.children].map((e) => [e.tagName, e.textContent, getComputedStyle(e, '::before').content, Math.round(e.getBoundingClientRect().left), Math.round(e.getBoundingClientRect().right)])")
            ok(f"{lingua}: nome, origem e hora, separados por ponto", [x[0] for x in partes] == ["B", "SMALL", "TIME"] and partes[1][1] == do_chat and all("·" in x[2] for x in partes[1:]) and all(0 <= b[3] - a[4] <= 12 for a, b in zip(partes, partes[1:])), partes)
            pg.screenshot(path=str(FOTOS / f"{lingua}-4-pino.png")); f.locator(".thread").first.screenshot(path=str(FOTOS / f"{lingua}-5-pino-perto.png")); ok(f"{lingua}: sem erro na página", not erros, erros[:5])
    finally:
        with contextlib.suppress(psutil.NoSuchProcess):
            for x in psutil.Process(p.pid).children(recursive=True):
                with contextlib.suppress(psutil.NoSuchProcess): x.kill()
        p.kill(); p.wait(); time.sleep(3)


AMB = {k: v for k, v in os.environ.items() if not k.startswith("CLAUDE")}
if __name__ == "__main__":
    for caso in (("en", "Open", "From chat"), ("pt-BR", "Abrir", "Do chat")): provar(*caso)
    print("falhas:", falhas); sys.exit(bool(falhas))
