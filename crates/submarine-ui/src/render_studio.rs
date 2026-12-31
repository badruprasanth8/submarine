//! Studio card rendering: pick a recording, clean it on-device, save a WAV.

use crate::enrollment::enrollment_members;
use crate::studio::start_studio_job;
use eframe::egui;

impl crate::SubmarineApp {
    pub(crate) fn render_studio(&mut self, ui: &mut egui::Ui) {
        // Poll the worker first so a finished job updates in this frame.
        let mut finished = false;
        if let Some(job) = &self.studio_job {
            if let Ok(result) = job.result_rx.try_recv() {
                match result {
                    Ok((input, output)) => {
                        self.studio_status = format!("saved {}", output.display());
                        self.studio_input = Some(input);
                        self.studio_output = Some(output);
                    }
                    Err(reason) => {
                        self.studio_status = reason;
                        self.studio_input = None;
                        self.studio_output = None;
                    }
                }
                finished = true;
            }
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
            ui.add(egui::ProgressBar::new(fraction).show_percentage());
            ui.label(
                egui::RichText::new(if total == 0 {
                    "loading the voice model…".to_string()
                } else {
                    format!("cleaning — {done} of {total} chunks")
                })
                .small()
                .color(crate::theme::text_secondary()),
            );
            // The bar only moves when frames repaint.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        } else {
            let enrolled = !enrollment_members().is_empty();
            if ui
                .add_enabled(enrolled, egui::Button::new("Choose a recording…"))
                .on_hover_text(if enrolled {
                    "wav, mp3, m4a, flac, ogg, mp4 audio"
                } else {
                    "enroll your voice first — studio uses your voiceprint"
                })
                .clicked()
            {
                self.studio_status.clear();
                let paths = enrollment_members()
                    .into_iter()
                    .map(|(_, path)| path)
                    .collect();
                self.studio_job = Some(start_studio_job(paths));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        if !self.studio_status.is_empty() {
            ui.label(
                egui::RichText::new(&self.studio_status)
                    .small()
                    .color(crate::theme::text_secondary()),
            );
        }
        // After a successful clean, offer instant playback — hearing the
        // result inside the app is the difference between trusting the
        // feature and hunting for the file in a media player.
        if let Some(path) = self.studio_output.clone() {
            if self.studio_job.is_none() {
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
                        if ui.button(label).clicked() {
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
                                            self.studio_status =
                                                format!("playback failed: {error}");
                                        }
                                    }
                                }
                                None => {
                                    self.studio_status =
                                        "could not decode for playback".to_string();
                                }
                            }
                        }
                    }
                });
            }
        }
    }
}
