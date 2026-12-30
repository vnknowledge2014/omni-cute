# Omni-Cute Programmatic Videos (HyperFrames + Apple-Motion)

Deterministic, frame-seekable HTML/CSS/GSAP video projects powering the Omni-Cute GitHub Pages showcase:

- **`video/launch/`** → `docs/assets/omni-cute-launch.mp4` (`1280×720`, `30 fps`, `27.0s`, `120 BPM`, mastered `-17.6 LUFS`) — Apple-keynote-paced hardware launch film.
- **`video/demo/`** → `docs/assets/omni-cute-demo.mp4` (`1280×720`, `30 fps`, `28.0s`, `112 BPM`, 4 chapters at `0s / 7s / 14s / 21s`) — Interactive feature walkthrough.
- **`video/synth_audio.py`** — Royalty-free CC0 NumPy + FFmpeg two-pass EBU R128 `loudnorm` soundtrack & SFX generator (inspired by `IskakovDamir/apple-motion`).

## Re-render locally

```bash
# 1. Regenerate CC0 mastered music beds + SFX
python3 video/synth_audio.py

# 2. Validate & render launch film
cd video/launch
DO_NOT_TRACK=1 HYPERFRAMES_TELEMETRY=0 npx --yes hyperframes@0.10.82 check --json
DO_NOT_TRACK=1 HYPERFRAMES_TELEMETRY=0 npx --yes hyperframes@0.10.82 render --quality delivery -o out/launch-raw.mp4
ffmpeg -y -i out/launch-raw.mp4 -c:v libx264 -pix_fmt yuv420p -profile:v high -level 4.1 -crf 23 -preset slow -movflags +faststart -c:a aac -b:a 160k -ar 48000 ../../docs/assets/omni-cute-launch.mp4

# 3. Validate & render feature demo
cd ../demo
DO_NOT_TRACK=1 HYPERFRAMES_TELEMETRY=0 npx --yes hyperframes@0.10.82 check --json
DO_NOT_TRACK=1 HYPERFRAMES_TELEMETRY=0 npx --yes hyperframes@0.10.82 render --quality delivery -o out/demo-raw.mp4
ffmpeg -y -i out/demo-raw.mp4 -c:v libx264 -pix_fmt yuv420p -profile:v high -level 4.1 -crf 23 -preset slow -movflags +faststart -c:a aac -b:a 160k -ar 48000 ../../docs/assets/omni-cute-demo.mp4
```

Both compositions vendor `gsap@3.15.0` locally (`assets/gsap.min.js`) so renders are 100% offline and deterministic.
