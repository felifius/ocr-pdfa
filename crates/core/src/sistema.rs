//! Quantos workers de OCR cabem nesta máquina (especificação, seção 7):
//! o menor entre `Jobs` (0 = automático), os núcleos físicos e
//! `RAM livre × 0,7 / RAM por worker`.

use crate::{Motor, Perfil};

/// RAM estimada por worker de OCR, em MB: modelo carregado + imagem da página +
/// folga. Medido numa página A4 densa (pico do processo com 1 worker: Leve 111 MB,
/// Normal 202 MB, sendo ~25 MB do próprio programa e do pdfium; PaddleOCR: ver
/// docs/benchmark.md).
pub fn ram_por_worker_mb(p: &Perfil) -> u64 {
    match (p.motor, p.nome_modelo) {
        (Motor::Paddle, _) => RAM_PADDLE_MB,
        (_, "best") => 180,
        _ => 100,
    }
}

/// Medido no lote (páginas A4 a 300 dpi): 742 MB de pico com 1 worker e ~430 MB a
/// mais por worker; com folga para o Tesseract de reserva, carregado só se preciso.
const RAM_PADDLE_MB: u64 = 600;

/// Núcleos físicos (sem contar o hyper-threading).
pub fn nucleos_fisicos() -> usize {
    num_cpus::get_physical().max(1)
}

/// RAM física disponível agora, em MB (`None` se não deu para saber).
pub fn ram_livre_mb() -> Option<u64> {
    imp::ram_livre_bytes().map(|b| b / (1024 * 1024))
}

/// Espaço livre (para o usuário atual) no disco onde fica `caminho`, em MB.
pub fn disco_livre_mb(caminho: &std::path::Path) -> Option<u64> {
    imp::disco_livre_bytes(caminho).map(|b| b / (1024 * 1024))
}

/// Só Linux (desenvolvimento): a libtesseract do Ubuntu tem OpenMP, que lê
/// OMP_THREAD_LIMIT ao carregar, antes do main. Reinicia o programa uma vez com a
/// variável definida, para não abrir uma thread por núcleo em cada worker. O
/// Tesseract do vcpkg (Windows) é compilado sem OpenMP, então lá não faz nada.
pub fn reiniciar_sem_openmp() {
    #[cfg(unix)]
    if std::env::var_os("OMP_THREAD_LIMIT").is_none() {
        use std::os::unix::process::CommandExt;
        if let Ok(exe) = std::env::current_exe() {
            let erro = std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .env("OMP_THREAD_LIMIT", "1")
                .exec();
            eprintln!("aviso: não reiniciou com OMP_THREAD_LIMIT=1: {erro}");
        }
    }
}

/// Por que esse número de workers (para mostrar ao usuário).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dimensionamento {
    pub workers: usize,
    pub jobs: u32,
    pub nucleos: usize,
    pub ram_livre_mb: Option<u64>,
    pub limite_ram: Option<usize>,
}

pub fn dimensionar(
    jobs: u32,
    nucleos: usize,
    ram_livre_mb: Option<u64>,
    ram_worker_mb: u64,
) -> Dimensionamento {
    let limite_ram =
        ram_livre_mb.map(|r| ((r as f64 * 0.7) / ram_worker_mb.max(1) as f64) as usize);
    let mut w = nucleos.max(1);
    if jobs > 0 {
        w = w.min(jobs as usize);
    }
    if let Some(l) = limite_ram {
        w = w.min(l);
    }
    Dimensionamento {
        workers: w.max(1), // pelo menos 1, mesmo com pouca RAM (fica lento, mas anda)
        jobs,
        nucleos,
        ram_livre_mb,
        limite_ram,
    }
}

#[cfg(windows)]
mod imp {
    /// MEMORYSTATUSEX (sysinfoapi.h).
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }

    pub fn disco_livre_bytes(caminho: &std::path::Path) -> Option<u64> {
        use std::os::windows::ffi::OsStrExt;
        let largo: Vec<u16> = caminho.as_os_str().encode_wide().chain([0]).collect();
        let (mut livre, mut total, mut total_livre) = (0u64, 0u64, 0u64);
        // SAFETY: caminho terminado em NUL; ponteiros para variáveis locais.
        let ok = unsafe {
            GetDiskFreeSpaceExW(largo.as_ptr(), &mut livre, &mut total, &mut total_livre)
        };
        (ok != 0).then_some(livre)
    }

    pub fn ram_livre_bytes() -> Option<u64> {
        let mut m = MemoryStatusEx {
            dw_length: size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        // SAFETY: estrutura do tamanho certo, com dwLength preenchido como a API exige.
        let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
        (ok != 0).then_some(m.ull_avail_phys)
    }
}

#[cfg(not(windows))]
mod imp {
    /// `MemAvailable` do /proc/meminfo (Linux, só desenvolvimento).
    pub fn ram_livre_bytes() -> Option<u64> {
        let t = std::fs::read_to_string("/proc/meminfo").ok()?;
        let linha = t.lines().find(|l| l.starts_with("MemAvailable:"))?;
        let kb: u64 = linha.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }

    pub fn disco_livre_bytes(caminho: &std::path::Path) -> Option<u64> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(caminho.as_os_str().as_bytes()).ok()?;
        // SAFETY: statvfs é POD; zerado é um valor válido para a função preencher.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: caminho terminado em NUL e ponteiro para a estrutura local.
        let r = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
        (r == 0).then(|| st.f_bavail as u64 * st.f_frsize as u64)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn menor_entre_jobs_nucleos_e_ram() {
        // 8 núcleos, RAM sobrando: Jobs=4 manda
        assert_eq!(dimensionar(4, 8, Some(16_000), 180).workers, 4);
        // Jobs=0 (automático): núcleos
        assert_eq!(dimensionar(0, 8, Some(16_000), 180).workers, 8);
        // PC de 4 GB com ~1,2 GB livre: 1200 × 0,7 / 180 = 4,6 → 4
        assert_eq!(dimensionar(0, 8, Some(1200), 180).workers, 4);
        // quase sem RAM: ainda 1
        assert_eq!(dimensionar(4, 4, Some(100), 180).workers, 1);
        // RAM desconhecida: ignora esse limite
        assert_eq!(dimensionar(16, 4, None, 180).workers, 4);
    }

    #[test]
    fn le_a_maquina() {
        assert!(nucleos_fisicos() >= 1);
        assert!(ram_livre_mb().is_some_and(|r| r > 0));
        assert!(disco_livre_mb(&std::env::temp_dir()).is_some_and(|d| d > 0));
    }
}
