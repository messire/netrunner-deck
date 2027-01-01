"""Drives the real window with SendInput; reads the page over CDP; writes out/result.json and pictures of the desktop."""
import ctypes as C, ctypes.wintypes as W, json, os, platform, shutil, subprocess, sys, tempfile, time, traceback, urllib.request, winreg
from PIL import ImageGrab
from playwright.sync_api import sync_playwright

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "native-check", "out"); os.makedirs(OUT, exist_ok=True)
EXE = os.path.join(ROOT, "src-tauri", "target", "debug", "netrunner-deck.exe")
URL = "http://localhost:1420/"
u, k = C.WinDLL("user32", use_last_error=True), C.WinDLL("kernel32")
u.SetProcessDpiAwarenessContext.argtypes = [C.c_void_p]; u.SetProcessDpiAwarenessContext(C.c_void_p(-4))
u.WindowFromPoint.argtypes = [W.POINT]; u.WindowFromPoint.restype = W.HWND
u.GetAncestor.argtypes = [W.HWND, W.UINT]; u.GetAncestor.restype = W.HWND
u.SetWindowPos.argtypes = [W.HWND, W.HWND, C.c_int, C.c_int, C.c_int, C.c_int, W.UINT]
u.SendMessageTimeoutW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM, W.UINT, W.UINT, C.POINTER(C.c_size_t)]
u.GetForegroundWindow.restype = W.HWND
R = {"env": {}, "checks": []}

def save():
    json.dump(R, open(os.path.join(OUT, "result.json"), "w", encoding="utf8"), indent=1, ensure_ascii=False)
def rec(ctx, name, ok, **data):
    BEAT[0] = time.time(); BEAT[1] = name
    R["checks"].append({**ctx, "check": name, "ok": None if ok is None else bool(ok), **data}); save()
    print("ok  " if ok else "----" if ok is None else "FAIL", ctx, name, json.dumps(data, ensure_ascii=False)[:420])
def shot(name):
    ImageGrab.grab().save(os.path.join(OUT, name + ".png"))

# --- input -------------------------------------------------------------------
class MI(C.Structure): _fields_ = [("dx", W.LONG), ("dy", W.LONG), ("data", W.DWORD), ("flags", W.DWORD), ("time", W.DWORD), ("extra", C.c_size_t)]
class KI(C.Structure): _fields_ = [("vk", W.WORD), ("scan", W.WORD), ("flags", W.DWORD), ("time", W.DWORD), ("extra", C.c_size_t)]
class IU(C.Union): _fields_ = [("mi", MI), ("ki", KI)]
class INPUT(C.Structure): _fields_ = [("type", W.DWORD), ("u", IU)]
def send(i):
    if u.SendInput(1, C.byref(i), C.sizeof(INPUT)) != 1: raise RuntimeError(f"SendInput refused, error {C.get_last_error()}")
def move(x, y):
    BEAT[0] = time.time(); BEAT[1] = f"move {x},{y}"
    w, h = u.GetSystemMetrics(0), u.GetSystemMetrics(1)
    send(INPUT(0, IU(mi=MI(-(-x * 65536 // w), -(-y * 65536 // h), 0, 0x8001, 0, 0)))); time.sleep(.012)
def button(down): send(INPUT(0, IU(mi=MI(0, 0, 0, 2 if down else 4, 0, 0))))
def key(vk, up=False): send(INPUT(1, IU(ki=KI(vk, 0, 2 if up else 0, 0, 0))))
def cursor():
    p = W.POINT(); u.GetCursorPos(C.byref(p)); return [p.x, p.y]
def click(x, y, times=1):
    move(x, y); time.sleep(.12)
    for _ in range(times): button(1); time.sleep(.05); button(0); time.sleep(.08)
    time.sleep(.35)
def drag(x, y, dx, dy, steps=12):
    move(x - 1, y); move(x, y); time.sleep(.15); button(1); time.sleep(.2)
    for i in range(1, steps + 1): move(x + dx * i // steps, y + dy * i // steps); time.sleep(.015)
    time.sleep(.15); button(0); time.sleep(.4)

# --- display -------------------------------------------------------------------
class DEVMODE(C.Structure):
    _fields_ = [("dev", C.c_wchar * 32), ("sv", W.WORD), ("dv", W.WORD), ("size", W.WORD), ("extra", W.WORD), ("fields", W.DWORD), ("pos", C.c_long * 2), ("orient", W.DWORD), ("fixed", W.DWORD),
      ("color", C.c_short), ("duplex", C.c_short), ("yres", C.c_short), ("tt", C.c_short), ("collate", C.c_short), ("form", C.c_wchar * 32), ("logpix", W.WORD), ("bpp", W.DWORD), ("w", W.DWORD), ("h", W.DWORD), ("flags", W.DWORD), ("freq", W.DWORD), ("rest", W.DWORD * 8)]
def resolution():
    modes, i = set(), 0
    while True:
        d = DEVMODE(); d.size = C.sizeof(DEVMODE)
        if not u.EnumDisplaySettingsW(None, i, C.byref(d)): break
        modes.add((d.w, d.h)); i += 1
    R["env"]["modes"] = sorted(modes)
    for w, h in [(2560, 1440), (1920, 1200), (1920, 1080)]:
        if (w, h) in modes:
            d = DEVMODE(); d.size = C.sizeof(DEVMODE); d.w, d.h, d.fields = w, h, 0x180000
            r = u.ChangeDisplaySettingsW(C.byref(d), 0); time.sleep(2)
            if r == 0: break
    R["env"]["screen"] = [u.GetSystemMetrics(0), u.GetSystemMetrics(1)]
class LUID(C.Structure): _fields_ = [("lo", W.DWORD), ("hi", W.LONG)]
class HDR(C.Structure): _fields_ = [("type", C.c_int), ("size", C.c_uint), ("adapter", LUID), ("id", C.c_uint)]
class GETDPI(C.Structure): _fields_ = [("h", HDR), ("min", C.c_int), ("cur", C.c_int), ("max", C.c_int)]
class SETDPI(C.Structure): _fields_ = [("h", HDR), ("rel", C.c_int)]
SCALES = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500]
def dpi():
    u.MonitorFromPoint.argtypes = [W.POINT, W.DWORD]; u.MonitorFromPoint.restype = C.c_void_p
    x, y = C.c_uint(), C.c_uint(); C.WinDLL("shcore").GetDpiForMonitor(C.c_void_p(u.MonitorFromPoint(W.POINT(5, 5), 1)), 0, C.byref(x), C.byref(y)); return x.value
def set_scale(pct):
    """The scale of the display itself, as Settings does it. Returns how it was done, or None."""
    np, nm = C.c_uint(), C.c_uint()
    log = {"want": pct, "before": dpi()}
    a = u.GetDisplayConfigBufferSizes(2, C.byref(np), C.byref(nm))
    paths, modes = (C.c_byte * (72 * max(np.value, 1)))(), (C.c_byte * (64 * max(nm.value, 1)))()
    b = u.QueryDisplayConfig(2, C.byref(np), paths, C.byref(nm), modes, None)
    log["query"] = [a, b, np.value]
    if np.value:
        ad = LUID.from_buffer_copy(bytes(paths)[:8]); sid = int.from_bytes(bytes(paths)[8:12], "little")
        g = GETDPI(HDR(-3, C.sizeof(GETDPI), ad, sid)); log["get"] = [u.DisplayConfigGetDeviceInfo(C.byref(g)), g.min, g.cur, g.max]
        s = SETDPI(HDR(-4, C.sizeof(SETDPI), ad, sid), SCALES.index(pct) + g.min); log["set"] = [u.DisplayConfigSetDeviceInfo(C.byref(s)), s.rel]
        time.sleep(3)
    how = "DisplayConfigSetDeviceInfo"
    if dpi() != pct * 96 // 100:
        how = "SPI_SETLOGICALDPIOVERRIDE"; log["spi"] = u.SystemParametersInfoW(0x9F, SCALES.index(pct), None, 1); time.sleep(3)
    log["after"] = dpi(); log["how"] = how if log["after"] == pct * 96 // 100 else None
    R["env"].setdefault("scaling", []).append(log); save(); print("scale", log)
    return log["how"]

# --- window -------------------------------------------------------------------
class App:
    def __init__(s, pw, extra=""):
        s.tmp = tempfile.mkdtemp(prefix="deck-"); env = dict(os.environ)
        for n in ("APPDATA", "LOCALAPPDATA", "USERPROFILE", "WEBVIEW2_USER_DATA_FOLDER", "DECK_DATA_DIR"):
            env[n] = os.path.join(s.tmp, n); os.makedirs(env[n])
        if extra: env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = extra
        s.proc = subprocess.Popen([EXE], env=env)
        s.hwnd = None; end = time.time() + 60
        while time.time() < end and not s.hwnd:
            time.sleep(.5); s.hwnd = s.find()
        if not s.hwnd: raise RuntimeError(f"no window, exit code {s.proc.poll()}")
        while True:
            try: v = json.load(urllib.request.urlopen("http://127.0.0.1:9222/json/version", timeout=2)); break
            except Exception:
                if time.time() > end: raise
                time.sleep(.5)
        R["env"]["webview2"] = v.get("Browser")
        end = time.time() + 60
        while True:
            l = json.load(urllib.request.urlopen("http://127.0.0.1:9222/json/list", timeout=5))
            if any(t["type"] == "page" and t["url"].startswith(URL) for t in l):
                s.br = pw.chromium.connect_over_cdp("http://127.0.0.1:9222"); got = [q for x in s.br.contexts for q in x.pages]
                if got: s.page = got[0]; break
                s.br.close()
            if time.time() > end: raise RuntimeError(f"no page over CDP: {l}")
            time.sleep(1)
        s.log = R["env"].setdefault("console", [])
        s.page.on("console", lambda m: s.log.append(f"{m.type}: {m.text}"[:400]) if m.type in ("error", "warning") and len(s.log) < 60 else None)
        s.page.on("pageerror", lambda e: s.log.append(f"pageerror: {e}"[:900]))
        s.page.on("requestfailed", lambda q: s.log.append(f"failed: {q.url} {q.failure}"[:300]))
        for t in range(4):
            try: s.page.goto(URL, timeout=30000); wait_bar(s.page); break
            except Exception as e:
                print("the page did not come:", str(e)[:200]); print("\n".join(s.log[-20:])); print(s.page.evaluate("[document.readyState, document.documentElement.outerHTML.slice(0, 200), document.body?.innerHTML.slice(0, 900), performance.getEntriesByType('resource').length]")); save()
        for h in others(s.proc.pid): u.ShowWindow(h, 6)
        c = s.client(); u.SetForegroundWindow(s.hwnd); time.sleep(.3)
        g = s.free(); g = [r for r in g if r["what"] in ("titlebar", "title-info")] or g; click(*s.at((g[0]["from"] + g[0]["to"]) / 2, g[0]["y"]))
        R["env"]["foreground"] = u.GetForegroundWindow() == s.hwnd
    def find(s):
        got = []
        def each(h, _):
            pid = W.DWORD(); u.GetWindowThreadProcessId(h, C.byref(pid)); t = C.create_unicode_buffer(99); u.GetWindowTextW(h, t, 99)
            if pid.value == s.proc.pid and u.IsWindowVisible(h) and t.value == "Netrunner Deck": got.append(h)
            return True
        u.EnumWindows(C.WINFUNCTYPE(C.c_bool, W.HWND, W.LPARAM)(each), 0); return got[0] if got else None
    def rect(s):
        r = W.RECT(); u.GetWindowRect(s.hwnd, C.byref(r)); return [r.left, r.top, r.right, r.bottom]
    def client(s):
        r = W.RECT(); u.GetClientRect(s.hwnd, C.byref(r)); p = W.POINT(0, 0); u.ClientToScreen(s.hwnd, C.byref(p)); return [p.x, p.y, p.x + r.right, p.y + r.bottom]
    def zoomed(s): return bool(u.IsZoomed(s.hwnd))
    def iconic(s): return bool(u.IsIconic(s.hwnd))
    def place(s, css, height=700):
        """Setting the scene, not a check."""
        if s.iconic() or s.zoomed(): u.ShowWindow(s.hwnd, 9); time.sleep(.5)
        w, c, f = s.rect(), s.client(), u.GetDpiForWindow(s.hwnd) / 96
        W_, H_ = round(css * s.f) + (w[2] - w[0]) - (c[2] - c[0]), round(height * s.f) + (w[3] - w[1]) - (c[3] - c[1])
        u.SetWindowPos(s.hwnd, None, 90, 60, W_, H_, 4); time.sleep(.7)
    @property
    def f(s): return s.page.evaluate("devicePixelRatio")
    def at(s, x, y):
        c = s.client(); return round(c[0] + x * s.f), round(c[1] + y * s.f)
    def mine(s, x, y): return u.GetAncestor(u.WindowFromPoint(W.POINT(x, y)), 2) == s.hwnd
    def scene(s, query, storage, theme):
        st = {**storage, "deck.appearance": json.dumps({"v": 1, **theme})}
        s.page.evaluate("(st) => { localStorage.clear(); for (const [k, v] of Object.entries(st)) localStorage.setItem(k, v); }", st)
        s.page.goto(URL + query); wait_bar(s.page); time.sleep(2.5)
        s.page.evaluate("() => { addEventListener('mousemove', (e) => { window.__m = [e.clientX, e.clientY]; }, true); window.__d = []; addEventListener('mousedown', (e) => window.__d.push([e.detail, e.target.className?.baseVal ?? e.target.className]), true); }")
    def box(s, sel, n=0):
        return s.page.evaluate("""([sel, n]) => { const e = [...document.querySelectorAll(sel)].filter((e) => { const r = e.getBoundingClientRect(), v = getComputedStyle(e); return r.width > 4 && v.visibility === 'visible'; })[n]; if (!e) return null;
          const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2; return { x, y, l: +r.left.toFixed(1), r: +r.right.toFixed(1), t: +r.top.toFixed(1), b: +r.bottom.toFixed(1), name: e.getAttribute('aria-label') || e.getAttribute('placeholder') || e.textContent.trim().slice(0, 60),
            inside: r.left >= 0 && r.right <= innerWidth + .5 && r.top >= 0 && r.bottom <= innerHeight, top: e.contains(document.elementFromPoint(x, y)) }; }""", [sel, n])
    def free(s):
        """Runs of the bar where a press drags, by what stands there."""
        return s.page.evaluate("""() => { const b = document.querySelector('.titlebar').getBoundingClientRect(), y = b.top + b.height / 2, out = []; for (let x = 0; x < innerWidth; x++) { const e = document.elementFromPoint(x, y), d = e?.hasAttribute('data-tauri-drag-region') ? (e.className || e.tagName) : null, l = out.at(-1); if (d && l && l.what === d && l.to === x - 1) l.to = x; else if (d) out.push({ what: d, from: x, to: x, y }); } return out; }""")
    def grip(s):
        runs = [r for r in s.free() if r["what"] in ("titlebar", "title-info")]
        r = max(runs, key=lambda r: r["to"] - r["from"]); return s.at((r["from"] + r["to"]) / 2, r["y"]), r["to"] - r["from"] + 1
    def bye(s):
        try: s.br.close()
        except Exception: pass
        if s.proc.poll() is None: s.proc.kill()
        time.sleep(1.5); shutil.rmtree(s.tmp, ignore_errors=True)
def others(pid):
    got = []
    def each(h, _):
        p = W.DWORD(); u.GetWindowThreadProcessId(h, C.byref(p)); c = C.create_unicode_buffer(99); u.GetClassNameW(h, c, 99); t = C.create_unicode_buffer(99); u.GetWindowTextW(h, t, 99)
        if p.value != pid and u.IsWindowVisible(h) and t.value and c.value not in ("Progman", "WorkerW", "Shell_TrayWnd"): got.append(h); R["env"].setdefault("other_windows", []).append(f"{c.value}: {t.value}"[:80])
        return True
    u.EnumWindows(C.WINFUNCTYPE(C.c_bool, W.HWND, W.LPARAM)(each), 0); return got

def wait_bar(page, secs=30):
    """By evaluate: Playwright's own waiting hangs in this window now and then."""
    end = time.time() + secs
    while not page.evaluate("document.querySelector('.titlebar .win')?.getBoundingClientRect().width > 0"):
        if time.time() > end: raise RuntimeError("no title bar")
        time.sleep(.2)
# --- checks -------------------------------------------------------------------
NET, CL, ZEN = {"theme": "netrunner", "mode": "dark"}, {"theme": "classic", "mode": "light"}, {"theme": "zen", "mode": "light"}
CHAT = {"deck.selectedPane": "deck-server/try|w1:p2", "deck.scope": "deck-server/try"}
FIXED = [".titlebar .gear", ".win button:nth-child(1)", ".win button:nth-child(2)", ".win button:nth-child(3)"]

def visible(a, ctx, tag):
    inner = a.page.evaluate("[innerWidth, innerHeight, devicePixelRatio]"); ctx["inner"] = inner
    out = []
    for sel in FIXED:
        b = a.box(sel)
        x, y = a.at(b["x"], b["y"]); move(x, y); time.sleep(.15)
        h = a.page.evaluate("(s) => [document.querySelector(s).matches(':hover'), window.__m]", sel)
        out.append({"name": b["name"][:40], "css": [b["l"], b["r"]], "screen": [x, y], "ok": b["inside"] and b["top"] and h[0] and a.mine(x, y) and max(abs(h[1][0] - b["x"]), abs(h[1][1] - b["y"])) <= 2, "seen_by_page": h[1]})
    rec(ctx, "gear and window buttons visible, under the real mouse", all(o["ok"] for o in out), buttons=out)
    s = a.page.evaluate("() => ({ names: [...document.querySelectorAll('.vtab:not(.vmore)')].map((e) => [e.textContent.trim(), e.classList.contains('out') ? 'menu' : 'bar']), brief: !!document.querySelector('.vtabs.brief') })")
    free = a.free(); rec(ctx, "sections in the bar; free places", None, sections=s, free=free)
    shot(tag)

def still(a, ctx, name, act):
    """`act` must not move or resize the window."""
    b = a.rect(); z = a.zoomed(); act(); r = a.rect(); ok = r == b and a.zoomed() == z and not a.iconic() and a.proc.poll() is None
    rec(ctx, f"window stays: {name}", ok, before=b, after=r); return ok

def sections(a, ctx):
    views = []
    for n in range(5):
        b = a.box(".vtab:not(.vmore):not(.out)", n)
        if not b: break
        x, y = a.at(b["x"], b["y"]); r = a.rect(); click(x, y); time.sleep(.5)
        on = a.page.evaluate("(n) => [...document.querySelectorAll('.vtab:not(.vmore)')][n].classList.contains('on')", n)
        views.append({"name": b["name"], "opened": on, "window_still": a.rect() == r})
    rec(ctx, "each section opens by a click on its tab", len(views) == 5 and all(v["opened"] and v["window_still"] for v in views), views=views)

def menu(a, ctx, tag):
    """No lexicon overflows at 1100 px: the words are made wider here, the rest is the app's own."""
    a.page.evaluate("document.querySelector('.vtab').click()"); time.sleep(.5)
    wide = .9 if ctx["width"] == 1100 else 1.7; ctx = {**ctx, "letter_spacing_em": wide}
    st = a.page.add_style_tag(content=f".vtab{{letter-spacing:{wide}em!important}}"); time.sleep(.8)
    first = a.page.evaluate("[...document.querySelectorAll('.vtab:not(.vmore)')].map((e) => e.classList.contains('out'))")
    rec(ctx, "overflow: sections left the bar", any(first), out=first, button=a.box(".vmore"))
    visible(a, ctx, tag + "-bar")
    done = []
    for i in [i for i, o in enumerate(first) if o]:
        a.page.evaluate("document.querySelector('.vtab').click()"); time.sleep(.5)
        m = a.box(".vmore"); click(*a.at(m["x"], m["y"])); time.sleep(.4)
        if not done: shot(tag)
        name = a.page.evaluate("(i) => document.querySelectorAll('.vtab:not(.vmore)')[i].querySelector('.vname').textContent.trim()", i)
        rows = a.page.evaluate("[...document.querySelectorAll('.section-menu [role=menuitem]')].map((e) => e.textContent.trim())")
        j = next((j for j, r in enumerate(rows) if r.startswith(name)), None)
        if j is None: done.append({"name": name, "rows": rows, "opened": False}); continue
        b = a.box(".section-menu [role=menuitem]", j); click(*a.at(b["x"], b["y"])); time.sleep(.5)
        done.append({"name": name, "rows": rows, "inside": b["inside"], "opened": a.page.evaluate("(i) => document.querySelectorAll('.vtab:not(.vmore)')[i].classList.contains('on')", i)})
    rec(ctx, "overflow menu: each hidden section opens by the mouse", bool(done) and all(d["opened"] for d in done), rows=done)
    st.evaluate("(e) => e.remove()"); a.page.evaluate("document.querySelector('.vtab').click()"); time.sleep(.6)

def dragging(a, ctx, tag=None):
    (x, y), w = a.grip(); b = a.rect(); drag(x, y, 70, 45); r = a.rect()
    rec(ctx, "drag by the free area", [r[i] - b[i] for i in range(4)] == [70, 45, 70, 45], before=b, after=r, pressed=[x, y], free_css=w, mine=a.mine(x + 70, y + 45))
    (x, y), _ = a.grip(); drag(x, y, -70, -45)
    if tag: shot(tag)

def double(a, ctx, tag):
    (x, y), _ = a.grip(); b = a.rect(); click(x, y, 2); time.sleep(.5); m, z = a.rect(), a.zoomed(); d = a.page.evaluate("window.__d.slice(-2)"); shot(tag)
    hit = all((lambda q: q["inside"] and q["top"])(a.box(s)) for s in FIXED)
    (x2, y2), _ = a.grip(); click(x2, y2, 2); time.sleep(.5); r = a.rect()
    rec(ctx, "double click maximizes, again restores", z and not a.zoomed() and r == b, before=b, maximized=m, is_zoomed=z, buttons_inside=hit, after=r, page_presses=d)

def hit(a, x, y):
    h = u.WindowFromPoint(W.POINT(x, y))
    if not h or u.GetAncestor(h, 2) != a.hwnd: return 0
    r = C.c_size_t(); u.SendMessageTimeoutW(h, 0x84, 0, ((y & 0xFFFF) << 16) | (x & 0xFFFF), 2, 300, C.byref(r)); return C.c_int(r.value & 0xFFFFFFFF).value
EDGES = {"left": (10, -1, 0), "right": (11, 1, 0), "top": (12, 0, -1), "topleft": (13, -1, -1), "topright": (14, 1, -1), "bottom": (15, 0, 1), "bottomleft": (16, -1, 1), "bottomright": (17, 1, 1)}
def resizing(a, ctx, css, tag):
    for name, (code, sx, sy) in EDGES.items():
        a.place(css); b, c = a.rect(), a.client(); m = round(14 * a.f)
        cx, cy = {-1: b[0], 1: b[2] - 1, 0: (b[0] + b[2]) // 2}[sx], {-1: b[1], 1: b[3] - 1, 0: (b[1] + b[3]) // 2}[sy]
        pts = [(x, y) for x in (range(cx - m, cx + m + 1) if sx else [cx]) for y in (range(cy - m, cy + m + 1) if sy else [cy]) if hit(a, x, y) == code]
        if not pts: rec(ctx, f"resize {name}", False, note="no place with this hit code", before=b, client=c); continue
        xs, ys = sorted({p[0] for p in pts}), sorted({p[1] for p in pts}); mx, my = sum(xs) / len(xs), sum(ys) / len(ys)
        x, y = min(pts, key=lambda p: (p[0] - mx) ** 2 + (p[1] - my) ** 2); d = 30
        drag(x, y, sx * d, sy * d); r = a.rect()
        want = [b[0] - d * (sx < 0), b[1] - d * (sy < 0), b[2] + d * (sx > 0), b[3] + d * (sy > 0)]
        rec(ctx, f"resize {name}", r == want, before=b, after=r, pressed=[x, y], zone=[xs[0], ys[0], xs[-1], ys[-1]], client=c, page=a.page.evaluate("[innerWidth, innerHeight]"))
        if name == "bottomright": shot(tag)
    a.place(1280); b, c = a.rect(), a.client(); y = (b[1] + b[3]) // 2; x = next((x for x in range(b[2] + 4, b[2] - 20, -1) if hit(a, x, y) == 11), None)
    if x: drag(x - 1, y, -round(400 * a.f), 0); w = a.page.evaluate("innerWidth"); rec(ctx, "the smallest width the mouse gives (the window's own, its invisible borders counted, is 1100)", None, before=b, after=a.rect(), page_width=w); visible(a, {**ctx, "scene": "smallest"}, tag + "-smallest")
    a.place(css)

def buttons(a, ctx, tag):
    b = a.rect(); q = a.box(FIXED[2]); click(*a.at(q["x"], q["y"])); time.sleep(.5); z, m = a.zoomed(), a.rect()
    q = a.box(FIXED[2]); click(*a.at(q["x"], q["y"])); time.sleep(.5); rec(ctx, "maximize button: maximizes, restores", z and not a.zoomed() and a.rect() == b, before=b, maximized=m, after=a.rect())
    q = a.box(FIXED[1]); click(*a.at(q["x"], q["y"])); time.sleep(.9); i = a.iconic(); shot(tag); how = "Alt+Tab"
    key(0x12); time.sleep(.1); key(9); time.sleep(.1); key(9, True); time.sleep(.3); key(0x12, True); time.sleep(1.2)
    if a.iconic(): how = "WM_SYSCOMMAND SC_RESTORE (what the taskbar sends)"; u.PostMessageW(a.hwnd, 0x112, 0xF120, 0); time.sleep(1.2)
    rec(ctx, "minimize button, and back", i and not a.iconic() and a.rect() == b, is_iconic=i, restored_by=how, before=b, after=a.rect())
    u.SetForegroundWindow(a.hwnd); time.sleep(.3)

def controls(a, ctx, tag):
    for label, sel, n in [("section tab", ".vtab:not(.out)", 1), ("current section tab", ".vtab.on", 0), ("gear", FIXED[0], 0), ("minimize", FIXED[1], 0), ("maximize", FIXED[2], 0), ("close", FIXED[3], 0), ("run tab", ".tab-list .tab", 1)]:
        b = a.box(sel, n)
        if not b: rec(ctx, f"window stays: press and move on {label}", None, note="not on this screen"); continue
        x, y = a.at(b["x"], b["y"]); still(a, ctx, f"press and move on {label}", lambda: drag(x, y, -60, 90))
    b = a.box(".tab-list .tab", 1)
    if b: still(a, ctx, "click on a run tab", lambda: click(*a.at(b["x"], b["y"])))
    g = a.box(FIXED[0]); still(a, ctx, "click on the gear", lambda: click(*a.at(g["x"], g["y"]))); time.sleep(.5)
    o = a.page.evaluate("!!document.querySelector('.prefs')"); shot(tag); rec(ctx, "the gear opens the settings", o)
    i = a.box(".prefs input, .prefs select, .prefs button", 0)
    if i: still(a, ctx, "press and move in the settings", lambda: drag(*a.at(i["x"], i["y"]), 60, 40))
    click(*a.at(g["x"], g["y"])); time.sleep(.5)
    for n in range(1, 4):
        t = a.box(".vtab:not(.vmore)", n); click(*a.at(t["x"], t["y"])); time.sleep(.6)
        i = a.box("input:not([type=checkbox]):not([type=radio])", 0)
        if i:
            x, y = a.at(i["x"], i["y"]); still(a, ctx, f"click on the search '{i['name']}'", lambda: click(x, y)); still(a, ctx, f"press and move on the search '{i['name']}'", lambda: drag(x, y, 50, 40))
            rec(ctx, "the search takes the focus", a.page.evaluate("document.activeElement.tagName === 'INPUT'")); break
    else: rec(ctx, "search", None, note="no input found")
    a.page.evaluate("document.querySelector('.vtab').click()"); time.sleep(.4)

def guarded(a, ctx, fn, *args):
    try: fn(a, ctx, *args)
    except Exception as e:
        traceback.print_exc(); rec(ctx, f"{fn.__name__}: the driver stopped", False, error=str(e)[:600]); shot(f"error-{len(R['checks'])}")
        try: button(0)
        except Exception: pass

def alt(a, ctx):
    """Alt pressed and released alone while one writes: what becomes of the page and of the next letters."""
    for tap in (False, True):
        a.scene("?tabs=20", CHAT, NET); a.place(1280); b = a.box(".chat-row textarea"); click(*a.at(b["x"], b["y"]))
        a.page.evaluate("() => { const g = window.__g = { timer: 0, frame: 0 }; let t = performance.now(), f = t; setInterval(() => { const n = performance.now(); g.timer = Math.max(g.timer, n - t); t = n; }, 20); const r = () => { const n = performance.now(); g.frame = Math.max(g.frame, n - f); f = n; requestAnimationFrame(r); }; requestAnimationFrame(r); }")
        done = []
        def esc():
            time.sleep(15)
            if not done: done.append("Esc"); shot(f"alt-stuck-{ctx['scale']}"); key(0x1B); key(0x1B, True)
        t0 = time.time(); threading.Thread(target=esc, daemon=True).start()
        if tap: key(0x12); time.sleep(.05); key(0x12, True)
        time.sleep(3)
        for vk in (0x41, 0x42, 0x43): key(vk); time.sleep(.03); key(vk, True); time.sleep(.3)
        v = a.page.evaluate("[document.querySelector('.chat-row textarea').value, Math.round(window.__g.timer), Math.round(window.__g.frame)]"); stuck = bool(done); done.append("end")
        rec(ctx, "writing abc" + (" after Alt pressed alone" if tap else ""), None if tap else v[0] == "abc", value=v[0], longest_ms={"timer": v[1], "frame": v[2]}, page_answered_after_s=round(time.time() - t0, 1), needed_esc=stuck)

def close(a, ctx):
    b = a.box(FIXED[3]); click(*a.at(b["x"], b["y"]))
    try: code = a.proc.wait(15)
    except subprocess.TimeoutExpired: code = None
    rec(ctx, "close button ends the process", code is not None, exit_code=code)

def main():
    cv = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"); q = lambda n: winreg.QueryValueEx(cv, n)[0]
    R["env"].update(sha="c785359", run_commit=os.environ.get("GITHUB_SHA"), windows=f"{q('ProductName')} {q('DisplayVersion')}, build {q('CurrentBuild')}.{q('UBR')}", python=platform.python_version())
    resolution(); print(R["env"]); shot("desktop")
    c = W.POINT(); move(300, 300); R["env"]["input_desktop"] = {"moved_to": [300, 300], "cursor": cursor()}; save()
    vite = subprocess.Popen("npx vite", shell=True, cwd=ROOT, env={**os.environ, "DECK_BUILD_COMMIT": "c785359"})
    for _ in range(60):
        try: urllib.request.urlopen(URL, timeout=2); break
        except Exception: time.sleep(1)
    with sync_playwright() as pw:
        for pct in [int(os.environ.get("SCALE", "100"))]:
            how = set_scale(pct); extra = "" if how else f"--force-device-scale-factor={pct / 100}"
            a = App(pw, extra); base = {"scale": pct, "scale_by": how or extra}
            wait_bar(a.page); print("window", a.page.evaluate("[document.visibilityState, document.hasFocus()]"), a.rect(), a.client(), u.GetDpiForWindow(a.hwnd))
            try:
                for css in (1100, 1280):
                    for theme, name in ((NET, "netrunner"), (CL, "classic-light"), (ZEN, "zen-light")):
                        if name != "netrunner" and css == 1280: continue
                        ctx = {**base, "width": css, "theme": name}; tag = f"{name}-{css}-{pct}"
                        a.scene("?tabs=20", CHAT, theme); a.place(css)
                        guarded(a, {**ctx, "scene": "20 runs, long names"}, visible, tag + "-runs")
                        guarded(a, ctx, dragging); guarded(a, ctx, double, tag + "-maximized"); guarded(a, ctx, buttons, tag + "-minimized"); a.place(css)
                        if name == "netrunner":
                            guarded(a, ctx, resizing, css, tag + "-resized"); guarded(a, ctx, controls, tag + "-settings")
                            a.scene("?tabs=20", CHAT, theme); a.place(css); guarded(a, ctx, sections); guarded(a, ctx, menu, tag + "-menu")
                        a.scene("?tabs=20", {**CHAT, "deck.view": "telemetry"}, theme); a.place(css)
                        tctx = {**ctx, "scene": "TELEMETRY"}; guarded(a, tctx, visible, tag + "-telemetry"); guarded(a, tctx, dragging)
                guarded(a, base, alt); guarded(a, base, close)
            finally: a.bye()
        set_scale(100)
    subprocess.run(f"taskkill /F /T /PID {vite.pid}", shell=True)
# The artifact's host is not reachable from everywhere: the same files in the log.
import base64, io
from PIL import Image
def dump(name, data):
    t = base64.b64encode(data).decode(); print(f"@@BEGIN {name}"); [print("@@" + t[i:i + 4000]) for i in range(0, len(t), 4000)]; print("@@END")
def dump_all():
    dump("result.json", open(os.path.join(OUT, "result.json"), "rb").read())
    for f in sorted(os.listdir(OUT)):
        if f.endswith(".png"):
            b = io.BytesIO(); Image.open(os.path.join(OUT, f)).convert("RGB").quantize(128, dither=Image.Dither.NONE).save(b, "PNG", optimize=True); dump(f, b.getvalue())

import threading
BEAT = [time.time(), "start"]
def watch():
    """Nothing for 45 s: say where, press Esc (ends a menu or a drag that waits for input); still nothing: dump and end."""
    n = 0
    while True:
        time.sleep(1)
        if time.time() - BEAT[0] < 45: n = 0; continue
        n += 1
        if n == 1:
            f = sys._current_frames()[threading.main_thread().ident]; at = "".join(traceback.format_stack(f)[:6]); print("HANG", BEAT[1], at)
            R.setdefault("hangs", []).append({"after": BEAT[1], "stack": at}); shot(f"hang-{len(R['hangs'])}"); save(); button(0); key(0x1B); key(0x1B, True)
        if n == 20: print("HANG goes on after Esc"); R["error"] = "hang"; save(); dump_all(); sys.stdout.flush(); os._exit(1)
threading.Thread(target=watch, daemon=True).start()
try: main()
except Exception as e:
    traceback.print_exc(); R["error"] = str(e)[:900]
    try: shot("error-main")
    except Exception: pass
bad = [c for c in R["checks"] if c["ok"] is False]; R["summary"] = {"ok": sum(c["ok"] is True for c in R["checks"]), "failed": len(bad)}; save()
print(json.dumps(R["env"], ensure_ascii=False)); print(R["summary"]); [print("FAILED", json.dumps(b, ensure_ascii=False)) for b in bad]
dump_all()
sys.exit(1 if bad or R.get("error") or not R["checks"] else 0)
