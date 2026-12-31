//! Test-your-isolation panel: capture, A/B playback, and rendering.

use crate::capture::{Capture, start_capture, start_enrollment_recording, start_parec_recording};
use crate::devices_ui::virtual_mic_device_name;
use crate::testpanel::{TestCapture, TestPhase, start_playback};
use eframe::egui;

impl crate::SubmarineApp {
    /// Hear-the-difference test: record the raw microphone and the virtual
    /// microphone at the same moment, then play them back A/B. This is the
    /// honest proof of the product — the contrast is the pipeline itself,
    /// not a demo recording.
    pub(crate) fn render_test_panel(&mut self, ui: &mut egui::Ui) {
        // Phase transitions driven by time or engine state, evaluated every
        // repaint while the test is active.
        match self.test_phase {
            TestPhase::WaitingEngine(since) => {
                if self.device_state == "active" {
                    self.begin_test_capture();
                } else if since.elapsed() > std::time::Duration::from_secs(15) {
                    self.test_phase = TestPhase::Idle;
                    self.test_status =
                        "engine did not become active — check the engine log".to_string();
                }
            }
            TestPhase::Recording => {
                let elapsed = self
                    .test_capture
                    .as_ref()
                    .map(|capture| capture.started.elapsed().as_secs())
                    .unwrap_or(0);
                if elapsed >= 8 {
                    self.finish_test_capture();
                }
            }
            TestPhase::PlayingOriginal | TestPhase::PlayingIsolated => {
                let finished = self
                    .playback
                    .as_ref()
                    .map(|playback| playback.done.load(std::sync::atomic::Ordering::Relaxed))
                    .unwrap_or(true);
                if finished {
                    self.playback = None;
                    self.test_phase = TestPhase::Ready;
                }
            }
            _ => {}
        }
        if self.test_phase != TestPhase::Idle {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }

        match self.test_phase {
            TestPhase::Idle => {
                ui.label(
                    "Record a few seconds of yourself speaking — ideally with office noise or other voices around — then hear the raw microphone against what meetings actually receive.",
                );
                ui.add_space(4.0);
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Start test").color(egui::Color32::WHITE),
                        )
                        .fill(crate::theme::blue())
                        .min_size(egui::vec2(110.0, 28.0)),
                    )
                    .clicked()
                {
                    self.test_status.clear();
                    if self.device_state != "active" {
                        // The test needs the virtual microphone carrying
                        // processed audio; start the engine rather than
                        // failing with instructions.
                        self.start_engine();
                        self.test_phase = TestPhase::WaitingEngine(std::time::Instant::now());
                    } else {
                        self.begin_test_capture();
                    }
                }
            }
            TestPhase::WaitingEngine(_) => {
                ui.label("starting the engine…");
            }
            TestPhase::Recording => {
                let elapsed = self
                    .test_capture
                    .as_ref()
                    .map(|capture| capture.started.elapsed().as_secs())
                    .unwrap_or(0);
                // Same scan-progress grammar as enrollment: ring toward
                // the target, live record dot. One shape language for
                // recording anywhere in the product.
                let now = std::time::Instant::now();
                let pulse = crate::anim::breathe(now, self.anim_epoch, 1.6);
                let elapsed_f = elapsed as f32;
                crate::widgets::record_ring(
                    ui,
                    elapsed_f / 8.0,
                    pulse,
                    self.meter_level,
                    elapsed_f.min(8.0),
                    8.0,
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("speak naturally — and let the noise happen")
                        .small()
                        .color(crate::theme::text_secondary()),
                );
                if ui.button("Stop now").clicked() {
                    self.finish_test_capture();
                }
            }
            TestPhase::Ready | TestPhase::PlayingOriginal | TestPhase::PlayingIsolated => {
                ui.label("Listen to the difference:");
                ui.horizontal(|ui| {
                    // Plain text labels: the play/pause unicode glyphs are
                    // absent from egui's default font and render as tofu.
                    let original_label = if self.test_phase == TestPhase::PlayingOriginal {
                        "stop original mic"
                    } else {
                        "play original mic"
                    };
                    let isolated_label = if self.test_phase == TestPhase::PlayingIsolated {
                        "stop what meetings hear"
                    } else {
                        "play what meetings hear"
                    };
                    if ui.button(original_label).clicked() {
                        self.play_test_side(true);
                    }
                    // The isolated playback is the proof-of-value click —
                    // the reason this panel exists — so it carries the fill.
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(isolated_label).color(egui::Color32::WHITE),
                            )
                            .fill(crate::theme::blue()),
                        )
                        .clicked()
                    {
                        self.play_test_side(false);
                    }
                    if ui.button("record again").clicked() {
                        self.playback = None;
                        self.begin_test_capture();
                    }
                });
            }
        }
        if !self.test_status.is_empty() {
            ui.label(&self.test_status);
        }
    }

    pub(crate) fn begin_test_capture(&mut self) {
        self.playback = None;
        let isolated: anyhow::Result<Capture> = match virtual_mic_device_name() {
            Some(name) => start_enrollment_recording(Some(&name)).map(Capture::Cpal),
            // cpal cannot enumerate individual PulseAudio sources, so on
            // Linux the virtual microphone is reached through parec by
            // its well-known source name instead.
            None if cfg!(target_os = "linux") => {
                start_parec_recording("clearvoice_microphone").map(Capture::Parec)
            }
            None => {
                self.test_phase = TestPhase::Idle;
                self.test_status =
                    "virtual microphone not found — is the engine running?".to_string();
                return;
            }
        };
        let raw = start_capture(self.settings.input_device.as_deref());
        match (raw, isolated) {
            (Ok(raw), Ok(isolated)) => {
                self.test_capture = Some(TestCapture {
                    raw,
                    isolated,
                    started: std::time::Instant::now(),
                });
                self.test_phase = TestPhase::Recording;
                self.test_status.clear();
            }
            (raw_result, isolated_result) => {
                let error = raw_result
                    .err()
                    .or_else(|| isolated_result.err())
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "unknown capture error".to_string());
                self.test_phase = TestPhase::Idle;
                self.test_status = format!("capture failed: {error}");
            }
        }
    }

    pub(crate) fn finish_test_capture(&mut self) {
        let Some(capture) = self.test_capture.take() else {
            self.test_phase = TestPhase::Idle;
            return;
        };
        let raw_samples = capture.raw.take_samples();
        let isolated_samples = capture.isolated.take_samples();
        let raw_rate = capture.raw.source_rate();
        let isolated_rate = capture.isolated.source_rate();
        // Dropping the capture stops both streams/subprocesses before the
        // copies below are used for playback.
        drop(capture);
        // The virtual microphone carries pipeline latency and prefill, so
        // its first fraction of a second is silence or partial frames —
        // trimming nothing would put a dead half-second at the start of
        // every isolated playback. The raw side needs no trim: it is the
        // microphone directly.
        if isolated_samples.len() < isolated_rate {
            self.test_phase = TestPhase::Idle;
            self.test_status =
                "no isolated audio captured — the engine may not be processing".to_string();
            return;
        }
        let trim = isolated_rate / 3; // ~330 ms of pipeline prefill
        let isolated_trimmed = isolated_samples[trim.min(isolated_samples.len())..].to_vec();
        self.test_raw = Some((raw_samples, raw_rate));
        self.test_isolated = Some((isolated_trimmed, isolated_rate));
        self.test_phase = TestPhase::Ready;
        self.test_status.clear();
    }

    pub(crate) fn play_test_side(&mut self, original: bool) {
        // Toggle: the button relabels to "stop" while its side plays, so
        // clicking it again must actually stop — restarting the recording
        // from the top is the exact opposite of what the label promises.
        let playing_this_side = match self.test_phase {
            TestPhase::PlayingOriginal => original,
            TestPhase::PlayingIsolated => !original,
            _ => false,
        };
        if playing_this_side {
            self.playback = None;
            self.test_phase = TestPhase::Ready;
            return;
        }
        self.playback = None;
        let pair = if original {
            self.test_raw.clone()
        } else {
            self.test_isolated.clone()
        };
        let Some((samples, rate)) = pair else {
            self.test_status = "nothing recorded yet".to_string();
            return;
        };
        match start_playback(&samples, rate) {
            Ok(playback) => {
                self.playback = Some(playback);
                self.test_phase = if original {
                    TestPhase::PlayingOriginal
                } else {
                    TestPhase::PlayingIsolated
                };
                self.test_status.clear();
            }
            Err(error) => {
                self.test_status = format!("playback failed: {error}");
            }
        }
    }
}
