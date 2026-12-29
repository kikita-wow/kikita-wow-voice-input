//! Kikita WoW Voice Input: голосовой ввод в чат World of Warcraft 3.3.5a.
//!
//! Один exe. Запущенный пользователем ставит себя, аддон и модель; установленный
//! (с ключом --agent) ждёт игру в фоне. Всё, что зависит от системы, лежит в platform.
#![windows_subsystem = "windows"]

mod app;
mod config;
mod game;
mod install_tx;
mod net;
mod platform;
mod protocol;
mod speech;

use std::io::Write;
use std::path::Path;

pub type Res<T> = Result<T, String>;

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

fn main() {
    std::panic::set_hook(Box::new(|p| log(&format!("сбой: {p}"))));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match args[..] {
        ["--agent"] => platform::run_agent(),
        ["--update"] => platform::run_update(),
        ["--uninstall"] => platform::run_uninstall(),
        ["--install-addon", dir] => platform::grant_and_install_addon(Path::new(dir)),
        ["--managed-install", dir] => platform::install_managed(Path::new(dir)),
        #[cfg(debug_assertions)]
        ["--dev", ref rest @ ..] => dev(rest),
        _ => platform::run_installer(),
    };
    std::process::exit(code);
}

/// Проверка частей по отдельности, только в отладочной сборке. Ответ идёт в журнал.
#[cfg(debug_assertions)]
fn dev(args: &[&str]) -> i32 {
    platform::init_thread();
    let result = match args {
        ["install", dir, flags] => platform::install_to(Path::new(dir), flags),
        ["mics"] => platform::microphones().map(|m| format!("{m:#?}")),
        ["find", rest @ ..] => {
            let known: Vec<_> = rest.iter().map(Into::into).collect();
            Ok(format!(
                "{:?}",
                game::find_clients(&known, std::time::Duration::from_secs(60))
            ))
        }
        ["hints"] => Ok(format!("{:#?}", platform::game_hints())),
        ["model"] => speech::download_model(&|_, _| {}).map(|_| "ok".into()),
        ["record", secs] => platform::Recorder::start("").and_then(|r| {
            std::thread::sleep(std::time::Duration::from_secs_f32(
                secs.parse().unwrap_or(1.0),
            ));
            let pcm = r.finish()?;
            let peak = pcm.iter().fold(0f32, |a, x| a.max(x.abs()));
            Ok(format!("отсчётов {}, пик {peak}", pcm.len()))
        }),
        // 16 кГц, моно, f32 без заголовка
        ["transcribe", file, lang, words] => std::fs::read(file)
            .map_err(|e| e.to_string())
            .and_then(|b| {
                let pcm: Vec<f32> = b
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                speech::Recognizer::load()?.transcribe(&pcm, lang, &speech::Words::parse(words))
            }),
        // Все записи папки по очереди: без подсказок и с ними.
        ["eval", dir, words] => speech::Recognizer::load().and_then(|r| {
            let mut files: Vec<_> = std::fs::read_dir(dir)
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|e| e.path())
                .collect();
            files.retain(|p| p.extension().is_some_and(|e| e == "f32"));
            files.sort();
            let mut out = String::new();
            let mut took = [0; 2];
            for f in files {
                let b = std::fs::read(&f).map_err(|e| e.to_string())?;
                let pcm: Vec<f32> = b
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                out += &f.file_stem().unwrap_or_default().to_string_lossy();
                for (i, w) in [
                    speech::Words::default(),
                    speech::Words::for_lang(words, "ru"),
                ]
                .iter()
                .enumerate()
                {
                    let t = std::time::Instant::now();
                    out += &format!("\t{}", r.transcribe(&pcm, "ru", w)?);
                    took[i] += t.elapsed().as_millis();
                }
                out += "\n";
            }
            std::fs::write(std::path::Path::new(dir).join("result.tsv"), out)
                .map_err(|e| e.to_string())?;
            Ok(format!("мс без подсказок и с ними: {took:?}"))
        }),
        ["type", pid, text] => platform::type_to_game(
            pid.parse().unwrap_or(0),
            &protocol::frame(protocol::Kind::Send, &protocol::clean(text)),
        )
        .map(|_| "ok".into()),
        _ => Err("неизвестная команда".into()),
    };
    log(&format!("dev {args:?}: {result:?}"));
    result.is_err() as i32
}
