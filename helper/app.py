# -*- coding: utf-8 -*-
"""
KikitaWoWVoice.exe — внешний помощник голосового ввода для WoW 3.3.5a.

Держишь PTT (по умолчанию Ctrl+Alt+V) -> говоришь -> отпускаешь:
запись с микрофона -> tinyasr (voice.exe) -> текст печатается в чат игры.

Помощник — единственное место, которое может: слушать микрофон, скачивать
модельку с GitHub Releases и обновляться. Аддон (Lua) этого не умеет.

Всё хранится в %LOCALAPPDATA%\\KikitaWoWVoice — никаких путей с машины
разработчика. Пути игры запрашиваются один раз и пишутся в config.json.

Режимы:
  (без аргументов)   трей + PTT
  --list             окна и аудиоустройства
  --record-test SEC  записать и расшифровать без инъекции
  --test-type TEXT   разово напечатать в окно игры
  --download-model   скачать модельку (если ещё нет)
  --check-update     проверить GitHub Releases; exit 2 = есть обновление
  --selftest         тесты чистых функций (без сети и железа)
"""
import argparse
import ctypes
import ctypes.wintypes as wt
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import wave
import zipfile

VERSION = "0.1.1"
APP_NAME = "KikitaWoWVoice"
REPO = "kikita13/kikita-wow-voice"
GITHUB_API = "https://api.github.com/repos/%s/releases/latest" % REPO
MODEL_ASSET = "model-en-ru-uk.zip"          # релиз-ассет с en-ru-uk.tzf + silero_vad.onnx
MODEL_FILES = ("en-ru-uk.tzf", "silero_vad.onnx")
BUNDLED = ("voice.exe", "words.txt", "fixes.txt")  # лежат рядом с EXE / в _MEIPASS

# ---------------- пути (не зависят от машины разработчика) ----------------
def app_data_dir():
    base = os.environ.get("LOCALAPPDATA") or os.path.expanduser(
        os.path.join("~", "AppData", "Local"))
    return os.path.join(base, APP_NAME)


def bundle_dir():
    """Откуда брать встроенные файлы: _MEIPASS (PyInstaller onefile) или папка скрипта."""
    if getattr(sys, "frozen", False):
        return getattr(sys, "_MEIPASS", os.path.dirname(sys.executable))
    return os.path.dirname(os.path.abspath(__file__))


def exe_path():
    if getattr(sys, "frozen", False):
        return os.path.abspath(sys.executable)
    return os.path.abspath(sys.argv[0])


# ---------------- конфиг ----------------
DEFAULTS = {
    "ptt": {"ctrl": True, "alt": True, "shift": False, "vk": 0x56},      # Ctrl+Alt+V
    "secret": {"ctrl": True, "alt": True, "shift": True, "vk": 0x56},    # Ctrl+Alt+Shift+V (макрос /kiv go)
    "lang": "ru",
    "mic": None,
    "min_sec": 0.25,
    "auto_send": True,
    "step_delay": 0.12,
    "wow_dir": None,   # папка с Wow.exe; задаёт установщик/трей
    "window_regex": r"(?i)world of warcraft|wowcircle|\bwow\b",
}


def load_config(path=None):
    cfg = json.loads(json.dumps(DEFAULTS))  # глубокая копия
    if path is None:
        path = os.path.join(app_data_dir(), "config.json")
    if os.path.exists(path):
        try:
            with open(path, encoding="utf-8") as f:
                saved = json.load(f)
            for k, v in saved.items():
                if k in cfg:
                    cfg[k] = v
        except Exception:
            pass
    return cfg


def save_config(cfg, path=None):
    if path is None:
        path = os.path.join(app_data_dir(), "config.json")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False, indent=2)


def config_path():
    return os.path.join(app_data_dir(), "config.json")


# ---------------- чистые функции (тестируются без железа/сети) ----------------
_VK_NAMES = {
    0x08: "Backspace", 0x09: "Tab", 0x0D: "Enter", 0x10: "Shift", 0x11: "Ctrl",
    0x12: "Alt", 0x13: "Pause", 0x14: "CapsLock", 0x1B: "Esc", 0x20: "Space",
    0x21: "PageUp", 0x22: "PageDown", 0x23: "End", 0x24: "Home",
    0x25: "Left", 0x26: "Up", 0x27: "Right", 0x28: "Down",
    0x2C: "PrintScreen", 0x2D: "Insert", 0x2E: "Delete",
    0x30: "0", 0x31: "1", 0x32: "2", 0x33: "3", 0x34: "4",
    0x35: "5", 0x36: "6", 0x37: "7", 0x38: "8", 0x39: "9",
    0x41: "A", 0x42: "B", 0x43: "C", 0x44: "D", 0x45: "E", 0x46: "F",
    0x47: "G", 0x48: "H", 0x49: "I", 0x4A: "J", 0x4B: "K", 0x4C: "L",
    0x4D: "M", 0x4E: "N", 0x4F: "O", 0x50: "P", 0x51: "Q", 0x52: "R",
    0x53: "S", 0x54: "T", 0x55: "U", 0x56: "V", 0x57: "W", 0x58: "X",
    0x59: "Y", 0x5A: "Z", 0x5B: "Win", 0x5C: "Win",
    0x6B: "Num+", 0x6D: "Num-", 0x6E: "Num.", 0x90: "NumLock",
}


def vk_name(vk):
    if 0x70 <= vk <= 0x7B:
        return "F%d" % (vk - 0x6F)
    return _VK_NAMES.get(vk, "VK 0x%02X" % vk)


def format_key(combo):
    parts = []
    if combo.get("ctrl"):
        parts.append("Ctrl")
    if combo.get("alt"):
        parts.append("Alt")
    if combo.get("shift"):
        parts.append("Shift")
    parts.append(vk_name(combo.get("vk", 0)))
    return "+".join(parts)


def parse_version(tag):
    nums = re.findall(r"\d+", tag or "")
    return tuple(int(n) for n in nums[:3])


def version_gt(a, b):
    return parse_version(a) > parse_version(b)


def update_zip_name(tag):
    return "KikitaWoWVoice-%s.zip" % tag.lstrip("v")


def asset_url(release, name):
    for a in release.get("assets", []):
        if a.get("name") == name:
            return a.get("browser_download_url")
    return None


def find_asset(release, name):
    for a in release.get("assets", []):
        if a.get("name") == name:
            return a
    return None


# ---------------- сеть: GitHub Releases ----------------
def http_get_json(url, timeout=20):
    req = urllib.request.Request(url, headers={"User-Agent": "KikitaWoWVoice/%s" % VERSION,
                                               "Accept": "application/vnd.github+json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode("utf-8"))


def latest_release():
    return http_get_json(GITHUB_API)


def download_file(url, dest, log=print):
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    req = urllib.request.Request(url, headers={"User-Agent": "KikitaWoWVoice/%s" % VERSION})
    with urllib.request.urlopen(req, timeout=60) as r, open(dest, "wb") as f:
        total = int(r.headers.get("Content-Length") or 0)
        done = 0
        while True:
            chunk = r.read(1024 * 256)
            if not chunk:
                break
            f.write(chunk)
            done += len(chunk)
            if total and done % (1024 * 1024) < len(chunk):
                log("  %d / %d МБ" % (done // (1024 * 1024), total // (1024 * 1024)))
    return dest


# ---------------- ассеты: voice.exe / слова / модель ----------------
def sync_bundled(log=print):
    """Развернуть встроенные файлы из бандла в %LOCALAPPDATA% (один раз / при смене)."""
    src, dst = bundle_dir(), app_data_dir()
    os.makedirs(dst, exist_ok=True)
    for name in BUNDLED:
        s, d = os.path.join(src, name), os.path.join(dst, name)
        if not os.path.exists(s):
            continue
        if os.path.exists(d) and os.path.getsize(d) == os.path.getsize(s):
            continue
        shutil.copyfile(s, d)
        log("развёрнут %s" % name)
    return dst


def model_dir():
    return os.path.join(app_data_dir(), "model")


def model_ready():
    return all(os.path.exists(os.path.join(model_dir(), f)) for f in MODEL_FILES)


def ensure_model(model_url=None, log=print):
    if model_ready():
        return True
    if not model_url:
        try:
            rel = latest_release()
        except Exception as e:
            log("моделька: не удалось спросить GitHub (%s)" % e)
            return False
        model_url = asset_url(rel, MODEL_ASSET)
        if not model_url:
            log("моделька: ассет %s не найден в последнем релизе" % MODEL_ASSET)
            return False
    log("скачиваю модельку…")
    tmp = os.path.join(app_data_dir(), "model.zip")
    try:
        download_file(model_url, tmp, log=log)
        with zipfile.ZipFile(tmp) as z:
            z.extractall(model_dir())
    except Exception as e:
        log("моделька: ошибка загрузки (%s)" % e)
        return False
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)
    ok = model_ready()
    log("моделька: %s" % ("готово" if ok else "файлы не на месте"))
    return ok


# ---------------- обновление себя ----------------
def check_update():
    """-> (tag, release) если есть новее, иначе (None, release); бросает при сети."""
    rel = latest_release()
    tag = rel.get("tag_name", "")
    if tag and version_gt(tag, VERSION):
        return tag, rel
    return None, rel


def apply_update(tag, rel):
    """Скачать релизный zip, обновить аддон и себя; перезапустить новый EXE."""
    url = asset_url(rel, update_zip_name(tag))
    if not url:
        raise RuntimeError("в релизе %s нет %s" % (tag, update_zip_name(tag)))
    staging = os.path.join(app_data_dir(), "updates", tag)
    os.makedirs(staging, exist_ok=True)
    zpath = os.path.join(staging, update_zip_name(tag))
    download_file(url, zpath)
    with zipfile.ZipFile(zpath) as z:
        z.extractall(staging)
    # аддон -> Interface/AddOns
    cfg = load_config()
    if cfg.get("wow_dir"):
        src_addon = os.path.join(staging, "addon", "KikitaWoWVoice")
        if os.path.isdir(src_addon):
            dst = os.path.join(cfg["wow_dir"], "Interface", "AddOns", "KikitaWoWVoice")
            if os.path.isdir(dst):
                shutil.rmtree(dst)
            shutil.copytree(src_addon, dst)
    # сам EXE -> замена через батник (работающий процесс файл не отдаёт)
    if getattr(sys, "frozen", False):
        new_exe = os.path.join(staging, "KikitaWoWVoice.exe")
        cur = exe_path()
        bat = os.path.join(staging, "relaunch.bat")
        with open(bat, "w", encoding="utf-8") as f:
            f.write('@echo off\r\ntimeout /t 2 /nobreak >nul\r\n'
                    'copy /Y "%s" "%s"\r\nstart "" "%s"\r\n'
                    'del "%%~f0"\r\n' % (new_exe, cur, cur))
        subprocess.Popen([bat], creationflags=subprocess.CREATE_NO_WINDOW |
                         getattr(subprocess, "DETACHED_PROCESS", 0))
        os._exit(0)
    return True


# ---------------- Win32: ввод, окна ----------------
user32 = ctypes.windll.user32
kernel32 = ctypes.windll.kernel32

HOOKPROC = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_int, wt.WPARAM, wt.LPARAM)
user32.CallNextHookEx.argtypes = [wt.HHOOK, ctypes.c_int, wt.WPARAM, wt.LPARAM]
user32.CallNextHookEx.restype = ctypes.c_long
user32.SetWindowsHookExW.argtypes = [ctypes.c_int, HOOKPROC, ctypes.c_void_p, wt.DWORD]
user32.SetWindowsHookExW.restype = wt.HHOOK
user32.GetAsyncKeyState.argtypes = [ctypes.c_int]
user32.GetAsyncKeyState.restype = ctypes.c_short
user32.GetForegroundWindow.restype = wt.HWND

VK = {"ctrl": 0x11, "alt": 0x12, "shift": 0x10}
VK_RETURN = 0x0D
WM_KEYDOWN = 0x0100
WM_KEYUP = 0x0102
LLKHF_INJECTED = 0x100
KEYEVENTF_KEYUP = 0x0002
KEYEVENTF_UNICODE = 0x0004
INPUT_KEYBOARD = 1


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [("wVk", wt.WORD), ("wScan", wt.WORD), ("dwFlags", wt.DWORD),
                ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_void_p)]


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [("dx", wt.LONG), ("dy", wt.LONG), ("mouseData", wt.DWORD),
                ("dwFlags", wt.DWORD), ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_void_p)]


class INPUT(ctypes.Structure):
    class _U(ctypes.Union):
        _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT)]
    _fields_ = [("type", wt.DWORD), ("u", _U)]


def _key(vk=0, flags=0):
    return INPUT(INPUT_KEYBOARD, INPUT._U(ki=KEYBDINPUT(vk, 0, flags, 0, None)))


def _uni(code, flags=0):
    return INPUT(INPUT_KEYBOARD, INPUT._U(ki=KEYBDINPUT(0, code, flags | KEYEVENTF_UNICODE, 0, None)))


def _send(events):
    arr = (INPUT * len(events))(*events)
    user32.SendInput(len(events), arr, ctypes.sizeof(INPUT))


def send_vk(vk):
    _send([_key(vk), _key(vk, KEYEVENTF_KEYUP)])


def send_combo(combo):
    mods = [m for m in ("ctrl", "alt", "shift") if combo.get(m)]
    evs = [_key(VK[m]) for m in mods]
    evs.append(_key(combo["vk"]))
    evs.append(_key(combo["vk"], KEYEVENTF_KEYUP))
    evs.extend(_key(VK[m], KEYEVENTF_KEYUP) for m in reversed(mods))
    _send(evs)


def type_text(text):
    raw = text.encode("utf-16-le")
    evs = []
    for i in range(0, len(raw) - 1, 2):
        code = raw[i] | (raw[i + 1] << 8)
        evs.append(_uni(code))
        evs.append(_uni(code, KEYEVENTF_KEYUP))
    if evs:
        _send(evs)


def list_windows():
    found = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def cb(hwnd, _):
        if user32.IsWindowVisible(hwnd):
            buf = ctypes.create_unicode_buffer(256)
            user32.GetWindowTextW(hwnd, buf, 256)
            if buf.value.strip():
                found.append((hwnd, buf.value))
        return True

    user32.EnumWindows(cb, 0)
    return found


def find_window(regex):
    pat = re.compile(regex)
    for hwnd, title in list_windows():
        if pat.search(title):
            return hwnd, title
    return None, None


def focus_window(hwnd):
    if user32.IsIconic(hwnd):
        user32.ShowWindow(hwnd, 9)  # SW_RESTORE
    fg = user32.GetForegroundWindow()
    if fg == hwnd:
        return
    # "фейковый Alt" снимает foreground-lock Windows
    user32.keybd_event(VK["alt"], 0, 0, 0)
    user32.keybd_event(VK["alt"], 0, KEYEVENTF_KEYUP, 0)
    tid_fg = user32.GetWindowThreadProcessId(fg, None)
    tid_cur = kernel32.GetCurrentThreadId()
    user32.AttachThreadInput(tid_cur, tid_fg, True)
    user32.SetForegroundWindow(hwnd)
    user32.AttachThreadInput(tid_cur, tid_fg, False)


def ensure_foreground(hwnd, timeout=1.5):
    deadline = time.time() + timeout
    while True:
        if user32.GetForegroundWindow() == hwnd:
            return True
        if time.time() > deadline:
            return False
        focus_window(hwnd)
        time.sleep(0.08)


# ---------------- аудио ----------------
def pick_mic(cfg):
    import sounddevice as sd
    name = cfg.get("mic")
    if not name:
        return sd.default.device[0], None
    for i, d in enumerate(sd.query_devices()):
        if d["max_input_channels"] > 0 and name.lower() in d["name"].lower():
            return i, d["name"]
    raise RuntimeError("Микрофон не найден: %r" % name)


class Recorder:
    def __init__(self, cfg):
        self.cfg = cfg
        self.chunks = []
        self.stream = None
        self.rate = 16000

    def start(self):
        import sounddevice as sd
        self.chunks = []
        dev, _ = pick_mic(self.cfg)
        self.rate = int(sd.query_devices(dev)["default_samplerate"])
        self.stream = sd.InputStream(device=dev, channels=1, samplerate=self.rate,
                                     dtype="int16", callback=self._cb)
        self.stream.start()

    def _cb(self, indata, frames, t, status):
        self.chunks.append(indata.copy())

    def stop(self):
        if self.stream:
            self.stream.stop()
            self.stream.close()
            self.stream = None
        return b"".join(c.tobytes() for c in self.chunks)


def write_wav(path, pcm, rate):
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(pcm)


def transcribe(cfg, wav_path):
    out_path = wav_path + ".txt"
    exe = os.path.join(app_data_dir(), "voice.exe")
    r = subprocess.run([exe, wav_path, out_path, cfg.get("lang", "ru")],
                       cwd=app_data_dir(), capture_output=True, timeout=120)
    text = ""
    if os.path.exists(out_path):
        with open(out_path, encoding="utf-8", errors="replace") as f:
            text = f.read().strip()
        os.remove(out_path)
    if r.returncode != 0:
        log("voice.exe error: %s" % r.stderr.decode("utf-8", "replace").strip())
    return text


def inject_text(cfg, hwnd, text):
    if not ensure_foreground(hwnd):
        raise RuntimeError("окно не вышло на передний план — печать отменена")
    time.sleep(cfg.get("step_delay", 0.12))
    send_combo(cfg.get("secret", DEFAULTS["secret"]))
    time.sleep(cfg.get("step_delay", 0.12) + 0.05)
    send_vk(VK_RETURN)
    time.sleep(cfg.get("step_delay", 0.12))
    type_text(text)
    time.sleep(cfg.get("step_delay", 0.12))
    if cfg.get("auto_send", True):
        send_vk(VK_RETURN)


def beep(freq, ms):
    try:
        import winsound
        winsound.Beep(freq, ms)
    except Exception:
        pass


def log(msg):
    line = "[%s] %s" % (time.strftime("%H:%M:%S"), msg)
    print(line, flush=True)
    try:
        with open(os.path.join(app_data_dir(), "helper.log"), "a", encoding="utf-8") as f:
            f.write(line + "\n")
    except Exception:
        pass


# ---------------- PTT hook ----------------
class _KBDLLHOOKSTRUCT(ctypes.Structure):
    _fields_ = [("vkCode", wt.DWORD), ("scanCode", wt.DWORD), ("flags", wt.DWORD),
                ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_void_p)]


class PttHook:
    """Ловит PTT и захват клавиши при переназначении. PTT берётся из cfg на лету."""

    def __init__(self, cfg, on_press, on_release, on_capture=None):
        self.cfg = cfg
        self.on_press = on_press
        self.on_release = on_release
        self.on_capture = on_capture
        self.pressed = False
        self.capturing = False
        self.hook = None
        self._proc = None

    def _mods_down(self):
        return {m: (user32.GetAsyncKeyState(VK[m]) & 0x8000) != 0
                for m in ("ctrl", "alt", "shift")}

    def _cb(self, nCode, wParam, lParam):
        if nCode >= 0:
            ll = ctypes.cast(lParam, ctypes.POINTER(_KBDLLHOOKSTRUCT)).contents
            if not (ll.flags & LLKHF_INJECTED):
                if self.capturing and wParam == WM_KEYDOWN:
                    if ll.vkCode not in (0x10, 0x11, 0x12):  # не голый модификатор
                        combo = self._mods_down()
                        combo["vk"] = ll.vkCode
                        self.capturing = False
                        if self.on_capture:
                            self.on_capture(combo)
                        return 1
                ptt = self.cfg.get("ptt", DEFAULTS["ptt"])
                if ll.vkCode == ptt.get("vk"):
                    mods = self._mods_down()
                    if all(mods[m] == bool(ptt.get(m)) for m in ("ctrl", "alt", "shift")):
                        if wParam == WM_KEYDOWN and not self.pressed:
                            self.pressed = True
                            self.on_press()
                            return 1  # проглотить
                        if wParam == WM_KEYUP and self.pressed:
                            self.pressed = False
                            self.on_release()
                            return 1  # проглотить
        return user32.CallNextHookEx(self.hook, nCode, wParam, lParam)

    def install(self):
        self._proc = HOOKPROC(self._cb)
        self.hook = user32.SetWindowsHookExW(13, self._proc, None, 0)  # WH_KEYBOARD_LL
        if not self.hook:
            raise SystemExit("Не удалось поставить клавиатурный хук (err=%d)" % kernel32.GetLastError())

    def run(self):
        class MSG(ctypes.Structure):
            _fields_ = [("hwnd", wt.HWND), ("message", wt.UINT), ("wParam", wt.WPARAM),
                        ("lParam", wt.LPARAM), ("time", wt.DWORD), ("pt", wt.POINT)]
        msg = MSG()
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            pass


def worker(q, cfg):
    rec = None
    t0 = 0.0
    tmpdir = tempfile.mkdtemp(prefix="kikita_voice_")
    while True:
        cmd = q.get()
        if cmd == "press":
            rec = Recorder(cfg)
            try:
                rec.start()
                t0 = time.time()
                log("запись…")
            except Exception as e:
                log("ошибка записи: %s" % e)
                beep(300, 300)
                rec = None
        elif cmd == "release":
            if rec is None:
                continue
            dur = time.time() - t0
            pcm, rate = rec.stop(), rec.rate
            rec = None
            if dur < cfg.get("min_sec", 0.25):
                beep(300, 200)
                continue
            wav = os.path.join(tmpdir, "rec_%d.wav" % int(time.time() * 1000))
            write_wav(wav, pcm, rate)
            try:
                text = transcribe(cfg, wav)
            finally:
                if os.path.exists(wav):
                    os.remove(wav)
            log("%.1fс запись -> %r" % (dur, text))
            if not text:
                beep(300, 300)
                continue
            hwnd, title = find_window(cfg.get("window_regex", DEFAULTS["window_regex"]))
            if not hwnd:
                log("окно игры не найдено")
                beep(300, 300)
                continue
            try:
                inject_text(cfg, hwnd, text)
                log("отправлено в %r" % title)
                beep(1000, 80)
            except Exception as e:
                log("ошибка инъекции: %s" % e)
                beep(300, 300)


# ---------------- трей ----------------
def make_icon():
    from PIL import Image, ImageDraw
    img = Image.new("RGBA", (64, 64), (30, 30, 34, 255))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle([24, 8, 40, 42], 8, fill=(255, 255, 255, 255))
    d.arc([12, 8, 52, 52], 20, 160, fill=(255, 255, 255, 255), width=4)
    d.line([32, 52, 32, 58], fill=(255, 255, 255, 255), width=4)
    d.line([20, 58, 44, 58], fill=(255, 255, 255, 255), width=4)
    return img


def run_tray(cfg, hook, q):
    import pystray
    from pystray import Menu, MenuItem

    def status_text(item):
        return "Клавиша: %s" % format_key(cfg.get("ptt", DEFAULTS["ptt"]))

    def change_key(icon, item):
        hook.capturing = True
        icon.notify("Нажми новую клавишу (с модификаторами, если нужны)", "Kikita WoW Voice")

    def on_capture(combo):
        cfg["ptt"] = combo
        save_config(cfg)
        log("PTT изменён: %s" % format_key(combo))
        if getattr(run_tray, "icon", None):
            run_tray.icon.notify("Новая клавиша: %s" % format_key(combo), "Kikita WoW Voice")

    def test_mic(icon, item):
        def _t():
            try:
                dev, name = pick_mic(cfg)
                log("микрофон: %s (%s)" % (dev, name))
                icon.notify("Микрофон ок: %s" % (name or dev), "Kikita WoW Voice")
            except Exception as e:
                icon.notify("Микрофон: %s" % e, "Kikita WoW Voice")
        threading.Thread(target=_t, daemon=True).start()

    def check(icon, item):
        def _t():
            try:
                tag, rel = check_update()
                if tag:
                    icon.notify("Есть обновление: %s" % tag, "Kikita WoW Voice")
                    apply_update(tag, rel)
                else:
                    icon.notify("Обновлений нет (версия %s)" % VERSION, "Kikita WoW Voice")
            except Exception as e:
                icon.notify("Проверка обновлений: %s" % e, "Kikita WoW Voice")
        threading.Thread(target=_t, daemon=True).start()

    def set_wow_dir(icon, item):
        try:
            import tkinter as tk
            from tkinter import filedialog
            root = tk.Tk()
            root.withdraw()
            d = filedialog.askdirectory(title="Папка WoW (там Wow.exe)")
            root.destroy()
            if d:
                cfg["wow_dir"] = d
                save_config(cfg)
                log("папка игры: %s" % d)
        except Exception as e:
            log("диалог папки: %s" % e)

    def exit_app(icon, item):
        icon.stop()
        os._exit(0)

    hook.on_capture = on_capture
    icon = pystray.Icon(APP_NAME, make_icon(), "Kikita WoW Voice", menu=Menu(
        MenuItem(status_text, None, enabled=False),
        MenuItem("Сменить клавишу…", change_key),
        MenuItem("Тест микрофона", test_mic),
        MenuItem("Проверить обновления", check),
        MenuItem("Папка игры…", set_wow_dir),
        MenuItem("Выход", exit_app),
    ))
    run_tray.icon = icon
    icon.run()


# ---------------- режимы ----------------
def cmd_list(cfg):
    print("=== окна ===")
    for hwnd, title in list_windows():
        print("  %s  %r" % (hwnd, title))
    print("=== аудио ===")
    import sounddevice as sd
    print(sd.query_devices())
    print("устройство по умолчанию (вход):", sd.default.device)


def cmd_record_test(cfg, secs):
    dev, devname = pick_mic(cfg)
    log("пишу %.1fс в %r…" % (secs, devname))
    import sounddevice as sd
    chunks = []
    rate = int(sd.query_devices(dev)["default_samplerate"])
    with sd.InputStream(device=dev, channels=1, samplerate=rate, dtype="int16",
                        callback=lambda i, f, t, s: chunks.append(i.copy())):
        time.sleep(secs)
    wav = os.path.join(tempfile.gettempdir(), "kikita_test.wav")
    write_wav(wav, b"".join(c.tobytes() for c in chunks), rate)
    text = transcribe(cfg, wav)
    os.remove(wav)
    log("распознано: %r" % text)


def cmd_test_type(cfg, text, window=None):
    if window:
        cfg["window_regex"] = window
    hwnd, title = find_window(cfg.get("window_regex", DEFAULTS["window_regex"]))
    if not hwnd:
        log("окно не найдено")
        return
    try:
        inject_text(cfg, hwnd, text)
        log("test-type напечатан в %r" % title)
    except RuntimeError as e:
        log("ОТМЕНА: %s" % e)


def cmd_selftest():
    ok = True

    def check(name, cond):
        nonlocal ok
        print("%s %s" % ("ok  " if cond else "FAIL", name))
        ok = ok and cond

    check("format_key V", format_key({"ctrl": True, "alt": True, "shift": False, "vk": 0x56}) == "Ctrl+Alt+V")
    check("format_key F5", format_key({"ctrl": False, "alt": False, "shift": False, "vk": 0x74}) == "F5")
    check("vk_name digit", vk_name(0x31) == "1")
    check("parse_version v1.2.3", parse_version("v1.2.3") == (1, 2, 3))
    check("version_gt", version_gt("v0.2.0", "0.1.0") and not version_gt("0.1.0", "v0.1.0"))
    check("update_zip_name", update_zip_name("v1.0.1") == "KikitaWoWVoice-1.0.1.zip")
    rel = {"assets": [{"name": MODEL_ASSET, "browser_download_url": "https://x/model.zip"}]}
    check("asset_url", asset_url(rel, MODEL_ASSET) == "https://x/model.zip")
    check("asset_url missing", asset_url(rel, "nope") is None)
    cfg = load_config(path=os.path.join(tempfile.gettempdir(), "no_such_cfg.json"))
    check("defaults ptt", cfg["ptt"]["vk"] == 0x56)
    tmp = os.path.join(tempfile.gettempdir(), "kwv_cfg_test.json")
    cfg["ptt"] = {"ctrl": False, "alt": False, "shift": False, "vk": 0x74}
    save_config(cfg, path=tmp)
    check("config roundtrip", load_config(path=tmp)["ptt"]["vk"] == 0x74)
    os.remove(tmp)
    print("SELFTEST %s" % ("PASSED" if ok else "FAILED"))
    return 0 if ok else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--record-test", type=float, metavar="SEC")
    ap.add_argument("--test-type", metavar="TEXT")
    ap.add_argument("--window", metavar="REGEX")
    ap.add_argument("--download-model", action="store_true")
    ap.add_argument("--model-url", metavar="URL", help="URL zip-модели вместо GitHub Releases")
    ap.add_argument("--check-update", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args()

    if args.selftest:
        return cmd_selftest()

    cfg = load_config()
    if args.list:
        cmd_list(cfg)
        return 0
    if args.record_test:
        cmd_record_test(cfg, args.record_test)
        return 0
    if args.test_type:
        cmd_test_type(cfg, args.test_type, args.window)
        return 0
    if args.download_model:
        return 0 if ensure_model(model_url=args.model_url) else 1
    if args.check_update:
        try:
            tag, _rel = check_update()
        except Exception as e:
            print("ошибка проверки: %s" % e)
            return 1
        if tag:
            print("есть обновление: %s" % tag)
            return 2
        print("обновлений нет (версия %s)" % VERSION)
        return 0

    # основной режим: трей + PTT
    sync_bundled()
    if not model_ready():
        threading.Thread(target=lambda: ensure_model(), daemon=True).start()
    q = queue.Queue()
    threading.Thread(target=worker, args=(q, cfg), daemon=True).start()
    hook = PttHook(cfg, lambda: q.put("press"), lambda: q.put("release"))
    hook.install()
    _, title = find_window(cfg.get("window_regex", DEFAULTS["window_regex"]))
    log("готов. Держи %s и говори. Окно игры: %r" % (format_key(cfg.get("ptt", DEFAULTS["ptt"])),
                                                     title or "НЕ НАЙДЕНО (запусти игру)"))
    threading.Thread(target=hook.run, daemon=True).start()
    run_tray(cfg, hook, q)
    return 0


if __name__ == "__main__":
    sys.exit(main())
