#!/usr/bin/env bash
# Makes the pictures of docs/shots.rs small enough for the repository:
# 1280 pixels wide, 128 colours (64 flattens the soft shadow of a dialog). Needs ImageMagick.
#   docs/shrink.sh FROM_FOLDER docs/book/images
set -euo pipefail
from=${1:?the folder of the pictures}
to=${2:?the folder to write}
mkdir -p "$to"
for picture in "$from"/*.png; do
  magick "$picture" -resize 1280x -dither None -colors 128 -strip \
    -define png:compression-level=9 -define png:compression-filter=5 \
    "PNG8:$to/$(basename "$picture")"
done
