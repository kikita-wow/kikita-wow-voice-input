//! Окно сообщений и перехватчики встроенного Voice.

use crate::{Res, platform};
use std::sync::mpsc::SyncSender;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const CLASS: windows::core::PCWSTR = w!("KikitaWoWVoiceHostInput");
const QUIESCE: u32 = WM_APP + 4;

pub fn with_exclusive<T>(work: impl FnOnce() -> Res<T>) -> Res<T> {
    unsafe {
        let mutex =
            CreateMutexW(None, false, w!("Local\\KikitaWoWVoice")).map_err(|e| e.to_string())?;
        let lock = WaitForSingleObject(mutex, 0);
        if lock != WAIT_OBJECT_0 && lock != WAIT_ABANDONED {
            let _ = CloseHandle(mutex);
            return Err("Voice уже запущен в другом процессе".into());
        }
        struct Guard(HANDLE);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe {
                    let _ = ReleaseMutex(self.0);
                    let _ = CloseHandle(self.0);
                }
            }
        }
        let _guard = Guard(mutex);
        work()
    }
}

pub fn run(
    ready: SyncSender<Res<(isize, u32)>>,
    handler: impl Fn(Option<String>) + Send + Sync + 'static,
    test_mutex: bool,
) {
    unsafe {
        // Тот же mutex использует самостоятельная версия Voice.
        let name = if test_mutex {
            w!("Local\\KikitaWoWVoiceHostTest")
        } else {
            w!("Local\\KikitaWoWVoice")
        };
        let mutex = match CreateMutexW(None, false, name) {
            Ok(mutex) => mutex,
            Err(e) => {
                let _ = ready.send(Err(e.to_string()));
                return;
            }
        };
        let lock = WaitForSingleObject(mutex, 0);
        if lock != WAIT_OBJECT_0 && lock != WAIT_ABANDONED {
            let _ = CloseHandle(mutex);
            let _ = ready.send(Err("Voice уже запущен в другом процессе".into()));
            return;
        }
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            let _ = ready.send(Err("Не удалось зарегистрировать окно Voice".into()));
            let _ = ReleaseMutex(mutex);
            let _ = CloseHandle(mutex);
            return;
        }
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        );
        match window {
            Ok(hwnd) => {
                platform::init_input(hwnd, handler);
                if ready
                    .send(Ok((hwnd.0 as isize, GetCurrentThreadId())))
                    .is_ok()
                {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                platform::shutdown_input();
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = DestroyWindow(hwnd);
                }
            }
            Err(e) => {
                let _ = ready.send(Err(e.to_string()));
            }
        }
        let _ = UnregisterClassW(CLASS, Some(instance));
        let _ = ReleaseMutex(mutex);
        let _ = CloseHandle(mutex);
    }
}

pub fn quiesce(window: isize, thread_id: u32) {
    unsafe {
        if PostMessageW(Some(HWND(window as _)), QUIESCE, WPARAM(0), LPARAM(0)).is_err() {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn close(window: isize, thread_id: u32) {
    unsafe {
        if PostMessageW(Some(HWND(window as _)), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        platform::WM_REHOOK => {
            platform::rehook();
            LRESULT(0)
        }
        QUIESCE => {
            platform::shutdown_input();
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                platform::shutdown_input();
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
