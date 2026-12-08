#!/usr/bin/env python3
"""Reads what tools/bench.sh measured.

  tools/bench-report.py <folder>                 the medians of every setup
  tools/bench-report.py <folder> <folder>        the second against the first
  tools/bench-report.py <folder> --baseline      the folder against tools/bench-baseline.jsonl
  tools/bench-report.py <folder> --save [file]   the medians of the folder as a new baseline
  tools/bench-report.py <folder> --passes [n]    the n dearest render passes of every setup
  tools/bench-report.py <folder> --hitches       the slow frames while loading
  tools/bench-report.py <folder> --systems [n]   the n dearest systems of every trace
                                                 tools/bench-trace.sh wrote

A baseline file stands wherever a folder does. A setup is worse when its frame
time grew by more than WORSE.
"""

import json
import platform
import statistics
import subprocess
import sys
import time
from pathlib import Path

WORSE = 0.03
BASELINE = Path(__file__).with_name("bench-baseline.jsonl")
COLUMNS = [
    ("fps", "fps", "%.0f"),
    ("fps_low", "1% low", "%.0f"),
    ("p50", "p50 ms", "%.2f"),
    ("p99", "p99 ms", "%.2f"),
    ("max", "max ms", "%.1f"),
    ("main_p50", "main p50", "%.2f"),
    ("main_p99", "main p99", "%.2f"),
    ("pass_gpu_ms", "gpu ms", "%.2f"),
    ("load_ms", "load ms", "%.0f"),
    ("load_max_ms", "hitch ms", "%.0f"),
    ("load_slow", "slow", "%.0f"),
    ("rss_peak_mb", "ram mb", "%.0f"),
    ("vram_mb", "vram mb", "%.0f"),
    ("entities", "entities", "%.0f"),
]


def read(folder):
    """The runs of a folder by label, in the order they were measured."""
    runs = {}
    if Path(folder).is_file():
        # a baseline: one line of medians per setup behind a line about the machine
        for line in Path(folder).read_text().splitlines():
            run = json.loads(line)
            if "label" in run:
                runs[run["label"]] = [run]
        return runs
    memory = {}
    for file in sorted(Path(folder).glob("*.vram.jsonl")):
        for line in file.read_text().splitlines():
            entry = json.loads(line)
            memory[(entry["label"], entry["run"])] = entry["vram_mb"]
    for file in sorted(Path(folder).glob("*.jsonl")):
        if file.name.endswith(".vram.jsonl") or file.name == "failed.jsonl":
            continue
        for line in file.read_text().splitlines():
            run = json.loads(line)
            own = runs.setdefault(run["label"], [])
            run["vram_mb"] = memory.get((run["label"], len(own) + 1))
            run["entities"] = run.get("diagnostics", {}).get("entity_count")
            own.append(run)
    return runs


def median(runs, key):
    values = [run[key] for run in runs if isinstance(run.get(key), (int, float))]
    return statistics.median(values) if values else None


def table(rows, head):
    widths = [max(len(str(row[i])) for row in [head] + rows) for i in range(len(head))]
    for row in [head] + rows:
        cells = [str(cell).ljust(widths[0]) if i == 0 else str(cell).rjust(widths[i]) for i, cell in enumerate(row)]
        print("  ".join(cells))


def show(value, form):
    return "-" if value is None else form % value


def summary(folder):
    runs = read(folder)
    rows = []
    for label, own in runs.items():
        rows.append([label, len(own)] + [show(median(own, key), form) for key, _, form in COLUMNS])
    table(rows, ["setup", "runs"] + [name for _, name, _ in COLUMNS])
    failed = Path(folder) / "failed.jsonl"
    if failed.exists():
        print("\nfailed runs:")
        print(failed.read_text())


def told(*command):
    try:
        return subprocess.run(command, capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def machine():
    cpu = None
    gpu = told("nvidia-smi", "--query-gpu=name", "--format=csv,noheader")
    # the driver still names the card when its tools do not answer
    for file in Path("/proc/driver/nvidia/gpus").glob("*/information"):
        for line in file.read_text().splitlines():
            if gpu is None and line.startswith("Model:"):
                gpu = line.split(":", 1)[1].strip()
    for line in Path("/proc/cpuinfo").read_text().splitlines():
        if line.startswith("model name"):
            cpu = line.split(":", 1)[1].strip()
            break
    return {
        "commit": told("git", "rev-parse", "--short", "HEAD"),
        "date": time.strftime("%Y-%m-%d"),
        "cpu": cpu,
        "gpu": gpu,
        "kernel": platform.release(),
    }


def save(folder, file):
    """Writes the medians of every setup, small enough to live in the repository."""
    runs = read(folder)
    lines = [json.dumps({"baseline": Path(folder).name, **machine()})]
    for label, own in runs.items():
        entry = {"label": label, "runs": len(own)}
        keys = sorted({key for run in own for key, value in run.items()
                       if isinstance(value, (int, float)) and not isinstance(value, bool)})
        for key in keys:
            if key != "runs":
                entry[key] = round(median(own, key), 3)
        lines.append(json.dumps(entry))
    Path(file).write_text("\n".join(lines) + "\n")
    print("%d setups written to %s" % (len(runs), file))


def compare(before, after):
    old, new = read(before), read(after)
    rows = []
    worse = 0
    for label, own in new.items():
        if label not in old:
            continue
        row = [label]
        for key in ("p50", "p99", "main_p50", "pass_gpu_ms", "load_max_ms"):
            a, b = median(old[label], key), median(own, key)
            if a is None or b is None or a == 0:
                row += ["-", "-"]
                continue
            change = (b - a) / a
            mark = ""
            if key == "p50" and change > WORSE:
                mark = " WORSE"
                worse += 1
            row += ["%.2f > %.2f" % (a, b), "%+.1f%%%s" % (change * 100, mark)]
        rows.append(row)
    head = ["setup"]
    for name in ("p50 ms", "p99 ms", "main p50", "gpu ms", "hitch ms"):
        head += [name, "change"]
    table(rows, head)
    print("\n%d of %d setups got worse by more than %d%%" % (worse, len(rows), WORSE * 100))
    return 1 if worse else 0


def passes(folder, count):
    for label, own in read(folder).items():
        names = {name for run in own for name in run.get("passes", {})}
        costs = []
        for name in names:
            values = [run["passes"][name] for run in own if name in run.get("passes", {})]
            costs.append((statistics.median(values), name))
        costs.sort(reverse=True)
        print(label)
        for cost, name in costs[:count]:
            print("  %7.3f ms  %s" % (cost, name))


def hitches(folder):
    for label, own in read(folder).items():
        run = max(own, key=lambda run: run.get("load_max_ms", 0))
        frames = ", ".join("%.0f ms at %.2f s" % (ms, at) for at, ms in run.get("load_hitches", []))
        print("%-36s first frame %5.0f ms, ready %5.0f ms, %2d slow: %s" % (
            label, run.get("first_frame_ms", 0), run.get("load_ms", 0), run.get("load_slow", 0), frames))


def zones(file):
    """The zones of a tracy export as (name, total ns, count, max ns)."""
    found = []
    for line in Path(file).read_text().splitlines()[1:]:
        # a name may hold commas, the columns behind it never do
        parts = line.rsplit(",", 9)
        if len(parts) == 10:
            found.append((parts[0], float(parts[3]), int(parts[5]), float(parts[8])))
    return found


def systems(folder, count):
    for file in sorted((Path(folder) / "trace").glob("*.csv")):
        if file.name.endswith(".self.csv"):
            continue
        whole = zones(file)
        frames = next((n for name, _, n, _ in whole if name == "update"), 0)
        if not frames:
            continue
        # own times where they were exported, so nothing counts twice
        own = file.with_name(file.stem + ".self.csv")
        found = zones(own) if own.exists() else whole
        print("%s, %d frames" % (file.stem, frames))
        rows = []
        crates = {}
        for name, total, calls, high in found:
            for kind in ("system", "system_commands"):
                head = kind + '{name="'
                if name.startswith(head) and calls:
                    path = name[len(head):-2]
                    crate = path.split("::")[0].lstrip("(<&")
                    crates[crate] = crates.get(crate, 0.0) + total
                    mark = " (commands)" if kind == "system_commands" else ""
                    rows.append((total / frames / 1e6, calls / frames, total / calls / 1e6, high / 1e6, path + mark))
        rows.sort(reverse=True)
        by_crate = sorted(crates.items(), key=lambda item: -item[1])[:10]
        print("  crates, ms a frame: " + ", ".join("%s %.3f" % (crate, total / frames / 1e6) for crate, total in by_crate))
        stages = [(total / frames / 1e6, name) for name, total, _, _ in whole if name.startswith("schedule{")]
        print("  schedules, ms a frame: " + ", ".join("%s %.3f" % (name[14:-1], cost) for cost, name in sorted(stages, reverse=True)[:10]))
        print("  ms a frame  calls a frame  ms a call  longest")
        for cost, calls, each, high, path in rows[:count]:
            print("  %10.3f  %13.2f  %9.3f  %7.2f  %s" % (cost, calls, each, high, path[:120]))
        # what a single call of our own code or a loader took at most, with all it calls
        slow = [(high / 1e6, calls, name) for name, _, calls, high in whole if "mge_" in name or name.startswith("asset loading")]
        print("  longest single calls of own code and loaders, ms")
        for high, calls, name in sorted(slow, reverse=True)[: max(count // 2, 5)]:
            print("  %10.2f  %6d calls  %s" % (high, calls, name[:130]))
        print()


def main():
    args = sys.argv[1:]
    if not args:
        print(__doc__)
        return 2
    if "--passes" in args:
        at = args.index("--passes")
        count = int(args[at + 1]) if len(args) > at + 1 else 8
        passes(args[0], count)
    elif "--hitches" in args:
        hitches(args[0])
    elif "--systems" in args:
        at = args.index("--systems")
        systems(args[0], int(args[at + 1]) if len(args) > at + 1 else 25)
    elif "--save" in args:
        at = args.index("--save")
        save(args[0], args[at + 1] if len(args) > at + 1 else BASELINE)
    elif "--baseline" in args:
        return compare(BASELINE, args[0])
    elif len(args) >= 2:
        return compare(args[0], args[1])
    else:
        summary(args[0])
    return 0


if __name__ == "__main__":
    sys.exit(main())
