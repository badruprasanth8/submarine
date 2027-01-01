//! Optional SIMD/FP16 acceleration detection and dispatch.
//!
//! CPU is always the baseline; acceleration paths must be benchmarked,
//! never assumed faster (see docs/hardware-acceleration.md). Detection is
//! runtime feature queries, not compile-time target assumptions, so one
//! binary serves both a 2012 Athlon and a modern desktop.

use crate::hardware::HardwareInfo;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The user-selectable performance/quality ladder. Each step trades CPU
/// cost against isolation quality and latency; the runtime plan resolves
/// Auto from measured hardware, and sustained overload steps down one level
/// automatically rather than glitching audio.
pub enum PerformanceProfile {
    /// Hardware-driven recommendation (default behavior).
    Auto,
    /// Minimum CPU/RAM: smallest model, widest frames, one thread, any machine.
    Low,
    /// Hardware recommendation with quality/latency balanced (default UX mode).
    Balanced,
    /// Best quality/latency the machine allows, even at higher CPU cost.
    Strong,
}

impl PerformanceProfile {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "low" => Some(Self::Low),
            "balanced" | "medium" => Some(Self::Balanced),
            "strong" | "performance" => Some(Self::Strong),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Low => "low",
            Self::Balanced => "balanced",
            Self::Strong => "strong",
        }
    }
}

/// Resolve the runtime plan for a user-facing performance profile.
///
/// `Auto` and `Balanced` follow the hardware recommendation. `Low` forces the
/// most conservative configuration on any machine; `Strong` favors quality
/// and latency over CPU cost without exceeding what the hardware can usefully
/// parallelize.
pub fn resolve_profile_plan(hardware: &HardwareInfo, profile: PerformanceProfile) -> RuntimePlan {
    let automatic = recommend_runtime_plan(hardware);
    match profile {
        PerformanceProfile::Auto | PerformanceProfile::Balanced => automatic,
        PerformanceProfile::Low => RuntimePlan {
            tier: RuntimeTier::Legacy,
            chunk_file: "chunk_q8_mlp.ort",
            frame_ms: 40,
            inference_threads: 1,
            reason: "low profile forces the smallest model, 40 ms frames, and one thread regardless of hardware".to_string(),
            accelerator_candidates: automatic.accelerator_candidates,
        },
        PerformanceProfile::Strong => {
            let cores = hardware.logical_cores;
            RuntimePlan {
                tier: RuntimeTier::AcceleratedCandidate,
                chunk_file: "chunk_int8.ort",
                frame_ms: 20,
                inference_threads: if cores >= 4 { 2 } else { 1 },
                reason: "strong profile favors quality and latency over CPU cost".to_string(),
                accelerator_candidates: automatic.accelerator_candidates,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Machine capability classification. Legacy machines get the smallest
/// model and widest frames; balanced is the measured default;
/// accelerated-candidate machines could in principle run GPU/NPU execution
/// providers — currently still CPU, per the acceleration decision doc.
pub enum RuntimeTier {
    Legacy,
    Balanced,
    AcceleratedCandidate,
}

impl RuntimeTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Balanced => "balanced",
            Self::AcceleratedCandidate => "accelerated-candidate",
        }
    }
}

#[derive(Clone, Debug)]
/// The resolved runtime configuration: which chunk model, frame size,
/// and thread count this machine should run, plus the human-readable
/// reason logged at engine start for diagnostics.
pub struct RuntimePlan {
    pub tier: RuntimeTier,
    pub chunk_file: &'static str,
    pub frame_ms: usize,
    pub inference_threads: usize,
    pub reason: String,
    pub accelerator_candidates: Vec<&'static str>,
}

fn has_feature(hardware: &HardwareInfo, feature: &str) -> bool {
    hardware.features.iter().any(|present| present == feature)
}

/// Resolve an automatic model choice to a file that exists when possible.
/// Explicit user/model overrides should bypass this helper.
pub fn resolve_available_chunk_file(model_dir: &Path, preferred: &str) -> String {
    if model_dir.join(preferred).exists() {
        return preferred.to_string();
    }
    for fallback in [
        "chunk_q8_mlp.ort",
        "chunk_int8.ort",
        "chunk_int8.onnx",
        "chunk_q8_mask.ort",
    ] {
        if fallback != preferred && model_dir.join(fallback).exists() {
            return fallback.to_string();
        }
    }
    preferred.to_string()
}

/// CPU-first runtime recommendation.
///
/// GPU/NPU entries are probe candidates only. They must be micro-benchmarked
/// and validated for operator compatibility before use; this function never
/// assumes they are faster than CPU.
pub fn recommend_runtime_plan(hardware: &HardwareInfo) -> RuntimePlan {
    let low_core_count = hardware.logical_cores > 0 && hardware.logical_cores <= 2;
    let low_memory = hardware
        .total_memory_kib
        .is_some_and(|memory| memory < 6 * 1024 * 1024);
    let x86 = matches!(hardware.arch, "x86" | "x86_64");
    let aarch64 = hardware.arch == "aarch64";
    let avx2 = has_feature(hardware, "avx2");
    let avx512_fp16 = has_feature(hardware, "avx512fp16");
    let arm_fp16 = has_feature(hardware, "fp16");

    let mut accelerator_candidates = Vec::new();
    match (hardware.os, hardware.arch) {
        ("windows", "x86_64") => {
            accelerator_candidates.extend(["DirectML", "OpenVINO", "CUDA/TensorRT"])
        }
        ("windows", "aarch64") => accelerator_candidates.extend(["DirectML", "Qualcomm QNN"]),
        ("macos", _) => accelerator_candidates.push("CoreML/ANE"),
        ("linux", "x86_64") => accelerator_candidates.extend(["OpenVINO", "CUDA/TensorRT"]),
        ("linux", "aarch64") => accelerator_candidates.push("platform NPU delegate"),
        _ => {}
    }

    if x86 && (!avx2 || low_core_count || low_memory) {
        return RuntimePlan {
            tier: RuntimeTier::Legacy,
            chunk_file: "chunk_q8_mlp.ort",
            frame_ms: 40,
            inference_threads: 1,
            reason: "small quantized model and 40 ms frames are safest for SSE2-era, dual-core, or low-memory machines".to_string(),
            accelerator_candidates,
        };
    }

    if x86 && avx512_fp16 {
        return RuntimePlan {
            tier: RuntimeTier::AcceleratedCandidate,
            chunk_file: "chunk_int8.ort",
            frame_ms: 20,
            inference_threads: 1,
            reason: "AVX2/AVX-512 machine uses the faster measured int8 CPU path now; FP16 remains a benchmark candidate".to_string(),
            accelerator_candidates,
        };
    }

    if x86 && avx2 {
        return RuntimePlan {
            tier: RuntimeTier::Balanced,
            chunk_file: "chunk_int8.ort",
            frame_ms: 20,
            inference_threads: 1,
            reason: "int8 quantized inference was faster than q8mlp on the measured AVX2 development CPU".to_string(),
            accelerator_candidates,
        };
    }

    if aarch64 {
        let constrained = low_core_count || low_memory;
        return RuntimePlan {
            tier: if constrained {
                RuntimeTier::Legacy
            } else if arm_fp16 {
                RuntimeTier::AcceleratedCandidate
            } else {
                RuntimeTier::Balanced
            },
            chunk_file: "chunk_q8_mlp.ort",
            frame_ms: if constrained { 40 } else { 20 },
            inference_threads: 1,
            reason: "ARM CPU uses the smaller quantized model until NEON/FP16 variants are benchmarked on-device".to_string(),
            accelerator_candidates,
        };
    }

    RuntimePlan {
        tier: RuntimeTier::Legacy,
        chunk_file: "chunk_q8_mlp.ort",
        frame_ms: 40,
        inference_threads: 1,
        reason: "unknown architecture uses the conservative CPU baseline".to_string(),
        accelerator_candidates,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hardware(
        arch: &'static str,
        features: &[&str],
        cores: usize,
        memory_kib: Option<u64>,
    ) -> HardwareInfo {
        HardwareInfo {
            os: "linux",
            arch,
            cpu_label: "test".to_string(),
            logical_cores: cores,
            total_memory_kib: memory_kib,
            features: features.iter().map(|feature| feature.to_string()).collect(),
        }
    }

    #[test]
    fn automatic_chunk_choice_falls_back_to_available_model() {
        let dir = std::env::temp_dir().join(format!(
            "submarine-model-fallback-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("chunk_q8_mlp.ort"), []).unwrap();
        assert_eq!(
            resolve_available_chunk_file(&dir, "chunk_int8.ort"),
            "chunk_q8_mlp.ort"
        );
        std::fs::write(dir.join("chunk_int8.ort"), []).unwrap();
        assert_eq!(
            resolve_available_chunk_file(&dir, "chunk_int8.ort"),
            "chunk_int8.ort"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sse2_only_x86_uses_legacy_plan() {
        let plan = recommend_runtime_plan(&hardware("x86_64", &["sse2"], 2, Some(4 * 1024 * 1024)));
        assert_eq!(plan.tier, RuntimeTier::Legacy);
        assert_eq!(plan.chunk_file, "chunk_q8_mlp.ort");
        assert_eq!(plan.frame_ms, 40);
        assert_eq!(plan.inference_threads, 1);
    }

    #[test]
    fn avx2_x86_uses_measured_int8_plan() {
        let plan = recommend_runtime_plan(&hardware("x86_64", &["sse2", "avx", "avx2"], 8, None));
        assert_eq!(plan.tier, RuntimeTier::Balanced);
        assert_eq!(plan.chunk_file, "chunk_int8.ort");
        assert_eq!(plan.frame_ms, 20);
    }

    #[test]
    fn low_memory_avx2_machine_stays_conservative() {
        let plan = recommend_runtime_plan(&hardware(
            "x86_64",
            &["sse2", "avx", "avx2"],
            2,
            Some(4 * 1024 * 1024),
        ));
        assert_eq!(plan.tier, RuntimeTier::Legacy);
        assert_eq!(plan.frame_ms, 40);
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    fn hardware(features: &[&str], cores: usize, memory_kib: Option<u64>) -> HardwareInfo {
        HardwareInfo {
            os: "linux",
            arch: "x86_64",
            cpu_label: "test".to_string(),
            logical_cores: cores,
            total_memory_kib: memory_kib,
            features: features.iter().map(|feature| feature.to_string()).collect(),
        }
    }

    #[test]
    fn low_profile_is_conservative_even_on_fast_hardware() {
        let machine = hardware(&["sse2", "avx", "avx2", "avx512fp16"], 16, None);
        let plan = resolve_profile_plan(&machine, PerformanceProfile::Low);
        assert_eq!(plan.chunk_file, "chunk_q8_mlp.ort");
        assert_eq!(plan.frame_ms, 40);
        assert_eq!(plan.inference_threads, 1);
    }

    #[test]
    fn strong_profile_uses_extra_thread_only_with_enough_cores() {
        let big = hardware(&["sse2", "avx2"], 8, None);
        let small = hardware(&["sse2", "avx2"], 2, None);
        assert_eq!(
            resolve_profile_plan(&big, PerformanceProfile::Strong).inference_threads,
            2
        );
        assert_eq!(
            resolve_profile_plan(&small, PerformanceProfile::Strong).inference_threads,
            1
        );
        assert_eq!(
            resolve_profile_plan(&big, PerformanceProfile::Strong).frame_ms,
            20
        );
    }

    #[test]
    fn balanced_matches_automatic_recommendation() {
        let machine = hardware(&["sse2"], 2, Some(4 * 1024 * 1024));
        let automatic = recommend_runtime_plan(&machine);
        let balanced = resolve_profile_plan(&machine, PerformanceProfile::Balanced);
        assert_eq!(automatic.frame_ms, balanced.frame_ms);
        assert_eq!(automatic.chunk_file, balanced.chunk_file);
    }

    #[test]
    fn profile_parsing_accepts_documented_names() {
        assert_eq!(
            PerformanceProfile::parse("low"),
            Some(PerformanceProfile::Low)
        );
        assert_eq!(
            PerformanceProfile::parse("Balanced"),
            Some(PerformanceProfile::Balanced)
        );
        assert_eq!(
            PerformanceProfile::parse("performance"),
            Some(PerformanceProfile::Strong)
        );
        assert_eq!(PerformanceProfile::parse("bogus"), None);
    }
}
