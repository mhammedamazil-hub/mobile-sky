#!/usr/bin/env python3
"""
bench.py — measure this machine's video-processing throughput on *self-generated*
synthetic clips (no third-party content), then project the cost of a full
frame-by-frame inspection of a 169-minute 23.976 fps feature.

Stages measured per resolution (360p / 1080p / 2160p):
  A. full decode (PyAV, single thread)
  B. frame extraction to JPEG at 1 frame / 2 s (ffmpeg fps filter)
  C. scene-scan pass (96x54 RGB reformat + numpy stats)  -- what scenes.py does
  D. ffmpeg scene_score pass (select='gt(scene,0.25)')

Outputs: reports/bench.json
"""
from __future__ import annotations
import json, subprocess, time
from pathlib import Path

import numpy as np
import av

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / "work" / "bench"

PROFILES = [("360p", 640, 360, 15, 30), ("1080p", 1920, 1080, 15, 30),
            ("2160p", 3840, 2160, 8, 30)]

# Interstellar (2014) reference facts used for projection
FILM = {"title": "Interstellar (2014)", "runtime_min": 169.0, "fps": 24000 / 1001,
        "bluray_1080p_gib": 30.0, "uhd_2160p_gib": 85.0}


def ffmpeg_exe() -> str:
    import imageio_ffmpeg
    return imageio_ffmpeg.get_ffmpeg_exe()


def make_clip(name: str, w: int, h: int, secs: int, fps: int) -> Path:
    WORK.mkdir(parents=True, exist_ok=True)
    out = WORK / f"synth_{name}.mp4"
    if out.exists():
        return out
    cmd = [ffmpeg_exe(), "-hide_banner", "-loglevel", "error", "-y",
           "-f", "lavfi", "-i", f"testsrc2=size={w}x{h}:rate={fps}:duration={secs}",
           "-f", "lavfi", "-i", f"sine=frequency=440:duration={secs}:sample_rate=48000",
           "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
           "-c:a", "aac", "-b:a", "128k", "-shortest", str(out)]
    subprocess.run(cmd, check=True)
    return out


def timeit(fn):
    t0 = time.time()
    n = fn()
    return n, time.time() - t0


def decode_all(path: Path) -> int:
    n = 0
    with av.open(str(path)) as c:
        v = next(s for s in c.streams if s.type == "video")
        for _ in c.decode(v):
            n += 1
    return n


def scene_scan(path: Path) -> int:
    n = 0
    with av.open(str(path)) as c:
        v = next(s for s in c.streams if s.type == "video")
        W = 96
        H = int(round(W * v.codec_context.height / v.codec_context.width / 2) * 2)
        prev = None
        acc = []
        for fr in c.decode(v):
            a = fr.reformat(width=W, height=H, format="rgb24").to_ndarray()
            g = a.astype(np.float32) @ np.array([0.299, 0.587, 0.114], np.float32)
            acc.append(float(g.mean()) + (float(np.abs(g - prev).mean()) if prev is not None else 0))
            prev = g
            n += 1
    return n


def extract_frames(path: Path, outdir: Path, every: float) -> int:
    outdir.mkdir(parents=True, exist_ok=True)
    for f in outdir.glob("*.jpg"):
        f.unlink()
    subprocess.run([ffmpeg_exe(), "-hide_banner", "-loglevel", "error",
                    "-i", str(path), "-vf", f"fps=1/{every}", "-q:v", "2",
                    str(outdir / "b_%05d.jpg")], check=True)
    return len(list(outdir.glob("*.jpg")))


def ffmpeg_scene_pass(path: Path) -> int:
    r = subprocess.run([ffmpeg_exe(), "-hide_banner", "-nostats", "-i", str(path),
                        "-an", "-vf", "select='gt(scene,0.25)'", "-f", "null", "-"],
                       capture_output=True, text=True)
    return r.returncode


def main() -> int:
    print(f"ffmpeg: {ffmpeg_exe()}")
    results = {"machine": {"cores": __import__("os").cpu_count()},
               "profiles": {}, "film_reference": FILM}

    for name, w, h, secs, fps in PROFILES:
        p = make_clip(name, w, h, secs, fps)
        size_mb = p.stat().st_size / 1e6
        print(f"\n== {name} {w}x{h}@{fps} {secs}s  ({size_mb:.1f} MB) ==")
        r = {"resolution": [w, h], "fps": fps, "seconds": secs, "size_mb": round(size_mb, 2)}

        n, el = timeit(lambda: decode_all(p))
        r["A_full_decode"] = {"frames": n, "seconds": round(el, 2),
                              "fps": round(n / el, 1)}
        print(f"  A full decode      : {n} frames / {el:.2f}s = {n/el:8.1f} fps")

        n, el = timeit(lambda: extract_frames(p, WORK / f"fr_{name}", 2.0))
        r["B_frame_extract"] = {"images": n, "seconds": round(el, 2),
                               "fps_equiv": round(secs * fps / el, 1)}
        print(f"  B extract 1f/2s    : {n} jpegs / {el:.2f}s "
              f"= {secs*fps/el:8.1f} source-fps")

        n, el = timeit(lambda: scene_scan(p))
        r["C_scene_scan"] = {"frames": n, "seconds": round(el, 2),
                             "fps": round(n / el, 1)}
        print(f"  C scene-scan pass  : {n} frames / {el:.2f}s = {n/el:8.1f} fps")

        n_ret, el = timeit(lambda: ffmpeg_scene_pass(p))
        r["D_ffmpeg_scene"] = {"seconds": round(el, 2),
                               "fps_equiv": round(secs * fps / el, 1)}
        print(f"  D ffmpeg scene pass: {el:.2f}s = {secs*fps/el:8.1f} source-fps")

        results["profiles"][name] = r

    # ---------------- projection for the feature film ----------------
    secs = FILM["runtime_min"] * 60
    frames = int(round(secs * FILM["fps"]))
    print(f"\n== PROJECTION: {FILM['title']} ==")
    print(f"  runtime {FILM['runtime_min']:.0f} min @ {FILM['fps']:.3f} fps "
          f"= {frames:,} frames")
    proj = {"frames": frames, "runtime_s": secs, "stages_minutes": {}}
    for name, r in results["profiles"].items():
        proj["stages_minutes"][name] = {
            "full_decode": round(frames / r["A_full_decode"]["fps"] / 60, 1),
            "scene_scan": round(frames / r["C_scene_scan"]["fps"] / 60, 1),
            "frame_extract_1_per_2s": round(r["B_frame_extract"]["seconds"]
                                            * (secs / r["seconds"]) / 60, 1),
            "ffmpeg_scene_pass": round(r["D_ffmpeg_scene"]["seconds"]
                                       * (secs / r["seconds"]) / 60, 1),
        }
        print(f"  [{name}] decode {proj['stages_minutes'][name]['full_decode']:6.1f} min | "
              f"scene-scan {proj['stages_minutes'][name]['scene_scan']:6.1f} min | "
              f"extract {proj['stages_minutes'][name]['frame_extract_1_per_2s']:5.1f} min")
    results["projection"] = proj

    # storage model
    frames_2s = int(secs / 2)
    results["storage_model"] = {
        "source_uhd_gib": FILM["uhd_2160p_gib"],
        "source_bluray_gib": FILM["bluray_1080p_gib"],
        "stills_1080p_jpeg_q2_count": frames_2s,
        "stills_1080p_jpeg_q2_gib": round(frames_2s * 220_000 / 2**30, 2),
        "stills_1080p_png_gib": round(frames_2s * 2_000_000 / 2**30, 2),
        "every_frame_1080p_png_gib": round(frames * 2_000_000 / 2**30, 1),
        "every_frame_1080p_raw_rgb_gib": round(frames * 1920 * 1080 * 3 / 2**30, 1),
    }
    print("\n  storage model:", json.dumps(results["storage_model"], indent=4))

    out = ROOT / "reports" / "bench.json"
    out.write_text(json.dumps(results, indent=2))
    print(f"\nwritten {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
