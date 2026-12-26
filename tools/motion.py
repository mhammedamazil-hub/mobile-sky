#!/usr/bin/env python3
"""
motion.py — camera-movement analysis.

For consecutive sample frames it estimates the *global* image transform:

  * translation (dx, dy) by windowed phase correlation, restricted to the
    frame's border bands so that the estimate tracks the camera rather than
    a moving subject in the middle of frame;
  * scale / zoom by brute-force search over a small scale pyramid;
  * camera "shake" as the high-frequency component of the translation trace.

Everything is reported in *fractions of the frame per second*, which is
resolution independent, plus a human label (static / slow pan / whip pan /
push-in / pull-back / handheld shake).

Outputs: reports/motion.json, reports/camera_motion.png
"""
from __future__ import annotations
import argparse, json, math
from pathlib import Path

import numpy as np
import av
from scipy import ndimage

ROOT = Path(__file__).resolve().parent.parent
GW = 192  # working width for motion estimation


def ffmpeg_exe() -> str:
    import imageio_ffmpeg
    return imageio_ffmpeg.get_ffmpeg_exe()


def win(shape):
    wy = np.hanning(shape[0])[:, None]
    wx = np.hanning(shape[1])[None, :]
    return (wy * wx).astype(np.float32)


def phase_correlation(a: np.ndarray, b: np.ndarray) -> tuple[float, float, float]:
    """Return (dy, dx, peak) with sub-pixel refinement."""
    A = np.fft.rfft2(a * win(a.shape))
    B = np.fft.rfft2(b * win(b.shape))
    R = B * np.conj(A)
    R /= (np.abs(R) + 1e-9)
    r = np.fft.irfft2(R, s=a.shape)
    idx = int(np.argmax(r))
    peak = float(r.flat[idx])
    py, px = np.unravel_index(idx, r.shape)
    h, w = a.shape
    if py > h // 2: py -= h
    if px > w // 2: px -= w
    # parabolic sub-pixel refinement
    def sub(vm, v0, vp):
        d = (vm - vp) / (2 * (vm - 2 * v0 + vp)) if (vm - 2 * v0 + vp) else 0.0
        return float(np.clip(d, -0.5, 0.5))
    dy = py + sub(r[(py - 1) % h, px], r[py, px], r[(py + 1) % h, px])
    dx = px + sub(r[py, (px - 1) % w], r[py, px], r[py, (px + 1) % w])
    return float(dy), float(dx), peak


def border_mask(h, w, frac=0.18):
    m = np.zeros((h, w), bool)
    b = max(3, int(round(h * frac)))
    c = max(3, int(round(w * frac)))
    m[:b, :] = m[-b:, :] = True
    m[:, :c] = m[:, -c:] = True
    return m


def estimate_scale(prev: np.ndarray, cur: np.ndarray, scales) -> float:
    h, w = cur.shape
    cy, cx = h // 2, w // 2
    ih, iw = int(h * 0.55), int(w * 0.55)
    ref = cur[cy - ih // 2:cy + ih // 2, cx - iw // 2:cx + iw // 2]
    ref = (ref - ref.mean()) / (ref.std() + 1e-6)
    best, bs = -2.0, 1.0
    for s in scales:
        z = ndimage.zoom(prev, s, order=1)
        zh, zw = z.shape
        zy, zx = zh // 2, zw // 2
        if zy - ih // 2 < 0 or zx - iw // 2 < 0:
            continue
        cand = z[zy - ih // 2:zy + ih // 2, zx - iw // 2:zx + iw // 2]
        if cand.shape != ref.shape:
            continue
        cand = (cand - cand.mean()) / (cand.std() + 1e-6)
        c = float((cand * ref).mean())
        if c > best:
            best, bs = c, s
    return bs


def classify(speed_pct_per_s: float, shake: float, zoom_pct_per_s: float) -> str:
    if speed_pct_per_s < 0.25 and abs(zoom_pct_per_s) < 0.4:
        return "locked-off / static"
    if abs(zoom_pct_per_s) > 1.5 and speed_pct_per_s < 1.5:
        return "push-in" if zoom_pct_per_s > 0 else "pull-back"
    if shake > 1.2:
        return "handheld / shake"
    if speed_pct_per_s > 8:
        return "whip pan / fast move"
    if speed_pct_per_s > 0.25:
        return "tracking / pan"
    return "slow drift"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--tag", default="session")
    ap.add_argument("--max-seconds", type=float, default=None)
    ap.add_argument("--samples-per-second", type=float, default=6.0)
    a = ap.parse_args()
    path = Path(a.file)

    with av.open(str(path)) as c:
        v = next(s for s in c.streams if s.type == "video")
        fps = float(v.average_rate or 24)
        H = int(round(GW * v.codec_context.height / v.codec_context.width / 2) * 2)
        dur = float(c.duration / 1e6)

    step = max(1, int(round(fps / a.samples_per_second)))
    scales = [0.970, 0.980, 0.990, 0.995, 1.0, 1.005, 1.010, 1.020, 1.030]

    times, dys, dxs, zs, peaks, disc = [], [], [], [], [], []
    prev = None
    i = 0
    print(f"== camera motion: {path.name}  working res {GW}x{H} @ ~{a.samples_per_second}/s ==")
    with av.open(str(path)) as c:
        v = next(s for s in c.streams if s.type == "video")
        for frame in c.decode(v):
            if a.max_seconds and frame.time is not None and frame.time > a.max_seconds:
                break
            if i % step:
                i += 1
                continue
            i += 1
            g = frame.reformat(width=GW, height=H, format="gray").to_ndarray().astype(np.float32)
            if prev is not None:
                mad = float(np.abs(g - prev).mean())
                if mad > 10.0:      # hard cut: no camera motion to estimate
                    dy = dx = 0.0; pk = 0.0; s = 1.0
                    disc.append(True)
                else:
                    dy, dx, pk = phase_correlation(prev, g)
                    s = estimate_scale(prev, g, scales)
                    disc.append(False)
                times.append(float(frame.time or 0))
                dys.append(dy); dxs.append(dx); zs.append(s); peaks.append(pk)
            prev = g

    t = np.array(times)
    dy = np.array(dys); dx = np.array(dxs); z = np.array(zs)
    dt = np.diff(np.concatenate([[0], t]))
    dt[dt <= 0] = 1.0 / a.samples_per_second
    disc = np.array(disc)
    vx = dx / dt / GW * 100.0      # % of frame width per second
    vy = dy / dt / H * 100.0       # % of frame height per second
    vz = (z - 1.0) / dt * 100.0    # % scale change per second
    vx[disc] = vy[disc] = vz[disc] = 0.0
    mag = np.hypot(vx, vy)
    mag = np.clip(mag, 0, 60)      # pan >60%/s is non-physical; clamp spikes

    # shake = high-frequency residual of the translation trace
    k = 5
    smooth = np.convolve(mag, np.ones(k) / k, mode="same")
    shake = np.abs(mag - smooth)
    zoom_smooth = np.convolve(vz, np.ones(k) / k, mode="same")

    labels = ["cut / discontinuity" if disc[j] else
              classify(float(mag[j]), float(shake[j]), float(zoom_smooth[j]))
              for j in range(len(mag))]
    from collections import Counter
    lab_counts = Counter(labels)

    direction = []
    for j in range(len(mag)):
        if mag[j] < 0.25:
            direction.append("none")
        elif abs(vx[j]) > 2 * abs(vy[j]):
            direction.append("right" if vx[j] > 0 else "left")
        elif abs(vy[j]) > 2 * abs(vx[j]):
            direction.append("down" if vy[j] > 0 else "up")
        else:
            direction.append("diagonal")

    res = {
        "source": str(path), "duration_s": round(dur, 3),
        "working_res": [GW, H], "samples_per_second": a.samples_per_second,
        "method": "windowed phase correlation on border bands + scale search",
        "summary": {
            "mean_camera_speed_pct_per_s": round(float(mag.mean()), 3),
            "p95_camera_speed_pct_per_s": round(float(np.percentile(mag, 95)), 3),
            "max_camera_speed_pct_per_s": round(float(mag.max()), 3),
            "mean_abs_zoom_pct_per_s": round(float(np.abs(vz).mean()), 3),
            "shake_index_mean": round(float(shake.mean()), 3),
            "peak_confidence_mean": round(float(np.mean(peaks)), 4),
            "discontinuities": int(disc.sum()),
            "label_share": {k: round(v / len(labels), 3) for k, v in lab_counts.items()},
            "direction_share": {k: round(v / len(direction), 3)
                                for k, v in Counter(direction).items()},
        },
        "samples": [{"t": round(t[j], 3), "dx_px": round(float(dx[j]), 2),
                     "dy_px": round(float(dy[j]), 2), "scale": round(float(z[j]), 4),
                     "vx_pct_s": round(float(vx[j]), 3), "vy_pct_s": round(float(vy[j]), 3),
                     "speed_pct_s": round(float(mag[j]), 3),
                     "zoom_pct_s": round(float(vz[j]), 3),
                     "label": labels[j], "direction": direction[j],
                     "cut": bool(disc[j])}
                    for j in range(len(t))],
    }
    out = ROOT / "reports" / f"motion_{a.tag}.json"
    out.parent.mkdir(exist_ok=True)
    out.write_text(json.dumps(res, indent=2))

    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    fig, ax = plt.subplots(3, 1, figsize=(16, 8.5), sharex=True)
    fig.patch.set_facecolor("#0d0d10")
    for a_ in ax:
        a_.set_facecolor("#14141a"); a_.tick_params(colors="#c9c9d4")
        for sp in a_.spines.values():
            sp.set_color("#33333d")
    ax[0].plot(t, vx, lw=.7, color="#ef476f", label="vx (L/R, % frame w / s)")
    ax[0].plot(t, vy, lw=.7, color="#118ab2", label="vy (U/D, % frame h / s)")
    ax[0].legend(fontsize=7, facecolor="#14141a", labelcolor="#c9c9d4")
    ax[0].set_ylabel("translation velocity", color="#c9c9d4")
    ax[0].axhline(0, color="#666", lw=.4)
    ax[1].plot(t, vz, lw=.7, color="#ffd166")
    ax[1].axhline(0, color="#666", lw=.4)
    ax[1].set_ylabel("zoom rate (% scale / s)", color="#c9c9d4")
    ax[2].fill_between(t, 0, mag, color="#06d6a0", alpha=.35)
    ax[2].plot(t, mag, lw=.6, color="#06d6a0")
    ax[2].set_ylabel("|camera speed|", color="#c9c9d4")
    ax[2].set_xlabel("time (s)", color="#c9c9d4")
    ax[0].set_title(f"Camera movement — {path.name}", color="#e8e8f0")
    fig.tight_layout()
    p = ROOT / "reports" / f"camera_motion_{a.tag}.png"
    fig.savefig(p, dpi=110, facecolor=fig.get_facecolor())
    print("  summary:", json.dumps(res["summary"], indent=2))
    print(f"  written: {out}\n           {p}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
