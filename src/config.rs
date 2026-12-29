//! Настройки программы. Лежат в config.json в папке данных.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{Res, log, platform};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Клавиша в записи WoW: "ALT-CTRL-V", "F5", "BUTTON4".
    pub key: String,
    /// Идентификатор микрофона в системе; пусто = выбранный в системе по умолчанию.
    pub mic: String,
    pub lang: String,
    /// Слова-подсказки через запятую, разбор в speech::Words.
    pub words: String,
    pub auto_send: bool,
    pub sounds: bool,
    /// Когда настройки менялись (секунды Unix): по нему сверяемся с аддоном.
    pub stamp: i64,
    /// Папки, куда поставлен аддон.
    pub games: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            key: "ALT-CTRL-V".into(),
            mic: String::new(),
            lang: "ru".into(),
            words: String::new(),
            auto_send: true,
            sounds: true,
            stamp: 0,
            games: Vec::new(),
        }
    }
}

/// Папка данных: exe, модель, настройки, журнал.
pub fn home() -> PathBuf {
    std::env::var_os("KIKITA_WOW_VOICE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(platform::data_dir)
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Config {
    pub fn load() -> Config {
        let path = home().join("config.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Config::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            log(&format!(
                "config.json не читается, беру настройки по умолчанию: {e}"
            ));
            Config::default()
        })
    }

    pub fn save(&self) -> Res<()> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(&home().join("config.json"), text.as_bytes())
    }

    pub fn add_game(&mut self, dir: &std::path::Path) -> bool {
        let same = |a: &PathBuf| {
            a.to_string_lossy()
                .eq_ignore_ascii_case(&dir.to_string_lossy())
        };
        if self.games.iter().any(same) {
            return false;
        }
        self.games.push(dir.to_path_buf());
        true
    }
}

/// Пишет через временный файл, чтобы читатель не увидел половину.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Res<()> {
    let tmp = path.with_extension("tmp");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}
