#!/usr/bin/env bash
# PostToolUse: formata o .rs que acabou de ser editado (rustfmt vem na toolchain fixada).
source "$(dirname "$0")/caminho.sh"
case "$arquivo" in
  *.rs) rustfmt --edition 2024 "$arquivo" >&2 || true ;;
esac
exit 0
