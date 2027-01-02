//! Main window rendering: the eframe `update` implementation drawing the
//! status header, profile and mode controls, device pickers, enrollment,
//! test panel, and engine log each frame.

use crate::autostart::apply_autostart;
use crate::devices_ui::{
    enumerate_input_devices, enumerate_output_devices, enumerate_selectable_inputs,
};
use crate::settings::{IsolationMode, Profile};
use eframe::egui;
use std::sync::atomic::Ordering;

impl eframe::App for crate::SubmarineApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _ = crate::raise_context().set(ctx.clone());
        if crate::raise_flag().swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.window_visible = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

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
        // If the tray somehow failed to appear, minimize instead of quit
        // only while audio is flowing: closing mid-meeting must not kill the
        // isolated audio, but a stopped engine gives no reason to keep the
        // window alive — there close stays a normal quit.
        let engine_flowing = self.engine.is_some();
        // The minimize-to-tray setting is the user's opt-out: unchecked,
        // close means close on every platform. It previously existed as a
        // dead checkbox nothing consulted.
        let hide_on_close = self.settings.minimize_to_tray && (tray_present || engine_flowing);
        if !self.quitting && hide_on_close && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.window_visible = false;
            // Minimized works on both X11 and native Wayland; Visible(false)
            // is a no-op on Wayland, which would cancel the close without
            // hiding anything. Windows has no such limitation, and hiding is
            // the honest close-to-tray there — a minimized taskbar button is
            // not a tray.
            #[cfg(target_os = "linux")]
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            #[cfg(not(target_os = "linux"))]
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        self.pump_engine_events();
        self.handle_tray_commands(ctx);
        self.handle_driver_install(ctx);
        self.sync_tray_state();
        ctx.request_repaint_after(std::time::Duration::from_millis(250));

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.wizard_step.is_some() {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    render_centered_column(ui, |ui| self.render_wizard_body(ui));
                });
                return;
            }
            // The full member list plus settings can exceed the default
            // window height; the whole panel scrolls so nothing becomes
            // unreachable without resizing.
            egui::ScrollArea::vertical().show(ui, |ui| {
                // Center the content in a bounded column: on a maximized or
                // wide window the controls otherwise cling to the upper-left
                // corner with dead space everywhere else (E2E visual defect).
                render_centered_column(ui, |ui| self.render_main_column(ui));
            });
        });
    }
}

impl crate::SubmarineApp {
    fn render_main_column(&mut self, ui: &mut egui::Ui) {
        crate::widgets::tab_bar(ui, &mut self.active_tab);
        if self.active_tab != self.last_tab {
            self.last_tab = self.active_tab;
            self.tab_switched_at = std::time::Instant::now();
        }
        // Motion is the product grammar now: keep repaints flowing while
        // anything animates — the hero ring, transitions, live meters.
        // When the engine is off and no transition is in flight the app
        // falls back to egui's on-demand repainting and idles at zero.
        let engine_on = self.engine.is_some() || self.next_restart_at.is_some();
        let recording = self.recorder.is_some();
        let fade_elapsed = self.tab_switched_at.elapsed().as_secs_f32();
        // Animation is the product grammar, but it is not free: every
        // repainted frame costs CPU the user could be spending on the
        // isolation itself. A minimized or hidden window animates for
        // nobody — pause the loop entirely until it is visible again.
        let minimized = ui
            .ctx()
            .input(|input| input.viewport().minimized.unwrap_or(false));
        if (engine_on || recording || fade_elapsed < 0.2) && !minimized {
            crate::anim::keep_animating(ui.ctx());
        }
        match self.active_tab {
            crate::widgets::Tab::Home => {
                crate::widgets::card(ui, |ui| {
                    self.render_status_header(ui);
                });
                crate::widgets::card(ui, |ui| {
                    self.render_meeting_guidance(ui);
                });
            }
            crate::widgets::Tab::Setup => {
                crate::widgets::card(ui, |ui| {
                    self.render_setup_card(ui);
                });
            }
            crate::widgets::Tab::Voice => {
                crate::widgets::card(ui, |ui| {
                    self.render_enrollment_section(ui);
                });
            }
            crate::widgets::Tab::Test => {
                crate::widgets::card(ui, |ui| {
                    ui.label(crate::theme::heading("Test your isolation"));
                    ui.add_space(4.0);
                    self.render_test_panel(ui);
                });
            }
            crate::widgets::Tab::Studio => {
                crate::widgets::card(ui, |ui| {
                    ui.label(crate::theme::heading("Studio"));
                    ui.add_space(4.0);
                    self.render_studio(ui);
                });
            }
            crate::widgets::Tab::Settings => {
                crate::widgets::card(ui, |ui| {
                    self.render_settings_card(ui);
                });
            }
        }
        // Tab content fade-in: a card-colored overlay that dissolves over
        // ~180ms. Painting the fade over the finished content is far
        // simpler than alpha-compositing egui's widget tree and reads
        // identically — content appears to materialize.
        let fade_t = self.tab_switched_at.elapsed().as_secs_f32() / 0.18;
        if fade_t < 1.0 {
            let alpha = ((1.0 - crate::anim::ease_out_cubic(fade_t)) * 255.0) as u8;
            if alpha > 4 {
                let overlay = crate::theme::app_bg().gamma_multiply(alpha as f32 / 255.0);
                ui.painter().rect_filled(ui.max_rect(), 0.0, overlay);
            }
        }
    }

    fn render_setup_card(&mut self, ui: &mut egui::Ui) {
        ui.label(crate::theme::heading("Performance profile"));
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
        ui.label(crate::theme::heading("Isolation mode"));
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
        // The mode names alone do not say what they do — a first-time
        // user reasonably picked "group, no voice filter" and got no
        // voiceprint isolation at all. One consequence line per mode.
        let mode_help = match self.settings.mode {
            IsolationMode::Individual => {
                "only your enrolled voice passes — voices around you are suppressed"
            }
            IsolationMode::Group => {
                "every enrolled voice passes — for shared rooms; unenrolled voices suppressed"
            }
            IsolationMode::GroupNoFilter => {
                "no voiceprint filtering at all — noise suppression only, every voice passes"
            }
        };
        ui.label(
            egui::RichText::new(mode_help)
                .small()
                .color(crate::theme::text_secondary()),
        );

        // Strength dial — the control NVIDIA users mass-downgraded to
        // keep and Adobe paywalls (docs/market-analysis.md). The
        // endpoints are the product's two modes: denoise-only blend at
        // the floor, full voiceprint isolation at 100. Meaningless in
        // the no-filter mode — there is no isolation to blend — so hide
        // it there rather than offer a control that does nothing.
        if self.settings.mode != IsolationMode::GroupNoFilter {
            let mut strength = self.settings.strength;
            ui.label(crate::theme::secondary("Isolation strength"));
            let slider = ui.add(egui::Slider::new(&mut strength, 30..=100).suffix('%'));
            if strength != self.settings.strength {
                self.settings.strength = strength;
                self.strength_drag_dirty = true;
            }
            // Applying means an engine restart — far too heavy for every
            // drag tick, so only the release commits. The dirty flag must
            // live outside the value comparison: the in-memory write above
            // happens on every tick, so by the release frame the values
            // are already equal and a nested check can never fire.
            if self.strength_drag_dirty && (slider.drag_stopped()) {
                self.strength_drag_dirty = false;
                self.engine_setting_changed();
            }
        }

        ui.add_space(4.0);
        ui.label(crate::theme::heading("Input device"));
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
        // Same silent-failure surface as the wizard: an empty picker with a
        // hidden OS error was the Windows field report. The error line only
        // appears when enumeration actually failed AND the list is empty —
        // partial enumerations still show their devices.
        if self.devices.is_empty()
            && let Some(error) = crate::devices_ui::last_enumeration_error()
        {
            ui.label(egui::RichText::new(format!("device enumeration failed: {error}")).small());
        }
        if ui.button("Refresh devices").clicked() {
            self.devices = enumerate_selectable_inputs();
            self.output_devices = enumerate_output_devices();
            self.input_device_names = enumerate_input_devices();
        }

        self.render_output_section(ui);
    }

    fn render_settings_card(&mut self, ui: &mut egui::Ui) {
        ui.label(crate::theme::heading("Settings"));
        ui.add_space(4.0);
        ui.label(crate::theme::subheading("Startup"));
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
        let tray_present = self
            .tray_state
            .as_ref()
            .and_then(|state| state.lock().ok())
            .map(|state| state.available.load(std::sync::atomic::Ordering::Acquire))
            .unwrap_or(false);
        let tray_label = if tray_present {
            "Minimize to tray".to_string()
        } else {
            // ksni is Linux-only: Windows and macOS have no tray today, so
            // the checkbox would be a dead promise — say so honestly.
            "Minimize to tray (Linux only for now)".to_string()
        };
        if ui
            .checkbox(&mut self.settings.minimize_to_tray, tray_label)
            .changed()
        {
            self.settings.save();
        }
        ui.add_space(6.0);
        ui.label(crate::theme::subheading("Voice"));
        if ui
            .checkbox(&mut self.settings.enrichment, "Voice enrichment")
            .on_hover_text("high-pass, presence EQ and compressor on the isolated voice")
            .changed()
        {
            self.settings.save();
        }
        // Live theme switch: re-running apply() rebuilds fonts+style
        // idempotently and the very next frame renders in the new mode —
        // the most visible piece of the consumer-product polish grammar.
        if ui
            .checkbox(&mut self.settings.neural_cleanup, "Extra voice cleanup (neural)")
            .on_hover_text(
                "second neural stage that mops up residual background voices in loud multi-talker rooms — costs about a fifth of a CPU core",
            )
            .changed()
        {
            self.engine_setting_changed();
        }
        // Speaker-side cleanup (issue #170): the receive-path half of what
        // Krisp does. Linux-only in v1 — the toggle explains itself on other
        // platforms rather than silently doing nothing.
        {
            #[cfg(target_os = "linux")]
            let hover = "suppresses the remote party's background noise in what YOU hear — meeting audio routes through Submarine Speaker automatically";
            #[cfg(not(target_os = "linux"))]
            let hover = "not available on this platform yet — Linux ships first; Windows needs a second virtual cable pair (unbuilt)";
            let mut enabled = self.settings.speaker_cleanup && cfg!(target_os = "linux");
            if ui
                .checkbox(&mut enabled, "Clean incoming audio (speakers)")
                .on_hover_text(hover)
                .changed()
            {
                self.settings.speaker_cleanup = enabled;
                self.engine_setting_changed();
            }
        }
        // The trust loop: hearing exactly what the meeting hears — live,
        // not a recording — is what convinces first-time users the
        // isolation is real. Engine-side setting, so it needs a restart.
        if ui
            .checkbox(&mut self.settings.monitor, "Hear yourself (headphones)")
            .on_hover_text(
                "plays your isolated voice into the default output, exactly as the meeting hears it — use headphones, not speakers",
            )
            .changed()
        {
            self.engine_setting_changed();
        }

        ui.add_space(6.0);
        ui.label(crate::theme::subheading("Appearance"));
        if ui
            .checkbox(&mut self.settings.dark_mode, "Dark theme")
            .on_hover_text(
                "the deep-surface look with glowing status colors — switches live, no restart",
            )
            .changed()
        {
            crate::theme::set_dark_mode(self.settings.dark_mode);
            crate::theme::apply(ui.ctx());
            self.settings.save();
        }

        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .button("Re-run setup wizard")
                .on_hover_text(
                    "reopens the first-run walkthrough — re-enroll on a new microphone or redo a botched first setup",
                )
                .clicked()
            {
                // Entering the wizard mid-recording must not carry the
                // in-progress take along: after a microphone switch the
                // wizard's Stop-and-save would write the OLD microphone's
                // audio into the NEW microphone's enrollment slot.
                self.recorder = None;
                self.recorder_started_at = None;
                self.recording_device = None;
                // Re-enumerate on entry — the primary re-entry motivation
                // is a newly plugged microphone, which the cached
                // launch-time list does not know about.
                self.devices = crate::devices_ui::enumerate_selectable_inputs();
                self.wizard_entry_device = Some(self.settings.input_device.clone());
                self.wizard_entry_enrollment_at = Some(self.enrollment_saved_at);
                self.wizard_step = Some(0);
            }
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
                    ui.label(egui::RichText::new("copied").color(crate::theme::green()));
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
        // The log is support evidence, not a primary surface — collapsed by
        // default so the settings card stays calm, expanded when something
        // is actually wrong (the failure guidance block above already points
        // here). The visible tail is what matters — Copy diagnostics carries
        // the full history. No scroll widget: the stuck-to-bottom scroll
        // offset repeatedly half-clipped the first row (E2E visual defect,
        // twice).
        egui::CollapsingHeader::new(crate::theme::secondary("Engine log"))
            .default_open(false)
            .show(ui, |ui| {
                let tail: Vec<&str> = self
                    .engine_log
                    .iter()
                    .rev()
                    .take(12)
                    .map(String::as_str)
                    .collect();
                let mut tail = tail;
                tail.reverse();
                // Line-level color coding: in a support conversation the user
                // is usually staring at this log for the first time, and
                // "which line matters" should be answered by the rendering,
                // not by reading twelve monochrome rows.
                for line in tail {
                    let lower = line.to_lowercase();
                    let color = if lower.contains("fail")
                        || lower.contains("error")
                        || lower.contains("giving up")
                    {
                        crate::theme::red()
                    } else if lower.contains("warn")
                        || lower.contains("restart")
                        || lower.contains("overload")
                    {
                        crate::theme::amber()
                    } else {
                        crate::theme::text_secondary()
                    };
                    ui.label(egui::RichText::new(line).monospace().small().color(color));
                }
            });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Submarine {}",
                    option_env!("SUBMARINE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
                ))
                .small()
                .color(crate::theme::text_secondary()),
            );
            ui.label(
                egui::RichText::new("— free and open source, no account, no telemetry")
                    .small()
                    .color(crate::theme::text_secondary()),
            );
        });
    }
}

/// Center content in a bounded column: on a maximized or wide window the
/// controls otherwise cling to the upper-left corner with dead space
/// everywhere else (E2E visual defect). allocate_ui would inherit the
/// horizontal layout of the centering row and smear every control into a
/// single inline row (E2E-verified defect); the column layout must be
/// forced back to vertical explicitly.
fn render_centered_column(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let content_width = 640.0_f32;
    let available = ui.available_width();
    if available > content_width + 24.0 {
        ui.horizontal(|ui| {
            ui.add_space((available - content_width) / 2.0);
            ui.allocate_ui_with_layout(
                egui::vec2(content_width, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                add,
            );
        });
    } else {
        add(ui);
    }
}
