#!/bin/sh
# Rebuild demo.gif straight from the renderer, with no screen capture.
#
# Every frame is a real --snapshot render, so the colours are exact and there
# is no terminal chrome. One full spin of the globe makes the loop seamless.
# Needs ffmpeg and a release build (make build); nothing else.
set -eu

bin=${BIN:-target/release/saturn-art}
out=${1:-demo.gif}
[ -x "$bin" ] || { echo "no $bin; run make build" >&2; exit 1; }
command -v ffmpeg >/dev/null || { echo "ffmpeg is required" >&2; exit 1; }

cols=160
rows=48
fps=12
# Keep in sync with SPIN_RATE in src/main.rs.
spin=0.30

frames=$(mktemp -d)
trap 'rm -rf "$frames"' EXIT

# One rotation takes 2*pi/spin seconds; 251 frames at 12 fps covers it.
total=$(awk -v s="$spin" -v f="$fps" 'BEGIN { printf "%d", 2 * 3.141592653589793 / s * f + 0.5 }')
i=0
while [ "$i" -lt "$total" ]; do
	t=$(awk -v i="$i" -v n="$total" -v s="$spin" \
		'BEGIN { printf "%.4f", 2 * 3.141592653589793 / s * i / n }')
	"$bin" --view classic --snapshot - --cols "$cols" --rows "$rows" --time "$t" \
		> "$frames/$(printf '%04d' "$i").ppm"
	i=$((i + 1))
done

ffmpeg -y -v error -framerate "$fps" -i "$frames/%04d.ppm" \
	-vf "scale=iw*2:ih*2:flags=neighbor,split[a][b];[a]palettegen=max_colors=128:stats_mode=full[p];[b][p]paletteuse=dither=none" \
	-loop 0 "$out"

ls -lh "$out"
