//! Живой текст поверх окна игры. Окно не получает фокус и пропускает мышь.
use std::cell::RefCell;
use std::sync::{OnceLock, mpsc};
use std::time::Duration;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const CLASS: windows::core::PCWSTR = w!("KikitaWoWVoicePreview");
thread_local! { static TEXT: RefCell<String> = const { RefCell::new(String::new()) }; }
static REGISTERED: OnceLock<bool> = OnceLock::new();

/// Канал закрывается при завершении распознавания, после чего окно уничтожается.
pub fn start(pid: u32) -> mpsc::Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let registered = *REGISTERED.get_or_init(|| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&class) != 0
        });
        if !registered {
            return;
        }
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            CLASS,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) else {
            return;
        };
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA);
        let mut text = String::new();
        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(t) => {
                    text = t;
                    TEXT.with(|v| *v.borrow_mut() = text.clone());
                    let _ = InvalidateRect(Some(hwnd), None, true);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            let fg = GetForegroundWindow();
            let mut foreground_pid = 0;
            GetWindowThreadProcessId(fg, Some(&mut foreground_pid));
            let mut rect = RECT::default();
            if text.is_empty() || foreground_pid != pid || GetWindowRect(fg, &mut rect).is_err() {
                let _ = ShowWindow(hwnd, SW_HIDE);
                continue;
            }
            // Чат обычно находится снизу слева. Координаты зависят от раскладки интерфейса игры.
            let width = (rect.right - rect.left).clamp(240, 640);
            let height = 76;
            let x = rect.left + 12;
            let y = rect.bottom - ((rect.bottom - rect.top) * 3 / 10).max(height + 12);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        let _ = DestroyWindow(hwnd);
    });
    tx
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            let brush = CreateSolidBrush(COLORREF(0x00231d19));
            FillRect(dc, &rect, brush);
            let _ = DeleteObject(brush.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00f5f1ee));
            let font = GetStockObject(DEFAULT_GUI_FONT);
            let old = SelectObject(dc, font);
            rect.left += 12;
            rect.right -= 12;
            rect.top += 8;
            rect.bottom -= 8;
            TEXT.with(|t| {
                let mut text: Vec<u16> = format!("Распознавание\n{}", t.borrow())
                    .encode_utf16()
                    .collect();
                DrawTextW(
                    dc,
                    &mut text,
                    &mut rect,
                    DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            });
            SelectObject(dc, old);
            let _ = EndPaint(hwnd, &ps);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
