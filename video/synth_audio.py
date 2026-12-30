#!/usr/bin/env python3
"""CC0 procedural soundtrack & SFX synthesizer for Omni-Cute HyperFrames videos.

Inspired by the forensic loudness & pacing profile of IskakovDamir/apple-motion:
- Launch film (`music.wav`): 120 BPM, 12 bars (48 beats = 24.0s) + 3.0s closing hit decay = 27.0s,
  mastered via two-pass FFmpeg EBU R128 loudnorm to -17.4 LUFS / -2.0 dBTP.
- Feature demo (`music-demo.wav`): 112 BPM, 28.0s gentle ambient pulse,
  mastered to -20.0 LUFS / -2.0 dBTP.
- SFX kit (`whoosh.wav`, `click.wav`, `shutter.wav`, `hit.wav`), 48 kHz stereo 16-bit PCM.
"""
import json
import re
import subprocess
import wave
from pathlib import Path

import numpy as np

SR = 48000
ROOT = Path(__file__).resolve().parent


def write_wav(path: Path, x: np.ndarray) -> None:
    arr = np.asarray(x, dtype=np.float64)
    if arr.ndim == 1:
        arr = np.stack([arr, arr], axis=1)
    peak = float(np.abs(arr).max())
    if peak > 0.96:
        arr = arr / peak * 0.96
    pcm = (np.clip(arr, -1.0, 1.0) * 32767.0).astype("<i2")
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(2)
        wf.setframerate(SR)
        wf.writeframes(pcm.tobytes())


def env_exp(n: int, decay_s: float) -> np.ndarray:
    return np.exp(-(np.arange(n) / SR) / max(decay_s, 1e-4))


def one_pole_lp(x: np.ndarray, cutoff_hz: float) -> np.ndarray:
    # Fast vectorized RC low-pass approximation via FFT shelf for offline synthesis
    freqs = np.fft.rfftfreq(len(x), d=1.0 / SR)
    spec = np.fft.rfft(x)
    resp = 1.0 / np.sqrt(1.0 + (freqs / max(cutoff_hz, 20.0)) ** 4)
    return np.fft.irfft(spec * resp, n=len(x))


def band_pass(x: np.ndarray, lo_hz: float, hi_hz: float) -> np.ndarray:
    freqs = np.fft.rfftfreq(len(x), d=1.0 / SR)
    spec = np.fft.rfft(x)
    lo = 1.0 / np.sqrt(1.0 + (lo_hz / np.maximum(freqs, 1.0)) ** 4)
    hi = 1.0 / np.sqrt(1.0 + (freqs / max(hi_hz, 20.0)) ** 4)
    return np.fft.irfft(spec * lo * hi, n=len(x))


def add_stereo(mix: np.ndarray, sig: np.ndarray, start_s: float, gain_l: float = 1.0, gain_r: float = 1.0) -> None:
    i0 = int(round(start_s * SR))
    if i0 >= mix.shape[0]:
        return
    n = min(len(sig), mix.shape[0] - i0)
    if n <= 0:
        return
    mix[i0 : i0 + n, 0] += sig[:n] * gain_l
    mix[i0 : i0 + n, 1] += sig[:n] * gain_r


def synth_kick(rng: np.random.Generator, punch: float = 1.0) -> np.ndarray:
    n = int(0.32 * SR)
    t = np.arange(n) / SR
    freq = 46.0 + 108.0 * np.exp(-t / 0.032)
    phase = 2.0 * np.pi * np.cumsum(freq) / SR
    body = np.sin(phase) * env_exp(n, 0.13)
    click = one_pole_lp(rng.standard_normal(n), 3200.0) * env_exp(n, 0.005) * 0.18
    return (body + click) * 0.85 * punch


def synth_rim(rng: np.random.Generator) -> np.ndarray:
    n = int(0.11 * SR)
    t = np.arange(n) / SR
    tone = (np.sin(2 * np.pi * 880 * t) + 0.55 * np.sin(2 * np.pi * 1760 * t)) * env_exp(n, 0.018)
    snap = band_pass(rng.standard_normal(n), 1500.0, 5200.0) * env_exp(n, 0.022)
    return (tone * 0.25 + snap * 0.35) * 0.72


def synth_hat(rng: np.random.Generator, decay_s: float = 0.038) -> np.ndarray:
    n = int(max(0.08, decay_s * 3.5) * SR)
    noise = band_pass(rng.standard_normal(n), 5800.0, 14500.0)
    return noise * env_exp(n, decay_s) * 0.24


def synth_pluck(freq: float, dur_s: float, bright: float = 2200.0) -> np.ndarray:
    n = int(dur_s * SR)
    t = np.arange(n) / SR
    osc = (
        np.sin(2 * np.pi * freq * t)
        + 0.42 * np.sin(2 * np.pi * freq * 2.0 * t)
        + 0.18 * np.sin(2 * np.pi * freq * 3.0 * t)
        + 0.08 * np.sin(2 * np.pi * freq * 0.5 * t)
    )
    attack = np.minimum(1.0, t / 0.008)
    env = attack * env_exp(n, dur_s * 0.32)
    return one_pole_lp(osc * env, bright) * 0.28


def synth_pad_chord(freqs: list[float], dur_s: float, cutoff: float = 1100.0) -> np.ndarray:
    n = int(dur_s * SR)
    t = np.arange(n) / SR
    sig = np.zeros(n, dtype=np.float64)
    for idx, f in enumerate(freqs):
        det = 1.0 + (idx - 1.5) * 0.0022
        saw = 2.0 * ((t * f * det) % 1.0) - 1.0
        tri = np.sin(2 * np.pi * f * t)
        sig += (0.55 * tri + 0.28 * saw) / len(freqs)
    fade_in = np.minimum(1.0, t / 0.35)
    fade_out = np.minimum(1.0, (dur_s - t) / 0.45)
    return one_pole_lp(sig * fade_in * fade_out, cutoff) * 0.32


def synth_final_hit(rng: np.random.Generator, dur_s: float = 3.0) -> np.ndarray:
    n = int(dur_s * SR)
    t = np.arange(n) / SR
    f = 41.2 + 78.0 * np.exp(-t / 0.045)
    sub = np.sin(2 * np.pi * np.cumsum(f) / SR) * env_exp(n, 0.92)
    chord = (
        np.sin(2 * np.pi * 164.81 * t)
        + 0.7 * np.sin(2 * np.pi * 246.94 * t)
        + 0.5 * np.sin(2 * np.pi * 329.63 * t)
    ) * env_exp(n, 1.15) * 0.16
    air = band_pass(rng.standard_normal(n), 280.0, 2600.0) * env_exp(n, 0.38) * 0.22
    fade_tail = np.minimum(1.0, (dur_s - t) / 0.35)
    return (sub * 0.78 + chord + air) * fade_tail


def synth_whoosh(rng: np.random.Generator) -> np.ndarray:
    dur_s = 0.46
    n = int(dur_s * SR)
    t = np.arange(n) / SR
    env = np.sin(np.pi * t / dur_s) ** 2.2
    raw = rng.standard_normal(n)
    lo = band_pass(raw, 220.0, 1400.0) * (1.0 - t / dur_s)
    hi = band_pass(raw, 1200.0, 5200.0) * (t / dur_s)
    sig = (lo + hi) * env * 0.65
    pan = np.linspace(0.7, 1.0, n)
    return np.stack([sig * pan[::-1], sig * pan], axis=1)


def synth_click(rng: np.random.Generator) -> np.ndarray:
    n = int(0.065 * SR)
    t = np.arange(n) / SR
    tone = np.sin(2 * np.pi * 1320 * t) * env_exp(n, 0.011)
    tick = band_pass(rng.standard_normal(n), 2600.0, 7200.0) * env_exp(n, 0.004)
    return (tone * 0.36 + tick * 0.30) * 0.85


def synth_shutter(rng: np.random.Generator) -> np.ndarray:
    n = int(0.18 * SR)
    out = np.zeros(n)
    for off_s, amp in ((0.0, 0.75), (0.048, 0.55)):
        i0 = int(off_s * SR)
        m = int(0.032 * SR)
        seg = band_pass(rng.standard_normal(m), 900.0, 6800.0) * env_exp(m, 0.007)
        out[i0 : i0 + m] += seg * amp
    return out * 0.8


def build_launch_bed(out_raw: Path) -> None:
    rng = np.random.default_rng(7)
    bpm = 120.0
    beat = 60.0 / bpm  # 0.5s
    bars = 12  # 48 beats = 24.0s
    total_s = 27.0
    mix = np.zeros((int(total_s * SR), 2), dtype=np.float64)

    # Dark modern Apple-keynote progression in E minor (Em - C - G - D)
    chords = [
        [164.81, 196.00, 246.94, 329.63],
        [130.81, 196.00, 246.94, 329.63],
        [146.83, 196.00, 246.94, 293.66],
        [146.83, 185.00, 220.00, 293.66],
    ]
    arp = [329.63, 392.00, 493.88, 659.25]

    for bar in range(bars):
        t_bar = bar * 4 * beat
        ch = chords[bar % len(chords)]
        cutoff = 720.0 if bar < 2 else (1450.0 if bar < 8 else (980.0 if bar < 10 else 1900.0))
        add_stereo(mix, synth_pad_chord(ch, 4 * beat + 0.12, cutoff=cutoff), t_bar, 0.52, 0.52)

        # Bass pulse on bar root
        root = ch[0] * 0.5
        if bar >= 2:
            for b in range(4):
                add_stereo(mix, synth_pluck(root, beat * 0.85, bright=420.0), t_bar + b * beat, 0.85, 0.85)

        # Four-on-the-floor kick (skip intro bars 0..1 and break bar 8)
        if bar >= 2 and bar != 8:
            punch = 0.72 if bar < 4 else 1.0
            for b in range(4):
                add_stereo(mix, synth_kick(rng, punch), t_bar + b * beat, 0.78, 0.78)

        # Rim on 2 & 4
        if bar >= 4 and bar != 8:
            add_stereo(mix, synth_rim(rng), t_bar + 1 * beat, 0.55, 0.62)
            add_stereo(mix, synth_rim(rng), t_bar + 3 * beat, 0.62, 0.55)

        # Crisp 8th-note hats
        if bar >= 2:
            for step in range(8):
                vel = 0.55 if step % 2 == 0 else 0.95
                if bar == 8:
                    vel *= 0.45
                h = synth_hat(rng, 0.032 if step % 2 == 0 else 0.048)
                add_stereo(mix, h, t_bar + step * (beat * 0.5), vel * 0.6, vel * 0.82)

        # Keynote synth pluck arpeggio
        if bar >= 1:
            for step in range(8):
                note = arp[(bar * 3 + step) % len(arp)] * (1.0 if step % 4 != 3 else 0.5)
                pl = synth_pluck(note, beat * 0.55, bright=1800.0 if bar >= 4 else 1100.0)
                pan_l = 0.65 if step % 2 == 0 else 0.40
                pan_r = 0.40 if step % 2 == 0 else 0.65
                add_stereo(mix, pl, t_bar + step * (beat * 0.5), pan_l * 0.55, pan_r * 0.55)

    # Beat 48 (24.0s) closing bass hit decaying cleanly to 27.0s
    add_stereo(mix, synth_final_hit(rng, 3.0), 24.0, 0.92, 0.92)
    write_wav(out_raw, mix)


def build_demo_bed(out_raw: Path) -> None:
    rng = np.random.default_rng(19)
    bpm = 112.0
    beat = 60.0 / bpm
    total_s = 28.0
    mix = np.zeros((int(total_s * SR), 2), dtype=np.float64)

    chords = [
        [146.83, 220.00, 293.66, 329.63],
        [164.81, 246.94, 329.63, 392.00],
        [130.81, 196.00, 246.94, 293.66],
        [146.83, 185.00, 220.00, 293.66],
    ]
    n_bars = int(total_s / (4 * beat)) + 1
    for bar in range(n_bars):
        t_bar = bar * 4 * beat
        ch = chords[bar % len(chords)]
        add_stereo(mix, synth_pad_chord(ch, 4 * beat + 0.15, cutoff=860.0), t_bar, 0.44, 0.44)
        for b in range(4):
            t_b = t_bar + b * beat
            if t_b >= total_s - 1.2:
                break
            if b in (0, 2):
                add_stereo(mix, synth_kick(rng, 0.48), t_b, 0.55, 0.55)
            add_stereo(mix, synth_pluck(ch[b % len(ch)] * 2.0, beat * 0.72, bright=1350.0), t_b + beat * 0.5, 0.25, 0.34)
            add_stereo(mix, synth_hat(rng, 0.025), t_b + beat * 0.5, 0.22, 0.28)

    # Gentle fade-out on last 2s
    fade_n = int(2.0 * SR)
    ramp = np.linspace(1.0, 0.0, fade_n)[:, None]
    mix[-fade_n:] *= ramp
    write_wav(out_raw, mix)


def master_loudnorm(src: Path, dst: Path, lufs: float, tp: float) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    probe = subprocess.run(
        [
            "ffmpeg", "-hide_banner", "-nostats", "-i", str(src),
            "-af", f"loudnorm=I={lufs}:TP={tp}:LRA=7:print_format=json",
            "-f", "null", "-",
        ],
        capture_output=True, text=True, check=True,
    )
    m = re.search(r"\{[^{}]*\"input_i\"[^{}]*\}", probe.stderr, re.S)
    if not m:
        raise RuntimeError(f"loudnorm JSON not found for {src}")
    stats = json.loads(m.group(0))
    af = (
        f"loudnorm=I={lufs}:TP={tp}:LRA=7:"
        f"measured_I={stats['input_i']}:measured_TP={stats['input_tp']}:"
        f"measured_LRA={stats['input_lra']}:measured_thresh={stats['input_thresh']}:"
        f"offset={stats['target_offset']}:linear=true"
    )
    subprocess.run(
        ["ffmpeg", "-hide_banner", "-v", "error", "-y", "-i", str(src), "-af", af, "-ar", str(SR), "-c:a", "pcm_s16le", str(dst)],
        check=True,
    )
    verify = subprocess.run(
        ["ffmpeg", "-hide_banner", "-nostats", "-i", str(dst), "-af", "ebur128=peak=true", "-f", "null", "-"],
        capture_output=True, text=True, check=True,
    )
    tail = [line.strip() for line in verify.stderr.splitlines() if "I:" in line or "Peak:" in line][-2:]
    print(f"Mastered {dst.relative_to(ROOT)} -> " + " | ".join(tail))


def main() -> None:
    raw_dir = ROOT / "audio_raw"
    raw_dir.mkdir(parents=True, exist_ok=True)

    launch_raw = raw_dir / "launch_raw.wav"
    demo_raw = raw_dir / "demo_raw.wav"
    build_launch_bed(launch_raw)
    build_demo_bed(demo_raw)

    master_loudnorm(launch_raw, ROOT / "launch/assets/music.wav", lufs=-17.4, tp=-2.0)
    master_loudnorm(demo_raw, ROOT / "demo/assets/music-demo.wav", lufs=-20.0, tp=-2.0)

    rng = np.random.default_rng(42)
    sfx_map = {
        "whoosh.wav": synth_whoosh(rng),
        "click.wav": synth_click(rng),
        "shutter.wav": synth_shutter(rng),
        "hit.wav": synth_final_hit(rng, 2.2),
    }
    for name, sig in sfx_map.items():
        write_wav(ROOT / "launch/assets/sfx" / name, sig)
        write_wav(ROOT / "demo/assets/sfx" / name, sig)
    print("SFX kit written to launch/assets/sfx/ and demo/assets/sfx/.")


if __name__ == "__main__":
    main()
