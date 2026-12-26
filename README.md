# Interstellar (2014) — acquisition attempt + video-inspection toolkit

**Status: the film was NOT obtained.** No legal DRM-free copy of *Interstellar* exists to download, and
this sandbox's network is allow-listed to PyPI/npm/GitHub only, so no storefront is reachable. The full
report — with the legal landscape, measured egress evidence, and the complete technical work that *was*
done — is in **[`docs/REPORT.md`](docs/REPORT.md)**.

What this repo *does* contain is a complete, working, source-agnostic film-inspection pipeline, validated
end-to-end on a CC-BY reference film and benchmarked for feature-length use.

## Quick start

```bash
bash tools/setup_env.sh                              # install toolchain (PyPI wheels; apt is blocked)
python3 tools/preflight.py                           # hardware + legal-source egress audit
bash tools/run_all.sh <your-authorised-file> <tag>    # full pipeline on any file you legally hold
```

## Tools

| Script | Purpose |
|---|---|
| `tools/setup_env.sh` | Installs FFmpeg 9 (static, via `imageio-ffmpeg`), PyAV, NumPy/SciPy, Pillow, Matplotlib; writes `ffmpeg`/`ffprobe` shims to `~/.local/bin` |
| `tools/preflight.py` | CPU/RAM/disk/GPU inventory, tool matrix, and a DNS+TCP+TLS+HTTP reachability audit of every authorised storefront |
| `tools/probe.py` | Full metadata: container, every stream, colour/HDR side data, packet-level GOP + per-second bitrate, ground-truth decode count and throughput |
| `tools/frames.py` | Systematic frame extraction across the whole runtime + labelled, paginated contact sheets + whole-runtime timeline strip |
| `tools/scenes.py` | Shot boundaries from 3 merged detectors, transition classification (cut/dissolve/fade), per-shot lighting/colour/saturation |
| `tools/motion.py` | Camera pan/tilt/zoom/shake estimation via border-band phase correlation + scale search |
| `tools/audio.py` | Per-audio-stream EBU R128 loudness, LRA, true peak, spectra, silence, channel phase, band energy |
| `tools/bench.py` | Measures decode/extract/scan throughput on self-generated clips; projects cost for a 169-min 23.976 fps feature |
| `tools/run_all.sh` | The whole pipeline in one command |

## Outputs (validated run: `ref` = Big Buck Bunny, CC-BY 3.0)

| Output | Path |
|---|---|
| Metadata | `reports/probe_reference.json` |
| Shot analysis | `reports/scenes_ref.json` |
| Camera motion | `reports/motion_ref.json` |
| Audio | `reports/audio_ref.json`, `reports/audio/*.png` |
| Benchmarks + projections | `reports/bench.json` |
| Aggregate | `reports/summary.json` |
| Contact sheets | `reports/contact_sheets/ref/` |
| Plots | `reports/shot_timeline_ref.png`, `reports/camera_motion_ref.png` |

## Verified numbers (this VM: 2 vCPU, 3.8 GiB RAM, no GPU, 19.9 GiB free)

- Reference clip: 1440 frames, 60.095 s, 23.96 fps, AVC Constrained Baseline 640×360, AAC-LC 22.05 kHz
  stereo, 5.511 MB, sha256 `543a4ad9…1ab8`. Decoded at **2264 fps (94× realtime)**.
- 30 stills (1 per 2 s) + 10 shots (8 hard cuts, 1 dissolve) + 3 silences + R128 **−25.8 LUFS / 18.1 LU /
  −4.1 dBFS** true peak — all reproduced from the report.
- Projection for *Interstellar* (169 min, 23.976 fps = **243,117 frames**): full decode **15.1 min** at
  1080p / **74.9 min** at 2160p; but the source file itself does not fit — Blu-ray ≈30 GiB, UHD ≈85 GiB
  against **19.9 GiB free**.

## Licensing hygiene

- `media/input/big_buck_bunny_CC-BY.mp4` — CC-BY 3.0, Blender Foundation. See
  [`media/input/PROVENANCE.md`](media/input/PROVENANCE.md).
- `work/bench/synth_*.mp4` — self-generated from FFmpeg synthetic sources.
- **No** copyrighted feature film, no pirated material, and **no DRM circumvention** is included in or
  performed by this repository.
