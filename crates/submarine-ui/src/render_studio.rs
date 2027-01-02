//! Studio card rendering: pick a recording, clean it on-device, save a WAV.

use crate::enrollment::enrollment_members;
use eframe::egui;

impl crate::SubmarineApp {
    pub(crate) fn render_studio(&mut self, ui: &mut egui::Ui) {
        // Poll the worker first so a finished job updates in this frame.
        let mut finished = false;
        if let Some(job) = &self.studio_job
            && let Ok(result) = job.result_rx.try_recv()
        {
            match result {
                Ok((input, output)) => {
                    self.studio_status = format!("saved {}", output.display());
                    self.studio_input = Some(input);
                    self.studio_output = Some(output);
                    self.studio_finished_at = Some(std::time::Instant::now());
                }
                Err(reason) => {
                    self.studio_status = reason;
                    self.studio_input = None;
                    self.studio_output = None;
                }
            }
            finished = true;
        }
        if finished {
            self.studio_job = None;
        }
        if self.studio_playing {
            let done = self
                .playback
                .as_ref()
                .map(|playback| playback.done.load(std::sync::atomic::Ordering::Relaxed))
                .unwrap_or(true);
            if done {
                self.playback = None;
                self.studio_playing = false;
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        }

        ui.label(
            "Clean a recording you already have — same isolation, fully on this computer, no upload.",
        );
        ui.add_space(4.0);

        if let Some(job) = &self.studio_job {
            let done = job.progress.0.load(std::sync::atomic::Ordering::Relaxed);
            let total = job.progress.1.load(std::sync::atomic::Ordering::Relaxed);
            let fraction = if total > 0 {
                done as f32 / total as f32
            } else {
                0.0
            };
            ui.horizontal(|ui| {
                crate::widgets::progress_ring(
                    ui,
                    fraction,
                    &format!("{}%", (fraction * 100.0) as u32),
                );
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(if total == 0 {
                        "loading the voice model…".to_string()
                    } else {
                        format!("cleaning — {done} of {total} chunks")
                    })
                    .small()
                    .color(crate::theme::text_secondary()),
                );
            });
            // The bar only moves when frames repaint.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        } else {
            let enrolled = !enrollment_members().is_empty();
            // Drop zone: the inviting empty-state grammar — a dashed target
            // that lights up when a file hovers over it. Dragging a file
            // onto the app is what non-technical users actually try first.
            let hovering = !ui.ctx().input(|i| i.raw.hovered_files.is_empty());
            let frame = egui::Frame::new()
                .fill(if hovering {
                    crate::theme::blue().gamma_multiply(0.12)
                } else {
                    egui::Color32::TRANSPARENT
                })
                .stroke(egui::Stroke::new(
                    1.5f32,
                    if hovering {
                        crate::theme::blue()
                    } else {
                        // Stronger than the hairline card border — the zone
                        // must read as a target even before anything hovers
                        // (validation-pass nit: nearly invisible in light).
                        crate::theme::neutral_meter()
                    },
                ))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(12, 18));
            let _zone = frame
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(if hovering {
                                "drop it — we take it from here"
                            } else {
                                "drop a recording here — or click to browse"
                            })
                            .size(13.0)
                            .color(if hovering {
                                crate::theme::blue()
                            } else {
                                // Primary-text contrast for the action line —
                                // secondary was the least readable text in the
                                // app (validation nit); the format hint below
                                // keeps the quiet tier.
                                crate::theme::text_primary()
                            }),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new("wav, mp3, m4a, flac, ogg, mp4")
                                .small()
                                .color(crate::theme::text_secondary()),
                        );
                    });
                })
                .response
                .interact(egui::Sense::click());
            let zone_clicked = enrolled && _zone.clicked();
            let dropped_files = ui.ctx().input(|i| i.raw.dropped_files.clone());
            if let Some(file) = dropped_files.into_iter().next()
                && let Some(path) = file.path
            {
                if enrolled {
                    self.studio_status.clear();
                    let paths = enrollment_members()
                        .into_iter()
                        .map(|(_, path)| path)
                        .collect();
                    self.studio_job = Some(crate::studio::start_studio_job_for(path, paths));
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(200));
                } else {
                    self.studio_status =
                        "enroll your voice first — studio uses your voiceprint".to_string();
                }
            }
            ui.add_space(4.0);
            let button_clicked = ui
                .add_enabled(
                    enrolled,
                    egui::Button::new(
                        egui::RichText::new("Choose a recording…").color(egui::Color32::WHITE),
                    )
                    .fill(crate::theme::blue()),
                )
                .on_hover_text(if enrolled {
                    "wav, mp3, m4a, flac, ogg, mp4 audio"
                } else {
                    "enroll your voice first — studio uses your voiceprint"
                })
                .clicked();
            if zone_clicked || button_clicked {
                self.studio_status.clear();
                // Linux keeps the worker-thread picker: the portal dialog
                // is QA-proven there and the egui loop stays live, so tray
                // Stop/Quit commands process while the chooser is open.
                #[cfg(target_os = "linux")]
                {
                    let paths = enrollment_members()
                        .into_iter()
                        .map(|(_, path)| path)
                        .collect();
                    self.studio_job = Some(crate::studio::start_studio_job(paths));
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(200));
                }
                // Windows/macOS: the picker runs here on the UI thread —
                // inside the worker it opened ownerless behind the window
                // and read as "upload not possible".
                #[cfg(not(target_os = "linux"))]
                match crate::studio::pick_recording_dialog() {
                    Some(path) => {
                        let paths = enrollment_members()
                            .into_iter()
                            .map(|(_, path)| path)
                            .collect();
                        self.studio_job = Some(crate::studio::start_studio_job_for(path, paths));
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(200));
                    }
                    None => {
                        self.studio_status = if cfg!(target_os = "linux") {
                            "no file chosen — if no dialog appeared, install xdg-desktop-portal"
                                .to_string()
                        } else {
                            "no file chosen".to_string()
                        };
                    }
                }
            }
        }
        if !self.studio_status.is_empty() {
            ui.label(
                egui::RichText::new(&self.studio_status)
                    .small()
                    .color(crate::theme::text_secondary()),
            );
        }
        // The scan-complete payoff, same grammar as the enrollment save —
        // the moment the job finishes is the user's conversion moment for
        // the whole feature.
        if let Some(finished_at) = self.studio_finished_at {
            let t = finished_at.elapsed().as_secs_f32();
            if crate::widgets::success_check(ui, t) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(66));
            } else {
                self.studio_finished_at = None;
            }
        }
        // After a successful clean, offer instant playback — hearing the
        // result inside the app is the difference between trusting the
        // feature and hunting for the file in a media player.
        if let Some(path) = self.studio_output.clone()
            && self.studio_job.is_none()
        {
            // Before/after in one click each — hearing the noise die
            // next to the original is the proof-of-value moment the
            // competitors build their onboarding around.
            let original_path = self.studio_input.clone();
            ui.horizontal(|ui| {
                for (label_idle, source_original, source_path) in [
                    ("play original", true, original_path.clone()),
                    ("play cleaned recording", false, Some(path.clone())),
                ] {
                    let active =
                        self.studio_playing && self.studio_playing_original == source_original;
                    let label = if active { "stop playback" } else { label_idle };
                    // The cleaned playback is the payoff — the proof-of-
                    // value click — so it carries the primary fill while
                    // the original stays secondary chrome.
                    let button = if source_original {
                        egui::Button::new(label)
                    } else {
                        egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                            .fill(crate::theme::blue())
                    };
                    if ui.add(button).clicked() {
                        if self.studio_playing {
                            self.playback = None;
                            self.studio_playing = false;
                            if active {
                                continue;
                            }
                        }
                        let loaded =
                            source_path.and_then(|p| crate::studio::read_any_audio(&p).ok());
                        match loaded {
                            Some((samples, rate)) => {
                                match crate::testpanel::start_playback(&samples, rate) {
                                    Ok(playback) => {
                                        self.playback = Some(playback);
                                        self.studio_playing = true;
                                        self.studio_playing_original = source_original;
                                    }
                                    Err(error) => {
                                        self.studio_status = format!("playback failed: {error}");
                                    }
                                }
                            }
                            None => {
                                self.studio_status = "could not decode for playback".to_string();
                            }
                        }
                    }
                }
            });
        }
    }
}
