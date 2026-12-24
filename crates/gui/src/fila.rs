//! Lado direito da tela: barra de comandos, abas, lista de arquivos por pasta,
//! detalhes do arquivo escolhido e log. O lado esquerdo está em `recado.rs`.

use std::path::Path;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText,
    Sense, Stroke, vec2,
};
use ocr_pdfa_core::config::{self, Config};

use crate::recado::{CAUSAS, causa_do};
use crate::visual::{self, AZUL, CINZA_CLARO, COR, LINHA, MUDO, SELECAO, TEXTO, botao, rotulo};
use crate::{Aba, Contagem, Filtro, Item, LinhaArquivo, Painel, Status, abrir_pasta};

const ALTURA_LINHA: f32 = 38.0;

pub(crate) fn negrito(tamanho: f32) -> FontId {
    FontId::new(tamanho, FontFamily::Name(visual::NEGRITO.into()))
}

pub(crate) fn normal(tamanho: f32) -> FontId {
    FontId::proportional(tamanho)
}

/// "389.974"
pub(crate) fn milhar(n: usize) -> String {
    let d = n.to_string();
    let mut s = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            s.push('.');
        }
        s.push(c);
    }
    s
}

/// "Contratos › 2024"; vazio = a própria Entrada.
pub(crate) fn nome_pasta(pasta: &str) -> String {
    if pasta.is_empty() {
        "Entrada".into()
    } else {
        pasta.replace(['\\', '/'], " › ")
    }
}

/// Abre a pasta no Explorer; se não der, deixa o motivo na caixa de aviso.
pub(crate) fn abrir_pasta_ou_avisar(aviso: &mut Option<(String, String)>, p: &Path) {
    if let Err(e) = abrir_pasta(p) {
        *aviso = Some(("Erro".into(), format!("Não foi possível abrir:\n{e}")));
    }
}

fn cores(s: Status) -> (Color32, Color32) {
    match s {
        Status::Ok => (visual::FUNDO_VERDE, visual::VERDE),
        Status::Ressalva => (visual::FUNDO_AMBAR, visual::AMBAR),
        Status::Erro => (visual::FUNDO_VERMELHO, visual::VERMELHO),
        Status::Processando => (CINZA_CLARO, AZUL),
        Status::Ignorado | Status::NaFila => (CINZA_CLARO, MUDO),
    }
}

fn texto_status(s: Status) -> &'static str {
    match s {
        Status::Ok => "✔ Pronto",
        Status::Ressalva => "⚠ Conferir",
        Status::Erro => "✖ Erro",
        Status::Ignorado => "Ignorado",
        Status::NaFila => "Na fila",
        Status::Processando => "Lendo",
    }
}

pub(crate) fn passa(f: Filtro, s: Status) -> bool {
    match f {
        Filtro::Todos => s != Status::Ignorado,
        Filtro::Fila => s == Status::NaFila,
        Filtro::Andamento => s == Status::Processando,
        Filtro::Prontos => s == Status::Ok,
        Filtro::Conferir => s == Status::Ressalva,
        Filtro::Erro => s == Status::Erro,
        Filtro::Ignorados => s == Status::Ignorado,
    }
}

/// Barra de andamento: azul = página lida.
pub(crate) fn barra(p: &egui::Painter, r: egui::Rect, fracao: f32, fundo: Color32) {
    p.rect_filled(r, CornerRadius::same(99), fundo);
    if fracao > 0.0 {
        let mut f = r;
        f.set_width((r.width() * fracao.clamp(0.0, 1.0)).max(r.height()));
        p.rect_filled(f, CornerRadius::same(99), AZUL);
    }
}

/// Texto numa linha só, cortado com "…" quando passa de `largura`.
pub(crate) fn uma_linha(
    texto: &str,
    fonte: FontId,
    cor: Color32,
    largura: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(texto.to_owned(), fonte, cor);
    job.wrap = egui::text::TextWrapping::truncate_at_width(largura.max(20.0));
    job
}

/// Nome de arquivo numa linha só. Quando não cabe, corta no meio: é no fim que ficam o
/// número e a data que diferenciam um arquivo do outro. Devolve se cortou.
pub(crate) fn nome_no_meio(
    p: &egui::Painter,
    texto: &str,
    fonte: FontId,
    pos: egui::Pos2,
    largura: f32,
) -> bool {
    let g = p.layout_job(uma_linha(texto, fonte.clone(), TEXTO, largura));
    if !g.elided {
        p.galley(pos, g, TEXTO);
        return false;
    }
    let corte = texto.char_indices().rev().nth(11).map_or(0, |(i, _)| i);
    let fim = p.layout_no_wrap(texto[corte..].to_owned(), fonte.clone(), TEXTO);
    let inicio = p.layout_job(uma_linha(
        &texto[..corte],
        fonte,
        TEXTO,
        largura - fim.size().x,
    ));
    let x = pos.x + inicio.size().x;
    p.galley(pos, inicio, TEXTO);
    p.galley(egui::pos2(x, pos.y), fim, TEXTO);
    true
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
        let (largura, margem) = if ui.available_width() >= 1100.0 {
            (430.0, 28)
        } else {
            (330.0, 20)
        };
        egui::Panel::left("recado")
            .resizable(false)
            .exact_size(largura)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(COR)
                    .inner_margin(Margin::same(margem)),
            )
            .show(ui, |ui| self.recado(ui, rodando));
        // o Iniciar, ali à esquerda, tira linhas da lista: sem refazer o cache, o lado
        // direito usaria posições que não existem mais neste mesmo quadro
        self.atualizar_cache();
        egui::Panel::top("comandos")
            .resizable(false)
            .show_separator_line(false)
            .frame(branco.inner_margin(Margin::symmetric(14, 9)))
            .show(ui, |ui| self.comandos(ui, rodando));
        if self.mostrar_log {
            egui::CentralPanel::default()
                .frame(branco)
                .show(ui, |ui| self.ver_log(ui));
            return;
        }
        egui::Panel::top("abas")
            .resizable(false)
            .show_separator_line(false)
            .frame(branco.inner_margin(Margin::symmetric(22, 0)))
            .show(ui, |ui| self.abas(ui, rodando));
        match self.aba_atual(rodando) {
            Aba::Todos => {
                if self.selecionado.is_some() {
                    egui::Panel::bottom("detalhe")
                        .resizable(true)
                        .default_size(230.0)
                        .size_range(120.0..=320.0)
                        .frame(branco.inner_margin(Margin::symmetric(22, 12)))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("detalhe")
                                .auto_shrink([false, false])
                                .show(ui, |ui| self.detalhe(ui));
                        });
                }
                egui::CentralPanel::default()
                    .frame(branco)
                    .show(ui, |ui| self.fila(ui));
            }
            aba => {
                egui::CentralPanel::default().frame(branco).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(aba)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .inner_margin(Margin::symmetric(22, 18))
                                .show(ui, |ui| match aba {
                                    Aba::Agora => self.agora(ui),
                                    _ => self.resolver(ui),
                                });
                        });
                });
            }
        }
    }

    /// Sem escolha (ou com a aba escolhida fora de hora): o que importa no momento.
    fn aba_atual(&self, rodando: bool) -> Aba {
        let ha_problema = !self.cache.grupos.is_empty();
        match self.aba {
            Some(Aba::Agora) if rodando => Aba::Agora,
            Some(Aba::Resolver) if ha_problema => Aba::Resolver,
            Some(Aba::Todos) => Aba::Todos,
            _ if rodando => Aba::Agora,
            _ if ha_problema => Aba::Resolver,
            _ => Aba::Todos,
        }
    }

    /// Abre o arquivo na aba "Todos os arquivos", com os detalhes embaixo.
    pub(crate) fn ver_na_lista(&mut self, i: usize) {
        self.aba = Some(Aba::Todos);
        self.selecionado = Some(i);
        self.filtro = Filtro::Todos;
        self.busca.clear();
        let pasta = self.arquivos[i].pasta.clone();
        if self.recolhidas.remove(&pasta) {
            self.mudou();
        }
        self.rolar_ate = Some(i);
    }

    fn comandos(&mut self, ui: &mut egui::Ui, rodando: bool) {
        let leve = |s: &str| {
            egui::Button::new(RichText::new(s).color(TEXTO).size(13.5))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .corner_radius(5)
                .min_size(vec2(0.0, 28.0))
        };
        let curto = ui.available_width() < 600.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if ui
                .add_enabled(
                    !rodando && self.diagnostico.is_some(),
                    leve("Configurações"),
                )
                .clicked()
            {
                self.config = Some(crate::JanelaConfig::abrir(&self.base));
            }
            let excel = if self.exportando {
                "Exportando…"
            } else {
                "Exportar Excel"
            };
            if ui.add_enabled(!self.exportando, leve(excel)).clicked() {
                self.exportar_excel();
            }
            if ui.add(leve("Relatórios")).clicked() {
                abrir_pasta_ou_avisar(&mut self.aviso, &self.base.join("Relatorios"));
            }
            let log = if self.mostrar_log {
                "Fechar log"
            } else {
                "Ver log"
            };
            if ui.add(leve(log)).clicked() {
                self.mostrar_log = !self.mostrar_log;
            }
            ui.add_space(6.0);
            match self.diagnostico {
                Some(true) => {
                    ui.label(RichText::new("✔ Diagnóstico OK").color(visual::VERDE));
                }
                Some(false) => {
                    let texto = if curto {
                        "✖ Diagnóstico"
                    } else {
                        "✖ Diagnóstico com problemas"
                    };
                    let b = egui::Button::new(
                        RichText::new(texto)
                            .font(negrito(13.0))
                            .color(visual::VERMELHO),
                    )
                    .fill(visual::FUNDO_VERMELHO)
                    .stroke(Stroke::NONE)
                    .corner_radius(5)
                    .min_size(vec2(0.0, 28.0));
                    if ui.add(b).on_hover_text("Ver no log").clicked() {
                        self.mostrar_log = true;
                    }
                }
                None => {
                    ui.label(RichText::new("verificando…").color(MUDO));
                    ui.spinner();
                }
            }
        });
    }

    fn abas(&mut self, ui: &mut egui::Ui, rodando: bool) {
        let atual = self.aba_atual(rodando);
        let ha_problema = !self.cache.grupos.is_empty();
        ui.horizontal(|ui| {
            ui.set_min_height(38.0);
            ui.spacing_mut().item_spacing.x = 20.0;
            let todos = if rodando || self.resumo.is_some() {
                "Todos os arquivos"
            } else {
                "O que está na Entrada"
            };
            for (aba, texto, mostra) in [
                (Aba::Agora, "Agora", rodando),
                (Aba::Resolver, "Para resolver", ha_problema),
                (Aba::Todos, todos, true),
            ] {
                if !mostra {
                    continue;
                }
                let ativa = aba == atual;
                let (fonte, cor) = if ativa {
                    (negrito(15.0), TEXTO)
                } else {
                    (normal(15.0), MUDO)
                };
                let g = ui.painter().layout_no_wrap(texto.into(), fonte, cor);
                let (r, resp) = ui.allocate_exact_size(vec2(g.size().x, 38.0), Sense::click());
                ui.painter().galley(
                    egui::pos2(r.left(), r.center().y - g.size().y / 2.0),
                    g,
                    cor,
                );
                if ativa || resp.hovered() {
                    let cor = if ativa { TEXTO } else { LINHA };
                    ui.painter()
                        .hline(r.x_range(), r.bottom() - 1.5, Stroke::new(3.0, cor));
                }
                contorno_foco(ui.painter(), r, &resp);
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, ativa, texto)
                });
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.aba = Some(aba);
                }
            }
            if !rodando {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let t = if self.lendo_fila {
                        "Lendo…"
                    } else {
                        "↻ Atualizar"
                    };
                    if ui
                        .add_enabled(!self.lendo_fila, botao(t))
                        .on_hover_text("Ler de novo os PDFs da pasta Entrada")
                        .clicked()
                    {
                        self.carregar_fila();
                    }
                });
            }
        });
        let r = ui.max_rect();
        ui.painter().hline(
            r.x_range().expand(22.0),
            ui.min_rect().bottom(),
            Stroke::new(1.0, LINHA),
        );
    }

    /// Devolve se gravou.
    pub(crate) fn gravar_config(&mut self, secao: &str, chave: &str, valor: &str) -> bool {
        match config::atualizar_arquivo(&Config::arquivo(&self.base), &[(secao, chave, valor)]) {
            Ok(()) => {
                self.escrever(&format!("\n{chave} = {valor} salvo no config.ini.\n"));
                true
            }
            Err(e) => {
                self.aviso = Some((
                    "Erro".into(),
                    format!("Não foi possível salvar no config.ini:\n{e:#}"),
                ));
                false
            }
        }
    }

    fn filtros(&mut self, ui: &mut egui::Ui) {
        let c: Contagem = self.contagem();
        egui::Frame::new()
            .inner_margin(Margin::symmetric(22, 9))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let opcoes = [
                        (Filtro::Fila, "Na fila", c.na_fila),
                        (Filtro::Andamento, "Em andamento", self.cache.lendo.len()),
                        (Filtro::Prontos, "Prontos", c.ok),
                        (Filtro::Conferir, "Conferir", c.ressalvas),
                        (Filtro::Erro, "Com erro", c.erros),
                        (Filtro::Ignorados, "Ignorados", c.ignorados),
                    ];
                    // com uma situação só, filtrar não muda nada
                    if self.filtro != Filtro::Todos || opcoes.iter().filter(|o| o.2 > 0).count() > 1
                    {
                        let atual = opcoes
                            .iter()
                            .find(|o| o.0 == self.filtro)
                            .map_or("Mostrar todos", |o| o.1);
                        egui::ComboBox::from_id_salt("filtro")
                            .width(140.0)
                            .selected_text(atual)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.filtro,
                                    Filtro::Todos,
                                    "Mostrar todos",
                                );
                                for (f, texto, n) in opcoes {
                                    if n > 0 {
                                        ui.selectable_value(
                                            &mut self.filtro,
                                            f,
                                            format!("{texto} ({})", milhar(n)),
                                        );
                                    }
                                }
                            });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.busca)
                                .hint_text("Buscar arquivo…")
                                .desired_width(190.0),
                        );
                    });
                });
            });
        let r = ui.max_rect();
        ui.painter()
            .hline(r.x_range(), ui.cursor().top(), Stroke::new(1.0, LINHA));
    }

    fn fila(&mut self, ui: &mut egui::Ui) {
        if !self.arquivos.is_empty() {
            self.filtros(ui);
        }
        // filtro, busca e grupos vêm prontos do cache (recalculado só quando algo muda)
        self.atualizar_cache();
        let visiveis = std::mem::take(&mut self.cache.visiveis);
        if visiveis.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                let t = if self.lendo_fila {
                    "Lendo a pasta Entrada…"
                } else if self.arquivos.is_empty() {
                    "Nenhum PDF na pasta Entrada."
                } else {
                    "Nenhum arquivo neste filtro."
                };
                ui.label(RichText::new(t).color(MUDO).size(14.0));
            });
            self.cache.visiveis = visiveis;
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::vertical()
            .id_salt("fila")
            .auto_shrink([false, false]);
        if let Some(i) = self.rolar_ate.take()
            && let Some(n) = visiveis
                .iter()
                .position(|v| matches!(v, Item::Arquivo(j) if *j == i))
        {
            area = area.vertical_scroll_offset((n as f32 - 2.0).max(0.0) * ALTURA_LINHA);
        }
        area.show_rows(ui, ALTURA_LINHA, visiveis.len(), |ui, faixa| {
            for item in &visiveis[faixa] {
                match item {
                    Item::Arquivo(i) => {
                        let sel = self.selecionado == Some(*i);
                        if linha(ui, &self.arquivos[*i], sel, 22.0).clicked() {
                            self.selecionado = if sel { None } else { Some(*i) };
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
            .inner_margin(Margin::symmetric(22, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(rotulo("Log de Verificação").size(16.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(botao("Copiar"))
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

    /// Onde está o PDF deste arquivo. Com erro não há saída: é o original, na Entrada.
    fn local(&self, i: usize) -> std::path::PathBuf {
        let l = &self.arquivos[i];
        if l.status == Status::Erro {
            Path::new(&self.entrada).join(&l.nome)
        } else {
            l.destino.clone()
        }
    }

    pub(crate) fn abrir_pdf(&mut self, i: usize) {
        if let Err(e) = abrir_arquivo(&self.local(i)) {
            self.aviso = Some(("Erro".into(), format!("Não foi possível abrir:\n{e}")));
        }
    }

    pub(crate) fn mostrar_arquivo(&mut self, i: usize) {
        if let Err(e) = mostrar_na_pasta(&self.local(i)) {
            self.aviso = Some(("Erro".into(), format!("Não foi possível abrir:\n{e}")));
        }
    }

    fn detalhe(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.selecionado.filter(|&i| i < self.arquivos.len()) else {
            return;
        };
        let l = &self.arquivos[i];
        let mut fechar = false;
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            fechar = ui.add(botao("Fechar").min_size(vec2(0.0, 0.0))).clicked();
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&l.arquivo).font(negrito(15.5)).color(TEXTO))
                        .wrap(),
                );
            });
        });
        let (fundo, cor) = cores(l.status);
        let situacao = match l.status {
            Status::Ok => "Pronto, nada a conferir",
            Status::Ressalva => "Gravado, com algo a conferir",
            Status::Erro => "Não foi processado (ficou na Entrada)",
            Status::Processando => "Processando",
            Status::Ignorado => "Ignorado nesta execução",
            Status::NaFila if self.resumo.is_some() => "Ficou na Entrada, para a próxima vez",
            Status::NaFila => "Na fila: será processado ao clicar em Iniciar",
        };
        ui.label(RichText::new(situacao).color(cor));
        ui.add_space(6.0);

        let (notas, problemas): (Vec<&String>, Vec<&String>) =
            l.detalhes.iter().partition(|d| d.starts_with("nota: "));
        for d in problemas {
            let ignorado = match d.as_str() {
                "IGNORADO_OK" => Some(
                    "Já foi processado antes. Para refazer, ligue \"Refazer OCR\" nas Configurações.",
                ),
                "IGNORADO_MAX_TENTATIVAS" => {
                    Some("Falhou o número máximo de vezes (MaxTentativas, no config.ini).")
                }
                _ => None,
            };
            egui::Frame::new()
                .fill(fundo)
                .corner_radius(6)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(RichText::new(d).font(negrito(13.5)).color(TEXTO)).wrap(),
                    );
                    let fazer = match l.status {
                        Status::Erro | Status::Ressalva => {
                            Some(CAUSAS[causa_do(l.status, d)].fazer)
                        }
                        _ => ignorado,
                    };
                    if let Some(f) = fazer {
                        ui.add(egui::Label::new(RichText::new(f).color(TEXTO)).wrap());
                    }
                });
        }
        let erro = l.status == Status::Erro;
        let destino = self.local(i);
        let existe = destino.is_file() && !matches!(l.status, Status::NaFila | Status::Processando);
        let (mut abrir, mut mostrar) = (false, false);
        ui.horizontal(|ui| {
            if !erro {
                abrir = ui.add_enabled(existe, botao("Abrir PDF")).clicked();
            }
            mostrar = ui.add_enabled(existe, botao("Mostrar na pasta")).clicked();
        });
        let onde = if erro { "Original" } else { "Saída" };
        ui.add(
            egui::Label::new(RichText::new(format!("{onde}: {}", destino.display())).color(TEXTO))
                .wrap(),
        );
        if existe && !erro && l.status != Status::Ignorado {
            ui.label(RichText::new("Metadados e data do original mantidos.").color(MUDO));
        }
        for n in notas {
            let n = n.trim_start_matches("nota: ");
            ui.add(egui::Label::new(RichText::new(format!("Nota: {n}")).color(MUDO)).wrap());
        }
        if abrir {
            self.abrir_pdf(i);
        }
        if mostrar {
            self.mostrar_arquivo(i);
        }
        if fechar {
            self.selecionado = None;
        }
    }
}

fn contorno_foco(p: &egui::Painter, r: egui::Rect, resp: &egui::Response) {
    if resp.has_focus() {
        p.rect_stroke(
            r.shrink(1.0),
            0.0,
            Stroke::new(2.0, TEXTO),
            egui::StrokeKind::Inside,
        );
    }
}

/// Cabeçalho de grupo: "Contratos › 2024   3 arquivos, 45 páginas". Clicar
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
    let fundo = if resp.hovered() {
        SELECAO
    } else {
        Color32::from_rgb(0xF3, 0xF4, 0xF6)
    };
    p.rect_filled(r, 0.0, fundo);
    p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, LINHA));
    let y = r.center().y;
    p.text(
        egui::pos2(r.left() + 22.0, y),
        Align2::LEFT_CENTER,
        if recolhida { "▶" } else { "▼" },
        normal(11.0),
        MUDO,
    );
    let conta = p.text(
        egui::pos2(r.right() - 22.0, y),
        Align2::RIGHT_CENTER,
        format!(
            "{}, {}",
            plural(arquivos, "arquivo", "arquivos"),
            plural(paginas, "página", "páginas")
        ),
        normal(13.0),
        MUDO,
    );
    let titulo = nome_pasta(nome);
    let cabe = conta.left() - 16.0 - r.left() - 46.0;
    let g = p.layout_job(uma_linha(&titulo, negrito(13.5), TEXTO, cabe));
    let cortado = g.elided;
    p.galley(egui::pos2(r.left() + 46.0, y - g.size().y / 2.0), g, TEXTO);
    contorno_foco(&p, r, &resp);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!(
                "Pasta {titulo}, {arquivos} arquivos, {}",
                if recolhida { "recolhida" } else { "aberta" }
            ),
        )
    });
    let resp = if cortado {
        resp.on_hover_text(&titulo)
    } else {
        resp
    };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "1 página", "2 páginas".
pub(crate) fn plural(n: usize, um: &str, varios: &str) -> String {
    format!("{} {}", milhar(n), if n == 1 { um } else { varios })
}

/// Uma linha da lista: nome, páginas e situação. `recuo` = margem dos dois lados.
pub(crate) fn linha(
    ui: &mut egui::Ui,
    l: &LinhaArquivo,
    selecionada: bool,
    recuo: f32,
) -> egui::Response {
    let largura = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(largura, ALTURA_LINHA), Sense::click());
    let p = ui.painter_at(r);
    if selecionada {
        p.rect_filled(r, 0.0, SELECAO);
        p.rect_filled(r.with_max_x(r.left() + 4.0), 0.0, TEXTO);
    } else if resp.hovered() {
        p.rect_filled(r, 0.0, Color32::from_rgb(0xF5, 0xF6, 0xF8));
    }
    p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, LINHA));

    let meio = r.center().y;
    // na lista por pasta o nome fica recuado sob o cabeçalho
    let nome_x = if recuo > 0.0 { recuo + 24.0 } else { 0.0 };
    let situacao_x = r.right() - recuo - 86.0;
    p.text(
        egui::pos2(situacao_x, meio),
        Align2::LEFT_CENTER,
        texto_status(l.status),
        if matches!(l.status, Status::NaFila | Status::Ignorado) {
            normal(13.0)
        } else {
            negrito(13.0)
        },
        cores(l.status).1,
    );
    let paginas = match l.status {
        Status::Processando if l.paginas > 0 => {
            format!("{} de {}", milhar(l.feitas), milhar(l.paginas))
        }
        _ if l.paginas > 0 => format!("{} pág.", milhar(l.paginas)),
        _ => "?".into(),
    };
    let pag = p.text(
        egui::pos2(situacao_x - 14.0, meio),
        Align2::RIGHT_CENTER,
        paginas,
        normal(13.0),
        MUDO,
    );
    let cabe = pag.left() - 14.0 - r.left() - nome_x;
    let fonte = normal(13.5);
    let y = meio - p.fonts_mut(|f| f.row_height(&fonte)) / 2.0;
    let pos = egui::pos2(r.left() + nome_x, y);
    let cortado = nome_no_meio(&p, &l.arquivo, fonte, pos, cabe);
    contorno_foco(&p, r, &resp);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            selecionada,
            format!("{}, {}", l.arquivo, texto_status(l.status)),
        )
    });
    let resp = if cortado {
        resp.on_hover_text(&l.arquivo)
    } else {
        resp
    };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Símbolo GRM (folhas, em vermelho), na geometria de assets/logo-grm.png
/// (ferramentas/desenhar_logo.py gera o .ico com os mesmos retângulos).
pub(crate) fn simbolo_grm(p: &egui::Painter, r: egui::Rect) {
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
        p.rect_filled(q, 0.0, COR);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn numeros_por_extenso() {
        assert_eq!(milhar(999), "999");
        assert_eq!(milhar(1000), "1.000");
        assert_eq!(milhar(389974), "389.974");
        assert_eq!(plural(1, "página", "páginas"), "1 página");
        assert_eq!(plural(0, "página", "páginas"), "0 páginas");
    }
}
