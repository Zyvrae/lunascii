#!/usr/bin/env bash
# Renders preview PNGs (into target/previews by default): each of the six intros part-way
# through over a still image, the image itself, a clip frame and every look. Usage: scripts/previews.sh <image.luna> [clip.luna]
set -euo pipefail
bin=${BIN:-target/release/lunascii}
out=${OUT:-target/previews}
W=${W:-1920}
H=${H:-1080}
mkdir -p "$out"
still=${1:?usage: $0 <image.luna> [clip.luna]}
for i in rain:0.3 bloom:0.45 scanline:0.5 decode:0.5 dissolve:0.5 cascade:0.45; do
  "$bin" preview "$still" --intro "${i%%:*}" --at "${i##*:}" --width "$W" --height "$H" -o "$out/intro-${i%%:*}.png"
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
