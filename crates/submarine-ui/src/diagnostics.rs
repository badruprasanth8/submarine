//! Support-diagnostics report assembly: versions, settings, device and
//! engine state plus the recent log tail, copied to the clipboard when
//! users hit Copy diagnostics.

use crate::enrollment::{enrollment_path, model_files_missing};
use crate::settings::private_config_dir;

impl crate::SubmarineApp {
    pub(crate) fn diagnostics_report(&self) -> String {
        let mut report = String::new();
        // Same version source as the footer: the release pipeline injects
        // SUBMARINE_VERSION at build time; the bare crate version is only
        // the local-build fallback.
        report.push_str(&format!(
            "submarine-ui {}\n",
            option_env!("SUBMARINE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
        ));
        report.push_str(&format!(
            "platform: {} {}\n",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        report.push_str(&format!(
            "engine: {} device_state={} restart_attempts={}\n",
            if self.engine.is_some() {
                "running"
            } else {
                "not running"
            },
            self.device_state,
            self.restart_attempts
        ));
        // The running engine can lag the settings dropdown: the report must
        // name the configuration the problem actually happened with, not
        // only the pending one.
        if let Some(mode) = self.engine_mode {
            report.push_str(&format!("engine started with mode: {mode:?}\n"));
        }
        report.push_str(&format!(
            "settings: profile={:?} mode={:?} enrichment={} start_with_computer={} engine_enabled={}\n",
            self.settings.profile,
            self.settings.mode,
            self.settings.enrichment,
            self.settings.start_with_computer,
            self.settings.engine_enabled
        ));
        report.push_str(&format!(
            "input device: {}\n",
            self.settings
                .input_device
                .as_deref()
                .unwrap_or("system default")
        ));
        if let Some(output) = &self.settings.output_device {
            report.push_str(&format!("output device: {output}\n"));
        }
        report.push_str(&format!(
            "input devices seen: {}\n",
            if self.devices.is_empty() {
                "none".to_string()
            } else {
                self.devices
                    .iter()
                    .map(|(label, _)| label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ));
        // Windows remote-diagnosis needs both picker contents: an empty
        // output list points at WASAPI enumeration failure just as an empty
        // input list does, and the two have different root causes.
        report.push_str(&format!(
            "output devices seen: {}\n",
            if self.output_devices.is_empty() {
                "none".to_string()
            } else {
                self.output_devices.join(", ")
            }
        ));
        // Per-device enrollment slots (#111) are the real enrollment state
        // on machines where the user switches microphones — the legacy
        // single-file check alone misreports them as unenrolled.
        let slot_count = std::fs::read_dir(private_config_dir())
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .filter(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .starts_with("enrollment_dev_")
                    })
                    .count()
            })
            .unwrap_or(0);
        report.push_str(format!("per-device enrollment slots: {slot_count}\n").as_str());
        // Group mode keeps working on member recordings after the primary
        // is deleted — count them or the report misreads a working setup as
        // unenrolled. Model presence is re-checked live: users download the
        // models with the app open, and the cached flag only refreshes at
        // launch or manual engine start.
        let member_count = (2..=8)
            .filter(|index| {
                private_config_dir()
                    .join(format!("enrollment_{index}.wav"))
                    .exists()
            })
            .count();
        report.push_str(&format!(
            "enrollment: {} (group members: {}) model files: {}\n",
            if enrollment_path().exists() {
                "present"
            } else {
                "missing"
            },
            member_count,
            if model_files_missing() {
                "missing"
            } else {
                "present"
            }
        ));
        report.push_str(&format!("input warnings: {}\n", self.input_warnings));
        report.push_str("recent engine log:\n");
        for line in self.engine_log.iter().rev().take(60).rev() {
            report.push_str("  ");
            report.push_str(line);
            report.push('\n');
        }
        report
    }
}
