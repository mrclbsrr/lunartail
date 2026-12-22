//! Cordial-compatible plugin discovery, profile grants, and Deno execution.
//!
//! Discovers plugins from Cordial's plugin directories, reads/writes per-profile
//! `plugin-grants.json`, and runs entry modules under `deno` (preferring `PATH`
//! over Cordial's downloaded Deno binary). Data-only plugins without an `entry`
//! are recognized without spawning a process.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::model::{self, LauncherCfg};

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Relative TypeScript/JavaScript entry module (optional for data-only plugins).
    #[serde(default)]
    pub entry: Option<String>,
    /// Capabilities declared by the plugin.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Plugin {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub from_flatpak: bool,
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
    && id
    .chars()
    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub fn cordial_data_dirs() -> Vec<(PathBuf, bool)> {
    let home = model::home();
    let xdg_data = std::env::var_os("XDG_DATA_HOME")
    .filter(|v| !v.is_empty())
    .map(PathBuf::from)
    .unwrap_or_else(|| home.join(".local/share"));

    let mut dirs = vec![(xdg_data.join("cordial"), false)];
    let flatpak = home.join(".var/app/io.github.luohoa97.Cordial/data/cordial");
    if flatpak.is_dir() && flatpak != dirs[0].0 {
        dirs.push((flatpak, true));
    }
    dirs
}

pub fn plugins_dirs() -> Vec<(PathBuf, bool)> {
    cordial_data_dirs()
    .into_iter()
    .map(|(base, flatpak)| (base.join("plugins"), flatpak))
    .collect()
}

pub fn profile_grants_path(profile: &str) -> PathBuf {
    let profile = if profile.trim().is_empty() {
        "default"
    } else {
        profile.trim()
    };
    cordial_data_dirs()
    .into_iter()
    .next()
    .map(|(base, _)| base.join("profiles").join(profile).join("plugin-grants.json"))
    .unwrap_or_else(|| model::home().join(".local/share/cordial/profiles/default/plugin-grants.json"))
}

pub fn load_grants(profile: &str) -> BTreeMap<String, Vec<String>> {
    let path = profile_grants_path(profile);
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_grants(profile: &str, grants: &BTreeMap<String, Vec<String>>) -> Result<(), String> {
    let path = profile_grants_path(profile);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(grants).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

pub fn load_plugins() -> Vec<Plugin> {
    let mut out = Vec::new();
    let mut seen_ids = std::collections::BTreeSet::new();

    for (dir_root, from_flatpak) in plugins_dirs() {
        let Ok(entries) = fs::read_dir(&dir_root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let Ok(text) = fs::read_to_string(dir.join("plugin.json")) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_str::<Manifest>(&text) else {
                continue;
            };
            if !valid_id(&manifest.id) || manifest.id != name {
                continue;
            }
            if let Some(entry_rel) = &manifest.entry {
                let p = Path::new(entry_rel);
                if p.is_absolute()
                    || p.components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                    {
                        continue;
                    }
            }
            if seen_ids.insert(manifest.id.clone()) {
                out.push(Plugin {
                    manifest,
                    dir,
                    from_flatpak,
                });
            }
        }
    }

    out.sort_by(|a, b| {
        a.manifest
        .name
        .to_lowercase()
        .cmp(&b.manifest.name.to_lowercase())
    });
    out
}

pub fn deno_path() -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        if let Some(found) = std::env::split_paths(&path_var)
            .map(|d| d.join("deno"))
            .find(|p| p.is_file())
            {
                return Some(found);
            }
    }
    for (base, _) in cordial_data_dirs() {
        let candidate = base.join("deno/deno");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn effective_grants(cfg: &LauncherCfg, p: &Plugin) -> Vec<String> {
    let profile_grants = load_grants("default");
    let from_file = profile_grants.get(&p.manifest.id);
    let from_cfg = cfg.grants.get(&p.manifest.id);
    p.manifest
    .capabilities
    .iter()
    .filter(|cap| {
        from_file.map_or(false, |g| g.contains(cap))
        || from_cfg.map_or(false, |g| g.contains(cap))
    })
    .cloned()
    .collect()
}

pub fn run_plugin(p: &Plugin, hook: &str, grants: &[String]) -> Result<(), String> {
    let Some(entry_rel) = &p.manifest.entry else {
        return Ok(());
    };
    let deno = deno_path().ok_or_else(|| {
        "deno not found on PATH or in Cordial's data directory (Arch: sudo pacman -S deno)".to_string()
    })?;
    let entry_path = p.dir.join(entry_rel);
    if !entry_path.is_file() {
        return Err(format!("missing entry module {}", entry_path.display()));
    }

    let mut cmd = Command::new(deno);
    cmd.args(["run", "--no-prompt"])
    .current_dir(&p.dir)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::inherit());

    let mut child = cmd.spawn().map_err(|e| format!("failed to start deno: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let hello = serde_json::json!({
            "protocol": "cordial.runtime/1",
            "event": hook,
            "plugin": p.manifest.id,
            "grants": grants,
        });
        let _ = writeln!(stdin, "{hello}");
    }
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if serde_json::from_str::<serde_json::Value>(trimmed).is_err() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("plugin {} emitted non-JSON stdout: {trimmed}", p.manifest.id));
            }
        }
    }

    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("deno exited with {status}"))
    }
}

pub fn run_hooks(hook: &str, cfg: &LauncherCfg, plugins: &[Plugin], say: &dyn Fn(String)) {
    for p in plugins.iter().filter(|p| cfg.enabled_plugins.contains(&p.manifest.id)) {
        say(format!("Cordial plugin “{}” ({hook})…", p.manifest.name));
        let grants = effective_grants(cfg, p);
        if let Err(e) = run_plugin(p, hook, &grants) {
            say(format!("Plugin “{}” failed: {e}", p.manifest.name));
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("failed to create {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if from.is_file() {
            fs::copy(&from, &to).map_err(|e| format!("failed to copy {}: {e}", from.display()))?;
        }
    }
    Ok(())
}

pub fn import_plugin_dir(src_dir: &Path) -> Result<Manifest, String> {
    let manifest_path = src_dir.join("plugin.json");
    let text = fs::read_to_string(&manifest_path)
    .map_err(|_| "selected folder does not contain plugin.json".to_string())?;
    let manifest: Manifest = serde_json::from_str(&text)
    .map_err(|e| format!("invalid plugin.json: {e}"))?;

    if !valid_id(&manifest.id) {
        return Err(format!(
            "invalid plugin id “{}” (use lowercase letters, digits, '-' or '_')",
                           manifest.id
        ));
    }
    if let Some(entry_rel) = &manifest.entry {
        let p = Path::new(entry_rel);
        if p.is_absolute()
            || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err("plugin entry path must stay inside the plugin folder".to_string());
            }
    }

    let plugins_root = cordial_data_dirs()
    .into_iter()
    .next()
    .map(|(base, _)| base.join("plugins"))
    .unwrap_or_else(|| model::home().join(".local/share/cordial/plugins"));
    let dest = plugins_root.join(&manifest.id);

    if src_dir.canonicalize().ok() == dest.canonicalize().ok() {
        return Ok(manifest);
    }

    if dest.exists() {
        fs::remove_dir_all(&dest).map_err(|e| format!("could not replace existing plugin: {e}"))?;
    }
    copy_dir_recursive(src_dir, &dest)?;
    Ok(manifest)
}
