# Contributing to Submarine

Thanks for helping build open voice isolation. This project is validation-first: quality claims need measurements, and PRs are small and focused.

## Ground rules

- **No neural inference, allocation, or locking inside OS audio callbacks.** Inference runs in worker threads with bounded queues (see `AGENTS.md`).
- **Measured claims only.** Voice quality or real-time performance claims need at least one of: SI-SDR or another objective metric, interference attenuation, inference latency percentiles, queue drop/underrun counts, or A/B audio artifacts. The office-babble harness (`scripts/test-office-babble.sh`) and CI gates are the measurement backbone.
- **Never claim "100% clarity."** Same-pitch overlapping speech is a documented architectural limitation (see `docs/office-babble.md`); honest capability communication is a product feature.
- **Independent IP.** Do not copy Hush AI implementation. Hush may be read as a technical reference; Submarine is not a wrapper.
- **Privacy.** Enrollment and call audio stay local. No telemetry without explicit opt-in design discussion in an issue first.

## How to contribute

1. Open an issue or pick an existing one — the project board tracks priorities.
2. Small focused PRs. Run `cargo fmt` and `cargo test` before pushing.
3. CI must pass: rust (ubuntu/windows), linux-live audio validation, denoise-live, security scans, Devin Review. macOS runs post-merge due to runner capacity.
4. If your PR changes validation-measurable behavior, include before/after measurements in the PR description.

## Development setup

```bash
cargo build --release
scripts/download-models.sh   # fetches the model weights (Apache-2.0)
```

For live testing on Linux, `scripts/test-office-babble.sh` and the virtual-microphone harness in `scripts/` exercise the full pipeline without real hardware.

## License

Apache-2.0. By contributing you agree your contributions are licensed under the same terms.
