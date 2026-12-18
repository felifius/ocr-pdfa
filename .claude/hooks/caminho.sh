# Lê o JSON do hook (stdin) em $entrada e extrai tool_input.file_path em $arquivo.
# Só grep/sed: roda no Git Bash do Windows sem jq nem Python.
entrada=$(cat)
arquivo=$(printf '%s' "$entrada" | grep -o '"file_path"[[:space:]]*:[[:space:]]*"[^"]*"' | head -1 \
  | sed -e 's/^"file_path"[[:space:]]*:[[:space:]]*"//' -e 's/"$//' -e 's/\\\\/\\/g')
