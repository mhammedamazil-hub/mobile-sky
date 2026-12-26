#!/usr/bin/env bash
# run_all.sh — the full inspection pipeline, start to finish.
#
#   bash tools/run_all.sh <video-file> <tag>
#
# Produces, for ANY authorised video file you supply:
#   reports/probe_<tag>.json        container/stream/packet/decode metadata
#   reports/scenes_<tag>.json       shot boundaries, transitions, per-shot stats
#   reports/motion_<tag>.json       camera movement
#   reports/audio_<tag>.json        per-audio-stream loudness/spectral analysis
#   reports/shot_timeline_<tag>.png
#   reports/camera_motion_<tag>.png
#   frames/<tag>/                   extracted stills + contact sheets
#
# Nothing here downloads content. It only reads a file you already have.
set -euo pipefail
FILE="${1:?usage: run_all.sh <video-file> <tag>}"
TAG="${2:-$(basename "${FILE%.*}")}"
PY=${PY:-python3}
cd "$(dirname "$0")/.."

echo "############ 1/5  probe ############"
$PY tools/probe.py "$FILE" --out "reports/probe_${TAG}.json"

echo "############ 2/5  frame extraction + contact sheets ############"
$PY tools/frames.py "$FILE" --interval 2 --outdir "frames/${TAG}" \
    --sheet 6x4 --timeline-every 30

echo "############ 3/5  shot / scene analysis ############"
$PY tools/scenes.py "$FILE" --tag "$TAG"

echo "############ 4/5  camera movement ############"
$PY tools/motion.py "$FILE" --tag "$TAG"

echo "############ 5/5  audio streams ############"
$PY tools/audio.py "$FILE" --tag "$TAG"

echo
echo "done. outputs in reports/ and frames/${TAG}/"
