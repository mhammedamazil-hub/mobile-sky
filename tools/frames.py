#!/usr/bin/env python3
"""
frames.py — systematic frame extraction across the whole runtime + contact sheets.

* Samples the timeline at a fixed interval (or a fixed frame step), from the
  first frame to the last, never just a trailer region.
* Writes lossless-ish JPEG stills plus a JSON manifest of (index, timecode,
  filename, resolution).
* Composes labelled contact sheets (grid + burned-in timecode + frame number),
  which is what you eyeball for shot/set-piece coverage.
* Also emits a coarse "whole-runtime timeline strip" (one thumb every N seconds).

Usage:
  python3 tools/frames.py FILE --interval 2 --outdir frames/ref \
      --sheet 6x4 --timeline-every 30
"""
from __future__ import annotations
import argparse, json, math, subprocess, shutil, sys
from pathlib import Path
import av
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"


def ffmpeg_exe() -> str:
    import imageio_ffmpeg
    return imageio_ffmpeg.get_ffmpeg_exe()


def tc(seconds: float) -> str:
    h = int(seconds // 3600)
    m = int((seconds % 3600) // 60)
    s = seconds % 60
    return f"{h:02d}:{m:02d}:{s:06.3f}"


def probe(path: Path) -> dict:
    with av.open(str(path)) as c:
        v = next(s for s in c.streams if s.type == "video")
        dur = float(c.duration / 1e6) if c.duration else None
        return {"duration": dur, "fps": float(v.average_rate) if v.average_rate else 24.0,
                "width": v.codec_context.width, "height": v.codec_context.height}


def extract(path: Path, outdir: Path, interval: float, max_frames: int | None,
            width: int | None) -> list[dict]:
    info = probe(path)
    dur = info["duration"]
    n = int(math.floor(dur / interval))
    if max_frames and n > max_frames:
        interval = dur / max_frames
        n = max_frames
        print(f"  [cap] interval widened to {interval:.4f}s for {max_frames} frames")
    outdir.mkdir(parents=True, exist_ok=True)
    for old in outdir.glob("f_*.jpg"):
        old.unlink()

    vf = [f"fps=1/{interval}"]
    if width:
        vf.append(f"scale={width}:-2:flags=lanczos")
    cmd = [ffmpeg_exe(), "-hide_banner", "-loglevel", "error", "-stats",
           "-i", str(path), "-vf", ",".join(vf), "-q:v", "2",
           "-start_number", "0", str(outdir / "f_%06d.jpg")]
    print("  $", " ".join(cmd))
    subprocess.run(cmd, check=True)

    files = sorted(outdir.glob("f_*.jpg"))
    manifest = []
    for i, f in enumerate(files):
        t = i * interval
        manifest.append({"i": i, "t": round(t, 4), "timecode": tc(t),
                         "file": f.name,
                         "bytes": f.stat().st_size,
                         "w": info["width"], "h": info["height"]})
    print(f"  extracted {len(files)} frames at 1/{interval:.3f}s "
          f"({interval:.3f}s step) covering {tc(0)} -> {tc(dur or 0)}")
    return manifest


def _font(sz: int):
    try:
        return ImageFont.truetype(FONT, sz)
    except Exception:
        return ImageFont.load_default(size=sz)


def contact_sheet(files: list[Path], labels: list[str], out: Path,
                  cols: int, rows: int, thumb_w: int, title: str) -> None:
    boxes = [(cols, rows)]
    per = cols * rows
    pages = math.ceil(len(files) / per)
    for page in range(pages):
        chunk = files[page * per:(page + 1) * per]
        lbls = labels[page * per:(page + 1) * per]
        im0 = Image.open(chunk[0])
        aspect = im0.height / im0.width
        th = int(thumb_w * aspect)
        pad, top = 6, 46
        W = cols * thumb_w + (cols + 1) * pad
        H = rows * (th + 22) + (rows + 1) * pad + top
        sheet = Image.new("RGB", (W, H), (12, 12, 14))
        d = ImageDraw.Draw(sheet)
        f_title, f_lbl = _font(20), _font(13)
        d.text((pad + 2, 12), f"{title}  -  sheet {page + 1}/{pages}", font=f_title,
               fill=(235, 235, 235))
        for k, (f, lab) in enumerate(zip(chunk, lbls)):
            r, c = divmod(k, cols)
            x = pad + c * (thumb_w + pad)
            y = top + pad + r * (th + 22 + pad)
            im = Image.open(f).convert("RGB").resize((thumb_w, th), Image.LANCZOS)
            sheet.paste(im, (x, y))
            d.text((x + 3, y + th + 3), lab, font=f_lbl, fill=(170, 220, 255))
        out.parent.mkdir(parents=True, exist_ok=True)
        p = out.with_name(f"{out.stem}_p{page + 1}{out.suffix}")
        sheet.save(p, quality=88)
        print(f"  sheet -> {p}  ({sheet.width}x{sheet.height}, {len(chunk)} thumbs)")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--interval", type=float, default=2.0)
    ap.add_argument("--max-frames", type=int, default=None)
    ap.add_argument("--thumb-width", type=int, default=None)
    ap.add_argument("--outdir", default="frames/session")
    ap.add_argument("--sheet", default="6x4")
    ap.add_argument("--timeline-every", type=float, default=None)
    a = ap.parse_args()

    path = Path(a.file)
    outdir = ROOT / a.outdir
    cols, rows = (int(x) for x in a.sheet.lower().split("x"))
    thumb_w = a.thumb_width or max(160, 1200 // cols)

    print(f"== extracting frames from {path} ==")
    man = extract(path, outdir, a.interval, a.max_frames, a.thumb_width)

    sheets = ROOT / "reports" / "contact_sheets" / outdir.name
    files = [outdir / m["file"] for m in man]
    labels = [f"{m['timecode']}  #{m['i']}" for m in man]
    contact_sheet(files, labels, sheets / "contact_sheet.jpg", cols, rows, thumb_w,
                  title=f"{path.name} - {len(man)} frames @ {a.interval}s")

    if a.timeline_every:
        tdir = outdir / "timeline"
        tdir.mkdir(exist_ok=True)
        cmd = [ffmpeg_exe(), "-hide_banner", "-loglevel", "error", "-i", str(path),
               "-vf", f"fps=1/{a.timeline_every},scale=320:-2", "-q:v", "3",
               "-start_number", "0", str(tdir / "t_%05d.jpg")]
        subprocess.run(cmd, check=True)
        tf = sorted(tdir.glob("t_*.jpg"))
        tl = [tc(i * a.timeline_every) for i in range(len(tf))]
        contact_sheet(tf, tl, sheets / "timeline_strip.jpg", 8, 5, 200,
                      title=f"{path.name} - whole-runtime timeline (1 frame / {a.timeline_every}s)")

    (outdir / "frames_manifest.json").write_text(json.dumps(
        {"source": str(path), "interval_s": a.interval, "count": len(man),
         "frames": man}, indent=2))
    print(f"\nmanifest -> {outdir/'frames_manifest.json'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
