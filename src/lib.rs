//! Kikita WoW Voice Input: голосовой ввод в чат World of Warcraft 3.3.5a.
//!
//! Один exe. Запущенный пользователем ставит себя, аддон и модель; установленный
//! (с ключом --agent) ждёт игру в фоне. Всё, что зависит от системы, лежит в platform.

pub mod app;
pub mod config;
pub mod game;
pub mod install_tx;
mod loader;
pub mod models;
pub mod net;
pub mod platform;
pub mod protocol;
pub mod runtime;
pub mod speech;

use std::io::Write;

pub type Res<T> = Result<T, String>;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn log(text: &str) {
    const LIMIT: u64 = 1 << 20;
    let path = config::home().join("log.txt");
    let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > LIMIT);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(!big)
        .write(true)
        .truncate(big)
        .open(&path);
    if let Ok(mut f) = file {
        let _ = writeln!(f, "{} {text}", platform::local_time());
    }
}
