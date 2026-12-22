#!/usr/bin/env bash
# Installs Mocktail (if missing), Lunartail's dependencies, and Lunartail.
# Run as your normal user; it asks for sudo only where needed.
#
#   ./install.sh                 install or update everything
#   ./install.sh --no-mocktail   only build and install the launcher
#   MOCKTAIL_PKG=<name> ./install.sh   pick a different Mocktail package
#       Arch (AUR):    mocktail-git (default), mocktail-bin, mocktail
#       Ubuntu/Fedora: mocktail (default), mocktail-nightly
#
# Supported: Arch-based, Debian/Ubuntu, Fedora. Mocktail's own repositories are
# only set up automatically on Ubuntu 26.04 and Fedora 44+ (what it documents);
# elsewhere the script builds the launcher and tells you how to get Mocktail.
# Safe to re-run: it updates the launcher and never touches your settings.
set -euo pipefail
cd "$(dirname "$0")"

WANT_MOCKTAIL=1
for arg in "$@"; do
  case "$arg" in
    --no-mocktail) WANT_MOCKTAIL=0 ;;
    -h|--help) sed -n '2,14p' "$0"; exit 0 ;;
    *) echo "Unknown option: $arg" >&2; exit 1 ;;
  esac
done

have() { command -v "$1" >/dev/null 2>&1; }

if [ "$(id -u)" -eq 0 ]; then
  echo "Run this as a normal user, not root (AUR packages refuse to build as root)." >&2
  exit 1
fi

confirm() { # confirm "question"
  local reply
  read -r -p "$1 [y/N] " reply || return 1
  [[ "$reply" =~ ^[Yy]$ ]]
}

# --- which distro ------------------------------------------------------------
ID=""; ID_LIKE=""; VERSION_ID=""
if [ -r /etc/os-release ]; then
  # shellcheck disable=SC1091
  . /etc/os-release
fi
family="other"
case " $ID $ID_LIKE " in
  *" arch "*)                    family="arch" ;;
  *" fedora "*)                  family="fedora" ;;
  *" debian "*|*" ubuntu "*)     family="debian" ;;
esac
echo "==> Detected: ${PRETTY_NAME:-unknown} (family: $family)"

# --- dependencies ------------------------------------------------------------
case "$family" in
  arch)
    deps=(gtk4 libadwaita)
    have cargo || deps+=(rust)
    echo "==> Installing dependencies: ${deps[*]}"
    sudo pacman -S --needed "${deps[@]}"
    if ! have deno; then
      echo "==> Optional: install 'deno' for Cordial scripted plugins (sudo pacman -S --needed deno)."
    fi
    ;;
  debian)
    deps=(build-essential pkg-config libgtk-4-dev libadwaita-1-dev)
    have cargo || deps+=(cargo)
    echo "==> Installing dependencies: ${deps[*]}"
    sudo apt-get update
    sudo apt-get install -y "${deps[@]}"
    ;;
  fedora)
    deps=(gcc pkgconf-pkg-config gtk4-devel libadwaita-devel)
    have cargo || deps+=(cargo)
    echo "==> Installing dependencies: ${deps[*]}"
    sudo dnf install -y "${deps[@]}"
    ;;
  *)
    echo "==> Unknown distro. Make sure these are installed (with headers):"
    echo "    GTK 4, libadwaita 1.4+, pkg-config, a C compiler and Rust."
    ;;
esac
have cargo || { echo "cargo not found, cannot build the launcher." >&2; exit 1; }

# --- Mocktail ----------------------------------------------------------------
manual_mocktail_help() {
  echo "==> Install Mocktail yourself, then run this script again."
  echo "    AppImage, DEB and RPM downloads: https://github.com/komaruworld/mocktail/releases"
  echo "    Use a native package, not the Flatpak: the launcher edits ~/.config/mocktail."
}

install_mocktail() {
  case "$family" in
    arch)
      local pkg="${MOCKTAIL_PKG:-mocktail-git}" helper=""
      for h in paru yay; do
        if have "$h"; then helper="$h"; break; fi
      done
      if [ -n "$helper" ]; then
        echo "==> Installing $pkg from the AUR with $helper"
        "$helper" -S --needed "$pkg"
      else
        echo "==> No AUR helper (paru or yay) found. Install Mocktail yourself:"
        echo "    git clone https://aur.archlinux.org/$pkg.git && cd $pkg && makepkg -si"
        echo "    Then run this script again."
        exit 1
      fi
      ;;
    debian)
      if [ "${ID:-}" = "ubuntu" ] && [ "${VERSION_ID:-}" = "26.04" ]; then
        local pkg="${MOCKTAIL_PKG:-mocktail}"
        echo "==> This adds Mocktail's own APT repository (https://mocktail.bigrat.space)"
        echo "    and its signing key, then installs '$pkg'."
        confirm "Continue?" || { manual_mocktail_help; exit 1; }
        sudo install -d -m 0755 /etc/apt/keyrings
        sudo curl -fsSL https://mocktail.bigrat.space/mocktail-packages.gpg \
          -o /etc/apt/keyrings/mocktail.gpg
        echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/mocktail.gpg] https://mocktail.bigrat.space/apt mocktail main" \
          | sudo tee /etc/apt/sources.list.d/mocktail.list >/dev/null
        sudo apt-get update
        sudo apt-get install -y "$pkg"
      else
        echo "==> Mocktail only documents an APT repository for Ubuntu 26.04."
        manual_mocktail_help
        exit 1
      fi
      ;;
    fedora)
      local major="${VERSION_ID%%.*}"
      if [ "${ID:-}" = "fedora" ] && [ "${major:-0}" -ge 44 ] 2>/dev/null; then
        local pkg="${MOCKTAIL_PKG:-mocktail}"
        echo "==> This adds Mocktail's own DNF repository (https://mocktail.bigrat.space)"
        echo "    and installs '$pkg'."
        confirm "Continue?" || { manual_mocktail_help; exit 1; }
        sudo curl -fsSL https://mocktail.bigrat.space/rpm/mocktail.repo \
          -o /etc/yum.repos.d/mocktail.repo
        sudo dnf install -y "$pkg"
      else
        echo "==> Mocktail only documents a DNF repository for Fedora 44 and newer."
        manual_mocktail_help
        exit 1
      fi
      ;;
    *)
      manual_mocktail_help
      exit 1
      ;;
  esac
}

if [ "$WANT_MOCKTAIL" = 1 ]; then
  if have mocktail; then
    echo "==> Mocktail already installed ($(command -v mocktail)), skipping."
    echo "    Update it with your package manager."
  else
    install_mocktail
  fi
fi

# --- launcher ----------------------------------------------------------------
echo "==> Building the launcher"
cargo build --release --locked
install -Dm755 target/release/lunartail "$HOME/.local/bin/lunartail"
install -Dm644 data/lunartail.desktop "$HOME/.local/share/applications/lunartail.desktop"
rm -f "$HOME/.local/share/applications/mocktail-launcher.desktop"
if have update-desktop-database; then
  update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
fi

echo
echo "Done. Run 'lunartail' or find it in your app menu."
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) echo "Note: ~/.local/bin is not in your PATH; add it, or use the menu entry." ;;
esac
