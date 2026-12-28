# Kikita WoW Voice

Голосовой ввод в чат **World of Warcraft 3.3.5a** (локальный клиент, напр. WoW Circle).

Держишь клавишу (по умолчанию **Ctrl+Alt+V**) → говоришь → отпускаешь →
речь распознаётся локально (tinyasr, модель en-ru-uk) → текст печатается
в чат игры и отправляется.

## Как устроено

Аддон (Lua) в 3.3.5a не умеет слушать микрофон, скачивать файлы и запускать
процессы — поэтому голосовой ввод живёт во внешнем помощнике, а аддон только
закрывает чат перед печатью (секретный макрос `/kiv go`).

| Часть | Что делает |
|---|---|
| `addon/KikitaWoWVoice/` | Lua-мост: `/kiv go`, `/kiv test`, закрытие чата |
| `helper/` | `KikitaWoWVoice.exe` — PTT-хук, запись, трей, обновления |
| `helper/bundle/` | `voice.exe` (tinyasr), `words.txt`, `fixes.txt` |
| `installer/` | установщик (в разработке) |

## Установка (v1)

1. Скачай `KikitaWoWVoice-<версия>.zip` из [Releases](https://github.com/kikita13/kikita-wow-voice/releases).
2. Распакуй `KikitaWoWVoice.exe` куда удобно, запусти.
3. При первом запуске помощник сам скачает модельку (~40 МБ) с GitHub Releases
   и развернёт `voice.exe` в `%LOCALAPPDATA%\KikitaWoWVoice`.
4. Скопируй `addon/KikitaWoWVoice` в `Interface/AddOns` папки игры.
5. В игре: макрос `/kiv go` на **Ctrl+Alt+Shift+V**.
6. В трее можно сменить клавишу PTT, поменять папку игры, проверить обновления.

## Обновления

Помощник проверяет GitHub Releases при запуске и по пункту меню
«Проверить обновления»: скачивает релизный zip, обновляет аддон в
`Interface/AddOns` и сам себя, перезапускается. Моделька скачивается один раз.

## Сборка помощника

```bat
cd helper
uv venv --python 3.12 .venv
uv pip install --python .venv sounddevice numpy pystray pillow pyinstaller
.venv\Scripts\python -m PyInstaller --onefile --windowed --name KikitaWoWVoice ^
  --collect-all sounddevice ^
  --add-data "bundle\voice.exe;." --add-data "bundle\words.txt;." --add-data "bundle\fixes.txt;." app.py
```

Проверка без железа: `dist\KikitaWoWVoice.exe --selftest`

## Требования

- Windows 10/11 x64
- WoW 3.3.5a (Interface 30300)
- Интернет только при первом запуске (моделька) и для обновлений
