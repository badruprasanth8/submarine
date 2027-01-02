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

/// Endpoint names after branding — what the user picks in Zoom/Teams. The
/// rename is best-effort (the endpoint registry keys are ACL-protected); the
/// app matches legacy and branded names interchangeably so a failed rename
/// never breaks routing.
pub(crate) const BRANDED_CAPTURE_NAME: &str = "Submarine Microphone";
pub(crate) const BRANDED_RENDER_NAME: &str = "Submarine Virtual Output";

/// True when a capture-endpoint name is the virtual microphone, branded or
/// legacy. Centralized because every picker, hint, and auto-router must agree.
pub(crate) fn is_virtual_capture(name: &str) -> bool {
    name.contains("CABLE Output") || name.contains(BRANDED_CAPTURE_NAME)
}

/// True when a render-endpoint name is the cable's playback side.
pub(crate) fn is_virtual_render(name: &str) -> bool {
    name.contains(CABLE_NAME_FRAGMENT) || name.contains(BRANDED_RENDER_NAME)
}

/// True when any output device looks like the virtual cable — meaning the
/// driver is already installed and no button should be offered.
pub(crate) fn cable_present(output_devices: &[String]) -> bool {
    output_devices.iter().any(|name| is_virtual_render(name))
}

/// True when the cable is installed but still carries the vendor name —
/// the rebranding step has not run or could not write the registry.
pub(crate) fn cable_needs_rebrand(input_devices: &[String]) -> bool {
    input_devices
        .iter()
        .any(|name| name.contains("CABLE Output"))
        && !input_devices
            .iter()
            .any(|name| name.contains(BRANDED_CAPTURE_NAME))
}

#[cfg(windows)]
pub(crate) const VBCABLE_URL: &str =
    "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack43.zip";

/// The elevated payload, written to a temp .ps1 and run as admin. One UAC
/// prompt covers everything: vendor installer plus endpoint rebranding.
/// Rebranding rewrites the endpoint friendly-name registry values so meeting
/// apps list "Submarine Microphone" instead of "CABLE Output" — the keys are
/// ACL-protected (SYSTEM-owned), so the script first tries a direct write and
/// falls back to taking ownership. Every step is best-effort: the cable works
/// under its vendor name regardless.
#[cfg(windows)]
const ELEVATED_PAYLOAD: &str = r#"
$ErrorActionPreference = 'Continue'
$dir = Join-Path $env:TEMP 'submarine-vbcable'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$log = Join-Path $dir 'install.log'

# Install phase — skipped when the driver is already present (rebrand-only
# runs for users who installed before branding existed).
if ($mode -ne 'rebrand-only') {
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $zip = Join-Path $dir 'vbcable.zip'
        Invoke-WebRequest -UseBasicParsing -Uri 'VBCABLE_URL_PLACEHOLDER' -OutFile $zip
        Expand-Archive -Force $zip $dir
        $setup = Get-ChildItem $dir -Filter 'VBCABLE_Setup_x64.exe' -Recurse | Select-Object -First 1
        if (!$setup) { throw 'installer exe not found in vendor zip' }
        # -Wait so the rebrand runs after the user finishes the vendor GUI.
        Start-Process -FilePath $setup.FullName -Wait
        Start-Sleep -Seconds 3
    } catch {
        "install phase failed: $_" | Out-File $log
    }
}

# Rebrand phase — rewrite endpoint friendly names under MMDevices.
$renamed = 0
$mm = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio'
foreach ($cls in @('Capture', 'Render')) {
    $base = Join-Path $mm $cls
    if (!(Test-Path $base)) { continue }
    foreach ($ep in Get-ChildItem $base) {
        $props = Join-Path $ep.PSPath 'Properties'
        if (!(Test-Path $props)) { continue }
        $item = Get-ItemProperty $props -ErrorAction SilentlyContinue
        if (!$item) { continue }
        $fn = $item.'{a45c254e-df1c-4efd-8020-67d146a850e0},2'
        if ($fn -notmatch 'CABLE') { continue }
        $new = if ($cls -eq 'Capture') { 'Submarine Microphone' } else { 'Submarine Virtual Output' }
        try {
            Set-ItemProperty -Path $props -Name '{a45c254e-df1c-4efd-8020-67d146a850e0},2' -Value $new -ErrorAction Stop
            $renamed++
        } catch {
            # ACL-protected keys: take ownership as admin, grant full control, retry.
            try {
                $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
                    ($props -replace '^Microsoft\.PowerShell\.Core\Registry::HKEY_LOCAL_MACHINE\',''),
                    [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree,
                    [System.Security.AccessControl.RegistryRights]::TakeOwnership)
                if ($key) {
                    $acl = $key.GetAccessControl()
                    $admins = New-Object System.Security.Principal.NTAccount('Administrators')
                    $acl.SetOwner($admins)
                    $key.SetAccessControl($acl)
                    $rule = New-Object System.Security.AccessControl.RegistryAccessRule(
                        $admins, 'FullControl', 'ContainerInherit', 'None', 'Allow')
                    $acl.AddAccessRule($rule)
                    $key.SetAccessControl($acl)
                    $key.Close()
                    Set-ItemProperty -Path $props -Name '{a45c254e-df1c-4efd-8020-67d146a850e0},2' -Value $new
                    $renamed++
                }
            } catch {
                "rebrand failed for $fn : $_" | Out-File -Append $log
            }
        }
    }
}
"rebrand complete: $renamed endpoints renamed" | Out-File -Append $log
"#;

/// Download the vendor zip and launch the installer elevated — or, when the
/// cable is already installed, run only the rebranding. Blocking — callers
/// must run this on a worker thread, never the render thread.
#[cfg(windows)]
pub(crate) fn download_and_launch_installer() -> Result<String, String> {
    launch_elevated("install")
}

/// Elevated rebrand without reinstall — for cables installed before the
/// branding existed. Blocking like the installer path.
#[cfg(windows)]
pub(crate) fn launch_rebrand() -> Result<String, String> {
    launch_elevated("rebrand-only")
}

#[cfg(windows)]
fn launch_elevated(mode: &str) -> Result<String, String> {
    if std::env::consts::ARCH == "aarch64" {
        return Err(
            "the virtual-cable driver does not exist for ARM64 Windows yet — use the browser extension instead"
                .to_string(),
        );
    }
    // Write the payload to a temp file with the mode baked in: environment
    // variables do not survive the elevation boundary, and passing a
    // multi-line script through nested command-line quoting is unreliable —
    // a file is exact.
    let payload = format!(
        "$mode = '{}'\n{}",
        mode,
        ELEVATED_PAYLOAD.replace("VBCABLE_URL_PLACEHOLDER", VBCABLE_URL)
    );
    let script_path = std::env::temp_dir().join("submarine-elevated-setup.ps1");
    std::fs::write(&script_path, &payload)
        .map_err(|e| format!("could not write installer script: {e}"))?;
    let script_string = script_path.to_string_lossy().to_string();
    // One UAC prompt for the whole payload. -WindowStyle Hidden keeps the
    // console flash off the user's screen; the vendor GUI still shows
    // normally because it is a separate process.
    let launcher = format!(
        "Start-Process powershell -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{}'; Write-Output 'launched'",
        script_string.replace('\'', "''")
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &launcher])
        .output()
        .map_err(|e| format!("could not start powershell: {e}"))?;
    if output.status.success() {
        if mode == "rebrand-only" {
            Ok("approve the admin prompt — the rename finishes in a few seconds, then press Refresh devices and pick Submarine Microphone in your meeting app".to_string())
        } else {
            Ok("approve the admin prompt, then click Install in the driver window — afterwards come back and press Refresh devices, then pick Submarine Microphone in your meeting app".to_string())
        }
    } else {
        Err(format!(
            "setup launch failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(not(windows))]
pub(crate) fn download_and_launch_installer() -> Result<String, String> {
    Err("driver install is only needed on Windows".to_string())
}

#[cfg(not(windows))]
pub(crate) fn launch_rebrand() -> Result<String, String> {
    Err("driver install is only needed on Windows".to_string())
}
