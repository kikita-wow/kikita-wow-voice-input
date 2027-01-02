//! Значок у часов, его меню, уведомления и диалоги.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::mpsc::SyncSender;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, GetObjectW, HFONT, HGDIOBJ, LOGFONTW,
};
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HRESULT, HSTRING, PCWSTR, w};

use super::{input, is_elevated, microphones, setup, wide};
use crate::app::{self, Command, Shared};
use crate::config::{Config, home};
use crate::{Res, game, log, models, net};

pub const TITLE: PCWSTR = w!("Kikita WoW Voice Input");
const CLASS: PCWSTR = w!("KikitaWoWVoiceAgent");
const WM_TRAY: u32 = WM_APP + 1;
const WM_BALLOON: u32 = WM_APP + 3;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static BALLOONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static MANAGED_NOTIFICATIONS: Mutex<Option<SyncSender<String>>> = Mutex::new(None);
static TASKBAR_CREATED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

struct Agent {
    cfg: Shared,
    commands: Sender<Command>,
}

thread_local! {
    static AGENT: RefCell<Option<Agent>> = const { RefCell::new(None) };
}

fn window() -> HWND {
    HWND(WINDOW.load(Relaxed) as _)
}

/// Уведомление у часов.
pub fn notify(text: &str) {
    if let Some(tx) = MANAGED_NOTIFICATIONS.lock().unwrap().as_ref() {
        let _ = tx.try_send(text.to_string());
        return;
    }
    if !window().is_invalid() {
        let mut balloons = BALLOONS.lock().unwrap();
        if balloons.len() < 64 {
            balloons.push(text.to_string());
        }
        unsafe {
            let _ = PostMessageW(Some(window()), WM_BALLOON, WPARAM(0), LPARAM(0));
        }
    }
}

pub(crate) fn managed_notifications(tx: Option<SyncSender<String>>) {
    *MANAGED_NOTIFICATIONS.lock().unwrap() = tx;
}

/// Фоновый режим: живёт в значке у часов и ждёт игру.
pub fn run_agent() -> i32 {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // При обновлении и перезапуске прежняя копия ещё может закрываться.
        let Ok(mutex) = CreateMutexW(None, false, w!("Local\\KikitaWoWVoice")) else {
            return 1;
        };
        let lock = WaitForSingleObject(mutex, 5000);
        if lock != WAIT_OBJECT_0 && lock != WAIT_ABANDONED {
            return 0;
        }
        log(&format!("запуск, версия {}", env!("CARGO_PKG_VERSION")));
        let _ = std::fs::remove_file(setup::update_file());

        let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let created = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            TITLE,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        );
        let Ok(hwnd) = created else { return 1 };
        WINDOW.store(hwnd.0 as isize, Relaxed);

        let cfg: Shared = Arc::new(Mutex::new(Config::load()));
        let (tx, rx) = mpsc::channel();
        input::init(hwnd, app::handler(tx.clone()));
        app::spawn(cfg.clone(), rx);
        AGENT.set(Some(Agent { cfg, commands: tx }));
        show_icon();
        watch_updates();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    0
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        input::WM_REHOOK => input::rehook(),
        WM_BALLOON => {
            for text in std::mem::take(&mut *BALLOONS.lock().unwrap()) {
                balloon(&text);
            }
        }
        WM_TRAY if matches!(l.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) => menu(hwnd),
        WM_DESTROY => unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data());
            PostQuitMessage(0);
        },
        // Проводник перезапустился: значок надо поставить заново.
        _ if Some(&msg) == TASKBAR_CREATED.get() => show_icon(),
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}

// ---------------------------------------------------------------- значок

fn icon_data() -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window(),
        uID: 1,
        ..Default::default()
    }
}

fn put(to: &mut [u16], text: &str) {
    let max = to.len() - 1;
    for (slot, unit) in to[..max].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
}

fn show_icon() {
    let mut d = icon_data();
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    put(&mut d.szTip, "Kikita WoW Voice Input");
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        // Номер 1 даёт значку winresource.
        let icon = LoadImageW(
            Some(instance),
            PCWSTR(1 as _),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        );
        d.hIcon = HICON(icon.unwrap_or_default().0);
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
    }
}

fn balloon(text: &str) {
    let mut d = icon_data();
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_NONE;
    put(&mut d.szInfoTitle, "Kikita WoW Voice Input");
    put(&mut d.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

const ID_SEND: usize = 1;
const ID_SOUNDS: usize = 2;
const ID_FOLDER: usize = 3;
const ID_UPDATE: usize = 4;
const ID_LOG: usize = 5;
const ID_ADMIN: usize = 6;
const ID_EXIT: usize = 7;
const ID_AUTOSTART: usize = 8;
const ID_LANG: usize = 100;
const ID_MIC: usize = 200;

fn menu(hwnd: HWND) {
    let Some((cfg, commands)) =
        AGENT.with_borrow(|a| a.as_ref().map(|a| (a.cfg.clone(), a.commands.clone())))
    else {
        return;
    };
    let c = cfg.lock().unwrap().clone();
    let mics = microphones().unwrap_or_default();
    let running = super::running_game();
    let autostart = setup::autostart();
    let chosen = unsafe {
        let add = |m: HMENU, id: usize, text: &str, checked: bool, enabled: bool| {
            let flags = MF_STRING
                | if checked { MF_CHECKED } else { MF_UNCHECKED }
                | if enabled { MF_ENABLED } else { MF_GRAYED };
            let _ = AppendMenuW(m, flags, id, &wide(&text.replace('&', "&&")));
        };
        let (Ok(root), Ok(mic_menu), Ok(lang_menu)) =
            (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu())
        else {
            return;
        };
        add(
            mic_menu,
            ID_MIC,
            "По умолчанию (как в Windows)",
            c.mic.is_empty(),
            true,
        );
        for (i, m) in mics.iter().enumerate() {
            add(mic_menu, ID_MIC + 1 + i, &m.name, m.id == c.mic, true);
        }
        let langs = models::languages();
        for (i, (code, name)) in langs.iter().enumerate() {
            add(lang_menu, ID_LANG + i, name, *code == c.lang, true);
        }
        add(
            root,
            0,
            if running.is_some() {
                "Игра запущена"
            } else {
                "Жду запуска игры"
            },
            false,
            false,
        );
        add(
            root,
            0,
            &format!("Клавиша: {} (меняется в игре: /kiv)", key_text(&c.key)),
            false,
            false,
        );
        let _ = AppendMenuW(root, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(root, MF_POPUP, mic_menu.0 as usize, w!("Микрофон"));
        let _ = AppendMenuW(root, MF_POPUP, lang_menu.0 as usize, w!("Язык речи"));
        add(root, ID_SEND, "Сразу отправлять в чат", c.auto_send, true);
        add(
            root,
            ID_SOUNDS,
            "Звук начала и конца записи",
            c.sounds,
            true,
        );
        let _ = AppendMenuW(root, MF_SEPARATOR, 0, PCWSTR::null());
        add(
            root,
            ID_AUTOSTART,
            "Запускать вместе с Windows",
            autostart,
            true,
        );
        add(root, ID_FOLDER, "Добавить папку игры…", false, true);
        add(root, ID_UPDATE, "Проверить обновления", false, true);
        add(root, ID_LOG, "Открыть журнал", false, true);
        if running.is_some_and(|g| g.elevated) && !is_elevated() {
            add(
                root,
                ID_ADMIN,
                "Перезапустить от администратора",
                false,
                true,
            );
        }
        add(root, ID_EXIT, "Выход", false, true);

        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(hwnd); // иначе меню не закроется щелчком мимо
        let id = TrackPopupMenu(
            root,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(root);
        id
    };
    match chosen {
        ID_SEND => app::change(&cfg, &commands, |c| c.auto_send = !c.auto_send),
        ID_SOUNDS => app::change(&cfg, &commands, |c| c.sounds = !c.sounds),
        ID_AUTOSTART => {
            if let Err(e) = setup::set_autostart(!autostart) {
                message(&e, true);
            }
        }
        ID_FOLDER => add_folder(&cfg, &commands),
        ID_UPDATE => {
            std::thread::spawn(update_by_hand);
        }
        ID_LOG => open(&home().join("log.txt")),
        ID_ADMIN => {
            if setup::run_as_admin(&setup::current_exe(), "--agent", false).is_ok() {
                exit(hwnd);
            }
        }
        ID_EXIT => exit(hwnd),
        id if (ID_LANG..ID_LANG + models::languages().len()).contains(&id) => {
            app::change(&cfg, &commands, |c| {
                c.lang = models::languages()[id - ID_LANG].0.into()
            });
        }
        id if (ID_MIC..=ID_MIC + mics.len()).contains(&id) => {
            let mic = if id == ID_MIC {
                String::new()
            } else {
                mics[id - ID_MIC - 1].id.clone()
            };
            app::change(&cfg, &commands, |c| c.mic = mic);
        }
        _ => {}
    }
}

pub fn key_text(key: &str) -> String {
    key.replace("ALT-", "Alt+")
        .replace("CTRL-", "Ctrl+")
        .replace("SHIFT-", "Shift+")
        .replace("BUTTON", "Мышь ")
}

fn exit(hwnd: HWND) {
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

fn open(path: &std::path::Path) {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(path.as_os_str()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn add_folder(cfg: &Shared, commands: &Sender<Command>) {
    let Some(dir) = pick_game() else { return };
    let mut c = cfg.lock().unwrap().clone();
    let errors = app::install_everywhere(&mut c, std::slice::from_ref(&dir));
    if errors.is_empty() {
        app::change(cfg, commands, |now| now.games = c.games);
        message(
            "Аддон установлен. Если игра запущена, перезапустите её.",
            false,
        );
    } else {
        message(&errors.join("\n"), true);
    }
}

// ---------------------------------------------------------------- обновления

fn watch_updates() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(60));
            if let Ok(Some(u)) = net::check_update() {
                notify(&format!(
                    "Вышла версия {}. Чтобы обновить, нажмите на значок и выберите «Проверить обновления».",
                    u.version
                ));
            }
            std::thread::sleep(Duration::from_secs(24 * 3600));
        }
    });
}

fn update_by_hand() {
    match net::check_update() {
        Err(e) => message(&e, true),
        Ok(None) => message(
            &format!("У вас последняя версия: {}", env!("CARGO_PKG_VERSION")),
            false,
        ),
        Ok(Some(u)) => {
            let text = format!("Вышла версия {}. Установить её сейчас?", u.version);
            if ask(
                "Доступно обновление",
                &text,
                &[(1, "Обновить"), (2, "Не сейчас")],
            ) != 1
            {
                return;
            }
            let done = net::download(&u.url, &setup::update_file(), Some(&u.sha256), &|_, _| {})
                .and_then(|_| {
                    std::process::Command::new(setup::update_file())
                        .arg("--update")
                        .spawn()
                        .map_err(|e| e.to_string())
                });
            if let Err(e) = done {
                message(&e, true);
            }
        }
    }
}

// ---------------------------------------------------------------- диалоги

pub fn message(text: &str, error: bool) {
    let icon = if error {
        MB_ICONWARNING
    } else {
        MB_ICONINFORMATION
    };
    unsafe {
        MessageBoxW(None, &wide(text), TITLE, MB_OK | MB_SETFOREGROUND | icon);
    }
}

/// Вопрос с кнопками; 0, если окно закрыли.
pub fn ask(heading: &str, text: &str, buttons: &[(i32, &str)]) -> i32 {
    let (heading, text) = (wide(heading), wide(text));
    let labels: Vec<HSTRING> = buttons.iter().map(|b| wide(b.1)).collect();
    let buttons: Vec<TASKDIALOG_BUTTON> = buttons
        .iter()
        .zip(&labels)
        .map(|(b, l)| TASKDIALOG_BUTTON {
            nButtonID: b.0 + 100,
            pszButtonText: PCWSTR(l.as_ptr()),
        })
        .collect();
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT,
        pszWindowTitle: TITLE,
        pszMainInstruction: PCWSTR(heading.as_ptr()),
        pszContent: PCWSTR(text.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        ..Default::default()
    };
    let mut pressed = 0;
    unsafe {
        if let Err(e) = TaskDialogIndirect(&config, Some(&mut pressed), None, None) {
            log(&format!("диалог: {e}"));
        }
    }
    (pressed - 100).max(0)
}

/// Что человек выбрал в окне установки.
#[derive(Clone, Copy)]
pub struct Options {
    pub autostart: bool,
    pub start_menu: bool,
    pub desktop: bool,
}

pub enum Answer {
    Install,
    OtherFolder,
    Cancel,
}

// Номера из assets/install.rc
const DLG_INSTALL: usize = 100;
const DLG_HEADING: i32 = 101;
const DLG_GAMES: i32 = 102;
const DLG_AUTOSTART: i32 = 110;
const DLG_START_MENU: i32 = 111;
const DLG_DESKTOP: i32 = 112;
const DLG_OTHER: i32 = 120;

struct InstallDialog<'a> {
    games: HSTRING,
    options: &'a mut Options,
    title_font: HFONT,
}

impl Drop for InstallDialog<'_> {
    fn drop(&mut self) {
        if !self.title_font.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.title_font.0));
            }
        }
    }
}

impl InstallDialog<'_> {
    fn checks(&mut self) -> [(i32, &mut bool); 3] {
        let o = &mut *self.options;
        [
            (DLG_AUTOSTART, &mut o.autostart),
            (DLG_START_MENU, &mut o.start_menu),
            (DLG_DESKTOP, &mut o.desktop),
        ]
    }
}

/// Окно установки; галочки читает из `options` и туда же пишет.
pub fn ask_install(games: &str, options: &mut Options) -> Answer {
    let mut dialog = InstallDialog {
        games: wide(games),
        options,
        title_font: HFONT::default(),
    };
    let result = unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        DialogBoxParamW(
            Some(instance),
            PCWSTR(DLG_INSTALL as _),
            None,
            Some(install_proc),
            LPARAM(&mut dialog as *mut InstallDialog as isize),
        )
    };
    match result as i32 {
        r if r == IDOK.0 => Answer::Install,
        DLG_OTHER => Answer::OtherFolder,
        r => {
            if r != IDCANCEL.0 {
                log(&format!(
                    "окно установки: {r}, {}",
                    windows::core::Error::from_thread()
                ));
            }
            Answer::Cancel
        }
    }
}

unsafe extern "system" fn install_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, l.0);
                let dialog = &mut *(l.0 as *mut InstallDialog);
                let _ = SetDlgItemTextW(hwnd, DLG_GAMES, &dialog.games);
                for (id, on) in dialog.checks() {
                    let _ = CheckDlgButton(hwnd, id, if *on { BST_CHECKED } else { BST_UNCHECKED });
                }
                // Заголовок тем же шрифтом, но крупнее.
                let font = HGDIOBJ(SendMessageW(hwnd, WM_GETFONT, None, None).0 as _);
                let mut f = LOGFONTW::default();
                if GetObjectW(
                    font,
                    size_of::<LOGFONTW>() as i32,
                    Some(&mut f as *mut _ as _),
                ) > 0
                {
                    f.lfHeight = f.lfHeight * 4 / 3;
                    let big = CreateFontIndirectW(&f);
                    dialog.title_font = big;
                    SendDlgItemMessageW(
                        hwnd,
                        DLG_HEADING,
                        WM_SETFONT,
                        WPARAM(big.0 as usize),
                        LPARAM(1),
                    );
                }
                1
            }
            WM_COMMAND => {
                let id = (w.0 & 0xFFFF) as i32;
                if ![IDOK.0, IDCANCEL.0, DLG_OTHER].contains(&id) {
                    return 0;
                }
                let dialog = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut InstallDialog);
                for (check, on) in dialog.checks() {
                    *on = IsDlgButtonChecked(hwnd, check) == BST_CHECKED.0;
                }
                let _ = EndDialog(hwnd, id as isize);
                1
            }
            _ => 0,
        }
    }
}

/// То, что рабочий поток сообщает окну с полосой.
pub struct Progress {
    text: Mutex<String>,
    percent: Mutex<Option<u32>>,
    /// Полоса сейчас бегущая. Режим меняем только при переходе: каждая смена обнуляет полосу.
    marquee: AtomicBool,
    done: AtomicBool,
}

impl Progress {
    pub fn step(&self, text: &str) {
        *self.text.lock().unwrap() = text.to_string();
        *self.percent.lock().unwrap() = None;
    }

    pub fn bytes(&self, done: u64, total: u64) {
        if total > 0 {
            *self.percent.lock().unwrap() = Some((done * 100 / total) as u32);
        }
    }
}

/// Выполняет работу в другом потоке, показывая полосу. Закрыть окно до конца нельзя.
pub fn with_progress<T: Send>(heading: &str, work: impl FnOnce(&Progress) -> T + Send) -> T {
    let progress = Progress {
        text: Mutex::new(" ".into()),
        percent: Mutex::new(None),
        marquee: AtomicBool::new(true),
        done: AtomicBool::new(false),
    };
    let heading = wide(heading);
    std::thread::scope(|s| {
        let job = s.spawn(|| {
            super::init_thread();
            let r = work(&progress);
            progress.done.store(true, Relaxed);
            r
        });
        let config = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            dwFlags: TDF_SHOW_MARQUEE_PROGRESS_BAR | TDF_CALLBACK_TIMER,
            dwCommonButtons: TDCBF_CLOSE_BUTTON,
            pszWindowTitle: TITLE,
            pszMainInstruction: PCWSTR(heading.as_ptr()),
            pszContent: w!(" "),
            pfCallback: Some(progress_proc),
            lpCallbackData: &progress as *const Progress as isize,
            cxWidth: 220,
            ..Default::default()
        };
        unsafe {
            if let Err(e) = TaskDialogIndirect(&config, None, None, None) {
                log(&format!("диалог: {e}"));
            }
        }
        job.join().unwrap()
    })
}

unsafe extern "system" fn progress_proc(
    hwnd: HWND,
    msg: TASKDIALOG_NOTIFICATIONS,
    _: WPARAM,
    _: LPARAM,
    data: isize,
) -> HRESULT {
    let p = unsafe { &*(data as *const Progress) };
    let send = |m: TASKDIALOG_MESSAGES, w: usize, l: isize| unsafe {
        SendMessageW(hwnd, m.0 as u32, Some(WPARAM(w)), Some(LPARAM(l)))
    };
    match msg {
        TDN_CREATED => {
            send(TDM_ENABLE_BUTTON, IDCLOSE.0 as usize, 0);
            send(TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0);
        }
        TDN_TIMER => {
            if p.done.load(Relaxed) {
                send(TDM_ENABLE_BUTTON, IDCLOSE.0 as usize, 1);
                send(TDM_CLICK_BUTTON, IDCLOSE.0 as usize, 0);
                return S_OK;
            }
            let percent = *p.percent.lock().unwrap();
            let mut text = p.text.lock().unwrap().clone();
            if let Some(n) = percent {
                text += &format!(" {n}%");
            }
            let text = wide(&text);
            send(
                TDM_UPDATE_ELEMENT_TEXT,
                TDE_CONTENT.0 as usize,
                text.as_ptr() as isize,
            );
            if p.marquee.swap(percent.is_none(), Relaxed) != percent.is_none() {
                send(TDM_SET_MARQUEE_PROGRESS_BAR, percent.is_none() as usize, 0);
                send(TDM_SET_PROGRESS_BAR_MARQUEE, percent.is_none() as usize, 0);
            }
            if let Some(n) = percent {
                send(TDM_SET_PROGRESS_BAR_POS, n as usize, 0);
            }
        }
        // Закрывать можно только самим, по окончании работы.
        TDN_BUTTON_CLICKED if !p.done.load(Relaxed) => return S_FALSE,
        _ => {}
    }
    S_OK
}

/// Просит папку игры, пока не выберут подходящую или не откажутся.
pub fn pick_game() -> Option<PathBuf> {
    loop {
        let dir = pick_folder().ok()?;
        // Часто выбирают папку внутри клиента или саму папку Data.
        if let Some(found) = dir.ancestors().take(3).find(|d| game::is_client(d)) {
            return Some(found.to_path_buf());
        }
        message(
            "В этой папке нет клиента World of Warcraft 3.3.5a. Выберите папку, где лежит Wow.exe.",
            true,
        );
    }
}

fn pick_folder() -> Res<PathBuf> {
    let show = || -> windows::core::Result<PathBuf> {
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            dialog.SetTitle(w!("Папка World of Warcraft 3.3.5a (где лежит Wow.exe)"))?;
            dialog.Show(None)?;
            let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(raw.to_string().unwrap_or_default());
            CoTaskMemFree(Some(raw.0 as _));
            Ok(path)
        }
    };
    show().map_err(|e| e.message())
}
