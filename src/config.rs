//! Remembers the chosen install directory between runs.
use std::{fs, path::PathBuf};

fn path() -> Option<PathBuf> {
    let home = || std::env::var("HOME").ok().map(PathBuf::from);
    let base = if cfg!(target_os = "windows") {
        std::env::var("APPDATA").ok().map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        std::env::var("XDG_CONFIG_HOME").ok().map(PathBuf::from).or_else(|| home().map(|h| h.join(".config")))
    };
    base.map(|b| b.join("local-development").join("config.json"))
}

fn read_json() -> serde_json::Map<String, serde_json::Value> {
    path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn set(key: &str, value: serde_json::Value) -> std::io::Result<()> {
    let p = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    fs::create_dir_all(p.parent().unwrap())?;
    let mut m = read_json();
    m.insert(key.into(), value);
    fs::write(p, serde_json::Value::Object(m).to_string())
}

pub fn load_dir() -> Option<PathBuf> {
    read_json().get("dir")?.as_str().map(PathBuf::from)
}

pub fn save_dir(dir: &std::path::Path) -> std::io::Result<()> {
    set("dir", serde_json::json!(dir))
}

/// Was everything in order the last time the app started? Then it opens straight on Domains (and checks right after).
pub fn load_ready() -> bool {
    read_json().get("ready").and_then(|v| v.as_bool()).unwrap_or(false)
}

pub fn save_ready(ready: bool) {
    let _ = set("ready", serde_json::json!(ready));
}

/// "dark" or "light" when the user picked one with the header toggle; None follows the system.
pub fn load_theme() -> Option<String> {
    read_json().get("theme")?.as_str().map(String::from)
}

pub fn save_theme(theme: &str) -> std::io::Result<()> {
    set("theme", serde_json::json!(theme))
}
