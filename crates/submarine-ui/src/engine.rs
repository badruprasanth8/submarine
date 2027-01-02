//! Engine subprocess lifecycle: spawn, monitor, restart, and shutdown of
//! the submarine-live worker binary.

use crate::enrollment::enrollment_argument;
use crate::settings::Settings;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
pub(crate) enum EngineEvent {
    Line(String),
}

pub(crate) struct Engine {
    pub(crate) child: Child,
    pub(crate) events: Receiver<EngineEvent>,
    /// Speaker-side cleanup subprocess (issue #170), Linux-only for now:
    /// independently supervised, killed and restarted with the mic engine.
    pub(crate) speaker_child: Option<Child>,
}

pub(crate) fn exe_binary_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

impl Engine {
    pub(crate) fn start(settings: &Settings) -> anyhow::Result<Self> {
        // Packaged installs place both binaries side by side; prefer the
        // sibling over PATH so extraction anywhere just works.
        let binary = std::env::var("SUBMARINE_LIVE_BIN").unwrap_or_else(|_| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| {
                    exe.parent()
                        .map(|dir| dir.join(exe_binary_name("submarine-live")))
                })
                .filter(|candidate| candidate.exists())
                .map(|candidate| candidate.to_string_lossy().into_owned())
                .unwrap_or_else(|| "submarine-live".to_string())
        });
        // Linux always routes through the automatic user-session virtual
        // microphone: cpal device names there are not PulseAudio sink names,
        // so no explicit selection can be valid — including one carried over
        // from a settings file written on another platform.
        let output_argument = if cfg!(target_os = "linux") {
            "virtual".to_string()
        } else {
            settings
                .output_device
                .clone()
                .unwrap_or_else(|| "virtual".to_string())
        };
        // Linux input selection is the PulseAudio source name, routed by
        // the engine through PULSE_SOURCE — cpal cannot enumerate real
        // microphones there. Other platforms pass their cpal device name
        // through SUBMARINE_INPUT_DEVICE below instead, and this positional
        // route stays on the server default.
        let input_route = if cfg!(target_os = "linux") {
            settings
                .input_device
                .clone()
                .unwrap_or_else(|| "default".to_string())
        } else {
            "default".to_string()
        };
        let mut command = Command::new(binary);
        command
            .arg(enrollment_argument(
                settings.mode,
                settings.input_device.as_deref(),
            ))
            // seconds=0: continuous mode, runs until stopped.
            .arg("0")
            .arg(input_route)
            // Production output: user-session virtual microphone that
            // meeting apps select as their input, or an explicit output
            // device (virtual cable playback side on Windows/macOS).
            .arg(output_argument)
            .env("SUBMARINE_PROFILE", settings.profile.as_env())
            .env(
                "SUBMARINE_STRENGTH",
                format!("{:.2}", settings.strength as f32 / 100.0),
            )
            .env(
                "SUBMARINE_MONITOR",
                if settings.monitor { "1" } else { "0" },
            )
            .env(
                "SUBMARINE_ENRICH",
                if settings.enrichment { "on" } else { "off" },
            )
            .env(
                "SUBMARINE_NEURAL_CLEANUP",
                if settings.neural_cleanup { "1" } else { "0" },
            )
            .env(
                "SUBMARINE_AUTO_ENROLL",
                crate::enrollment::auto_enrollment_path_for(settings.input_device.as_deref())
                    .to_string_lossy()
                    .into_owned(),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The engine is a console-subsystem executable; without this flag
        // Windows opens a visible console window for it beside the GUI.
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        if !cfg!(target_os = "linux")
            && let Some(device) = &settings.input_device
        {
            command.env("SUBMARINE_INPUT_DEVICE", device);
        }
        // Krisp-parity device setup: when the cable is the output target,
        // make it the Windows default microphone so meeting apps following
        // the system default use Submarine with zero manual selection.
        // Best-effort on a side thread — failure leaves manual selection
        // exactly as before, and the call is idempotent across restarts.
        #[cfg(target_os = "windows")]
        {
            std::thread::spawn(|| {
                if let Err(err) = crate::device_setup::set_cable_as_default_mic() {
                    eprintln!("default-mic auto-setup skipped: {err}");
                }
            });
        }
        let mut child = command.spawn()?;
        let (tx, rx) = mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            let tx = tx.clone();
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(EngineEvent::Line(line)).is_err() {
                        break;
                    }
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(EngineEvent::Line(line)).is_err() {
                        break;
                    }
                }
            });
        }
        // Speaker-side cleanup subprocess: a second submarine-live in
        // `speaker` mode. Linux-only in v1 — the user-session null sink
        // needs no admin there, while Windows requires a second cable
        // pair the installer does not set up yet. Failure is non-fatal:
        // the microphone path is the product's core, speaker cleanup is
        // an enhancement.
        let speaker_child = if settings.speaker_cleanup && cfg!(target_os = "linux") {
            let mut speaker_command =
                Command::new(std::env::var("SUBMARINE_LIVE_BIN").unwrap_or_else(|_| {
                    std::env::current_exe()
                        .ok()
                        .and_then(|exe| {
                            exe.parent()
                                .map(|dir| dir.join(exe_binary_name("submarine-live")))
                        })
                        .filter(|candidate| candidate.exists())
                        .map(|candidate| candidate.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "submarine-live".to_string())
                }));
            speaker_command
                .arg("speaker")
                .arg("0")
                .arg("clearvoice_render.monitor")
                // Physical output: the server default sink — whatever the
                // user has selected in the system mixer (headphones,
                // speakers). An explicit picker is follow-up work; the
                // system default is right for the overwhelming majority.
                .arg("default")
                // The engine verifies this pid is still its parent right
                // after registering PR_SET_PDEATHSIG: exact-match reparent
                // detection, immune to subreapers. Covers the startup race
                // where the UI dies before the child registers.
                .env("SUBMARINE_PARENT_PID", std::process::id().to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            match speaker_command.spawn() {
                Ok(child) => {
                    println!("speaker_cleanup=started");
                    Some(child)
                }
                Err(err) => {
                    eprintln!("speaker cleanup spawn failed (non-fatal): {err}");
                    None
                }
            }
        } else {
            None
        };
        Ok(Engine {
            child,
            events: rx,
            speaker_child,
        })
    }

    pub(crate) fn stop(&mut self) {
        // SIGTERM both engines first: the mic engine unloads its virtual
        // microphone modules and the speaker engine restores the system
        // default sink on their clean shutdown paths. Both need the grace
        // window — an immediate SIGKILL or an early return leaks either the
        // virtual devices or, worse, a running speaker process that keeps
        // the system audio routed through Submarine after the app is gone.
        #[cfg(unix)]
        unsafe {
            libc::kill(self.child.id() as i32, libc::SIGTERM);
        }
        if let Some(speaker) = &self.speaker_child {
            #[cfg(unix)]
            unsafe {
                libc::kill(speaker.id() as i32, libc::SIGTERM);
            }
        }
        #[cfg(unix)]
        {
            let mut mic_done = false;
            let mut speaker_done = self.speaker_child.is_none();
            for _ in 0..20 {
                if !mic_done && self.child.try_wait().ok().flatten().is_some() {
                    mic_done = true;
                }
                if !speaker_done {
                    if let Some(speaker) = &mut self.speaker_child {
                        if speaker.try_wait().ok().flatten().is_some() {
                            speaker_done = true;
                        }
                    } else {
                        speaker_done = true;
                    }
                }
                if mic_done && speaker_done {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(mut speaker) = self.speaker_child.take() {
            let _ = speaker.kill();
            let _ = speaker.wait();
        }
    }

    /// Some(exit_status) when the child has exited on its own.
    pub(crate) fn exited(&mut self) -> Option<bool> {
        self.child.try_wait().ok().flatten().map(|_| true)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Never leave a microphone-capturing child behind when the window
        // closes without an explicit stop.
        self.stop();
    }
}
