//! Main window rendering: the eframe `update` implementation drawing the
//! status header, profile and mode controls, device pickers, enrollment,
//! test panel, and engine log each frame.

use crate::autostart::apply_autostart;
use crate::capture::start_capture;
use crate::devices_ui::{enumerate_output_devices, enumerate_selectable_inputs};
use crate::enrollment::{
    enrollment_members, enrollment_path, enrollment_path_for, enrollment_quality_failure,
    friendly_capture_error, friendly_input_warning, resample_to_16k, write_wav16,
};
use crate::settings::{IsolationMode, Profile};
use crate::testpanel::start_playback;
use crate::widgets::level_bar;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

impl eframe::App for crate::SubmarineApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Krisp-style close behavior: the window close button hides to the
        // tray instead of quitting — the engine keeps running and the tray
        // menu's Quit is the real exit. Without a tray watcher the close
        // falls through to a normal quit, otherwise the app would become
        // unreachable.
        let tray_present = self
            .tray_state
            .as_ref()
            .and_then(|state| state.lock().ok())
            .map(|state| state.available.load(Ordering::Acquire))
            .unwrap_or(false);
        if !self.quitting && tray_present && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.window_visible = false;
            // Minimized works on both X11 and native Wayland; Visible(false)
            // is a no-op on Wayland, which would cancel the close without
            // hiding anything.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.pump_engine_events();
        self.handle_tray_commands(ctx);
        self.handle_driver_install(ctx);
        self.sync_tray_state();
        ctx.request_repaint_after(std::time::Duration::from_millis(250));

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.wizard_step.is_some() {
                self.render_wizard(ui);
                return;
            }
            // The full member list plus settings can exceed the default
            // window height; the whole panel scrolls so nothing becomes
            // unreachable without resizing.
            egui::ScrollArea::vertical().show(ui, |ui| {
                // Center the content in a bounded column: on a maximized or
                // wide window the controls otherwise cling to the upper-left
                // corner with dead space everywhere else (E2E visual defect).
                let content_width = 520.0_f32;
                let available = ui.available_width();
                if available > content_width + 24.0 {
                    ui.horizontal(|ui| {
                        ui.add_space((available - content_width) / 2.0);
                        // allocate_ui would inherit the horizontal layout of
                        // this centering row and smear every control into a
                        // single inline row (E2E-verified defect); the column
                        // layout must be forced back to vertical explicitly.
                        ui.allocate_ui_with_layout(
                            egui::vec2(content_width, ui.available_height()),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                self.render_main_column(ui);
                            },
                        );
                    });
                } else {
                    self.render_main_column(ui);
                }
            });
        });
    }
}

impl crate::SubmarineApp {
    fn render_main_column(&mut self, ui: &mut egui::Ui) {
        ui.heading(egui::RichText::new("Submarine").size(26.0));
        ui.label(
            egui::RichText::new("Real-time voice isolation for calls").color(egui::Color32::GRAY),
        );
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
                ("Stop engine", egui::Color32::from_rgb(140, 42, 42))
            } else {
                ("Start engine", egui::Color32::from_rgb(36, 110, 56))
            };
            if ui
                .add(
                    egui::Button::new(button)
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
                egui::Color32::from_rgb(64, 200, 100)
            } else if state.contains("failed") || state.contains("error") {
                egui::Color32::from_rgb(220, 80, 70)
            } else if state == "stopped" {
                egui::Color32::GRAY
            } else {
                egui::Color32::from_rgb(230, 180, 60)
            };
            // Drawn circle rather than a unicode bullet: egui's
            // default font has no ● glyph and renders tofu.
            let (dot_rect, _) =
                ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot_rect.center(), 6.0, dot_color);
            ui.label(egui::RichText::new(state).strong());
        });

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
                    egui::Color32::from_rgb(140, 150, 170),
                );
            });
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
                    egui::Color32::from_rgb(230, 180, 60)
                } else {
                    egui::Color32::from_rgb(140, 150, 170)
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
                                    .color(egui::Color32::from_rgb(230, 180, 60)),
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
                egui::Color32::from_rgb(220, 80, 70),
                egui::RichText::new(
                    "Voice model not found — the engine cannot start. \
                             Run scripts/download-models.sh in your checkout, \
                             or use a release archive (models are bundled).",
                )
                .strong(),
            );
        }

        ui.add_space(8.0);
        ui.separator();
        ui.label(
            egui::RichText::new("Performance profile")
                .strong()
                .size(16.0),
        );
        ui.horizontal(|ui| {
            for (profile, label, hint) in [
                (Profile::Low, "Low", "oldest hardware, least CPU"),
                (Profile::Balanced, "Balanced", "default"),
                (Profile::Strong, "Strong", "best quality, more CPU"),
            ] {
                if ui
                    .radio_value(&mut self.settings.profile, profile, label)
                    .on_hover_text(hint)
                    .changed()
                {
                    self.engine_setting_changed();
                }
            }
        });

        ui.add_space(4.0);
        ui.label(egui::RichText::new("Isolation mode").strong().size(16.0));
        let previous_mode = self.settings.mode;
        egui::ComboBox::from_id_salt("mode")
            .selected_text(self.settings.mode.label())
            .show_ui(ui, |ui| {
                for mode in [
                    IsolationMode::Individual,
                    IsolationMode::Group,
                    IsolationMode::GroupNoFilter,
                ] {
                    ui.selectable_value(&mut self.settings.mode, mode, mode.label());
                }
            });
        if self.settings.mode != previous_mode {
            self.engine_setting_changed();
        }

        ui.add_space(4.0);
        ui.label(egui::RichText::new("Input device").strong().size(16.0));
        let selected = self
            .settings
            .input_device
            .as_deref()
            .and_then(|value| {
                self.devices
                    .iter()
                    .find(|(_, candidate)| candidate == value)
                    .map(|(label, _)| label.clone())
            })
            // A saved device missing from the current enumeration —
            // unplugged — still displays its raw value so the user
            // can see what the engine is being asked for.
            .or_else(|| self.settings.input_device.clone())
            .unwrap_or_else(|| "system default".to_string());
        egui::ComboBox::from_id_salt("device")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(self.settings.input_device.is_none(), "system default")
                    .clicked()
                {
                    self.settings.input_device = None;
                    self.engine_setting_changed();
                }
                for (label, value) in self.devices.clone() {
                    if ui
                        .selectable_label(
                            self.settings.input_device.as_deref() == Some(value.as_str()),
                            &label,
                        )
                        .clicked()
                    {
                        self.settings.input_device = Some(value);
                        self.engine_setting_changed();
                    }
                }
            });
        if ui.button("Refresh devices").clicked() {
            self.devices = enumerate_selectable_inputs();
            self.output_devices = enumerate_output_devices();
        }

        // Linux routes through the automatic user-session virtual
        // microphone; explicit output selection only makes sense on
        // Windows/macOS, where cpal device names are not PulseAudio
        // sink names and the engine's named-route lookup applies.
        if cfg!(not(target_os = "linux")) {
            ui.add_space(4.0);
            ui.label("Output device");
            let output_selected = self
                .settings
                .output_device
                .clone()
                .unwrap_or_else(|| "virtual microphone (auto)".to_string());
            egui::ComboBox::from_id_salt("output_device")
                .selected_text(output_selected)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            self.settings.output_device.is_none(),
                            "virtual microphone (auto)",
                        )
                        .clicked()
                    {
                        self.settings.output_device = None;
                        self.engine_setting_changed();
                    }
                    for device in self.output_devices.clone() {
                        if ui
                            .selectable_label(
                                self.settings.output_device.as_deref() == Some(device.as_str()),
                                &device,
                            )
                            .clicked()
                        {
                            self.settings.output_device = Some(device);
                            self.engine_setting_changed();
                        }
                    }
                });
            ui.label(
                "Pick your virtual cable's playback device (for example 'CABLE Input' on Windows)",
            );

            // Windows-only driver onboarding: no cable device means the
            // virtual microphone does not exist yet, so Zoom/Teams cannot
            // receive isolated audio at all. The one-click install is the
            // user-approved flow: the app downloads the vendor installer
            // and Windows shows a single UAC prompt.
            // Cable appeared but nothing is selected yet — default onto it
            // automatically. This is what closes the install→works loop the
            // user asked for: they click install, approve UAC, and the next
            // engine start routes isolated audio into the cable without them
            // understanding what a playback endpoint is. An explicit later
            // choice is never overridden (this only fires when unset).
            if cfg!(target_os = "windows") && self.settings.output_device.is_none() {
                if let Some(cable) = self
                    .output_devices
                    .iter()
                    .find(|name| name.contains(crate::driver_install::CABLE_NAME_FRAGMENT))
                    .cloned()
                {
                    self.settings.output_device = Some(cable);
                    self.engine_setting_changed();
                }
            }
            if cfg!(target_os = "windows")
                && !crate::driver_install::cable_present(&self.output_devices)
            {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "No virtual microphone found — Zoom/Teams cannot hear your isolated voice yet.",
                    )
                    .color(egui::Color32::from_rgb(230, 180, 60)),
                );
                let installing = self.driver_install_rx.is_some();
                let label = if installing {
                    "downloading installer…"
                } else {
                    "Install virtual microphone (one-time, admin)"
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
        }

        self.render_meeting_guidance(ui);

        ui.add_space(8.0);
        ui.separator();
        ui.label(egui::RichText::new("Voice enrollment").strong().size(16.0));
        ui.label(
            egui::RichText::new(
                "best results in a quiet moment — noise in the recording weakens the isolation",
            )
            .small()
            .color(egui::Color32::from_rgb(230, 180, 60)),
        );
        ui.horizontal(|ui| {
            let recording = self.recorder.is_some();
            let label = if recording {
                "Stop and save"
            } else {
                "Record enrollment"
            };
            if ui.button(label).clicked() {
                if recording {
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
                            let Some(target) = self.next_enrollment_slot() else {
                                self.enrollment_status =
                                    "group full (8 members) — delete a member file first"
                                        .to_string();
                                return;
                            };
                            let saved = write_wav16(&target, &samples);
                            self.recording_device = None;
                            match saved {
                                Ok(()) => format!(
                                    "enrolled ({seconds:.1}s) as {}",
                                    target
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_default()
                                ),
                                Err(error) => format!("save failed: {error}"),
                            }
                        };
                    }
                } else if self.recorder.is_none() && self.next_enrollment_slot().is_none() {
                    self.enrollment_status =
                        "group full (8 members) — delete a member file first".to_string();
                } else {
                    match start_capture(self.settings.input_device.as_deref()) {
                        Ok(recorder) => {
                            self.recording_device = self.settings.input_device.clone();
                            self.recorder = Some(recorder);
                            self.enrollment_status = "recording… speak naturally".to_string();
                        }
                        Err(error) => {
                            self.enrollment_status = friendly_capture_error(&error.to_string());
                        }
                    }
                }
            }
            ui.label(&self.enrollment_status);
        });
        self.render_meter(ui);

        // Group member management: enrolled voices are biometric data the
        // user must be able to inspect and delete individually.
        let members = enrollment_members();
        if !members.is_empty() {
            ui.add_space(4.0);
            ui.label("Enrolled voices");
            let mut remove: Option<PathBuf> = None;
            for (index, path) in &members {
                ui.horizontal(|ui| {
                    let role = if *index == 1 { "you" } else { "member" };
                    ui.label(format!(
                        "{role} — {}",
                        path.file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default()
                    ));
                    if ui.small_button("delete").clicked() {
                        remove = Some(path.clone());
                    }
                });
            }
            if let Some(path) = remove {
                match std::fs::remove_file(&path) {
                    Ok(()) => {
                        self.enrollment_status = format!(
                            "removed {}",
                            path.file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default()
                        );
                        // A running engine still carries the deleted
                        // voice's isolation stream: without a restart it
                        // keeps passing that voice after the UI reported
                        // it removed. Restart so deletion takes effect —
                        // but only when the voice is actually loaded:
                        // passthrough mode runs no isolation streams at
                        // all, and Individual mode only loads the primary
                        // enrollment, so restarting there would interrupt
                        // the call's virtual microphone for nothing.
                        // The running engine's mode decides, not the
                        // dropdown: switching modes does not reconfigure
                        // a live engine, so a Group engine keeps passing
                        // deleted secondaries even after the user selects
                        // Individual in the UI.
                        let active_mode = self.engine_mode.unwrap_or(self.settings.mode);
                        let in_use = match active_mode {
                            IsolationMode::GroupNoFilter => false,
                            IsolationMode::Group => true,
                            IsolationMode::Individual => {
                                // Compare against the voiceprint the engine
                                // actually loaded at start — not what it
                                // would load now — so deleting an unused
                                // fallback never cuts call audio, and
                                // deleting the active one always restarts.
                                Some(path.clone()) == self.engine_enrollment_file
                            }
                        };
                        if in_use && self.engine.is_some() {
                            let resume_mode = active_mode;
                            self.kill_engine();
                            // Restarting applies the settings dropdown's
                            // current mode — but the user only touched
                            // enrollment, so resume what was running. A
                            // mode switch the user actually wants is
                            // applied by pressing start/stop or is already
                            // pending for the next manual start.
                            // No isolation mode can start without at
                            // least one enrolled voice — restarting with
                            // an empty enrollment list would just fail
                            // into the auto-recovery retry loop.
                            let can_restart = match resume_mode {
                                IsolationMode::GroupNoFilter => true,
                                IsolationMode::Individual => {
                                    enrollment_path_for(self.settings.input_device.as_deref())
                                        .exists()
                                }
                                IsolationMode::Group => !enrollment_members().is_empty(),
                            };
                            if can_restart {
                                self.start_engine_with_mode(resume_mode);
                                // kill_engine() above marked this a manual
                                // stop, but the deletion restart is part of
                                // normal operation — re-arm auto-recovery
                                // or the next unexpected exit leaves the
                                // virtual microphone offline.
                                self.user_stopped = false;
                                self.restart_attempts = 0;
                                self.enrollment_status
                                    .push_str(" — engine restarted to apply");
                            } else {
                                // Deleting the only voice Individual mode
                                // can use leaves nothing to restart into.
                                self.enrollment_status
                                    .push_str(" — engine stopped; enroll again to restart");
                            }
                        }
                    }
                    Err(error) => {
                        self.enrollment_status = format!("delete failed: {error}");
                    }
                }
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.label(
            egui::RichText::new("Test your isolation")
                .strong()
                .size(16.0),
        );
        ui.add_space(4.0);
        self.render_test_panel(ui);

        ui.add_space(8.0);
        ui.separator();
        if ui
            .checkbox(
                &mut self.settings.start_with_computer,
                "Start with computer",
            )
            .changed()
        {
            apply_autostart(self.settings.start_with_computer);
            self.settings.save();
        }
        if ui
            .checkbox(&mut self.settings.minimize_to_tray, "Minimize to tray")
            .changed()
        {
            self.settings.save();
        }
        if ui
            .checkbox(&mut self.settings.enrichment, "Voice enrichment")
            .on_hover_text("high-pass, presence EQ and compressor on the isolated voice")
            .changed()
        {
            self.settings.save();
        }

        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
                    if ui
                        .button("Copy diagnostics")
                        .on_hover_text(
                            "copies versions, settings, device state and the recent engine log — paste it into a bug report",
                        )
                        .clicked()
                    {
                        let report = self.diagnostics_report();
                        ui.ctx().copy_text(report);
                        self.diagnostics_copied_at = Some(std::time::Instant::now());
                    }
                    if let Some(copied) = self.diagnostics_copied_at {
                        if copied.elapsed() < std::time::Duration::from_secs(2) {
                            ui.label(
                                egui::RichText::new("copied")
                                    .color(egui::Color32::from_rgb(80, 200, 120)),
                            );
                            // The confirmation expires on a timer — drive the
                            // repaint clock or it would linger until the next
                            // interaction.
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(300));
                        } else {
                            self.diagnostics_copied_at = None;
                        }
                    }
                });
        ui.label("Engine log");
        egui::ScrollArea::vertical()
            .max_height(160.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &self.engine_log {
                    ui.monospace(line);
                }
            });
    }

    /// The "I installed it — now what?" answer: where to pick the virtual
    /// microphone inside each meeting app. Shown only while the routing
    /// half exists (Linux virtual mic ready, or Windows cable installed)
    /// because earlier than that the instructions are noise.
    fn render_meeting_guidance(&self, ui: &mut egui::Ui) {
        let mic_name = if cfg!(target_os = "linux") {
            // device.description of the remap-source — how PulseAudio and
            // PipeWire apps actually list it in their microphone pickers.
            Some("Submarine_Microphone")
        } else if cfg!(target_os = "windows")
            && crate::driver_install::cable_present(&self.output_devices)
        {
            Some("CABLE Output")
        } else {
            None
        };
        let Some(mic_name) = mic_name else {
            return;
        };
        ui.add_space(8.0);
        ui.separator();
        ui.label(
            egui::RichText::new("Use it in your meetings")
                .strong()
                .size(16.0),
        );
        ui.label(
            egui::RichText::new(format!(
                "In each app, open its audio settings and choose \"{mic_name}\" as the microphone:"
            ))
            .small(),
        );
        for (app, path) in [
            ("Zoom", "Settings > Audio > Microphone"),
            ("Microsoft Teams", "Settings > Devices > Microphone"),
            ("Google Meet", "Settings > Audio > Microphone"),
            ("Discord", "Settings > Voice & Video > Input Device"),
        ] {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(app).strong().small());
                ui.label(egui::RichText::new(path).small().weak());
            });
        }
    }
}
