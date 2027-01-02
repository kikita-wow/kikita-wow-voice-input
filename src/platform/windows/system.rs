//! Файлы, процессы, реестр.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR};

use super::wide;
use crate::game;
use crate::platform::RunningGame;

struct ComThread(bool);
impl Drop for ComThread {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}
thread_local! {
    static COM_THREAD: ComThread = ComThread(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() });
}
pub fn init_thread() {
    // Initialize once per worker and balance the successful call at thread exit.
    COM_THREAD.with(|_| {});
}

/// Язык интерфейса системы в виде "ru-RU".
pub fn system_language() -> String {
    let mut name = [0u16; 85];
    let id = unsafe { GetUserDefaultUILanguage() };
    let len = unsafe { LCIDToLocaleName(u32::from(id), Some(&mut name), 0) };
    String::from_utf16_lossy(&name[..(len.max(1) - 1) as usize])
}

pub fn local_time() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

pub fn data_dir() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData)
        .unwrap_or_else(std::env::temp_dir)
        .join("KikitaWoWVoice")
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = raw.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(raw.0 as _));
        path
    }
}

pub fn file_version(exe: &Path) -> Option<(u16, u16, u16)> {
    let name = HSTRING::from(exe.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&name, None, size, data.as_mut_ptr() as _).ok()?;
        let (mut info, mut len) = (std::ptr::null_mut(), 0);
        if !VerQueryValueW(
            data.as_ptr() as _,
            windows::core::w!("\\"),
            &mut info,
            &mut len,
        )
        .as_bool()
            || info.is_null()
        {
            return None;
        }
        let v = &*(info as *const VS_FIXEDFILEINFO);
        Some((
            (v.dwFileVersionMS >> 16) as u16,
            v.dwFileVersionMS as u16,
            (v.dwFileVersionLS >> 16) as u16,
        ))
    }
}

/// Программам без манифеста Windows подменяет запись в Program Files на эту папку.
pub fn redirected(dir: &Path) -> Option<PathBuf> {
    let inner: PathBuf = dir
        .components()
        .skip_while(|c| !matches!(c, std::path::Component::Normal(_)))
        .collect();
    Some(
        known_folder(&FOLDERID_LocalAppData)?
            .join("VirtualStore")
            .join(inner),
    )
}

// ---------------------------------------------------------------- процессы

struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn processes() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let snapshot = Owned(snapshot);
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot.0, &mut e).is_ok();
        while more {
            let len = e
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(e.szExeFile.len());
            out.push((
                e.th32ProcessID,
                String::from_utf16_lossy(&e.szExeFile[..len]),
            ));
            more = Process32NextW(snapshot.0, &mut e).is_ok();
        }
    }
    out
}

fn exe_of(pid: u32) -> Option<(Owned, PathBuf)> {
    unsafe {
        let process = Owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        Some((
            process,
            PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])),
        ))
    }
}

/// Запущенный клиент 3.3.5. Имя exe бывает любым, поэтому проверяем папку,
/// но каждый процесс только один раз.
pub fn running_game() -> Option<RunningGame> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashMap<(u32, String), Option<RunningGame>>>> = Mutex::new(None);

    let mut seen = SEEN.lock().unwrap();
    let old = seen.take().unwrap_or_default();
    let now: HashMap<_, _> = processes()
        .into_iter()
        .map(|key| {
            let game = old.get(&key).cloned().unwrap_or_else(|| inspect(key.0));
            (key, game)
        })
        .collect();
    let found = now.values().flatten().min_by_key(|g| g.pid).cloned();
    *seen = Some(now);
    found
}

fn inspect(pid: u32) -> Option<RunningGame> {
    let (process, exe) = exe_of(pid)?;
    let dir = exe.parent()?;
    if !dir.join("Data").is_dir() || !game::is_client(dir) || !game::is_client_exe(&exe) {
        return None;
    }
    // Токен чужого процесса с повышенными правами обычной программе не откроют.
    Some(RunningGame {
        pid,
        dir: dir.to_path_buf(),
        elevated: elevated(process.0).unwrap_or(true),
    })
}

fn elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = Owned(token);
        let (mut info, mut len) = (TOKEN_ELEVATION::default(), 0);
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(&mut info as *mut _ as _),
            size,
            &mut len,
        )
        .ok()?;
        Some(info.TokenIsElevated != 0)
    }
}

/// Повышены ли права чужого процесса; не открылся — считаем, что да.
pub fn process_elevated(pid: u32) -> bool {
    exe_of(pid).is_none_or(|(process, _)| elevated(process.0).unwrap_or(true))
}

pub fn is_elevated() -> bool {
    elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
}

/// Завершает программы, запущенные из этого файла, кроме нас самих.
pub fn stop_running(exe: &Path) {
    let name = exe
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let own = std::process::id();
    for (pid, _) in processes()
        .into_iter()
        .filter(|(pid, n)| *pid != own && n.to_lowercase() == name)
    {
        let same = exe_of(pid).is_some_and(|(_, p)| {
            p.to_string_lossy()
                .eq_ignore_ascii_case(&exe.to_string_lossy())
        });
        if !same {
            continue;
        }
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                let process = Owned(process);
                let _ = TerminateProcess(process.0, 0);
                WaitForSingleObject(process.0, 5000);
            }
        }
    }
}

// ---------------------------------------------------------------- где искать игру

/// Места, о которых знает система: запущенная игра, реестр, ярлыки.
pub fn game_hints() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = running_game().map(|g| g.dir).into_iter().collect();
    for key in [
        "SOFTWARE\\WOW6432Node\\Blizzard Entertainment\\World of Warcraft",
        "SOFTWARE\\Blizzard Entertainment\\World of Warcraft",
    ] {
        out.extend(registry_string(HKEY_LOCAL_MACHINE, key, "InstallPath").map(PathBuf::from));
    }
    let places = [
        &FOLDERID_Desktop,
        &FOLDERID_PublicDesktop,
        &FOLDERID_Programs,
        &FOLDERID_CommonPrograms,
    ];
    let mut links = Vec::new();
    for place in places {
        if let Some(dir) = known_folder(place) {
            collect_links(&dir, 3, &mut links);
        }
    }
    for target in links.iter().filter_map(|l| link_target(l)) {
        // Ярлык может вести на лаунчер в подпапке или рядом с папкой игры.
        out.extend(target.ancestors().skip(1).take(2).map(Path::to_path_buf));
    }
    out.retain(|p| p.parent().is_some());
    out
}

/// Папки, где лежат ярлыки человека: рабочий стол и меню «Пуск».
pub fn desktop_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop)
}

pub fn start_menu_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs)
}

pub fn create_link(link: &Path, target: &Path) -> windows::core::Result<()> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target.as_os_str()))?;
        shell.SetDescription(windows::core::w!(
            "Голосовой ввод в чат World of Warcraft 3.3.5a"
        ))?;
        shell
            .cast::<IPersistFile>()?
            .Save(&HSTRING::from(link.as_os_str()), true)
    }
}

fn collect_links(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            if depth > 0 {
                collect_links(&path, depth - 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

pub fn link_target(link: &Path) -> Option<PathBuf> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell
            .cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        let mut buf = [0u16; 1024];
        shell.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|c| *c == 0)?;
        (len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }
}

/// Постоянные диски. Съёмные и сетевые не трогаем: медленно и неожиданно для человека.
pub fn search_roots() -> Vec<PathBuf> {
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let drives = (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i as u8) as char));
    drives
        .filter(|d| unsafe { GetDriveTypeW(&wide(d)) } == DRIVE_FIXED)
        .map(PathBuf::from)
        .collect()
}

// ---------------------------------------------------------------- реестр

pub fn registry_string(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 2048];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            root,
            &wide(key),
            &wide(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut len),
        )
        .ok()
        .ok()?;
    }
    let end = buf.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&buf[..end]))
}

pub fn set_registry_string(key: &str, name: &str, value: &str) -> windows::core::Result<()> {
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &wide(key),
            &wide(name),
            REG_SZ.0,
            Some(data.as_ptr() as _),
            (data.len() * 2) as u32,
        )
        .ok()
    }
}

/// Первый байт двоичного значения.
pub fn registry_flag(key: &str, name: &str) -> Option<u8> {
    let mut buf = [0u8; 64];
    let mut len = buf.len() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &wide(key),
            &wide(name),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut len),
        )
        .ok()
        .ok()?;
    }
    (len > 0).then_some(buf[0])
}

pub fn delete_registry_value(key: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &wide(key), &wide(name));
    }
}

pub fn delete_registry_key(key: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()));
    }
}
