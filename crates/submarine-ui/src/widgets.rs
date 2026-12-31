//! Shared egui widgets.

use eframe::egui;
/// Live microphone level bar: rises instantly with the signal, decays
/// smoothly between capture chunks. Green in the speech range, amber at
/// the clipping edge.
pub(crate) fn level_bar(ui: &mut egui::Ui, displayed: &mut f32, peak: f32) {
    level_bar_tinted(ui, displayed, peak, crate::theme::GREEN);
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
        .rect_filled(rect, 4.0, crate::theme::METER_TRACK);
    let fill_width = rect.width() * displayed.clamp(0.0, 1.0);
    if fill_width > 0.5 {
        let mut fill = rect;
        fill.set_width(fill_width);
        let color = if *displayed > 0.85 {
            crate::theme::RED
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
        .fill(crate::theme::CARD_BG)
        .stroke(egui::Stroke::new(1.0f32, crate::theme::BORDER))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(16))
        .shadow(egui::epaint::Shadow {
            offset: [0, 1],
            blur: 4,
            spread: 0,
            color: egui::Color32::from_black_alpha(14),
        })
        .show(ui, |ui| {
            // Cards size to their content by default, which makes sibling
            // cards ragged widths; the column reads calmer when every card
            // fills it uniformly.
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// Top-level navigation sections — the Zoom-workspace structure: one job
/// per screen instead of a single scroll of everything.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Home,
    Setup,
    Voice,
    Test,
    Studio,
    Settings,
}

impl Tab {
    pub(crate) const ALL: [Tab; 6] = [
        Tab::Home,
        Tab::Setup,
        Tab::Voice,
        Tab::Test,
        Tab::Studio,
        Tab::Settings,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Tab::Home => "Home",
            Tab::Setup => "Setup",
            Tab::Voice => "Voice",
            Tab::Test => "Test",
            Tab::Studio => "Studio",
            Tab::Settings => "Settings",
        }
    }
}

/// Zoom-style tab bar: quiet gray labels, the active one in semibold blue
/// with a blue underline — no boxes, no chrome, the underline does all
/// the wayfinding.
pub(crate) fn tab_bar(ui: &mut egui::Ui, active: &mut Tab) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        for tab in Tab::ALL {
            let is_active = *active == tab;
            let color = if is_active {
                crate::theme::BLUE
            } else {
                crate::theme::TEXT_SECONDARY
            };
            let text = egui::RichText::new(tab.label())
                .font(egui::FontId::new(
                    15.0,
                    egui::FontFamily::Name("inter-semibold".into()),
                ))
                .color(color);
            let response = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
            if is_active {
                // 2px underline, slightly inset from the label edges.
                let mut bar = response.rect;
                bar.min.y = bar.max.y - 1.0;
                bar.max.y += 3.0;
                bar.min.x += 1.0;
                bar.max.x -= 1.0;
                ui.painter().rect_filled(bar, 1.0, crate::theme::BLUE);
            }
            if response.hovered() && !is_active {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                *active = tab;
            }
        }
    });
    // The hairline under the whole bar — the Zoom header separation.
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, crate::theme::BORDER);
    ui.add_space(10.0);
}
