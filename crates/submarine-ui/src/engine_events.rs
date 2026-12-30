//! Engine event pumping: restart scheduling after unexpected exits,
//! stdout stat parsing, meter and load updates, failure classification,
//! and the overload stepdown. An `impl SubmarineApp` extension split out
//! of engine_control.rs — body moved unchanged.

use crate::engine::{Engine, EngineEvent};
use crate::enrollment::enrollment_path_for;
use crate::settings::{IsolationMode, Profile};

impl crate::SubmarineApp {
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
                    if let Some(rest) = line.strip_prefix("input_voice_to_room_db=")
                        && let Some(number) = rest.split_whitespace().next()
                    {
                        self.engine_voice_to_room_db = number.parse::<f32>().ok();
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
