//! Persistent user settings: performance profile, isolation mode, devices,
//! enrollment references — saved as JSON in the per-user config directory.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) enum Profile {
    Low,
    Balanced,
    Strong,
}

impl Profile {
    pub(crate) fn as_env(&self) -> &'static str {
        match self {
            Profile::Low => "low",
            Profile::Balanced => "balanced",
            Profile::Strong => "strong",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) enum IsolationMode {
    /// Only the enrolled voice passes.
    Individual,
    /// Enrolled voice plus recognized group members.
    Group,
    /// Group mode with no voice filtering — general noise suppression only.
    GroupNoFilter,
}

impl IsolationMode {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            IsolationMode::Individual => "Individual (only my voice)",
            IsolationMode::Group => "Group (my team)",
            IsolationMode::GroupNoFilter => "Group, no voice filter",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) profile: Profile,
    pub(crate) mode: IsolationMode,
    pub(crate) input_device: Option<String>,
    /// Meeting-app output routing: None means the automatic Linux virtual
    /// microphone; a name selects a concrete output device (e.g. a virtual
    /// cable's playback side on Windows/macOS).
    #[serde(default)]
    pub(crate) output_device: Option<String>,
    pub(crate) start_with_computer: bool,
    pub(crate) minimize_to_tray: bool,
    /// serde(default) so settings saved before this field existed still
    /// load — otherwise an upgrade silently wipes the whole configuration.
    #[serde(default = "default_enrichment")]
    pub(crate) enrichment: bool,
    /// Voice-isolation strength percentage (30..=100). 100 is full
    /// voiceprint isolation; lower values blend in the spectrally
    /// denoised input — the dial users mass-downgraded NVIDIA Broadcast
    /// to keep (docs/market-analysis.md). Floor at 30 because below that
    /// the isolated voice is barely present and the honest answer is the
    /// no-filter mode instead.
    #[serde(default = "default_strength")]
    pub(crate) strength: u32,
    /// Listen-to-yourself headphone monitor — hear exactly what the
    /// meeting hears, live.
    #[serde(default)]
    pub(crate) monitor: bool,
    /// Neural cleanup second stage (DeepFilterNet) after voiceprint
    /// extraction — mops up residual background voices that extraction
    /// leaves in loud multi-talker rooms. Costs roughly a fifth of a
    /// core; off by default so weak hardware decides consciously.
    #[serde(default)]
    pub(crate) neural_cleanup: bool,
    /// Speaker-side cleanup (issue #170): intercept meeting audio output,
    /// suppress the remote party's background noise, forward cleaned audio
    /// to the physical output. Linux v1 — the user-session null sink needs
    /// no admin. Windows needs a second virtual cable pair (unbuilt).
    #[serde(default)]
    pub(crate) speaker_cleanup: bool,
    /// Dark theme — the consumer-security-product default (Avira, NVIDIA)
    /// and the look the glowing status grammar was designed for. Light
    /// stays default for the meeting-app cohort the Zoom palette serves.
    #[serde(default)]
    pub(crate) dark_mode: bool,
    /// Whether the engine should be running. Persisted so a relaunch —
    /// above all the start-with-computer launch — restores the state the
    /// user left the app in instead of always booting silent.
    #[serde(default)]
    pub(crate) engine_enabled: bool,
}

pub(crate) fn default_strength() -> u32 {
    100
}

fn default_enrichment() -> bool {
    // Default-off since the chain-stage fidelity measurement: enrichment is
    // the single largest destroyer of voice naturalness in the pipeline
    // (voice fidelity in the realistic-office mix drops from 8.3 dB with the
    // chain minus enrichment to -0.6 dB with it, while buying only ~2 dB of
    // interferer rejection — a measured net negative). Kept as an opt-in.
    false
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            profile: Profile::Balanced,
            mode: IsolationMode::Individual,
            input_device: None,
            output_device: None,
            start_with_computer: false,
            minimize_to_tray: true,
            strength: 100,
            monitor: false,
            enrichment: false,
            // Default-on since the fidelity measurement: neural cleanup is
            // not merely leak removal — it repairs voice naturalness by
            // +3.7 dB voice-frame fidelity on the brutal-office fixture
            // (6.5 -> 10.2 dB, docs/neural-cleanup.md). The cost is roughly
            // doubled inference CPU; weak hardware still can opt out here,
            // and the overload warning names this toggle as the lever.
            // Measured with the SVD extraction chain (Jan 2027): in
            // target-present conditions cleanup buys only ~2 dB on the
            // audible leak moments (p90 -34.8 vs -36.9 dBFS in target
            // pauses) while costing 26.7 dB of voice naturalness on clean
            // input (28.7 → 2.0 dB aligned fidelity) — a net-negative
            // trade for most users. The loud-office crowd can opt back in;
            // the toggle remains in Settings.
            neural_cleanup: false,
            speaker_cleanup: false,
            dark_mode: false,
            engine_enabled: false,
        }
    }
}

pub(crate) fn private_config_dir() -> PathBuf {
    // Platform-correct per-user config root. $HOME does not exist on
    // Windows by default, and falling back to "." there scatters
    // enrollment biometric data into whatever directory the shortcut
    // happened to start in — often unwritable, silently breaking saves.
    let dir = if cfg!(target_os = "windows") {
        std::env::var("APPDATA")
            .map(|base| PathBuf::from(base).join("submarine"))
            .unwrap_or_else(|_| PathBuf::from(".").join("submarine-config"))
    } else if cfg!(target_os = "macos") {
        std::env::var("HOME")
            .map(|base| PathBuf::from(base).join("Library/Application Support/submarine"))
            .unwrap_or_else(|_| PathBuf::from(".").join("submarine-config"))
    } else {
        std::env::var("HOME")
            .map(|base| PathBuf::from(base).join(".config/submarine"))
            .unwrap_or_else(|_| PathBuf::from(".").join(".config/submarine"))
    };
    let _ = std::fs::create_dir_all(&dir);
    // Enrollment audio is biometric data: the directory must not be
    // traversable by other local users regardless of umask.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    dir
}

impl Settings {
    pub(crate) fn path() -> PathBuf {
        let mut dir = private_config_dir();
        dir.push("settings.json");
        dir
    }

    pub(crate) fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), text);
        }
    }
}
