//! Всё, что зависит от операционной системы.
//!
//! Чтобы добавить систему (например, Linux с клиентом под Wine), нужен модуль с теми же
//! функциями и типами, что перечислены ниже. Остальной код о системе ничего не знает.

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Microphone {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct RunningGame {
    pub pid: u32,
    pub dir: PathBuf,
    /// Процесс с повышенными правами: ввод из обычной программы до него не дойдёт.
    pub elevated: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Tone {
    Start,
    Stop,
    Error,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows as current;
pub(crate) use current::runtime_pump;

#[cfg(not(windows))]
compile_error!("Пока поддерживается только Windows: добавьте модуль в src/platform");

// Файлы и процессы.
pub use current::{
    data_dir, file_version, game_hints, init_thread, is_elevated, local_time, process_elevated,
    redirected, running_game, search_roots, system_language,
};
// Звук.
pub use current::{Recorder, microphones, play};
// Клавиша и ввод в игру.
#[cfg(debug_assertions)]
pub use current::install_to;
pub use current::preview;
pub(crate) use current::{WM_REHOOK, init_input, managed_notifications, rehook, shutdown_input};
pub use current::{game_has_focus, set_hotkeys, type_to_game, type_to_game_until};
// Режимы запуска, окна, уведомления.
pub use current::{
    grant_and_install_addon, install_addon_elevated, install_managed, notify, run_agent,
    run_installer, run_uninstall, run_update,
};
