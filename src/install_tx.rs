//! Restore only the files owned by a managed Voice install; never touch WTF.
use crate::Res;
use std::{fs, io, path::PathBuf};

pub struct Snapshot(Vec<(PathBuf, Option<Vec<u8>>)>);
impl Snapshot {
    pub fn capture(paths: impl IntoIterator<Item = PathBuf>) -> Res<Self> {
        let mut files = Vec::new();
        let mut total = 0;
        for path in paths {
            let data = match fs::read(&path) {
                Ok(data) => {
                    total += data.len();
                    if total > 32 * 1024 * 1024 {
                        return Err("Слишком большой объём файлов для отката установки".into());
                    }
                    Some(data)
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(format!("Не удалось сохранить {}: {e}", path.display())),
            };
            files.push((path, data));
        }
        Ok(Self(files))
    }
    pub fn restore(&self) -> Res<()> {
        let mut errors = Vec::new();
        for (path, data) in &self.0 {
            let result = if let Some(data) = data {
                fs::write(path, data)
            } else {
                match fs::remove_file(path) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    result => result,
                }
            };
            if let Err(e) = result {
                errors.push(format!("{}: {e}", path.display()));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_old_files_remove_only_new_owned_files() {
        let root = std::env::temp_dir().join(format!("kikita-voice-tx-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let old = root.join("config.json");
        let new = root.join("Core.lua");
        let unrelated = root.join("WTF-keep");
        fs::write(&old, b"previous").unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        let snapshot = Snapshot::capture([old.clone(), new.clone()]).unwrap();
        fs::write(&old, b"changed").unwrap();
        fs::write(&new, b"new").unwrap();
        snapshot.restore().unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"previous");
        assert!(!new.exists());
        assert_eq!(fs::read(&unrelated).unwrap(), b"keep");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn fail_before_mutation_when_backup_cannot_be_read() {
        let path =
            std::env::temp_dir().join(format!("kikita-voice-unreadable-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        assert!(Snapshot::capture([path.clone()]).is_err());
        fs::remove_dir(path).unwrap();
    }
}
