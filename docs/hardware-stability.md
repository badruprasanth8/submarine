# Hardware stability audit

Audit of crash and instability risks in the audio path, December 2026.
Method: static review of every `unwrap`/`expect`/`panic`/`unsafe` in
submarine-core and submarine-live, classified by where the code runs
(audio callback, worker thread, or setup), plus the empirical evidence
from the 10-minute continuous soak.

## Verdict

No panic-capable code runs in an OS audio callback, and no unguarded
panic-capable code runs in the worker loop. The engine cannot crash
mid-call from these paths.

## Findings in detail

### Real-time callbacks: clean

The cpal input and output callbacks contain zero `unwrap`/`expect`/
`panic` — they only copy samples into or out of bounded queues and count
overruns. This is the AGENTS.md rule enforced in practice: a panic in a
callback would kill the stream mid-call, so there is nothing there that
can panic.

### Worker-thread unwraps are invariants, locally guarded

The neural isolation stream (`voxlock.rs`) uses `self.buf.as_ref().unwrap()`
in three places. Each is guarded by an explicit `is_none` check or
early-break on the same value lines above in the same single-threaded
function — the buffer cannot change between check and use. These are
invariant assertions, not error paths; if they ever fired it would
indicate a logic bug, not bad input.

### Statistics fallbacks are non-panicking

The large majority of `unwrap` matches are `unwrap_or`/`unwrap_or_else`/
`unwrap_or_default` — explicit fallbacks that cannot panic (missing
enrollment tensor becomes zeros, missing timing data becomes 0.0).

### `unsafe` usage: three justified sites

- `hardware.rs` Windows memory-status FFI (`GlobalMemoryStatusEx`) —
  required for memory reporting on Windows, Windows-only, correct usage
  of a stable Win32 API with proper zero-init and return check.
- `main.rs` `std::env::set_var` for PulseAudio routing — technically UB
  if threads are running, which is why all three calls happen at the top
  of `main` before any audio thread spawns (validated in PR #78: moving
  them earlier fixed deterministic CI output starvation).

### Empirical evidence

- 10-minute continuous soak: memory flat at ~102 MB, zero input drops,
  inference p95 7.4 ms against the 20 ms frame budget.
- linux-live CI gate runs the real pipeline on every PR: drops, latency,
  and envelope correlation all enforced.
- The device-loss recovery path restarts the engine on callback silence;
  the virtual microphone survives restarts so meeting capture persists.

## Residual risks (not crash risks)

- ORT (the ONNX Runtime) is a C++ library invoked through FFI; a fault
  inside it would abort the process. Mitigation: model inputs are
  shape-validated before every call and the auto-restart supervisor
  recovers the engine within seconds.
- Memory growth is bounded (PR #74 fixed the noise-floor leak); long
  multi-hour calls have not yet been soak-tested beyond 10 minutes —
  a 2-hour soak is the natural next audit step.
