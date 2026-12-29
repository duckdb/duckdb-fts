#!/usr/bin/env python3
"""Runs the SQL tests with DuckDB's own test runner, against a DuckDB build with the extension loaded.

The extension needs a DuckDB that no Python wheel provides, so the Python test runner of the extension template cannot
run these tests. Arguments that are not listed below, such as test name patterns, are passed on to the runner.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

# These tests install the extension and let a restarted database autoload it, so it must not be loaded up front:
# a process can load an extension from one file only.
AUTOLOADING_TESTS = "test/sql/fts/*persistence*"


def query(duckdb: Path, sql: str) -> str:
    command = [str(duckdb), "-no-agent", "-noheader", "-list", "-c", sql]
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()


def link_or_copy(source: Path, target: Path) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    try:
        os.link(source, target)
    except OSError:
        shutil.copy2(source, target)


def make_build(directory: Path, build: Path, extension: Path) -> tuple[Path, Path]:
    """Lays out a DuckDB build whose extension repository holds the extension under test."""
    duckdb = directory / "duckdb"
    link_or_copy(build / "duckdb", duckdb)

    platform = query(duckdb, "SELECT platform FROM pragma_platform()")
    version = query(
        duckdb,
        "SELECT CASE WHEN library_version LIKE '%-dev%' THEN source_id ELSE library_version END FROM pragma_version()",
    )
    json_extension = build / "extension" / "json" / "json.duckdb_extension"
    repository = directory / "repository"
    for file in (extension, json_extension):
        link_or_copy(file, repository / version / platform / file.name)
    return duckdb, repository


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--extension", required=True, type=Path, help="the .duckdb_extension file to test")
    parser.add_argument("--duckdb-source", required=True, type=Path, help="the DuckDB checkout")
    parser.add_argument("--duckdb-build", required=True, type=Path, help="its build, e.g. build/reldebug")
    args, forwarded = parser.parse_known_args()

    extension = args.extension.resolve()
    build = args.duckdb_build.resolve()
    test_extension = build / "extension" / "test" / "test.duckdb_extension"
    runner = args.duckdb_source.resolve() / "scripts" / "ci" / "run_tests.py"
    for path in (extension, build / "duckdb", test_extension, runner):
        if not path.is_file():
            print(f"error: {path} does not exist", file=sys.stderr)
            return 1

    with tempfile.TemporaryDirectory(dir=build) as directory:
        duckdb, repository = make_build(Path(directory), build, extension)

        # Every database of a test loads the extension, which makes `require fts` pass. It has to be the file in the
        # repository, which is where the runner itself loads it from when a test opens another database.
        config = Path(directory) / "fts.json"
        (installed,) = repository.glob(f"*/*/{extension.name}")
        load = "LOAD '{}';".format(str(installed).replace("'", "''"))
        settings = {
            "description": "Loads the fts extension",
            "on_init": load,
            "skip_tests": [
                {
                    "reason": "Autoloads the extension",
                    "paths": [
                        str(path.relative_to(REPO_ROOT)) for path in sorted(REPO_ROOT.glob(AUTOLOADING_TESTS))
                    ],
                }
            ],
        }
        config.write_text(json.dumps(settings))

        command = [
            sys.executable,
            str(runner),
            str(duckdb),
            "--test-extension",
            str(test_extension),
            "--working-directory",
            str(REPO_ROOT),
            "--test-root",
            str(REPO_ROOT / "test"),
        ]
        patterns = [argument for argument in forwarded if not argument.startswith("-")]
        if patterns:
            loaded = subprocess.run([*command, "--test-config", str(config), "--fail-require-skip", *forwarded], check=False)
            return loaded.returncode

        loaded = subprocess.run(
            [*command, "--test-config", str(config), "--fail-require-skip", *forwarded, "test/sql/*"], check=False
        )
        environment = {**os.environ, "LOCAL_EXTENSION_REPO": str(repository)}
        autoloaded = subprocess.run([*command, *forwarded, AUTOLOADING_TESTS], env=environment, check=False)
        return loaded.returncode or autoloaded.returncode


if __name__ == "__main__":
    sys.exit(main())
