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
    /// Живой текст поверх окна игры.
    pub overlay: bool,
    /// hold или toggle.
    pub mode: String,
    /// Привязки каналов в формате ROUTE=KEY;ROUTE=KEY. Пусто означает старую клавишу.
    pub bindings: String,
    pub whisper_target: String,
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
            lang: crate::models::default_lang(&platform::system_language(), &[]).into(),
            words: String::new(),
            auto_send: true,
            sounds: true,
            overlay: true,
            mode: "hold".into(),
            bindings: String::new(),
            whisper_target: String::new(),
            stamp: 0,
            games: Vec::new(),
        }
    }
}

static HOME: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Программа-хост задаёт свою папку данных; `None` возвращает обычную.
pub fn set_home(dir: Option<PathBuf>) {
    *HOME
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = dir;
}

/// Папка данных: exe, модель, настройки, журнал.
pub fn home() -> PathBuf {
    let chosen = HOME
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(dir) = chosen.as_ref() {
        return dir.clone();
    }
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
    /// Старая клавиша управляет текущим чатом до первого изменения привязок.
    pub fn hotkeys(&self) -> Vec<(String, String)> {
        if self.bindings.is_empty() {
            return vec![(self.key.clone(), "CURRENT".into())];
        }
        self.bindings
            .split(';')
            .filter_map(|entry| {
                let (route, key) = entry.split_once('=')?;
                let valid = matches!(
                    route,
                    "CURRENT"
                        | "SAY"
                        | "YELL"
                        | "WHISPER"
                        | "PARTY"
                        | "RAID"
                        | "RAID_WARNING"
                        | "GUILD"
                        | "OFFICER"
                        | "BATTLEGROUND"
                ) || (route.starts_with('C')
                    && route.len() > 1
                    && route.len() <= 257
                    && (route.len() - 1) % 2 == 0
                    && route[1..].bytes().all(|b| b.is_ascii_hexdigit()));
                let key = key
                    .replace("%3B", ";")
                    .replace("%3D", "=")
                    .replace("%25", "%");
                (valid && !key.is_empty() && key.len() <= 64).then(|| (key, route.into()))
            })
            .collect()
    }
    pub fn load() -> Config {
        Self::load_checked().unwrap_or_else(|e| {
            log(&format!(
                "config.json не читается, беру настройки по умолчанию: {e}"
            ));
            Config::default()
        })
    }

    /// Язык по умолчанию уточняется клиентом, пока игрок ничего не сохранял.
    pub fn guess_lang(&mut self, games: &[PathBuf]) {
        let clients: Vec<String> = games
            .iter()
            .flat_map(|g| crate::game::client_locales(g))
            .collect();
        self.lang = crate::models::default_lang(&platform::system_language(), &clients).into();
    }

    pub fn load_checked() -> Res<Config> {
        let path = home().join("config.json");
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_and_new_hotkeys() {
        let mut cfg = Config::default();
        assert_eq!(cfg.hotkeys(), [("ALT-CTRL-V".into(), "CURRENT".into())]);
        cfg.bindings = "GUILD=CTRL-%3D;SAY=SHIFT-%3B;YELL=CTRL-%25".into();
        assert_eq!(
            cfg.hotkeys(),
            [
                ("CTRL-=".into(), "GUILD".into()),
                ("SHIFT-;".into(), "SAY".into()),
                ("CTRL-%".into(), "YELL".into()),
            ]
        );
        cfg.bindings = "-".into();
        assert!(cfg.hotkeys().is_empty());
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
