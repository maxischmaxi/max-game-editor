#!/usr/bin/env bash
# Measures frame times of the runtime, the game and the editor.
#
#   tools/bench.sh <name> [suite...]
#
# Suites: map stress weak game editor (all of them when none is named).
# Results land in target/bench/<name>/<suite>.jsonl, one line per run, read them
# with tools/bench-report.py. Every run opens a window for a few seconds.
# tools/bench-baseline.jsonl holds the medians later runs are compared with:
# `tools/bench-report.py target/bench/<name> --baseline`.
#
# RUNS, FRAMES and SETTLE change how often and how long a setup is measured,
# EDITOR_FRAMES how long one of the editor, PROJECT and GAME where the project
# and the game are, BUILD=0 skips building.
set -euo pipefail
cd "$(dirname "$0")/.."

NAME=${1:?usage: tools/bench.sh <name> [suite...]}
shift
SUITES=("$@")
[ ${#SUITES[@]} -eq 0 ] && SUITES=(map stress weak game editor)

RUNS=${RUNS:-3}
FRAMES=${FRAMES:-2000}
SETTLE=${SETTLE:-4}
# a frame of the editor takes longer, fewer of them fill the same time
EDITOR_FRAMES=${EDITOR_FRAMES:-1000}
PROJECT=${PROJECT:-$HOME/MapProjekte}
GAME=${GAME:-/code/max-incremental}
WORLD=$(ls "$PROJECT"/*.world.ron | head -n 1)
OUT=target/bench/$NAME
STRESS=target/bench/stress-world
# the editor writes into what it opens, it gets a copy without links
EDITED=target/bench/editor-world
BIG=3840x2160
SMALL=1920x1080
mkdir -p "$OUT/logs" "$OUT/shots"

EXAMPLE=target/release/examples/bench
EDITOR=target/release/mge_editor
PLAY=$GAME/target/release/max-incremental

wanted() {
    local suite
    for suite in "${SUITES[@]}"; do [ "$suite" = "$1" ] && return 0; done
    return 1
}

# WORKSPACE=<n> opens the windows of the runs on that Hyprland workspace, without focus
if [ -n "${WORKSPACE:-}" ] && command -v hyprctl >/dev/null; then
    hyprctl eval "hl.window_rule({ match = { class = \"^(mge-bench)$\" }, workspace = \"$WORKSPACE silent\", no_initial_focus = true })" >/dev/null || true
fi

if [ "${BUILD:-1}" = 1 ]; then
    cargo build --release -p mge_runtime --example bench --example write_stress_world \
        --features bench,avian3d
    wanted editor && cargo build --release -p mge_editor
    wanted game && (cd "$GAME" && cargo build --release --no-default-features --features bench)
fi
if wanted stress || wanted weak || wanted editor; then
    # written again when the generator is newer than what it wrote
    if ! [ "$STRESS/stress.world.ron" -nt target/release/examples/write_stress_world ]; then
        rm -rf "$STRESS"
        target/release/examples/write_stress_world "$WORLD" "$STRESS"
    fi
fi

# metres flown over the open land of a size, inside its edge
declare -A FLIGHT=([s]=200 [m]=400 [l]=600)

# ONLY=<regex> leaves out every setup whose label does not match
chosen() {
    [[ -z "${ONLY:-}" || "$1" =~ $ONLY ]]
}

# highest graphics memory of a process while it runs
watch_memory() {
    local pid=$1 file=$2 peak=0 now
    while kill -0 "$pid" 2>/dev/null; do
        now=$(nvidia-smi pmon -c 1 -s m 2>/dev/null | awk -v pid="$pid" '$2 == pid { print $4 }' | head -n 1)
        [[ "$now" =~ ^[0-9]+$ ]] && [ "$now" -gt "$peak" ] && peak=$now
        sleep 0.5
    done
    echo "$peak" >"$file"
}

# run <suite> <label> <prefix words...> -- <program> <arguments...>
# The words before `--` go in front of the program, e.g. `taskset -c 0-3`.
run() {
    local suite=$1 label=$2
    chosen "$label" || return 0
    shift 2
    local prefix=()
    while [ "$1" != "--" ]; do
        prefix+=("$1")
        shift
    done
    shift
    local file=$OUT/$suite.jsonl log=$OUT/logs/${label//\//_}.log index
    for index in $(seq "$RUNS"); do
        local before=0
        [ -f "$file" ] && before=$(wc -l <"$file")
        local shot=()
        [ "$index" = 1 ] && shot=(--screenshot "$OUT/shots/${label//\//_}.png")
        "${prefix[@]}" "$@" --bench "$file" --label "$label" --frames "$FRAMES" \
            --settle "$SETTLE" "${shot[@]}" >"$log" 2>&1 &
        local pid=$!
        watch_memory "$pid" "$OUT/vram" &
        local watcher=$!
        local failed=0
        wait "$pid" || failed=$?
        wait "$watcher" || true
        local after=0
        [ -f "$file" ] && after=$(wc -l <"$file")
        if [ "$failed" != 0 ] || [ "$after" = "$before" ]; then
            echo "FAILED $label (exit $failed), see $log"
            echo "{\"label\":\"$label\",\"failed\":$failed}" >>"$OUT/failed.jsonl"
            continue
        fi
        echo "{\"label\":\"$label\",\"run\":$index,\"vram_mb\":$(cat "$OUT/vram")}" >>"$OUT/$suite.vram.jsonl"
        tail -n 1 "$file" | python3 -c '
import json, sys
run = json.loads(sys.stdin.read())
print("%-34s %7.1f fps  p50 %6.2f  p99 %6.2f  max %7.2f  main %5.2f  load %5d ms" % (
    run["label"], run["fps"], run["p50"], run["p99"], run["max"], run["main_p50"], run["load_ms"]))'
    done
}

example() { # <suite> <label> <map> <size> <arguments...>
    local suite=$1 label=$2 map=$3 size=$4 world=$WORLD
    shift 4
    [ "$map" = map_1 ] || world=$STRESS/stress.world.ron
    run "$suite" "$label" -- "$EXAMPLE" "$world" "$map" --size "$size" "$@"
}

VIEW=(--focus 0,4,0 --distance 30)
HIGH=(--focus 0,60,0 --distance 30 --pitch -25)
DAY=(--hour 12)

if wanted map; then
    example map map/day map_1 $BIG "${VIEW[@]}" "${DAY[@]}"
    example map map/night map_1 $BIG "${VIEW[@]}" --hour 0
    example map map/day_fly map_1 $BIG "${VIEW[@]}" "${DAY[@]}" --fly 200
    for preset in low medium ultra; do
        example map map/day_$preset map_1 $BIG "${VIEW[@]}" "${DAY[@]}" --toggles preset=$preset
    done
    # what a single part costs
    for toggle in clock_paused no_sky no_shadows no_bloom no_hdr no_fog no_lod aa=off aa=fxaa \
        msaa_2 indirect occlusion no_sky_light no_auto_exposure no_volumetric_fog no_render_diag; do
        example map map/day+$toggle map_1 $BIG "${VIEW[@]}" "${DAY[@]}" --toggles $toggle
    done
    example map map/night+no_sky map_1 $BIG "${VIEW[@]}" --hour 0 --toggles no_sky
fi

if wanted stress; then
    for size in s m l; do
        example stress open_$size open_$size $BIG "${HIGH[@]}" "${DAY[@]}"
        example stress open_$size/fly open_$size $BIG "${HIGH[@]}" "${DAY[@]}" --fly ${FLIGHT[$size]}
        example stress trees_$size trees_$size $BIG "${VIEW[@]}" "${DAY[@]}" --fly 150
        example stress crowd_$size crowd_$size $BIG "${VIEW[@]}" "${DAY[@]}"
        example stress particles_$size particles_$size $BIG "${VIEW[@]}" "${DAY[@]}"
        SETTLE=1.5 example stress physics_$size physics_$size $BIG "${VIEW[@]}" "${DAY[@]}"
    done
    example stress open_m/night open_m $BIG "${HIGH[@]}" --hour 0 --fly ${FLIGHT[m]}
    for toggle in indirect occlusion no_lod no_shadows no_sky aa=off; do
        example stress open_m/fly+$toggle open_m $BIG "${HIGH[@]}" "${DAY[@]}" --fly ${FLIGHT[m]} --toggles $toggle
    done
fi

# a weaker machine: half of the cores, full hd, the two lower presets
weak() { # <label> <map> <arguments...>
    local label=$1 map=$2 world=$WORLD preset
    shift 2
    [ "$map" = map_1 ] || world=$STRESS/stress.world.ron
    for preset in low medium; do
        run weak "weak/$label/$preset" taskset -c 0-3 -- "$EXAMPLE" "$world" "$map" \
            --size $SMALL --toggles preset=$preset "$@"
    done
}

if wanted weak; then
    weak map map_1 "${VIEW[@]}" "${DAY[@]}"
    weak open_m open_m "${HIGH[@]}" "${DAY[@]}" --fly ${FLIGHT[m]}
    weak trees_m trees_m "${VIEW[@]}" "${DAY[@]}" --fly 150
    weak crowd_m crowd_m "${VIEW[@]}" "${DAY[@]}"
    weak particles_m particles_m "${VIEW[@]}" "${DAY[@]}"
    SETTLE=1.5 weak physics_m physics_m "${VIEW[@]}" "${DAY[@]}"
fi

play() { # <label> <size> <prefix words...> -- <arguments...>
    local label=$1 size=$2
    shift 2
    local prefix=()
    while [ "$1" != "--" ]; do
        prefix+=("$1")
        shift
    done
    shift
    run game "$label" env MGE_PROJECT="$PROJECT" "${prefix[@]}" -- "$PLAY" --size "$size" "$@"
}

if wanted game; then
    play game/stand $BIG -- "${DAY[@]}"
    play game/walk $BIG -- "${DAY[@]}" --toggles walk
    play game/night $BIG -- --hour 0
    play game/walk_ultra $BIG -- "${DAY[@]}" --toggles walk,preset=ultra
    play game/weak_low $SMALL taskset -c 0-3 -- "${DAY[@]}" --toggles walk,preset=low
    play game/weak_medium $SMALL taskset -c 0-3 -- "${DAY[@]}" --toggles walk,preset=medium
fi

edit() { # <label> <map> <arguments...>
    local label=$1 map=$2
    shift 2
    chosen "$label" || return 0
    # the editor writes into what it opens, every setup from a fresh copy
    rm -rf "$EDITED"
    cp -rL "$STRESS" "$EDITED"
    FRAMES=$EDITOR_FRAMES run editor "$label" -- "$EDITOR" "$EDITED" "$map" --size $BIG "${DAY[@]}" "$@"
}

if wanted editor; then
    edit editor/idle map_1 "${VIEW[@]}" --toggles act=idle
    edit editor/no_ui map_1 "${VIEW[@]}" --toggles act=idle,no_ui
    edit editor/bare map_1 "${VIEW[@]}" --toggles act=idle,no_ui,no_grid,no_colliders,no_sky_effects
    for act in selected move patch drag brush timeline save; do
        edit editor/$act map_1 "${VIEW[@]}" --toggles act=$act
    done
    edit editor/open_m open_m "${HIGH[@]}" --toggles act=idle
    edit editor/open_m+brush open_m "${HIGH[@]}" --toggles act=brush
    for map in trees_l crowd_l physics_l; do
        edit editor/$map $map "${VIEW[@]}" --toggles act=idle
        for act in selected move drag save; do
            edit editor/$map+$act $map "${VIEW[@]}" --toggles act=$act
        done
    done
fi

echo "done, see: tools/bench-report.py $OUT [--baseline]"
