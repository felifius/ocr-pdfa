//! Janela "Configurações" (o `abrir_configuracoes` do `iniciar.py`). Grava só as
//! chaves editadas, preservando comentários e formatação do config.ini.
//! Mudanças em relação ao Python: sem os campos do OCR online (o modo Leve agora
//! é local), Jobs aceita 0 = automático e há a escolha do modelo (Modelo=...).

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use ocr_pdfa_core::config::{self, Config};

use crate::visual::{self, AZUL, rotulo};

pub enum Resultado {
    Aberta,
    Cancelada,
    Salva,
}

pub struct JanelaConfig {
    arquivo: PathBuf,
    entrada: String,
    saida: String,
    idioma: String,
    jobs: u32,
    saida_pdfa: bool,
    modo: String,
    modelo: String,
    redo: bool,
    somente_pdfa: bool,
    remover_pdfa: bool,
    manter_data: bool,
    erro: Option<String>,
}

const MODOS: [&str; 3] = ["Leve", "Normal", "Máximo"];
const MODELOS: [(&str, &str); 3] = [
    (
        "Auto",
        "Automático (Leve: fast; Normal: best; Máximo: PaddleOCR)",
    ),
    ("Best", "Best (mais preciso, mais lento)"),
    ("Fast", "Fast (mais rápido, um pouco menos preciso)"),
];

fn booleano(v: Option<&String>) -> bool {
    v.is_some_and(|v| {
        matches!(
            v.trim().to_lowercase().as_str(),
            "1" | "true" | "sim" | "yes" | "on"
        )
    })
}

impl JanelaConfig {
    pub fn abrir(base: &Path) -> Self {
        let arquivo = Config::arquivo(base);
        let ini = config::ler_brutos(&arquivo);
        let vazio = Default::default();
        let geral = ini.get("GERAL").unwrap_or(&vazio);
        let perf = ini.get("PERFORMANCE").unwrap_or(&vazio);
        let g = |k: &str, padrao: &str| geral.get(k).cloned().unwrap_or_else(|| padrao.into());
        let modo = match config::ler_modo(perf.get("modo").map(String::as_str).unwrap_or("")) {
            config::Modo::Leve => "Leve",
            config::Modo::Normal => "Normal",
            config::Modo::Maximo => "Máximo",
        };
        let modelo = match perf
            .get("modelo")
            .map(|m| m.trim().to_lowercase())
            .as_deref()
        {
            Some("best") => "Best",
            Some("fast") => "Fast",
            _ => "Auto",
        };
        Self {
            arquivo,
            entrada: g("entrada", "Entrada"),
            saida: g("saida", "Saida"),
            idioma: g("idioma", "por"),
            jobs: g("jobs", "0").trim().parse().unwrap_or(0),
            saida_pdfa: !g("outputtype", "pdfa").trim().eq_ignore_ascii_case("pdf"),
            modo: modo.into(),
            modelo: modelo.into(),
            redo: booleano(geral.get("redoocr")),
            somente_pdfa: booleano(geral.get("somentepdfa")),
            remover_pdfa: booleano(geral.get("removerpdfa")),
            manter_data: geral.get("manterdata").is_none_or(|v| booleano(Some(v))),
            erro: None,
        }
    }

    fn salvar(&mut self) -> Result<(), String> {
        let (entrada, saida) = (self.entrada.trim(), self.saida.trim());
        if entrada.is_empty() || saida.is_empty() {
            return Err("Entrada e Saída não podem ficar vazias.".into());
        }
        if entrada.eq_ignore_ascii_case(saida) {
            return Err("Entrada e Saída precisam ser pastas diferentes.".into());
        }
        let tf = |b: bool| if b { "True" } else { "False" };
        let jobs = self.jobs.to_string();
        let valores = [
            ("GERAL", "Entrada", entrada),
            ("GERAL", "Saida", saida),
            ("GERAL", "Idioma", self.idioma.trim()),
            ("GERAL", "Jobs", jobs.as_str()),
            (
                "GERAL",
                "OutputType",
                if self.saida_pdfa { "pdfa" } else { "pdf" },
            ),
            ("GERAL", "RedoOCR", tf(self.redo)),
            ("GERAL", "SomentePdfa", tf(self.somente_pdfa)),
            ("GERAL", "RemoverPdfa", tf(self.remover_pdfa)),
            ("GERAL", "ManterData", tf(self.manter_data)),
            ("PERFORMANCE", "Modo", self.modo.as_str()),
            ("PERFORMANCE", "Modelo", self.modelo.as_str()),
        ];
        config::atualizar_arquivo(&self.arquivo, &valores)
            .map_err(|e| format!("Não foi possível salvar as configurações:\n{e:#}"))
    }

    pub fn mostrar(&mut self, ctx: &egui::Context) -> Resultado {
        let mut resultado = Resultado::Aberta;
        let r = egui::Modal::new(egui::Id::unique("configuracoes")).show(ctx, |ui| {
            ui.set_width(600.0);
            ui.vertical_centered(|ui| ui.label(rotulo("Configurações do Programa").size(20.0)));
            ui.add_space(12.0);
            let largura_campo = 380.0;
            egui::Grid::new("form")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    for (nome, valor) in
                        [("Entrada:", &mut self.entrada), ("Saída:", &mut self.saida)]
                    {
                        ui.label(rotulo(nome));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(valor)
                                    .desired_width(largura_campo - 44.0),
                            );
                            if ui.add(visual::botao("...")).clicked()
                                && let Some(p) = escolher_pasta("Escolher pasta", Path::new(valor))
                            {
                                *valor = p.display().to_string();
                            }
                        });
                        ui.end_row();
                    }

                    ui.label(rotulo("Idioma (Tesseract):"));
                    egui::ComboBox::from_id_salt("idioma")
                        .width(largura_campo)
                        .selected_text(self.idioma.clone())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.idioma, "por".into(), "por (português)");
                            let atual = self.idioma.clone();
                            if atual != "por" {
                                ui.selectable_value(
                                    &mut self.idioma,
                                    atual.clone(),
                                    format!("{atual} (não embutido; usa por)"),
                                );
                            }
                        });
                    ui.end_row();

                    ui.label(rotulo("Processos paralelos (Jobs):"));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut self.jobs)
                                .range(0..=64)
                                .speed(0.1),
                        );
                        ui.label(
                            RichText::new(if self.jobs == 0 {
                                "automático (núcleos e RAM)"
                            } else {
                                "no máximo"
                            })
                            .color(AZUL),
                        );
                    });
                    ui.end_row();

                    ui.label(rotulo("Tipo de saída:"));
                    egui::ComboBox::from_id_salt("saida")
                        .width(largura_campo)
                        .selected_text(if self.saida_pdfa {
                            "pdfa (PDF/A-2b)"
                        } else {
                            "pdf"
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.saida_pdfa, true, "pdfa (PDF/A-2b)");
                            ui.selectable_value(&mut self.saida_pdfa, false, "pdf");
                        });
                    ui.end_row();

                    ui.label(rotulo("Qualidade:"));
                    egui::ComboBox::from_id_salt("modo")
                        .width(largura_campo)
                        .selected_text(self.modo.clone())
                        .show_ui(ui, |ui| {
                            for m in MODOS {
                                let dica = match m {
                                    "Leve" => "Leve (mais rápido, para PCs fracos)",
                                    "Normal" => "Normal",
                                    _ => "Máximo (mais lento, mais preciso)",
                                };
                                ui.selectable_value(&mut self.modo, m.into(), dica);
                            }
                        });
                    ui.end_row();

                    ui.label(rotulo("Modelo do OCR:"));
                    let atual = MODELOS
                        .iter()
                        .find(|m| m.0 == self.modelo)
                        .map(|m| m.1)
                        .unwrap_or("Auto");
                    egui::ComboBox::from_id_salt("modelo")
                        .width(largura_campo)
                        .selected_text(atual)
                        .show_ui(ui, |ui| {
                            for (valor, texto) in MODELOS {
                                ui.selectable_value(&mut self.modelo, valor.into(), texto);
                            }
                        });
                    ui.end_row();
                });
            ui.add_space(8.0);
            ui.checkbox(
                &mut self.redo,
                rotulo("Refazer OCR mesmo em arquivos já processados (RedoOCR)"),
            );
            ui.checkbox(
                &mut self.somente_pdfa,
                rotulo("Somente converter para PDF/A (sem OCR)"),
            );
            ui.checkbox(
                &mut self.remover_pdfa,
                rotulo(
                    "Remover PDF/A de arquivos que já estão nesse formato (mantém os metadados)",
                ),
            );
            ui.checkbox(
                &mut self.manter_data,
                rotulo("Manter a data de modificação do original no arquivo de saída"),
            );
            if let Some(e) = &self.erro {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(egui::Color32::from_rgb(0xB0, 0x1E, 0x1E)));
            }
            ui.add_space(14.0);
            ui.columns(2, |c| {
                let centro = egui::Layout::top_down_justified(egui::Align::Center);
                let tam = egui::vec2(c[0].available_width(), 32.0);
                c[0].with_layout(centro, |ui| {
                    if ui
                        .add(visual::botao_grande("Salvar").min_size(tam))
                        .clicked()
                    {
                        match self.salvar() {
                            Ok(()) => resultado = Resultado::Salva,
                            Err(e) => self.erro = Some(e),
                        }
                    }
                });
                c[1].with_layout(centro, |ui| {
                    if ui
                        .add(visual::botao_grande("Cancelar").min_size(tam))
                        .clicked()
                    {
                        resultado = Resultado::Cancelada;
                    }
                });
            });
        });
        if matches!(resultado, Resultado::Aberta) && r.should_close() {
            resultado = Resultado::Cancelada;
        }
        resultado
    }
}

#[cfg(windows)]
pub(crate) fn escolher_pasta(titulo: &str, inicial: &Path) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title(titulo);
    if inicial.is_dir() {
        d = d.set_directory(inicial);
    }
    d.pick_folder()
}

/// Linux (só desenvolvimento): usa o zenity, se estiver instalado.
#[cfg(not(windows))]
pub(crate) fn escolher_pasta(titulo: &str, inicial: &Path) -> Option<PathBuf> {
    let mut c = std::process::Command::new("zenity");
    c.args(["--file-selection", "--directory", "--title", titulo]);
    if inicial.is_dir() {
        c.arg(format!("--filename={}/", inicial.display()));
    }
    let saida = c.output().ok()?;
    let p = String::from_utf8(saida.stdout).ok()?;
    let p = p.trim();
    (saida.status.success() && !p.is_empty()).then(|| PathBuf::from(p))
}
