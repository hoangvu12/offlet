use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub path: PathBuf,
    pub opened: u64,
}

fn store() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Offlet").join("recent.txt"))
}

pub fn load() -> Vec<Recent> {
    let Some(text) = store().and_then(|p| std::fs::read_to_string(p).ok()) else { return Vec::new() };
    text.lines()
        .filter_map(|line| {
            let (opened, path) = line.split_once('\t')?;
            let path = PathBuf::from(path);
            path.exists().then(|| Recent { path, opened: opened.parse().unwrap_or(0) })
        })
        .take(LIMIT)
        .collect()
}

pub fn remember(path: &Path) -> Vec<Recent> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut list = load();
    list.retain(|r| r.path != path);
    list.insert(0, Recent { path, opened: now });
    list.truncate(LIMIT);
    if let Some(file) = store() {
        let text: String = list.iter().map(|r| format!("{}\t{}\n", r.opened, r.path.display())).collect();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, text);
    }
    list
}
