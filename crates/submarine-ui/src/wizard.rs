//! First-run onboarding wizard rendering.

use crate::capture::start_capture;
use crate::enrollment::{
    enrollment_quality_failure, enrollment_write_path, friendly_capture_error, resample_to_16k,
    write_wav16,
};
use crate::testpanel::TestPhase;
use eframe::egui;

impl crate::SubmarineApp {
    /// Primary wizard actions render filled and larger than utility buttons
    /// so the next step is always the most visible thing on screen.
    fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
        ui.add(
            egui::Button::new(
                egui::RichText::new(label)
                    .size(15.0)
                    .color(egui::Color32::WHITE),
            )
            .fill(crate::theme::blue())
            .min_size(egui::vec2(140.0, 32.0)),
        )
    }

    /// First-run onboarding: welcome → input device → voice enrollment → done.
    /// Deliberately linear and minimal, like the face-enrollment flow on
    /// phones: one decision per screen.
    pub(crate) fn render_wizard_body(&mut self, ui: &mut egui::Ui) {
        let step = self.wizard_step.unwrap_or(0);
        if step as i32 != self.wizard_last_step {
            self.wizard_last_step = step as i32;
            self.wizard_step_switched_at = std::time::Instant::now();
        }
        ui.add_space(30.0);
        ui.heading(match step {
            0 => "Welcome to Submarine",
            1 => "Choose your microphone",
            2 => "Enroll your voice",
            3 => "Hear the difference",
            _ => "You're all set",
        });
        ui.add_space(4.0);
        // Progress dots: onboarding anxiety drops when the end is visible.
        // Drawn circles rather than text glyphs: egui's default font has no
        // bullet glyphs and renders tofu boxes.
        ui.horizontal(|ui| {
            for i in 0..5 {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(16.0, 12.0), egui::Sense::hover());
                let color = if i == step {
                    crate::theme::blue()
                } else {
                    crate::theme::border()
                };
                ui.painter().circle_filled(rect.center(), 4.0, color);
            }
        });
        ui.add_space(12.0);
        match step {
            0 => {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    // The product glyph as the welcome visual — first contact
                    // should look like a product, not a form. Breathing gently:
                    // the motion grammar that runs through the whole app.
                    {
                        let now = std::time::Instant::now();
                        let phase = crate::anim::breathe(now, self.anim_epoch, 3.2);
                        crate::widgets::hero_ring(
                            ui,
                            crate::widgets::HeroMode::Active,
                            phase,
                            crate::anim::spin(now, self.anim_epoch, 6.0),
                            0.0,
                            "Submarine",
                            "your voice, isolated",
                        );
                    }
                    ui.add_space(12.0);
                    ui.label(
                        "Submarine isolates your voice from office noise and other \
                         people's voices in real time, and gives meeting apps \
                         a clean virtual microphone.",
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("Setup takes about a minute.")
                            .small()
                            .color(crate::theme::text_secondary()),
                    );
                    ui.add_space(20.0);
                    if Self::primary_button(ui, "Get started").clicked() {
                        self.wizard_step = Some(1);
                    }
                    ui.add_space(4.0);
                    if ui.button("Skip setup").clicked() {
                        self.wizard_step = None;
                    }
                });
            }
            1 => {
                ui.label("Pick the microphone you use for calls:");
                ui.add_space(6.0);
                if self.devices.is_empty() {
                    // The VM-with-no-mic case confused users in E2E: an empty
                    // list with no explanation. Say what is wrong and what to do.
                    ui.label(
                        egui::RichText::new(
                            "No microphones found. Connect a microphone or headset, then restart the app — or continue with the system default and enroll later.",
                        )
                        .color(crate::theme::amber()),
                    );
                    // Enumeration errors used to vanish silently — the user
                    // saw an empty list with no idea the OS had refused the
                    // query (Windows field report). Show the actual reason.
                    if let Some(error) = crate::devices_ui::last_enumeration_error() {
                        ui.label(egui::RichText::new(format!("system error: {error}")).small());
                    }
                    ui.add_space(6.0);
                }
                let mut selection = self.settings.input_device.clone();
                for (label, value) in self.devices.clone() {
                    let selected = selection.as_deref() == Some(value.as_str());
                    if ui.selectable_label(selected, &label).clicked() {
                        selection = Some(value);
                    }
                }
                if ui
                    .selectable_label(selection.is_none(), "system default")
                    .clicked()
                {
                    selection = None;
                }
                // Hotplug mid-wizard: the list was enumerated at entry, but
                // a microphone plugged in while the wizard is open only
                // appears after a manual refresh.
                if ui
                    .button("refresh list")
                    .on_hover_text("scan again — use after plugging in a microphone")
                    .clicked()
                {
                    self.devices = crate::devices_ui::enumerate_selectable_inputs();
                }
                if selection != self.settings.input_device {
                    self.settings.input_device = selection;
                    self.settings.save();
                }
                ui.add_space(16.0);
                if Self::primary_button(ui, "Continue").clicked() {
                    self.wizard_step = Some(2);
                }
            }
            2 => {
                ui.label(
                    "Record your natural speaking voice — 5 seconds works, \
                     15 seconds of reading a few sentences isolates measurably \
                     better. Submarine learns what you sound like — like face \
                     unlock, but for your voice. The recording never leaves \
                     this device.",
                );
                ui.add_space(6.0);
                // Measured in docs/office-babble.md: noise baked into the
                // enrollment costs a measured 8.6 dB of interferer
                // suppression (bench harness, validation fixtures), and
                // spectral cleanup of the recording recovers only 2 dB of
                // that — so the quiet moment matters, and the close-talk
                // fallback is the physically real alternative: voice a few
                // centimeters from the mic is far louder than room noise
                // meters away, whatever the room.
                ui.label(
                    egui::RichText::new(
                        "Best results in a quiet moment. Loud room? Hold the \
                         microphone close to your mouth while recording — \
                         close speech drowns out the noise around you.",
                    )
                    .color(crate::theme::amber()),
                );
                ui.add_space(8.0);
                crate::widgets::enrollment_script_panel(ui);
                ui.add_space(10.0);
                let recording = self.recorder.is_some();
                let label = if recording {
                    "Stop and save"
                } else {
                    "Start recording"
                };
                if recording {
                    // Same scan-progress grammar as the main panel: the
                    // ring toward 15 s, live voice-reactive dot. First-run
                    // users enroll here — the primary audience.
                    let now = std::time::Instant::now();
                    let elapsed = self
                        .recorder_started_at
                        .map(|start| now.duration_since(start).as_secs_f32())
                        .unwrap_or(0.0);
                    let target = 15.0f32;
                    let pulse = crate::anim::breathe(now, self.anim_epoch, 1.6);
                    ui.vertical_centered(|ui| {
                        crate::widgets::record_ring(
                            ui,
                            elapsed / target,
                            pulse,
                            self.meter_level,
                            elapsed.min(target),
                            target,
                        );
                    });
                    ui.add_space(6.0);
                }
                let record_button =
                    egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                        .fill(if recording {
                            crate::theme::red()
                        } else {
                            crate::theme::blue()
                        })
                        .min_size(egui::vec2(130.0, 28.0));
                if ui.add(record_button).clicked() {
                    if recording {
                        self.recorder_started_at = None;
                        if let Some(recorder) = self.recorder.take() {
                            let recorded = recorder.take_samples();
                            let source_rate = recorder.source_rate();
                            let (clipped, total) = recorder.clip_counters();
                            drop(recorder);
                            let seconds = recorded.len() as f32 / source_rate as f32;
                            let clip_ratio = if total > 0 {
                                clipped as f32 / total as f32
                            } else {
                                0.0
                            };
                            self.enrollment_status = if let Some(reason) =
                                enrollment_quality_failure(&recorded, source_rate, clip_ratio)
                            {
                                reason
                            } else {
                                let samples = resample_to_16k(&recorded, source_rate);
                                let samples =
                                    crate::enrollment::select_voice_active_frames(&samples);
                                let voice_seconds = samples.len() as f32 / 16_000.0;
                                match write_wav16(
                                    &enrollment_write_path(self.settings.input_device.as_deref()),
                                    &samples,
                                ) {
                                    Ok(()) => {
                                        // Same save-time noise check as the
                                        // main panel — first-time users enroll
                                        // here, so missing it meant the primary
                                        // audience never saw the warning.
                                        let floor_db = crate::enrollment::enrollment_noise_floor_db(
                                            &recorded,
                                            source_rate,
                                        );
                                        let ratio_db =
                                            crate::enrollment::enrollment_voice_to_room_db(
                                                &recorded,
                                                source_rate,
                                            );
                                        self.enrollment_saved_at = Some(std::time::Instant::now());
                                        self.enrollment_noise_warning = floor_db > -40.0;
                                        self.enrollment_room_competes = ratio_db < 15.0;
                                        crate::enrollment::write_quality_sidecar(
                                            &enrollment_write_path(
                                                self.settings.input_device.as_deref(),
                                            ),
                                            &crate::enrollment::EnrollmentQuality {
                                                noise_floor_db: floor_db,
                                                voice_to_room_db: ratio_db,
                                                voice_seconds,
                                            },
                                        );
                                        self.wizard_step = Some(3);
                                        format!(
                                            "enrolled {voice_seconds:.1}s of voice (from {seconds:.1}s)"
                                        )
                                    }
                                    Err(error) => format!("save failed: {error}"),
                                }
                            };
                        }
                    } else {
                        match start_capture(self.settings.input_device.as_deref()) {
                            Ok(recorder) => {
                                self.recording_device = self.settings.input_device.clone();
                                self.recorder = Some(recorder);
                                self.recorder_started_at = Some(std::time::Instant::now());
                                self.enrollment_status = "recording… speak naturally".to_string();
                            }
                            Err(error) => {
                                self.enrollment_status = friendly_capture_error(&error.to_string());
                            }
                        }
                    }
                }
                self.render_meter(ui);
                ui.label(&self.enrollment_status);
                ui.add_space(8.0);
                if ui.button("Skip for now").clicked() {
                    // Dropping the recorder stops the microphone stream —
                    // skipping must not leave audio buffering in the background.
                    self.recorder = None;
                    self.wizard_step = None;
                }
            }
            3 => {
                if self.enrollment_room_competes {
                    // The measured extraction failure mode: room bed at the
                    // voice's own level. First-run users are exactly the
                    // laptop-mic-across-the-desk population, so the wizard
                    // carries the strongest form of the proximity message.
                    ui.label(
                        egui::RichText::new(
                            "the room was nearly as loud as your voice — isolation \
                             cannot separate that. Re-record with the microphone \
                             much closer to your mouth; distance is the whole game",
                        )
                        .small()
                        .color(crate::theme::red()),
                    );
                    ui.add_space(6.0);
                } else if self.enrollment_noise_warning {
                    ui.label(
                        egui::RichText::new(
                            "your enrollment had constant background noise — \
                             isolation will be weaker; re-record in a quieter \
                             moment or with the mic closer when you can",
                        )
                        .small()
                        .color(crate::theme::amber()),
                    );
                    ui.add_space(6.0);
                }
                ui.label(
                    "Optional but recommended: hear what the isolation \
                     actually does with your own voice and room.",
                );
                ui.add_space(8.0);
                self.render_test_panel(ui);
                ui.add_space(12.0);
                if Self::primary_button(ui, "Continue").clicked() {
                    self.playback = None;
                    self.test_capture = None;
                    self.test_phase = TestPhase::Idle;
                    self.wizard_step = Some(4);
                }
            }
            _ => {
                // The device name differs by platform: the PulseAudio remap
                // source on Linux, the VB-CABLE endpoint on Windows. macOS
                // has no virtual mic yet — say the honest thing there.
                #[cfg(target_os = "windows")]
                let pick_copy = "Voice enrolled. Start the engine and select \
                     'CABLE Output' as your mic in Zoom or Teams.";
                #[cfg(target_os = "macos")]
                let pick_copy = "Voice enrolled. Meeting routing is not built \
                     on macOS yet — you can test your isolation in the panel below.";
                #[cfg(all(unix, not(target_os = "macos")))]
                let pick_copy = "Voice enrolled. Start the engine and select \
                     'Submarine_Microphone' as your mic in Zoom or Teams.";
                ui.label(pick_copy);
                // The driver seam: on Windows the pick-copy above names a
                // device that does not exist until the cable driver is
                // installed — offering the install right here, inside the
                // wizard, is the difference between seamless and a dead end
                // the user has to hunt through tabs to resolve.
                #[cfg(target_os = "windows")]
                if !crate::driver_install::cable_present(&self.output_devices) {
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new(
                            "one more step: Windows needs the virtual microphone driver (one-time, admin)",
                        )
                        .small()
                        .color(crate::theme::amber()),
                    );
                    let installing = self.driver_install_rx.is_some();
                    let label = if installing {
                        "downloading installer…"
                    } else {
                        "Install virtual microphone"
                    };
                    if ui
                        .add_enabled(!installing, egui::Button::new(label))
                        .clicked()
                    {
                        let (tx, rx) = std::sync::mpsc::channel();
                        self.driver_install_rx = Some(rx);
                        std::thread::spawn(move || {
                            let _ = tx.send(crate::driver_install::download_and_launch_installer());
                        });
                    }
                    if !self.driver_install_msg.is_empty() {
                        ui.label(egui::RichText::new(&self.driver_install_msg).small());
                    }
                }
                ui.add_space(16.0);
                // Re-entry change detection: restarting an engine whose
                // input route never changed interrupts live call audio
                // for nothing — the virtual microphone drops for the
                // restart window. First-run entry never sets the marker,
                // which correctly reads as "changed".
                // Read, never take: this render pass runs many times
                // before the click, and consuming the marker on the first
                // frame would make every finish look like a change.
                let device_changed = self
                    .wizard_entry_device
                    .as_ref()
                    .is_none_or(|entry| entry.as_deref() != self.settings.input_device.as_deref());
                // Re-enrollment is the other reason to re-enter: a save
                // during this pass leaves the running engine holding the
                // old voiceprint, so it must restart even when the
                // microphone never changed.
                // Voiceprint-using modes only: in no-filter mode the engine
                // never reads an enrollment, so re-enrolling changes nothing
                // and restarting would interrupt call audio for zero effect.
                let uses_voiceprint = !matches!(
                    self.settings.mode,
                    crate::settings::IsolationMode::GroupNoFilter
                );
                let enrollment_changed = uses_voiceprint
                    && self
                        .wizard_entry_enrollment_at
                        .as_ref()
                        .is_some_and(|entry| *entry != self.enrollment_saved_at);
                let restart_needed = device_changed || enrollment_changed;
                if Self::primary_button(ui, "Finish and start engine").clicked() {
                    self.wizard_step = None;
                    // Re-entry with the engine already running: a bare
                    // start would spawn a second engine, and a no-op would
                    // leave capture on the pre-wizard microphone. Stop
                    // first so the fresh start picks up the wizard's
                    // device choice either way — but only when the choice
                    // actually changed.
                    if self.engine.is_some() && restart_needed {
                        // stop_engine clears the engine_enabled intent
                        // that engine_events only re-arms once the
                        // replacement reports active; an exit inside that
                        // window would silently drop start-on-launch. The
                        // user provably wanted the engine running — carry
                        // the intent across the restart.
                        let was_enabled = self.settings.engine_enabled;
                        self.stop_engine();
                        self.start_engine();
                        if was_enabled {
                            self.settings.engine_enabled = true;
                            self.settings.save();
                        }
                    } else if self.engine.is_none() {
                        self.start_engine();
                    }
                }
                // The quiet exit is secondary chrome, not a second primary
                // action — two filled blue buttons read as a coin flip.
                if ui.button("Finish without starting").clicked() {
                    self.wizard_step = None;
                    // A running engine keeps the pre-wizard input route —
                    // restart it so the microphone picked in the wizard is
                    // the one actually captured. Unchanged means no
                    // restart at all: never interrupt call audio for a
                    // look-but-don't-touch pass.
                    if restart_needed {
                        let was_enabled = self.settings.engine_enabled;
                        self.engine_setting_changed();
                        if was_enabled && !self.settings.engine_enabled {
                            self.settings.engine_enabled = true;
                            self.settings.save();
                        }
                    }
                }
            }
        }
        // Step transitions dissolve in, same grammar as the main-app tab
        // fade — first contact should not feel like a different product.
        let fade_t = self.wizard_step_switched_at.elapsed().as_secs_f32() / 0.18;
        if fade_t < 1.0 {
            let alpha = ((1.0 - crate::anim::ease_out_cubic(fade_t)) * 255.0) as u8;
            if alpha > 4 {
                let overlay = crate::theme::app_bg().gamma_multiply(alpha as f32 / 255.0);
                ui.painter().rect_filled(ui.max_rect(), 0.0, overlay);
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
    }
}
