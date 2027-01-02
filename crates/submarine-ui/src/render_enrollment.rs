//! Enrollment render section: record/re-record/delete per-device voice
//! samples and their quality feedback. An `impl SubmarineApp` extension
//! split out of render_main.rs to keep files under the size norm —
//! the body moved unchanged, behavior identical.

use crate::capture::start_capture;
use crate::enrollment::{
    enrollment_members, enrollment_noise_floor_db, enrollment_path_for, enrollment_quality_failure,
    enrollment_voice_to_room_db, friendly_capture_error, resample_to_16k, write_wav16,
};
use crate::settings::IsolationMode;
use eframe::egui;
use std::path::PathBuf;

impl crate::SubmarineApp {
    pub(crate) fn render_enrollment_section(&mut self, ui: &mut egui::Ui) {
        ui.label(crate::theme::heading("Voice enrollment"));
        ui.label(
            egui::RichText::new(
                "best in a quiet moment — or hold the mic close to your mouth in a loud room",
            )
            .small()
            .color(crate::theme::amber()),
        );
        ui.add_space(4.0);
        crate::widgets::enrollment_script_panel(ui);
        ui.add_space(4.0);
        // Scan-progress grammar while recording: the circular ring
        // filling toward 15 s, elapsed time inside, the record dot
        // pulsing with live voice level. Replaces the wall-of-text
        // status as the primary feedback — the text stays for detail.
        if self.recorder.is_some() {
            let now = std::time::Instant::now();
            let elapsed = self
                .recorder_started_at
                .map(|start| now.duration_since(start).as_secs_f32())
                .unwrap_or(0.0);
            let target = 15.0f32;
            let pulse = crate::anim::breathe(now, self.anim_epoch, 1.6);
            crate::widgets::record_ring(
                ui,
                elapsed / target,
                pulse,
                self.meter_level,
                elapsed.min(target),
                target,
            );
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| {
            let recording = self.recorder.is_some();
            let label = if recording {
                "Stop and save"
            } else {
                "Record enrollment"
            };
            // The one primary action on this tab renders filled — the
            // same hierarchy grammar as the wizard's primary buttons.
            let button = egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                .fill(if recording {
                    crate::theme::red()
                } else {
                    crate::theme::blue()
                })
                .min_size(egui::vec2(130.0, 28.0));
            if ui.add(button).clicked() {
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
                                let samples = crate::enrollment::select_voice_active_frames(&samples);
                                let voice_seconds = samples.len() as f32 / 16_000.0;
                            let Some(target) = self.next_enrollment_slot() else {
                                self.enrollment_status =
                                    "group full (8 members) — delete a member file first"
                                        .to_string();
                                return;
                            };
                            let saved = write_wav16(&target, &samples);
                            self.recording_device = None;
                            match saved {
                                Ok(()) => {
                                    let floor_db =
                                        enrollment_noise_floor_db(&recorded, source_rate);
                                    let base = format!(
                                        "enrolled {voice_seconds:.1}s of voice (from {seconds:.1}s) as {}",
                                        target
                                            .file_name()
                                            .map(|n| n.to_string_lossy().to_string())
                                            .unwrap_or_default()
                                    );
                                    let voice_to_room =
                                        enrollment_voice_to_room_db(&recorded, source_rate);
                                    self.enrollment_saved_at =
                                        Some(std::time::Instant::now());
                                    crate::enrollment::write_quality_sidecar(
                                        &target,
                                        &crate::enrollment::EnrollmentQuality {
                                            noise_floor_db: floor_db,
                                            voice_to_room_db: voice_to_room,
                                            voice_seconds,
                                        },
                                    );
                                    if voice_to_room < 15.0 {
                                        format!(
                                            "{base} — warning: the room was nearly as loud as your voice; isolation cannot separate that. Re-record with the mic much closer to your mouth — distance is the whole game"
                                        )
                                    } else if floor_db > -40.0 {
                                        format!(
                                            "{base} — warning: constant background noise in the recording weakens the isolation; re-record in a quieter moment when you can"
                                        )
                                    } else {
                                        base
                                    }
                                }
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
                            self.recorder_started_at = Some(std::time::Instant::now());
                            self.enrollment_status = "recording… speak naturally".to_string();
                        }
                        Err(error) => {
                            self.enrollment_status = friendly_capture_error(&error.to_string());
                        }
                    }
                }
            }
            // The escape hatch the noise warning demands: seeing "noisy"
            // mid-recording must not funnel the user into overwriting a
            // good voiceprint with a bad take — discarding costs nothing.
            if recording && ui.button("discard").clicked() {
                self.recorder_started_at = None;
                self.recorder = None;
                self.recording_device = None;
                self.enrollment_status = "recording discarded".to_string();
            }
            ui.label(&self.enrollment_status);
        });
        // The conversion moment payoff: enrollment succeeding is the point
        // the product starts working for this user — it earns the two
        // seconds of celebration every security product spends on a scan.
        if let Some(saved_at) = self.enrollment_saved_at {
            let t = saved_at.elapsed().as_secs_f32();
            if crate::widgets::success_check(ui, t) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(66));
            } else {
                self.enrollment_saved_at = None;
            }
        }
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
                    // The protection score: one glanceable word per voice,
                    // from metrics captured honestly at save time — the
                    // saved audio itself is voice-selected and cannot be
                    // re-measured. Enrollments predating the sidecar say so
                    // instead of guessing.
                    match crate::enrollment::read_quality_sidecar(path) {
                        Some(quality) => {
                            let grade = crate::enrollment::quality_grade(&quality);
                            let color = match grade {
                                "strong" => crate::theme::green(),
                                "fair" => crate::theme::amber(),
                                _ => crate::theme::red(),
                            };
                            // A filled pill, not colored text — scanline
                            // grammar: the eye finds the shape before it
                            // reads the word.
                            egui::Frame::new()
                                .fill(color)
                                .corner_radius(egui::CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(grade)
                                            .small()
                                            .color(egui::Color32::WHITE),
                                    );
                                })
                                .response
                                .on_hover_text(format!(
                                    "noise floor {:.0} dB, voice-to-room {:.0} dB — measured when recorded",
                                    quality.noise_floor_db, quality.voice_to_room_db
                                ));
                        }
                        None => {
                            ui.label(
                                egui::RichText::new("not measured")
                                    .small()
                                    .color(crate::theme::text_secondary()),
                            )
                            .on_hover_text("recorded before quality measurement existed — re-record to measure");
                        }
                    }
                    if ui.small_button("delete").clicked() {
                        remove = Some(path.clone());
                    }
                });
            }
            if let Some(path) = remove {
                let _ = std::fs::remove_file(crate::enrollment::quality_sidecar_path(&path));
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
    }
}
