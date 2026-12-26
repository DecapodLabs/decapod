#!/bin/sh
set -e

if [ "${DECAPOD_PRE_PUSH_HOOK_ACTIVE:-0}" = "1" ]; then
  exit 0
fi
export DECAPOD_PRE_PUSH_HOOK_ACTIVE=1

REPO_ROOT="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
CONFIG_PATH="$REPO_ROOT/.decapod/config.toml"

if [ ! -f "$CONFIG_PATH" ]; then
  exit 0
fi

# Respect explicit accepted `skip_validation = true` opt-in in `.decapod/config.toml`
# (checks committed base branch when available so candidate branches cannot self-authorize).
BASE_BRANCH="$(awk -F= '/^[[:space:]]*base_branch[[:space:]]*=/{gsub(/[[:space:]"'\'']/, "", $2); print $2; exit}' "$CONFIG_PATH" 2>/dev/null || true)"
if [ -z "$BASE_BRANCH" ]; then
  BASE_BRANCH="main"
fi

CHECK_CFG=""
if git -C "$REPO_ROOT" rev-parse --verify "origin/$BASE_BRANCH" >/dev/null 2>&1; then
  CHECK_CFG="$(git -C "$REPO_ROOT" show "origin/$BASE_BRANCH:.decapod/config.toml" 2>/dev/null || true)"
elif git -C "$REPO_ROOT" rev-parse --verify "$BASE_BRANCH" >/dev/null 2>&1; then
  CHECK_CFG="$(git -C "$REPO_ROOT" show "$BASE_BRANCH:.decapod/config.toml" 2>/dev/null || true)"
fi

if [ -n "$CHECK_CFG" ] && printf '%s\n' "$CHECK_CFG" | grep -Eq '^[[:space:]]*skip_validation[[:space:]]*=[[:space:]]*true([[:space:]]*(#.*)?)?$'; then
  echo "pre-push hook: skip_validation = true is enabled in accepted .decapod/config.toml; bypassing local validation."
  exit 0
fi

if ! command -v decapod >/dev/null 2>&1; then
  echo "pre-push hook: decapod binary not found on PATH; cannot verify local validation before push." >&2
  exit 1
fi

echo "pre-push hook: running local decapod validate before push..."
decapod validate
