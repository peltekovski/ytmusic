//! Remembers which videos were downloaded, by video ID.

use crate::files::write_atomic;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
}

pub struct History {
    file: PathBuf,
    entries: Mutex<BTreeMap<String, Entry>>,
}

impl History {
    /// An unreadable history is an error, not an empty one: starting empty would
    /// silently download everything again.
    pub fn open(file: PathBuf) -> Result<History, String> {
        let entries = match std::fs::read(&file) {
            Ok(data) => serde_json::from_slice(&data).map_err(|e| {
                format!("The download history {} could not be read: {e}. Rename or delete that file to start a new history.", file.display())
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(format!("Could not open the download history {}: {e}", file.display())),
        };
        Ok(History { file, entries: Mutex::new(entries) })
    }

    pub fn get(&self, id: &str) -> Option<Entry> {
        self.entries.lock().unwrap().get(id).cloned()
    }

    /// Whether this file was saved by the app, for files that carry no note of it.
    pub fn has_path(&self, file: &std::path::Path) -> bool {
        // Windows ignores case, and settings may hold either kind of slash.
        let same = |p: &std::path::Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
        let file = same(file);
        self.entries.lock().unwrap().values().any(|e| same(&e.path) == file)
    }

    pub fn add(&self, id: &str, path: PathBuf) -> Result<(), String> {
        let mut e = self.entries.lock().unwrap();
        e.insert(id.to_string(), Entry { path });
        let data = serde_json::to_vec_pretty(&*e).map_err(|e| e.to_string())?;
        write_atomic(&self.file, &data).map_err(|e| format!("Could not save the download history {}: {e}", self.file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_reopening_and_refuses_damage() {
        let d = crate::files::test_dir("history");
        let f = d.join("history.json");
        let h = History::open(f.clone()).unwrap();
        assert!(h.get("abc").is_none());
        h.add("abc", "D:/Музика/a.mp3".into()).unwrap();
        assert_eq!(History::open(f.clone()).unwrap().get("abc").unwrap().path, PathBuf::from("D:/Музика/a.mp3"));
        assert!(h.has_path("d:\\музика\\A.mp3".as_ref()) && !h.has_path("D:/a.mp3".as_ref()));
        std::fs::write(&f, "{broken").unwrap();
        assert!(History::open(f).err().unwrap().contains("history.json"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
