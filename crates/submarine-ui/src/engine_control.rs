//! Engine lifecycle control methods on the app: start, stop, restart,
//! tray commands, and event pumping.

use crate::engine::{Engine, EngineEvent};
use crate::enrollment::enrollment_path_for;
use crate::enrollment::model_files_missing;
use crate::settings::{IsolationMode, Profile};
use crate::tray::TrayCommand;
use eframe::egui;
use std::time::{Duration, Instant};

impl crate::SubmarineApp {
    /// Settings that shape the engine command line — input device, profile,
    /// isolation mode — cannot hot-apply to a running engine: the capture
    /// route, model plan and stream topology are fixed at spawn. Restarting
    /// is nearly seamless for the meeting app because the virtual microphone
    /// survives engine restarts by design, so apply the change immediately
    /// rather than leaving the user wondering why nothing happened.
    pub(crate) fn engine_setting_changed(&mut self) {
        self.settings.save();
        if self.engine.is_some() {
            self.stop_engine();
            self.start_engine();
        }
    }

    pub(crate) fn start_engine(&mut self) {
        // The user may have downloaded the models since launch precisely
        // because the banner told them to — re-evaluate rather than trust
        // the startup snapshot.
        self.model_missing = model_files_missing();
        self.user_stopped = false;
        self.restart_attempts = 0;
        self.settings.save();
        self.start_engine_with_mode(self.settings.mode);
    }

    pub(crate) fn start_engine_with_mode(&mut self, mode: IsolationMode) {
        let mut start_settings = self.settings.clone();
        start_settings.mode = mode;
        match Engine::start(&start_settings) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.engine_mode = Some(mode);
                self.engine_enrollment_file = if mode == IsolationMode::Individual {
                    Some(enrollment_path_for(start_settings.input_device.as_deref()))
                } else {
                    None
                };
                self.device_state = "starting".to_string();
            }
            Err(error) => {
                self.engine_log.push(format!("start failed: {error}"));
            }
        }
    }

    pub(crate) fn schedule_restart(&mut self, reason: String) {
        // The supervisor's single invariant: once the user stopped the
        // engine, nothing schedules further restarts — regardless of which
        // path asks. E2E evidence showed attempts continuing after Stop in
        // some orderings; this makes the stop unconditional by construction.
        if self.user_stopped {
            return;
        }
        // Exponential backoff capped at 30 s and 6 attempts; afterwards the
        // user must restart manually so a permanently missing device does not
        // loop forever.
        if self.restart_attempts >= 6 {
            // The engine never proved it could run. The overwhelmingly common
            // cause — verified in E2E — is that no usable microphone exists or
            // the selected one cannot be opened; say that instead of exposing
            // the raw backend noise the child printed while dying.
            self.device_state = "failed — restart manually".to_string();
            self.engine_log.push(
                "giving up after 6 restart attempts — the engine never started; most often this means no working microphone was found. Check the input device selection or connect a microphone."
                    .to_string(),
            );
            self.user_stopped = true;
            return;
        }
        let backoff_secs = 2u64.pow(self.restart_attempts).min(30);
        self.next_restart_at =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(backoff_secs));
        self.engine_log
            .push(format!("{reason}; restarting in {backoff_secs}s"));
    }

    /// Stops the engine process without touching the persisted
    /// engine_enabled intent — used by quit, stepdown and enrollment
    /// restarts, where the user never asked for silence.
    pub(crate) fn kill_engine(&mut self) {
        self.user_stopped = true;
        self.next_restart_at = None;
        // Abandoning the run abandons the overload warning with it;
        // carrying the pending stepdown into a future engine would restart
        // and downgrade it without any fresh evidence of overload.
        self.stepdown_pending = false;
        if let Some(mut engine) = self.engine.take() {
            engine.stop();
        }
        self.engine_mode = None;
        self.device_state = "stopped".to_string();
        self.engine_input_dbfs = None;
        self.engine_output_dbfs = None;
        self.engine_output_meter_level = 0.0;
        self.engine_meter_level = 0.0;
    }

    /// An explicit user stop: the only path that may persist the intent to
    /// keep the microphone off across launches.
    pub(crate) fn stop_engine(&mut self) {
        if self.settings.engine_enabled {
            self.settings.engine_enabled = false;
            self.settings.save();
        }
        self.kill_engine();
    }

    /// Tray menu clicks arrive on a channel because the ksni service runs
    /// on its own thread; applying them here keeps all engine/window state
    /// on the UI thread.
    pub(crate) fn handle_tray_commands(&mut self, ctx: &egui::Context) {
        while let Ok(command) = self.tray_commands.try_recv() {
            match command {
                TrayCommand::ToggleWindow => {
                    self.window_visible = !self.window_visible;
                    if self.window_visible {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                }
                TrayCommand::ToggleEngine => {
                    if self.engine.is_some() {
                        self.stop_engine();
                    } else {
                        self.start_engine();
                    }
                }
                TrayCommand::Quit => {
                    // Quitting the app is not a request to silence the
                    // microphone forever: with start-with-computer the next
                    // login relaunches the app and must restore the engine.
                    self.kill_engine();
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Pushes engine/window state into the tray so menu labels and the
    /// tooltip reflect reality; `handle.update` re-queries the menu only
    /// when something actually changed.
    pub(crate) fn sync_tray_state(&mut self) {
        let running = self.engine.is_some();
        let visible = self.window_visible;
        if (running, visible) == self.tray_synced {
            return;
        }
        self.tray_synced = (running, visible);
        if let Some(state) = &self.tray_state {
            if let Ok(mut guard) = state.lock() {
                guard.engine_running = running;
                guard.window_visible = visible;
            }
        }
        if let Some(handle) = &self.tray_handle {
            handle.update(|_| {});
        }
    }

    pub(crate) fn pump_engine_events(&mut self) {
        // Scheduled restart after an unexpected exit (device loss recovery).
        if self.engine.is_none()
            && !self.user_stopped
            && let Some(instant) = self.next_restart_at
            && std::time::Instant::now() >= instant
        {
            self.next_restart_at = None;
            self.restart_attempts += 1;
            // Resume the mode the lost engine was running, not whatever the
            // dropdown shows now.
            let resume_mode = self.engine_mode.unwrap_or(self.settings.mode);
            let mut start_settings = self.settings.clone();
            start_settings.mode = resume_mode;
            match Engine::start(&start_settings) {
                Ok(engine) => {
                    self.engine = Some(engine);
                    // The recovery respawn must track its enrollment file
                    // exactly like a manual start — otherwise deletion
                    // decisions compare against a stale path and a deleted
                    // voiceprint keeps filtering calls.
                    self.engine_enrollment_file = if resume_mode == IsolationMode::Individual {
                        Some(enrollment_path_for(start_settings.input_device.as_deref()))
                    } else {
                        None
                    };
                    self.device_state = "restarting".to_string();
                    self.engine_log.push(format!(
                        "engine restarted automatically (attempt {})",
                        self.restart_attempts
                    ));
                }
                Err(error) => {
                    self.schedule_restart(format!("restart failed: {error}"));
                }
            }
        }
        // Detect unexpected child exit.
        let exited = self
            .engine
            .as_mut()
            .map(|engine| engine.exited().unwrap_or(false))
            .unwrap_or(false);
        if exited {
            self.engine = None;
            self.engine_enrollment_file = None;
            if !self.user_stopped {
                self.device_state = "reconnecting".to_string();
                self.schedule_restart("engine exited unexpectedly".to_string());
            } else {
                self.device_state = "stopped".to_string();
            }
        }
        let Some(engine) = &self.engine else { return };
        let mut overload_seen = false;
        while let Ok(event) = engine.events.try_recv() {
            match event {
                EngineEvent::Line(line) => {
                    if line.contains("processing load is at") {
                        overload_seen = true;
                    }
                    if let Some(state) = line.strip_prefix("device_state=") {
                        self.device_state = state.to_string();
                        // Persist the intent only once the engine proves it
                        // can run: a spawn that exits immediately (missing
                        // enrollment, missing model) must not be retried
                        // forever on every future launch.
                        if state == "active" && !self.settings.engine_enabled {
                            self.settings.engine_enabled = true;
                            self.settings.save();
                        }
                    }
                    if let Some(warnings) = line.strip_prefix("input_warnings=") {
                        self.input_warnings = warnings.to_string();
                    }
                    if let Some(rest) = line.strip_prefix("input_rms_dbfs=")
                        && let Some(number) = rest.split_whitespace().next()
                    {
                        self.engine_input_dbfs = number.parse::<f32>().ok();
                    }
                    if let Some(rest) = line.strip_prefix("load_pct=")
                        && let Some(number) = rest.split_whitespace().next()
                    {
                        self.engine_load_pct = number.parse::<f32>().ok();
                    }
                    if let Some(rest) = line.strip_prefix("output_rms_dbfs=")
                        && let Some(number) = rest.split_whitespace().next()
                    {
                        self.engine_output_dbfs = number.parse::<f32>().ok();
                    }
                    // Raw audio-backend noise is meaningless to users and
                    // drowns the lines that matter: the child inherits the
                    // host's JACK/ALSA probing chatter when a capture device
                    // cannot be opened. Drop the known noise patterns at
                    // ingestion; genuine engine errors never match them.
                    const BACKEND_NOISE: &[&str] = &[
                        "Cannot connect to server socket",
                        "jack server is not running",
                        "ALSA lib pcm_oss",
                        "/dev/dsp",
                        "connect(2) call to",
                        "JackShmReadWritePtr",
                    ];
                    if !BACKEND_NOISE.iter().any(|noise| line.contains(noise)) {
                        self.engine_log.push(line);
                        if self.engine_log.len() > 200 {
                            self.engine_log.remove(0);
                        }
                    }
                }
            }
        }
        if overload_seen {
            self.stepdown_pending = true;
        }
        if self.stepdown_pending && self.settings.profile != Profile::Low && self.engine.is_some() {
            // Automatic stepdown: sustained overload means the machine cannot
            // sustain the current profile, so drop one level and restart the
            // engine. A 5-minute cooldown prevents restart thrash if the machine is
            // borderline at the lower profile too; warnings arriving during the
            // cooldown stay pending and are acted on when it expires.
            let cooling = self
                .last_stepdown_at
                .map(|instant| instant.elapsed() < std::time::Duration::from_secs(300))
                .unwrap_or(false);
            if !cooling {
                self.stepdown_pending = false;
                self.last_stepdown_at = Some(std::time::Instant::now());
                let next = match self.settings.profile {
                    Profile::Strong => Profile::Balanced,
                    _ => Profile::Low,
                };
                self.settings.profile = next;
                self.settings.save();
                self.engine_log.push(format!(
                    "processing overload: stepping profile down to {next:?}"
                ));
                self.device_state = "overloaded — switching profile".to_string();
                // Resume the mode the engine is actually running, not the
                // dropdown value: the user may have edited settings mid-call
                // without restarting, and a stepdown must not silently apply
                // those pending changes.
                let resume_mode = self.engine_mode.unwrap_or(self.settings.mode);
                self.kill_engine();
                self.start_engine_with_mode(resume_mode);
                // kill_engine marks the run as user-stopped; undo that so
                // the replacement engine still auto-recovers on device loss,
                // exactly like the enrollment-deletion restart path.
                if self.engine.is_some() {
                    self.user_stopped = false;
                    self.restart_attempts = 0;
                }
            }
        }
    }
}

impl crate::SubmarineApp {
    /// Driver install results arrive on a channel from the worker thread —
    /// polled here so all UI state stays on the render thread. A successful
    /// launch means Windows is showing the UAC prompt; the device list only
    /// reflects the driver after the vendor installer finishes, so the
    /// success path also re-enumerates devices once.
    pub(crate) fn handle_driver_install(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.driver_install_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(_)) => {
                self.driver_install_msg =
                    "installer launched — approve the admin prompt, click Install in the driver setup window, then Refresh devices here"
                        .to_string();
                self.driver_install_rx = None;
                self.output_devices = crate::devices_ui::enumerate_output_devices();
            }
            Ok(Err(e)) => {
                self.driver_install_msg = format!("install failed — {e}");
                self.driver_install_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // worker still downloading — keep repainting or the button
                // state only updates on the next mouse movement
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.driver_install_msg = "install failed — worker died".to_string();
                self.driver_install_rx = None;
            }
        }
    }
}
