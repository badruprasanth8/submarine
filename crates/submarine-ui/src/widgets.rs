//! Shared egui widgets.

use eframe::egui;
/// Live microphone level bar: rises instantly with the signal, decays
/// smoothly between capture chunks. Green in the speech range, amber at
/// the clipping edge.
pub(crate) fn level_bar(ui: &mut egui::Ui, displayed: &mut f32, peak: f32) {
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
            egui::Color32::from_rgb(64, 200, 100)
        };
        ui.painter().rect_filled(fill, 4.0, color);
    }
}
