# Lunartail

<img width="2480" height="2480" alt="lunartailLogo" src="https://github.com/user-attachments/assets/78cefe84-2289-4571-a396-ca00546ebd07" />

## A small GTK4/libadwaita launcher for [Mocktail](https://github.com/komaruworld/mocktail) (Rust, under 1 MB).

Pages: **Play**, **Plugins**, **Settings**, **Advanced**.

- **Play**: runs your Mocktail command (optionally through a wrapper such as `gamemoderun`, with extra environment variables). Enabled plugins run before launch and after exit.
- **Plugins**: cordial plugin support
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
| Anything else | X | https://github.com/komaruworld/mocktail |
> sorry, working on appimage rn, idk when it will be done

`MOCKTAIL_PKG=<name> ./install.sh` picks another package (`mocktail-bin` or `mocktail` on the AUR, `mocktail-nightly` on Ubuntu/Fedora). `--no-mocktail` skips Mocktail.

The launcher expects a native Mocktail (config in `~/.config/mocktail`). The Flatpak keeps its config under `~/.var/app/space.bigrat.mocktail/`, so the settings pages won't find it.


## Plugins

its literally just the same as cordial

## Notes

- Mocktail rejects config keys it doesn't know, so the form never adds keys. Value types for the known settings come from Mocktail's and Nightcap's docs.
- The launch command is split on spaces, with no shell quoting. For anything complex, point it at a script.
- `Cargo.lock` pins older dependency versions on purpose; keep `--locked`.

