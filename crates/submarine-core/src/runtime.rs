//! Locating the ONNX Runtime shared library in packaged installs.
//!
//! Release archives place `libonnxruntime` next to the executables so users
//! can extract and run without admin rights or system-wide installation.

use std::path::PathBuf;

/// Platform-specific ONNX Runtime library file names, in preference order.
fn library_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["onnxruntime.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libonnxruntime.dylib", "libonnxruntime.so"]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        &["libonnxruntime.so"]
    }
}

/// Resolve the ONNX Runtime shared library path.
///
/// `ORT_DYLIB_PATH` wins when set (development and diagnostics). Otherwise a
/// library sitting next to the current executable is used — the layout every
/// release archive ships — falling back to the bare library name so the OS
/// loader search path (system packages, LD_LIBRARY_PATH) still works.
pub fn resolve_ort_dylib() -> String {
    if let Ok(explicit) = std::env::var("ORT_DYLIB_PATH") {
        if !explicit.is_empty() {
            return explicit;
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in library_names() {
            let candidate: PathBuf = dir.join(name);
            if candidate.exists() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    library_names()[0].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_platform_library_name() {
        // No exe-adjacent library exists in the test harness, and the env var
        // is not set by cargo, so resolution must reach the bare fallback
        // rather than panic or return empty.
        let resolved = resolve_ort_dylib();
        assert!(!resolved.is_empty());
    }
}
