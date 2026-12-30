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
                    Ok(path) => {
                        self.studio_status = format!("saved {}", path.display());
                        self.studio_output = Some(path);
                    }
                    Err(reason) => {
                        self.studio_status = reason;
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
                .color(egui::Color32::from_gray(160)),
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
                    .color(egui::Color32::from_gray(160)),
            );
        }
        // After a successful clean, offer instant playback — hearing the
        // result inside the app is the difference between trusting the
        // feature and hunting for the file in a media player.
        if let Some(path) = self.studio_output.clone() {
            if self.studio_job.is_none() {
                let label = if self.studio_playing {
                    "stop playback"
                } else {
                    "play cleaned recording"
                };
                if ui.button(label).clicked() {
                    if self.studio_playing {
                        self.playback = None;
                        self.studio_playing = false;
                    } else {
                        match submarine_core::wav::read_wav(&path) {
                            Ok(samples) => match crate::testpanel::start_playback(&samples, 16_000)
                            {
                                Ok(playback) => {
                                    self.playback = Some(playback);
                                    self.studio_playing = true;
                                }
                                Err(error) => {
                                    self.studio_status = format!("playback failed: {error}");
                                }
                            },
                            Err(error) => {
                                self.studio_status = format!("read failed: {error}");
                            }
                        }
                    }
                }
            }
        }
    }
}
