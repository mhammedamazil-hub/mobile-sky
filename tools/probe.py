#!/usr/bin/env python3
"""
probe.py — full metadata inspection of a video container.

Goes deeper than `ffprobe -show_streams`:
  * container + per-stream metadata (codec/profile/level/pix_fmt/colour/HDR)
  * packet-level structure: GOP lengths, I/P/B counts, per-second bitrate
  * ground-truth frame count by demuxing the whole file
  * measured decode throughput (frames/s) on this machine
  * chapter list, track dispositions, attached pictures, side data (HDR SEI)

Usage:  python3 tools/probe.py FILE [--out reports/probe.json] [--full-decode]
"""
from __future__ import annotations
import argparse, json, statistics, sys, time
from collections import Counter, defaultdict
from fractions import Fraction
from pathlib import Path

import av

ROOT = Path(__file__).resolve().parent.parent


def frac(x):
    try:
        return str(Fraction(x).limit_denominator(1001))
    except Exception:
        return str(x)


def fnum(x):
    try:
        return round(float(x), 4)
    except Exception:
        return None


def g(obj, name, default=None):
    """PyAV 18 proxies unknown stream attributes to the codec context and raises
    AttributeError instead of returning None -- so every access must be guarded."""
    try:
        v = getattr(obj, name)
        return default if v is None else v
    except Exception:
        return default


def stream_info(s: av.stream) -> dict:
    cc = s.codec_context
    codec = g(cc, "codec")
    d = {
        "index": s.index,
        "type": s.type,
        "stream_id": g(s, "id"),
        "codec": codec.name if codec else None,
        "codec_long": codec.long_name if codec else None,
        "profile": g(cc, "profile"),
        "level": g(cc, "level"),
        "time_base": str(g(s, "time_base")),
        "start_time": g(s, "start_time"),
        "duration_ts": g(s, "duration"),
        "avg_rate": frac(g(s, "average_rate")) if g(s, "average_rate") else None,
        "base_rate": frac(g(s, "base_rate")) if g(s, "base_rate") else None,
        "bit_rate": g(s, "bit_rate"),
        "frames_declared": g(s, "frames"),
        "disposition": {k: v for k, v in (g(s, "disposition") or {}).items()} if isinstance(g(s, "disposition"), dict) else str(g(s, "disposition")),
        "metadata": {k: str(v) for k, v in (g(s, "metadata") or {}).items()},
    }
    if s.type == "video":
        w, h = g(cc, "width"), g(cc, "height")
        d.update({
            "width": w, "height": h,
            "coded_width": g(cc, "coded_width"), "coded_height": g(cc, "coded_height"),
            "pix_fmt": g(cc, "pix_fmt"),
            "sample_aspect_ratio": str(g(cc, "sample_aspect_ratio", "")),
            "display_aspect_ratio": f"{w}:{h}" if w and h else None,
            "color_range": g(cc, "color_range"),
            "colorspace": g(cc, "colorspace"),
            "color_primaries": g(cc, "color_primaries"),
            "color_trc": g(cc, "color_trc"),
            "has_b_frames": g(cc, "has_b_frames"),
            "gop_size": g(cc, "gop_size"),
            "extradata_bytes": len(g(cc, "extradata", b"") or b""),
        })
    if s.type == "audio":
        lay = g(cc, "layout")
        d.update({
            "sample_rate": g(cc, "sample_rate"),
            "channels": g(cc, "channels"),
            "layout": getattr(lay, "name", None) if lay is not None else None,
            "format": str(g(cc, "format", "")),
        })
    return d


def _chapters(c) -> list:
    try:
        chs = c.chapters() if callable(getattr(c, "chapters", None)) else getattr(c, "chapters", [])
    except Exception:
        return []
    out = []
    for ch in chs or []:
        md = getattr(ch, "metadata", {}) or {}
        out.append({"start_s": round(float(ch.start_time or 0), 3),
                    "end_s": round(float(ch.end_time or 0), 3),
                    "title": md.get("title", "")})
    return out


def side_data_report(path: str) -> dict:
    """HDR mastering-display / content-light and Dolby Vision config, if present."""
    out = {"mastering_display": None, "content_light": None, "dovi": None}
    try:
        with av.open(path) as c:
            vs = [s for s in c.streams if s.type == "video"]
            if not vs:
                return out
            for fr in c.decode(vs[0]):
                for sd in (fr.side_data or {}).values() if hasattr(fr.side_data, "values") else []:
                    name = getattr(sd, "type", "")
                    data = getattr(sd, "to_bytes", lambda: b"")()
                    if "MASTERING" in str(name).upper():
                        out["mastering_display"] = data.hex()
                    if "CONTENT_LIGHT" in str(name).upper():
                        out["content_light"] = data.hex()
                    if "DOVI" in str(name).upper():
                        out["dovi"] = data.hex()
                break
    except Exception as e:
        out["error"] = str(e)
    return out


def packet_analysis(path: str) -> dict:
    """GOP structure + per-second bitrate from the demuxer layer (no decoding)."""
    with av.open(path) as c:
        vs = [s for s in c.streams if s.type == "video"]
        if not vs:
            return {}
        v = vs[0]
        tb = v.time_base
        key_pts, types = [], Counter()
        per_sec_bytes = defaultdict(int)
        n = 0
        t0 = time.time()
        for pkt in c.demux(v):
            if pkt.size == 0:
                continue
            n += 1
            if pkt.is_keyframe:
                types["keyframe"] += 1
                if pkt.pts is not None:
                    key_pts.append(float(pkt.pts * tb))
            elif pkt.is_discard:
                types["discarded"] += 1
            else:
                types["delta"] += 1
            if pkt.pts is not None:
                per_sec_bytes[int(float(pkt.pts * tb))] += pkt.size
        elapsed = time.time() - t0
    gops = [round(b - a, 3) for a, b in zip(key_pts, key_pts[1:])]
    return {
        "packets": n,
        "keyframes": len(key_pts),
        "packet_types": dict(types),
        "gop_seconds": {
            "count": len(gops),
            "min": min(gops) if gops else None,
            "median": statistics.median(gops) if gops else None,
            "mean": round(statistics.fmean(gops), 3) if gops else None,
            "max": max(gops) if gops else None,
            "stdev": round(statistics.pstdev(gops), 3) if len(gops) > 1 else None,
        },
        "per_second_bitrate_kbps": {s: round(b * 8 / 1000, 1)
                                    for s, b in sorted(per_sec_bytes.items())},
        "demux_rate_pkts_per_s": round(n / elapsed, 1) if elapsed else None,
    }


def decode_ground_truth(path: str) -> dict:
    """Decode every frame: true frame count + throughput on this CPU."""
    with av.open(path) as c:
        vs = [s for s in c.streams if s.type == "video"]
        if not vs:
            return {}
        v = vs[0]
        rate = float(v.average_rate) if v.average_rate else None
        t0 = time.time()
        n = 0
        first_pts = last_pts = None
        for fr in c.decode(v):
            if first_pts is None and fr.pts is not None:
                first_pts = float(fr.pts * v.time_base)
            if fr.pts is not None:
                last_pts = float(fr.pts * v.time_base)
            n += 1
        el = time.time() - t0
    fps = n / el if el else None
    return {
        "decoded_frames": n,
        "decode_seconds": round(el, 2),
        "decode_fps": round(fps, 1) if fps else None,
        "realtime_factor": round(fps / rate, 2) if fps and rate else None,
        "first_pts_s": round(first_pts, 4) if first_pts is not None else None,
        "last_pts_s": round(last_pts, 4) if last_pts is not None else None,
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--out")
    ap.add_argument("--full-decode", action="store_true", default=True)
    ap.add_argument("--no-full-decode", dest="full_decode", action="store_false")
    a = ap.parse_args()

    p = Path(a.file)
    if not p.exists():
        sys.exit(f"not found: {p}")
    size = p.stat().st_size

    info: dict = {"file": {"path": str(p), "size_bytes": size,
                           "size_mb": round(size / 1e6, 3),
                           "size_gib": round(size / 2**30, 4)}}
    import hashlib
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    info["file"]["sha256"] = h.hexdigest()
    info["file"]["md5"] = hashlib.md5(p.read_bytes()).hexdigest()

    with av.open(str(p)) as c:
        info["container"] = {
            "format_names": c.format.name,
            "format_long": c.format.long_name,
            "duration_s": round(float(c.duration / 1e6), 3) if c.duration else None,
            "bit_rate": c.bit_rate,
            "start_time": c.start_time,
            "nb_streams": len(c.streams),
            "metadata": {k: str(v) for k, v in (c.metadata or {}).items()},
            "chapters": _chapters(c),
        }
        info["streams"] = [stream_info(s) for s in c.streams]

    info["packets"] = packet_analysis(str(p))
    if a.full_decode:
        info["decode"] = decode_ground_truth(str(p))
    info["hdr_side_data"] = side_data_report(str(p))

    out = Path(a.out) if a.out else ROOT / "reports" / "probe.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(info, indent=2))

    # ---------- human readable ----------
    ct = info["container"]
    print(f"\n=== CONTAINER ===\n  {ct['format_names']}")
    print(f"  duration      : {ct['duration_s']} s")
    print(f"  bitrate       : {ct['bit_rate']} b/s")
    print(f"  size          : {info['file']['size_mb']} MB ({info['file']['size_gib']} GiB)")
    print(f"  sha256        : {info['file']['sha256']}")
    if ct["metadata"]:
        print(f"  metadata      : {json.dumps(ct['metadata'])}")
    if ct["chapters"]:
        print(f"  chapters      : {len(ct['chapters'])}")
    print("\n=== STREAMS ===")
    for s in info["streams"]:
        print(f"  #{s['index']} {str(s['type']):5} {str(s['codec']):12} "
              f"profile={s['profile']} level={s['level']} bit_rate={s['bit_rate']}")
        if s["type"] == "video":
            print(f"       {s['width']}x{s['height']}  {s['pix_fmt']}  SAR={s['sample_aspect_ratio']}"
                  f"  {s['avg_rate']} fps  colour={s['colorspace']}/{s['color_primaries']}/{s['color_trc']}"
                  f" range={s['color_range']}  bframes={s['has_b_frames']}  extradata={s['extradata_bytes']}B")
        if s["type"] == "audio":
            print(f"       {s['sample_rate']} Hz  {s['channels']} ch ({s['layout']})  fmt={s['format']}")
    pk = info["packets"]
    print("\n=== PACKET STRUCTURE ===")
    print(f"  packets={pk.get('packets')} keyframes={pk.get('keyframes')} "
          f"types={pk.get('packet_types')}")
    print(f"  GOP seconds: {pk.get('gop_seconds')}")
    if info.get("decode"):
        d = info["decode"]
        print("\n=== FULL DECODE (ground truth) ===")
        print(f"  frames={d['decoded_frames']} in {d['decode_seconds']}s "
              f"-> {d['decode_fps']} fps ({d['realtime_factor']}x realtime on this CPU)")
        print(f"  first_pts={d['first_pts_s']}s last_pts={d['last_pts_s']}s")
    print(f"\n  HDR side data : {info['hdr_side_data']}")
    print(f"\nwritten {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
