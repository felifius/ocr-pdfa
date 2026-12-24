//! Tela "Recado": à esquerda o programa fala numa frase, com as escolhas dentro
//! dela, e fica o botão principal; à direita, os problemas agrupados por motivo.

use std::path::Path;
use std::sync::atomic::Ordering;

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, Margin, Popup, RichText, Sense, Stroke,
    vec2,
};
use ocr_pdfa_core::config::Modo;
use ocr_pdfa_core::lote::{self, Acao};

use crate::fila::{abrir_pasta_ou_avisar, barra, milhar, negrito, normal, plural, uma_linha};
use crate::visual::{self, COR, COR_CLARA, COR_ESCURA, LINHA, MUDO, TEXTO};
use crate::{Aba, LinhaArquivo, Painel, Status};

/// Motivo que a tela conhece: pedaço do aviso do programa, título e o que fazer.
pub(crate) struct Causa {
    trecho: &'static str,
    titulo: &'static str,
    pub(crate) fazer: &'static str,
    erro: bool,
}

const fn causa(
    erro: bool,
    trecho: &'static str,
    titulo: &'static str,
    fazer: &'static str,
) -> Causa {
    Causa {
        trecho,
        titulo,
        fazer,
        erro,
    }
}

/// Erros primeiro. O trecho vazio de cada grupo pega o que não casou com nenhum outro.
pub(crate) static CAUSAS: [Causa; 14] = [
    causa(
        true,
        "protegido por senha",
        "Protegido por senha",
        "Salve uma cópia sem senha por cima do original, na Entrada, e inicie de novo.",
    ),
    causa(
        true,
        "não é um PDF válido",
        "PDF inválido ou corrompido",
        "Tente abrir o original. Se não abrir, digitalize de novo e troque o arquivo na Entrada.",
    ),
    causa(
        true,
        "não foi possível ler o arquivo",
        "Não foi possível ler",
        "Veja se o arquivo está aberto em outro programa. Feche e inicie de novo.",
    ),
    causa(
        true,
        "proteção não suportada",
        "Proteção não suportada",
        "Salve uma cópia sem proteção por cima do original, na Entrada, e inicie de novo.",
    ),
    causa(
        true,
        "OCR falhou em todas as páginas",
        "Nenhuma página lida",
        "Abra o original e veja se as páginas estão legíveis. Se estiverem, inicie de novo com a qualidade Máximo.",
    ),
    causa(
        true,
        "",
        "Outros erros",
        "Veja o aviso de cada arquivo. O original continua na Entrada.",
    ),
    causa(
        false,
        "ficou sem texto",
        "Página sem texto",
        "A imagem da página está no PDF, mas a busca não acha o texto dela. Veja se dá para ler a página.",
    ),
    causa(
        false,
        "fonte não incorporada",
        "Fonte não incorporada",
        "O PDF abre e a busca funciona, mas ele não passa num validador de PDF/A. Se precisar que passe, gere o original de novo com as fontes incorporadas.",
    ),
    causa(
        false,
        "anexo(s) dentro do PDF",
        "Anexos dentro do PDF",
        "O PDF abre e a busca funciona. Para passar num validador de PDF/A, tire os anexos e guarde-os à parte.",
    ),
    causa(
        false,
        "oculta(s)",
        "Anotação escondida",
        "Abra o PDF num editor e mostre ou apague a anotação, se ele precisar passar num validador de PDF/A.",
    ),
    causa(
        false,
        "perfil de cor",
        "Perfil de cor diferente",
        "O PDF abre e a busca funciona, mas pode não passar num validador de PDF/A.",
    ),
    causa(
        false,
        "PDF/A",
        "Não ficou em PDF/A",
        "O PDF foi gravado como PDF comum e a busca funciona. Veja o aviso de cada arquivo.",
    ),
    causa(
        false,
        "para o Backup",
        "Original fora do Backup",
        "O PDF pronto está na Saída. Mova o original da Entrada para o Backup.",
    ),
    causa(
        false,
        "",
        "Outros avisos",
        "O PDF foi gravado. Veja o aviso de cada arquivo.",
    ),
];

/// Posição em `CAUSAS` do motivo deste aviso.
pub(crate) fn causa_do(status: Status, aviso: &str) -> usize {
    let erro = status == Status::Erro;
    CAUSAS
        .iter()
        .position(|c| c.erro == erro && aviso.contains(c.trecho))
        .unwrap_or(CAUSAS.len() - 1)
}

/// Arquivos com o mesmo motivo (um arquivo com dois avisos entra nos dois grupos).
pub(crate) struct Grupo {
    causa: usize,
    /// (arquivo, detalhe) em `Painel::arquivos`.
    itens: Vec<(usize, usize)>,
    /// Todos com o mesmo aviso: ele aparece uma vez, no grupo, e não em cada linha.
    mesmo_aviso: bool,
}

/// Agrupa os erros e avisos por motivo, na ordem de `CAUSAS`.
pub(crate) fn agrupar(arquivos: &[LinhaArquivo], ordem: &[usize]) -> Vec<Grupo> {
    let mut grupos: Vec<Grupo> = (0..CAUSAS.len())
        .map(|causa| Grupo {
            causa,
            itens: Vec::new(),
            mesmo_aviso: true,
        })
        .collect();
    for &i in ordem {
        let l = &arquivos[i];
        if !matches!(l.status, Status::Erro | Status::Ressalva) {
            continue;
        }
        for (d, aviso) in l.detalhes.iter().enumerate() {
            if aviso.starts_with("nota: ") {
                continue;
            }
            let g = &mut grupos[causa_do(l.status, aviso)];
            match g.itens.first() {
                // duas páginas sem texto no mesmo arquivo: uma linha só
                _ if g.itens.last().is_some_and(|u| u.0 == i) => {
                    g.mesmo_aviso = false;
                    continue;
                }
                Some(&(a, b)) if arquivos[a].detalhes[b] != *aviso => g.mesmo_aviso = false,
                _ => {}
            }
            g.itens.push((i, d));
        }
    }
    grupos.retain(|g| !g.itens.is_empty());
    grupos
}

/// O que um trecho clicável da frase faz.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Alvo {
    Entrada,
    Saida,
    Qualidade,
    Tipo,
    Resolver,
}

enum Peca {
    Texto(String),
    Link(String, Alvo),
}

fn t(s: impl Into<String>) -> Peca {
    Peca::Texto(s.into())
}

/// Escreve a frase quebrando linha por palavra, com os trechos clicáveis no meio do
/// texto. A pontuação logo depois de um trecho nunca vai sozinha para a outra linha.
fn frase(
    ui: &mut egui::Ui,
    id: &str,
    pecas: &[Peca],
    fonte: &FontId,
) -> Vec<(Alvo, egui::Response)> {
    struct Pedaco {
        texto: String,
        alvo: Option<Alvo>,
        espaco_antes: bool,
    }
    let mut pedacos: Vec<Pedaco> = Vec::new();
    let mut espaco = false;
    for p in pecas {
        match p {
            Peca::Texto(s) => {
                for (n, palavra) in s.split(' ').enumerate() {
                    espaco |= n > 0;
                    if !palavra.is_empty() {
                        pedacos.push(Pedaco {
                            texto: palavra.to_owned(),
                            alvo: None,
                            espaco_antes: espaco,
                        });
                        espaco = false;
                    }
                }
            }
            Peca::Link(s, alvo) => {
                pedacos.push(Pedaco {
                    texto: s.clone(),
                    alvo: Some(*alvo),
                    espaco_antes: espaco,
                });
                espaco = false;
            }
        }
    }
    let largura = ui.available_width();
    let menu = |a: Option<Alvo>| matches!(a, Some(Alvo::Qualidade | Alvo::Tipo));
    let seta = fonte.size * 0.75;
    let galleys: Vec<_> = pedacos
        .iter()
        .map(|p| {
            let g = ui.painter().layout_job(uma_linha(
                &p.texto,
                fonte.clone(),
                Color32::WHITE,
                largura - if menu(p.alvo) { seta } else { 0.0 },
            ));
            let w = g.size().x + if menu(p.alvo) { seta } else { 0.0 };
            (g, w)
        })
        .collect();
    let (altura, branco) = (fonte.size * 1.42, fonte.size * 0.26);
    let mut pos = Vec::with_capacity(pedacos.len());
    let (mut x, mut y, mut i) = (0.0_f32, 0.0_f32, 0);
    while i < pedacos.len() {
        // a palavra e o que vem colado nela
        let mut fim = i + 1;
        while fim < pedacos.len() && !pedacos[fim].espaco_antes {
            fim += 1;
        }
        let w: f32 = galleys[i..fim].iter().map(|g| g.1).sum();
        if x > 0.0 {
            x += branco;
            if x + w > largura {
                (x, y) = (0.0, y + altura);
            }
        }
        for g in &galleys[i..fim] {
            pos.push(vec2(x, y));
            x += g.1;
        }
        i = fim;
    }
    let (r, resposta) = ui.allocate_exact_size(vec2(largura, y + altura), Sense::hover());
    let inteiro: String = pecas
        .iter()
        .map(|p| match p {
            Peca::Texto(s) | Peca::Link(s, _) => s.as_str(),
        })
        .collect();
    resposta.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, inteiro.clone()));
    let mut links = Vec::new();
    for (n, ((p, (g, w)), d)) in pedacos.iter().zip(galleys).zip(pos).enumerate() {
        let canto = r.min + d;
        let alto = g.size().y;
        if let Some(alvo) = p.alvo {
            let area = egui::Rect::from_min_size(canto, vec2(w, altura));
            let resp = ui.interact(area, ui.scope_id().with((id, n)), Sense::click());
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(area, 3.0, COR_ESCURA);
            }
            if resp.has_focus() {
                ui.painter().rect_stroke(
                    area,
                    3.0,
                    Stroke::new(2.0, Color32::WHITE),
                    egui::StrokeKind::Outside,
                );
            }
            ui.painter().hline(
                area.x_range(),
                canto.y + alto + 1.0,
                Stroke::new(
                    2.0,
                    if resp.hovered() {
                        Color32::WHITE
                    } else {
                        COR_CLARA
                    },
                ),
            );
            if menu(p.alvo) {
                let c = egui::pos2(area.right() - seta * 0.38, canto.y + alto * 0.56);
                let m = seta * 0.26;
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        c + vec2(-m, -m * 0.6),
                        c + vec2(m, -m * 0.6),
                        c + vec2(0.0, m * 0.8),
                    ],
                    Color32::WHITE,
                    Stroke::NONE,
                ));
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, p.texto.clone())
            });
            links.push((alvo, resp.on_hover_cursor(egui::CursorIcon::PointingHand)));
        }
        ui.painter().galley(canto, g, Color32::WHITE);
    }
    links
}

/// Último nome do caminho ("D:\Lote\Entrada" vira "Entrada"); o caminho todo fica na
/// dica. A pasta padrão se chama "Saida", sem acento, só no disco.
fn nome_curto(caminho: &str) -> String {
    match Path::new(caminho).file_name() {
        Some(n) if n == "Saida" => "Saída".into(),
        Some(n) => n.to_string_lossy().into_owned(),
        None => caminho.to_owned(),
    }
}

impl Painel {
    /// As frases do momento: (principal, complemento).
    fn falas(&self, rodando: bool) -> (Vec<Vec<Peca>>, Vec<Vec<Peca>>) {
        let c = self.cache.contagem;
        let entrada = || Peca::Link(nome_curto(&self.entrada), Alvo::Entrada);
        let saida = || Peca::Link(nome_curto(&self.saida), Alvo::Saida);
        let arquivos = |n| plural(n, "arquivo", "arquivos");
        let problemas = || {
            let mut v = Vec::new();
            if c.erros > 0 {
                v.push(vec![
                    Peca::Link(arquivos(c.erros), Alvo::Resolver),
                    t(" com erro."),
                ]);
            }
            if c.ressalvas > 0 {
                v.push(vec![
                    Peca::Link(arquivos(c.ressalvas), Alvo::Resolver),
                    t(" para conferir."),
                ]);
            }
            v
        };
        let prontos = || {
            let mut s = format!(
                "{} na pasta {}",
                plural(c.ok, "arquivo pronto", "arquivos prontos"),
                nome_curto(&self.saida)
            );
            if c.ignorados > 0 {
                s += &format!(" e {}", plural(c.ignorados, "ignorado", "ignorados"));
            }
            s + "."
        };

        if rodando {
            if self.cancelando() {
                let texto = if self.fechar_ao_terminar {
                    "Fechando: aguardando as páginas em andamento terminarem."
                } else {
                    "As páginas prontas ficam guardadas e o arquivo continua da próxima vez."
                };
                return (vec![vec![t("Cancelando…")]], vec![vec![t(texto)]]);
            }
            let p = &self.progresso;
            let Some(inicio) = p.inicio.filter(|_| p.total > 0) else {
                return (vec![vec![t("Analisando os arquivos…")]], Vec::new());
            };
            let (vel, resto) = lote::ritmo(inicio.elapsed().as_secs_f64(), p.feitas, p.total);
            let titulo = match resto {
                Some(r) => format!("Faltam ~{}.", lote::formatar_tempo(r)),
                None if p.feitas == 0 => "Começando a ler…".into(),
                None => "Terminando…".into(),
            };
            let mut linha = vec![t(format!(
                "{} de {}",
                milhar(p.feitas),
                plural(p.total, "página", "páginas")
            ))];
            if p.feitas > 0 {
                linha.push(t(format!(", {} por minuto", milhar(vel.round() as usize))));
            }
            linha.push(t(". "));
            let mut partes = Vec::new();
            if c.erros > 0 {
                partes.push(format!("{} com erro", milhar(c.erros)));
            }
            if c.ressalvas > 0 {
                partes.push(format!("{} para conferir", milhar(c.ressalvas)));
            }
            if partes.is_empty() {
                linha.push(t("Nenhum problema até agora."));
            } else {
                linha.push(t("Até agora, "));
                linha.push(Peca::Link(partes.join(" e "), Alvo::Resolver));
                linha.push(t("."));
            }
            return (vec![vec![t(titulo)]], vec![linha]);
        }

        if let Some(r) = &self.resumo {
            if let Some(e) = &r.erro_fatal {
                return (
                    vec![vec![t("O processamento parou.")]],
                    vec![
                        vec![t(format!("{e}. Detalhes em Logs\\erro_execucao.log."))],
                        vec![t(prontos())],
                    ],
                );
            }
            let mut titulo = problemas();
            let mut resto = Vec::new();
            if r.cancelado {
                titulo.insert(0, vec![t("Cancelado.")]);
                resto.push(vec![t(format!(
                    "{} na Entrada. Os interrompidos vão continuar da página onde pararam.",
                    plural(c.na_fila, "arquivo ficou", "arquivos ficaram")
                ))]);
            } else if titulo.is_empty() {
                titulo.push(vec![t("Tudo certo: nada a conferir.")]);
            }
            let quando = if r.tempo.is_empty() || r.cancelado {
                String::new()
            } else {
                format!("Concluído em {}. ", r.tempo)
            };
            let erro = if c.erros > 0 {
                " Os que deram erro ficaram na Entrada."
            } else {
                ""
            };
            resto.push(vec![t(format!("{quando}{}{erro}", prontos()))]);
            return (titulo, resto);
        }

        if self.diagnostico == Some(false) {
            let mut resto: Vec<Vec<Peca>> = self
                .diag_erros
                .iter()
                .map(|e| vec![t(format!("{e}."))])
                .collect();
            resto.push(vec![
                t("Se o problema for numa pasta, escolha outra: "),
                entrada(),
                t(" ou "),
                saida(),
                t("."),
            ]);
            return (vec![vec![t("Ainda não dá para iniciar.")]], resto);
        }
        if self.lendo_fila && self.arquivos.is_empty() {
            return (
                vec![vec![t("Lendo a pasta "), entrada(), t("…")]],
                Vec::new(),
            );
        }
        if self.arquivos.is_empty() {
            return (
                vec![vec![t("Nenhum PDF na pasta "), entrada(), t(".")]],
                vec![vec![t(
                    "Coloque os arquivos lá e clique em Atualizar, ou clique no nome da pasta para escolher outra.",
                )]],
            );
        }
        let quanto = format!(
            "{} de {} da pasta ",
            plural(c.paginas_na_fila, "página", "páginas"),
            arquivos(c.na_fila)
        );
        let mut f = Vec::new();
        match self.acao {
            Acao::Ocr => f.extend([
                t(format!("Vou ler {quanto}")),
                entrada(),
                t(", com qualidade "),
                Peca::Link(nome_modo(self.modo).into(), Alvo::Qualidade),
                t(", e gravar em "),
                Peca::Link(
                    if self.saida_pdfa { "PDF/A" } else { "PDF" }.into(),
                    Alvo::Tipo,
                ),
                t(" na pasta "),
            ]),
            Acao::SomentePdfa => f.extend([
                t(format!("Vou converter para PDF/A, sem OCR, {quanto}")),
                entrada(),
                t(" e gravar na pasta "),
            ]),
            Acao::RemoverPdfa => f.extend([
                t(format!(
                    "Vou remover a marcação PDF/A de {} da pasta ",
                    arquivos(c.na_fila)
                )),
                entrada(),
                t(" e gravar na pasta "),
            ]),
        }
        f.extend([saida(), t(".")]);
        let resto = if self.acao == Acao::Ocr {
            Vec::new()
        } else {
            vec![vec![t("Para voltar a fazer OCR, mude em Configurações.")]]
        };
        (vec![f], resto)
    }

    pub(crate) fn cancelando(&self) -> bool {
        self.execucao
            .as_ref()
            .is_some_and(|e| e.cancelar.load(Ordering::Relaxed))
    }

    /// Coluna vermelha: a frase, o andamento e o botão principal.
    pub(crate) fn recado(&mut self, ui: &mut egui::Ui, rodando: bool) {
        let largo = ui.available_width() > 320.0;
        let nada = egui::Frame::new();
        egui::Panel::bottom("botao")
            .resizable(false)
            .show_separator_line(false)
            .frame(nada.inner_margin(Margin {
                top: 14,
                ..Margin::ZERO
            }))
            .show(ui, |ui| {
                ui.vertical_centered_justified(|ui| self.botao_principal(ui, rodando));
            });
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(36.0, 38.0), Sense::hover());
            ui.painter().rect_filled(r, 4.0, Color32::WHITE);
            crate::fila::simbolo_grm(ui.painter(), r.shrink(6.0));
            ui.label(
                RichText::new("OCR PDFA v2")
                    .font(negrito(15.5))
                    .color(Color32::WHITE),
            );
        });
        ui.add_space(if largo { 28.0 } else { 14.0 });

        let (principal, resto) = self.falas(rodando);
        let (grande, pequena) = if largo { (28.0, 16.5) } else { (22.0, 15.0) };
        let mut links = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("fala")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, f) in principal.iter().enumerate() {
                    links.extend(frase(ui, &format!("p{i}"), f, &negrito(grande)));
                }
                for (i, f) in resto.iter().enumerate() {
                    ui.add_space(12.0);
                    links.extend(frase(ui, &format!("r{i}"), f, &normal(pequena)));
                }
                let p = &self.progresso;
                if rodando && p.total > 0 {
                    ui.add_space(20.0);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(99), Color32::WHITE);
                    barra(
                        ui.painter(),
                        r.shrink(2.0),
                        p.feitas as f32 / p.total as f32,
                        Color32::WHITE,
                    );
                }
            });

        for (alvo, resp) in links {
            let resp = match alvo {
                Alvo::Entrada => resp.on_hover_text(format!(
                    "{}\nClique para escolher outra pasta",
                    self.entrada
                )),
                Alvo::Saida => {
                    resp.on_hover_text(format!("{}\nClique para escolher outra pasta", self.saida))
                }
                _ => resp,
            };
            match alvo {
                Alvo::Entrada if resp.clicked() => self.trocar_pasta("Entrada"),
                Alvo::Saida if resp.clicked() => self.trocar_pasta("Saida"),
                Alvo::Resolver if resp.clicked() => {
                    self.aba = Some(Aba::Resolver);
                    self.mostrar_log = false;
                }
                // os menus gravam direto no config.ini
                Alvo::Qualidade => {
                    Popup::menu(&resp).show(|ui| {
                        for (m, dica) in [
                            (Modo::Leve, "Mais rápido, para PCs fracos"),
                            (Modo::Normal, "Equilíbrio entre qualidade e tempo"),
                            (
                                Modo::Maximo,
                                "PaddleOCR: lê melhor scans ruins, ~2x o tempo",
                            ),
                        ] {
                            let nome = nome_modo(m);
                            let texto = format!("{nome}: {dica}");
                            if ui.selectable_label(self.modo == m, texto).clicked()
                                && self.modo != m
                                && self.gravar_config("PERFORMANCE", "Modo", nome)
                            {
                                self.modo = m;
                            }
                        }
                    });
                }
                Alvo::Tipo => {
                    Popup::menu(&resp).show(|ui| {
                        for (pdfa, valor, texto) in [
                            (true, "pdfa", "PDF/A: PDF/A-2b, para arquivamento"),
                            (false, "pdf", "PDF: comum"),
                        ] {
                            if ui
                                .selectable_label(self.saida_pdfa == pdfa, texto)
                                .clicked()
                                && self.saida_pdfa != pdfa
                                && self.gravar_config("GERAL", "OutputType", valor)
                            {
                                self.saida_pdfa = pdfa;
                            }
                        }
                    });
                }
                _ => {}
            }
        }
    }

    fn botao_principal(&mut self, ui: &mut egui::Ui, rodando: bool) {
        let tam = vec2(ui.available_width(), 44.0);
        // desligado: as cores abaixo já mostram; o esmaecer do egui deixaria ilegível
        ui.visuals_mut().disabled_alpha = 1.0;
        let pronto = self.diagnostico == Some(true);
        let botao = |texto: &str, cheio: bool| {
            let (fundo, cor) = if cheio && pronto {
                (Color32::WHITE, COR)
            } else if cheio {
                (COR_ESCURA, COR_CLARA)
            } else {
                (Color32::TRANSPARENT, Color32::WHITE)
            };
            egui::Button::new(RichText::new(texto).font(negrito(16.0)).color(cor))
                .fill(fundo)
                .stroke(Stroke::new(
                    2.0,
                    if cheio && !pronto {
                        COR_ESCURA
                    } else {
                        Color32::WHITE
                    },
                ))
                .corner_radius(6)
                .min_size(tam)
        };
        if rodando {
            let cancelando = self.cancelando();
            // logo depois do Iniciar, um clique duplo cairia aqui
            let recente = self
                .execucao
                .as_ref()
                .is_some_and(|e| e.desde.elapsed().as_secs_f32() < 1.0);
            let texto = if cancelando {
                "Cancelando…"
            } else {
                "Cancelar"
            };
            if ui
                .add_enabled(!cancelando && !recente, botao(texto, false))
                .on_hover_text(
                    "As páginas prontas ficam guardadas; o arquivo continua da próxima vez",
                )
                .clicked()
                && let Some(e) = &self.execucao
            {
                e.cancelar.store(true, Ordering::Relaxed);
                self.escrever("\nCancelando: as páginas prontas ficam guardadas e o arquivo continua da próxima vez...\n");
            }
            return;
        }
        let c = self.cache.contagem;
        if let Some(r) = &self.resumo {
            // nada mais a processar: abrir a Saída vira o botão principal
            let acabou = r.erro_fatal.is_none() && c.erros == 0 && c.na_fila == 0;
            if ui.add(botao("Abrir pasta Saída", acabou)).clicked() {
                abrir_pasta_ou_avisar(&mut self.aviso, Path::new(&self.saida));
            }
            if acabou {
                return;
            }
            ui.add_space(4.0);
        }
        let texto = if self.resumo.is_some() {
            "Iniciar de novo"
        } else {
            "Iniciar"
        };
        if ui
            .add_enabled(pronto, botao(texto, true))
            .on_disabled_hover_text(match self.diagnostico {
                None => "Aguardando a verificação do ambiente",
                _ => "O diagnóstico encontrou problemas",
            })
            .clicked()
        {
            self.iniciar();
        }
    }

    /// Aba "Agora": o que está sendo lido e os últimos que saíram.
    pub(crate) fn agora(&mut self, ui: &mut egui::Ui) {
        let titulo = |ui: &mut egui::Ui, s: &str| {
            ui.label(RichText::new(s).font(negrito(18.0)).color(TEXTO));
            ui.add_space(4.0);
        };
        titulo(ui, "Lendo agora");
        if self.cache.lendo.is_empty() {
            ui.label(RichText::new("Preparando o próximo arquivo…").color(MUDO));
        }
        for &i in &self.cache.lendo {
            let l = &self.arquivos[i];
            let (r, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            let p = ui.painter_at(r);
            let conta = if l.paginas > 0 {
                format!(
                    "{} de {}",
                    milhar(l.feitas),
                    plural(l.paginas, "página", "páginas")
                )
            } else {
                "processando".into()
            };
            let g = p.layout_no_wrap(conta.clone(), normal(13.0), MUDO);
            let largura = r.width() - g.size().x - 16.0;
            p.galley(egui::pos2(r.right() - g.size().x, r.top() + 14.0), g, MUDO);
            let pos = r.min + vec2(0.0, 5.0);
            crate::fila::nome_no_meio(&p, &l.arquivo, negrito(13.5), pos, largura);
            p.galley(
                r.min + vec2(0.0, 24.0),
                p.layout_job(uma_linha(
                    &crate::fila::nome_pasta(&l.pasta),
                    normal(12.0),
                    MUDO,
                    largura,
                )),
                MUDO,
            );
            let b = egui::Rect::from_min_size(r.min + vec2(0.0, 45.0), vec2(r.width(), 6.0));
            let f = if l.paginas > 0 {
                l.feitas as f32 / l.paginas as f32
            } else {
                0.0
            };
            barra(&p, b, f, visual::CINZA_CLARO);
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Label,
                    true,
                    format!("{}, {conta}", l.arquivo),
                )
            });
        }
        if self.recentes.is_empty() {
            return;
        }
        ui.add_space(22.0);
        titulo(ui, "Acabaram de sair");
        let mut ver = None;
        for &i in &self.recentes {
            if crate::fila::linha(ui, &self.arquivos[i], false, 0.0).clicked() {
                ver = Some(i);
            }
        }
        if let Some(i) = ver {
            self.ver_na_lista(i);
        }
    }

    /// Aba "Para resolver": um bloco por motivo, com o que fazer e os arquivos.
    pub(crate) fn resolver(&mut self, ui: &mut egui::Ui) {
        const POUCOS: usize = 4;
        const MAIS: usize = 60;
        let mut ver = None;
        let mut abrir_pdf = None;
        let mut mostrar = None;
        for g in &self.cache.grupos {
            let causa = &CAUSAS[g.causa];
            let (fundo, cor, tipo) = if causa.erro {
                (visual::FUNDO_VERMELHO, visual::VERMELHO, "✖ Erro")
            } else {
                (visual::FUNDO_AMBAR, visual::AMBAR, "⚠ Conferir")
            };
            egui::Frame::new()
                .fill(fundo)
                .corner_radius(4)
                .inner_margin(Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    ui.label(RichText::new(tipo).font(negrito(12.5)).color(cor))
                });
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "{}: {}",
                        causa.titulo,
                        plural(g.itens.len(), "arquivo", "arquivos")
                    ))
                    .font(negrito(18.0))
                    .color(TEXTO),
                )
                .wrap(),
            );
            ui.add(egui::Label::new(RichText::new(causa.fazer).color(TEXTO).size(14.0)).wrap());
            if g.mesmo_aviso {
                let (a, d) = g.itens[0];
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Aviso do programa: {}",
                            self.arquivos[a].detalhes[d]
                        ))
                        .color(MUDO),
                    )
                    .wrap(),
                );
            }
            ui.add_space(4.0);
            let limite = *self.abertos.get(&g.causa).unwrap_or(&POUCOS);
            for &(a, d) in g.itens.iter().take(limite) {
                let l = &self.arquivos[a];
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.cursor().top(),
                    Stroke::new(1.0, LINHA),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(38.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(visual::botao("Mostrar na pasta")).clicked() {
                            mostrar = Some(a);
                        }
                        if !causa.erro && ui.add(visual::botao("Abrir PDF")).clicked() {
                            abrir_pdf = Some(a);
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            let w = ui.available_width();
                            let job = uma_linha(&l.arquivo, negrito(13.5), TEXTO, w);
                            let nome = ui
                                .add(egui::Label::new(job).sense(Sense::click()))
                                .on_hover_text(format!("{}\nClique para ver os detalhes", l.nome))
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if nome.clicked() {
                                ver = Some(a);
                            }
                            let mut sub = crate::fila::nome_pasta(&l.pasta);
                            if !g.mesmo_aviso {
                                sub += &format!(": {}", l.detalhes[d]);
                            }
                            ui.add(
                                egui::Label::new(RichText::new(sub).color(MUDO).size(12.5)).wrap(),
                            );
                        });
                    });
                });
                ui.add_space(4.0);
            }
            let faltam = g.itens.len().saturating_sub(limite);
            if faltam > 0
                && ui
                    .add(visual::botao(&format!("Mostrar mais {}", faltam.min(MAIS))))
                    .clicked()
            {
                self.abertos.insert(g.causa, limite + MAIS);
            }
            ui.add_space(24.0);
        }
        if let Some(i) = ver {
            self.ver_na_lista(i);
        }
        if let Some(i) = abrir_pdf {
            self.abrir_pdf(i);
        }
        if let Some(i) = mostrar {
            self.mostrar_arquivo(i);
        }
    }
}

pub(crate) fn nome_modo(m: Modo) -> &'static str {
    match m {
        Modo::Leve => "Leve",
        Modo::Normal => "Normal",
        Modo::Maximo => "Máximo",
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::path::PathBuf;

    fn arq(nome: &str, status: Status, detalhes: &[&str]) -> LinhaArquivo {
        let mut l = LinhaArquivo::nova(nome.into(), 1, status, PathBuf::new());
        l.detalhes = detalhes.iter().map(|d| d.to_string()).collect();
        l
    }

    #[test]
    fn agrupa_por_motivo() {
        let a = [
            arq("a.pdf", Status::Erro, &["o PDF é protegido por senha"]),
            arq("b.pdf", Status::Erro, &["lendo b.pdf: algo novo"]),
            arq(
                "c.pdf",
                Status::Ressalva,
                &[
                    "página 2 ficou sem texto: x",
                    "página 5 ficou sem texto: x",
                    "fonte não incorporada: Arial (PDF/A exige fontes incorporadas)",
                    "nota: não conta",
                ],
            ),
            arq("d.pdf", Status::Erro, &["o PDF é protegido por senha"]),
            arq("e.pdf", Status::Ok, &["nota: não conta"]),
            arq(
                "f.pdf",
                Status::Ressalva,
                &["não foi possível mover o original para o Backup"],
            ),
        ];
        let g = agrupar(&a, &[0, 1, 2, 3, 4, 5]);
        let v: Vec<_> = g
            .iter()
            .map(|g| (CAUSAS[g.causa].titulo, g.itens.len(), g.mesmo_aviso))
            .collect();
        assert_eq!(
            v,
            [
                ("Protegido por senha", 2, true),
                ("Outros erros", 1, true),
                ("Página sem texto", 1, false),
                ("Fonte não incorporada", 1, true),
                ("Original fora do Backup", 1, true),
            ]
        );
    }
}
