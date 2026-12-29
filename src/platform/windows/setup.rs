//! Установка, обновление и удаление.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    SEE_MASK_NOCLOSEPROCESS, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use super::system::{
    create_link, delete_registry_key, delete_registry_value, desktop_dir, link_target,
    registry_flag, registry_string, set_registry_string, start_menu_dir, stop_running,
};
use super::ui::{Answer, Options, ask, ask_install, key_text, message, pick_game, with_progress};
use crate::config::{Config, home, now};
use crate::{Res, app, game, log, speech};

const EXE: &str = "KikitaWoWVoice.exe";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Здесь Windows помнит, что автозапуск выключили в диспетчере задач.
const APPROVED_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const UNINSTALL_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KikitaWoWVoice";
const NAME: &str = "KikitaWoWVoice";
const LINK: &str = "Kikita WoW Voice Input.lnk";
/// Ярлык, который ставила версия 0.1.
const OLD_LINK: &str = "KikitaWoWVoice.lnk";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn installed_exe() -> PathBuf {
    home().join(EXE)
}

/// Explicit install from the ecosystem manager. The chosen game path is passed
/// as one argument; no shell command, extra folder picker or default autostart.
pub fn install_managed(dir: &Path) -> i32 {
    init();
    let result = (|| -> Res<()> {
        if !game::is_client(dir) {
            return Err("Клиент WoW 3.3.5a не найден".into());
        }
        if super::running_game().is_some() {
            return Err("Закройте игру перед установкой".into());
        }
        let files = game::managed_files(dir)
            .into_iter()
            .chain([installed_exe(), home().join("config.json")]);
        let snapshot = crate::install_tx::Snapshot::capture(files)?;
        let names = [
            "DisplayName",
            "DisplayVersion",
            "Publisher",
            "DisplayIcon",
            "UninstallString",
        ];
        let registry: Vec<_> = names
            .iter()
            .map(|name| {
                (
                    *name,
                    registry_string(HKEY_CURRENT_USER, UNINSTALL_KEY, name),
                )
            })
            .collect();
        let mut cfg = Config::load();
        if cfg.stamp == 0 {
            cfg.lang = default_lang(&[dir.to_path_buf()]).into();
            cfg.stamp = now();
        }
        let installed = (|| -> Res<()> {
            copy_self()?;
            game::write_addon(dir).map_err(|e| e.to_string())?;
            cfg.add_game(dir);
            cfg.save()?;
            register()?;
            game::write_state(dir, &cfg, &[])?;
            // The agent already retries missing model downloads at game start.
            if let Err(error) = speech::download_model(&|_, _| {}) {
                log(&format!("модель будет загружена позже: {error}"));
            }
            start_agent()?;
            Ok(())
        })();
        if let Err(error) = installed {
            stop_running(&installed_exe());
            let restored = snapshot.restore();
            for (name, old) in registry {
                match old {
                    Some(value) => {
                        if let Err(e) = set_registry_string(UNINSTALL_KEY, name, &value) {
                            log(&format!("Откат реестра {name}: {e}"));
                        }
                    }
                    None => delete_registry_value(UNINSTALL_KEY, name),
                }
            }
            if installed_exe().is_file() {
                let _ = start_agent();
            }
            restored.map_err(|rollback| format!("{error}. Ошибка отката: {rollback}"))?;
            return Err(format!("{error}. Прежние файлы восстановлены."));
        }
        Ok(())
    })();
    if let Err(error) = result {
        log(&format!("установка из менеджера: {error}"));
        return 1;
    }
    0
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
    if current_exe()
        .to_string_lossy()
        .eq_ignore_ascii_case(&installed_exe().to_string_lossy())
    {
        let _ = start_agent();
        message(
            "Программа работает и ждёт игру. Её значок у часов, иногда он спрятан за стрелкой «^». Настройки в игре: /kiv",
            false,
        );
        return 0;
    }

    let mut cfg = Config::load();
    let known = cfg.games.clone();
    let mut games = with_progress("Ищу World of Warcraft", |p| {
        p.step("Проверяю ярлыки и диски, это займёт до минуты");
        game::find_clients(&known, Duration::from_secs(60))
    });
    // При повторной установке показываем то, что есть сейчас.
    let fresh = installed_version().is_none();
    let mut options = Options {
        autostart: fresh || autostart(),
        start_menu: fresh || has_link(start_menu_dir()),
        desktop: fresh || has_link(desktop_dir()),
    };
    loop {
        if games.is_empty() {
            let text =
                "Не нашёл клиент World of Warcraft 3.3.5a. Покажите папку, где лежит Wow.exe.";
            if ask("Где игра?", text, &[(1, "Выбрать папку"), (2, "Отмена")]) != 1
            {
                return 1;
            }
            games.extend(pick_game());
            continue;
        }
        let list: Vec<String> = games.iter().map(|g| g.display().to_string()).collect();
        match ask_install(&format!("Игра найдена:\n{}", list.join("\n")), &mut options) {
            Answer::Install => break,
            Answer::OtherFolder => {
                if let Some(dir) = pick_game() {
                    games = vec![dir];
                }
            }
            Answer::Cancel => return 1,
        }
    }

    if cfg.stamp == 0 {
        cfg.lang = default_lang(&games).into();
        cfg.stamp = now();
    }
    let result = with_progress("Устанавливаю", |p| {
        install(&mut cfg, &games, options, p)
    });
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

fn install(
    cfg: &mut Config,
    games: &[PathBuf],
    options: Options,
    p: &super::ui::Progress,
) -> Res<Vec<String>> {
    p.step("Копирую программу");
    copy_self()?;
    p.step("Ставлю аддон");
    let mut warnings = app::install_everywhere(cfg, games);
    if warnings.len() == games.len() {
        return Err(warnings.join("\n"));
    }
    cfg.save()?;
    register()?;
    let applied = [
        set_autostart(options.autostart),
        set_link(start_menu_dir(), options.start_menu),
        set_link(desktop_dir(), options.desktop),
    ];
    warnings.extend(applied.into_iter().filter_map(Res::err));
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
                // Иначе ярлыки ещё долго показывают картинку прежней версии.
                unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
                return Ok(());
            }
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!("Не удалось записать {}: {last}", to.display()))
}

fn installed_version() -> Option<String> {
    registry_string(HKEY_CURRENT_USER, UNINSTALL_KEY, "DisplayVersion")
}

pub fn autostart() -> bool {
    // Нечётный первый байт: выключено в диспетчере задач.
    registry_string(HKEY_CURRENT_USER, RUN_KEY, NAME).is_some()
        && registry_flag(APPROVED_KEY, NAME).is_none_or(|b| b & 1 == 0)
}

pub fn set_autostart(on: bool) -> Res<()> {
    delete_registry_value(APPROVED_KEY, NAME);
    if !on {
        delete_registry_value(RUN_KEY, NAME);
        return Ok(());
    }
    let command = format!("\"{}\" --agent", installed_exe().display());
    set_registry_string(RUN_KEY, NAME, &command).map_err(|e| super::err("Автозапуск не включён", e))
}

fn is_our_link(link: &Path) -> bool {
    link_target(link).is_some_and(|t| {
        t.to_string_lossy()
            .eq_ignore_ascii_case(&installed_exe().to_string_lossy())
    })
}

fn has_link(dir: Option<PathBuf>) -> bool {
    dir.is_some_and(|d| is_our_link(&d.join(LINK)) || is_our_link(&d.join(OLD_LINK)))
}

fn set_link(dir: Option<PathBuf>, on: bool) -> Res<()> {
    let Some(dir) = dir else { return Ok(()) };
    remove_link(&dir.join(OLD_LINK));
    if !on {
        remove_link(&dir.join(LINK));
        return Ok(());
    }
    create_link(&dir.join(LINK), &installed_exe()).map_err(|e| super::err("Ярлык не создан", e))
}

/// Удаляет ярлык, только если он ведёт на нашу программу.
fn remove_link(link: &Path) {
    if is_our_link(link) {
        let _ = std::fs::remove_file(link);
    }
}

/// Строка в «Установленных приложениях». Только для текущего пользователя.
fn register() -> Res<()> {
    let exe = installed_exe().display().to_string();
    let values = [
        (
            UNINSTALL_KEY,
            "DisplayName",
            "Kikita WoW Voice Input".into(),
        ),
        (
            UNINSTALL_KEY,
            "DisplayVersion",
            env!("CARGO_PKG_VERSION").into(),
        ),
        (UNINSTALL_KEY, "Publisher", "Kikita13".into()),
        (UNINSTALL_KEY, "DisplayIcon", exe.clone()),
        (
            UNINSTALL_KEY,
            "UninstallString",
            format!("\"{exe}\" --uninstall"),
        ),
    ];
    for (key, name, value) in values {
        set_registry_string(key, name, &value)
            .map_err(|e| super::err("Программа не добавлена в список приложений", e))?;
    }
    Ok(())
}

fn start_agent() -> Res<()> {
    Command::new(installed_exe())
        .arg("--agent")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Программа не запустилась: {e}"))
}

/// Запущен скачанный файл новой версии: молча встаёт на место старой.
pub fn run_update() -> i32 {
    init();
    let mut cfg = Config::load();
    let games = cfg.games.clone();
    let result = copy_self().and_then(|_| {
        let errors = app::install_everywhere(&mut cfg, &games);
        // Версия 0.2.0 ещё не создавала ярлык в «Пуске». Позже это выбор человека, его не трогаем.
        if installed_version().as_deref() == Some("0.2.0")
            && let Err(e) = set_link(start_menu_dir(), true)
        {
            log(&e);
        }
        register()?;
        start_agent()?;
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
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
    if ask(
        "Удалить Kikita WoW Voice Input?",
        text,
        &[(1, "Удалить"), (2, "Отмена")],
    ) != 1
    {
        return 1;
    }
    stop_running(&installed_exe());
    for dir in Config::load().games {
        if let Err(e) = game::remove_addon(&dir) {
            message(
                &format!("Аддон остался в {}: {e}", game::addon_dir(&dir).display()),
                true,
            );
        }
    }
    let _ = set_autostart(false);
    let _ = set_link(desktop_dir(), false);
    let _ = set_link(start_menu_dir(), false);
    delete_registry_key(UNINSTALL_KEY);
    // Себя удалить нельзя, пока работаем: это сделает cmd после нашего выхода.
    let tail = format!(
        "/c ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"",
        home().display()
    );
    let _ = Command::new("cmd")
        .raw_arg(tail)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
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
    run_as_admin(
        &current_exe(),
        &format!("--install-addon \"{}\"", dir.display()),
        true,
    )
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

/// Установка без вопросов: проверить её на игре-заглушке. `flags`: автозапуск, «Пуск», рабочий стол, например 101.
#[cfg(debug_assertions)]
pub fn install_to(dir: &Path, flags: &str) -> Res<String> {
    let on = |i| flags.as_bytes().get(i) == Some(&b'1');
    let options = Options {
        autostart: on(0),
        start_menu: on(1),
        desktop: on(2),
    };
    let warnings = with_progress("Устанавливаю", |p| {
        install(&mut Config::load(), &[dir.to_path_buf()], options, p)
    })?;
    Ok(format!("{warnings:?}"))
}
