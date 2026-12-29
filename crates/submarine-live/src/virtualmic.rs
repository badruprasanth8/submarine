//! PulseAudio/PipeWire virtual microphone lifecycle: the null sink plus
//! remap-source pair meeting apps capture from.

use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};

/// User-session virtual microphone provisioning through pactl, which works on
/// both PulseAudio and PipeWire-pulse without administrator rights. The
/// returned module ids are unloaded on clean shutdown; a hard kill leaves a
/// harmless idle null sink that vanishes with the audio server.
pub(crate) struct VirtualMic {
    pub(crate) sink_module: Option<String>,
    pub(crate) source_module: Option<String>,
    /// Only the owning engine unloads: the ownership file in the runtime
    /// directory carries the creator pid. A concurrent second engine must
    /// never tear down the microphone the first engine's calls depend on,
    /// while a restart after device loss claims ownership because the old
    /// owner process is dead.
    pub(crate) owned: bool,
}

impl VirtualMic {
    /// True when a `clearvoice_feed`/`clearvoice_microphone` pair is already
    /// loaded — either by a previous engine instance or an earlier run of
    /// this one.
    pub(crate) fn existing() -> bool {
        let probe = |kind: &str, name: &str| {
            std::process::Command::new("pactl")
                .args(["list", "short", kind])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).contains(name))
                .unwrap_or(false)
        };
        probe("sinks", "clearvoice_feed") && probe("sources", "clearvoice_microphone")
    }

    /// Finds the module id of an already-loaded virtual-device module by
    /// scanning `pactl list modules` for the module name plus the identifying
    /// load argument. None means the module cannot be individually unloaded,
    /// which is still safe: the device then survives until the audio server
    /// exits, exactly like an orphaned module from a hard kill.
    pub(crate) fn find_module(module_name: &str, argument_key: &str) -> Option<String> {
        let listing = std::process::Command::new("pactl")
            .args(["list", "modules"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())?;
        for block in listing.split("Module #") {
            if block.contains(&format!("Name: {module_name}")) && block.contains(argument_key) {
                let id: String = block.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !id.is_empty() {
                    return Some(id);
                }
            }
        }
        None
    }

    pub(crate) fn create() -> Result<Self> {
        // Adopt a surviving virtual microphone instead of replacing it: when
        // the engine restarts after device loss, the meeting app's capture
        // stream must keep the same source alive rather than vanish with an
        // unload/reload cycle.
        if Self::existing() {
            let sink_module = Self::find_module("module-null-sink", "sink_name=clearvoice_feed");
            let source_module =
                Self::find_module("module-virtual-source", "source_name=clearvoice_microphone");
            let owner = Self::read_owner();
            let owner_alive = owner
                .map(|(pid, _, _)| pid > 0 && Path::new(&format!("/proc/{pid}")).exists())
                .unwrap_or(false);
            if owner_alive {
                // Another live engine owns these modules: use the microphone
                // but never unload it — stopping this engine must not break
                // the owner's active calls.
                println!("virtual_microphone=clearvoice_microphone adopted=true owned=false");
                return Ok(Self {
                    sink_module,
                    source_module,
                    owned: false,
                });
            }
            if std::env::var("XDG_RUNTIME_DIR").is_err() {
                // No verifiable ownership record is possible without a
                // per-user runtime dir: adopt without ownership rather than
                // risk tearing down the microphone of a live owner's call.
                println!("virtual_microphone=clearvoice_microphone adopted=true owned=false");
                return Ok(Self {
                    sink_module,
                    source_module,
                    owned: false,
                });
            }
            // Owner dead or file absent: claim the modules so a later clean
            // shutdown unloads them exactly as if this process created them.
            Self::write_owner(sink_module.as_deref(), source_module.as_deref());
            println!("virtual_microphone=clearvoice_microphone adopted=true owned=true");
            return Ok(Self {
                sink_module,
                source_module,
                owned: true,
            });
        }
        let sink = std::process::Command::new("pactl")
            .args([
                "load-module",
                "module-null-sink",
                "sink_name=clearvoice_feed",
                "sink_properties=device.description=Submarine_Processed",
            ])
            .output()?;
        if !sink.status.success() {
            return Err(anyhow!(
                "pactl null-sink failed: {}",
                String::from_utf8_lossy(&sink.stderr)
            ));
        }
        let sink_module = String::from_utf8_lossy(&sink.stdout).trim().to_string();
        let source = std::process::Command::new("pactl")
            .args([
                "load-module",
                "module-virtual-source",
                "source_name=clearvoice_microphone",
                "master=clearvoice_feed.monitor",
                "source_properties=device.description=Submarine_Microphone",
            ])
            .output()?;
        if !source.status.success() {
            // Best-effort cleanup of the sink before failing.
            let _ = std::process::Command::new("pactl")
                .args(["unload-module", &sink_module])
                .output();
            return Err(anyhow!(
                "pactl virtual-source failed: {}",
                String::from_utf8_lossy(&source.stderr)
            ));
        }
        let source_module = String::from_utf8_lossy(&source.stdout).trim().to_string();
        println!("virtual_microphone=clearvoice_microphone");
        Self::write_owner(Some(&sink_module), Some(&source_module));
        Ok(Self {
            sink_module: Some(sink_module),
            source_module: Some(source_module),
            owned: true,
        })
    }

    pub(crate) fn ownership_path() -> PathBuf {
        let base = std::env::var("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp"));
        // XDG_RUNTIME_DIR is already per-user; the /tmp fallback keys on the
        // login name so two users never share an ownership file.
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "unknown".to_string());
        base.join(format!("submarine-vmic-owner-{user}"))
    }

    /// Returns (pid, sink module id, source module id) when parseable.
    /// Ownership state is only trusted inside XDG_RUNTIME_DIR, which is
    /// per-user with 0700 permissions by specification; the /tmp fallback is
    /// shared and another local account could forge a record that makes a
    /// restarted engine skip cleanup, so there the engine adopts without
    /// ownership instead (never unloads — same outcome as a hard kill).
    pub(crate) fn read_owner() -> Option<(u32, Option<String>, Option<String>)> {
        std::env::var("XDG_RUNTIME_DIR").ok()?;
        let content = std::fs::read_to_string(Self::ownership_path()).ok()?;
        let mut fields = content.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let module = |f: Option<&str>| f.filter(|s| *s != "-").map(str::to_string);
        Some((pid, module(fields.next()), module(fields.next())))
    }

    pub(crate) fn write_owner(sink: Option<&str>, source: Option<&str>) {
        if std::env::var("XDG_RUNTIME_DIR").is_err() {
            return;
        }
        let content = format!(
            "{} {} {}",
            std::process::id(),
            sink.unwrap_or("-"),
            source.unwrap_or("-")
        );
        let _ = std::fs::write(Self::ownership_path(), content);
    }

    pub(crate) fn unload(&mut self) {
        if !self.owned {
            return;
        }
        let _ = std::fs::remove_file(Self::ownership_path());
        for module in [self.source_module.take(), self.sink_module.take()]
            .into_iter()
            .flatten()
        {
            let _ = std::process::Command::new("pactl")
                .args(["unload-module", &module])
                .output();
        }
    }
}
