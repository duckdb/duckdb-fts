#!/usr/bin/env python3
"""Runs the benchmarks in benchmark/ with the DuckDB CLI, and compares two builds of the extension.

DuckDB's benchmark runner only runs benchmarks of extensions that are linked into it, which this one cannot be. This
script reads the same .benchmark files. With --baseline it alternates between the two builds and fails when a benchmark
is slower than the baseline by more than --threshold and by more than the runs of either build vary.
"""

from __future__ import annotations

import argparse
import re
import statistics
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
SECTIONS = ("init", "load", "assert", "run", "cleanup")
RUN_TIME = re.compile(r"^Run Time \(s\): real ([0-9.]+)", re.MULTILINE)


@dataclass
class Benchmark:
    name: str = ""
    extensions: list[str] = field(default_factory=list)
    sections: dict[str, str] = field(default_factory=dict)
    expected: str = ""


def read_lines(path: Path) -> list[str]:
    """The lines of a benchmark, with the template and variables it consists of filled in."""
    text = path.read_text()
    if not text.startswith("template "):
        return text.splitlines()

    first, *assignments = [line for line in text.splitlines() if line.strip() and not line.startswith("#")]
    template = (REPO_ROOT / first.removeprefix("template ").strip()).read_text()
    for assignment in assignments:
        name, value = assignment.split("=", 1)
        template = template.replace("${" + name + "}", value)
    if unset := re.search(r"\$\{\w+\}", template):
        raise ValueError(f"{path}: {unset.group()} is not set")
    return template.splitlines()


def read_benchmark(path: Path) -> Benchmark:
    benchmark = Benchmark(name=path.stem)
    section = None
    for line in read_lines(path):
        word = line.split(" ", 1)[0]
        if section is None and word == "require":
            benchmark.extensions.append(line.split()[1])
        elif section is None and word in SECTIONS:
            section = word
            benchmark.sections[section] = ""
        elif section is not None and not line.strip():
            section = None
        elif section is not None:
            benchmark.sections[section] += line + "\n"

    statement, _, benchmark.expected = benchmark.sections.get("assert", "").partition("----\n")
    benchmark.sections["assert"] = statement
    return benchmark


def terminated(sql: str) -> str:
    sql = sql.strip()
    return sql if not sql or sql.endswith(";") else sql + ";"


def run_benchmark(args: argparse.Namespace, benchmark: Benchmark, extension: Path) -> list[float]:
    """The seconds each run took, in one session that prepares the benchmark once."""
    sections = {name: terminated(benchmark.sections.get(name, "")) for name in SECTIONS}
    others = [f"LOAD {name};" for name in benchmark.extensions if name != "fts"]
    script = [
        f"LOAD '{extension}';",
        *others,
        f"SET threads = {args.threads};",
        sections["init"],
        sections["load"],
        ".mode list",
        '.separator "\\t"',
        ".headers off",
        ".print BEGIN ASSERT",
        sections["assert"],
        ".print END ASSERT",
    ]
    # the first run warms the caches and is not measured
    for measured in [False] + [True] * args.runs:
        script += [".mode trash", ".timer on" if measured else ".timer off", sections["run"]]
        script += [".timer off", sections["cleanup"]]

    command = [str(args.duckdb), "-no-agent", "-unsigned", "-bail", "-batch"]
    result = subprocess.run(
        command, input="\n".join(script), capture_output=True, text=True, timeout=args.timeout, check=False
    )
    if result.returncode != 0:
        raise RuntimeError(f"{benchmark.name} failed with {extension}: {result.stderr.strip()}")

    actual = result.stdout.partition("BEGIN ASSERT\n")[2].partition("END ASSERT")[0]
    if actual.split() != benchmark.expected.split():
        raise RuntimeError(f"{benchmark.name}: expected {benchmark.expected!r}, got {actual!r}")

    times = [float(time) for time in RUN_TIME.findall(result.stdout)]
    if len(times) != args.runs:
        raise RuntimeError(f"{benchmark.name}: expected {args.runs} timings, got {len(times)}")
    return times


def describe(times: list[float]) -> str:
    return f"{statistics.median(times) * 1000:9.1f} [{min(times) * 1000:.1f}-{max(times) * 1000:.1f}]"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("benchmarks", nargs="+", type=Path, help=".benchmark files, or .csv files that list them")
    parser.add_argument("--duckdb", required=True, type=Path, help="the DuckDB CLI")
    parser.add_argument("--extension", required=True, type=Path, help="the .duckdb_extension file to measure")
    parser.add_argument("--baseline", type=Path, help="the .duckdb_extension file to compare with")
    parser.add_argument("--runs", type=int, default=5, help="measured runs per session")
    parser.add_argument("--rounds", type=int, default=3, help="sessions per build")
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--threshold", type=float, default=0.1, help="the slowdown that counts as a regression")
    parser.add_argument("--timeout", type=float, default=900, help="seconds per session")
    args = parser.parse_args()

    paths = []
    for path in args.benchmarks:
        paths += [REPO_ROOT / line for line in path.read_text().split()] if path.suffix == ".csv" else [path]

    builds = {"extension": args.extension.resolve()}
    if args.baseline:
        builds = {"baseline": args.baseline.resolve(), **builds}
    print("| benchmark | " + " | ".join(f"{build} (ms)" for build in builds) + " | ratio |")
    print("|---|" + "---:|" * (len(builds) + 1))

    regressions = []
    for path in paths:
        benchmark = read_benchmark(path)
        times: dict[str, list[float]] = {build: [] for build in builds}
        for _ in range(args.rounds):
            for build, extension in builds.items():
                times[build] += run_benchmark(args, benchmark, extension)

        ratio = ""
        if args.baseline:
            old, new = times["baseline"], times["extension"]
            slowdown = statistics.median(new) / statistics.median(old)
            regressed = slowdown > 1 + args.threshold and min(new) > max(old)
            ratio = f"{slowdown:.2f}" + (" (regression)" if regressed else "")
            if regressed:
                regressions.append(benchmark.name)
        columns = " | ".join(describe(times[build]) for build in builds)
        print(f"| {benchmark.name} | {columns} | {ratio} |", flush=True)

    if regressions:
        print(f"\nRegressions: {', '.join(regressions)}", file=sys.stderr)
    return 1 if regressions else 0


if __name__ == "__main__":
    sys.exit(main())
