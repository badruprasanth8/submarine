//! Animation primitives: the Avira-grade polish layer. egui repaints
//! on demand, so continuous animation is a contract — any widget that
//! animates must keep repaints scheduled or the motion freezes between
//! input events. All helpers here are pure functions of time so the
//! visual state is deterministic given the clock.

use eframe::egui;
use std::time::Instant;

/// Breathing phase 0..1..0 over `period` seconds — the gentle pulse of
/// the status ring when the engine is healthy. Sine-shaped so the
/// motion eases at both extremes instead of bouncing.
pub(crate) fn breathe(now: Instant, epoch: Instant, period_secs: f32) -> f32 {
    let t = now.duration_since(epoch).as_secs_f32() / period_secs;
    ((t * std::f32::consts::TAU).sin() + 1.0) / 2.0
}

/// Continuous rotation phase 0..1 — spinner-style arc sweep for
/// transitional states (starting, restarting).
pub(crate) fn spin(now: Instant, epoch: Instant, period_secs: f32) -> f32 {
    (now.duration_since(epoch).as_secs_f32() / period_secs).fract()
}

/// Exponential approach toward a target with separate attack/release
/// rates — the meter ballistics that make audio meters feel physical
/// instead of digital: fast up, slow down. `dt` in seconds.
pub(crate) fn approach(current: f32, target: f32, dt: f32, attack: f32, release: f32) -> f32 {
    let rate = if target > current { attack } else { release };
    let k = 1.0 - (-dt * rate).exp();
    current + (target - current) * k
}

/// Ease-out cubic 0..1 — entrances settle fast then glide.
pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Keep repaints flowing while anything on screen animates. egui only
/// repaints on input by default; without this the ring freezes the
/// moment the user stops touching the mouse.
pub(crate) fn keep_animating(ctx: &egui::Context) {
    ctx.request_repaint_after(std::time::Duration::from_millis(33));
}
