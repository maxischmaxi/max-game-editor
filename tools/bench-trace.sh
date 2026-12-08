#!/usr/bin/env bash
# Times every system with tracy.
#
#   tools/bench-trace.sh <name>                                   the usual setups
#   tools/bench-trace.sh <name> <label> <program> <arguments...>  one setup
#
# The programs are built with the feature `trace_tracy` into target/trace, so
# the builds tools/bench.sh measures stay as they are. BUILD=0 skips building,
# KEEP=1 keeps the captures for the tracy profiler, FRAMES and SETTLE are those
# of tools/bench.sh. The stress world has to be there, tools/bench.sh writes it.
#
# Writes target/bench/<name>/trace/<label>.csv, read them with
# `tools/bench-report.py target/bench/<name> --systems`. The spans cost time,
# take frame times from tools/bench.sh and only the shares from here.
set -euo pipefail
cd "$(dirname "$0")/.."

NAME=${1:?usage: tools/bench-trace.sh <name> [<label> <program> <arguments...>]}
shift
OUT=target/bench/$NAME/trace
FRAMES=${FRAMES:-1500}
SETTLE=${SETTLE:-4}
PROJECT=${PROJECT:-$HOME/MapProjekte}
GAME=${GAME:-/code/max-incremental}
mkdir -p "$OUT"

# trace <label> <program> <arguments...>
trace() {
    local label=$1
    shift
    # ONLY=<regex> leaves out every setup whose label does not match
    [[ -z "${ONLY:-}" || "$label" =~ $ONLY ]] || return 0
    if [[ $label == editor_* ]]; then
        # the editor writes into what it opens, every setup from a fresh copy
        rm -rf "$EDITED"
        cp -rL target/bench/stress-world "$EDITED"
    fi
    local file=$OUT/${label//\//_}
    rm -f "$file.tracy"
    # waits for the program and ends with it
    timeout 600 tracy-capture -f -o "$file.tracy" >"$file.capture.log" 2>&1 &
    local capture=$!
    "$@" --bench "$OUT/runs.jsonl" --label "$label" --frames "$FRAMES" \
        --settle "$SETTLE" >"$file.log" 2>&1 || echo "FAILED $label, see $file.log"
    wait "$capture" || true
    tracy-csvexport "$file.tracy" >"$file.csv"
    tracy-csvexport -e "$file.tracy" >"$file.self.csv"
    [ "${KEEP:-0}" = 1 ] || rm -f "$file.tracy"
    echo "wrote $file.csv"
}

# WORKSPACE=<n> opens the windows of the runs on that Hyprland workspace, without focus
if [ -n "${WORKSPACE:-}" ] && command -v hyprctl >/dev/null; then
    hyprctl eval "hl.window_rule({ match = { class = \"^(mge-bench)$\" }, workspace = \"$WORKSPACE silent\", no_initial_focus = true })" >/dev/null || true
fi

if [ $# -gt 0 ]; then
    trace "$@"
    exit
fi

if [ "${BUILD:-1}" = 1 ]; then
    cargo build --release --target-dir target/trace -p mge_runtime --example bench \
        --features bench,avian3d,trace_tracy
    cargo build --release --target-dir target/trace -p mge_editor --features trace_tracy
    (cd "$GAME" && cargo build --release --target-dir target/trace --no-default-features \
        --features bench,trace_tracy)
fi

EXAMPLE=target/trace/release/examples/bench
EDITOR=target/trace/release/mge_editor
PLAY=$GAME/target/trace/release/max-incremental
WORLD=$(ls "$PROJECT"/*.world.ron | head -n 1)
STRESS=target/bench/stress-world/stress.world.ron
EDITED=target/bench/editor-world
BIG=(--size 3840x2160 --hour 12)
VIEW=(--focus 0,4,0 --distance 30)
HIGH=(--focus 0,60,0 --distance 30 --pitch -25)

trace map_day "$EXAMPLE" "$WORLD" map_1 "${BIG[@]}" "${VIEW[@]}"
trace open_m_fly "$EXAMPLE" "$STRESS" open_m "${BIG[@]}" "${HIGH[@]}" --fly 400
trace open_l_fly "$EXAMPLE" "$STRESS" open_l "${BIG[@]}" "${HIGH[@]}" --fly 600
trace trees_l "$EXAMPLE" "$STRESS" trees_l "${BIG[@]}" "${VIEW[@]}" --fly 150
trace crowd_l "$EXAMPLE" "$STRESS" crowd_l "${BIG[@]}" "${VIEW[@]}"
trace particles_l "$EXAMPLE" "$STRESS" particles_l "${BIG[@]}" "${VIEW[@]}"
SETTLE=1.5 trace physics_l "$EXAMPLE" "$STRESS" physics_l "${BIG[@]}" "${VIEW[@]}"
trace game_walk env MGE_PROJECT="$PROJECT" "$PLAY" "${BIG[@]}" --toggles walk
for act in idle selected drag brush timeline save; do
    trace editor_$act "$EDITOR" "$EDITED" map_1 "${BIG[@]}" "${VIEW[@]}" --toggles act=$act
done
for act in idle selected drag; do
    trace editor_trees_l_$act "$EDITOR" "$EDITED" trees_l "${BIG[@]}" "${VIEW[@]}" --toggles act=$act
done
trace editor_crowd_l_idle "$EDITOR" "$EDITED" crowd_l "${BIG[@]}" "${VIEW[@]}" --toggles act=idle
trace editor_open_m_brush "$EDITOR" "$EDITED" open_m "${BIG[@]}" "${HIGH[@]}" --toggles act=brush

echo "done, see: tools/bench-report.py target/bench/$NAME --systems"
