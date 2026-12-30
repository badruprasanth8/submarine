//! Shared egui widgets.

use eframe::egui;
/// Live microphone level bar: rises instantly with the signal, decays
/// smoothly between capture chunks. Green in the speech range, amber at
/// the clipping edge.
pub(crate) fn level_bar(ui: &mut egui::Ui, displayed: &mut f32, peak: f32) {
    level_bar_tinted(ui, displayed, peak, egui::Color32::from_rgb(64, 200, 100));
}

/// `tint` is the healthy-signal color. Input and output meters use
/// different tints so the before/after contrast reads at a glance —
/// the visible proof of cleaning every competitor in this category
/// builds their main screen around.
pub(crate) fn level_bar_tinted(
    ui: &mut egui::Ui,
    displayed: &mut f32,
    peak: f32,
    tint: egui::Color32,
) {
    // Rise fast, fall slow — matches how analog VU meters feel.
    if peak > *displayed {
        *displayed = peak;
    } else {
        // 0.82 per repaint reaches silence in a couple of seconds — slow
        // enough to read as a meter, fast enough that a noise pop cannot
        // hide a dead microphone for the length of the enrollment.
        *displayed *= 0.82;
    }
    let width = ui.available_width().min(360.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 4.0, egui::Color32::from_rgb(38, 38, 44));
    let fill_width = rect.width() * displayed.clamp(0.0, 1.0);
    if fill_width > 0.5 {
        let mut fill = rect;
        fill.set_width(fill_width);
        let color = if *displayed > 0.85 {
            egui::Color32::from_rgb(220, 90, 70)
        } else {
            tint
        };
        ui.painter().rect_filled(fill, 4.0, color);
    }
}

/// A subtle section card: barely-lighter fill, rounded corners, breathing
/// room inside. Grouping the panel into cards is what makes the sections
/// scannable at a glance instead of one long undifferentiated list —
/// the Hush/NVIDIA layout lesson from docs/competitor-ui-analysis.md.
pub(crate) fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::default()
        .fill(egui::Color32::from_gray(46))
        .stroke(egui::Stroke::new(1.0f32, egui::Color32::from_gray(60)))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            // Cards size to their content by default, which makes sibling
            // cards ragged widths; the column reads calmer when every card
            // fills it uniformly.
            ui.set_width(ui.available_width());
            add(ui);
        });
}
