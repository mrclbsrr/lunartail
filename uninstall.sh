#!/usr/bin/env bash
# Uninstalls the Lunartail launcher (and optionally its config and state).
# Leaves Mocktail itself and Cordial's plugin/profile directories untouched.
#
#   ./uninstall.sh                 remove launcher binary & .desktop entry
#   ./uninstall.sh --purge         also remove ~/.config/lunartail, data & state (asks)
#   ./uninstall.sh --yes           non-interactive confirmation for --purge
#   ./uninstall.sh --with-mocktail also prompt to uninstall Mocktail package
set -euo pipefail

PURGE=0
ASSUME_YES=0
WITH_MOCKTAIL=0

for arg in "$@"; do
  case "$arg" in
    --purge) PURGE=1 ;;
    --yes|-y) ASSUME_YES=1 ;;
    --with-mocktail) WITH_MOCKTAIL=1 ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "Unknown option: $arg" >&2; exit 1 ;;
  esac
done

have() { command -v "$1" >/dev/null 2>&1; }

confirm() { # confirm "question"
  if [ "$ASSUME_YES" -eq 1 ]; then
    return 0
  fi
  local reply
  read -r -p "$1 [y/N] " reply || return 1
  [[ "$reply" =~ ^[Yy]$ ]]
}

xdg() {
  local var="$1" fallback="$2" val="${!1:-}"
  if [ -n "$val" ]; then
    printf '%s\n' "$val"
  else
    printf '%s/%s\n' "$HOME" "$fallback"
  fi
}

CFG_HOME="$(xdg XDG_CONFIG_HOME .config)"
DATA_HOME="$(xdg XDG_DATA_HOME .local/share)"
STATE_HOME="$(xdg XDG_STATE_HOME .local/state)"

echo "==> Removing Lunartail launcher files"
rm -f "$HOME/.local/bin/lunartail" "$HOME/.local/bin/mocktail-launcher"
rm -f "$DATA_HOME/applications/lunartail.desktop" "$DATA_HOME/applications/mocktail-launcher.desktop"

if have update-desktop-database && [ -d "$DATA_HOME/applications" ]; then
  update-desktop-database "$DATA_HOME/applications" >/dev/null 2>&1 || true
fi

if [ "$PURGE" -eq 1 ]; then
  echo "==> The following Lunartail directories will be removed:"
  echo "    - $CFG_HOME/lunartail"
  echo "    - $DATA_HOME/lunartail"
  echo "    - $STATE_HOME/lunartail"
  echo "    - $CFG_HOME/mocktail-launcher (legacy, if present)"
  echo "    - $DATA_HOME/mocktail-launcher (legacy, if present)"
  echo "    - $STATE_HOME/mocktail-launcher (legacy, if present)"
  if confirm "Delete all of these directories permanently?"; then
    rm -rf \
      "$CFG_HOME/lunartail" \
      "$DATA_HOME/lunartail" \
      "$STATE_HOME/lunartail" \
      "$CFG_HOME/mocktail-launcher" \
      "$DATA_HOME/mocktail-launcher" \
      "$STATE_HOME/mocktail-launcher"
    echo "==> Removed Lunartail user data."
  else
    echo "==> Kept Lunartail user data."
  fi
else
  echo "==> Kept Lunartail config and state (run with --purge to remove them)."
fi

if [ "$WITH_MOCKTAIL" -eq 1 ]; then
  if [ -r /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
  fi
  family="other"
  case " ${ID:-} ${ID_LIKE:-} " in
    *" arch "*)                family="arch" ;;
    *" fedora "*)              family="fedora" ;;
    *" debian "*|*" ubuntu "*) family="debian" ;;
  esac

  case "$family" in
    arch)
      if confirm "Uninstall Mocktail packages (mocktail-git, mocktail-bin, mocktail) via pacman?"; then
        for pkg in mocktail-git mocktail-bin mocktail; do
          if pacman -Qi "$pkg" >/dev/null 2>&1; then
            sudo pacman -Rns "$pkg"
          fi
        done
      fi
      ;;
    debian)
      if confirm "Uninstall mocktail / mocktail-nightly via apt?"; then
        sudo apt-get remove -y mocktail mocktail-nightly || true
      fi
      ;;
    fedora)
      if confirm "Uninstall mocktail / mocktail-nightly via dnf?"; then
        sudo dnf remove -y mocktail mocktail-nightly || true
      fi
      ;;
    *)
      echo "==> Remove Mocktail using your distro's package manager."
      ;;
  esac
fi

echo "Done."
