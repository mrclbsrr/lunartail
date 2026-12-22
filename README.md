# lunartail
## A small GTK4/libadwaita launcher for Mocktail (Rust, under 1 MB).

Pages: **Play**, **Plugins**, **Settings**, **Advanced**.

- **Play**: runs your Mocktail command (optionally through a wrapper such as `gamemoderun`, with extra environment variables). Enabled plugins run before launch and after exit.
- **Plugins**: sandboxed, off until you switch them on. Permissions are granted one by one.
- **Settings**: launch options plus a form for `~/.config/mocktail/config.yaml`: dropdowns for fixed choices (graphics backend, vsync), text fields for values like the frame rate limit, switches for on/off settings. It only edits keys that already exist in your file, so it can't add a setting your Mocktail version doesn't know.
- **Advanced**: raw editors for `config.yaml` and `fflags.json`, plus an FFlags list. Syntax is checked, and the previous file is kept as `.bak` (the very first original is kept as `.original`, because saving from the form drops YAML comments).

## Build and install

Run `./install.sh`. It detects your distro, installs the dependencies (GTK 4, libadwaita 1.4+, bubblewrap, a C toolchain, Rust), installs Mocktail if it's missing, then builds and installs the launcher. Re-running it updates the launcher and leaves your settings alone.

| Distro | Dependencies | Mocktail |
| --- | --- | --- |
| Arch and derivatives | pacman | AUR via paru or yay (`mocktail-git` by default) |
| Ubuntu 26.04 | apt | Mocktail's APT repository (asks first) |
| Fedora 44+ | dnf | Mocktail's DNF repository (asks first) |
| Other Debian/Ubuntu/Fedora releases | apt or dnf | not automated, see Mocktail's releases page |
| Anything else | install them yourself | install it yourself |
> sorry, ill work on something for all distros later

`MOCKTAIL_PKG=<name> ./install.sh` picks another package (`mocktail-bin` or `mocktail` on the AUR, `mocktail-nightly` on Ubuntu/Fedora). `--no-mocktail` skips Mocktail.

The launcher expects a native Mocktail (config in `~/.config/mocktail`). The Flatpak keeps its config under `~/.var/app/space.bigrat.mocktail/`, so the settings pages won't find it.

If plugins fail with a namespace or permission error, your system may restrict unprivileged user namespaces (some Ubuntu setups do, through AppArmor). The launcher fails closed and shows the error instead of running the plugin unsandboxed.

## Plugin sandbox

Every plugin hook runs inside `bwrap` (bubblewrap) with:

- no network, unless you grant **network**
- no access to your home folder, display, sound or other processes
- the system's `/usr` read-only, the plugin's own folder read-only
- one private writable folder, `/data` (also its `$HOME`), stored at `~/.local/share/mocktail-launcher/plugin-data/<id>/`
- Mocktail's config folder at `/mocktail-config` only if you grant **config_read** or **config_write**
- all Linux capabilities dropped, a 10 second time limit, and output saved to `~/.local/state/mocktail-launcher/plugin-logs/<id>.log`

A plugin can ask for permissions, but nothing is granted until you switch it on in the plugin's row. This is a namespace sandbox, not a security guarantee: it does not filter system calls, and a kernel bug could still let code escape. Don't enable plugins from sources you don't trust.

### Plugin format

`plugin.json`:

    {
      "id": "my-plugin",
      "name": "My plugin",
      "description": "What it does",
      "exec": "run.sh",
      "hooks": ["pre_launch", "post_exit"],
      "permissions": ["network"]
    }

- `id` must match the folder name (lowercase letters, digits, `-`, `_`).
- `exec` is relative to the plugin folder and must not contain `..`.
- Known permissions: `network`, `config_read`, `config_write`. Unknown ones are ignored.
- Inside the sandbox it gets `MOCKTAIL_LAUNCHER_HOOK` (`pre_launch` or `post_exit`) and, if granted, `MOCKTAIL_CONFIG_DIR`.

The Plugins page has an "Add example plugin" button that creates a working one.

## Notes

- Mocktail rejects config keys it doesn't know, so the form never adds keys. Value types for the known settings come from Mocktail's and Nightcap's docs.
- The launch command is split on spaces, with no shell quoting. For anything complex, point it at a script.
- `Cargo.lock` pins older dependency versions on purpose; keep `--locked`.

