//! Распознавание речи. Какие файлы нужны языку, знает models.

use std::sync::atomic::AtomicBool;

use crate::config::{Config, home};
use crate::{Res, models};

pub const RATE: u32 = 16_000;
/// Сила подсказок. Подобрана на быстрой шумной речи: при 1.3 (как в tinyasr) редкие слова ещё
/// теряются, при 4.5 модель вставляет их вместо других форм слова.
const HINT_SCORE: f32 = 2.5;
/// Встроенные словари: язык, подсказки, замены.
const DICTIONARIES: &[(&str, &str, &str)] = &[(
    "ru",
    include_str!("words_ru.txt"),
    include_str!("fixes_ru.txt"),
)];

/// Набор выбранного в настройках языка; быстрая проверка по размеру.
pub fn model_ready() -> bool {
    let lang = Config::load().lang;
    models::set_for(&lang).is_ok_and(|set| models::ready_dir(set, false).is_some())
}

/// То же с проверкой сумм, для явной установки встроенного модуля.
pub fn model_verified() -> bool {
    let lang = Config::load().lang;
    models::set_for(&lang).is_ok_and(|set| models::ready_dir(set, true).is_some())
}

pub fn download_model(progress: &dyn Fn(u64, u64)) -> Res<()> {
    models::ensure(
        &Config::load().lang,
        false,
        &AtomicBool::new(false),
        progress,
    )
    .map(|_| ())
}

/// Вызывается только по явному действию пользователя в менеджере.
pub fn install_model(progress: &dyn Fn(u64, u64)) -> Res<()> {
    // Журнал и настройки лежат там же, где модели.
    std::fs::create_dir_all(home()).map_err(|e| e.to_string())?;
    models::ensure(
        &Config::load().lang,
        true,
        &AtomicBool::new(false),
        progress,
    )
    .map(|_| ())
}

pub struct Recognizer {
    models: tinyasr::Models,
    set: String,
}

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
            let mut session = tinyasr::Session::new(&model.models, &lang, Default::default())?;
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
    /// Открывает уже скачанный набор языка.
    pub fn load(lang: &str) -> Res<Recognizer> {
        let set = models::set_for(lang)?;
        let dir = models::ready_dir(set, false).ok_or(
            "Модель для выбранного языка не установлена. Установите или восстановите Voice в программе Kikita WoW",
        )?;
        let (asr, vad) = set.engine_files(&dir)?;
        let mut m = tinyasr::Models::load_file(asr, vad)?;
        // Половина ядер, но не больше четырёх: рядом работает игра.
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        m.set_threads((cores / 2).clamp(1, 4));
        Ok(Recognizer {
            models: m,
            set: set.key(),
        })
    }

    /// Загружен именно этот набор.
    pub fn is_set(&self, key: &str) -> bool {
        self.set == key
    }

    /// Загруженный набор умеет распознавать этот язык.
    pub fn speaks(&self, lang: &str) -> bool {
        models::speaks(&self.models.langs(), lang)
    }

    /// Моно 16 кГц -> текст. Пустая строка, если речи нет.
    pub fn transcribe(&self, pcm: &[f32], lang: &str, words: &Words) -> Res<String> {
        let mut t = tinyasr::Transcription::new(&self.models, lang, tinyasr::DEFAULT_BEAM)?;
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
        let Some((_, hints, fixes)) = DICTIONARIES.iter().find(|d| d.0 == lang) else {
            return words;
        };
        let hints = Words::parse(&without_comments(hints));
        // Замены в подсказки не идут: их правая часть там уже есть.
        let fixes = Words::parse(&without_comments(fixes));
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
