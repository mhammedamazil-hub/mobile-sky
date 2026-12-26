#!/usr/bin/env python3
"""
scenes.py — shot-boundary detection, transition classification and per-shot stats.

Three independent detectors, then a merge:

  1. FFmpeg `select='gt(scene,N)'` scene_score (histogram-based MAFD metric).
  2. Frame-to-frame mean-absolute-difference (MAFD) computed here on 96x54 RGB
     samples, with an adaptive threshold (median + k * MAD).
  3. FFmpeg `blackdetect` for fades to black.

For each boundary the transition type is classified as
hard cut / dissolve / fade-out / fade-in, and every shot gets lighting
(luma mean/std, key-light guess), colour (mean RGB, saturation, colour temp
proxy) and motion-energy figures.

Outputs: reports/scenes.json, reports/shot_timeline.png,
         frames/<tag>/scene_thumbs_p*.jpg
"""
from __future__ import annotations
import argparse, json, statistics, subprocess, tempfile, re, math
from pathlib import Path

import numpy as np
import av
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"

SAMPLES_W = 96


def ffmpeg_exe() -> str:
    import imageio_ffmpeg
    return imageio_ffmpeg.get_ffmpeg_exe()


def tc(s: float) -> str:
    h = int(s // 3600); m = int((s % 3600) // 60)
    return f"{h:02d}:{m:02d}:{s % 60:06.3f}"


# ---------------------------------------------------------------- ffmpeg passes
def ffmpeg_scene_scores(path: Path, thresh: float, max_s: float | None) -> list[dict]:
    cmd = [ffmpeg_exe(), "-hide_banner", "-nostats", "-i", str(path)]
    if max_s:
        cmd += ["-t", str(max_s)]
    cmd += ["-an", "-vf",
            f"select='gt(scene,{thresh})',metadata=mode=print:file=-",
            "-f", "null", "-"]
    r = subprocess.run(cmd, capture_output=True, text=True)
    out, cur = [], {}
    for line in r.stdout.splitlines():
        line = line.strip()
        if m := re.search(r"pts_time:([0-9.]+)", line):
            if cur: out.append(cur); cur = {}
            cur["t"] = float(m.group(1))
        elif m := re.search(r"scene_score=([0-9.]+)", line):
            cur["score"] = float(m.group(1))
    if cur: out.append(cur)
    return out


def ffmpeg_blackdetect(path: Path) -> list[dict]:
    cmd = [ffmpeg_exe(), "-hide_banner", "-nostats", "-i", str(path), "-an",
           "-vf", "blackdetect=d=0.15:pix_th=0.08", "-f", "null", "-"]
    r = subprocess.run(cmd, capture_output=True, text=True)
    out = []
    for line in r.stderr.splitlines():
        if "black_start" in line:
            d = dict(re.findall(r"(black_\w+):([0-9.]+)", line))
            out.append({k: float(v) for k, v in d.items()})
    return out


# ---------------------------------------------------------------- pixel pass
def scan_frames(path: Path, max_s: float | None = None) -> dict:
    """Single decode pass at 96x54 RGB; keeps only scalar stats per frame."""
    ts, luma, lstd, diff, rgb = [], [], [], [], []
    mmg = None
    n = 0
    with av.open(str(path)) as c:
        v = next(s for s in c.streams if s.type == "video")
        rate = float(v.average_rate or 24)
        h = int(round(SAMPLES_W * v.codec_context.height / v.codec_context.width / 2) * 2)
        prev = None
        for frame in c.decode(v):
            if max_s and frame.time is not None and frame.time > max_s:
                break
            f = frame.reformat(width=SAMPLES_W, height=h, format="rgb24")
            a = f.to_ndarray()  # (h, w, 3) uint8
            g = a.astype(np.float32) @ np.array([0.299, 0.587, 0.114], np.float32)
            ts.append(float(frame.time if frame.time is not None else n / rate))
            luma.append(float(g.mean()))
            lstd.append(float(g.std()))
            rgb.append(a.reshape(-1, 3).mean(0).tolist())
            diff.append(float(np.abs(g - prev).mean()) if prev is not None else 0.0)
            prev = g
            n += 1
    return {"t": ts, "luma": luma, "luma_std": lstd, "diff": diff, "rgb": rgb,
            "n_frames": n, "sample_w": SAMPLES_W, "sample_h": h}


def detect_cuts_from_diff(t: list[float], d: list[float], k: float = 5.0,
                          floor: float = 3.0, rel: float = 2.5,
                          min_shot: float = 0.7) -> tuple[list[dict], float, float]:
    """Cut detection on MAFD with a *local* adaptive threshold plus non-maximum
    suppression, so a bright-but-moving sequence (grass, snow, rain) does not
    produce a false cut on every frame and a fast strobe does not explode."""
    a = np.asarray(d, float)
    med = float(np.median(a))
    mad = float(np.median(np.abs(a - med))) or 1e-6
    thr = max(floor, med + k * mad)
    W = 15
    cand = []
    for i in range(3, len(a) - 1):  # ignore the first frames: no valid history
        lo, hi = max(0, i - W), min(len(a), i + W + 1)
        win = a[lo:hi]
        wmed = float(np.median(win))
        wmad = float(np.median(np.abs(win - wmed))) or 1e-6
        if not (a[i] >= a[i - 1] and a[i] >= a[i + 1]):
            continue
        strong = a[i] > wmed + k * wmad and a[i] > rel * max(wmed, 1e-6)
        if strong and a[i] > floor:
            cand.append(i)
    # non-maximum suppression by min_shot spacing, strongest first
    cand.sort(key=lambda i: -a[i])
    kept: list[int] = []
    for i in cand:
        if all(abs(t[i] - t[j]) >= min_shot for j in kept):
            kept.append(i)
    kept.sort()
    return ([{"t": t[i], "mafd": round(float(a[i]), 3),
              "ratio_to_local_median": round(float(a[i] / max(np.median(
                  a[max(0, i - W):i + W + 1]), 1e-6)), 2)} for i in kept],
            round(thr, 3), round(med, 3))


def classify_transition(t: list[float], luma: list[float], d: list[float],
                        c: float, cuts: list[float]) -> str:
    """hard cut vs dissolve vs fade, judged from the luma/diff neighbourhood."""
    idx = min(range(len(t)), key=lambda i: abs(t[i] - c))
    lo, hi = max(0, idx - 12), min(len(t), idx + 13)
    near_luma = luma[lo:hi]
    near_diff = d[lo:hi]
    if max(near_luma) < 12:
        return "fade-through-black"
    # dissolve: elevated MAFD across several consecutive frames, no single spike
    elevated = [x for x in near_diff if x > max(2.0, 0.35 * d[idx])]
    if len(elevated) >= 4 and d[idx] < 1.8 * (sum(near_diff) / len(near_diff)) * 3:
        return "dissolve / ramp"
    if len(elevated) >= 4:
        return "dissolve / ramp"
    return "hard cut"


def merge_boundaries(fsc: list[dict], dsc: list[dict], tol: float = 0.25) -> list[dict]:
    merged = []
    for c in dsc:
        near = [s for s in fsc if abs(s["t"] - c["t"]) <= tol]
        merged.append({"t": c["t"], "mafd": c["mafd"],
                       "scene_score": round(max((s.get("score", 0) for s in near),
                                                default=0.0), 3),
                       "detectors": ["mafd"] + (["ffmpeg-scene"] if near else [])})
    covered = [m["t"] for m in merged]
    for s in fsc:
        if not any(abs(s["t"] - t) <= tol for t in covered):
            merged.append({"t": s["t"], "mafd": None, "scene_score": s.get("score"),
                           "detectors": ["ffmpeg-scene"]})
    return sorted(merged, key=lambda x: x["t"])


def shot_stats(t, luma, lstd, rgb, dur, boundaries) -> list[dict]:
    edges = [0.0] + [b["t"] for b in boundaries] + [dur]
    shots = []
    for i in range(len(edges) - 1):
        s, e = edges[i], edges[i + 1]
        m = [j for j, x in enumerate(t) if s <= x < e]
        if not m:
            continue
        L = np.array([luma[j] for j in m]); LS = np.array([lstd[j] for j in m])
        C = np.array([rgb[j] for j in m])
        sat = float(np.mean((C.max(1) - C.min(1)) / (C.max(1) + 1e-6)))
        R, G, B = C.mean(0)
        shots.append({
            "shot": len(shots) + 1,
            "start_s": round(s, 3), "end_s": round(e, 3),
            "start_tc": tc(s), "end_tc": tc(e),
            "duration_s": round(e - s, 3),
            "frames_est": int(round((e - s) * (len(t) / dur))) if dur else None,
            "lighting": {
                "luma_mean": round(float(L.mean()), 2),
                "luma_std_across_shot": round(float(L.std()), 2),
                "contrast_within_frame": round(float(LS.mean()), 2),
                "key_exposure": ("low-key / dark" if L.mean() < 45 else
                                 "high-key / bright" if L.mean() > 165 else "normal"),
            },
            "color": {
                "mean_rgb": [round(float(x), 1) for x in C.mean(0)],
                "saturation": round(sat, 3),
                "warmth_r_minus_b": round(float(R - B), 1),
                "cast": ("warm/amber" if R - B > 12 else
                         "cool/teal" if B - R > 12 else "neutral"),
            },
            "transition_in": boundaries[i - 1]["type"] if i > 0 else "opening",
        })
    return shots


# ---------------------------------------------------------------- plots/sheets
def plot_timeline(scan: dict, boundaries: list[dict], out: Path, name: str):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    t = np.array(scan["t"])
    fig, ax = plt.subplots(3, 1, figsize=(16, 9), sharex=True,
                           gridspec_kw={"height_ratios": [2, 2, 1.2]})
    fig.patch.set_facecolor("#0d0d10")
    for a in ax:
        a.set_facecolor("#14141a")
        a.tick_params(colors="#c9c9d4")
        for sp in a.spines.values():
            sp.set_color("#33333d")
    ax[0].plot(t, scan["luma"], lw=.7, color="#ffd166")
    ax[0].fill_between(t, 0, scan["luma"], color="#ffd166", alpha=.12)
    ax[0].set_ylabel("frame luma (0-255)", color="#c9c9d4")
    ax[0].set_title(f"Luma / motion / colour over full runtime — {name}", color="#e8e8f0")
    ax[1].plot(t, scan["diff"], lw=.7, color="#06d6a0")
    ax[1].set_ylabel("MAFD (motion energy)", color="#c9c9d4")
    ax[1].set_yscale("symlog", linthresh=0.5)
    rgb = np.array(scan["rgb"])
    ax[2].plot(t, rgb[:, 0], lw=.6, color="#ef476f", label="R")
    ax[2].plot(t, rgb[:, 1], lw=.6, color="#06d6a0", label="G")
    ax[2].plot(t, rgb[:, 2], lw=.6, color="#118ab2", label="B")
    ax[2].legend(loc="upper right", fontsize=7, facecolor="#14141a", labelcolor="#c9c9d4")
    ax[2].set_ylabel("mean RGB", color="#c9c9d4")
    ax[2].set_xlabel("time (s)", color="#c9c9d4")
    for b in boundaries:
        for a in ax:
            a.axvline(b["t"], color="#ffffff", lw=.4, alpha=.35)
    fig.tight_layout()
    out.parent.mkdir(parents=True, exist_ok=True)
    fig.savefig(out, dpi=110, facecolor=fig.get_facecolor())
    print(f"  timeline plot -> {out}")


def scene_thumbs(path: Path, shots: list[dict], outdir: Path, cols: int = 8,
                 tw: int = 200):
    """One representative still per shot, taken from a single decode pass
    (nearest decoded frame to each shot midpoint). Exact, no re-seeking."""
    outdir.mkdir(parents=True, exist_ok=True)
    for old in outdir.glob("scene_thumbs_p*.jpg"):
        old.unlink()
    mids = [0.5 * (s["start_s"] + s["end_s"]) for s in shots]
    if not mids:
        return
    got: dict[int, Image.Image] = {}
    j = 0
    with av.open(str(path)) as c:
        v = next(s for s in c.streams if s.type == "video")
        for frame in c.decode(v):
            t = float(frame.time or 0)
            while j < len(mids) and t >= mids[j]:
                img = frame.reformat(format="rgb24").to_image()
                w, h = img.size
                got[j] = img.resize((tw, int(tw * h / w)), Image.LANCZOS)
                j += 1
            if j >= len(mids):
                break
    try:
        font = ImageFont.truetype(FONT, 14)
    except Exception:
        font = ImageFont.load_default(size=14)
    files = [got[i] for i in sorted(got)]
    per = cols * 4
    pages = math.ceil(len(files) / per)
    th = files[0].height
    for pg in range(pages):
        chunk = files[pg * per:(pg + 1) * per]
        rows = math.ceil(len(chunk) / cols)
        pad = 5
        sheet = Image.new("RGB", (cols * tw + (cols + 1) * pad,
                                  rows * (th + 20) + (rows + 1) * pad), (12, 12, 14))
        d = ImageDraw.Draw(sheet)
        for k, im in enumerate(chunk):
            gi = pg * per + k
            sh = shots[gi]
            r, c = divmod(k, cols)
            x, y = pad + c * (tw + pad), pad + r * (th + 20 + pad)
            sheet.paste(im, (x, y))
            d.text((x + 2, y + th + 2),
                   f"#{sh['shot']} {sh['start_tc'][:-4]} ({sh['duration_s']:.1f}s)",
                   font=font, fill=(170, 220, 255))
        out = outdir / f"scene_thumbs_p{pg + 1}.jpg"
        sheet.save(out, quality=88)
        print(f"  scene sheet -> {out}  ({len(chunk)} shots)")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--tag", default="session")
    ap.add_argument("--scene-thresh", type=float, default=0.25)
    ap.add_argument("--max-seconds", type=float, default=None)
    a = ap.parse_args()

    path = Path(a.file)
    with av.open(str(path)) as c:
        dur = float(c.duration / 1e6)
    if a.max_seconds:
        dur = min(dur, a.max_seconds)

    print(f"== scene analysis: {path} ({tc(dur)}) ==")
    print("  pass 1/3 ffmpeg scene_score ...")
    fsc = ffmpeg_scene_scores(path, a.scene_thresh, a.max_seconds)
    print(f"    {len(fsc)} candidate boundaries (score > {a.scene_thresh})")
    print("  pass 2/3 ffmpeg blackdetect ...")
    blk = ffmpeg_blackdetect(path)
    print(f"    {len(blk)} black intervals")
    print("  pass 3/3 full pixel scan (MAFD, luma, colour) ...")
    scan = scan_frames(path, a.max_seconds)
    dsc, thr, med = detect_cuts_from_diff(scan["t"], scan["diff"])
    print(f"    adaptive MAFD threshold {thr} (median {med}) -> {len(dsc)} cuts")

    boundaries = merge_boundaries(fsc, dsc)
    for b in boundaries:
        b["type"] = classify_transition(scan["t"], scan["luma"], scan["diff"],
                                        b["t"], [x["t"] for x in dsc])
    shots = shot_stats(scan["t"], scan["luma"], scan["luma_std"], scan["rgb"],
                       dur, boundaries)

    res = {
        "source": str(path), "duration_s": round(dur, 3),
        "detectors": {"ffmpeg_scene_threshold": a.scene_thresh,
                      "mafd_threshold": thr, "mafd_median": med},
        "counts": {"boundaries": len(boundaries), "shots": len(shots),
                   "ffmpeg_scene_hits": len(fsc), "mafd_hits": len(dsc),
                   "black_intervals": len(blk)},
        "black_intervals": blk,
        "boundaries": boundaries,
        "shots": shots,
        "shot_duration_stats": {
            "mean": round(statistics.fmean([s["duration_s"] for s in shots]), 3),
            "median": round(statistics.median([s["duration_s"] for s in shots]), 3),
            "min": min(s["duration_s"] for s in shots),
            "max": max(s["duration_s"] for s in shots),
        } if shots else {},
        "transition_types": {k: sum(1 for b in boundaries if b["type"] == k)
                             for k in {b["type"] for b in boundaries}},
        "per_second_mafd": [round(x, 3) for x in scan["diff"]],
        "per_second_luma": [round(x, 2) for x in scan["luma"]],
    }
    out = ROOT / "reports" / f"scenes_{a.tag}.json"
    out.write_text(json.dumps(res, indent=2))
    plot_timeline(scan, boundaries, ROOT / "reports" / f"shot_timeline_{a.tag}.png", path.name)
    scene_thumbs(path, shots, ROOT / "reports" / "contact_sheets" / a.tag / "scene_thumbs")

    print("\n  transitions:", res["transition_types"])
    print("  shot length :", res["shot_duration_stats"])
    print(f"  written     : {out}")
    for s in shots[:12]:
        print(f"    #{s['shot']:03d} {s['start_tc']} -> {s['end_tc']} "
              f"{s['duration_s']:6.2f}s  luma={s['lighting']['luma_mean']:6.1f} "
              f"sat={s['color']['saturation']:.2f} {s['color']['cast']:11} "
              f"in={s['transition_in']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
