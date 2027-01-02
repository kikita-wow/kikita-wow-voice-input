//! Управляемый жизненный цикл Voice внутри общей программы.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::platform::runtime_pump as windows_pump;
use crate::{Res, app, config::Config, game, platform, speech};

/// Владеет рабочим потоком и потоком перехватчиков. Остановка может ждать
/// завершения текущего распознавания, поэтому вызывается вне потока интерфейса.
pub struct Runtime {
    config: app::Shared,
    commands: Sender<app::Command>,
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    pump: Option<JoinHandle<()>>,
    window: isize,
    thread_id: u32,
    notifications: Receiver<String>,
}

impl Runtime {
    pub fn start(game_dir: PathBuf) -> Res<Self> {
        if !game::is_installed(&game_dir) {
            return Err("Установите актуальный аддон Voice в выбранную игру".into());
        }
        let mut config = Config::load_checked()?;
        if config.stamp == 0 && !crate::config::home().join("config.json").exists() {
            // Установка модели и запуск должны видеть один и тот же язык.
            config.guess_lang(std::slice::from_ref(&game_dir));
            config.save()?;
        }
        if !speech::model_verified() {
            return Err("Установите или восстановите модель Voice в разделе модулей".into());
        }
        Self::launch(config, Some(game_dir), None)
    }

    /// Запуск из программы-хоста: игру ищет он, клавиша ставится только на время игры.
    /// Наличие модели хост проверяет сам; `games` нужны для языка по умолчанию.
    pub fn start_hosted(games: &[PathBuf], host: app::Host) -> Res<Self> {
        let mut config = Config::load_checked()?;
        if config.stamp == 0 && !crate::config::home().join("config.json").exists() {
            config.guess_lang(games);
            config.save()?;
        }
        Self::launch(config, None, Some(host))
    }

    /// Набор скачан: повторить загрузку сразу.
    pub fn models_changed(&self) {
        let _ = self.commands.send(app::Command::ModelsChanged);
    }

    fn launch(config: Config, scope: Option<PathBuf>, host: Option<app::Host>) -> Res<Self> {
        let config = Arc::new(Mutex::new(config));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (commands, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let handler = app::handler(commands.clone());
        let pump = std::thread::spawn(move || windows_pump::run(ready_tx, handler, false));
        let (window, thread_id) = match ready_rx.recv() {
            Ok(Ok(window)) => window,
            Ok(Err(e)) => {
                let _ = pump.join();
                return Err(e);
            }
            Err(e) => {
                let _ = pump.join();
                return Err(e.to_string());
            }
        };
        let (notify_tx, notifications) = mpsc::sync_channel(32);
        platform::managed_notifications(Some(notify_tx));
        let worker = app::spawn_controlled(config.clone(), rx, scope, cancelled.clone(), host);
        Ok(Self {
            config,
            commands,
            cancelled,
            worker: Some(worker),
            pump: Some(pump),
            window,
            thread_id,
            notifications,
        })
    }

    pub fn settings(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    pub fn update_settings(&self, settings: Config) -> Res<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("Voice остановлен".into());
        }
        let mut current = self.config.lock().unwrap();
        let next = checked_settings(&current, settings, crate::config::now())?;
        next.save()?;
        *current = next;
        drop(current);
        let _ = self.commands.send(app::Command::SettingsChanged);
        Ok(())
    }

    pub fn try_notification(&self) -> Option<String> {
        self.notifications.try_recv().ok()
    }

    pub fn is_running(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
            && self.worker.as_ref().is_some_and(|w| !w.is_finished())
            && self.pump.as_ref().is_some_and(|p| !p.is_finished())
    }

    /// Сразу запрещает новый ввод, даже если рабочий поток занят распознаванием.
    pub fn request_stop(&self) {
        if self.cancelled.swap(true, Ordering::AcqRel) {
            return;
        }
        windows_pump::quiesce(self.window, self.thread_id);
        let _ = self.commands.send(app::Command::Stop);
    }

    pub fn stop(mut self) -> Res<()> {
        self.finish()
    }

    fn finish(&mut self) -> Res<()> {
        self.request_stop();
        let worker_ok = self.worker.take().is_none_or(|t| t.join().is_ok());
        platform::managed_notifications(None);
        if self.pump.is_some() {
            windows_pump::close(self.window, self.thread_id);
        }
        let pump_ok = self.pump.take().is_none_or(|t| t.join().is_ok());
        if worker_ok && pump_ok {
            Ok(())
        } else {
            Err("Поток Voice завершился с ошибкой".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_settings_are_rejected() {
        let current = Config {
            stamp: 10,
            ..Default::default()
        };
        let stale = Config {
            stamp: 9,
            ..current.clone()
        };
        assert!(checked_settings(&current, stale, 10).is_err());
        let next = checked_settings(&current, current.clone(), 10).unwrap();
        assert_eq!(next.stamp, 11);
    }

    #[test]
    fn input_pump_can_restart_without_hooks_or_audio() {
        for _ in 0..3 {
            let (tx, rx) = mpsc::sync_channel(1);
            let thread = std::thread::spawn(move || windows_pump::run(tx, |_| {}, true));
            let (window, id) = rx.recv().unwrap().unwrap();
            windows_pump::quiesce(window, id);
            windows_pump::close(window, id);
            thread.join().unwrap();
        }
    }
}

fn checked_settings(current: &Config, mut candidate: Config, now: i64) -> Res<Config> {
    if candidate.stamp != current.stamp {
        return Err("Настройки Voice изменились. Откройте их заново.".into());
    }
    candidate.stamp = now.max(current.stamp.saturating_add(1));
    Ok(candidate)
}

/// Держит ли Voice уже кто-то: отдельная программа или другой хост.
/// Вызывать, только пока свой Runtime не запущен.
pub fn another_instance_running() -> bool {
    windows_pump::with_exclusive(|| Ok(())).is_err()
}

/// Сохранение без запущенного Runtime. Самостоятельный Voice не должен писать одновременно.
pub fn save_stopped_settings(settings: Config) -> Res<()> {
    windows_pump::with_exclusive(|| {
        let current = Config::load_checked()?;
        checked_settings(&current, settings, crate::config::now())?.save()
    })
}

impl Drop for Runtime {
    fn drop(&mut self) {
        if self.worker.is_some() || self.pump.is_some() {
            let _ = self.finish();
        }
    }
}
