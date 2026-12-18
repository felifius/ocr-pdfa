---
name: release
description: Publica uma versão nova do OCR PDFA (sobe a versão do workspace, push na main e acompanha o build do Windows até o release sair).
disable-model-invocation: true
argument-hint: "[patch|minor|major|X.Y.Z]"
---

# Release do OCR PDFA

O workflow `.github/workflows/compilar-windows.yml` compila a cada push na main e, se a versão
do `Cargo.toml` da raiz ainda não tem release, cria `vX.Y.Z` com `OCR_PDFA_vX.Y.Z.zip`.
Ou seja: **subir a versão e chegar na main = release público e assinado.**

1. Confira que a árvore está limpa (`git status`) e que `cargo test -p ocr_pdfa_core` passa.
2. Leia a versão atual em `Cargo.toml` (linha `version = "X.Y.Z"` em `[workspace.package]`).
   Calcule a nova a partir de `$ARGUMENTS` (padrão: patch). Mostre "atual → nova" ao Felipe.
3. Edite só essa linha. O hook pede confirmação: é esperado.
4. Rode `cargo check --workspace` para o `Cargo.lock` acompanhar a versão.
5. Rode `git fetch --tags origin` (cópia nova vem sem tags) e escreva as notas do release a
   partir de `git log v<atual>..HEAD --oneline`, em português, agrupadas em "Novidades", "Correções" e "Por dentro". Coloque-as na mensagem do commit.
6. Commit `vX.Y.Z: <resumo>`. Push na main só com o OK do Felipe nesta conversa; se a sessão
   não pode empurrar na main, abra um PR e diga que o release sai quando ele fizer o merge.
7. Acompanhe o run: `gh api "repos/felifius/ocr-pdfa/actions/runs?head_sha=$(git rev-parse HEAD)"` (o run
   deste commit; pode levar alguns segundos para aparecer). Leva ~12 min com cache. Ao terminar, confira `gh api repos/felifius/ocr-pdfa/releases/tags/vX.Y.Z`
   e devolva o link do release. Se falhar, mostre o passo que falhou e o fim do log.

Nunca crie tag à mão nem mexa nos secrets `SIGN_PFX` / `SIGN_PFX_PASSWORD`.
