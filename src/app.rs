//! Работа программы: ждёт игру, слушает клавишу, расшифровывает и отдаёт текст аддону.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::{Config, now};
use crate::loader::{Event, Loader};
use crate::platform::{self, Microphone, Recorder, RunningGame, Tone};
use crate::protocol::{Kind, Reason, clean, frame, notice};
use crate::speech::{Live, RATE, Recognizer, Words};
use crate::{Res, game, log, models};

/// Что происходит внутри, для программы-хоста: коды и данные вместо готовых фраз.
#[derive(Clone, Debug)]
pub enum Signal {
    Game {
        dir: PathBuf,
        elevated: bool,
    },
    GameClosed,
    Recording(bool),
    /// Набора языка нет на диске: скачивает хост.
    ModelMissing(String),
    ModelReady(String),
    ModelBroken(String),
    Microphone,
    Silent,
    Speech,
    Delivery,
    Hotkeys,
}

/// Хост сам ищет игру и слушает сигналы; установкой аддона и загрузками занят тоже он.
pub struct Host {
    pub find: Box<dyn FnMut() -> Option<RunningGame> + Send>,
    pub signal: Box<dyn Fn(Signal) + Send>,
}

pub enum Command {
    /// Набор скачан: повторить загрузку без паузы.
    ModelsChanged,
    Press(String),
    Release,
    /// Настройки поменяли в меню значка.
    SettingsChanged,
    Stop,
}

const POLL: Duration = Duration::from_millis(1500);
/// Аддон считает программу живой, если State.lua свежее двух минут.
const HEARTBEAT: Duration = Duration::from_secs(30);
/// Конец слова часто звучит уже после отпускания клавиши.
const TAIL: Duration = Duration::from_millis(150);
const MIN_SPEECH: Duration = Duration::from_millis(300);
const MAX_SPEECH: Duration = Duration::from_secs(60);

pub type Shared = Arc<Mutex<Config>>;

struct Session {
    game: RunningGame,
    recognizer: Option<Arc<Recognizer>>,
    /// Последний язык, который умел загруженный набор.
    spoken: String,
    mics: Vec<Microphone>,
    state_written: Instant,
}

pub struct Worker {
    cfg: Shared,
    session: Option<Session>,
    recording: Option<(Recorder, Instant)>,
    route: String,
    live: Option<Live>,
    loader: Loader<Recognizer>,
    /// Причина, о которой игроку уже сказано в игре.
    told: String,
    /// Негодные клавиши, о которых уже сказано: проверка повторяется каждые полминуты.
    told_keys: Vec<(String, String)>,
    /// Встроенный режим ограничен выбранным пользователем клиентом.
    game_scope: Option<PathBuf>,
    cancelled: Arc<AtomicBool>,
    host: Option<Host>,
}

/// Клавиши освобождаются при любом выходе потока, в том числе при панике.
struct Hotkeys;

impl Drop for Hotkeys {
    fn drop(&mut self) {
        platform::set_hotkeys(&[], 0);
    }
}

/// Рабочий поток. Окна, значок и перехват клавиш живут в главном потоке платформы.
pub fn spawn(cfg: Shared, commands: Receiver<Command>) -> std::thread::JoinHandle<()> {
    spawn_controlled(cfg, commands, None, Arc::new(AtomicBool::new(false)), None)
}

pub(crate) fn spawn_controlled(
    cfg: Shared,
    commands: Receiver<Command>,
    game_scope: Option<PathBuf>,
    cancelled: Arc<AtomicBool>,
    host: Option<Host>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        platform::init_thread();
        let _keys = Hotkeys;
        Worker {
            cfg,
            session: None,
            recording: None,
            route: String::new(),
            live: None,
            loader: Loader::default(),
            told: String::new(),
            told_keys: Vec::new(),
            game_scope,
            cancelled,
            host,
        }
        .run(commands);
    })
}

pub fn handler(tx: Sender<Command>) -> impl Fn(Option<String>) + Send + Sync + 'static {
    move |route| {
        let _ = tx.send(match route {
            Some(route) => Command::Press(route),
            None => Command::Release,
        });
    }
}

impl Worker {
    fn run(mut self, commands: Receiver<Command>) {
        if !self.managed() {
            for dir in self.config().games {
                if dir.is_dir() && !game::is_installed(&dir) {
                    if let Err(e) = game::write_addon(&dir) {
                        log(&format!("аддон в {} не обновлён: {e}", dir.display()));
                    }
                }
            }
        }
        let mut polled: Option<Instant> = None;
        loop {
            if self.cancelled.load(Ordering::Acquire) {
                self.cancel_recording();
                return;
            }
            if polled.is_none_or(|t| t.elapsed() >= POLL) && self.recording.is_none() {
                self.poll();
                polled = Some(Instant::now());
            }
            let command = commands.recv_timeout(if self.recording.is_some() {
                Duration::from_millis(100)
            } else {
                Duration::from_millis(500)
            });
            if self.recording.is_some()
                && !self
                    .session
                    .as_ref()
                    .is_some_and(|s| platform::game_has_focus(s.game.pid))
            {
                self.cancel_recording();
            }
            match command {
                Ok(Command::Press(route)) => {
                    if self.config().mode == "toggle" && self.recording.is_some() {
                        self.release();
                    } else {
                        self.press(route);
                    }
                }
                Ok(Command::Release) => {
                    if self.config().mode != "toggle" {
                        self.release();
                    }
                }
                Ok(Command::SettingsChanged) => self.write_state(),
                Ok(Command::ModelsChanged) => {
                    self.loader.retry();
                    self.load_model();
                }
                Ok(Command::Stop) => {
                    self.cancel_recording();
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if self
                .recording
                .as_ref()
                .is_some_and(|(_, t)| t.elapsed() > MAX_SPEECH)
            {
                self.release();
            }
        }
    }

    fn config(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }

    fn managed(&self) -> bool {
        self.game_scope.is_some() || self.host.is_some()
    }

    fn signal(&self, signal: Signal) {
        if let Some(host) = &self.host {
            (host.signal)(signal);
        }
    }

    // ------------------------------------------------------------ игра

    fn poll(&mut self) {
        let running = match &mut self.host {
            Some(host) => (host.find)(),
            None => platform::running_game().filter(|g| {
                self.game_scope
                    .as_ref()
                    .is_none_or(|scope| same_directory(scope, &g.dir) && game::is_installed(scope))
            }),
        };
        match (&self.session, running) {
            (None, Some(g)) => self.game_started(g),
            (Some(s), Some(g)) if s.game.pid != g.pid => self.game_started(g),
            (Some(_), None) => {
                log("игра закрыта");
                platform::set_hotkeys(&[], 0);
                self.session = None;
                self.signal(Signal::GameClosed);
            }
            _ => {}
        }
        self.sync();
        self.load_model();
    }

    fn game_started(&mut self, g: RunningGame) {
        log(&format!("игра запущена: {}", g.dir.display()));
        let mut cfg = self.config();
        self.signal(Signal::Game {
            dir: g.dir.clone(),
            elevated: g.elevated && !platform::is_elevated(),
        });
        if !self.managed() && cfg.add_game(&g.dir) {
            // Этой папки при установке не нашли: ставим сейчас, заработает со следующего запуска.
            match game::install_addon(&g.dir) {
                Ok(()) => platform::notify(
                    "Аддон установлен в новую папку игры. Перезапустите игру, чтобы он появился.",
                ),
                Err(e) => platform::notify(&e),
            }
            self.store(&cfg);
        }
        if self.host.is_none() && g.elevated && !platform::is_elevated() {
            platform::notify(
                "Игра запущена от имени администратора, поэтому Windows не даёт программе ввести текст. \
                 Нажмите на значок правой кнопкой и выберите «Перезапустить от администратора».",
            );
        }
        // Переключение между двумя играми не загружает тот же набор заново.
        let (recognizer, spoken) = self
            .session
            .take()
            .map_or_else(Default::default, |s| (s.recognizer, s.spoken));
        self.session = Some(Session {
            game: g,
            recognizer,
            spoken,
            mics: Vec::new(),
            state_written: Instant::now(),
        });
        self.write_state();
    }

    /// Включает клавишу на время игры.
    fn arm(&mut self) {
        if self.cancelled.load(Ordering::Acquire) {
            return;
        }
        let Some(s) = &self.session else { return };
        let keys = self.config().hotkeys();
        if platform::set_hotkeys(&keys, s.game.pid) {
            self.told_keys.clear();
        } else if self.told_keys != keys {
            self.told_keys = keys;
            log("часть клавиш не распознана или повторяется");
            self.signal(Signal::Hotkeys);
            platform::notify("Часть клавиш не распознана или повторяется. Проверьте /kiv.");
        }
    }

    /// Забирает настройки, изменённые в игре, и следит за подключением микрофонов.
    fn sync(&mut self) {
        let Some(dir) = self.session.as_ref().map(|s| s.game.dir.clone()) else {
            return;
        };
        let mut cfg = self.config();
        let previous_stamp = cfg.stamp;
        if game::read_settings(&dir, &mut cfg) {
            let mut current = self.cfg.lock().unwrap();
            if current.stamp == previous_stamp && cfg.stamp > current.stamp {
                if let Err(e) = cfg.save() {
                    log(&format!("настройки не сохранены: {e}"));
                } else {
                    *current = cfg;
                    drop(current);
                    log("настройки изменены в игре");
                    self.write_state();
                }
            }
        }
        let s = self.session.as_ref().unwrap();
        if s.state_written.elapsed() > HEARTBEAT
            || platform::microphones().is_ok_and(|m| m != s.mics)
        {
            self.write_state();
        }
    }

    fn store(&self, cfg: &Config) {
        *self.cfg.lock().unwrap() = cfg.clone();
        if let Err(e) = cfg.save() {
            log(&format!("настройки не сохранены: {e}"));
        }
    }

    /// Применяет действующие настройки: клавиша и State.lua.
    fn write_state(&mut self) {
        let cfg = self.config();
        self.arm();
        let Some(s) = &mut self.session else { return };
        s.mics = platform::microphones().unwrap_or_default();
        s.state_written = Instant::now();
        if let Err(e) = game::write_state(&s.game.dir, &cfg, &s.mics) {
            log(&format!("State.lua не записан: {e}"));
        }
    }

    fn load_model(&mut self) {
        let managed = self.managed();
        let Some(s) = &mut self.session else {
            self.loader.idle();
            return;
        };
        let lang = self.cfg.lock().unwrap().lang.clone();
        let set = models::set_for(&lang);
        // У неизвестного языка набора нет: загрузка сразу вернёт причину.
        let key = set.as_ref().map_or_else(|_| lang.clone(), |set| set.key());
        let loaded = s.recognizer.as_ref().is_some_and(|r| r.is_set(&key));
        let download = !managed;
        let wanted = lang.clone();
        let event = self.loader.poll(&key, loaded, move |cancel| {
            std::thread::spawn(move || {
                let started = Instant::now();
                let ensure = |deep| models::ensure(&wanted, deep, &cancel, &|_, _| {});
                if download {
                    ensure(false)?;
                }
                let model = Recognizer::load(&wanted).or_else(|e| {
                    if !download {
                        return Err(e);
                    }
                    // Размер верный, но набор не открылся: сверяем суммы и качаем заново.
                    log(&format!("набор не открылся: {e}"));
                    ensure(true)?;
                    Recognizer::load(&wanted)
                })?;
                log(&format!(
                    "модель загружена за {} мс",
                    started.elapsed().as_millis()
                ));
                Ok(model)
            })
        });
        let mut signal = None;
        match event {
            Event::Ready(r) => {
                s.recognizer = Some(Arc::new(r));
                signal = Some(Signal::ModelReady(lang.clone()));
            }
            Event::Failed(e) => {
                log(&e);
                platform::notify(&e);
                signal = Some(match &set {
                    Ok(set) if models::ready_dir(set, false).is_some() => {
                        Signal::ModelBroken(lang.clone())
                    }
                    _ => Signal::ModelMissing(lang.clone()),
                });
            }
            Event::Started => {
                if let Ok(set) = set
                    && download
                    && models::ready_dir(set, false).is_none()
                {
                    let size = set.download_size().div_ceil(1_000_000);
                    platform::notify(&format!("Скачиваю модель для выбранного языка, {size} МБ"));
                }
            }
            Event::Nothing => {}
        }
        if s.recognizer.as_ref().is_some_and(|r| r.speaks(&lang)) {
            s.spoken = lang;
            self.told.clear();
        }
        if let Some(signal) = signal {
            self.signal(signal);
        }
    }

    /// Чем распознавать сейчас: выбранный язык или, пока его набора нет, прежний.
    fn voice(&self, lang: &str) -> Option<(Arc<Recognizer>, String)> {
        let s = self.session.as_ref()?;
        let model = s.recognizer.clone()?;
        let lang = if model.speaks(lang) { lang } else { &s.spoken };
        Some((model, lang.into()))
    }

    /// Почему выбранный язык не работает.
    fn model_problem(&self) -> String {
        match self.loader.reason() {
            Some(reason) => reason.into(),
            None => "Модель для выбранного языка ещё загружается".into(),
        }
    }

    // ------------------------------------------------------------ голос

    fn press(&mut self, route: String) {
        if !self
            .session
            .as_ref()
            .is_some_and(|s| platform::game_has_focus(s.game.pid))
            || self.recording.is_some()
        {
            return;
        }
        let cfg = self.config();
        match Recorder::start(&cfg.mic) {
            Ok(r) => {
                self.route = route;
                let cfg = self.config();
                if let Some(s) = self.session.as_ref() {
                    if let Some((model, lang)) = self.voice(&cfg.lang) {
                        self.live = Some(Live::start(
                            model,
                            r.samples(),
                            lang,
                            cfg.words,
                            s.game.pid,
                            cfg.overlay,
                        ));
                    }
                }
                self.recording = Some((r, Instant::now()));
                self.signal(Signal::Recording(true));
                self.tone(Tone::Start);
            }
            Err(e) => self.fail(Reason::Mic, &e),
        }
    }

    fn cancel_recording(&mut self) {
        if let Some((recorder, _)) = self.recording.take() {
            let _ = recorder.finish();
            self.live = None;
            self.signal(Signal::Recording(false));
            self.tone(Tone::Stop);
            log("запись отменена при потере фокуса игры");
        }
    }

    fn release(&mut self) {
        let Some((recorder, started)) = self.recording.take() else {
            return;
        };
        let held = started.elapsed();
        std::thread::sleep(TAIL);
        if self.cancelled.load(Ordering::Acquire) {
            let _ = recorder.finish();
            self.live = None;
            return;
        }
        let pcm = recorder.finish();
        let live = self.live.take();
        self.signal(Signal::Recording(false));
        self.tone(Tone::Stop);
        if held < MIN_SPEECH {
            return;
        }
        match self.recognize(pcm, live) {
            Ok(text) if text.is_empty() => self.tone(Tone::Error),
            Ok(_) if self.cancelled.load(Ordering::Acquire) => {}
            Ok(text) => {
                let cfg = self.config();
                let fallback = self.voice(&cfg.lang).is_some_and(|(_, l)| l != cfg.lang);
                if fallback {
                    self.tell_fallback();
                }
                // Речь на новом языке прежний набор исказит: в чат сама она не уходит.
                let auto = cfg.auto_send && !fallback;
                let kind = if self.route != "CURRENT" && auto {
                    Kind::RouteSend
                } else if self.route != "CURRENT" {
                    Kind::RouteInsert
                } else if auto {
                    Kind::Send
                } else {
                    Kind::Insert
                };
                let text = if self.route == "CURRENT" {
                    text
                } else {
                    format!("{}\n{}", self.route, text)
                };
                if let Err(e) = self.deliver(kind, &text) {
                    log(&e);
                    self.signal(Signal::Delivery);
                    self.tone(Tone::Error);
                    platform::notify(&e);
                }
            }
            Err((reason, e)) => self.fail(reason, &e),
        }
    }

    /// Один раз на причину говорит в игре, что распознаётся прежний язык.
    fn tell_fallback(&mut self) {
        let problem = self.model_problem();
        if self.told == problem {
            return;
        }
        let text = format!("{problem}. Пока распознаётся прежний язык, текст не отправляется сам");
        if let Err(e) = self.send_frame(&notice(Reason::Fallback, &text)) {
            log(&e);
            return;
        }
        // Аддон принимает следующий кадр только после этого.
        std::thread::sleep(Duration::from_millis(300));
        self.told = problem;
    }

    fn recognize(
        &self,
        pcm: Res<Vec<f32>>,
        live: Option<Live>,
    ) -> Result<String, (Reason, String)> {
        let pcm = pcm.map_err(|e| (Reason::Mic, e))?;
        // Сквозной тест подставляет запись из файла вместо живого микрофона.
        #[cfg(debug_assertions)]
        let test_pcm = std::env::var_os("KWV_TEST_PCM").and_then(|f| std::fs::read(f).ok());
        #[cfg(debug_assertions)]
        let use_live = test_pcm.is_none();
        #[cfg(not(debug_assertions))]
        let use_live = true;
        #[cfg(debug_assertions)]
        let pcm = match test_pcm {
            Some(b) => b
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
            None => pcm,
        };
        if pcm.iter().all(|x| x.abs() < 1e-4) {
            return Err((
                Reason::Silent,
                "Микрофон молчит. Выберите другой: /kiv".into(),
            ));
        }
        let started = Instant::now();
        let cfg = self.config();
        let (recognizer, lang) = self.voice(&cfg.lang).ok_or_else(|| {
            let reason = match self.loader.reason() {
                Some(_) => Reason::Model,
                None => Reason::Loading,
            };
            (reason, self.model_problem())
        })?;
        let text = if let Some(live) = live.filter(|_| use_live) {
            clean(&live.finish().map_err(|e| (Reason::Speech, e))?)
        } else {
            let words = Words::for_lang(&cfg.words, &lang);
            let heard = recognizer.transcribe(&pcm, &lang, &words);
            clean(&heard.map_err(|e| (Reason::Speech, e))?)
        };
        let text = models::chat_text(&text);
        // Сам текст в журнал не пишем: это личные разговоры.
        log(&format!(
            "речь {:.1} с, распознана за {} мс, букв: {}",
            pcm.len() as f32 / RATE as f32,
            started.elapsed().as_millis(),
            text.chars().count()
        ));
        Ok(text)
    }

    fn deliver(&self, kind: Kind, text: &str) -> Res<()> {
        self.send_frame(&frame(kind, text))
    }

    fn send_frame(&self, frame: &str) -> Res<()> {
        let s = self.session.as_ref().ok_or("Игра закрыта")?;
        platform::type_to_game_until(s.game.pid, frame, &self.cancelled)
    }

    /// Ошибку показывает аддон прямо в игре: уведомления поверх полного экрана не видны.
    fn fail(&self, reason: Reason, e: &str) {
        log(e);
        match reason {
            Reason::Mic => self.signal(Signal::Microphone),
            Reason::Silent => self.signal(Signal::Silent),
            Reason::Speech => self.signal(Signal::Speech),
            _ => {}
        }
        self.tone(Tone::Error);
        if self.send_frame(&notice(reason, e)).is_err() {
            platform::notify(e);
        }
    }

    fn tone(&self, tone: Tone) {
        if self.config().sounds {
            platform::play(tone);
        }
    }
}

fn same_directory(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => {
            a == b
                || a.to_string_lossy()
                    .eq_ignore_ascii_case(&b.to_string_lossy())
        }
        _ => false,
    }
}

/// Меняет настройки из меню значка.
pub fn change(cfg: &Shared, commands: &Sender<Command>, edit: impl FnOnce(&mut Config)) {
    let mut c = cfg.lock().unwrap();
    edit(&mut c);
    c.stamp = now().max(c.stamp + 1);
    if let Err(e) = c.save() {
        log(&format!("настройки не сохранены: {e}"));
    }
    drop(c);
    let _ = commands.send(Command::SettingsChanged);
}

/// Ставит аддон во все папки; возвращает те, где не вышло.
pub fn install_everywhere(cfg: &mut Config, dirs: &[PathBuf]) -> Vec<String> {
    let mut errors = Vec::new();
    for dir in dirs {
        match game::install_addon(dir) {
            Ok(()) => {
                cfg.add_game(dir);
                seed_state(cfg, dir);
            }
            Err(e) => errors.push(e),
        }
    }
    errors
}

fn seed_state(cfg: &Config, dir: &Path) {
    let _ = game::write_state(dir, cfg, &platform::microphones().unwrap_or_default());
}
