#!/usr/bin/env bash
# Reproducible setup for the video-inspection toolchain used in this repo.
# Tested on: Debian/Ubuntu (uid 1001, sudo group), Python 3.11, no apt egress.
#
# NOTE: apt is NOT reachable from this sandbox (archive.ubuntu.com -> no route),
# so system-level ffmpeg cannot be installed. Instead we use the statically
# linked FFmpeg 9.x binary shipped inside the `imageio-ffmpeg` PyPI wheel, which
# is a full-featured build (libx264/x265, dav1d, svt-av1, libvmaf, zimg,
# vulkan/vaapi/qsv/cuda, signalstats/ebur128/scdet/blackdetect/tile/...).
set -euo pipefail

PY=${PY:-python3}
PIPFLAGS="--break-system-packages --no-input --quiet"

echo "== installing Python media stack =="
$PY -m pip install $PIPFLAGS \
  imageio-ffmpeg numpy pillow scipy av matplotlib

echo
echo "== versions =="
$PY - <<'EOF'
import imageio_ffmpeg, numpy, PIL, scipy, av, matplotlib
exe = imageio_ffmpeg.get_ffmpeg_exe()
print(f"ffmpeg binary : {exe}")
print(f"numpy         : {numpy.__version__}")
print(f"pillow        : {PIL.__version__}")
print(f"scipy         : {scipy.__version__}")
print(f"PyAV          : {av.__version__}  (FFmpeg {av.ffmpeg_version_info})")
print(f"matplotlib    : {matplotlib.__version__}")
EOF

echo
echo "== exposing ffmpeg/ffprobe shims on PATH =="
BIN="$HOME/.local/bin"
mkdir -p "$BIN"
FFEXE=$($PY -c "import imageio_ffmpeg;print(imageio_ffmpeg.get_ffmpeg_exe())")
ln -sf "$FFEXE" "$BIN/ffmpeg"
# imageio-ffmpeg ships ffmpeg only; ffprobe shim = tiny python wrapper
cat > "$BIN/ffprobe" <<'EOS'
#!/usr/bin/env python3
"""Minimal ffprobe shim backed by PyAV (imageio-ffmpeg does not ship ffprobe)."""
import json, sys
import av
def probe(path):
    with av.open(path) as c:
        out = {"format": dict(c.format.name=c.format.name,
                              duration=str(c.duration),
                              bit_rate=str(c.bit_rate),
                              size=str(c.size),
                              metadata=dict(c.metadata)),
               "streams": []}
        for s in c.streams:
            out["streams"].append(dict(
                index=s.index, type=s.type, codec=s.codec_context.name,
                time_base=str(s.time_base),
                duration=str(s.duration), frames=str(s.frames),
                bit_rate=str(s.bit_rate), metadata=dict(s.metadata),
                **({"width": s.codec_context.width, "height": s.codec_context.height,
                    "fps": str(s.average_rate), "pix_fmt": s.codec_context.pix_fmt}
                   if s.type == "video" else {}),
                **({"sample_rate": s.codec_context.sample_rate,
                    "channels": s.codec_context.channels,
                    "layout": s.codec_context.layout.name}
                   if s.type == "audio" else {})))
        return out
if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("-")]
    if not args:
        sys.exit("usage: ffprobe FILE")
    print(json.dumps(probe(args[-1]), indent=2))
EOS
chmod +x "$BIN/ffprobe"
ln -sf "$FFEXE" "$BIN/ffplay" 2>/dev/null || true

echo "shims in $BIN :"; ls -l "$BIN" | sed 's/^/  /'
echo
echo "Add to PATH if needed:  export PATH=\"$BIN:\$PATH\""
echo "OK"
