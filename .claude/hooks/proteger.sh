#!/usr/bin/env bash
# PreToolUse: bloqueia arquivos que não se editam à mão e pede confirmação
# antes de mexer na versão do workspace (cada versão nova vira release no GitHub).
source "$(dirname "$0")/caminho.sh"
nome=${arquivo//\\//}

decidir() { # $1 = deny|ask, $2 = motivo
  printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"%s","permissionDecisionReason":"%s"}}\n' "$1" "$2"
  exit 0
}

case "$nome" in
  *.pfx|*.p12|*.cer|*.key)
    decidir deny "Certificado de assinatura: não editar nem criar pelo Claude." ;;
  */Cargo.lock|Cargo.lock)
    decidir deny "Cargo.lock é gerado pelo cargo; mude o Cargo.toml e rode cargo." ;;
  */assets/*.icc|*/assets/*.ttf|*.traineddata|*.onnx)
    decidir deny "Arquivo binário fixado (perfil ICC, fonte ou modelo); trocar só por pedido explícito." ;;
esac

# Só o Cargo.toml da raiz tem a linha 'version = "X.Y.Z"' do workspace.
raiz=${CLAUDE_PROJECT_DIR//\\//}
if [ "$nome" = "$raiz/Cargo.toml" ] || [ "$nome" = "Cargo.toml" ]; then
  if printf '%s' "$entrada" | grep -qE '(\\n|")version = \\"[0-9]'; then
    decidir ask "Mudar a versão do workspace publica um release novo no GitHub ao entrar na main."
  fi
fi
exit 0
