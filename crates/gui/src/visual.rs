//! Identidade visual, uma cor para cada coisa: vermelho do logo na coluna do recado e
//! no botão principal; azul = página lida (barras); vermelho no conteúdo = erro; âmbar =
//! conferir; verde = pronto; grafite = escolhido. Fonte Segoe UI (do próprio Windows).

use std::sync::Arc;

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, TextStyle,
};

/// Vermelho do logo GRM.
pub const COR: Color32 = Color32::from_rgb(0xB2, 0x27, 0x39);
pub const COR_ESCURA: Color32 = Color32::from_rgb(0x8F, 0x1C, 0x2C);
pub const COR_CLARA: Color32 = Color32::from_rgb(0xF2, 0xBC, 0xC3);
pub const TEXTO: Color32 = Color32::from_rgb(0x1C, 0x24, 0x30);
pub const MUDO: Color32 = Color32::from_rgb(0x5B, 0x64, 0x71);
pub const LINHA: Color32 = Color32::from_rgb(0xDF, 0xE3, 0xE9);
pub const CINZA_CLARO: Color32 = Color32::from_rgb(0xDF, 0xE3, 0xE9);
pub const SELECAO: Color32 = Color32::from_rgb(0xEB, 0xED, 0xF1);
pub const AZUL: Color32 = Color32::from_rgb(0x1B, 0x4F, 0x9C);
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
            w.weak_bg_fill = Color32::WHITE;
            w.bg_stroke = egui::Stroke::new(1.0, CINZA_BORDA);
        }
        v.widgets.hovered.weak_bg_fill = SELECAO;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, TEXTO);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, CINZA_BORDA);
        v.selection.bg_fill = Color32::from_rgb(0xD0, 0xD5, 0xDD);
    });
}

/// Rótulo em negrito.
pub fn rotulo(texto: &str) -> RichText {
    RichText::new(texto)
        .family(FontFamily::Name(NEGRITO.into()))
        .color(TEXTO)
        .size(13.5)
}

pub fn botao(texto: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(texto).color(TEXTO).size(13.5))
        .corner_radius(5)
        .min_size(egui::vec2(0.0, 28.0))
}

/// O botão principal de uma janela ("Salvar", "OK").
pub fn botao_cheio(texto: &str) -> egui::Button<'static> {
    egui::Button::new(rotulo(texto).color(Color32::WHITE))
        .fill(COR)
        .corner_radius(5)
}
