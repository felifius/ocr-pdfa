//! Mover o original para o Backup depois do sucesso (`mover_para_backup` e
//! `_mover_arquivo` do Python).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

/// Move `origem` (dentro de `entrada`) para `backup/<relativo>` e devolve o destino.
/// - nome já existente no backup → `nome_<unix timestamp>.pdf`;
/// - mesmo volume: renomeio atômico; volumes diferentes: copia e apaga a origem
///   (tira o só-leitura se precisar); se não conseguir apagar, desfaz a cópia;
/// - apaga as subpastas que ficaram vazias na Entrada (nunca a própria Entrada).
pub fn mover_para_backup(origem: &Path, entrada: &Path, backup: &Path) -> Result<PathBuf> {
    let relativo = origem.strip_prefix(entrada).unwrap_or(origem.as_ref());
    let relativo = if relativo.is_absolute() {
        Path::new(origem.file_name().context("arquivo sem nome")?)
    } else {
        relativo
    };
    let mut destino = backup.join(relativo);
    if destino.exists() {
        destino = com_sufixo(&destino, agora_unix());
    }
    if let Some(p) = destino.parent() {
        fs::create_dir_all(p).with_context(|| format!("criando {}", p.display()))?;
    }
    mover(origem, &destino)?;

    let mut pasta = origem.parent();
    while let Some(p) = pasta {
        if p == entrada || !p.starts_with(entrada) || fs::remove_dir(p).is_err() {
            break;
        }
        pasta = p.parent();
    }
    Ok(destino)
}

/// A saída fica com a data de modificação do original, para não perder a
/// referência de quem ordena os arquivos por data.
pub fn copiar_data(origem: &Path, destino: &Path) -> Result<()> {
    let data = fs::metadata(origem)
        .and_then(|m| m.modified())
        .with_context(|| format!("lendo a data de {}", origem.display()))?;
    fs::OpenOptions::new()
        .write(true)
        .open(destino)
        .and_then(|f| f.set_modified(data))
        .with_context(|| format!("mudando a data de {}", destino.display()))
}

fn agora_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `pasta/nome.pdf` → `pasta/nome_<sufixo>.pdf` (como `os.path.splitext`).
/// `Saida/x.pdf` → `Saida/x_CONFERIR.pdf`: nome da saída que terminou com aviso.
pub fn caminho_conferir(destino: &Path) -> PathBuf {
    com_sufixo(destino, "CONFERIR")
}

/// A saída que existe no disco: a com `_CONFERIR` quando só ela existe.
pub fn saida_existente(destino: &Path) -> PathBuf {
    let conferir = caminho_conferir(destino);
    if !destino.exists() && conferir.exists() {
        conferir
    } else {
        destino.to_path_buf()
    }
}

/// Dá o nome final à saída recém-gravada em `destino`: com aviso vira
/// `_CONFERIR`; sem aviso apaga um `_CONFERIR` antigo (RedoOCR), para não ficarem
/// duas saídas do mesmo arquivo. Devolve o caminho final.
pub fn nomear_saida(destino: &Path, conferir: bool) -> Result<PathBuf> {
    let marcado = caminho_conferir(destino);
    if conferir {
        let _ = fs::remove_file(&marcado); // no Windows o rename não sobrescreve sempre
        fs::rename(destino, &marcado)
            .with_context(|| format!("renomeando para {}", marcado.display()))?;
        Ok(marcado)
    } else {
        match fs::remove_file(&marcado) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("apagando {}", marcado.display()))
            }
            _ => Ok(destino.to_path_buf()),
        }
    }
}

fn com_sufixo(p: &Path, sufixo: impl std::fmt::Display) -> PathBuf {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let nome = match p.extension() {
        Some(ext) => format!("{stem}_{sufixo}.{}", ext.to_string_lossy()),
        None => format!("{stem}_{sufixo}"),
    };
    p.with_file_name(nome)
}

fn mover(origem: &Path, destino: &Path) -> Result<()> {
    if fs::rename(origem, destino).is_ok() {
        return Ok(());
    }
    // volumes diferentes (ou rename recusado): copia e apaga a origem
    fs::copy(origem, destino)
        .with_context(|| format!("copiando {} para {}", origem.display(), destino.display()))?;
    if let Err(e) = apagar(origem) {
        let _ = fs::remove_file(destino); // nunca deixar duplicado
        return Err(e).with_context(|| format!("não foi possível apagar {}", origem.display()));
    }
    Ok(())
}

fn apagar(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            // PDF marcado como só-leitura (no Windows remove_file falha nesse caso)
            let mut perm = fs::metadata(p)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            fs::set_permissions(p, perm)?;
            fs::remove_file(p)
        }
        r => r,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn move_espelhando_subpastas_e_limpa_pastas_vazias() {
        let d = std::env::temp_dir().join(format!("ocrpdfa-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (entrada, backup) = (d.join("Entrada"), d.join("Backup"));
        let fundo = entrada.join("a").join("b");
        fs::create_dir_all(&fundo).unwrap();
        fs::create_dir_all(entrada.join("outra")).unwrap();
        fs::write(fundo.join("doc.pdf"), b"1").unwrap();

        let dest = mover_para_backup(&fundo.join("doc.pdf"), &entrada, &backup).unwrap();
        assert_eq!(dest, backup.join("a").join("b").join("doc.pdf"));
        assert_eq!(fs::read(&dest).unwrap(), b"1");
        assert!(!entrada.join("a").exists(), "subpastas vazias apagadas");
        assert!(
            entrada.is_dir() && entrada.join("outra").is_dir(),
            "Entrada e outras ficam"
        );

        // mesmo nome de novo: ganha sufixo e não sobrescreve
        fs::create_dir_all(&fundo).unwrap();
        fs::write(fundo.join("doc.pdf"), b"2").unwrap();
        let dest2 = mover_para_backup(&fundo.join("doc.pdf"), &entrada, &backup).unwrap();
        assert_ne!(dest2, dest);
        let nome = dest2.file_name().unwrap().to_string_lossy().into_owned();
        assert!(nome.starts_with("doc_") && nome.ends_with(".pdf"), "{nome}");
        assert_eq!(fs::read(&dest).unwrap(), b"1");
        assert_eq!(fs::read(&dest2).unwrap(), b"2");

        // arquivo direto na Entrada: a Entrada nunca é apagada, mesmo vazia
        fs::remove_dir_all(entrada.join("outra")).unwrap();
        fs::write(entrada.join("raiz.pdf"), b"3").unwrap();
        mover_para_backup(&entrada.join("raiz.pdf"), &entrada, &backup).unwrap();
        assert!(entrada.is_dir() && backup.join("raiz.pdf").is_file());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn sufixo_antes_da_extensao() {
        assert_eq!(
            com_sufixo(Path::new("x/a.b.pdf"), 7),
            Path::new("x/a.b_7.pdf")
        );
        assert_eq!(com_sufixo(Path::new("x/sem"), 7), Path::new("x/sem_7"));
    }
}
