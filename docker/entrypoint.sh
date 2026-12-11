#!/bin/sh
set -eu

start_keyring() {
  : "${XDG_RUNTIME_DIR:=/tmp/moviepilot-runtime}"
  export XDG_RUNTIME_DIR
  mkdir -p "$XDG_RUNTIME_DIR" "$HOME/.local/share/keyrings"
  chmod 700 "$XDG_RUNTIME_DIR" "$HOME/.local/share/keyrings"

  keyring_environment="$(
    printf '%s\n' "${MOVIEPILOT_KEYRING_PASSWORD:-}" |
      gnome-keyring-daemon --daemonize --unlock --components=secrets 2>/dev/null || true
  )"
  if [ -n "$keyring_environment" ]; then
    eval "$keyring_environment"
  fi

  keyring_environment="$(gnome-keyring-daemon --start --components=secrets 2>/dev/null || true)"
  if [ -n "$keyring_environment" ]; then
    eval "$keyring_environment"
  fi

  dbus-update-activation-environment --all >/dev/null 2>&1 || true
}

if [ "${1:-}" = "mpd" ]; then
  if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
    : "${XDG_RUNTIME_DIR:=/tmp/moviepilot-runtime}"
    export XDG_RUNTIME_DIR
    mkdir -p "$XDG_RUNTIME_DIR"
    chmod 700 "$XDG_RUNTIME_DIR"
    exec dbus-run-session -- "$0" "$@"
  fi
  start_keyring
fi

exec "$@"
