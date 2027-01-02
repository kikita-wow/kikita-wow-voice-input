//! Загрузка набора в стороне: прежний работает, пока не готов новый.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::Res;

const RETRY: Duration = Duration::from_secs(60);

struct Task<T> {
    thread: JoinHandle<Res<T>>,
    cancel: Arc<AtomicBool>,
}

pub struct Loader<T> {
    task: Option<Task<T>>,
    /// Набор последней попытки.
    tried: String,
    retry_at: Instant,
    /// Набор появился, пока шла попытка: её неудача уже не повод для паузы.
    again: bool,
    /// Почему нужного набора до сих пор нет.
    reason: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Event<T> {
    Nothing,
    /// Первая попытка, не повтор.
    Started,
    Ready(T),
    /// Новая причина; при повторах та же самая не сообщается.
    Failed(String),
}

impl<T> Default for Loader<T> {
    fn default() -> Self {
        Loader {
            task: None,
            tried: String::new(),
            retry_at: Instant::now(),
            again: false,
            reason: None,
        }
    }
}

impl<T> Loader<T> {
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// `key` — нужный набор, `loaded` — он уже в памяти. `start` запускает поток загрузки.
    pub fn poll(
        &mut self,
        key: &str,
        loaded: bool,
        start: impl FnOnce(Arc<AtomicBool>) -> JoinHandle<Res<T>>,
    ) -> Event<T> {
        if let Some(task) = &self.task {
            if key != self.tried {
                task.cancel.store(true, Ordering::Release);
            }
            if !task.thread.is_finished() {
                return Event::Nothing;
            }
        }
        if let Some(task) = self.task.take() {
            if task.cancel.load(Ordering::Acquire) {
                // Игрок уже выбрал другое: итог не нужен, следующая попытка без паузы.
                self.tried.clear();
            } else {
                let result = task.thread.join();
                match result.unwrap_or_else(|_| Err("Загрузка модели прервана".into()))
                {
                    Ok(ready) => {
                        self.forget();
                        return Event::Ready(ready);
                    }
                    Err(e) => {
                        let pause = if self.again { Duration::ZERO } else { RETRY };
                        self.retry_at = Instant::now() + pause;
                        self.again = false;
                        if self.reason.as_ref() == Some(&e) {
                            return Event::Nothing;
                        }
                        self.reason = Some(e.clone());
                        return Event::Failed(e);
                    }
                }
            }
        }
        if loaded {
            self.forget();
            return Event::Nothing;
        }
        let repeated = key == self.tried;
        if repeated && Instant::now() < self.retry_at {
            return Event::Nothing;
        }
        if !repeated {
            self.reason = None;
            self.tried = key.into();
        }
        self.again = false;
        let cancel = Arc::new(AtomicBool::new(false));
        self.task = Some(Task {
            thread: start(cancel.clone()),
            cancel,
        });
        if repeated {
            Event::Nothing
        } else {
            Event::Started
        }
    }

    fn forget(&mut self) {
        self.tried.clear();
        self.reason = None;
    }

    /// Набор появился на диске: следующая попытка без паузы.
    pub fn retry(&mut self) {
        self.again = self.task.is_some();
        self.retry_at = Instant::now();
    }

    /// Игра закрыта: готовый набор не держит память, загрузка на диск продолжается.
    pub fn idle(&mut self) {
        if self.task.as_ref().is_some_and(|t| t.thread.is_finished()) {
            self.task = None;
            self.tried.clear();
        }
    }
}

impl<T> Drop for Loader<T> {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.cancel.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gives(
        result: Result<&'static str, &'static str>,
    ) -> impl FnOnce(Arc<AtomicBool>) -> JoinHandle<Res<String>> {
        move |_| std::thread::spawn(move || result.map(str::to_string).map_err(str::to_string))
    }

    fn until_cancelled(cancel: Arc<AtomicBool>) -> JoinHandle<Res<String>> {
        std::thread::spawn(move || {
            while !cancel.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            Err("отменено".into())
        })
    }

    fn never(_: Arc<AtomicBool>) -> JoinHandle<Res<String>> {
        panic!("лишняя загрузка")
    }

    fn settle(l: &Loader<String>) {
        while l.task.as_ref().is_some_and(|t| !t.thread.is_finished()) {
            std::thread::yield_now();
        }
    }

    #[test]
    fn failure_is_told_once_and_retried_after_a_pause() {
        let mut l = Loader::default();
        assert_eq!(l.poll("pl", false, gives(Err("нет сети"))), Event::Started);
        settle(&l);
        assert_eq!(l.poll("pl", false, never), Event::Failed("нет сети".into()));
        assert_eq!(l.poll("pl", false, never), Event::Nothing);
        l.retry_at = Instant::now();
        assert_eq!(l.poll("pl", false, gives(Err("нет сети"))), Event::Nothing);
        assert_eq!(l.reason(), Some("нет сети"));
        settle(&l);
        assert_eq!(l.poll("pl", false, never), Event::Nothing);
        // Возврат к прежнему языку и новая попытка не ждут паузы.
        assert_eq!(l.poll("ru", true, never), Event::Nothing);
        assert_eq!(l.reason(), None);
        assert_eq!(l.poll("pl", false, gives(Ok("pl"))), Event::Started);
        settle(&l);
        assert_eq!(l.poll("pl", false, never), Event::Ready("pl".into()));
    }

    #[test]
    fn set_that_appeared_during_a_failing_attempt_is_opened_at_once() {
        let mut l = Loader::default();
        assert_eq!(l.poll("pl", false, gives(Err("нет"))), Event::Started);
        settle(&l);
        l.retry();
        assert_eq!(l.poll("pl", false, never), Event::Failed("нет".into()));
        assert_eq!(l.poll("pl", false, gives(Ok("pl"))), Event::Nothing);
        settle(&l);
        assert_eq!(l.poll("pl", false, never), Event::Ready("pl".into()));
    }

    #[test]
    fn second_switch_cancels_the_first() {
        let mut l = Loader::default();
        assert_eq!(l.poll("pl", false, until_cancelled), Event::Started);
        assert_eq!(l.poll("pl", false, never), Event::Nothing);
        // Вернулись к загруженному: его не вытесняет запоздавший набор.
        l.poll("ru", true, never);
        settle(&l);
        assert_eq!(l.poll("ru", true, never), Event::Nothing);
        // Сразу другой язык: стартует без паузы, отмена не выглядит ошибкой.
        assert_eq!(l.poll("pl", false, until_cancelled), Event::Started);
        l.poll("es", false, gives(Ok("es")));
        settle(&l);
        l.poll("es", false, gives(Ok("es")));
        settle(&l);
        assert_eq!(l.poll("es", false, never), Event::Ready("es".into()));
    }
}
