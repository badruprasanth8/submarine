//! Studio card rendering: pick a recording, clean it on-device, save a WAV.

use crate::enrollment::enrollment_members;
use eframe::egui;
use crate::studio::start_studio_job;

impl crate::SubmarineApp {
    pub(crate) fn render_studio(&mut self, ui: &mut egui::Ui) {
        // Poll the worker first so a finished job updates in this frame.
        let mut finished = false;
        if let Some(job) = &self.studio_job {
            if let Ok(result) = job.result_rx.try_recv() {
                self.studio_status = match result {
                    Ok(path) => format!("saved {}", path.display()),
                    Err(reason) => reason,
                };
                finished = true;
            }
        }
        if finished {
            self.studio_job = None;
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
                    "WAV files in this version"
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
    }
}
