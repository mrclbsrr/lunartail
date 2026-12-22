//! Plugins: manifest loading, permissions, and the bubblewrap sandbox.
//!
//! Every plugin hook runs inside `bwrap` with:
//!   - no network, unless the user granted "network"
//!   - no access to your home folder, display, sound, or any other process
//!   - a read-only copy of the system's /usr, and the plugin's own folder (read-only)
//!   - one private writable folder (/data), which is also its HOME
//!   - Mocktail's config folder only if granted ("config_read" / "config_write")
//! If bubblewrap is missing, plugins are NOT run (fail closed).

use std::fs::{self, OpenOptions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::model::{self, LauncherCfg};

pub const HOOK_TIMEOUT: Duration = Duration::from_secs(10);

/// (id, title, explanation)
pub const KNOWN_PERMS: &[(&str, &str, &str)] = &[
    (
        "network",
        "Network access",
        "Lets the plugin reach the internet and your local network.",
    ),
    (
        "config_read",
        "Read Mocktail's config",
        "Read-only view of your Mocktail config folder.",
    ),
    (
        "config_write",
        "Change Mocktail's config",
        "Read and write your Mocktail config. A bad edit can stop Mocktail from starting.",
    ),
];

#[derive(Deserialize, Clone)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Executable path, relative to the plugin folder.
    pub exec: String,
    /// Any of: "pre_launch", "post_exit".
    #[serde(default)]
    pub hooks: Vec<String>,
    /// Permissions the plugin asks for. Nothing is granted automatically.
    #[serde(default)]
    pub permissions: Vec<String>,
}

#[derive(Clone)]
pub struct Plugin {
    pub manifest: Manifest,
    pub dir: PathBuf,
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub fn load_plugins() -> Vec<Plugin> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(model::plugins_dir()) else {
        return out;
    };
    for entry in entries.flatten() {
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
        let dir_name = entry.file_name().to_string_lossy().to_string();
        let exec = Path::new(&manifest.exec);
        let escapes = exec.is_absolute()
            || exec
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir));
        if !valid_id(&manifest.id) || manifest.id != dir_name || escapes {
            continue;
        }
        out.push(Plugin { manifest, dir });
    }
    out.sort_by(|a, b| {
        a.manifest
            .name
            .to_lowercase()
            .cmp(&b.manifest.name.to_lowercase())
    });
    out
}

pub fn create_example_plugin() -> Result<(), String> {
    let dir = model::plugins_dir().join("example-log");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let manifest = r#"{
  "id": "example-log",
  "name": "Example: session log",
  "description": "Appends a timestamped line to its own private data folder.",
  "exec": "run.sh",
  "hooks": ["pre_launch", "post_exit"],
  "permissions": []
}
"#;
    let script = r#"#!/bin/sh
# Runs inside the sandbox. MOCKTAIL_LAUNCHER_HOOK is "pre_launch" or "post_exit".
# /data is this plugin's private writable folder (also $HOME).
echo "$(date '+%F %T') $MOCKTAIL_LAUNCHER_HOOK" >> /data/example.log
"#;
    fs::write(dir.join("plugin.json"), manifest).map_err(|e| e.to_string())?;
    let script_path = dir.join("run.sh");
    fs::write(&script_path, script).map_err(|e| e.to_string())?;
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- permissions

/// Permissions that are both requested by the plugin and granted by the user.
pub fn effective_perms(cfg: &LauncherCfg, p: &Plugin) -> Vec<String> {
    let granted = cfg.grants.get(&p.manifest.id);
    p.manifest
        .permissions
        .iter()
        .filter(|perm| KNOWN_PERMS.iter().any(|(id, _, _)| id == perm))
        .filter(|perm| granted.map_or(false, |g| g.contains(perm)))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------- sandbox

pub fn bwrap_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("bwrap"))
        .find(|p| p.is_file())
}

pub fn sandbox_command(p: &Plugin, hook: &str, perms: &[String]) -> Result<Command, String> {
    let bwrap = bwrap_path().ok_or_else(|| {
        "bubblewrap (bwrap) is not installed, so plugins are disabled. \
         Arch: sudo pacman -S bubblewrap"
            .to_string()
    })?;
    let data = model::plugin_data_dir(&p.manifest.id);
    fs::create_dir_all(&data).map_err(|e| format!("cannot create data folder: {e}"))?;

    let has = |name: &str| perms.iter().any(|x| x == name);
    let mut c = Command::new(bwrap);
    c.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--cap-drop",
        "ALL",
    ]);
    if has("network") {
        c.arg("--share-net");
    }

    // Read-only system. /bin, /lib etc. are symlinks on most distros; mirror them.
    c.args(["--ro-bind", "/usr", "/usr"]);
    for top in ["/bin", "/sbin", "/lib", "/lib64"] {
        let path = Path::new(top);
        match fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_symlink() => {
                if let Ok(target) = fs::read_link(path) {
                    c.arg("--symlink").arg(target).arg(top);
                }
            }
            Ok(m) if m.is_dir() => {
                c.args(["--ro-bind", top, top]);
            }
            _ => {}
        }
    }
    c.args(["--ro-bind-try", "/etc/ld.so.cache", "/etc/ld.so.cache"]);
    if has("network") {
        for f in [
            "/etc/resolv.conf",
            "/etc/hosts",
            "/etc/nsswitch.conf",
            "/etc/ssl",
            "/etc/ca-certificates",
            "/etc/pki",
        ] {
            c.args(["--ro-bind-try", f, f]);
        }
    }
    c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);

    // The plugin itself (read-only) and its private data folder.
    c.arg("--ro-bind").arg(&p.dir).arg("/plugin");
    c.arg("--bind").arg(&data).arg("/data");

    // Mocktail's config, only if granted.
    let cfg_dir = model::mocktail_config_dir();
    if has("config_write") {
        c.arg("--bind-try").arg(&cfg_dir).arg("/mocktail-config");
        c.args(["--setenv", "MOCKTAIL_CONFIG_DIR", "/mocktail-config"]);
    } else if has("config_read") {
        c.arg("--ro-bind-try").arg(&cfg_dir).arg("/mocktail-config");
        c.args(["--setenv", "MOCKTAIL_CONFIG_DIR", "/mocktail-config"]);
    }

    c.args(["--setenv", "PATH", "/usr/bin:/bin"]);
    c.args(["--setenv", "HOME", "/data"]);
    c.args(["--setenv", "MOCKTAIL_LAUNCHER_HOOK", hook]);
    c.args(["--chdir", "/plugin"]);
    c.arg("--");
    c.arg(Path::new("/plugin").join(&p.manifest.exec));
    Ok(c)
}

/// Runs one hook inside the sandbox. Output goes to
/// ~/.local/state/mocktail-launcher/plugin-logs/<id>.log.
pub fn run_plugin(p: &Plugin, hook: &str, perms: &[String]) -> Result<(), String> {
    let mut cmd = sandbox_command(p, hook, perms)?;

    let log_dir = model::state_dir().join("plugin-logs");
    fs::create_dir_all(&log_dir).map_err(|e| e.to_string())?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_dir.join(format!("{}.log", p.manifest.id)))
        .map_err(|e| e.to_string())?;
    let log_err = log.try_clone().map_err(|e| e.to_string())?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));

    let mut child = cmd.spawn().map_err(|e| format!("could not start: {e}"))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("exited with {status} (see its log)")),
            Err(e) => return Err(e.to_string()),
            Ok(None) if start.elapsed() > HOOK_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("timed out and was stopped".into());
            }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

pub fn run_hooks(hook: &str, cfg: &LauncherCfg, plugins: &[Plugin], say: &dyn Fn(String)) {
    for p in plugins.iter().filter(|p| {
        cfg.enabled_plugins.contains(&p.manifest.id) && p.manifest.hooks.iter().any(|h| h == hook)
    }) {
        say(format!("Plugin “{}” ({hook})…", p.manifest.name));
        let perms = effective_perms(cfg, p);
        if let Err(e) = run_plugin(p, hook, &perms) {
            say(format!("Plugin “{}” was skipped or failed: {e}", p.manifest.name));
        }
    }
}
