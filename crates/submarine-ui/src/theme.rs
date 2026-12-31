//! Zoom-workspace visual language: light layered surfaces, the signature
//! blue reserved for actions, generous whitespace, hairline borders, soft
//! radius, Inter typography. The palette constants are the single source
//! of truth — render code references them instead of scattering literals.

use eframe::egui;

/// Zoom's signature action blue (#2D8CFF) — buttons, links, focus.
pub(crate) const BLUE: egui::Color32 = egui::Color32::from_rgb(45, 140, 255);
/// Hover/pressed steps of the action blue.
pub(crate) const BLUE_HOVER: egui::Color32 = egui::Color32::from_rgb(38, 129, 242);
pub(crate) const BLUE_PRESSED: egui::Color32 = egui::Color32::from_rgb(11, 92, 255);
/// Near-black with a blue hint — primary text (#232333).
pub(crate) const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(35, 35, 51);
/// Muted gray-blue for secondary text (#747487).
pub(crate) const TEXT_SECONDARY: egui::Color32 = egui::Color32::from_rgb(116, 116, 135);
/// Window background: a whisper of cool gray so the white cards layer
/// visibly on top — the Zoom desktop layering trick.
pub(crate) const APP_BG: egui::Color32 = egui::Color32::from_rgb(245, 247, 250);
/// Card surface.
pub(crate) const CARD_BG: egui::Color32 = egui::Color32::WHITE;
/// Hairline card/widget border.
pub(crate) const BORDER: egui::Color32 = egui::Color32::from_rgb(228, 230, 235);
/// Healthy-signal green (#36A269).
pub(crate) const GREEN: egui::Color32 = egui::Color32::from_rgb(54, 162, 105);
/// Alert red (#E0284A).
pub(crate) const RED: egui::Color32 = egui::Color32::from_rgb(224, 40, 74);
/// Warning amber.
pub(crate) const AMBER: egui::Color32 = egui::Color32::from_rgb(196, 118, 14);
/// Neutral meter/input tint — the "before" in the before/after proof.
pub(crate) const NEUTRAL_METER: egui::Color32 = egui::Color32::from_rgb(140, 148, 165);
/// Empty meter track on light surfaces.
pub(crate) const METER_TRACK: egui::Color32 = egui::Color32::from_rgb(232, 234, 239);

/// Register the bundled Inter faces and install the light Zoom-derived
/// visuals. Inter is OFL-licensed (license text bundled beside the fonts);
/// it is visually indistinguishable from the neutral geometric sans the
/// meeting-app category converged on, and — unlike egui's default — it
/// actually contains the arrow glyphs our copy uses.
pub(crate) fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "inter-regular".to_string(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        "inter-semibold".to_string(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-SemiBold.ttf"
        ))),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "inter-regular".to_string());
    fonts.families.insert(
        egui::FontFamily::Name("inter-semibold".into()),
        vec!["inter-semibold".to_string()],
    );
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    // Inter reads smaller than egui's default face at the same point size;
    // these land at comfortable desktop-app scale.
    use egui::TextStyle::*;
    style.text_styles.insert(
        Heading,
        egui::FontId::new(21.0, egui::FontFamily::Name("inter-semibold".into())),
    );
    style
        .text_styles
        .insert(Body, egui::FontId::proportional(15.0));
    style
        .text_styles
        .insert(Button, egui::FontId::proportional(15.0));
    style
        .text_styles
        .insert(Small, egui::FontId::proportional(12.5));
    style
        .text_styles
        .insert(Monospace, egui::FontId::monospace(12.5));

    // Zoom spacing: generous everywhere — the product reads calmer when
    // nothing crowds anything else.
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    style.spacing.indent = 20.0;
    style.spacing.window_margin = egui::Margin::same(16);

    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = APP_BG;
    visuals.window_fill = APP_BG;
    visuals.extreme_bg_color = egui::Color32::WHITE;
    visuals.faint_bg_color = egui::Color32::from_rgb(240, 242, 246);
    visuals.hyperlink_color = BLUE;
    visuals.selection.bg_fill = BLUE.linear_multiply(0.25);
    visuals.selection.stroke = egui::Stroke::new(1.0, BLUE);

    let radius = egui::CornerRadius::same(6);
    visuals.widgets.noninteractive.corner_radius = radius;
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, BORDER);

    visuals.widgets.inactive.corner_radius = radius;
    // Slider rails paint with bg_fill — NOT weak_bg_fill (egui slider.rs
    // paints the rail from widgets.inactive.bg_fill): white here is why
    // the rail was invisible on white cards through two color-only fix
    // attempts. The gray-blue doubles as the secondary-button fill,
    // which is the Zoom look anyway.
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(223, 227, 234);
    visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(223, 227, 234);
    visuals.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(178, 186, 199));
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT_PRIMARY);

    visuals.widgets.hovered.corner_radius = radius;
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(235, 243, 255);
    visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(210, 218, 228);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, BLUE.linear_multiply(0.5));
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, TEXT_PRIMARY);

    visuals.widgets.active.corner_radius = radius;
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(214, 233, 255);
    visuals.widgets.active.weak_bg_fill = egui::Color32::from_rgb(198, 218, 244);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, BLUE);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, TEXT_PRIMARY);

    style.visuals = visuals;
    ctx.set_style(style);
}

/// Section heading in the semibold face — `RichText::strong` cannot reach
/// it because egui picks the first font in the family list per glyph.
pub(crate) fn heading(text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .font(egui::FontId::new(
            17.0,
            egui::FontFamily::Name("inter-semibold".into()),
        ))
        .color(TEXT_PRIMARY)
}

/// Secondary explanatory text — the muted gray-blue the palette reserves
/// for anything that is not the primary read.
pub(crate) fn secondary(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(TEXT_SECONDARY)
}

/// Primary action button: Zoom blue fill, white label, soft radius.
pub(crate) fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE))
            .fill(BLUE)
            .stroke(egui::Stroke::NONE)
            .corner_radius(egui::CornerRadius::same(6)),
    )
}
