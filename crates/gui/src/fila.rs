//! Tela "fila de tarefas" (proposta A): cabeçalho, barra de ações com o modo
//! sempre à vista, fila com uma linha e uma barra por arquivo, detalhes do
//! arquivo escolhido à direita e o andamento geral no rodapé.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText,
    Sense, Stroke, vec2,
};
use ocr_pdfa_core::config::{self, Config, Modo};
use ocr_pdfa_core::lote;

use crate::visual::{self, AZUL, rotulo};
use crate::{Contagem, Filtro, Item, LinhaArquivo, Painel, ResumoFinal, Status, abrir_pasta};

const LINHA: Color32 = Color32::from_rgb(0xDF, 0xE3, 0xE9);
const CINZA_CLARO: Color32 = Color32::from_rgb(0xEE, 0xF0, 0xF3);
const AZUL_FUNDO: Color32 = Color32::from_rgb(0xE7, 0xEE, 0xFA);
const TEXTO: Color32 = Color32::from_rgb(0x1C, 0x24, 0x30);
const MUDO: Color32 = Color32::from_rgb(0x66, 0x70, 0x7D);
/// Texto apagado sobre o cinza claro (o MUDO ali fica abaixo de 4,5:1).
const MUDO_FORTE: Color32 = Color32::from_rgb(0x5B, 0x64, 0x71);
const ALTURA_LINHA: f32 = 46.0;

fn negrito(tamanho: f32) -> FontId {
    FontId::new(tamanho, FontFamily::Name(visual::NEGRITO.into()))
}

fn normal(tamanho: f32) -> FontId {
    FontId::proportional(tamanho)
}

fn cores(s: Status) -> (Color32, Color32) {
    match s {
        Status::Ok => (visual::FUNDO_VERDE, visual::VERDE),
        Status::Ressalva => (visual::FUNDO_AMBAR, visual::AMBAR),
        Status::Erro => (visual::FUNDO_VERMELHO, visual::VERMELHO),
        Status::Processando => (AZUL_FUNDO, AZUL),
        Status::Ignorado | Status::NaFila => (CINZA_CLARO, MUDO),
    }
}

fn texto_status(l: &LinhaArquivo) -> String {
    match l.status {
        Status::Ok => "✔ Pronto".into(),
        Status::Ressalva => "⚠ Conferir".into(),
        Status::Erro => "✖ Erro".into(),
        Status::Ignorado => "— Ignorado".into(),
        Status::NaFila => "Na fila".into(),
        Status::Processando if l.paginas > 0 => format!("{} de {}", l.feitas, l.paginas),
        Status::Processando => "processando".into(),
    }
}

pub(crate) fn passa(f: Filtro, s: Status) -> bool {
    match f {
        Filtro::Todos => s != Status::Ignorado,
        Filtro::Fila => s == Status::NaFila,
        Filtro::Andamento => s == Status::Processando,
        Filtro::Conferir => s == Status::Ressalva,
        Filtro::Erro => s == Status::Erro,
        Filtro::Ignorados => s == Status::Ignorado,
    }
}

/// Botão principal (azul, texto branco).
fn botao_primario(texto: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(texto)
            .family(FontFamily::Name(visual::NEGRITO.into()))
            .color(Color32::WHITE)
            .size(14.5),
    )
    .fill(AZUL)
    .corner_radius(8)
}

fn botao_leve(texto: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(texto).color(TEXTO).size(13.5))
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, visual::CINZA_BORDA))
        .corner_radius(8)
}

/// Pílula colorida desenhada direto no pintor.
fn pilula(
    p: &egui::Painter,
    esquerda: egui::Pos2,
    texto: &str,
    fundo: Color32,
    cor: Color32,
    max_largura: f32,
) {
    let galley = p.layout_job(uma_linha(texto, negrito(12.5), cor, max_largura - 18.0));
    let r = egui::Rect::from_min_size(
        esquerda - vec2(0.0, galley.size().y / 2.0 + 3.0),
        galley.size() + vec2(18.0, 6.0),
    );
    p.rect_filled(r, CornerRadius::same(99), fundo);
    p.galley(r.min + vec2(9.0, 3.0), galley, cor);
}

fn barra(p: &egui::Painter, r: egui::Rect, fracao: f32) {
    p.rect_filled(r, CornerRadius::same(99), CINZA_CLARO);
    if fracao > 0.0 {
        let mut f = r;
        f.set_width((r.width() * fracao.clamp(0.0, 1.0)).max(r.height()));
        p.rect_filled(f, CornerRadius::same(99), AZUL);
    }
}

/// Texto numa linha só, cortado com "…" quando passa de `largura`.
fn uma_linha(texto: &str, fonte: FontId, cor: Color32, largura: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(texto.to_owned(), fonte, cor);
    job.wrap = egui::text::TextWrapping::truncate_at_width(largura.max(20.0));
    job
}

/// O fim do caminho que cabe em `largura` ("…/teste/Entrada"): o começo é o que menos ajuda.
fn fim_que_cabe(ui: &egui::Ui, texto: &str, fonte: &FontId, largura: f32) -> String {
    let mede = |t: &str| {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(t.to_owned(), fonte.clone(), TEXTO)
                .size()
                .x
        })
    };
    if mede(texto) <= largura {
        return texto.to_owned();
    }
    let letras: Vec<char> = texto.chars().collect();
    for i in 1..letras.len() {
        let t: String = std::iter::once('…')
            .chain(letras[i..].iter().copied())
            .collect();
        if mede(&t) <= largura {
            return t;
        }
    }
    "…".into()
}

/// Abre o PDF no programa padrão.
fn abrir_arquivo(p: &Path) -> std::io::Result<()> {
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    c.arg(p).spawn().map(|_| ())
}

/// Abre a pasta do arquivo com ele selecionado (no Windows).
fn mostrar_na_pasta(p: &Path) -> std::io::Result<()> {
    if cfg!(windows) {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", p.display()))
            .spawn()
            .map(|_| ())
    } else {
        abrir_pasta(p.parent().unwrap_or(p))
    }
}

impl Painel {
    pub(crate) fn tela(&mut self, ui: &mut egui::Ui, rodando: bool) {
        let branco = egui::Frame::new().fill(Color32::WHITE);
        egui::Panel::top("cabecalho")
            .resizable(false)
            .frame(branco.inner_margin(Margin::symmetric(16, 10)))
            .show(ui, |ui| self.cabecalho(ui, rodando));
        egui::Panel::top("acoes")
            .resizable(false)
            .frame(
                branco
                    .inner_margin(Margin::symmetric(16, 12))
                    .stroke(Stroke::new(1.0, LINHA)),
            )
            .show(ui, |ui| self.acoes(ui, rodando));
        egui::Panel::bottom("rodape")
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(0xFA, 0xFB, 0xFC))
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0, LINHA)),
            )
            .show(ui, |ui| self.rodape(ui, rodando));
        egui::Panel::right("detalhe")
            .resizable(true)
            .default_size(340.0)
            .min_size(280.0)
            .frame(branco.inner_margin(Margin::same(16)))
            .show(ui, |ui| self.detalhe(ui));
        egui::CentralPanel::default()
            .frame(branco.inner_margin(Margin::same(0)))
            .show(ui, |ui| {
                if self.mostrar_log {
                    self.ver_log(ui);
                } else {
                    self.fila(ui);
                }
            });
    }

    fn cabecalho(&mut self, ui: &mut egui::Ui, rodando: bool) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 28.0), Sense::hover());
            simbolo_grm(ui.painter(), r);
            ui.label(
                RichText::new("OCR PDFA v2")
                    .font(negrito(16.0))
                    .color(TEXTO),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !rodando && self.diagnostico.is_some(),
                        botao_leve("⚙ Configurações"),
                    )
                    .clicked()
                {
                    self.config = Some(crate::JanelaConfig::abrir(&self.base));
                }
                let excel = if self.exportando {
                    "Exportando..."
                } else {
                    "Exportar Excel"
                };
                if ui
                    .add_enabled(!self.exportando, botao_leve(excel))
                    .clicked()
                {
                    self.exportar_excel();
                }
                if ui.add(botao_leve("Relatórios")).clicked()
                    && let Err(e) = abrir_pasta(&self.base.join("Relatorios"))
                {
                    self.aviso = Some(("Erro".into(), format!("Não foi possível abrir:\n{e}")));
                }
                let log = if self.mostrar_log {
                    "Ver fila"
                } else {
                    "Ver log"
                };
                if ui.add(botao_leve(log)).clicked() {
                    self.mostrar_log = !self.mostrar_log;
                }
                ui.add_space(8.0);
                match self.diagnostico {
                    Some(true) => {
                        ui.label(RichText::new("✔ Diagnóstico OK").color(visual::VERDE));
                    }
                    Some(false) => {
                        if ui
                            .link(
                                RichText::new("✖ Diagnóstico com problemas (ver log)")
                                    .color(visual::VERMELHO),
                            )
                            .clicked()
                        {
                            self.mostrar_log = true;
                        }
                    }
                    None => {
                        ui.label(RichText::new("verificando o ambiente...").color(MUDO));
                        ui.spinner();
                    }
                }
            });
        });
    }

    fn acoes(&mut self, ui: &mut egui::Ui, rodando: bool) {
        ui.horizontal(|ui| {
            // altura fixa: sem isso a 1ª caixa fica desalinhada (a linha cresce depois)
            ui.set_min_height(42.0);
            let largura_pastas = ((ui.available_width() - 470.0) / 2.0 - 20.0).max(140.0);
            let mut trocar = None;
            for (i, (nome, chave, valor)) in [
                ("ENTRADA", "Entrada", &self.entrada),
                ("SAÍDA", "Saida", &self.saida),
            ]
            .into_iter()
            .enumerate()
            {
                if i == 1 {
                    ui.label(RichText::new("→").color(MUDO).size(16.0));
                }
                egui::Frame::new()
                    .fill(CINZA_CLARO)
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.set_width(largura_pastas);
                        ui.horizontal(|ui| {
                            let b = egui::Button::new(
                                RichText::new("Trocar...").color(AZUL).size(12.5),
                            )
                            .fill(Color32::WHITE)
                            .stroke(Stroke::new(1.0, LINHA))
                            .corner_radius(6);
                            let largura_texto = (largura_pastas - 86.0).max(60.0);
                            ui.vertical(|ui| {
                                ui.set_width(largura_texto);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(RichText::new(nome).color(MUDO_FORTE).size(10.5));
                                let curto = fim_que_cabe(ui, valor, &normal(13.5), largura_texto);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(curto).color(TEXTO).size(13.5),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(valor);
                            });
                            if ui
                                .add_enabled(!rodando, b)
                                .on_hover_text("Escolher outra pasta (fica salvo no config.ini)")
                                .clicked()
                            {
                                trocar = Some(chave);
                            }
                        });
                    });
            }
            if let Some(chave) = trocar {
                self.trocar_pasta(chave);
            }
            ui.add_space(6.0);

            // seletor de modo: grava direto no config.ini
            egui::Frame::new()
                .fill(CINZA_CLARO)
                .corner_radius(8)
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (m, texto, dica) in [
                        (Modo::Leve, "Leve", "Mais rápido, para PCs fracos"),
                        (Modo::Normal, "Normal", "Equilíbrio entre qualidade e tempo"),
                        (Modo::Maximo, "Máximo", "PaddleOCR: lê melhor scans ruins, ~2x o tempo"),
                    ] {
                        let ativo = self.modo == m;
                        let t = RichText::new(texto).size(13.5).color(if ativo { TEXTO } else { MUDO });
                        let t = if ativo { t.font(negrito(13.5)) } else { t };
                        let b = egui::Button::new(t)
                            .fill(if ativo { Color32::WHITE } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(6)
                            .min_size(vec2(64.0, 28.0));
                        if ui.add_enabled(!rodando, b).on_hover_text(dica).clicked() && !ativo {
                            self.gravar_config("PERFORMANCE", "Modo", texto);
                            self.modo = m;
                        }
                    }
                });
            let mut pdfa = self.saida_pdfa;
            if ui
                .add_enabled(!rodando, egui::Checkbox::new(&mut pdfa, "PDF/A"))
                .on_hover_text("PDF/A-2b, para arquivamento")
                .changed()
            {
                self.gravar_config("GERAL", "OutputType", if pdfa { "pdfa" } else { "pdf" });
                self.saida_pdfa = pdfa;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tam = vec2(130.0, 36.0);
                if rodando {
                    let cancelando = self
                        .execucao
                        .as_ref()
                        .is_some_and(|e| e.cancelar.load(Ordering::Relaxed));
                    // logo depois do Iniciar, um clique duplo cairia aqui
                    let recente = self
                        .execucao
                        .as_ref()
                        .is_some_and(|e| e.desde.elapsed().as_secs_f32() < 1.0);
                    let t = if cancelando { "Cancelando..." } else { "Cancelar" };
                    let b = egui::Button::new(
                        RichText::new(t)
                            .family(FontFamily::Name(visual::NEGRITO.into()))
                            .color(visual::VERMELHO)
                            .size(14.5),
                    )
                    .fill(Color32::WHITE)
                    .stroke(Stroke::new(1.0, visual::VERMELHO))
                    .corner_radius(8)
                    .min_size(tam);
                    if ui
                        .add_enabled(!cancelando && !recente, b)
                        .on_hover_text("As páginas prontas ficam guardadas; o arquivo continua da próxima vez")
                        .clicked()
                        && let Some(e) = &self.execucao
                    {
                        e.cancelar.store(true, Ordering::Relaxed);
                        self.escrever("\nCancelando: as páginas prontas ficam guardadas e o arquivo continua da próxima vez...\n");
                    }
                } else if ui
                    .add_enabled(
                        self.diagnostico == Some(true),
                        botao_primario("Iniciar").min_size(tam),
                    )
                    .on_disabled_hover_text(match self.diagnostico {
                        None => "Aguardando a verificação do ambiente",
                        _ => "O diagnóstico encontrou problemas: clique em \"Diagnóstico com problemas\" para ver",
                    })
                    .clicked()
                {
                    self.iniciar();
                }
            });
        });
    }

    fn gravar_config(&mut self, secao: &str, chave: &str, valor: &str) {
        if let Err(e) =
            config::atualizar_arquivo(&Config::arquivo(&self.base), &[(secao, chave, valor)])
        {
            self.aviso = Some((
                "Erro".into(),
                format!("Não foi possível salvar no config.ini:\n{e:#}"),
            ));
        } else {
            self.escrever(&format!("\n{chave} = {valor} salvo no config.ini.\n"));
        }
    }

    fn fila(&mut self, ui: &mut egui::Ui) {
        let c = self.contagem();
        let andamento = self.cache.andamento;
        let todos = self.arquivos.len() - c.ignorados;
        egui::Frame::new()
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                if let Some(r) = &self.resumo {
                    if let Some(f) = faixa_resumo(ui, r) {
                        self.filtro = f;
                    }
                    ui.add_space(8.0);
                }
                ui.horizontal_top(|ui| {
                    // os filtros quebram linha na janela estreita; busca e Atualizar ficam à direita
                    ui.allocate_ui(vec2((ui.available_width() - 270.0).max(200.0), 0.0), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (f, texto) in [
                                (Filtro::Todos, format!("Todos {todos}")),
                                (Filtro::Fila, format!("Na fila {}", c.na_fila)),
                                (Filtro::Andamento, format!("Em andamento {andamento}")),
                                (Filtro::Conferir, format!("⚠ Conferir {}", c.ressalvas)),
                                (Filtro::Erro, format!("✖ Erro {}", c.erros)),
                                (Filtro::Ignorados, format!("Ignorados {}", c.ignorados)),
                            ] {
                                if f == Filtro::Ignorados && c.ignorados == 0 && self.filtro != f {
                                    continue;
                                }
                                let ativo = self.filtro == f;
                                let t = RichText::new(texto).size(13.0).color(if ativo {
                                    AZUL
                                } else {
                                    TEXTO
                                });
                                let b = egui::Button::new(if ativo {
                                    t.font(negrito(13.0))
                                } else {
                                    t
                                })
                                .fill(if ativo { AZUL_FUNDO } else { Color32::WHITE })
                                .stroke(Stroke::new(1.0, if ativo { AZUL } else { LINHA }))
                                .corner_radius(99);
                                if ui.add(b).clicked() {
                                    self.filtro = f;
                                }
                            }
                        });
                    });
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 26.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.busca)
                                    .hint_text("Buscar arquivo...")
                                    .desired_width(150.0),
                            );
                            let t = if self.lendo_fila {
                                "lendo..."
                            } else {
                                "↻ Atualizar"
                            };
                            if ui
                                .add_enabled(
                                    self.execucao.is_none() && !self.lendo_fila,
                                    botao_leve(t),
                                )
                                .on_hover_text("Ler de novo os PDFs da pasta Entrada")
                                .clicked()
                            {
                                self.carregar_fila();
                            }
                        },
                    );
                });
            });

        // cabeçalho da tabela
        let largura = ui.available_width();
        let colunas = Colunas::new(largura);
        let (r, _) = ui.allocate_exact_size(vec2(largura, 30.0), Sense::hover());
        let p = ui.painter();
        p.hline(r.x_range(), r.top(), Stroke::new(1.0, LINHA));
        p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, LINHA));
        for (x, t) in [
            (colunas.nome, "Arquivo"),
            (colunas.paginas, "Páginas"),
            (colunas.barra, "Progresso"),
            (colunas.situacao, "Situação"),
        ] {
            p.text(
                egui::pos2(r.left() + x, r.center().y),
                Align2::LEFT_CENTER,
                t,
                negrito(12.0),
                MUDO,
            );
        }

        // filtro, busca e grupos vêm prontos do cache (recalculado só quando algo muda)
        self.atualizar_cache();
        let visiveis = std::mem::take(&mut self.cache.visiveis);
        if visiveis.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                let t = if self.lendo_fila {
                    "Lendo a pasta Entrada..."
                } else if self.arquivos.is_empty() {
                    "Nenhum PDF na pasta Entrada. Coloque os arquivos lá ou clique em Trocar para escolher outra pasta."
                } else {
                    "Nenhum arquivo neste filtro."
                };
                ui.label(RichText::new(t).color(MUDO).size(14.0));
            });
            self.cache.visiveis = visiveis;
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("fila")
            .auto_shrink([false, false])
            .show_rows(ui, ALTURA_LINHA, visiveis.len(), |ui, faixa| {
                for item in &visiveis[faixa] {
                    match item {
                        Item::Arquivo(i) => {
                            let sel = self.selecionado == Some(*i);
                            if linha(ui, &self.arquivos[*i], &colunas, sel).clicked() {
                                self.selecionado = Some(*i);
                            }
                        }
                        Item::Pasta {
                            primeiro,
                            arquivos,
                            paginas,
                        } => {
                            let nome = &self.arquivos[*primeiro].pasta;
                            let recolhida = self.recolhidas.contains(nome);
                            if cabecalho_pasta(ui, nome, *arquivos, *paginas, recolhida).clicked() {
                                if !self.recolhidas.remove(nome) {
                                    self.recolhidas.insert(nome.clone());
                                }
                                self.versao = self.versao.wrapping_add(1);
                            }
                        }
                    }
                }
            });
        // devolve a lista ao cache (nada a recalcula entre o take e aqui)
        self.cache.visiveis = visiveis;
    }

    fn ver_log(&self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(rotulo("Log de Verificação"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(botao_leve("Copiar"))
                            .on_hover_text("Copiar o log da tela (o completo fica em Logs)")
                            .clicked()
                        {
                            let texto: Vec<&str> = self.log.iter().map(String::as_str).collect();
                            ui.ctx().copy_text(texto.join("\n"));
                        }
                    });
                });
                ui.add_space(4.0);
                // só as linhas visíveis são desenhadas: antes o log inteiro (até
                // 200 mil caracteres) era refeito a cada quadro
                let fonte = FontId::monospace(12.0);
                let altura = ui.ctx().fonts_mut(|f| f.row_height(&fonte));
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::both()
                    .id_salt("log")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show_rows(ui, altura, self.log.len(), |ui, faixa| {
                        for linha in self.log.range(faixa) {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(linha)
                                        .font(fonte.clone())
                                        .color(Color32::BLACK),
                                )
                                .extend(),
                            );
                        }
                    });
            });
    }

    fn detalhe(&mut self, ui: &mut egui::Ui) {
        let Some(l) = self.selecionado.and_then(|i| self.arquivos.get(i)) else {
            ui.label(RichText::new("Detalhes").font(negrito(15.0)).color(TEXTO));
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Clique num arquivo da fila para ver o que conferir e abrir o PDF pronto.",
                )
                .color(MUDO),
            );
            return;
        };
        let caminho = Path::new(&l.nome);
        let nome = caminho
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| l.nome.clone());
        ui.add(egui::Label::new(RichText::new(&nome).font(negrito(16.0)).color(TEXTO)).wrap());
        let (fundo, cor) = cores(l.status);
        let situacao = match l.status {
            Status::Ok => "Pronto, nada a conferir",
            Status::Ressalva => "Gravado, com algo a conferir",
            Status::Erro => "Não foi processado (ficou na Entrada)",
            Status::Processando => "Processando",
            Status::Ignorado => "Ignorado nesta execução",
            Status::NaFila => "Na fila: será processado ao clicar em Iniciar",
        };
        let paginas = if l.paginas > 0 {
            format!(
                "{} página{} · ",
                l.paginas,
                if l.paginas == 1 { "" } else { "s" }
            )
        } else {
            String::new()
        };
        ui.label(RichText::new(format!("{paginas}{situacao}")).color(cor));
        ui.add_space(10.0);

        let (problemas, notas): (Vec<&String>, Vec<&String>) =
            l.detalhes.iter().partition(|d| !d.starts_with("nota: "));
        if !problemas.is_empty() {
            let titulo = match l.status {
                Status::Erro => "✖ MOTIVO",
                Status::Ignorado => "MOTIVO",
                _ => "⚠ O QUE CONFERIR",
            };
            caixa(ui, titulo, fundo, cor, |ui| {
                for d in &problemas {
                    ui.add(egui::Label::new(RichText::new(format!("• {d}")).color(TEXTO)).wrap());
                }
            });
        }
        if !notas.is_empty() {
            caixa(ui, "NOTAS", Color32::WHITE, MUDO, |ui| {
                for d in &notas {
                    let d = d.trim_start_matches("nota: ");
                    ui.add(egui::Label::new(RichText::new(format!("• {d}")).color(TEXTO)).wrap());
                }
            });
        }
        // com erro não há saída: o que interessa é o original, que ficou na Entrada
        let erro = l.status == Status::Erro;
        let destino = if erro {
            Path::new(&self.entrada).join(&l.nome)
        } else {
            l.destino.clone()
        };
        let existe = destino.is_file() && (erro || l.status != Status::NaFila);
        let titulo = if erro {
            "ARQUIVO ORIGINAL"
        } else {
            "ARQUIVO DE SAÍDA"
        };
        caixa(ui, titulo, Color32::WHITE, MUDO, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(destino.display().to_string())
                        .color(TEXTO)
                        .size(12.5),
                )
                .wrap(),
            );
            if existe && !erro && !matches!(l.status, Status::Ignorado | Status::NaFila) {
                ui.label(
                    RichText::new("metadados e data do original mantidos")
                        .color(MUDO)
                        .size(12.5),
                );
            }
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if !erro
                && ui.add_enabled(existe, botao_leve("Abrir PDF")).clicked()
                && let Err(e) = abrir_arquivo(&destino)
            {
                self.aviso = Some(("Erro".into(), format!("Não foi possível abrir:\n{e}")));
            }
            if ui
                .add_enabled(existe, botao_leve("Mostrar na pasta"))
                .clicked()
                && let Err(e) = mostrar_na_pasta(&destino)
            {
                self.aviso = Some(("Erro".into(), format!("Não foi possível abrir:\n{e}")));
            }
        });
    }

    fn rodape(&self, ui: &mut egui::Ui, rodando: bool) {
        let p = &self.progresso;
        let c = self.cache.contagem;
        ui.horizontal(|ui| {
            let largura = (ui.available_width() - 440.0).max(240.0);
            ui.vertical(|ui| {
                ui.set_width(largura);
                ui.horizontal(|ui| {
                    let fracao = if p.total > 0 {
                        p.feitas as f32 / p.total as f32
                    } else {
                        0.0
                    };
                    let texto = if p.total > 0 {
                        format!(
                            "{} de {} páginas · {:.0}%",
                            p.feitas,
                            p.total,
                            fracao * 100.0
                        )
                    } else if rodando {
                        "analisando...".into()
                    } else if c.na_fila > 0 {
                        format!(
                            "{} na fila · {}",
                            plural(c.na_fila, "arquivo", "arquivos"),
                            plural(c.paginas_na_fila, "página", "páginas")
                        )
                    } else {
                        "parado".into()
                    };
                    ui.label(RichText::new(texto).font(negrito(13.0)).color(TEXTO));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut partes = Vec::new();
                        if let Some(i) = p.inicio
                            && p.total > 0
                        {
                            let (vel, resto) = lote::ritmo(
                                p.fim
                                    .unwrap_or_else(Instant::now)
                                    .duration_since(i)
                                    .as_secs_f64(),
                                p.feitas,
                                p.total,
                            );
                            if p.feitas > 0 {
                                partes.push(format!("{vel:.0} pág./min"));
                            }
                            if let Some(r) = resto.filter(|_| rodando) {
                                partes.push(format!("faltam ~{}", lote::formatar_tempo(r)));
                            }
                        }
                        ui.label(RichText::new(partes.join(" · ")).color(MUDO).size(13.0));
                    });
                });
                let (r, _) = ui.allocate_exact_size(vec2(largura, 8.0), Sense::hover());
                let fracao = if p.total > 0 {
                    p.feitas as f32 / p.total as f32
                } else {
                    0.0
                };
                barra(ui.painter(), r, fracao);
            });
            ui.add_space(16.0);
            let na_fila = self.cache.andamento;
            for (t, cor) in [
                (format!("✔ {} prontos", c.ok), visual::VERDE),
                (format!("⚠ {} conferir", c.ressalvas), visual::AMBAR),
                (format!("✖ {} erro", c.erros), visual::VERMELHO),
                (format!("◌ {na_fila} em andamento"), MUDO),
            ] {
                ui.label(RichText::new(t).color(cor).size(13.0));
            }
        });
    }
}

/// Cabeçalho de grupo: "📁 Contratos › 2024 · 3 arquivos · 45 páginas". Clicar
/// recolhe ou abre a pasta.
fn cabecalho_pasta(
    ui: &mut egui::Ui,
    nome: &str,
    arquivos: usize,
    paginas: usize,
    recolhida: bool,
) -> egui::Response {
    let largura = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(largura, ALTURA_LINHA), Sense::click());
    let p = ui.painter_at(r);
    p.rect_filled(
        r.shrink2(vec2(0.0, 0.0)),
        0.0,
        if resp.hovered() {
            Color32::from_rgb(0xEC, 0xEF, 0xF4)
        } else {
            Color32::from_rgb(0xF4, 0xF6, 0xF9)
        },
    );
    p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, LINHA));
    let seta = if recolhida { "▶" } else { "▼" };
    let nome_leitor = if nome.is_empty() { "Entrada" } else { nome };
    let titulo = if nome.is_empty() {
        "Entrada".to_owned()
    } else {
        format!("Entrada › {}", nome.replace(['\\', '/'], " › "))
    };
    p.text(
        egui::pos2(r.left() + 16.0, r.center().y),
        Align2::LEFT_CENTER,
        seta,
        normal(11.0),
        MUDO,
    );
    // ícone de pasta desenhado (a fonte padrão não tem o emoji)
    let x = r.left() + 34.0;
    let y = r.center().y;
    let cor_pasta = Color32::from_rgb(0xE0, 0xA9, 0x3B);
    p.rect_filled(
        egui::Rect::from_min_size(egui::pos2(x, y - 7.0), vec2(8.0, 4.0)),
        CornerRadius::same(1),
        cor_pasta,
    );
    p.rect_filled(
        egui::Rect::from_min_size(egui::pos2(x, y - 5.0), vec2(18.0, 12.0)),
        CornerRadius::same(2),
        cor_pasta,
    );
    let galley = p.layout_no_wrap(titulo, negrito(13.5), TEXTO);
    let largura_titulo = galley.size().x;
    p.galley(
        egui::pos2(x + 26.0, y - galley.size().y / 2.0),
        galley,
        TEXTO,
    );
    p.text(
        egui::pos2(x + 38.0 + largura_titulo, r.center().y),
        Align2::LEFT_CENTER,
        format!(
            "{} · {}",
            plural(arquivos, "arquivo", "arquivos"),
            plural(paginas, "página", "páginas")
        ),
        normal(12.5),
        MUDO,
    );
    if resp.has_focus() {
        p.rect_stroke(
            r.shrink(1.0),
            0.0,
            Stroke::new(2.0, AZUL),
            egui::StrokeKind::Inside,
        );
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!(
                "Pasta {nome_leitor}, {arquivos} arquivos, {}",
                if recolhida { "recolhida" } else { "aberta" }
            ),
        )
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// "1 página", "2 páginas".
fn plural(n: usize, um: &str, varios: &str) -> String {
    format!("{n} {}", if n == 1 { um } else { varios })
}

/// Posição (x) de cada coluna da fila, proporcional à largura.
struct Colunas {
    nome: f32,
    paginas: f32,
    barra: f32,
    situacao: f32,
    largura_barra: f32,
}

impl Colunas {
    fn new(largura: f32) -> Self {
        Self {
            nome: 16.0,
            paginas: largura * 0.46,
            barra: largura * 0.56,
            situacao: largura * 0.56 + (largura * 0.18).min(160.0) + 20.0,
            largura_barra: (largura * 0.18).min(160.0),
        }
    }
}

fn linha(ui: &mut egui::Ui, l: &LinhaArquivo, c: &Colunas, selecionada: bool) -> egui::Response {
    let largura = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(largura, ALTURA_LINHA), Sense::click());
    let p = ui.painter_at(r);
    if selecionada {
        p.rect_filled(r, 0.0, AZUL_FUNDO);
    } else if resp.hovered() {
        p.rect_filled(r, 0.0, Color32::from_rgb(0xF8, 0xFA, 0xFC));
    }
    p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, LINHA));

    let nome = l.arquivo.as_str();
    let pasta = if l.pasta.is_empty() {
        "Entrada"
    } else {
        l.pasta.as_str()
    };
    let col_nome = egui::Rect::from_min_max(
        r.min + vec2(c.nome, 0.0),
        egui::pos2(r.left() + c.paginas - 12.0, r.bottom()),
    );
    let g = p.layout_job(uma_linha(nome, negrito(13.5), TEXTO, col_nome.width()));
    let cortado = g.elided;
    p.galley(col_nome.min + vec2(0.0, 7.0), g, TEXTO);
    p.galley(
        col_nome.min + vec2(0.0, 26.0),
        p.layout_job(uma_linha(pasta, normal(11.5), MUDO, col_nome.width())),
        MUDO,
    );
    let meio = r.center().y;
    p.text(
        egui::pos2(r.left() + c.paginas, meio),
        Align2::LEFT_CENTER,
        if l.paginas > 0 {
            l.paginas.to_string()
        } else {
            "?".into()
        },
        normal(13.5),
        MUDO,
    );
    let fracao = match l.status {
        Status::Ok | Status::Ressalva => 1.0,
        _ if l.paginas > 0 => l.feitas as f32 / l.paginas as f32,
        _ => 0.0,
    };
    barra(
        &p,
        egui::Rect::from_min_size(
            egui::pos2(r.left() + c.barra, meio - 3.0),
            vec2(c.largura_barra, 6.0),
        ),
        fracao,
    );
    let (fundo, cor) = cores(l.status);
    let mut texto = texto_status(l);
    if l.status == Status::Erro
        && let Some(d) = l.detalhes.first()
    {
        // o motivo curto na própria pílula; o corte (…) é medido na largura que sobra
        texto = format!("✖ {d}");
    }
    pilula(
        &p,
        egui::pos2(r.left() + c.situacao, meio),
        &texto,
        fundo,
        cor,
        r.width() - c.situacao - 12.0,
    );
    if resp.has_focus() {
        p.rect_stroke(
            r.shrink(1.0),
            0.0,
            Stroke::new(2.0, AZUL),
            egui::StrokeKind::Inside,
        );
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            selecionada,
            format!("{nome}, {}", texto_status(l)),
        )
    });
    let resp = if cortado {
        resp.on_hover_text(nome)
    } else {
        resp
    };
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn caixa(
    ui: &mut egui::Ui,
    titulo: &str,
    fundo: Color32,
    cor: Color32,
    conteudo: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(fundo)
        .stroke(Stroke::new(
            1.0,
            if fundo == Color32::WHITE { LINHA } else { cor },
        ))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(titulo).font(negrito(11.5)).color(cor));
            ui.add_space(2.0);
            conteudo(ui);
        });
    ui.add_space(10.0);
}

/// Faixa colorida com o resultado do lote: verde (tudo certo), âmbar (conferir)
/// ou vermelha (erros).
fn faixa_resumo(ui: &mut egui::Ui, r: &ResumoFinal) -> Option<Filtro> {
    let c: Contagem = r.contagem;
    let mut escolhido = None;
    let (fundo, cor, conselho) = if r.erro_fatal.is_some() || c.erros > 0 {
        (
            visual::FUNDO_VERMELHO,
            visual::VERMELHO,
            "Há arquivos com erro: eles ficaram na Entrada.",
        )
    } else if c.ressalvas > 0 {
        (
            visual::FUNDO_AMBAR,
            visual::AMBAR,
            "Os arquivos foram gravados, mas alguns pedem conferência.",
        )
    } else {
        (
            visual::FUNDO_VERDE,
            visual::VERDE,
            "Tudo certo: nada a conferir.",
        )
    };
    egui::Frame::new()
        .fill(fundo)
        .stroke(Stroke::new(1.0, cor))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let tempo = if r.tempo.is_empty() {
                String::new()
            } else {
                format!(" em {}", r.tempo)
            };
            ui.label(
                RichText::new(format!(
                    "{}{tempo}: {} prontos · {} para conferir · {} com erro · {} ignorados",
                    r.titulo, c.ok, c.ressalvas, c.erros, c.ignorados
                ))
                .font(negrito(13.5))
                .color(cor),
            );
            match &r.erro_fatal {
                Some(e) => ui.label(
                    RichText::new(format!("{e} (detalhes em Logs\\erro_execucao.log)"))
                        .color(TEXTO),
                ),
                None => ui.label(RichText::new(conselho).color(TEXTO)),
            };
            // atalhos para os filtros: com milhares de arquivos a linha pode estar longe
            ui.horizontal(|ui| {
                if c.erros > 0
                    && ui
                        .link(
                            RichText::new(format!(
                                "Ver {} com erro",
                                plural(c.erros, "arquivo", "arquivos")
                            ))
                            .color(visual::VERMELHO),
                        )
                        .clicked()
                {
                    escolhido = Some(Filtro::Erro);
                }
                if c.ressalvas > 0
                    && ui
                        .link(
                            RichText::new(format!(
                                "Ver {} para conferir",
                                plural(c.ressalvas, "arquivo", "arquivos")
                            ))
                            .color(visual::AMBAR),
                        )
                        .clicked()
                {
                    escolhido = Some(Filtro::Conferir);
                }
            });
        });
    escolhido
}

/// Símbolo GRM (folhas, em vermelho), na geometria de assets/logo-grm.png
/// (ferramentas/desenhar_logo.py gera o .ico com os mesmos retângulos).
fn simbolo_grm(p: &egui::Painter, r: egui::Rect) {
    // retângulos (x0, y0, x1, y1) em px da imagem original
    const FOLHAS: [(f32, f32, f32, f32); 7] = [
        (1422.0, 91.0, 1500.0, 96.0),
        (1495.0, 91.0, 1500.0, 184.0),
        (1409.0, 103.0, 1487.0, 108.0),
        (1482.0, 103.0, 1487.0, 196.0),
        (1422.0, 124.0, 1471.0, 129.0),
        (1422.0, 140.0, 1471.0, 145.0),
        (1422.0, 155.0, 1471.0, 160.0),
    ];
    let (x0, y0, w, h) = (1409.0, 91.0, 1500.0 - 1409.0, 196.0 - 91.0);
    let esc = (r.width() / w).min(r.height() / h);
    let o = r.center() - vec2(w * esc / 2.0, h * esc / 2.0);
    for (a, b, c, d) in FOLHAS {
        let q = egui::Rect::from_min_max(
            o + vec2((a - x0) * esc, (b - y0) * esc),
            o + vec2((c - x0) * esc, (d - y0) * esc),
        );
        p.rect_filled(q, 0.0, Color32::from_rgb(0xB2, 0x27, 0x39));
    }
}
