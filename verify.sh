#!/usr/bin/env bash
# Thin wrapper so the documented command stays short: ./verify.sh [--fast]
# Real gate lives in .claude/scripts/verify.sh.
exec "$(dirname "$0")/.claude/scripts/verify.sh" "$@"
