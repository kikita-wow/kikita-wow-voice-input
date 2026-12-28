//! Заглушка клиента для сквозной проверки: ANSI-окно с английской раскладкой, как у Wow.exe.
//! Само зажимает F13 на секунду и пишет всё, что пришло в окно, в input.txt рядом с собой.
#![windows_subsystem = "windows"]
#![allow(non_snake_case)]
use std::{ffi::c_void, io::Write, ptr::null, time::{Duration, Instant}};

#[repr(C)] struct Class { style: u32, proc: extern "system" fn(isize, u32, usize, isize) -> isize, a: i32, b: i32, inst: isize, icon: isize, cur: isize, bg: isize, menu: *const u8, name: *const u8 }
#[repr(C)] #[derive(Default)] struct Msg { hwnd: isize, msg: u32, w: usize, l: isize, time: u32, x: i32, y: i32, p: u32 }
#[repr(C)] struct Input { kind: u32, _p: u32, vk: u16, scan: u16, flags: u32, time: u32, _q: u32, extra: usize, _r: [u32; 2] }
#[link(name = "user32")] unsafe extern "system" {
    fn RegisterClassA(c: *const Class) -> u16;
    fn CreateWindowExA(ex: u32, c: *const u8, t: *const u8, s: u32, x: i32, y: i32, w: i32, h: i32, p: isize, m: isize, i: isize, d: *const c_void) -> isize;
    fn PeekMessageA(m: *mut Msg, h: isize, a: u32, b: u32, r: u32) -> i32;
    fn TranslateMessage(m: *const Msg) -> i32;
    fn DispatchMessageA(m: *const Msg) -> isize;
    fn DefWindowProcA(h: isize, m: u32, w: usize, l: isize) -> isize;
    fn SwitchToThisWindow(h: isize, alt: i32);
    fn SendInput(n: u32, i: *const Input, s: i32) -> u32;
    fn LoadKeyboardLayoutA(n: *const u8, f: u32) -> isize;
    fn ActivateKeyboardLayout(h: isize, f: u32) -> isize;
    fn GetKeyState(vk: i32) -> i16;
}
fn log(s: &str) {
    let p = std::env::current_exe().unwrap().with_file_name("input.txt");
    write!(std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap(), "{s}").unwrap();
}
extern "system" fn wndproc(h: isize, m: u32, w: usize, l: isize) -> isize {
    match m {
        0x102 => { log(&(w as u8 as char).to_string()); 0 }
        0x100 | 0x104 if w == 0x7A => {
            let all = [0x10, 0x11, 0x12].iter().all(|k| unsafe { GetKeyState(*k) } < 0);
            log(if all { "<TRIGGER>" } else { "<F11>" }); 0
        }
        0x100 | 0x104 if w == 0x7C => { log("<F13 LEAKED>"); 0 }
        _ => unsafe { DefWindowProcA(h, m, w, l) },
    }
}
fn f13(up: bool) {
    let i = Input { kind: 1, _p: 0, vk: 0x7C, scan: 0, flags: if up { 2 } else { 0 }, time: 0, _q: 0, extra: 0, _r: [0; 2] };
    unsafe { SendInput(1, &i, size_of::<Input>() as i32) };
}
fn main() {
    unsafe {
        let c = Class { style: 0, proc: wndproc, a: 0, b: 0, inst: 0, icon: 0, cur: 0, bg: 6, menu: null(), name: b"GxWindowClassD3d\0".as_ptr() };
        RegisterClassA(&c);
        let h = CreateWindowExA(0, c.name, b"KWV test\0".as_ptr(), 0x10CF0000, 200, 200, 400, 200, 0, 0, 0, null());
        ActivateKeyboardLayout(LoadKeyboardLayoutA(b"00000409\0".as_ptr(), 0x80), 0);
        let (start, mut stage) = (Instant::now(), 0);
        let hold: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(9);
        loop {
            let mut m = Msg::default();
            while PeekMessageA(&mut m, 0, 0, 0, 1) != 0 { TranslateMessage(&m); DispatchMessageA(&m); }
            let t = start.elapsed();
            if stage == 0 && t > Duration::from_secs(hold - 1) { SwitchToThisWindow(h, 1); stage = 1 }
            if stage == 1 && t > Duration::from_secs(hold) { f13(false); stage = 2 }
            if stage == 2 && t > Duration::from_secs(hold + 1) { f13(true); stage = 3 }
            if t > Duration::from_secs(hold + 7) { return }
            std::thread::sleep(Duration::from_millis(16));
        }
    }
}
