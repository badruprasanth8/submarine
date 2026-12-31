//! Status header render section: title, engine start/stop and
//! traffic-light state, the dual before/after meters, load indicator, and
//! the missing-model warning. An `impl SubmarineApp` extension split out
//! of render_main.rs — body moved unchanged, behavior identical.

use crate::enrollment::friendly_input_warning;
use crate::settings::IsolationMode;
use crate::widgets::level_bar;
use eframe::egui;

impl crate::SubmarineApp {
    pub(crate) fn render_status_header(&mut self, ui: &mut egui::Ui) {
        // The hero: one glanceable answer, Avira-style. Everything below
        // it is detail for people who want detail — most users only ever
        // need the ring.
        let state = self.device_state.as_str();
        let running =
            self.engine.is_some() || (self.next_restart_at.is_some() && !self.user_stopped);
        let (mode, title, subtitle) = if state == "active" {
            (
                crate::widgets::HeroMode::Active,
                "Isolating",
                "your voice is protected",
            )
        } else if state.contains("failed") || state.contains("error") {
            (
                crate::widgets::HeroMode::Error,
                "Attention",
                "the engine hit a problem — see Settings",
            )
        } else if running {
            (
                crate::widgets::HeroMode::Transition,
                "Starting",
                "getting your microphone ready",
            )
        } else {
            (
                crate::widgets::HeroMode::Off,
                "Off",
                "start the engine to isolate your voice",
            )
        };
        let now = std::time::Instant::now();
        let phase = match mode {
            crate::widgets::HeroMode::Active => crate::anim::breathe(now, self.anim_epoch, 2.6),
            crate::widgets::HeroMode::Transition => crate::anim::spin(now, self.anim_epoch, 1.4),
            crate::widgets::HeroMode::Error => crate::anim::breathe(now, self.anim_epoch, 1.2),
            crate::widgets::HeroMode::Off => 0.0,
        };
        let intensity = self
            .engine_input_dbfs
            .map(|dbfs| ((dbfs + 60.0) / 60.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);
        crate::widgets::hero_ring(ui, mode, phase, intensity, title, subtitle);
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("Submarine")
                .font(egui::FontId::new(
                    24.0,
                    egui::FontFamily::Name("inter-semibold".into()),
                ))
                .color(crate::theme::text_primary()),
        );
        ui.label(crate::theme::secondary(
            "Real-time voice isolation for calls",
        ));
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            // "Running" for button purposes includes a pending restart:
            // on a machine where the engine cannot start, each child lives
            // ~0.2 s — shorter than the repaint interval — so keying Stop to
            // the child's existence makes cancel unreachable exactly in the
            // failure loop it is needed for (E2E-verified). stop_engine()
            // already clears both the child and the restart timer.
            let running =
                self.engine.is_some() || (self.next_restart_at.is_some() && !self.user_stopped);
            let (button, fill) = if running {
                ("Stop engine", crate::theme::red())
            } else {
                ("Start engine", crate::theme::blue())
            };
            if ui
                .add(
                    egui::Button::new(egui::RichText::new(button).color(egui::Color32::WHITE))
                        .fill(fill)
                        .min_size(egui::vec2(110.0, 30.0)),
                )
                .clicked()
            {
                if running {
                    self.stop_engine();
                } else {
                    self.start_engine();
                }
            }
            // Traffic-light status: green while audio is flowing,
            // amber for transitional states, red for failure, gray
            // when stopped — readable across the room mid-call.
            let state = self.device_state.as_str();
            let dot_color = if state == "active" {
                crate::theme::green()
            } else if state.contains("failed") || state.contains("error") {
                crate::theme::red()
            } else if state == "stopped" {
                egui::Color32::GRAY
            } else {
                crate::theme::amber()
            };
            // Drawn circle rather than a unicode bullet: egui's
            // default font has no ● glyph and renders tofu.
            let (dot_rect, _) =
                ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot_rect.center(), 6.0, dot_color);
            ui.label(egui::RichText::new(state).strong());
        });

        // Trayless platforms (Windows and macOS today — ksni is Linux-only):
        // the close button quits outright there, so warn while audio is
        // flowing — closing mid-meeting kills the isolated audio with the
        // window. Real tray support on those platforms is the proper fix.
        let tray_present = self
            .tray_state
            .as_ref()
            .and_then(|state| state.lock().ok())
            .map(|state| state.available.load(std::sync::atomic::Ordering::Acquire))
            .unwrap_or(false);
        if self.device_state.as_str() == "active" && !tray_present {
            ui.label(
                egui::RichText::new(
                    "closing the window minimizes it — stop the engine first to quit fully",
                )
                .small()
                .color(crate::theme::amber()),
            );
        }

        // Live input level while the engine runs: the mid-call proof
        // that the microphone is actually reaching the pipeline —
        // a frozen bar at zero means a dead or wrong input long
        // before anyone says "you are muted".
        if self.engine.is_some() {
            // Raw input in grey-blue, isolated output in green — the
            // before/after contrast is the visible proof of cleaning the
            // whole category's main screens are built around.
            ui.horizontal(|ui| {
                ui.label("Your mic");
                // -60..0 dBFS spans digital silence to full scale.
                let level = self
                    .engine_input_dbfs
                    .map(|dbfs| ((dbfs + 60.0) / 60.0).clamp(0.0, 1.0))
                    .unwrap_or(0.0);
                crate::widgets::level_bar_tinted(
                    ui,
                    &mut self.engine_meter_level,
                    level,
                    crate::theme::neutral_meter(),
                );
            });
            // The mid-call version of the enrollment proximity guidance:
            // enrollment happens once, but mic position is decided every
            // day — laptop vs headset, headset slipped back, wrong input
            // device. The ratio is the measured dominant variable for
            // whether extraction can work at all (docs/office-babble.md).
            if let Some(ratio) = self.engine_voice_to_room_db {
                if ratio < 12.0 {
                    ui.label(
                        egui::RichText::new(
                            "the room is competing with your voice — move the mic closer to your mouth",
                        )
                        .small()
                        .color(crate::theme::red()),
                    );
                }
            }
            // Output is the proof the pipeline is rendering, not just
            // hearing: input can move while inference silently stalls.
            ui.horizontal(|ui| {
                ui.label("Submarine");
                let level = self
                    .engine_output_dbfs
                    .map(|dbfs| ((dbfs + 60.0) / 60.0).clamp(0.0, 1.0))
                    .unwrap_or(0.0);
                level_bar(ui, &mut self.engine_output_meter_level, level);
            });
            // Live processing load — visible performance honesty: when this
            // approaches 100% the machine cannot keep up and audio glitches.
            if let Some(load) = self.engine_load_pct {
                let color = if load > 70.0 {
                    crate::theme::amber()
                } else {
                    crate::theme::neutral_meter()
                };
                ui.label(
                    egui::RichText::new(format!("Load {load:.0}%"))
                        .small()
                        .color(color),
                )
                .on_hover_text(
                    "share of each audio frame's time budget spent processing — near 100% the machine cannot keep up; switch to a lighter profile",
                );
            }
            // Stats arrive about once a second; the decay animation
            // between updates needs its own repaint clock.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));

            // Actionable warnings in plain language, right where the
            // user is looking mid-call — the debug token form stays
            // in the engine log for diagnosis.
            if self.input_warnings != "none" {
                for token in self.input_warnings.clone().split(',') {
                    if let Some(message) = friendly_input_warning(token) {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("warning:")
                                    .strong()
                                    .color(crate::theme::amber()),
                            );
                            // Sentences exceed the default window
                            // width; wrap instead of clipping the
                            // action the user needs to read.
                            ui.add(egui::Label::new(message).wrap());
                        });
                    }
                }
            }
        }

        // Passthrough mode (group, no voice filter) never loads the
        // model — warning there would be wrong while the microphone
        // works fine.
        if self.model_missing && self.settings.mode != IsolationMode::GroupNoFilter {
            ui.add_space(6.0);
            ui.colored_label(
                crate::theme::red(),
                egui::RichText::new(
                    "Voice model not found — the engine cannot start. \
                             Run scripts/download-models.sh in your checkout, \
                             or use a release archive (models are bundled).",
                )
                .strong(),
            );
        }
    }
}
