//! Модель распознавания: загрузка с GitHub и сама расшифровка.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::config::home;
use crate::{Res, log, net};

const URL: &str =
    "https://github.com/kikita13/kikita-wow-voice/releases/download/v0.1.1/model-en-ru-uk.zip";
const ZIP_SHA256: &str = "d7d0a547895ea906c5d097cf2652017e4bff333a86b8d5abd2668c080be5d5d9";
/// Имя, размер и сумма каждого файла в архиве.
const FILES: [(&str, u64, &str); 2] = [
    (
        "en-ru-uk.tzf",
        38_257_705,
        "78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69",
    ),
    (
        "silero_vad.onnx",
        2_204_103,
        "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31",
    ),
];
pub const RATE: u32 = 16_000;
/// Сила подсказок. Подобрана на быстрой шумной речи: при 1.3 (как в tinyasr) редкие слова ещё
/// теряются, при 4.5 модель вставляет их вместо других форм слова.
const HINTS_RU: &str = include_str!("words_ru.txt");
const FIXES_RU: &str = include_str!("fixes_ru.txt");
const HINT_SCORE: f32 = 2.5;
static MODEL_INSTALL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn dir() -> PathBuf {
    home().join("model")
}

/// Быстрая проверка по размеру; суммы сверяются один раз, при загрузке.
pub fn model_ready() -> bool {
    FILES
        .iter()
        .all(|(name, size, _)| std::fs::metadata(dir().join(name)).is_ok_and(|m| m.len() == *size))
}

pub fn download_model(progress: &dyn Fn(u64, u64)) -> Res<()> {
    let _install = MODEL_INSTALL.lock().unwrap();
    if model_ready() {
        return Ok(());
    }
    fetch_model(progress)
}

/// Проверка ресурсов для явной установки встроенного модуля.
pub fn model_verified() -> bool {
    use std::io::Read;
    FILES.iter().all(|(name, size, sha)| {
        let Ok(mut file) = std::fs::File::open(dir().join(name)) else {
            return false;
        };
        if !file.metadata().is_ok_and(|m| m.len() == *size) {
            return false;
        }
        let mut hash = Sha256::new();
        let mut buf = [0u8; 65536];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => hash.update(&buf[..n]),
                Err(_) => return false,
            }
        }
        net::hex(&hash.finalize()) == *sha
    })
}

/// Вызывается только по явному действию пользователя в менеджере.
pub fn install_model(progress: &dyn Fn(u64, u64)) -> Res<()> {
    let _install = MODEL_INSTALL.lock().unwrap();
    if model_verified() {
        return Ok(());
    }
    fetch_model(progress)?;
    if model_verified() {
        Ok(())
    } else {
        Err("Проверка модели Voice не пройдена".into())
    }
}

fn fetch_model(progress: &dyn Fn(u64, u64)) -> Res<()> {
    let zip = home().join(format!("model-{}.zip.part", std::process::id()));
    let result = net::download(URL, &zip, Some(ZIP_SHA256), progress).and_then(|_| unpack(&zip));
    let _ = std::fs::remove_file(&zip);
    result
}

fn unpack(zip: &Path) -> Res<()> {
    let file = std::fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    for (name, _, sha) in FILES {
        let mut from = archive
            .by_name(name)
            .map_err(|e| format!("архив модели: {name}: {e}"))?;
        let tmp = dir().join(format!("{name}.{}.part", std::process::id()));
        let result = (|| {
            let mut to = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
            let mut hash = Sha256::new();
            let mut buf = vec![0; 1 << 16];
            loop {
                let n = from.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
                to.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            }
            drop(to);
            if net::hex(&hash.finalize()) != sha {
                return Err(format!("файл модели {name} повреждён"));
            }
            std::fs::rename(&tmp, dir().join(name)).map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result?;
    }
    log("модель на месте");
    Ok(())
}

pub struct Recognizer(tinyasr::Models);

/// Отдельный поток декодирует поступающий звук. Финальный текст по-прежнему
/// рассчитывается полным проходом после остановки записи.
pub struct Live {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<Res<String>>>,
}
impl Live {
    pub fn start(
        model: std::sync::Arc<Recognizer>,
        samples: std::sync::Arc<std::sync::Mutex<Vec<f32>>>,
        lang: String,
        words: String,
        pid: u32,
        overlay: bool,
    ) -> Live {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            // Индикатор появляется сразу, ещё до первого фрагмента речи.
            let preview = overlay.then(|| crate::platform::preview(pid));
            let mut session = tinyasr::Session::new(&model.0, &lang, Default::default())?;
            let hints = Words::for_lang(&words, &lang);
            let phrases: Vec<&str> = hints.hints.iter().map(String::as_str).collect();
            session.set_context_phrases(&phrases, HINT_SCORE);
            let (mut offset, mut committed) = (0, Vec::<tinyasr::Word>::new());
            let mut last = String::new();
            while !flag.load(Ordering::Relaxed) {
                let chunk = {
                    let pcm = samples.lock().unwrap();
                    let end = (offset + 5120).min(pcm.len());
                    if end - offset < 640 {
                        Vec::new()
                    } else {
                        pcm[offset..end].to_vec()
                    }
                };
                if chunk.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                }
                offset += chunk.len();
                for event in session.push(&chunk) {
                    match event {
                        tinyasr::Event::Commit(words) => committed.extend(words),
                        tinyasr::Event::Replace(words) => committed = words,
                        tinyasr::Event::Partial { open, tail } => {
                            let mut text = String::new();
                            for word in committed.iter().chain(open.iter()).chain(tail.iter()) {
                                if !word.join && !text.is_empty() {
                                    text.push(' ');
                                }
                                text.push_str(&word.text);
                            }
                            let text = hints.fix(&text);
                            if text != last {
                                if let Some(tx) = &preview {
                                    let _ = tx.send(text.clone());
                                }
                                last = text;
                            }
                        }
                        _ => {}
                    }
                }
            }
            // После остановки передаём остаток записи и фиксируем тот же сеанс.
            let rest = { samples.lock().unwrap()[offset..].to_vec() };
            let events = session.push(&rest).into_iter().chain(session.finish());
            for event in events {
                match event {
                    tinyasr::Event::Commit(words) => committed.extend(words),
                    tinyasr::Event::Replace(words) => committed = words,
                    _ => {}
                }
            }
            let mut text = String::new();
            for word in committed {
                if !word.join && !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&word.text);
            }
            Ok(hints.fix(&text))
        });
        Live {
            stop,
            thread: Some(thread),
        }
    }

    pub fn finish(mut self) -> Res<String> {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.thread
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err("Распознавание прервано".into()))
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Recognizer {
    pub fn load() -> Res<Recognizer> {
        let mut m = tinyasr::Models::load_file(dir().join(FILES[0].0), dir().join(FILES[1].0))?;
        // Половина ядер, но не больше четырёх: рядом работает игра.
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        m.set_threads((cores / 2).clamp(1, 4));
        Ok(Recognizer(m))
    }

    /// Моно 16 кГц -> текст. Пустая строка, если речи нет.
    pub fn transcribe(&self, pcm: &[f32], lang: &str, words: &Words) -> Res<String> {
        let mut t = tinyasr::Transcription::new(&self.0, lang, tinyasr::DEFAULT_BEAM)?;
        let hints: Vec<&str> = words.hints.iter().map(String::as_str).collect();
        t.set_context_phrases(&hints, HINT_SCORE);
        t.push(pcm);
        t.finish();
        let mut text = String::new();
        for word in t.flatten() {
            if !word.join && !text.is_empty() {
                text.push(' ');
            }
            text += &word.text;
        }
        Ok(words.fix(&text))
    }
}

/// Слова игрока: подсказки модели и замены.
///
/// Записаны через запятую: «галдишоны, рдд, голди шоны = галдишоны». Обычное слово только
/// подсказывает модели, запись со знаком «=» ещё и меняет услышанное слева на то, что справа.
#[derive(Default, Debug, PartialEq)]
pub struct Words {
    hints: Vec<String>,
    fixes: Vec<(Vec<String>, String)>,
}

impl Words {
    /// Слова игрока вместе со встроенным словарём. Слова игрока главнее.
    pub fn for_lang(own: &str, lang: &str) -> Words {
        let mut words = Words::parse(own);
        if lang != "ru" {
            return words;
        }
        let hints = Words::parse(&without_comments(HINTS_RU));
        // Замены в подсказки не идут: их правая часть там уже есть.
        let fixes = Words::parse(&without_comments(FIXES_RU));
        words.hints.extend(hints.hints);
        words.fixes.extend(hints.fixes);
        words.fixes.extend(fixes.fixes);
        words.sort();
        words
    }

    pub fn parse(text: &str) -> Words {
        let mut words = Words::default();
        for item in text.split([',', ';', '\n']) {
            let (heard, wanted) = item
                .split_once('=')
                .map_or((None, item), |(h, w)| (Some(h), w));
            let wanted = wanted.split_whitespace().collect::<Vec<_>>().join(" ");
            if wanted.is_empty() {
                continue;
            }
            let heard: Vec<String> = heard
                .unwrap_or("")
                .split_whitespace()
                .map(str::to_lowercase)
                .collect();
            // Без «=» слово заменяет само себя: модель любит заглавные там, где их не просили.
            let itself = || wanted.split(' ').map(str::to_lowercase).collect();
            words.fixes.push((
                if heard.is_empty() { itself() } else { heard },
                wanted.clone(),
            ));
            if !words.hints.contains(&wanted) {
                words.hints.push(wanted);
            }
        }
        words.sort();
        words
    }

    /// Сначала длинные: «голди шоны» важнее, чем «голди». Порядок равных сохраняется,
    /// поэтому запись игрока срабатывает раньше встроенной.
    fn sort(&mut self) {
        self.fixes
            .sort_by_key(|(heard, _)| std::cmp::Reverse(heard.len()));
    }

    /// Меняет только целые слова; знаки вокруг и заглавная буква в начале фразы остаются.
    fn fix(&self, text: &str) -> String {
        let edge = |c: char| !c.is_alphanumeric();
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut out: Vec<String> = Vec::new();
        let mut i = 0;
        while i < words.len() {
            let hit = self.fixes.iter().find(|(heard, _)| {
                words[i..].len() >= heard.len()
                    && heard
                        .iter()
                        .zip(&words[i..])
                        .all(|(h, w)| w.trim_matches(edge).to_lowercase() == *h)
            });
            let Some((heard, wanted)) = hit else {
                out.push(words[i].to_string());
                i += 1;
                continue;
            };
            let (first, last) = (words[i], words[i + heard.len() - 1]);
            let start = first.trim_start_matches(edge);
            let mut wanted = wanted.clone();
            let opens = i == 0 || words[i - 1].ends_with(['.', '!', '?', '…']);
            if opens && start.starts_with(char::is_uppercase) {
                let mut c = wanted.chars();
                wanted = c
                    .next()
                    .into_iter()
                    .flat_map(char::to_uppercase)
                    .chain(c)
                    .collect();
            }
            out.push(format!(
                "{}{wanted}{}",
                &first[..first.len() - start.len()],
                &last[last.trim_end_matches(edge).len()..]
            ));
            i += heard.len();
        }
        out.join(" ")
    }
}

fn without_comments(text: &str) -> String {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_split_by_commas() {
        let w = Words::parse(" галдишоны, рдд ,, голди  Шоны = галдишоны\nЦЛК, = , x=");
        assert_eq!(w.hints, ["галдишоны", "рдд", "ЦЛК"]);
        assert_eq!(
            w.fixes[0],
            (
                vec!["голди".to_string(), "шоны".into()],
                "галдишоны".to_string()
            )
        );
        assert_eq!(Words::parse("  "), Words::default());
    }

    #[test]
    fn only_whole_words_are_replaced() {
        let w = Words::parse("голди = золото, голди шоны = галдишоны");
        assert_eq!(
            w.fix("Голди шоны, есть голди? голдины"),
            "Галдишоны, есть золото? голдины"
        );
        assert_eq!(w.fix("«голди»"), "«золото»");
        assert_eq!(w.fix(""), "");
    }

    #[test]
    fn builtin_words_work_and_yield_to_the_player() {
        let w = Words::for_lang("цлк = Цитадель", "ru");
        assert_eq!(
            w.fix("Нужен РДД в ЦЛК, говнакс"),
            "Нужен рдд в Цитадель, го в Накс"
        );
        assert_eq!(Words::for_lang("", "en"), Words::default());
        assert_eq!(
            Words::for_lang("", "ru").fix("Кот спит, целый день дождь"),
            "Кот спит, целый день дождь"
        );
    }

    #[test]
    fn hints_keep_the_players_spelling() {
        let w = Words::parse("галдишоны, ЦЛК, рдд");
        assert_eq!(
            w.fix("Где мои Галдишоны? Галдишоны в цлк. РДД, го!"),
            "Где мои галдишоны? Галдишоны в ЦЛК. Рдд, го!"
        );
    }
}
