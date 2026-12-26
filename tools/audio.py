#!/usr/bin/env python3
"""
audio.py — inspect every audio stream separately.

For each audio stream:
  * codec / sample rate / layout / bit-rate / language / title
  * EBU R128 loudness: integrated LUFS, loudness range (LRA), true peak,
    loudness histogram (as printed by the ebur128 summary)
  * silence intervals (`silencedetect`)
  * RMS / peak per channel, inter-channel correlation, DC offset
  * spectral centroid + octave-band energy distribution (numpy STFT)
  * a waveform image and a spectrogram image (ffmpeg showwavespic / showspectrumpic)

Outputs: reports/audio_<tag>.json, reports/audio_<tag>_stream<N>_{wave,spectrum}.png
"""
from __future__ import annotations
import argparse, json, re, subprocess
from pathlib import Path

import numpy as np
import av

ROOT = Path(__file__).resolve().parent.parent


def ffmpeg_exe() -> str:
    import imageio_ffmpeg
    return imageio_ffmpeg.get_ffmpeg_exe()


def ebur128(path: Path, idx: int) -> dict:
    cmd = [ffmpeg_exe(), "-hide_banner", "-nostats", "-i", str(path), "-map", f"0:a:{idx}",
           "-af", "ebur128=peak=true", "-f", "null", "-"]
    r = subprocess.run(cmd, capture_output=True, text=True)
    txt = r.stderr
    out: dict = {}
    # Summary block only
    tail = txt[txt.rfind("Summary:"):] if "Summary:" in txt else txt
    if m := re.search(r"I:\s*(-?[0-9.]+)\s*LUFS", tail):
        out["integrated_lufs"] = float(m.group(1))
    if m := re.search(r"LRA:\s*(-?[0-9.]+)\s*LU", tail):
        out["loudness_range_lu"] = float(m.group(1))
    if m := re.search(r"Peak:\s*(-?[0-9.]+)\s*dBFS", tail):
        out["true_peak_dbfs"] = float(m.group(1))
    hist = re.findall(r"^ +(-?[0-9.]+)\s+(-?[0-9.]+)%", tail, re.M)
    if hist:
        out["loudness_histogram"] = [{"lufs": float(a), "percent": float(b)} for a, b in hist]
    return out


def silencedetect(path: Path, idx: int, thresh=-40.0, mind=0.6) -> list[dict]:
    cmd = [ffmpeg_exe(), "-hide_banner", "-nostats", "-i", str(path),
           "-map", f"0:a:{idx}", "-af", f"silencedetect=n={thresh}dB:d={mind}",
           "-f", "null", "-"]
    r = subprocess.run(cmd, capture_output=True, text=True)
    starts = [float(x) for x in re.findall(r"silence_start: (-?[0-9.]+)", r.stderr)]
    ends = [float(x) for x in re.findall(r"silence_end: (-?[0-9.]+)", r.stderr)]
    return [{"start_s": st, "end_s": (ends[k] if k < len(ends) else None)}
            for k, st in enumerate(starts)]


def pcm_stats(path: Path, idx: int, max_seconds: float | None = None) -> dict:
    """Decode PCM and compute amplitude/phase/spectral figures."""
    chunks, rate, layout = [], None, None
    with av.open(str(path)) as c:
        streams = [s for s in c.streams if s.type == "audio"]
        if idx >= len(streams):
            return {}
        s = streams[idx]
        rate = s.codec_context.sample_rate
        reserve = None
        for frame in c.decode(s):
            a = frame.to_ndarray()
            chunks.append(a)
            if max_seconds and chunks and a.shape[-1] * len(chunks) / rate > max_seconds:
                break
        layout = getattr(s.codec_context.layout, "name", None)
    if not chunks:
        return {}
    x = np.concatenate(chunks, axis=-1).astype(np.float32)
    if x.ndim == 1:
        x = x[None, :]
    n = x.shape[1]
    rms = np.sqrt((x ** 2).mean(1))
    peak = np.abs(x).max(1)
    d = {
        "decoded_seconds": round(n / rate, 3),
        "sample_rate": rate,
        "layout": layout,
        "channels": int(x.shape[0]),
        "rms_dbfs_per_channel": [round(float(20 * np.log10(r + 1e-12)), 2) for r in rms],
        "peak_dbfs_per_channel": [round(float(20 * np.log10(p + 1e-12)), 2) for p in peak],
        "dc_offset": [round(float(x[i].mean()), 5) for i in range(x.shape[0])],
        "clipped_samples": int((np.abs(x) >= 0.999).sum()),
    }
    if x.shape[0] >= 2:
        a, b = x[0], x[1]
        denom = (np.std(a) * np.std(b)) or 1e-9
        d["inter_channel_correlation"] = round(float(np.corrcoef(a, b)[0, 1]), 4)
        mid = (a + b) / 2
        side = (a - b) / 2
        d["mono_compat_side_vs_mid_db"] = round(
            float(20 * np.log10((np.std(side) + 1e-9) / (np.std(mid) + 1e-9))), 2)
    # spectral profile on the mono downmix
    mono = x.mean(0)
    N = 4096
    if len(mono) > N:
        step = max(N, len(mono) // 400)
        frames = [mono[i:i + N] * np.hanning(N)
                  for i in range(0, len(mono) - N, step)]
        S = np.stack([np.abs(np.fft.rfft(f)) for f in frames], 1)
        freqs = np.fft.rfftfreq(N, 1 / rate)
        P = (S ** 2).mean(1)
        centroid = float((freqs * P).sum() / (P.sum() + 1e-12))
        d["spectral_centroid_hz"] = round(centroid, 1)
        bands = {"sub_20_60": (20, 60), "bass_60_250": (60, 250),
                 "lowmid_250_500": (250, 500), "mid_500_2k": (500, 2000),
                 "himid_2k_6k": (2000, 6000), "high_6k_20k": (6000, 20000)}
        tot = P.sum() + 1e-12
        d["band_energy_pct"] = {k: round(float(P[(freqs >= lo) & (freqs < hi)].sum() / tot * 100), 2)
                                for k, (lo, hi) in bands.items()}
        band = (freqs >= 20) & (freqs <= 20000)
        d["spectral_flatness"] = round(float(np.exp(np.log(P[band] + 1e-20).mean())
                                             / (P[band].mean() + 1e-20)), 5)
    return d


def images(path: Path, idx: int, outdir: Path, tag: str) -> list[str]:
    made = []
    outdir.mkdir(parents=True, exist_ok=True)
    for kind, vf, extra in [
        ("wave", f"showwavespic=s=1600x300:colors=#06d6a0:split_channels=0", []),
        ("spectrum", "showspectrumpic=s=1600x500:legend=1:scale=log:color=intensity", []),
    ]:
        out = outdir / f"audio_{tag}_stream{idx}_{kind}.png"
        cmd = [ffmpeg_exe(), "-hide_banner", "-loglevel", "error", "-y",
               "-i", str(path), "-filter_complex",
               f"[0:a:{idx}]{vf}[vout]", "-map", "[vout]", "-an",
               "-c:v", "png", "-pix_fmt", "rgb24", "-frames:v", "1",
               *extra, str(out)]
        subprocess.run(cmd, check=False)
        if out.exists():
            made.append(str(out))
    return made


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--tag", default="session")
    ap.add_argument("--max-seconds", type=float, default=None)
    a = ap.parse_args()
    path = Path(a.file)
    outdir = ROOT / "reports" / "audio"
    outdir.mkdir(parents=True, exist_ok=True)

    streams = []
    with av.open(str(path)) as c:
        for s in [x for x in c.streams if x.type == "audio"]:
            cc = s.codec_context
            streams.append({
                "index": s.index, "codec": cc.name,
                "profile": getattr(cc, "profile", None),
                "sample_rate": cc.sample_rate, "channels": cc.channels,
                "layout": getattr(getattr(cc, "layout", None), "name", None),
                "bit_rate": s.bit_rate,
                "language": (s.metadata or {}).get("language"),
                "title": (s.metadata or {}).get("title"),
            })

    res = {"source": str(path), "audio_streams": len(streams), "streams": []}
    print(f"== audio: {path.name} — {len(streams)} audio stream(s) ==")
    for i, s in enumerate(streams):
        entry = {
            "map": f"0:a:{i}", **s,
            "r128": ebur128(path, i),
            "silence": silencedetect(path, i),
        }
        entry["pcm"] = pcm_stats(path, i, a.max_seconds)
        entry["images"] = images(path, i, outdir, a.tag)
        res["streams"].append(entry)
        r = entry["r128"]
        print(f"\n  [#{i}] {s['codec']} {s['sample_rate']} Hz {s['channels']}ch "
              f"({s['layout']}) bit_rate={s['bit_rate']} lang={s['language']}")
        print(f"        integrated={r.get('integrated_lufs')} LUFS   "
              f"LRA={r.get('loudness_range_lu')} LU   true peak={r.get('true_peak_dbfs')} dBFS")
        if entry["pcm"]:
            p = entry["pcm"]
            print(f"        rms/ch={p['rms_dbfs_per_channel']} peak/ch={p['peak_dbfs_per_channel']}"
                  f" corr={p.get('inter_channel_correlation')} clipped={p['clipped_samples']}")
            print(f"        spectral centroid={p.get('spectral_centroid_hz')} Hz  "
                  f"bands%={p.get('band_energy_pct')}")
        print(f"        silences={len(entry['silence'])}  images={entry['images']}")

    out = ROOT / "reports" / f"audio_{a.tag}.json"
    out.write_text(json.dumps(res, indent=2))
    print(f"\n  written: {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
