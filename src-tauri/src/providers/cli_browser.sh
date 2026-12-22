#!/bin/sh
# Only the opener gets desktop paths. Never interpolate the URL into a command.
set -eu
[ "$#" -gt 0 ] || exit 0
unset BROWSER GROK_HOME CLAUDE_CONFIG_DIR AGY_CLI_FORCE_FILE_TOKEN_STORAGE AGY_CLI_DISABLE_AUTO_UPDATE
unset USERPROFILE APPDATA LOCALAPPDATA TEMP TMP TMPDIR
export HOME="${OPENQUOTA_HOME:?}" PATH="${OPENQUOTA_PATH:?}"
export XDG_CONFIG_HOME="${OPENQUOTA_XDG_CONFIG_HOME:-$HOME/.config}"
export XDG_DATA_HOME="${OPENQUOTA_XDG_DATA_HOME:-$HOME/.local/share}"
export XDG_CACHE_HOME="${OPENQUOTA_XDG_CACHE_HOME:-$HOME/.cache}"
export XDG_STATE_HOME="${OPENQUOTA_XDG_STATE_HOME:-$HOME/.local/state}"
if [ -n "${OPENQUOTA_TMPDIR:-}" ]; then export TMPDIR="$OPENQUOTA_TMPDIR"; fi
cd "$HOME"
exec "${0##*/}" "$@"
