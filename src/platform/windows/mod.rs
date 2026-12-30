mod audio;
mod input;
mod preview;
mod setup;
mod system;
mod ui;

pub use audio::{Recorder, microphones, play};
pub use input::{game_has_focus, set_hotkeys, type_to_game};
pub use preview::start as preview;
#[cfg(debug_assertions)]
pub use setup::install_to;
pub use setup::{
    grant_and_install_addon, install_addon_elevated, install_managed, run_installer, run_uninstall,
    run_update,
};
pub use system::{
    data_dir, file_version, game_hints, init_thread, is_elevated, local_time, redirected,
    running_game, search_roots,
};
pub use ui::{notify, run_agent};

use windows::core::HSTRING;

fn wide(s: &str) -> HSTRING {
    HSTRING::from(s)
}

fn err(what: &str, e: windows::core::Error) -> String {
    format!("{what}: {}", e.message())
}
