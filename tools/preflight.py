#!/usr/bin/env python3
"""
preflight.py — inventory the execution environment and audit outbound network
reachability to *legitimate* movie sources.

Outputs: reports/preflight.json  (+ human readable stdout)

This is deliberately honest: it records what the sandbox CANNOT reach, because
that is what determines whether "obtain the movie" is possible at all.
"""
from __future__ import annotations
import json, os, platform, shutil, socket, ssl, subprocess, time, sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "reports"
OUT.mkdir(exist_ok=True)

# Storefronts / authorised distribution endpoints for a Paramount/Warner title.
LEGAL_SOURCES = {
    "Apple TV (iTunes) store":  "https://tv.apple.com/us/movie/interstellar/umc.cmc.4v1x0v1njmv1njmv1njmv1njm",
    "Amazon Prime Video":       "https://www.amazon.com/dp/B00NGV8K2Y",
    "Fandango at Home (Vudu)":  "https://athome.fandango.com/content/browse/details/Interstellar/129444",
    "Google Play / YouTube":    "https://play.google.com/store/movies/details?id=zSWdZVtXT7E",
    "Paramount+":               "https://www.paramountplus.com/movies/",
    "Movies Anywhere":          "https://moviesanywhere.com/movie/interstellar-2014",
    "iTunes Store API":         "https://itunes.apple.com/search?term=interstellar&entity=movie",
    "Blender open movies (ctrl)": "https://download.blender.org/durian/movies/",
    "Archive.org (ctrl)":       "https://archive.org",
    "PyPI (allowed)":           "https://pypi.org",
    "npm (allowed)":            "https://registry.npmjs.org",
    "GitHub (allowed)":         "https://api.github.com",
}


def sysinfo() -> dict:
    def cmd(c: str) -> str:
        try:
            return subprocess.run(c, shell=True, capture_output=True, text=True,
                                  timeout=20).stdout.strip()
        except Exception as e:
            return f"error: {e}"

    mem = {}
    for line in Path("/proc/meminfo").read_text().splitlines():
        k, v = line.split(":", 1)
        mem[k] = v.strip()
    du = shutil.disk_usage("/")
    return {
        "hostname": socket.gethostname(),
        "platform": platform.platform(),
        "kernel": platform.release(),
        "machine": platform.machine(),
        "python": platform.python_version(),
        "cpu": {
            "logical_cores": os.cpu_count(),
            "model": [l.split(":", 1)[1].strip() for l in
                      Path("/proc/cpuinfo").read_text().splitlines()
                      if l.startswith("model name")][:1],
            "flags_subset": [f for f in
                             ([l.split(":", 1)[1].split() for l in
                               Path("/proc/cpuinfo").read_text().splitlines()
                               if l.startswith("flags")] or [[]])[0]
                             if f in ("avx2", "avx512f", "avx512bw", "avx512_vnni",
                                      "fma", "sse4_2", "aes", "sha_ni")],
            "l3_cache": [l.split(":", 1)[1].strip() for l in
                         Path("/proc/cpuinfo").read_text().splitlines()
                         if l.startswith("cache size")][:1],
        },
        "ram": {"MemTotal": mem.get("MemTotal"), "MemAvailable": mem.get("MemAvailable"),
                "SwapTotal": mem.get("SwapTotal")},
        "disk_root": {"total_gb": round(du.total / 1e9, 2),
                      "used_gb": round(du.used / 1e9, 2),
                      "free_gb": round(du.free / 1e9, 2)},
        "gpu": cmd("ls /dev/dri 2>/dev/null || echo none"),
        "nvidia": cmd("nvidia-smi -L 2>/dev/null || echo none"),
    }


def egress() -> dict:
    results = {}
    ctx = ssl.create_default_context()
    for name, url in LEGAL_SOURCES.items():
        host = url.split("/")[2]
        entry = {"host": host, "url": url}
        t0 = time.time()
        # 1) DNS
        try:
            ip = socket.gethostbyname(host)
            entry["dns"] = ip
        except Exception as e:
            entry["dns"] = f"FAIL {type(e).__name__}"
            entry["tcp_443"] = "skipped"
            entry["verdict"] = "unreachable (DNS)"
            results[name] = entry
            continue
        # 2) TCP + TLS
        try:
            s = socket.create_connection((host, 443), timeout=6)
            entry["tcp_443"] = "open"
            try:
                ss = ctx.wrap_socket(s, server_hostname=host)
                entry["tls"] = ss.version()
                ss.close()
            except Exception as e:
                entry["tls"] = f"FAIL {type(e).__name__}: {e}"
        except Exception as e:
            entry["tcp_443"] = f"FAIL {type(e).__name__}: {e}"
        entry["latency_ms"] = round((time.time() - t0) * 1000, 1)
        # 3) HTTP(S) via curl if TCP worked
        if entry.get("tcp_443") == "open":
            r = subprocess.run(["curl", "-s", "-o", "/dev/null", "-m", "10",
                                "-w", "%{http_code}", url],
                               capture_output=True, text=True)
            entry["http_code"] = r.stdout.strip() or "000"
        entry["verdict"] = ("reachable" if entry.get("http_code") not in (None, "", "000")
                            else "blocked / no route")
        results[name] = entry
    return results


def tooling() -> dict:
    t = {}
    for tool in ["ffmpeg", "ffprobe", "mediainfo", "mkvinfo", "MP4Box",
                 "convert", "montage", "gs", "handbrake", "vlc", "mpv"]:
        t[tool] = shutil.which(tool)
    try:
        import imageio_ffmpeg
        t["imageio_ffmpeg"] = imageio_ffmpeg.__version__
        exe = imageio_ffmpeg.get_ffmpeg_exe()
        t["ffmpeg_binary"] = exe
        v = subprocess.run([exe, "-version"], capture_output=True, text=True).stdout.splitlines()[0]
        t["ffmpeg_version"] = v
    except Exception as e:
        t["imageio_ffmpeg"] = f"missing ({e})"
    libs = {}
    for m in ["numpy", "PIL", "scipy", "av", "cv2", "matplotlib",
              "imageio", "moviepy", "sklearn"]:
        try:
            mod = __import__(m)
            libs[m] = getattr(mod, "__version__", "present")
        except Exception:
            libs[m] = None
    t["python_libs"] = libs
    return t


if __name__ == "__main__":
    data = {
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "system": sysinfo(),
        "tooling": tooling(),
        "egress": egress(),
    }
    (OUT / "preflight.json").write_text(json.dumps(data, indent=2))
    s = data["system"]
    print("SYSTEM")
    print(f"  cpu      : {s['cpu']['logical_cores']}x {' '.join(s['cpu']['model'])}"
          f"  l3={s['cpu']['l3_cache']}")
    print(f"  simd     : {s['cpu']['flags_subset']}")
    print(f"  ram      : {s['ram']['MemTotal']} total / {s['ram']['MemAvailable']} avail"
          f" / swap {s['ram']['SwapTotal']}")
    print(f"  disk /   : {s['disk_root']['free_gb']} GB free of {s['disk_root']['total_gb']} GB")
    print(f"  gpu      : dri={s['gpu']!r} nvidia={s['nvidia']!r}")
    print("\nTOOLING")
    for k, v in data["tooling"].items():
        if k != "python_libs":
            print(f"  {k:16}: {v}")
    print("  python_libs     :", {k: v for k, v in data["tooling"]["python_libs"].items() if v})
    print("\nEGRESS (can a legal storefront be reached from this sandbox?)")
    for k, v in data["egress"].items():
        print(f"  {k:28} {v['host']:38} dns={v.get('dns','-'):16} "
              f"tcp={v.get('tcp_443','-'):28} http={v.get('http_code','-'):5} -> {v['verdict']}")
    reach = [k for k, v in data["egress"].items() if v["verdict"] == "reachable"]
    print(f"\n  reachable: {reach}")
    print(f"  written: {OUT/'preflight.json'}")
