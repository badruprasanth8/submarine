# Beamforming feasibility: spatial power response of a 2-mic delay-and-sum
# beamformer steered at the mouth, for realistic consumer geometries.
# Answers: how many dB of interferer suppression does geometry alone buy,
# per frequency, BEFORE any adaptive processing?
import numpy as np

C = 343.0

def power_response(mics, steer, source, freq):
    # normalized beamformer power response for a plane/spherical wave from
    # `source` at `freq`, steered to `steer`. 1.0 = perfectly passed.
    k = 2 * np.pi * freq / C
    def transfer(pos):
        # spherical wave propagation delays+amplitudes at each mic
        ds = [np.linalg.norm(np.array(pos) - np.array(m)) for m in mics]
        return np.array([np.exp(-1j * k * d) / max(d, 0.02) for d in ds]), ds
    hs, _ = transfer(source)
    ht, steer_ds = transfer(steer)
    # delay-and-sum weights: align phases to the steer direction, normalize amplitude
    w = np.conj(ht) / np.abs(ht)
    w = w / np.sum(np.abs(w))
    response = np.abs(np.sum(w * hs)) ** 2
    # reference: same source energy captured by mic 1 alone
    ref = np.abs(hs[0]) ** 2
    return response / ref

def band_average(mics, steer, source, fmin=300, fmax=3400, steps=32):
    freqs = np.linspace(fmin, fmax, steps)
    vals = [power_response(mics, steer, source, f) for f in freqs]
    return 10 * np.log10(np.mean(vals))

print("mic geometry: boom at origin, second mic 30cm along +x (laptop builtin)")
mics = [(0, 0, 0), (0.30, 0, 0)]
target = (0, 0, 0.05)  # mouth 5cm in front of boom
print()
print("interferer position        | spatial suppression dB (speech band avg)")
for label, pos in [
    ("colleague side 1m   ", (0, 1.0, 0.3)),
    ("colleague front 1m  ", (0, 0, 1.0)),
    ("colleague behind 1.5m", (0, -1.5, 0.0)),
    ("nearside chatter 0.7m", (0, 0.7, 0.5)),
]:
    print(f"  {label}       | {band_average(mics, target, pos):+.1f} dB")
print()
print("=== comparison: 4cm earbud-wire spacing (cheap inline-mic trick) ===")
mics_close = [(0, 0, 0), (0.04, 0, 0)]
for label, pos in [("colleague side 1m", (0, 1.0, 0.3)), ("colleague front 1m", (0, 0, 1.0))]:
    print(f"  {label}       | {band_average(mics_close, target, pos):+.1f} dB")
print()
print("=== comparison: laptop builtin stereo-pair style (7cm spacing, both far) ===")
# user mouth 40cm from laptop; both mics far — no proximity advantage
mics_lap = [(0, 0, 0), (0.07, 0, 0)]
target_far = (0, 0, 0.40)
for label, pos in [("colleague side 1m", (0, 1.0, -0.1)), ("colleague 45deg", (0.7, 0, 0.7))]:
    print(f"  {label}       | {band_average(mics_lap, target_far, pos):+.1f} dB")
print()
print("=== target self-response sanity (should be ~0dB = preserved) ===")
print(f"  target at steer point | {band_average(mics, target, target):+.2f} dB")
print()
print("=== misalignment cost: clock drift effect on suppression ===")
# simulate small time misalignment in the steering — fraction of sample
def misaligned_response(mics, steer, source, freq, misalign_samples, sr=16000):
    k = 2 * np.pi * freq / C
    def transfer(pos):
        ds = [np.linalg.norm(np.array(pos) - np.array(m)) for m in mics]
        return np.array([np.exp(-1j * k * d) / max(d, 0.02) for d in ds])
    hs = transfer(source)
    ht = transfer(steer)
    w = np.conj(ht) / np.abs(ht)
    # apply misalignment as extra phase rotation on channel 2
    w[1] *= np.exp(-1j * 2 * np.pi * freq * misalign_samples / sr)
    w = w / np.sum(np.abs(w))
    response = np.abs(np.sum(w * hs)) ** 2
    ref = np.abs(hs[0]) ** 2
    return response / ref

def band_mis(mis):
    freqs = np.linspace(300, 3400, 32)
    return 10*np.log10(np.mean([misaligned_response(mics, target, (0,1.0,0.3), f, mis) for f in freqs]))
print("  interferer side 1m, suppression vs steering misalignment:")
for mis in [0.0, 0.25, 0.5, 1.0, 2.0]:
    print(f"    {mis:+.2f} samples off | {band_mis(mis):+.1f} dB")
