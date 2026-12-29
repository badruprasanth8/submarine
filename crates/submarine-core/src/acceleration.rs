use crate::hardware::HardwareInfo;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
    for fallback in ["chunk_q8_mlp.ort", "chunk_int8.ort"] {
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
