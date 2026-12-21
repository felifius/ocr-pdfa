//! Identidade visual do painel do Python: fundo branco, rótulos azuis #1B4F9C em
//! negrito, botões cinza #ECECEC, fonte Segoe UI (do próprio Windows).

use std::sync::Arc;

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, TextStyle,
};

pub const AZUL: Color32 = Color32::from_rgb(0x1B, 0x4F, 0x9C);
pub const AZUL_CLARO: Color32 = Color32::from_rgb(0xA9, 0xC4, 0xEB);
pub const CINZA_BOTAO: Color32 = Color32::from_rgb(0xEC, 0xEC, 0xEC);
pub const VERMELHO: Color32 = Color32::from_rgb(0xB0, 0x1E, 0x1E);
// borda de controles: 3,1:1 sobre branco (WCAG 1.4.11 pede 3:1)
pub const CINZA_BORDA: Color32 = Color32::from_rgb(0x8C, 0x93, 0x9E);
pub const VERDE: Color32 = Color32::from_rgb(0x1E, 0x7B, 0x34);
pub const AMBAR: Color32 = Color32::from_rgb(0x92, 0x55, 0x00);
pub const FUNDO_VERDE: Color32 = Color32::from_rgb(0xE6, 0xF4, 0xEA);
pub const FUNDO_AMBAR: Color32 = Color32::from_rgb(0xFD, 0xF1, 0xDC);
pub const FUNDO_VERMELHO: Color32 = Color32::from_rgb(0xFB, 0xE4, 0xE4);

pub const NEGRITO: &str = "negrito";

/// Fontes do sistema, na ordem de preferência (a primeira que existir).
fn fonte(candidatas: &[&str]) -> Option<Vec<u8>> {
    candidatas.iter().find_map(|c| std::fs::read(c).ok())
}

/// Símbolos da tela (✔ ✖ ⚠ ⚙ ↻ ◌ ▶ ▼), recortados da DejaVu Sans (licença livre,
/// assets/simbolos-LICENCA.txt). Vem antes da Segoe UI: no Windows a Segoe "tinha"
/// esses caracteres no mapa mas desenhava um retângulo vazio.
static SIMBOLOS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/simbolos.ttf"
));

pub fn aplicar(ctx: &egui::Context) {
    let mut fontes = FontDefinitions::default();
    fontes
        .font_data
        .insert("simbolos".into(), Arc::new(FontData::from_static(SIMBOLOS)));
    let normal = fonte(&[
        r"C:\Windows\Fonts\segoeui.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]);
    let negrito = fonte(&[
        r"C:\Windows\Fonts\segoeuib.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ]);
    let padrao = fontes
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(bytes) = normal {
        fontes
            .font_data
            .insert("segoe".into(), Arc::new(FontData::from_owned(bytes)));
        fontes
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".into());
    }
    // família "negrito": Segoe UI Bold, com as padrão de reserva (acentos, símbolos)
    let mut lista_negrito = padrao;
    if let Some(bytes) = negrito {
        fontes.font_data.insert(
            "segoe_negrito".into(),
            Arc::new(FontData::from_owned(bytes)),
        );
        lista_negrito.insert(0, "segoe_negrito".into());
    }
    lista_negrito.insert(0, "simbolos".into());
    fontes
        .families
        .insert(FontFamily::Name(NEGRITO.into()), lista_negrito);
    fontes
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "simbolos".into());
    ctx.set_fonts(fontes);

    ctx.set_theme(egui::ThemePreference::Light);
    ctx.style_mut_of(egui::Theme::Light, |s| {
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(13.5));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(13.5));
        s.text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.0));
        let v = &mut s.visuals;
        v.panel_fill = Color32::WHITE;
        v.window_fill = Color32::WHITE;
        v.extreme_bg_color = Color32::WHITE;
        v.override_text_color = None;
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.weak_bg_fill = CINZA_BOTAO;
            w.bg_stroke = egui::Stroke::new(1.0, CINZA_BORDA);
        }
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xDD, 0xE6, 0xF3);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, AZUL);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, CINZA_BORDA);
        v.selection.bg_fill = AZUL_CLARO;
    });
}

/// Rótulo azul em negrito (o `FONTE_LABEL` do Python).
pub fn rotulo(texto: &str) -> RichText {
    RichText::new(texto)
        .family(FontFamily::Name(NEGRITO.into()))
        .color(AZUL)
        .size(13.5)
}

pub fn botao(texto: &str) -> egui::Button<'static> {
    egui::Button::new(rotulo(texto)).fill(CINZA_BOTAO)
}

/// O botão "Iniciar Processamento" (`FONTE_BOTAO`, maior).
pub fn botao_grande(texto: &str) -> egui::Button<'static> {
    egui::Button::new(rotulo(texto).size(15.5)).fill(CINZA_BOTAO)
}
