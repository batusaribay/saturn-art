#!/bin/sh
# Rebuild demo.gif from the renderer's own terminal output.
#
# The program writes an asciinema cast of one full spin, and agg renders it with
# a real font, so the gif shows the glyphs a terminal shows, not colour blocks.
# Needs agg (cargo install --git https://github.com/asciinema/agg) and a release
# build (make build); nothing else.
set -eu

bin=${BIN:-target/release/saturn-art}
out=${1:-demo.gif}
[ -x "$bin" ] || { echo "no $bin; run make build" >&2; exit 1; }
command -v agg >/dev/null || { echo "agg is required" >&2; exit 1; }

cast=$(mktemp)
trap 'rm -f "$cast"' EXIT

# 160x48 cells at 10 fps, framed so the planet fills the shot.
"$bin" --view classic --zoom 1.4 --cast "$cast" --fps 10 --cols 160 --rows 48
agg -q --font-size 14 --line-height 1.15 --font-aa off --theme asciinema \
	--last-frame-duration 0.1 --fps-cap 10 "$cast" "$out"

ls -lh "$out"
