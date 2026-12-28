# -*- coding: utf-8 -*-
"""
KikitaWoWVoiceSetup.exe — установщик.

1. Находит папку WoW (Wow.exe + Interface\\AddOns), иначе спрашивает.
2. Копирует аддон в Interface\\AddOns\\KikitaWoWVoice.
3. Копирует помощник в %LOCALAPPDATA%\\KikitaWoWVoice\\KikitaWoWVoice.exe.
4. Пишет wow_dir в config.json, ярлык на рабочем столе, запускает помощник.

Режим:  setup.exe [--wow-dir PATH] [--no-launch] [--selftest]
"""
import argparse
import json
import os
import shutil
import subprocess
import sys

APP_NAME = "KikitaWoWVoice"
ADDON_NAME = "KikitaWoWVoice"


def app_data_dir():
    base = os.environ.get("LOCALAPPDATA") or os.path.expanduser(
        os.path.join("~", "AppData", "Local"))
    return os.path.join(base, APP_NAME)


def bundle_dir():
    if getattr(sys, "frozen", False):
        return getattr(sys, "_MEIPASS", os.path.dirname(sys.executable))
    return os.path.dirname(os.path.abspath(__file__))


def is_wow_dir(d):
    return (os.path.isfile(os.path.join(d, "Wow.exe"))
            and os.path.isdir(os.path.join(d, "Interface", "AddOns")))


def find_wow_dir():
    """Сканировать диски и Desktop; вернуть первый каталог с Wow.exe."""
    candidates = []
    for letter in "CDEFG":
        root = letter + ":\\"
        if not os.path.isdir(root):
            continue
        try:
            for entry in os.listdir(root):
                candidates.append(os.path.join(root, entry))
        except OSError:
            pass
    desktop = os.path.join(os.path.expanduser("~"), "Desktop")
    if os.path.isdir(desktop):
        candidates.append(desktop)
    for d in candidates:
        if is_wow_dir(d):
            return d
    return None


def ask_wow_dir():
    import tkinter as tk
    from tkinter import filedialog
    root = tk.Tk()
    root.withdraw()
    d = filedialog.askdirectory(title="Папка WoW (там Wow.exe)")
    root.destroy()
    return d or None


def install_addon(wow_dir, src_addon):
    dst = os.path.join(wow_dir, "Interface", "AddOns", ADDON_NAME)
    if os.path.isdir(dst):
        shutil.rmtree(dst)
    shutil.copytree(src_addon, dst)
    return dst


def install_helper(src_exe):
    dst_dir = app_data_dir()
    os.makedirs(dst_dir, exist_ok=True)
    dst = os.path.join(dst_dir, APP_NAME + ".exe")
    if os.path.abspath(src_exe) != os.path.abspath(dst):
        shutil.copyfile(src_exe, dst)
    return dst


def set_wow_dir_config(wow_dir):
    path = os.path.join(app_data_dir(), "config.json")
    cfg = {}
    if os.path.exists(path):
        try:
            with open(path, encoding="utf-8") as f:
                cfg = json.load(f)
        except Exception:
            cfg = {}
    cfg["wow_dir"] = wow_dir
    with open(path, "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False, indent=2)
    return path


def make_shortcut(target):
    """Ярлык на рабочем столе через PowerShell (без COM-зависимостей в PyInstaller)."""
    desktop = os.path.join(os.path.expanduser("~"), "Desktop")
    lnk = os.path.join(desktop, APP_NAME + ".lnk")
    ps = ('$s=(New-Object -ComObject WScript.Shell).CreateShortcut("%s");'
          '$s.TargetPath="%s";$s.Save()' % (lnk, target))
    subprocess.run(["powershell", "-NoProfile", "-Command", ps],
                   capture_output=True)
    return lnk


def install(wow_dir, launch=True, log=print):
    src_addon = os.path.join(bundle_dir(), "addon", ADDON_NAME)
    src_helper = os.path.join(bundle_dir(), "KikitaWoWVoice.exe")
    if not os.path.isdir(src_addon):
        raise RuntimeError("в бандле нет аддона: %s" % src_addon)
    if not os.path.isfile(src_helper):
        raise RuntimeError("в бандле нет помощника: %s" % src_helper)
    if not is_wow_dir(wow_dir):
        raise RuntimeError("не папка WoW: %s" % wow_dir)
    dst_addon = install_addon(wow_dir, src_addon)
    log("аддон -> %s" % dst_addon)
    helper = install_helper(src_helper)
    log("помощник -> %s" % helper)
    set_wow_dir_config(wow_dir)
    log("config: wow_dir=%s" % wow_dir)
    lnk = make_shortcut(helper)
    log("ярлык -> %s" % lnk)
    if launch:
        subprocess.Popen([helper], creationflags=subprocess.DETACHED_PROCESS)
        log("помощник запущен")
    return helper


def cmd_selftest():
    ok = True

    def check(name, cond):
        nonlocal ok
        print("%s %s" % ("ok  " if cond else "FAIL", name))
        ok = ok and cond

    check("is_wow_dir rejects empty", not is_wow_dir(os.path.expanduser("~")))
    check("bundle_dir exists", os.path.isdir(bundle_dir()))
    check("app_data_dir name", os.path.basename(app_data_dir()) == APP_NAME)
    print("SELFTEST %s" % ("PASSED" if ok else "FAILED"))
    return 0 if ok else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--wow-dir", metavar="PATH")
    ap.add_argument("--no-launch", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args()
    if args.selftest:
        return cmd_selftest()
    wow_dir = args.wow_dir or find_wow_dir() or ask_wow_dir()
    if not wow_dir:
        print("папка WoW не найдена — установка отменена")
        return 1
    try:
        install(wow_dir, launch=not args.no_launch)
    except Exception as e:
        print("ошибка установки: %s" % e)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
