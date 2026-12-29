//! Загрузка файлов и проверка новой версии.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::Res;

const LATEST: &str =
    "https://api.github.com/repos/kikita-wow/kikita-wow-voice-input/releases/latest";
const EXE: &str = "KikitaWoWVoice.exe";

pub struct Update {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent("KikitaWoWVoice")
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn download(
    url: &str,
    to: &Path,
    sha256: Option<&str>,
    progress: &dyn Fn(u64, u64),
) -> Res<()> {
    let fail = |e: &dyn std::fmt::Display| format!("Не удалось скачать файл: {e}");
    let mut response = agent().get(url).call().map_err(|e| fail(&e))?;
    let total = response.body().content_length().unwrap_or(0);
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
    }
    let mut file = std::fs::File::create(to).map_err(|e| fail(&e))?;
    let mut reader = response.body_mut().as_reader();
    let (mut hash, mut done, mut buf) = (Sha256::new(), 0, vec![0; 1 << 16]);
    loop {
        let n = reader.read(&mut buf).map_err(|e| fail(&e))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| fail(&e))?;
        hash.update(&buf[..n]);
        done += n as u64;
        progress(done, total);
    }
    match sha256 {
        Some(want) if hex(&hash.finalize()) != want => {
            Err("Скачанный файл повреждён, попробуйте ещё раз".into())
        }
        _ => Ok(()),
    }
}

/// Новая версия, если она вышла и в релизе есть программа с контрольной суммой.
pub fn check_update() -> Res<Option<Update>> {
    let text = agent()
        .get(LATEST)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("Не удалось проверить обновления: {e}"))?;
    let release: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(pick(&release, env!("CARGO_PKG_VERSION")))
}

fn pick(release: &serde_json::Value, current: &str) -> Option<Update> {
    let version = release["tag_name"].as_str()?.trim_start_matches('v');
    if parse(version)? <= parse(current)? {
        return None;
    }
    let asset = release["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == EXE)?;
    Some(Update {
        version: version.to_string(),
        url: asset["browser_download_url"].as_str()?.to_string(),
        sha256: asset["digest"]
            .as_str()?
            .strip_prefix("sha256:")?
            .to_string(),
    })
}

fn parse(v: &str) -> Option<(u32, u32, u32)> {
    let mut n = v.split('.').map(|p| p.parse().ok());
    Some((n.next()??, n.next()??, n.next()??))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_only_when_newer_and_complete() {
        let release = |tag: &str, name: &str| {
            serde_json::json!({"tag_name": tag, "assets": [
                {"name": name, "browser_download_url": "https://x/y", "digest": "sha256:ab"}]})
        };
        assert_eq!(
            pick(&release("v0.10.0", EXE), "0.9.1").unwrap().version,
            "0.10.0"
        );
        assert!(pick(&release("v0.9.1", EXE), "0.9.1").is_none());
        assert!(pick(&release("v0.10.0", "other.zip"), "0.9.1").is_none());
        assert!(pick(&release("nightly", EXE), "0.9.1").is_none());
    }
}
