mod audio;
mod input;
mod preview;
pub(crate) mod runtime_pump;
mod setup;
mod system;
mod ui;

pub use audio::{Recorder, microphones, play};
pub(crate) use input::{WM_REHOOK, init as init_input, rehook, shutdown as shutdown_input};
pub use input::{game_has_focus, set_hotkeys, type_to_game, type_to_game_until};
pub use preview::start as preview;
#[cfg(debug_assertions)]
pub use setup::install_to;
pub use setup::{
    grant_and_install_addon, install_addon_elevated, install_managed, run_installer, run_uninstall,
    run_update,
};
pub use system::{
    data_dir, file_version, game_hints, init_thread, is_elevated, local_time, process_elevated,
    redirected, running_game, search_roots, system_language,
};
pub(crate) use ui::managed_notifications;
pub use ui::{notify, run_agent};

use windows::core::HSTRING;

fn wide(s: &str) -> HSTRING {
    HSTRING::from(s)
}

fn err(what: &str, e: windows::core::Error) -> String {
    format!("{what}: {}", e.message())
}
