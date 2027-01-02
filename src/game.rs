//! Клиент игры на диске: проверка папки, поиск, установка аддона, обмен настройками.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::config::{Config, now, write_atomic};
use crate::platform::{self, Microphone};
use crate::{Res, log};

const ADDON: &str = "KikitaWoWVoiceInput";
const FILES: [(&str, &str); 15] = [
    (
        "Lib/Locale.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Lib/Locale.lua"),
    ),
    (
        "Lib/Locale-enUS.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Lib/Locale-enUS.lua"),
    ),
    (
        "Lib/Locale-ruRU.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Lib/Locale-ruRU.lua"),
    ),
    (
        "Locales/enUS.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Locales/enUS.lua"),
    ),
    (
        "Locales/ruRU.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Locales/ruRU.lua"),
    ),
    (
        "KikitaWoWVoiceInput.toc",
        include_str!("../addon/KikitaWoWVoiceInput/KikitaWoWVoiceInput.toc"),
    ),
    (
        "Core.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Core.lua"),
    ),
    (
        "Settings.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Settings.lua"),
    ),
    (
        "Lib/Json.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Lib/Json.lua"),
    ),
    (
        "Lib/SettingsIO.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Lib/SettingsIO.lua"),
    ),
    (
        "Lib/UI.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Lib/UI.lua"),
    ),
    (
        "Lib/TransferUI.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Lib/TransferUI.lua"),
    ),
    (
        "SettingsData.lua",
        include_str!("../addon/KikitaWoWVoiceInput/SettingsData.lua"),
    ),
    (
        "Channels.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Channels.lua"),
    ),
    (
        "Indicator.lua",
        include_str!("../addon/KikitaWoWVoiceInput/Indicator.lua"),
    ),
];
const LOGO: &[u8] = include_bytes!("../addon/KikitaWoWVoiceInput/Lib/Kikita-logo.tga");
const STATE_STUB: &str = include_str!("../addon/KikitaWoWVoiceInput/State.lua");
/// Файлы прошлых версий аддона.
const OBSOLETE: [&str; 1] = ["KikitaWoWVoice.lua"];

/// Аддон написан для интерфейса 3.3.5; остальные версии клиента не подходят.
const VERSION: (u16, u16, u16) = (3, 3, 5);

/// Папка клиента 3.3.5? Имя exe у серверов бывает своё, поэтому смотрим на содержимое.
pub fn is_client(dir: &Path) -> bool {
    if !dir.join("Data").join("common.MPQ").is_file() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| has_ext(p, "exe"))
        .any(|p| is_client_exe(&p))
}

/// Языки клиента ("ruRU"): папки в Data с таким именем.
pub fn client_locales(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir.join("Data"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let b = name.as_bytes();
            let code = b.len() == 4
                && b[..2].iter().all(u8::is_ascii_lowercase)
                && b[2..].iter().all(u8::is_ascii_uppercase);
            (code && e.path().is_dir()).then_some(name)
        })
        .collect();
    found.sort();
    found
}

/// exe самой игры, а не лаунчера рядом с ней.
pub fn is_client_exe(exe: &Path) -> bool {
    match platform::file_version(exe) {
        Some(v) => v == VERSION,
        None => exe
            .file_stem()
            .is_some_and(|n| n.eq_ignore_ascii_case("wow")),
    }
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// Ищет клиенты: сперва там, где о них знает система, затем обходом дисков.
pub fn find_clients(known: &[PathBuf], budget: Duration) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut add = |dir: PathBuf| {
        let key = dir.to_string_lossy().to_lowercase();
        if !found
            .iter()
            .any(|f| f.to_string_lossy().to_lowercase() == key)
            && is_client(&dir)
        {
            found.push(dir);
        }
    };
    known
        .iter()
        .cloned()
        .chain(platform::game_hints())
        .for_each(&mut add);
    if found.is_empty() {
        scan(&platform::search_roots(), budget, &mut found);
    }
    found
}

/// Обход в ширину: игра обычно лежит неглубоко.
fn scan(roots: &[PathBuf], budget: Duration, found: &mut Vec<PathBuf>) {
    const MAX_DEPTH: usize = 6;
    const SKIP: [&str; 9] = [
        "windows",
        "$recycle.bin",
        "system volume information",
        "programdata",
        "node_modules",
        "winsxs",
        "appdata",
        "windows.old",
        "recovery",
    ];
    let started = Instant::now();
    let mut queue: VecDeque<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    let mut seen = HashSet::new();
    while let Some((dir, depth)) = queue.pop_front() {
        if started.elapsed() > budget {
            log("поиск игры: вышло время, часть папок не просмотрена");
            return;
        }
        if !seen.insert(dir.to_string_lossy().to_lowercase()) {
            continue;
        }
        if is_client(&dir) {
            found.push(dir);
            continue;
        }
        if depth == MAX_DEPTH {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            // is_dir у file_type ложно для ссылок и junction: в них не ходим, чтобы не зациклиться
            let name = e.file_name().to_string_lossy().to_lowercase();
            if e.file_type().is_ok_and(|t| t.is_dir())
                && !name.starts_with('.')
                && !SKIP.contains(&name.as_str())
            {
                queue.push_back((e.path(), depth + 1));
            }
        }
    }
}

pub fn addon_dir(game: &Path) -> PathBuf {
    game.join("Interface").join("AddOns").join(ADDON)
}

pub fn managed_files(game: &Path) -> Vec<PathBuf> {
    FILES
        .iter()
        .map(|(name, _)| addon_dir(game).join(name))
        .chain([addon_dir(game).join("Lib/Kikita-logo.tga")])
        .chain(OBSOLETE.iter().map(|name| addon_dir(game).join(name)))
        .chain([addon_dir(game).join("State.lua")])
        .collect()
}

/// Ставит или обновляет аддон. Если в папку нельзя писать, просит права у системы.
pub fn install_addon(game: &Path) -> Res<()> {
    match write_addon(game) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            log(&format!("нет прав на {}, прошу у системы", game.display()));
            platform::install_addon_elevated(game)?;
            if is_installed(game) {
                Ok(())
            } else {
                Err(format!("Не удалось записать аддон в {}", game.display()))
            }
        }
        r => r.map_err(|e| format!("Не удалось записать аддон в {}: {e}", game.display())),
    }
}

pub fn write_addon(game: &Path) -> std::io::Result<()> {
    let dir = addon_dir(game);
    std::fs::create_dir_all(&dir)?;
    for (name, text) in FILES {
        if let Some(parent) = dir.join(name).parent() {
            std::fs::create_dir_all(parent)?;
        }
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
            std::fs::write(path, text)?;
        }
    }
    if !dir.join("State.lua").exists() {
        std::fs::write(dir.join("State.lua"), STATE_STUB)?;
    }
    let logo = dir.join("Lib/Kikita-logo.tga");
    if std::fs::read(&logo).ok().as_deref() != Some(LOGO) {
        std::fs::write(logo, LOGO)?;
    }
    for name in OBSOLETE {
        let _ = std::fs::remove_file(dir.join(name));
    }
    Ok(())
}

pub fn is_installed(game: &Path) -> bool {
    let dir = addon_dir(game);
    FILES
        .iter()
        .all(|(name, text)| std::fs::read_to_string(dir.join(name)).is_ok_and(|t| t == *text))
        && std::fs::read(dir.join("Lib/Kikita-logo.tga"))
            .ok()
            .as_deref()
            == Some(LOGO)
}

pub fn remove_addon(game: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(addon_dir(game)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------- обмен настройками

/// Кладёт аддону действующие настройки и список микрофонов.
pub fn write_state(game: &Path, cfg: &Config, mics: &[Microphone]) -> Res<()> {
    write_atomic(
        &addon_dir(game).join("State.lua"),
        state_lua(cfg, mics, now()).as_bytes(),
    )
}

fn state_lua(cfg: &Config, mics: &[Microphone], written: i64) -> String {
    let mut s = String::from(
        "-- Пишет KikitaWoWVoice.exe, править руками бесполезно.\nKikitaWoWVoice_State = {\n",
    );
    s += &format!("\twritten = {written},\n\tstamp = {},\n", cfg.stamp);
    s += &format!(
        "\tkey = {},\n\tmic = {},\n\tlang = {},\n",
        quote(&cfg.key),
        quote(&cfg.mic),
        quote(&cfg.lang)
    );
    s += &format!("\twords = {},\n", quote(&cfg.words));
    s += &format!(
        "\toverlay = {},\n\tmode = {},\n\tbindings = {},\n\twhisperTarget = {},\n",
        cfg.overlay,
        quote(&cfg.mode),
        quote(&cfg.bindings),
        quote(&cfg.whisper_target)
    );
    s += &format!(
        "\tautoSend = {},\n\tsounds = {},\n\tmics = {{\n",
        cfg.auto_send, cfg.sounds
    );
    for m in mics {
        s += &format!(
            "\t\t{{ id = {}, name = {} }},\n",
            quote(&m.id),
            quote(&m.name.replace('|', "/"))
        );
    }
    s + "\t},\n}\n"
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out + "\""
}

/// Забирает настройки, изменённые в игре. true, если что-то поменялось.
pub fn read_settings(game: &Path, cfg: &mut Config) -> bool {
    let newest = saved_variables(game)
        .into_iter()
        .filter_map(|p| parse_saved(&std::fs::read_to_string(p).ok()?, cfg))
        .max_by_key(|c| c.stamp);
    match newest {
        Some(c) if c.stamp > cfg.stamp => {
            *cfg = c;
            true
        }
        _ => false,
    }
}

fn saved_variables(game: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in std::iter::once(game.to_path_buf()).chain(platform::redirected(game)) {
        let Ok(accounts) = std::fs::read_dir(root.join("WTF").join("Account")) else {
            continue;
        };
        for account in accounts.flatten() {
            for name in [ADDON, "KikitaWoWVoice"] {
                out.push(
                    account
                        .path()
                        .join("SavedVariables")
                        .join(format!("{name}.lua")),
                );
            }
        }
    }
    out.retain(|p| p.is_file());
    out
}

// Пропускает строку или таблицу, учитывая вложенные таблицы и экранирование.
fn value_end(s: &str, start: usize) -> Option<usize> {
    let b = s.as_bytes();
    let first = *b.get(start)?;
    if first == b'"' || first == b'\'' {
        let mut i = start + 1;
        while i < b.len() {
            if b[i] == b'\\' { i += 2; continue; }
            if b[i] == first { return Some(i + 1); }
            i += 1;
        }
        return None;
    }
    if first == b'{' {
        let mut depth = 1;
        let mut i = start + 1;
        while i < b.len() {
            match b[i] {
                b'"' | b'\'' => { i = value_end(s, i)?; continue; }
                b'{' => depth += 1,
                b'}' => { depth -= 1; if depth == 0 { return Some(i + 1); } }
                _ => {}
            }
            i += 1;
        }
        return None;
    }
    let end = s[start..].find(|c: char| c == ',' || c == '}' || c.is_whitespace())
        .map_or(s.len(), |n| start + n);
    (end > start).then_some(end)
}

/// Разбирает только поля корневой таблицы. Незавершённый файл откладывается.
fn parse_saved(text: &str, base: &Config) -> Option<Config> {
    let body = text.split_once("KikitaWoWVoiceDB = {")?.1;
    let root = format!("{{{body}");
    value_end(&root, 0)?;
    let mut c = Config {
        stamp: 0,
        ..base.clone()
    };
    let mut rest = body.trim_start();
    while !rest.starts_with('}') {
        let (name, value) = rest.strip_prefix("[\"")?.split_once("\"] = ")?;
        let end = value_end(value, 0)?;
        let field = &value[..end];
        rest = value[end..].trim_start().strip_prefix(',').unwrap_or(&value[end..]).trim_start();
        match name {
            "stamp" => c.stamp = field.parse::<f64>().ok()? as i64,
            "key" => c.key = unquote(field)?,
            "mic" => c.mic = unquote(field)?,
            "lang" => c.lang = unquote(field)?,
            "words" => c.words = unquote(field)?,
            "autoSend" => c.auto_send = field == "true",
            "sounds" => c.sounds = field == "true",
            "overlay" => c.overlay = field == "true",
            "mode" => c.mode = unquote(field)?,
            "bindings" => c.bindings = unquote(field)?,
            "whisperTarget" => c.whisper_target = unquote(field)?,
            _ => {}
        }
    }
    (c.stamp > 0).then_some(c)
}

fn unquote(s: &str) -> Option<String> {
    let s = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            match chars.next()? { 'n' => '\n', 'r' => '\r', 't' => '\t', other => other }
        } else { c });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_toc_file_is_installed() {
        let toc = FILES[FILES
            .iter()
            .position(|(name, _)| name.ends_with(".toc"))
            .unwrap()]
        .1;
        for line in toc.lines().filter(|line| line.ends_with(".lua")) {
            let name = line.replace('\\', "/");
            assert!(
                name == "State.lua" || FILES.iter().any(|(file, _)| *file == name),
                "{name}"
            );
        }
    }

    const SAVED: &str = "\r\nKikitaWoWVoiceDB = {\r\n\t[\"autoSend\"] = false,\r\n\t[\"stamp\"] = 1700000000,\r\n\t[\"key\"] = \"BUTTON4\",\r\n\t[\"mic\"] = \"{0.0.1.00000000}.{ab\\\\c}\",\r\n\t[\"sounds\"] = true,\r\n\t[\"lang\"] = \"uk\",\r\n\t[\"words\"] = \"рдд, голди шоны = галдишоны\",\r\n}\r\n";

    #[test]
    fn reads_what_the_client_saves() {
        let c = parse_saved(SAVED, &Config::default()).unwrap();
        assert_eq!(
            (c.key.as_str(), c.lang.as_str(), c.auto_send, c.sounds),
            ("BUTTON4", "uk", false, true)
        );
        assert_eq!(c.mic, "{0.0.1.00000000}.{ab\\c}");
        assert_eq!(c.words, "рдд, голди шоны = галдишоны");
        assert_eq!(c.stamp, 1_700_000_000);
    }

    #[test]
    fn client_language_is_read_from_data() {
        let dir = std::env::temp_dir().join(format!("kwv-locale-{}", std::process::id()));
        for name in ["ruRU", "enUS", "Cache", "abcd"] {
            std::fs::create_dir_all(dir.join("Data").join(name)).unwrap();
        }
        assert_eq!(client_locales(&dir), ["enUS", "ruRU"]);
        assert!(client_locales(&dir.join("нет")).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn half_written_file_is_ignored() {
        assert!(parse_saved(&SAVED[..SAVED.len() - 4], &Config::default()).is_none());
        assert!(parse_saved("KikitaWoWVoiceDB = nil", &Config::default()).is_none());
        let partial = "KikitaWoWVoiceDB = {\n\t[\"stamp\"] = 999,\n\t[\"__kikitaView\"] = {\n\t\t[\"version\"] = 1,\n\t},\n";
        assert!(parse_saved(partial, &Config::default()).is_none());
        let full = format!("{partial}\t[\"words\"] = \"one\\ntwo\",\n}}\n");
        let parsed = parse_saved(&full, &Config::default()).unwrap();
        assert_eq!(parsed.words, "one\ntwo");
    }

    #[test]
    fn newer_settings_win_and_older_lose() {
        let dir = std::env::temp_dir().join(format!("kwv-test-{}", std::process::id()));
        let sv = dir.join("WTF/Account/КТО-ТО/SavedVariables");
        std::fs::create_dir_all(&sv).unwrap();
        std::fs::write(sv.join("KikitaWoWVoice.lua"), SAVED).unwrap();
        let mut cfg = Config {
            stamp: 1_600_000_000,
            ..Config::default()
        };
        assert!(read_settings(&dir, &mut cfg));
        assert_eq!(cfg.key, "BUTTON4");
        assert!(!read_settings(&dir, &mut cfg));

        write_addon(&dir).unwrap();
        assert!(is_installed(&dir));
        remove_addon(&dir).unwrap();
        assert!(!is_installed(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn strings_are_escaped_for_lua() {
        assert_eq!(quote("Мик \"A\\B\"\n"), "\"Мик \\\"A\\\\B\\\" \"");
    }
}
