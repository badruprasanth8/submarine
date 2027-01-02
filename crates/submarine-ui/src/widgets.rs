//! Shared egui widgets.

use eframe::egui;
/// Live microphone level bar: rises instantly with the signal, decays
/// smoothly between capture chunks. Green in the speech range, amber at
/// the clipping edge.
pub(crate) fn level_bar(ui: &mut egui::Ui, displayed: &mut f32, peak: f32) {
    level_bar_tinted(ui, displayed, peak, crate::theme::green());
}

/// A meter row: hard-fixed-width label column, then the bar. The label
/// rect is allocated exactly — allocate_ui hands children a minimum
/// rather than a fixed width, which let the two meter rows drift ~10px
/// apart (E2E-measured visual defect).
pub(crate) fn meter_row(
    ui: &mut egui::Ui,
    label: &str,
    displayed: &mut f32,
    peak: f32,
    tint: egui::Color32,
) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(104.0, 16.0), egui::Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.5),
            crate::theme::text_secondary(),
        );
        level_bar_tinted(ui, displayed, peak, tint);
    });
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
        .rect_filled(rect, 4.0, crate::theme::meter_track());
    let fill_width = rect.width() * displayed.clamp(0.0, 1.0);
    if fill_width > 0.5 {
        let mut fill = rect;
        fill.set_width(fill_width);
        let color = if *displayed > 0.85 {
            crate::theme::red()
        } else {
            tint
        };
        ui.painter().rect_filled(fill, 4.0, color);
    }
}

/// The completion payoff: a green ring snapping in with a checkmark,
/// drawn for a brief moment after a meaningful success (enrollment
/// saved). `t` is seconds since the moment — the animation is a pure
/// function of it, so it cannot drift. Returns false when finished so
/// the caller can drop the state.
pub(crate) fn success_check(ui: &mut egui::Ui, t: f32) -> bool {
    if t > 1.8 {
        return false;
    }
    let diameter = 72.0f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(diameter, diameter), egui::Sense::hover());
    let center = rect.center();
    // Snap-in: the ring scales from 80% with ease-out over the first
    // 250ms, then holds; the whole glyph fades over the last 400ms.
    let scale = 0.8 + 0.2 * crate::anim::ease_out_cubic((t / 0.25).min(1.0));
    let fade = if t > 1.4 { 1.0 - (t - 1.4) / 0.4 } else { 1.0 };
    let alpha = (fade * 255.0) as u8;
    let radius = diameter / 2.0 * scale - 4.0;
    let green = crate::theme::green().gamma_multiply(alpha as f32 / 255.0);
    ui.painter()
        .circle_stroke(center, radius, egui::Stroke::new(4.5_f32, green));
    // Checkmark strokes in over the middle half-second.
    let draw_t = ((t - 0.25) / 0.5).clamp(0.0, 1.0);
    if draw_t > 0.0 {
        let r = radius * 0.52;
        let p1 = center + egui::vec2(-r * 0.55, 0.0);
        let p2 = center + egui::vec2(-r * 0.1, r * 0.45);
        let p3 = center + egui::vec2(r * 0.65, -r * 0.5);
        // Segment one finishes by draw_t 0.4, segment two sweeps the rest.
        let first_end = (draw_t / 0.4).min(1.0);
        let mid = p1 + (p2 - p1) * first_end;
        let mut points = vec![p1, mid];
        if draw_t > 0.4 {
            let second = ((draw_t - 0.4) / 0.6).min(1.0);
            points.push(p2);
            points.push(p2 + (p3 - p2) * second);
        }
        ui.painter()
            .add(egui::Shape::line(points, egui::Stroke::new(4.0_f32, green)));
    }
    true
}

/// Circular progress for jobs: same scan-progress grammar as the hero and
/// the enrollment recording ring — one shape language for "work happening"
/// everywhere in the product. `center` is the small text inside the ring.
pub(crate) fn progress_ring(ui: &mut egui::Ui, fraction: f32, center: &str) {
    let diameter = 64.0f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(diameter, diameter), egui::Sense::hover());
    let center_pt = rect.center();
    let radius = diameter / 2.0 - 6.0;
    ui.painter().circle_stroke(
        center_pt,
        radius,
        egui::Stroke::new(4.0f32, crate::theme::meter_track()),
    );
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.005 {
        let mut points = Vec::new();
        let sweep = fraction * std::f32::consts::TAU;
        let steps = (sweep / 0.1).ceil().max(2.0) as usize;
        for i in 0..=steps {
            let angle = -std::f32::consts::FRAC_PI_2 + sweep * (i as f32 / steps as f32);
            points.push(center_pt + egui::vec2(angle.cos() * radius, angle.sin() * radius));
        }
        ui.painter().add(egui::Shape::line(
            points,
            egui::Stroke::new(4.0f32, crate::theme::blue()),
        ));
    }
    ui.painter().text(
        center_pt,
        egui::Align2::CENTER_CENTER,
        center,
        egui::FontId::proportional(11.0),
        crate::theme::text_secondary(),
    );
}

/// A subtle section card: barely-lighter fill, rounded corners, breathing
/// room inside. Grouping the panel into cards is what makes the sections
/// scannable at a glance instead of one long undifferentiated list —
/// the Hush/NVIDIA layout lesson from docs/competitor-ui-analysis.md.
pub(crate) fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::default()
        .fill(crate::theme::card_bg())
        .stroke(egui::Stroke::new(1.0f32, crate::theme::border()))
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
                crate::theme::blue()
            } else {
                crate::theme::text_secondary()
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
                ui.painter().rect_filled(bar, 1.0, crate::theme::blue());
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
    ui.painter().rect_filled(rect, 0.0, crate::theme::border());
    ui.add_space(10.0);
}

/// The Avira-grade hero: one big glanceable answer to "is my voice
/// protected right now". A circular status ring — breathing gently while
/// the engine isolates, spinning amber while it transitions, static and
/// dim when off. Voice-reactive: live input level brightens the ring so
/// the user literally sees their voice reach the pipeline.
///
/// `mode` selects the motion grammar; `intensity` 0..1 is the live
/// voice level; `phase` 0..1 drives rotation/breathing — callers compute
/// it from the animation clock so the ring is a pure function of time.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum HeroMode {
    Active,
    Transition,
    Off,
    Error,
}

pub(crate) fn hero_ring(
    ui: &mut egui::Ui,
    mode: HeroMode,
    phase: f32,
    spin: f32,
    intensity: f32,
    title: &str,
    subtitle: &str,
) {
    let diameter = 168.0f32;
    let width = ui.available_width();
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(width, diameter + 46.0), egui::Sense::hover());
    let center = egui::pos2(rect.center().x, rect.top() + diameter / 2.0 + 4.0);
    let radius = diameter / 2.0 - 10.0;
    let painter = ui.painter();

    let ring_color = match mode {
        HeroMode::Active => crate::theme::green(),
        HeroMode::Transition => crate::theme::amber(),
        HeroMode::Off => crate::theme::neutral_meter(),
        HeroMode::Error => crate::theme::red(),
    };

    // Track ring: always present, faint — the ring reads as a ring even
    // when nothing is happening.
    painter.circle_stroke(
        center,
        radius,
        egui::Stroke::new(5.0_f32, crate::theme::meter_track()),
    );

    match mode {
        HeroMode::Active => {
            // Breathing glow: a soft halo whose alpha follows the phase,
            // brightened by live voice intensity. Voice-reactive feedback
            // is the "alive" feel consumer security products sell.
            let glow_alpha = (30.0 + 60.0 * phase + 90.0 * intensity).min(160.0) as u8;
            painter.circle_stroke(
                center,
                radius + 6.0,
                egui::Stroke::new(
                    7.0_f32,
                    ring_color.gamma_multiply(glow_alpha as f32 / 255.0 * 0.4),
                ),
            );
            painter.circle_stroke(center, radius, egui::Stroke::new(6.5_f32, ring_color));
            // The scan: a bright segment orbiting slowly — the antivirus
            // grammar for "actively working right now", not just on. Kept
            // subtle: a highlight, not a second spinner.
            let start = spin * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let sweep = std::f32::consts::TAU * 0.12;
            let mut points = Vec::with_capacity(12);
            for i in 0..12 {
                let a = start + sweep * i as f32 / 11.0;
                points.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
            }
            // The segment must BRIGHTEN against the ring, not darken —
            // gamma 0.35 painted a dark-green arc on a green ring and the
            // scan was invisible in the light theme (E2E visual defect).
            painter.add(egui::epaint::PathShape::line(
                points,
                egui::Stroke::new(6.5_f32, ring_color.gamma_multiply(1.6)),
            ));
        }
        HeroMode::Transition => {
            // Spinner arc: a 100-degree sweep rotating continuously —
            // universal "working on it" grammar.
            let start = phase * std::f32::consts::TAU;
            let sweep = std::f32::consts::TAU * 0.28;
            let mut points = Vec::with_capacity(24);
            for i in 0..24 {
                let a = start + sweep * i as f32 / 23.0 - std::f32::consts::FRAC_PI_2;
                points.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
            }
            painter.add(egui::epaint::PathShape::line(
                points,
                egui::Stroke::new(6.5_f32, ring_color),
            ));
        }
        HeroMode::Off => {
            painter.circle_stroke(
                center,
                radius,
                egui::Stroke::new(5.0_f32, ring_color.gamma_multiply(0.45)),
            );
        }
        HeroMode::Error => {
            let alpha = (140.0 + 100.0 * phase) as u8;
            painter.circle_stroke(
                center,
                radius,
                egui::Stroke::new(6.5_f32, ring_color.gamma_multiply(alpha as f32 / 255.0)),
            );
        }
    }

    // Center copy: the one-word answer big, the explanation small.
    painter.text(
        center - egui::vec2(0.0, 8.0),
        egui::Align2::CENTER_CENTER,
        title,
        egui::FontId::new(20.0, egui::FontFamily::Name("inter-semibold".into())),
        crate::theme::text_primary(),
    );
    painter.text(
        center + egui::vec2(0.0, 14.0),
        egui::Align2::CENTER_CENTER,
        subtitle,
        egui::FontId::new(12.5, egui::FontFamily::Proportional),
        crate::theme::text_secondary(),
    );
}

/// Enrollment recording progress: the scan-progress grammar consumer
/// security products use — a circular progress ring filling toward the
/// recommended duration, elapsed time in the middle, voice-reactive
/// brightness so the user watches their own voice land in the recording.
/// `progress` 0..1 fills the ring; `pulse` 0..1 breathes the center dot.
pub(crate) fn record_ring(
    ui: &mut egui::Ui,
    progress: f32,
    pulse: f32,
    intensity: f32,
    elapsed_secs: f32,
    target_secs: f32,
) {
    let diameter = 92.0f32;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(diameter + 8.0, diameter + 8.0),
        egui::Sense::hover(),
    );
    let center = rect.center();
    let radius = diameter / 2.0 - 6.0;
    let painter = ui.painter();

    painter.circle_stroke(
        center,
        radius,
        egui::Stroke::new(4.5_f32, crate::theme::meter_track()),
    );

    // Progress arc clockwise from the top.
    let sweep = std::f32::consts::TAU * progress.clamp(0.0, 1.0);
    if sweep > 0.01 {
        let mut points = Vec::with_capacity(48);
        let steps = (sweep / std::f32::consts::TAU * 48.0).ceil() as usize + 1;
        for i in 0..steps.max(2) {
            let a = -std::f32::consts::FRAC_PI_2 + sweep * i as f32 / (steps.max(2) - 1) as f32;
            points.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
        }
        painter.add(egui::epaint::PathShape::line(
            points,
            egui::Stroke::new(4.5_f32, crate::theme::blue()),
        ));
    }

    // Pulsing record dot — the universal recording glyph, breathing
    // gently; brightens with live voice level.
    let dot_alpha = (140.0 + 90.0 * pulse + 60.0 * intensity).min(255.0) as u8;
    painter.circle_filled(
        center - egui::vec2(0.0, 8.0),
        7.0,
        crate::theme::red().gamma_multiply(dot_alpha as f32 / 255.0),
    );
    painter.text(
        center + egui::vec2(0.0, 10.0),
        egui::Align2::CENTER_CENTER,
        format!("{elapsed_secs:.0}s / {target_secs:.0}s"),
        egui::FontId::new(12.5, egui::FontFamily::Name("inter-semibold".into())),
        crate::theme::text_primary(),
    );
}

/// The enrollment reading-script panel: shows the phonetically balanced
/// script the user can read aloud while recording, so the voiceprint
/// captures their full sound range rather than whatever narrow band they
/// improvise. Guidance, not a requirement — natural speech works too.
pub(crate) fn enrollment_script_panel(ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(88, 198, 237, 14))
        .stroke(egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(88, 198, 237, 60),
        ))
        .rounding(egui::Rounding::same(8))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new("Read this aloud while recording — or just talk naturally:")
                    .small()
                    .color(crate::theme::text_secondary()),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(crate::enrollment::ENROLLMENT_SCRIPT)
                    .size(14.5)
                    .color(crate::theme::text_primary()),
            );
        });
}
