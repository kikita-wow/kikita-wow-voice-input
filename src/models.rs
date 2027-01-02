//! Наборы моделей речи. Граница программы с ними: «дай папку готового набора для языка».
//!
//! Все данные лежат в models.json, формат общий с каталогом crate `kikita-net`. Набор — один
//! ZIP (`archive`) или официальные файлы TinyASR, каждый сжат gzip отдельно (`gzip`). Записи
//! `unverified` игроку не предлагаются.
//! Когда `kikita-net` станет доступен как зависимость, `ensure` заменяется на
//! `kikita_net::models::install` с корнем `home()/models` (имена папок те же).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;

use crate::config::home;
use crate::{Res, log, net};

const CATALOG: &str = include_str!("models.json");

#[derive(Deserialize)]
struct Source {
    size: u64,
    sha256: String,
    sources: Vec<String>,
}

#[derive(Deserialize)]
struct ModelFile {
    name: String,
    /// Размер и сумма распакованного файла; у непроверенных наборов их нет.
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: String,
    gzip: Option<Source>,
}

#[derive(Deserialize)]
pub struct Model {
    id: String,
    version: u32,
    pub languages: Vec<String>,
    min_engine: u32,
    #[serde(default)]
    unverified: bool,
    archive: Option<Source>,
    files: Vec<ModelFile>,
}

#[derive(Deserialize)]
struct Catalog {
    names: BTreeMap<String, String>,
    /// Язык речи для языков системы, которых в наборах нет.
    system_aliases: BTreeMap<String, String>,
    /// Языки системы, которые важнее языка клиента: игроки часто ставят чужой клиент.
    system_first: Vec<String>,
    chat_replacements: BTreeMap<char, char>,
    models: Vec<Model>,
}

fn catalog() -> &'static Catalog {
    static CATALOG_DATA: OnceLock<Catalog> = OnceLock::new();
    CATALOG_DATA.get_or_init(|| serde_json::from_str(CATALOG).expect("models.json"))
}

/// Наборы, которые можно предлагать игроку с этим движком.
fn offered() -> impl Iterator<Item = &'static Model> {
    catalog()
        .models
        .iter()
        .filter(|m| !m.unverified && m.min_engine <= tinyasr::version())
}

/// Коды языков и их названия на них самих, в порядке каталога.
pub fn languages() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for code in offered().flat_map(|m| &m.languages) {
        if !out.iter().any(|(c, _)| c == code) {
            let name = catalog().names.get(code).unwrap_or(code);
            out.push((code, name));
        }
    }
    out
}

const FALLBACK: &str = "en";

/// Поддержанный язык для кода системы или клиента: "ru-RU", "nb_NO", "esMX".
fn supported(locale: &str) -> Option<&'static str> {
    let primary: String = locale
        .chars()
        .take_while(char::is_ascii_lowercase)
        .collect();
    let find = |code: &str| languages().into_iter().map(|l| l.0).find(|c| *c == code);
    find(&primary).or_else(|| find(catalog().system_aliases.get(&primary)?))
}

/// Язык речи, пока игрок не выбрал свой. Английский — запасной и ничего не решает:
/// английские систему и клиент ставят и те, кто говорит на другом языке.
pub fn default_lang(system: &str, clients: &[String]) -> &'static str {
    let system = supported(system);
    let first = system.filter(|s| catalog().system_first.iter().any(|l| l == s));
    let client = clients.iter().filter_map(|c| supported(c));
    first
        .into_iter()
        .chain(client)
        .chain(system)
        .find(|lang| *lang != FALLBACK)
        .unwrap_or(FALLBACK)
}

/// Буквы, которых нет в шрифте игры, заменяются на похожие из него.
pub fn chat_text(text: &str) -> String {
    let map = &catalog().chat_replacements;
    text.chars().map(|c| *map.get(&c).unwrap_or(&c)).collect()
}

/// Самый новый набор языка.
pub fn set_for(lang: &str) -> Res<&'static Model> {
    offered()
        .filter(|m| m.languages.iter().any(|l| l == lang))
        .max_by_key(|m| m.version)
        .ok_or_else(|| format!("Язык речи «{lang}» не поддерживается этой версией Voice"))
}

impl Model {
    pub fn key(&self) -> String {
        format!("{}-{}", self.id, self.version)
    }

    /// Сколько нужно скачать, байт.
    pub fn download_size(&self) -> u64 {
        match &self.archive {
            Some(a) => a.size,
            None => self
                .files
                .iter()
                .filter_map(|f| Some(f.gzip.as_ref()?.size))
                .sum(),
        }
    }

    /// Файл распознавания и файл определения речи в папке набора.
    pub fn engine_files(&self, dir: &Path) -> Res<(PathBuf, PathBuf)> {
        let find = |vad: bool| {
            self.files
                .iter()
                .find(|f| f.name.ends_with(".onnx") == vad)
                .map(|f| dir.join(&f.name))
                .ok_or_else(|| format!("неполное описание набора {}", self.id))
        };
        Ok((find(false)?, find(true)?))
    }

    /// Быстрая проверка по размеру; `deep` сверяет и суммы.
    fn present(&self, dir: &Path, deep: bool) -> bool {
        self.files.iter().all(|f| {
            let path = dir.join(&f.name);
            std::fs::metadata(&path).is_ok_and(|m| m.len() == f.size)
                && (!deep || net::hash_file(&path).is_ok_and(|h| h == f.sha256))
        })
    }

    /// Папка готового набора. `model` — место прежних версий программы: уже скачанное принимается.
    fn directory(&self, root: &Path, deep: bool) -> Option<PathBuf> {
        [root.join("models").join(self.key()), root.join("model")]
            .into_iter()
            .find(|dir| self.present(dir, deep))
    }
}

pub fn ready_dir(set: &Model, deep: bool) -> Option<PathBuf> {
    set.directory(&home(), deep)
}

/// Папка готового набора для языка; недостающий скачивается.
pub fn ensure(
    lang: &str,
    deep: bool,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Res<PathBuf> {
    install(
        set_for(lang)?,
        &home(),
        deep,
        cancel,
        progress,
        &check_engine,
    )
}

fn install(
    set: &Model,
    home: &Path,
    deep: bool,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
    check: &dyn Fn(&Model, &Path) -> Res<()>,
) -> Res<PathBuf> {
    if let Some(dir) = set.directory(home, deep) {
        return Ok(dir);
    }
    let root = home.join("models");
    std::fs::create_dir_all(&root).map_err(|e| net::disk(&e))?;
    let _lock = lock(&root, cancel)?;
    // Пока ждали, набор могла поставить другая программа.
    if let Some(dir) = set.directory(home, deep) {
        return Ok(dir);
    }
    // Набор собирается в стороне: прежний не трогается, пока новый не открылся движком.
    let target = root.join(set.key());
    let staging = root.join(format!("{}.tmp", set.key()));
    let _ = std::fs::remove_dir_all(&staging);
    let result = fetch(set, &root, &staging, cancel, progress)
        .and_then(|()| check(set, &staging))
        .and_then(|()| {
            if target.exists() {
                insist(|| std::fs::remove_dir_all(&target))?;
            }
            insist(|| std::fs::rename(&staging, &target))
        });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result?;
    clean(&root);
    log(&format!("набор {} на месте", set.key()));
    Ok(target)
}

/// Папку наборов меняет один поток одной программы. После сбоя система снимает блокировку сама.
fn lock(root: &Path, cancel: &AtomicBool) -> Res<File> {
    let file = File::create(root.join(".lock")).map_err(|e| net::disk(&e))?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::Error(e)) => return Err(net::disk(&e)),
            Err(_) if cancel.load(Ordering::Acquire) => return Err("Загрузка отменена".into()),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// Новые файлы ненадолго занимает антивирус.
fn insist(action: impl Fn() -> std::io::Result<()>) -> Res<()> {
    for _ in 0..10 {
        if action().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    action().map_err(|e| net::disk(&e))
}

/// Остатки прерванных загрузок, в том числе других языков.
fn clean(root: &Path) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        match path.extension().and_then(|e| e.to_str()) {
            Some("part") => drop(std::fs::remove_file(path)),
            Some("tmp") => drop(std::fs::remove_dir_all(path)),
            _ => {}
        }
    }
}

fn check_engine(set: &Model, dir: &Path) -> Res<()> {
    let (asr, vad) = set.engine_files(dir)?;
    let models = tinyasr::Models::load_file(asr, vad)?;
    let codes = models.langs();
    match set.languages.iter().find(|l| !speaks(&codes, l)) {
        Some(lang) => Err(format!("в наборе {} нет языка {lang}", set.id)),
        None => Ok(()),
    }
}

/// Движок принимает и код с вариантом письма: "no" подходит к "no-Bokmål".
pub fn speaks(codes: &[&str], lang: &str) -> bool {
    codes
        .iter()
        .any(|c| *c == lang || c.split(['-', '_']).next() == Some(lang))
}

fn fetch(
    set: &Model,
    root: &Path,
    into: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Res<()> {
    std::fs::create_dir_all(into).map_err(|e| net::disk(&e))?;
    let (total, mut done) = (set.download_size(), 0);
    let mut get = |source: &Source| -> Res<File> {
        // Имя по сумме: недокачанное продолжается и после перезапуска, и с другого источника.
        let packed = root.join(format!("{}.part", source.sha256));
        let mut result = Err("у набора нет источника".to_string());
        for url in &source.sources {
            result = net::fetch(url, &packed, source.size, &source.sha256, cancel, &|n| {
                progress(done + n, total)
            });
            if result.is_ok() || cancel.load(Ordering::Acquire) {
                break;
            }
        }
        result?;
        done += source.size;
        File::open(&packed).map_err(|e| e.to_string())
    };
    if let Some(archive) = &set.archive {
        let mut zip = zip::ZipArchive::new(get(archive)?).map_err(|e| e.to_string())?;
        for f in &set.files {
            let from = zip
                .by_name(&f.name)
                .map_err(|e| format!("архив модели: {}: {e}", f.name))?;
            unpack(from, f, into)?;
        }
    } else {
        for f in &set.files {
            let gzip = f.gzip.as_ref().ok_or("у файла набора нет источника")?;
            unpack(flate2::read::GzDecoder::new(get(gzip)?), f, into)?;
        }
    }
    Ok(())
}

fn unpack(from: impl Read, file: &ModelFile, into: &Path) -> Res<()> {
    let path = into.join(&file.name);
    let damaged = || format!("файл модели {} повреждён", file.name);
    let mut to = File::create(&path).map_err(|e| net::disk(&e))?;
    // Лишний байт выдаёт файл больше заявленного и не даёт заполнить диск.
    let written = std::io::copy(&mut from.take(file.size + 1), &mut to).map_err(|e| {
        use std::io::ErrorKind::{InvalidData, InvalidInput, UnexpectedEof};
        match e.kind() {
            InvalidData | InvalidInput | UnexpectedEof => damaged(),
            _ => net::disk(&e),
        }
    })?;
    drop(to);
    if written != file.size || net::hash_file(&path)? != file.sha256 {
        return Err(damaged());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::{Arc, Mutex};

    use sha2::{Digest, Sha256};

    use super::*;

    fn codes() -> Vec<&'static str> {
        languages().into_iter().map(|(c, _)| c).collect()
    }

    #[test]
    fn offered_sets_are_complete() {
        assert!(!codes().is_empty());
        for set in offered() {
            assert!(set.engine_files(Path::new("x")).is_ok(), "{}", set.id);
            for f in &set.files {
                assert!(f.size > 0 && f.sha256.len() == 64, "{}", f.name);
                assert!(set.archive.is_some() || f.gzip.is_some(), "{}", f.name);
            }
            for lang in &set.languages {
                assert!(catalog().names.contains_key(lang), "{lang}");
            }
        }
        for set in &catalog().models {
            for f in &set.files {
                assert!(!f.name.contains(['/', '\\', ':']) && !f.name.starts_with('.'));
                assert!(set.archive.is_some() != f.gzip.is_some(), "{}", f.name);
            }
            let sources = set.files.iter().filter_map(|f| f.gzip.as_ref());
            for s in set.archive.iter().chain(sources) {
                assert!(s.size > 0 && s.sha256.len() == 64, "{}", set.id);
                assert!(s.sources.iter().all(|u| u.starts_with("https://")));
            }
        }
        for lang in catalog()
            .system_aliases
            .values()
            .chain(&catalog().system_first)
        {
            assert!(lang == "no" || codes().contains(&lang.as_str()), "{lang}");
        }
        assert!(set_for("de").is_err());
    }

    #[test]
    fn addon_offers_the_same_languages() {
        let lua = include_str!("../addon/KikitaWoWVoiceInput/SettingsData.lua");
        let table = lua.split_once("KV.Languages = {").unwrap().1;
        let table = table.split_once("\n}").unwrap().0;
        let listed: Vec<&str> = table
            .lines()
            .filter_map(|l| l.trim().strip_prefix("{ \"")?.split('"').next())
            .collect();
        assert_eq!(listed, codes());
    }

    #[test]
    fn default_language_follows_system_and_client() {
        let pick = |system: &str, clients: &[&str]| {
            let clients: Vec<String> = clients.iter().map(|c| c.to_string()).collect();
            default_lang(system, &clients)
        };
        // Как в прежних версиях.
        assert_eq!(pick("ru-RU", &["enUS"]), "ru");
        assert_eq!(pick("be-BY", &[]), "ru");
        assert_eq!(pick("kk-KZ", &["enUS"]), "ru");
        assert_eq!(pick("uk-UA", &["ruRU"]), "uk");
        assert_eq!(pick("en-US", &["enUS", "ruRU"]), "ru");
        assert_eq!(pick("de-DE", &["ruRU"]), "ru");
        assert_eq!(pick("pl-PL", &["ruRU"]), "ru");
        // Новые языки.
        assert_eq!(pick("pl-PL", &["enGB"]), "pl");
        assert_eq!(pick("pt_BR", &[]), "pt");
        assert_eq!(pick("en-US", &["esMX"]), "es");
        assert_eq!(pick("zh-CN", &["deDE"]), "en");
        assert_eq!(pick("", &[]), "en");
    }

    #[test]
    fn missing_letters_are_replaced() {
        assert_eq!(chat_text("Și țară ȘȚ"), "Şi ţară ŞŢ");
    }

    #[test]
    fn model_downloaded_by_old_versions_is_accepted() {
        let root = std::env::temp_dir().join(format!("kiv-models-{}", std::process::id()));
        std::fs::create_dir_all(root.join("model")).unwrap();
        let set = set_for("ru").unwrap();
        assert_eq!(set.directory(&root, false), None);
        for f in &set.files {
            File::create(root.join("model").join(&f.name))
                .unwrap()
                .set_len(f.size)
                .unwrap();
        }
        assert_eq!(set.directory(&root, false), Some(root.join("model")));
        assert_eq!(set.directory(&root, true), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Сервер с поддержкой Range; первый ответ на каждый путь обрывается на `cut` байтах.
    fn serve(files: Vec<(&'static str, Vec<u8>)>, cut: usize) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let path = lines.next().unwrap().unwrap();
                let path = path.split(' ').nth(1).unwrap().to_string();
                let from = lines
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("range: bytes=")
                            .map(str::to_string)
                    })
                    .map_or(0, |r| r.trim_end_matches('-').parse::<usize>().unwrap());
                let first = !log.lock().unwrap().iter().any(|l| l.starts_with(&path));
                log.lock().unwrap().push(format!("{path} {from}"));
                let data = &files.iter().find(|f| f.0 == path).unwrap().1;
                let status = if from > 0 {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nConnection: close\r\n\r\n",
                    data.len() - from,
                    data.len() - 1,
                    data.len()
                );
                let end = if first {
                    data.len().min(from + cut)
                } else {
                    data.len()
                };
                let _ = stream.write_all(&data[from..end]);
            }
        });
        (url, seen)
    }

    fn sha(data: &[u8]) -> String {
        net::hex(&Sha256::digest(data))
    }

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::none());
        w.write_all(data).unwrap();
        w.finish().unwrap()
    }

    /// Набор из одного файла: `packed` лежит на сервере, `content` обещан описанием.
    fn one_file(url: &str, packed: &[u8], content: &[u8]) -> Model {
        Model {
            id: "set".into(),
            version: 2,
            languages: vec!["xx".into()],
            min_engine: 0,
            unverified: false,
            archive: None,
            files: vec![ModelFile {
                name: "a.tzf".into(),
                size: content.len() as u64,
                sha256: sha(content),
                gzip: Some(Source {
                    size: packed.len() as u64,
                    sha256: sha(packed),
                    sources: vec![format!("{url}/a")],
                }),
            }],
        }
    }

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("kiv-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("models/old-1")).unwrap();
            std::fs::write(dir.join("models/old-1/a"), "old").unwrap();
            Folder(dir)
        }
        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(self.0.join("models"))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|n| n != ".lock")
                .collect();
            names.sort();
            names
        }
        fn install(&self, set: &Model, check: &dyn Fn(&Model, &Path) -> Res<()>) -> Res<PathBuf> {
            let go = AtomicBool::new(false);
            install(set, &self.0, true, &go, &|_, _| {}, check)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn broken_download_resumes_and_engine_refusal_keeps_the_old_set() {
        let content: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let packed = gz(&content);
        let (url, seen) = serve(vec![("/a", packed.clone())], 100_000);
        let set = one_file(&url, &packed, &content);
        let folder = Folder::new("resume");
        std::fs::create_dir(folder.0.join("models/dead-1.tmp")).unwrap();
        std::fs::write(folder.0.join("models/dead.part"), "x").unwrap();

        let refused = folder.install(&set, &|_, _| Err("не открылся".into()));
        assert_eq!(refused.unwrap_err(), "не открылся");
        assert!(!folder.0.join("models/set-2").exists());
        assert!(folder.names().contains(&"old-1".to_string()));

        let dir = folder.install(&set, &|_, _| Ok(())).unwrap();
        assert!(set.present(&dir, true));
        assert_eq!(folder.names(), ["old-1", "set-2"]);
        assert_eq!(*seen.lock().unwrap(), ["/a 0", "/a 100000"]);

        // Повреждённый файл того же размера замечает полная проверка.
        let mut bad = content.clone();
        bad[5] ^= 1;
        std::fs::write(dir.join("a.tzf"), bad).unwrap();
        folder.install(&set, &|_, _| Ok(())).unwrap();
        assert!(set.present(&dir, true));
    }

    #[test]
    fn wrong_bytes_and_gzip_bomb_are_rejected() {
        let folder = Folder::new("bad");
        let content = vec![7; 1000];
        for (sent, promised) in [
            (gz(&[8; 1000]), gz(&content)),
            (gz(&vec![0; 5_000_000]), gz(&vec![0; 5_000_000])),
            (b"not gzip".to_vec(), b"not gzip".to_vec()),
        ] {
            let (url, _) = serve(vec![("/a", sent)], usize::MAX / 2);
            let set = one_file(&url, &promised, &content);
            let error = folder.install(&set, &|_, _| Ok(())).unwrap_err();
            assert!(error.contains("повреждён"), "{error}");
            assert!(!folder.0.join("models/set-2").exists());
            assert!(!folder.0.join("models/set-2.tmp").exists());
        }
    }

    #[test]
    fn cancelled_download_stops_and_leaves_no_set() {
        let content = vec![7; 300_000];
        let packed = gz(&content);
        let (url, _) = serve(vec![("/a", packed.clone())], usize::MAX / 2);
        let set = one_file(&url, &packed, &content);
        let folder = Folder::new("cancel");
        let cancel = AtomicBool::new(false);
        let stop = |_, _| cancel.store(true, Ordering::Release);
        let result = install(&set, &folder.0, true, &cancel, &stop, &|_, _| Ok(()));
        assert_eq!(result.unwrap_err(), "Загрузка отменена");
        assert!(!folder.0.join("models/set-2").exists());
    }
}
