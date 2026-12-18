//! Settings, kept in ~/.updraft/config.json, the same file the Python version uses. API keys are
//! never stored there: they come from the environment or from ~/.updraft/.env; see `get_key`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

pub fn home() -> PathBuf {
    match std::env::var_os("UPDRAFT_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default()).join(".updraft"),
    }
}

pub fn path() -> PathBuf {
    home().join("config.json")
}

/// Every setting and its value until someone changes it. The names and values are the Python version's.
pub fn defaults() -> Map<String, Value> {
    let talk_key = if cfg!(target_os = "macos") { "right option" } else { "right ctrl" };
    let all = json!({
        "provider": "auto", "base_url": "", "effort": "low", "mode": "drive",
        "talk_key": talk_key, "ask_key": "f9",
        "stt_model": "small", "stt_language": "", "speak_replies": false,
        "confirm_risky": true, "confirm": "risky", "max_steps": 25,
        "live": false, "live_provider": "openai", "live_model": "", "decide_provider": "auto", "decide_model": "",
        "live_voice": false, "live_voice_name": "marin", "live_headphones": false,
        "setup_done": false, "hide_from_capture": false,
        "live_listen": "always", "live_words": "", "live_transcribe": "", "live_silence_ms": 300, "live_for_me": false,
        "consent": [], "transcript": true, "side_panel": true, "panel_seconds": 60, "edge_glow": true,
        "language": "en", "smooth_ui": true, "pointer_dot": false,
    });
    match all {
        Value::Object(map) => map,
        _ => unreachable!(),
    }
}

/// The settings in use. Known names always have a value; names this version does not know are
/// kept as they were found, so saving from here never drops what another version wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub values: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { values: defaults() }
    }
}

impl Settings {
    /// Defaults with these values on top; for tests and callers that build settings in code.
    pub fn with(pairs: Value) -> Settings {
        let mut s = Settings::default();
        if let Value::Object(map) = pairs {
            s.values.extend(map);
        }
        s
    }

    pub fn text(&self, name: &str) -> &str {
        self.values.get(name).and_then(Value::as_str).unwrap_or("")
    }

    pub fn flag(&self, name: &str) -> bool {
        self.values.get(name).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn number(&self, name: &str) -> i64 {
        self.values.get(name).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn list(&self, name: &str) -> Vec<String> {
        match self.values.get(name) {
            Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        }
    }

    pub fn set(&mut self, name: &str, value: Value) {
        self.values.insert(name.to_string(), value);
    }

    /// Sets a setting from text typed on the command line, keeping the kind the setting has.
    pub fn set_from_text(&mut self, name: &str, text: &str) -> Result<(), String> {
        let known = defaults();
        let Some(now) = known.get(name) else {
            return Err(format!("there is no setting called {name}"));
        };
        let value = match now {
            Value::Bool(_) => match text.to_lowercase().as_str() {
                "true" | "yes" | "on" | "1" => Value::Bool(true),
                "false" | "no" | "off" | "0" => Value::Bool(false),
                _ => return Err(format!("{name} is on or off: say true or false")),
            },
            Value::Number(_) => json!(text.parse::<i64>().map_err(|_| format!("{name} is a whole number"))?),
            Value::Array(_) => json!(text.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>()),
            _ => Value::String(text.to_string()),
        };
        self.set(name, value);
        Ok(())
    }
}

pub fn load() -> Settings {
    load_from(&path())
}

pub fn load_from(file: &Path) -> Settings {
    let mut settings = Settings::default();
    if let Ok(text) = std::fs::read_to_string(file) {
        if let Ok(Value::Object(found)) = serde_json::from_str::<Value>(&text) {
            settings.values.extend(found);
        }
    }
    settings
}

pub fn save(settings: &Settings) -> std::io::Result<()> {
    save_to(settings, &path())
}

pub fn save_to(settings: &Settings, file: &Path) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&settings.values)?)?;
    std::fs::rename(&tmp, file)
}

// ---------------------------------------------------------------- API keys

pub const KEY_ENV: [(&str, &str); 6] = [
    ("anthropic", "ANTHROPIC_API_KEY"),
    ("openai", "OPENAI_API_KEY"),
    ("gemini", "GEMINI_API_KEY"),
    ("openrouter", "OPENROUTER_API_KEY"),
    ("compatible", "OPENAI_COMPATIBLE_API_KEY"),
    ("ollama", "OLLAMA_API_KEY"),
];

pub fn key_env(vendor: &str) -> Option<&'static str> {
    KEY_ENV.iter().find(|(v, _)| *v == vendor).map(|(_, env)| *env)
}

/// The API keys in a .env file: NAME=value lines for the names in KEY_ENV, nothing else. They are
/// handed to whoever asks through `get_key`; they are not put into the environment, so programs
/// Updraft starts do not inherit them.
pub fn read_env_file(file: &Path) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let Ok(text) = std::fs::read_to_string(file) else {
        return found;
    };
    for line in text.lines() {
        let mut line = line.trim();
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim_start();
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let (name, mut value) = (name.trim(), value.trim());
        if !KEY_ENV.iter().any(|(_, env)| *env == name) {
            continue;
        }
        let quoted = value.len() >= 2 && (value.starts_with('"') && value.ends_with('"') || value.starts_with('\'') && value.ends_with('\''));
        if quoted {
            value = &value[1..value.len() - 1];
        }
        if !value.is_empty() {
            found.entry(name.to_string()).or_insert_with(|| value.to_string());
        }
    }
    found
}

/// A key from the environment, else from Updraft's `.env`, else from the system's credential store
/// (where the Python version's setup window keeps it).
pub fn get_key(vendor: &str) -> String {
    let Some(env) = key_env(vendor) else {
        return String::new();
    };
    if let Ok(value) = std::env::var(env) {
        if !value.is_empty() {
            return value;
        }
    }
    match read_env_file(&home().join(".env")).remove(env) {
        Some(value) if !value.is_empty() => value,
        _ => stored_key(vendor),
    }
}

/// May the system's credential store be asked? Not when Updraft's folder was set by hand: that is
/// a test or a second setup, and it must not reach into the person's own store.
pub fn uses_system_store() -> bool {
    std::env::var_os("UPDRAFT_HOME").is_none_or(|dir| dir.is_empty())
}

/// The key the Python version kept in the macOS Keychain (service "updraft"). Asked once per
/// vendor in a run: macOS may show its own question the first time.
fn stored_key(vendor: &str) -> String {
    use std::sync::{Mutex, OnceLock};
    static FOUND: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    if !cfg!(target_os = "macos") || !uses_system_store() {
        return String::new();
    }
    let mut found = FOUND.get_or_init(Default::default).lock().unwrap();
    if let Some(key) = found.get(vendor) {
        return key.clone();
    }
    let key = std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "updraft", "-a", vendor, "-w"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default();
    found.insert(vendor.to_string(), key.clone());
    key
}
