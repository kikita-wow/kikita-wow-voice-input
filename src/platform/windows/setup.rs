//! Установка, обновление и удаление.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use super::system::{delete_registry_key, delete_registry_value, set_registry_string, stop_running};
use super::ui::{ask, key_text, message, pick_game, with_progress};
use crate::config::{Config, home, now};
use crate::{Res, app, game, log, speech};

const EXE: &str = "KikitaWoWVoice.exe";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KikitaWoWVoice";
const NAME: &str = "KikitaWoWVoice";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn installed_exe() -> PathBuf {
    home().join(EXE)
}

pub fn update_file() -> PathBuf {
    home().join("update.exe")
}

fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

pub fn run_installer() -> i32 {
    init();
    if current_exe().to_string_lossy().eq_ignore_ascii_case(&installed_exe().to_string_lossy()) {
        let _ = start_agent();
        message("Программа работает: значок с микрофоном у часов. Настройки в игре: /kiv", false);
        return 0;
    }

    let mut cfg = Config::load();
    let known = cfg.games.clone();
    let mut games = with_progress("Ищу World of Warcraft", |p| {
        p.step("Проверяю ярлыки и диски, это займёт до минуты");
        game::find_clients(&known, Duration::from_secs(60))
    });
    loop {
        if games.is_empty() {
            let text = "Не нашёл клиент World of Warcraft 3.3.5a. Покажите папку, где лежит Wow.exe.";
            if ask("Где игра?", text, &[(1, "Выбрать папку"), (2, "Отмена")]) != 1 {
                return 1;
            }
            games.extend(pick_game());
            continue;
        }
        let list: Vec<String> = games.iter().map(|g| g.display().to_string()).collect();
        let text = format!(
            "Игра найдена:\n{}\n\nПрограмма поставит туда аддон, скачает модель распознавания (35 МБ) и будет сама включаться вместе с игрой.",
            list.join("\n")
        );
        match ask("Установить голосовой ввод?", &text, &[(1, "Установить"), (2, "Другая папка"), (3, "Отмена")]) {
            1 => break,
            2 => {
                if let Some(dir) = pick_game() {
                    games = vec![dir];
                }
            }
            _ => return 1,
        }
    }

    if cfg.stamp == 0 {
        cfg.lang = default_lang(&games).into();
        cfg.stamp = now();
    }
    let result = with_progress("Устанавливаю", |p| install(&mut cfg, &games, p));
    let warnings = match result {
        Ok(w) => w,
        Err(e) => {
            log(&format!("установка не удалась: {e}"));
            message(&e, true);
            return 1;
        }
    };
    let mut text = format!(
        "Запустите игру, зажмите {} и говорите. Отпустите клавишу, и сообщение уйдёт в чат.\n\n\
         Сменить клавишу и микрофон: /kiv в чате игры.\nЕсли игра сейчас открыта, перезапустите её.",
        key_text(&cfg.key)
    );
    for w in warnings {
        text += &format!("\n\nВнимание: {w}");
    }
    ask("Готово", &text, &[(1, "Закрыть")]);
    0
}

fn install(cfg: &mut Config, games: &[PathBuf], p: &super::ui::Progress) -> Res<Vec<String>> {
    p.step("Копирую программу");
    copy_self()?;
    p.step("Ставлю аддон");
    let mut warnings = app::install_everywhere(cfg, games);
    if warnings.len() == games.len() {
        return Err(warnings.join("\n"));
    }
    cfg.save()?;
    register()?;
    p.step("Скачиваю модель");
    if let Err(e) = speech::download_model(&|done, total| p.bytes(done, total)) {
        // Не повод бросать установку: программа повторит загрузку при запуске игры.
        warnings.push(format!("{e}. Модель скачается при запуске игры."));
    }
    p.step("Запускаю");
    start_agent()?;
    Ok(warnings)
}

/// Русский и украинский узнаём по системе и по языку клиента.
fn default_lang(games: &[PathBuf]) -> &'static str {
    match unsafe { GetUserDefaultUILanguage() } & 0x3FF {
        0x22 => "uk",
        0x19 | 0x23 | 0x3F => "ru",
        _ if games.iter().any(|g| g.join("Data").join("ruRU").is_dir()) => "ru",
        _ => "en",
    }
}

fn copy_self() -> Res<()> {
    let to = installed_exe();
    std::fs::create_dir_all(home()).map_err(|e| e.to_string())?;
    stop_running(&to);
    let mut last = String::new();
    // Завершённый процесс отпускает файл не сразу.
    for _ in 0..20 {
        match std::fs::copy(current_exe(), &to) {
            Ok(_) => {
                // Метка «скачано из интернета» переехала бы вместе с файлом и мешала автозапуску.
                let _ = std::fs::remove_file(format!("{}:Zone.Identifier", to.display()));
                return Ok(());
            }
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!("Не удалось записать {}: {last}", to.display()))
}

/// Автозапуск и строка в «Установленных приложениях». Только для текущего пользователя.
fn register() -> Res<()> {
    let exe = installed_exe().display().to_string();
    let values = [
        (RUN_KEY, NAME, format!("\"{exe}\" --agent")),
        (UNINSTALL_KEY, "DisplayName", "Kikita WoW Voice".into()),
        (UNINSTALL_KEY, "DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        (UNINSTALL_KEY, "Publisher", "Kikita13".into()),
        (UNINSTALL_KEY, "DisplayIcon", exe.clone()),
        (UNINSTALL_KEY, "UninstallString", format!("\"{exe}\" --uninstall")),
    ];
    for (key, name, value) in values {
        set_registry_string(key, name, &value).map_err(|e| super::err("Автозапуск не включён", e))?;
    }
    Ok(())
}

fn start_agent() -> Res<()> {
    Command::new(installed_exe()).arg("--agent").spawn().map(|_| ()).map_err(|e| format!("Программа не запустилась: {e}"))
}

/// Запущен скачанный файл новой версии: молча встаёт на место старой.
pub fn run_update() -> i32 {
    init();
    let mut cfg = Config::load();
    let games = cfg.games.clone();
    let result = copy_self().and_then(|_| {
        let errors = app::install_everywhere(&mut cfg, &games);
        register()?;
        start_agent()?;
        if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
    });
    if let Err(e) = result {
        log(&format!("обновление: {e}"));
        message(&e, true);
        return 1;
    }
    0
}

pub fn run_uninstall() -> i32 {
    init();
    let text = "Будут удалены программа, модель распознавания и аддон из папки игры.";
    if ask("Удалить Kikita WoW Voice?", text, &[(1, "Удалить"), (2, "Отмена")]) != 1 {
        return 1;
    }
    stop_running(&installed_exe());
    for dir in Config::load().games {
        if let Err(e) = game::remove_addon(&dir) {
            message(&format!("Аддон остался в {}: {e}", game::addon_dir(&dir).display()), true);
        }
    }
    delete_registry_value(RUN_KEY, NAME);
    delete_registry_key(UNINSTALL_KEY);
    // Себя удалить нельзя, пока работаем: это сделает cmd после нашего выхода.
    let tail = format!("/c ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", home().display());
    let _ = Command::new("cmd").raw_arg(tail).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW).spawn();
    0
}

// ---------------------------------------------------------------- права администратора

/// Перезапускает exe с запросом прав; `wait`: дождаться конца и проверить код.
pub fn run_as_admin(exe: &Path, args: &str, wait: bool) -> Res<()> {
    let (file, args) = (HSTRING::from(exe.as_os_str()), HSTRING::from(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: HWND::default(),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| super::err("Нет прав администратора", e))?;
        if !info.hProcess.is_invalid() {
            if wait {
                WaitForSingleObject(info.hProcess, INFINITE);
            }
            let _ = CloseHandle(info.hProcess);
        }
    }
    Ok(())
}

pub fn install_addon_elevated(dir: &Path) -> Res<()> {
    run_as_admin(&current_exe(), &format!("--install-addon \"{}\"", dir.display()), true)
}

/// Выполняется с правами администратора: ставит аддон и открывает его папку для записи,
/// чтобы дальше программа обновляла State.lua без повышенных прав.
pub fn grant_and_install_addon(dir: &Path) -> i32 {
    if !game::is_client(dir) {
        return 1;
    }
    if let Err(e) = game::write_addon(dir) {
        log(&format!("аддон: {e}"));
        return 1;
    }
    // S-1-5-32-545: группа «Пользователи», под этим именем есть в Windows на любом языке.
    let status = Command::new("icacls")
        .arg(game::addon_dir(dir))
        .args(["/grant", "*S-1-5-32-545:(OI)(CI)M", "/T", "/Q"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    !status.is_ok_and(|s| s.success()) as i32
}
