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
        // Honesty gate, updated for enrollment-free operation: without an
        // explicit voiceprint the engine runs auto-enrollment — noise
        // suppression immediately, voice isolation once it has learned the
        // dominant voice. The middle state is honest about being a
        // learning phase, not full protection, and still points at explicit
        // enrollment because its measured isolation is stronger.
        let voiceprint_missing = matches!(
            self.settings.mode,
            crate::settings::IsolationMode::Individual | crate::settings::IsolationMode::Group
        ) && crate::enrollment::enrollment_members().is_empty();
        let (mode, title, subtitle) = if state == "active" && voiceprint_missing {
            (
                crate::widgets::HeroMode::Transition,
                "Learning your voice",
                "talk normally — isolation engages automatically; enrolling in the Voice tab is stronger still",
            )
        } else if state == "active" {
            (
                crate::widgets::HeroMode::Active,
                "Isolating",
                "your voice is protected",
            )
        } else if state.contains("failed") || state.contains("error") {
            (
                crate::widgets::HeroMode::Error,
                "Attention",
                "the engine hit a problem — see below",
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
        let scan_spin = crate::anim::spin(now, self.anim_epoch, 6.0);
        crate::widgets::hero_ring(ui, mode, phase, scan_spin, intensity, title, subtitle);
        ui.add_space(6.0);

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

        // Failure guidance in plain language, where the user actually
        // looks — the hero says WHAT (attention) and this says HOW to fix
        // it. The restart loop burying this in a log tab is how users end
        // up stuck: platform-specific steps beat raw backend noise.
        if self.device_state.starts_with("failed") {
            ui.add_space(4.0);
            let guidance = if cfg!(target_os = "windows") {
                "Windows may be blocking the microphone. Open Settings → Privacy & security → Microphone, turn on both \"Microphone access\" and \"Let desktop apps access your microphone\", then press Start engine. If it still fails, check the input device in the Setup tab and copy diagnostics here."
            } else if cfg!(target_os = "macos") {
                "macOS may be blocking the microphone. Open System Settings → Privacy & Security → Microphone, enable Submarine, then press Start engine. If it still fails, check the input device in the Setup tab and copy diagnostics here."
            } else {
                "The engine could not start. Most often no working microphone was found: check the input device in the Setup tab, connect a microphone, then press Start engine. Copy diagnostics in Settings if it persists."
            };
            ui.label(
                egui::RichText::new(guidance)
                    .small()
                    .color(crate::theme::red()),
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
            // Grid, not nested horizontals: allocate_ui hands the child a
            // minimum, not a fixed width, so the bars drifted ~10px apart
            // (E2E-measured defect). Grid columns share edges by
            // construction.
            let input_level = self
                .engine_input_dbfs
                .map(|dbfs| ((dbfs + 60.0) / 60.0).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            crate::widgets::meter_row(
                ui,
                "raw microphone",
                &mut self.engine_meter_level,
                input_level,
                crate::theme::neutral_meter(),
            );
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
                    // The proactive version: nobody watches the app during
                    // the call itself. When the room wins continuously for
                    // 20 seconds the desktop gets one notification — then
                    // silence for ten minutes, because a product that nags
                    // is a product that gets uninstalled.
                    let now = std::time::Instant::now();
                    let since = self.room_competing_since.get_or_insert(now);
                    let cooled = self
                        .room_warned_at
                        .map(|at| at.elapsed() > std::time::Duration::from_secs(600))
                        .unwrap_or(true);
                    if since.elapsed() > std::time::Duration::from_secs(20) && cooled {
                        let _ = notify_rust::Notification::new()
                            .summary("Submarine — the room is competing with your voice")
                            .body("Move the microphone closer to your mouth — distance is the whole game.")
                            .show();
                        self.room_warned_at = Some(now);
                        self.room_competing_since = None;
                    }
                } else {
                    self.room_competing_since = None;
                }
            }
            // Output is the proof the pipeline is rendering, not just
            // hearing: input can move while inference silently stalls.
            let output_level = self
                .engine_output_dbfs
                .map(|dbfs| ((dbfs + 60.0) / 60.0).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            crate::widgets::meter_row(
                ui,
                "meetings hear",
                &mut self.engine_output_meter_level,
                output_level,
                crate::theme::green(),
            );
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
