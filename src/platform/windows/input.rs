//! Перехват клавиши и печать в окно игры.
//!
//! Перехват включён только при запущенной игре и срабатывает, только когда она на переднем плане.

use std::cell::Cell;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::Res;
use crate::protocol::MARKER;

const ALT: u32 = 1 << 16;
const CTRL: u32 = 1 << 17;
const SHIFT: u32 = 1 << 18;

/// Код клавиши и модификаторы; 0 = перехват выключен.
static HOTKEYS: RwLock<Vec<(u32, String)>> = RwLock::new(Vec::new());
static GAME: AtomicU32 = AtomicU32::new(0);
/// Пока печатаем текст, нажатия игрока не должны в него попасть.
static TYPING: AtomicBool = AtomicBool::new(false);
static OWNER: AtomicIsize = AtomicIsize::new(0);
static HANDLER: RwLock<Option<Box<dyn Fn(Option<String>) + Send + Sync>>> = RwLock::new(None);

pub const WM_REHOOK: u32 = WM_APP + 2;

thread_local! {
    static HOOKS: Cell<(HHOOK, HHOOK)> = Cell::default();
    static HELD: Cell<u32> = const { Cell::new(0) };
    /// Последнее нажатие или автоповтор удерживаемой клавиши.
    static PRESSED: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn init(owner: HWND, handler: impl Fn(Option<String>) + Send + Sync + 'static) {
    OWNER.store(owner.0 as isize, Relaxed);
    *HANDLER.write().unwrap() = Some(Box::new(handler));
}

/// Клавиша в записи WoW и процесс игры; None выключает перехват. false: такой клавиши нет.
pub fn set_hotkeys(hotkeys: &[(String, String)], pid: u32) -> bool {
    let mut parsed = Vec::new();
    let mut valid = true;
    for (key, route) in hotkeys {
        if let Some(code) = parse(key) {
            if parsed.iter().any(|(c, _)| *c == code) {
                valid = false;
                continue;
            }
            parsed.push((code, route.clone()));
        } else {
            valid = false;
        }
    }
    let mut keys = HOTKEYS.write().unwrap();
    let owner = OWNER.load(Relaxed);
    if owner == 0 {
        return false;
    }
    GAME.store(pid, Relaxed);
    *keys = parsed;
    drop(keys);
    let owner = HWND(owner as _);
    unsafe {
        let _ = PostMessageW(Some(owner), WM_REHOOK, WPARAM(0), LPARAM(0));
    }
    valid
}

fn parse(key: &str) -> Option<u32> {
    let (mut rest, mut mods) = (key, 0);
    for (name, bit) in [("ALT-", ALT), ("CTRL-", CTRL), ("SHIFT-", SHIFT)] {
        if let Some(r) = rest.strip_prefix(name) {
            (rest, mods) = (r, mods | bit);
        }
    }
    key_code(rest).map(|vk| vk | mods)
}

fn key_code(name: &str) -> Option<u32> {
    let vk = match name {
        "BUTTON3" => VK_MBUTTON,
        "BUTTON4" => VK_XBUTTON1,
        "BUTTON5" => VK_XBUTTON2,
        "SPACE" => VK_SPACE,
        "TAB" => VK_TAB,
        "BACKSPACE" => VK_BACK,
        "INSERT" => VK_INSERT,
        "DELETE" => VK_DELETE,
        "HOME" => VK_HOME,
        "END" => VK_END,
        "PAGEUP" => VK_PRIOR,
        "PAGEDOWN" => VK_NEXT,
        "UP" => VK_UP,
        "DOWN" => VK_DOWN,
        "LEFT" => VK_LEFT,
        "RIGHT" => VK_RIGHT,
        "CAPSLOCK" => VK_CAPITAL,
        "NUMLOCK" => VK_NUMLOCK,
        "SCROLLLOCK" => VK_SCROLL,
        "PAUSE" => VK_PAUSE,
        "NUMPADPLUS" => VK_ADD,
        "NUMPADMINUS" => VK_SUBTRACT,
        "NUMPADMULTIPLY" => VK_MULTIPLY,
        "NUMPADDIVIDE" => VK_DIVIDE,
        "NUMPADDECIMAL" => VK_DECIMAL,
        "MINUS" => VK_OEM_MINUS,
        "EQUALS" => VK_OEM_PLUS,
        "SEMICOLON" => VK_OEM_1,
        "COMMA" => VK_OEM_COMMA,
        "PERIOD" => VK_OEM_PERIOD,
        "SLASH" => VK_OEM_2,
        "BACKSLASH" => VK_OEM_5,
        "LEFTBRACKET" => VK_OEM_4,
        "RIGHTBRACKET" => VK_OEM_6,
        "APOSTROPHE" => VK_OEM_7,
        "GRAVE" => VK_OEM_3,
        _ => {
            if let Some(n) = name
                .strip_prefix("NUMPAD")
                .and_then(|n| n.parse::<u32>().ok())
            {
                return (n < 10).then_some(VK_NUMPAD0.0 as u32 + n);
            }
            if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
                return (1..=24).contains(&n).then_some(VK_F1.0 as u32 + n - 1);
            }
            let mut chars = name.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) => char_code(c),
                _ => None,
            };
        }
    };
    Some(vk.0 as u32)
}

/// Клиент называет клавишу символом текущей раскладки, поэтому «М» и «V» здесь одна клавиша.
fn char_code(c: char) -> Option<u32> {
    let c = c.to_lowercase().next()?;
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase() as u32);
    }
    const RU: &str = "йцукенгшщзхъфывапролджэячсмитьбю";
    const US: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.";
    if let Some(i) = RU.chars().position(|r| r == c) {
        let us = US.as_bytes()[i] as char;
        return if us.is_ascii_alphabetic() {
            Some(us.to_ascii_uppercase() as u32)
        } else {
            char_code(us)
        };
    }
    let fixed = match c {
        ';' => VK_OEM_1,
        '=' => VK_OEM_PLUS,
        ',' => VK_OEM_COMMA,
        '-' => VK_OEM_MINUS,
        '.' => VK_OEM_PERIOD,
        '/' => VK_OEM_2,
        '`' | 'ё' => VK_OEM_3,
        '[' => VK_OEM_4,
        '\\' => VK_OEM_5,
        ']' => VK_OEM_6,
        '\'' => VK_OEM_7,
        _ => {
            // Немецкая, французская и прочие раскладки: спрашиваем у установленных.
            let mut layouts = [HKL::default(); 32];
            let n = unsafe { GetKeyboardLayoutList(Some(&mut layouts)) } as usize;
            let mut units = [0u16; 2];
            let unit = c.encode_utf16(&mut units)[0];
            return layouts[..n]
                .iter()
                .map(|l| unsafe { VkKeyScanExW(unit, *l) })
                .find(|r| *r != -1)
                .map(|r| r as u32 & 0xFF);
        }
    };
    Some(fixed.0 as u32)
}

// ---------------------------------------------------------------- перехват

/// Вызывается в потоке окна: перехватчики живут там, где крутится очередь сообщений.
pub fn rehook() {
    let keys = HOTKEYS.read().unwrap();
    let (keyboard, mouse) = HOOKS.get();
    let is_mouse = keys.iter().any(|(code, _)| {
        matches!(
            VIRTUAL_KEY(*code as u16),
            VK_MBUTTON | VK_XBUTTON1 | VK_XBUTTON2
        )
    });
    unsafe {
        let want = |on: bool, now: HHOOK, id, proc: HOOKPROC| match (on, now.is_invalid()) {
            (true, true) => SetWindowsHookExW(id, proc, None, 0).unwrap_or_else(|e| {
                crate::log(&format!("перехват клавиш не включился: {e}"));
                HHOOK::default()
            }),
            (false, false) => {
                let _ = UnhookWindowsHookEx(now);
                HHOOK::default()
            }
            _ => now,
        };
        // Клавиатура нужна и при кнопке мыши: на время печати придерживаем нажатия.
        HOOKS.set((
            want(
                !keys.is_empty(),
                keyboard,
                WH_KEYBOARD_LL,
                Some(keyboard_proc),
            ),
            want(is_mouse, mouse, WH_MOUSE_LL, Some(mouse_proc)),
        ));
    }
    let idle = PRESSED.get().map_or(Duration::MAX, |t| t.elapsed());
    if HELD.get() != 0 && lost(&keys, HELD.get(), idle) {
        HELD.set(0);
        emit(None);
    }
}

/// Клавиша больше не наша либо её отпускание не дошло (например, при блокировке экрана).
/// Иначе её нельзя забывать: автоповтор всё ещё нажатой открыл бы микрофон снова.
fn lost(keys: &[(u32, String)], held: u32, idle: Duration) -> bool {
    idle > Duration::from_secs(3) || !keys.iter().any(|(code, _)| *code & 0xFFFF == held)
}

/// Вызывается в потоке, установившем перехватчики.
pub fn shutdown() {
    {
        let mut keys = HOTKEYS.write().unwrap();
        OWNER.store(0, Relaxed);
        *keys = Vec::new();
    }
    HELD.set(0);
    rehook();
    GAME.store(0, Relaxed);
    *HANDLER.write().unwrap() = None;
}

fn emit(route: Option<String>) {
    let Ok(handler) = HANDLER.try_read() else {
        return;
    };
    if let Some(h) = handler.as_ref() {
        h(route);
    }
}

fn pid_of(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

pub fn game_has_focus(pid: u32) -> bool {
    pid_of(unsafe { GetForegroundWindow() }) == pid
}

fn modifiers() -> u32 {
    let held = |vk: VIRTUAL_KEY, bit| {
        if unsafe { GetAsyncKeyState(vk.0 as i32) } < 0 {
            bit
        } else {
            0
        }
    };
    held(VK_MENU, ALT) | held(VK_CONTROL, CTRL) | held(VK_SHIFT, SHIFT)
}

/// Сквозной тест нажимает F13 программно; в обычной сборке такие нажатия не слушаем.
fn test_input(vk: u32) -> bool {
    cfg!(debug_assertions) && vk == VK_F13.0 as u32
}

/// true: клавиша наша, дальше не пускаем.
fn key_event(vk: u32, down: bool) -> bool {
    if HELD.get() == vk {
        if down {
            PRESSED.set(Some(Instant::now()));
        } else {
            HELD.set(0);
            emit(None);
        }
        return true;
    }
    if !down || HELD.get() != 0 || pid_of(unsafe { GetForegroundWindow() }) != GAME.load(Relaxed) {
        return false;
    }
    let Ok(keys) = HOTKEYS.try_read() else {
        return false;
    };
    let code = vk | modifiers();
    if let Some((_, route)) = keys.iter().find(|(key, _)| *key == code) {
        HELD.set(vk);
        PRESSED.set(Some(Instant::now()));
        emit(Some(route.clone()));
        return true;
    }
    false
}

unsafe extern "system" fn keyboard_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if !(k.flags.contains(LLKHF_INJECTED) && !test_input(k.vkCode))
            && (key_event(k.vkCode, down) || (down && TYPING.load(Relaxed)))
        {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
        let side = if m.mouseData >> 16 == 1 {
            VK_XBUTTON1
        } else {
            VK_XBUTTON2
        };
        let event = match w.0 as u32 {
            WM_MBUTTONDOWN => Some((VK_MBUTTON, true)),
            WM_MBUTTONUP => Some((VK_MBUTTON, false)),
            WM_XBUTTONDOWN => Some((side, true)),
            WM_XBUTTONUP => Some((side, false)),
            _ => None,
        };
        if m.flags & LLMHF_INJECTED == 0
            && event.is_some_and(|(vk, down)| key_event(vk.0 as u32, down))
        {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

// ---------------------------------------------------------------- печать

/// Печатает кадр в игру. Порядок шагов описан в Core.lua.
pub fn type_to_game(pid: u32, frame: &str) -> Res<()> {
    type_to_game_until(pid, frame, &AtomicBool::new(false))
}

pub fn type_to_game_until(pid: u32, frame: &str, cancelled: &AtomicBool) -> Res<()> {
    let active = || !cancelled.load(std::sync::atomic::Ordering::Acquire);
    if !active() {
        return Err("Ввод остановлен".into());
    }
    let in_front = || pid_of(unsafe { GetForegroundWindow() }) == pid;
    if !in_front() {
        return Err("Окно игры не активно, текст не введён".into());
    }
    // Зажатые модификаторы превратили бы буквы в сочетания клавиш.
    let waiting = Instant::now();
    while active() && modifiers() != 0 && waiting.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(10));
    }

    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            TYPING.store(false, Relaxed);
        }
    }
    TYPING.store(true, Relaxed);
    let _guard = Guard;

    if !active() || !in_front() {
        return Err("Ввод остановлен или окно игры потеряло фокус".into());
    }

    let keys = [VK_MENU, VK_CONTROL, VK_SHIFT, VK_F11];
    let mut chord: Vec<INPUT> = keys.iter().map(|k| press(*k, false)).collect();
    chord.extend(keys.iter().rev().map(|k| press(*k, true)));
    send(&chord)?;
    std::thread::sleep(Duration::from_millis(60));
    if !active() || !in_front() {
        return Err("Ввод остановлен или окно игры потеряло фокус".into());
    }
    send(&letters(MARKER))?;
    // Аддон забирает фокус на следующем кадре; при 10 к/с это 100 мс.
    std::thread::sleep(Duration::from_millis(150));
    for part in frame.as_bytes().chunks(64) {
        if !active() || !in_front() {
            return Err("Окно игры потеряло фокус, текст не введён".into());
        }
        send(&letters(std::str::from_utf8(part).unwrap()))?;
        std::thread::sleep(Duration::from_millis(4));
    }
    Ok(())
}

fn press(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    input(
        vk,
        scan,
        if up {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS(0)
        },
    )
}

fn letters(s: &str) -> Vec<INPUT> {
    let key = |b: u8, up| {
        input(
            VIRTUAL_KEY(0),
            b as u16,
            if up {
                KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
            } else {
                KEYEVENTF_UNICODE
            },
        )
    };
    s.bytes()
        .flat_map(|b| [key(b, false), key(b, true)])
        .collect()
}

fn input(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT {
        wVk: vk,
        wScan: scan,
        dwFlags: flags,
        time: 0,
        dwExtraInfo: 0,
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}

fn send(events: &[INPUT]) -> Res<()> {
    let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) } as usize;
    if sent == events.len() {
        Ok(())
    } else {
        Err("Windows не дала ввести текст в окно игры".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_key_survives_a_repeated_setup() {
        let keys = [(CTRL | 0x56, String::new())];
        let now = Duration::ZERO;
        assert!(!lost(&keys, 0x56, now));
        assert!(lost(&keys, 0x57, now));
        assert!(lost(&[], 0x56, now));
        assert!(lost(&keys, 0x56, Duration::from_secs(4)));
    }

    #[test]
    fn wow_key_names() {
        assert_eq!(parse("ALT-CTRL-V"), Some(ALT | CTRL | 0x56));
        assert_eq!(parse("ALT-CTRL-М"), Some(ALT | CTRL | 0x56));
        assert_eq!(parse("BUTTON4"), Some(5));
        assert_eq!(parse("F5"), Some(0x74));
        assert_eq!(parse("F"), Some(0x46));
        assert_eq!(parse("NUMPAD7"), Some(0x67));
        assert_eq!(parse("CTRL--"), Some(CTRL | 0xBD));
        assert_eq!(parse("SHIFT-Ё"), Some(SHIFT | 0xC0));
        assert_eq!(parse("Х"), Some(0xDB));
        assert_eq!(parse("LMETA"), None);
        assert_eq!(parse("F99"), None);
    }
}
