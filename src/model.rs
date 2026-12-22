//! Paths, launcher config, and helpers for editing Mocktail's files.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_yaml::Value as Yaml;

// ---------------------------------------------------------------- paths

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var(var) {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

pub fn mocktail_config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("mocktail")
}

pub fn launcher_config_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
        .join("mocktail-launcher")
        .join("launcher.json")
}

fn launcher_data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("mocktail-launcher")
}

pub fn plugins_dir() -> PathBuf {
    launcher_data_dir().join("plugins")
}

/// Private, writable folder for one plugin (mounted at /data in its sandbox).
pub fn plugin_data_dir(id: &str) -> PathBuf {
    launcher_data_dir().join("plugin-data").join(id)
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("mocktail-launcher")
}

// ---------------------------------------------------------------- launcher config

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct LauncherCfg {
    /// Command that starts Mocktail (split on spaces; no shell quoting).
    pub command: String,
    /// Optional wrapper placed in front, e.g. `gamemoderun`.
    pub wrapper: String,
    /// Extra environment variables, one KEY=VALUE per line.
    pub env: String,
    /// Plugin ids the user switched on. Everything else stays off.
    pub enabled_plugins: Vec<String>,
    /// Permissions the user granted, per plugin id. Default is none.
    pub grants: BTreeMap<String, Vec<String>>,
}

impl Default for LauncherCfg {
    fn default() -> Self {
        Self {
            command: "mocktail".into(),
            wrapper: String::new(),
            env: String::new(),
            enabled_plugins: Vec::new(),
            grants: BTreeMap::new(),
        }
    }
}

impl LauncherCfg {
    pub fn load() -> Self {
        fs::read_to_string(launcher_config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = launcher_config_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------- file helpers

#[derive(Clone, Copy)]
pub enum Kind {
    Yaml,
    JsonObject,
}

pub fn validate(kind: Kind, text: &str) -> Result<(), String> {
    match kind {
        Kind::Yaml => serde_yaml::from_str::<Yaml>(text)
            .map(|_| ())
            .map_err(|e| format!("YAML error: {e}")),
        Kind::JsonObject => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(v) if v.is_object() => Ok(()),
            Ok(_) => Err("fflags.json must be a JSON object".into()),
            Err(e) => Err(format!("JSON error: {e}")),
        },
    }
}

/// Writes `text` to `path`. Keeps `<file>.bak` (the version before this save)
/// and `<file>.original` (the very first version this launcher ever replaced,
/// so comments from a hand-written file are never lost for good).
pub fn write_with_backup(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if path.exists() {
        let suffixed = |ext: &str| {
            let mut s = path.as_os_str().to_owned();
            s.push(ext);
            PathBuf::from(s)
        };
        let original = suffixed(".original");
        if !original.exists() {
            fs::copy(path, original).map_err(|e| format!("backup failed: {e}"))?;
        }
        fs::copy(path, suffixed(".bak")).map_err(|e| format!("backup failed: {e}"))?;
    }
    fs::write(path, text).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- YAML tree helpers

pub struct Leaf {
    pub path: Vec<String>,
    pub value: Yaml,
}

pub fn collect_leaves(prefix: &mut Vec<String>, v: &Yaml, out: &mut Vec<Leaf>) {
    match v {
        Yaml::Mapping(m) => {
            for (k, val) in m {
                if let Some(key) = k.as_str() {
                    prefix.push(key.to_string());
                    collect_leaves(prefix, val, out);
                    prefix.pop();
                }
            }
        }
        other => out.push(Leaf {
            path: prefix.clone(),
            value: other.clone(),
        }),
    }
}

/// Replaces an EXISTING value. Never adds keys, so a typo or a setting your
/// Mocktail version doesn't have can't be introduced from the UI.
pub fn set_path(root: &mut Yaml, keys: &[String], new: Yaml) -> bool {
    let mut cur = root;
    for (i, k) in keys.iter().enumerate() {
        let Some(map) = cur.as_mapping_mut() else {
            return false;
        };
        let Some(next) = map.get_mut(&Yaml::String(k.clone())) else {
            return false;
        };
        if i + 1 == keys.len() {
            *next = new;
            return true;
        }
        cur = next;
    }
    false
}

pub fn pretty(seg: &str) -> String {
    let s = seg.replace('_', " ");
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => s,
    }
}

// ---------------------------------------------------------------- known settings

pub enum Hint {
    /// A fixed list of values, shown as a dropdown.
    Choice(&'static [&'static str]),
    /// Free text where a plain number is also valid (written as a number).
    TextOrNumber,
}

pub struct Meta {
    pub key: &'static str,
    pub desc: &'static str,
    pub hint: Option<Hint>,
}

/// Descriptions and allowed values for settings documented by Mocktail and
/// Nightcap. These only decorate keys that already exist in your config.yaml.
pub const META: &[Meta] = &[
    Meta {
        key: "graphics.backend",
        desc: "Renderer. Use opengl if Vulkan doesn't work on your GPU.",
        hint: Some(Hint::Choice(&["direct-vulkan", "opengl", "system", "angle-vulkan"])),
    },
    Meta {
        key: "graphics.vsync",
        desc: "Off gives the lowest input lag but can tear. Auto follows the frame rate limit.",
        hint: Some(Hint::Choice(&["auto", "on", "off"])),
    },
    Meta {
        key: "graphics.frame_rate_limit",
        desc: "“display”, “unlimited”, or a number of frames per second.",
        hint: Some(Hint::TextOrNumber),
    },
    Meta {
        key: "graphics.quality",
        desc: "A level (1 to 6) to override Roblox's own, or “auto” to leave it to the client.",
        hint: Some(Hint::TextOrNumber),
    },
    Meta {
        key: "performance.multithreaded_rendering",
        desc: "Size Roblox's worker queues from every physical CPU core.",
        hint: None,
    },
    Meta {
        key: "runtime.headless",
        desc: "Start without a visible window.",
        hint: None,
    },
];

pub fn meta_for(key: &str) -> Option<&'static Meta> {
    META.iter().find(|m| m.key == key)
}

// ---------------------------------------------------------------- FFlags

/// Keeps the original JSON type when the user edits a value.
pub fn coerce_json(old: &serde_json::Value, text: &str) -> serde_json::Value {
    use serde_json::Value as J;
    match old {
        J::Bool(_) => match text.trim().to_lowercase().as_str() {
            "true" => J::Bool(true),
            "false" => J::Bool(false),
            _ => J::String(text.to_string()),
        },
        J::Number(_) => text
            .trim()
            .parse::<i64>()
            .map(|n| J::Number(n.into()))
            .or_else(|_| {
                text.trim()
                    .parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64)
                    .map(J::Number)
                    .ok_or(())
            })
            .unwrap_or_else(|_| J::String(text.to_string())),
        _ => J::String(text.to_string()),
    }
}

pub fn json_display(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
