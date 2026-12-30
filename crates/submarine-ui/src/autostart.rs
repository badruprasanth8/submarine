//! Platform autostart registration: freedesktop entry on Linux, per-user
//! Run registry key on Windows, LaunchAgent plist on macOS. None of them
//! needs administrator rights.

use std::path::PathBuf;

/// freedesktop autostart: user-session only, no admin rights required.
pub(crate) fn apply_autostart(enable: bool) {
    if cfg!(target_os = "windows") {
        apply_autostart_windows(enable);
    } else if cfg!(target_os = "macos") {
        apply_autostart_macos(enable);
    } else {
        apply_autostart_linux(enable);
    }
}

/// Linux/XDG autostart: a .desktop entry in ~/.config/autostart.
fn apply_autostart_linux(enable: bool) {
    let mut dir = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    dir.push(".config/autostart");
    let path = dir.join("submarine.desktop");
    if enable {
        let _ = std::fs::create_dir_all(&dir);
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "submarine-ui".to_string());
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Submarine\nExec={exe}\nX-GNOME-Autostart-enabled=true\n"
        );
        let _ = std::fs::write(path, entry);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// Windows autostart is the per-user Run registry key — no admin needed.
/// The previous implementation wrote the Linux .desktop file on every
/// platform: a no-op on Windows that also littered a junk
/// .config/autostart directory wherever the exe happened to run from.
#[cfg(target_os = "windows")]
fn apply_autostart_windows(enable: bool) {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "submarine-ui.exe".to_string());
    if enable {
        let _ = std::process::Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Submarine",
                "/t",
                "REG_SZ",
                "/d",
                &exe,
                "/f",
            ])
            .output();
    } else {
        let _ = std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Submarine",
                "/f",
            ])
            .output();
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_autostart_windows(_enable: bool) {}

/// macOS autostart: a per-user LaunchAgent plist.
#[cfg(target_os = "macos")]
fn apply_autostart_macos(enable: bool) {
    let mut dir = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    dir.push("Library/LaunchAgents");
    let path = dir.join("ai.submarine.autostart.plist");
    if enable {
        let _ = std::fs::create_dir_all(&dir);
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "submarine-ui".to_string());
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>\n\
             <key>Label</key><string>ai.submarine.autostart</string>\n\
             <key>ProgramArguments</key><array><string>{exe}</string></array>\n\
             <key>RunAtLoad</key><true/>\n\
             </dict></plist>\n"
        );
        let _ = std::fs::write(path, plist);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(not(target_os = "macos"))]
fn apply_autostart_macos(_enable: bool) {}
