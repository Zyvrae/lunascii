#!/usr/bin/env bash
# Renders the preview PNGs in docs/previews: every intro stage over a still
# image and every look. Usage: scripts/previews.sh <image.luna> [clip.luna]
set -euo pipefail
bin=${BIN:-target/release/lunascii}
out=${OUT:-docs/previews}
W=${W:-1920}
H=${H:-1080}
mkdir -p "$out"
still=${1:?usage: $0 <image.luna> [clip.luna]}
for s in rain assemble full sweep hold; do
  "$bin" preview "$still" --stage "$s" --width "$W" --height "$H" -o "$out/intro-$s.png"
done
"$bin" preview "$still" --width "$W" --height "$H" -o "$out/image.png"
if [ -n "${2:-}" ]; then
  "$bin" preview "$2" --frame 45 --width "$W" --height "$H" -o "$out/clip-frame45.png"
fi
for l in matrix fire aurora plasma starfield tunnel static glitch scramble; do
  # a frame a little way in (glitch: mid-burst, static: card locked)
  case $l in glitch) f=45;; static) f=100;; *) f=60;; esac
  "$bin" preview "look:$l" --frame "$f" --width "$W" --height "$H" -o "$out/look-$l.png"
done
