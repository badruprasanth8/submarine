//! Visual language: light Zoom-workspace palette and the Avira-grade
//! dark mode — consumer security products are dark-first because the
//! glowing-status grammar reads premium on deep surfaces. Colors are
//! functions of a runtime mode toggle instead of constants so the
//! switch is live — no restart, the whole UI re-themes mid-frame.

use eframe::egui;
use std::sync::atomic::{AtomicU8, Ordering};

static MODE: AtomicU8 = AtomicU8::new(0);

pub(crate) fn dark_mode() -> bool {
    MODE.load(Ordering::Relaxed) == 1
}

pub(crate) fn set_dark_mode(dark: bool) {
    MODE.store(if dark { 1 } else { 0 }, Ordering::Relaxed);
}

fn pick(light: (u8, u8, u8), dark: (u8, u8, u8)) -> egui::Color32 {
    let (r, g, b) = if dark_mode() { dark } else { light };
    egui::Color32::from_rgb(r, g, b)
}

/// Zoom's signature action blue — brightened in dark mode so it keeps
/// its contrast ratio against deep surfaces.
pub(crate) fn blue() -> egui::Color32 {
    pick((45, 140, 255), (92, 170, 255))
}
pub(crate) fn blue_hover() -> egui::Color32 {
    pick((38, 129, 242), (110, 182, 255))
}
pub(crate) fn blue_pressed() -> egui::Color32 {
    pick((11, 92, 255), (70, 150, 240))
}
pub(crate) fn text_primary() -> egui::Color32 {
    pick((35, 35, 51), (232, 234, 242))
}
pub(crate) fn text_secondary() -> egui::Color32 {
    pick((116, 116, 135), (148, 154, 170))
}
/// Window background. Dark: the deep navy-charcoal Avira/NVIDIA
/// converge on — blue-black rather than neutral black, which keeps
/// saturated accents from vibrating.
pub(crate) fn app_bg() -> egui::Color32 {
    pick((245, 247, 250), (17, 19, 27))
}
pub(crate) fn card_bg() -> egui::Color32 {
    if dark_mode() {
        egui::Color32::from_rgb(26, 29, 40)
    } else {
        egui::Color32::WHITE
    }
}
pub(crate) fn border() -> egui::Color32 {
    pick((228, 230, 235), (44, 48, 63))
}
pub(crate) fn green() -> egui::Color32 {
    pick((54, 162, 105), (66, 186, 122))
}
pub(crate) fn red() -> egui::Color32 {
    pick((224, 40, 74), (235, 92, 112))
}
pub(crate) fn amber() -> egui::Color32 {
    pick((196, 118, 14), (232, 164, 64))
}
pub(crate) fn neutral_meter() -> egui::Color32 {
    pick((140, 148, 165), (120, 128, 146))
}
pub(crate) fn meter_track() -> egui::Color32 {
    pick((232, 234, 239), (40, 44, 58))
}

/// Register the bundled Inter faces and install the mode's visuals.
/// Safe to re-call on theme switch: fonts are re-registered idempotently
/// and the style is rebuilt from scratch — the whole UI re-themes on
/// the next frame.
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

    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    style.spacing.indent = 20.0;
    style.spacing.window_margin = egui::Margin::same(16);

    let dark = dark_mode();
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = app_bg();
    visuals.window_fill = app_bg();
    visuals.extreme_bg_color = if dark {
        egui::Color32::from_rgb(10, 11, 16)
    } else {
        egui::Color32::WHITE
    };
    visuals.faint_bg_color = if dark {
        egui::Color32::from_rgb(32, 36, 48)
    } else {
        egui::Color32::from_rgb(240, 242, 246)
    };
    visuals.hyperlink_color = blue();
    // egui 0.31 sliders do not paint any fill unless this is on — the
    // "invisible fill" defect in both themes. The fill color comes from
    // selection.bg_fill, which at 0.25 linear multiply was nearly
    // invisible against the rail; 0.5 gamma keeps text selection
    // readable while making the slider fill read as a proper fill.
    visuals.slider_trailing_fill = true;
    visuals.selection.bg_fill = blue().gamma_multiply(0.5);
    visuals.selection.stroke = egui::Stroke::new(1.0f32, blue());

    let radius = egui::CornerRadius::same(6);
    visuals.widgets.noninteractive.corner_radius = radius;
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0f32, text_primary());
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0f32, border());

    visuals.widgets.inactive.corner_radius = radius;
    // Slider rails paint with bg_fill — NOT weak_bg_fill (egui slider.rs
    // paints the rail from widgets.inactive.bg_fill): white here is why
    // the rail was invisible on white cards through two color-only fix
    // attempts. The fill doubles as the secondary-button face.
    visuals.widgets.inactive.bg_fill = if dark {
        egui::Color32::from_rgb(52, 57, 74)
    } else {
        egui::Color32::from_rgb(223, 227, 234)
    };
    visuals.widgets.inactive.weak_bg_fill = visuals.widgets.inactive.bg_fill;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(
        1.0f32,
        if dark {
            egui::Color32::from_rgb(70, 76, 96)
        } else {
            egui::Color32::from_rgb(178, 186, 199)
        },
    );
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0f32, text_primary());

    visuals.widgets.hovered.corner_radius = radius;
    visuals.widgets.hovered.bg_fill = if dark {
        egui::Color32::from_rgb(44, 52, 72)
    } else {
        egui::Color32::from_rgb(235, 243, 255)
    };
    visuals.widgets.hovered.weak_bg_fill = if dark {
        egui::Color32::from_rgb(58, 64, 82)
    } else {
        egui::Color32::from_rgb(210, 218, 228)
    };
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0f32, blue().linear_multiply(0.5));
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0f32, text_primary());

    visuals.widgets.active.corner_radius = radius;
    visuals.widgets.active.bg_fill = if dark {
        egui::Color32::from_rgb(38, 58, 92)
    } else {
        egui::Color32::from_rgb(214, 233, 255)
    };
    visuals.widgets.active.weak_bg_fill = if dark {
        egui::Color32::from_rgb(48, 66, 98)
    } else {
        egui::Color32::from_rgb(198, 218, 244)
    };
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0f32, blue());
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0f32, text_primary());

    style.visuals = visuals;
    ctx.set_style(style);
}

/// Section heading in the semibold face — `RichText::strong` cannot reach
/// it because egui picks the first font in the family list per glyph.
/// Section labels inside cards: smaller and quieter than headings so the
/// eye reads the group structure without a wall of same-weight text.
pub(crate) fn subheading(text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .size(12.5)
        .strong()
        .color(text_secondary())
}

pub(crate) fn heading(text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .font(egui::FontId::new(
            17.0,
            egui::FontFamily::Name("inter-semibold".into()),
        ))
        .color(text_primary())
}

/// Secondary explanatory text — the muted tone the palette reserves
/// for anything that is not the primary read.
pub(crate) fn secondary(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(text_secondary())
}

/// Primary action button: blue fill, white label, soft radius.
pub(crate) fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE))
            .fill(blue())
            .stroke(egui::Stroke::NONE)
            .corner_radius(egui::CornerRadius::same(6)),
    )
}
