//! One-click virtual-microphone driver install for Windows.
//!
//! Windows has no user-mode virtual microphone (docs/virtual-devices.md) —
//! the only working design is a signed virtual-cable kernel driver, installed
//! once with admin rights. The user decision: if the driver is needed they
//! click the button in the app and install it with admin — so the app detects
//! the missing cable, offers the button, downloads the vendor installer at
//! click time (donationware licensing forbids bundling), and launches it
//! through the UAC elevation prompt.

/// Playback-endpoint name fragment of the VB-CABLE virtual device. Matched
/// loosely because the suffix "(VB-Audio Virtual Cable)" varies by version.
pub(crate) const CABLE_NAME_FRAGMENT: &str = "CABLE Input";

/// Official vendor download. HTTPS, vendor-controlled. A hash pin is not
/// possible: VB-Audio re-spins the zip in place without changing the URL.
#[cfg(windows)]
pub(crate) const VBCABLE_URL: &str =
    "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack43.zip";

/// True when any output device looks like the virtual cable — meaning the
/// driver is already installed and no button should be offered.
pub(crate) fn cable_present(output_devices: &[String]) -> bool {
    output_devices
        .iter()
        .any(|name| name.contains(CABLE_NAME_FRAGMENT))
}

/// Download the vendor zip and launch the installer elevated. Blocking —
/// callers must run this on a worker thread, never the render thread.
///
/// PowerShell does the heavy lifting because it is guaranteed present on
/// every supported Windows version: download, zip extraction, and the
/// `runas` verb for UAC elevation all come free without extra crates.
#[cfg(windows)]
pub(crate) fn download_and_launch_installer() -> Result<String, String> {
    if std::env::consts::ARCH == "aarch64" {
        return Err(
            "the virtual-cable driver does not exist for ARM64 Windows yet — use the browser extension instead"
                .to_string(),
        );
    }
    let script = format!(
        "$ErrorActionPreference='Stop';          [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
         $dir = Join-Path $env:TEMP 'submarine-vbcable'; \
         New-Item -ItemType Directory -Force -Path $dir | Out-Null; \
         $zip = Join-Path $dir 'vbcable.zip'; \
         Invoke-WebRequest -UseBasicParsing -Uri '{}' -OutFile $zip; \
         Expand-Archive -Force $zip $dir; \
         $setup = Get-ChildItem $dir -Filter 'VBCABLE_Setup_x64.exe' -Recurse | Select-Object -First 1; \
         if (!$setup) {{ throw 'installer exe not found in vendor zip' }}; \
         Start-Process -FilePath $setup.FullName -Verb RunAs; \
         Write-Output 'installer launched'",
        VBCABLE_URL
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|e| format!("could not start powershell: {e}"))?;
    if output.status.success() {
        Ok("approve the admin prompt, then click Install in the driver window — afterwards come back and press Refresh devices"
            .to_string())
    } else {
        Err(format!(
            "download failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(not(windows))]
pub(crate) fn download_and_launch_installer() -> Result<String, String> {
    Err("driver install is only needed on Windows".to_string())
}
