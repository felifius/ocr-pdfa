"""Gera docs/LICENCAS-RUST.md: crates que entram no exe do Windows e suas licenças.
Uso: cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc --locked | python ferramentas/licencas_rust.py > docs/LICENCAS-RUST.md
"""
import json, sys

m = json.load(sys.stdin)
pacotes = {p["id"]: p for p in m["packages"]}
nos = {n["id"]: n for n in m["resolve"]["nodes"]}
membros = set(m["workspace_members"])
vistos, pilha = set(), list(membros)
while pilha:
    i = pilha.pop()
    if i in vistos:
        continue
    vistos.add(i)
    for d in nos[i]["deps"]:
        if any(k["kind"] in (None, "normal") for k in d["dep_kinds"]):
            pilha.append(d["pkg"])
lista = sorted((pacotes[i] for i in vistos if i not in membros), key=lambda p: (p["name"], p["version"]))
print("# Crates Rust incluídos no programa (Windows)\n")
print("Gerado por `ferramentas/licencas_rust.py`. Todos são licenças permissivas; onde há")
print("escolha (\"OR\"), o projeto usa a opção MIT ou Apache-2.0.\n")
print("| Crate | Versão | Licença | Repositório |")
print("|---|---|---|---|")
for p in lista:
    print(f"| {p['name']} | {p['version']} | {p['license'] or '?'} | {p.get('repository') or ''} |")
