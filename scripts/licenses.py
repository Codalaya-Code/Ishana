"""Prints the licenses of everything inside the server's binary.

Usage: python3 scripts/licenses.py <target>, such as x86_64-unknown-linux-musl
"""

import json
import pathlib
import subprocess
import sys

NAMES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")

# These come from one repository, which has its license in this folder.
MIMALLOC = ("mimalloc", "libmimalloc-sys")
MIMALLOC_FOLDER = ("libmimalloc-sys", "mimalloc")


def run(*command):
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


def show(title, *texts):
    print("=" * 80, title, "=" * 80, sep="\n")
    for text in texts:
        print(f"\n{text.strip()}\n")


metadata = json.loads(
    run("cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", sys.argv[1])
)
packages = {package["id"]: package for package in metadata["packages"]}
needs = {node["id"]: node["deps"] for node in metadata["resolve"]["nodes"]}

# Everything the server uses, without what only builds or tests use.
waiting = [id for id, package in packages.items() if package["name"] == "ishana-server"]
used = set()
while waiting:
    id = waiting.pop()
    if id not in used:
        used.add(id)
        waiting += [
            need["pkg"]
            for need in needs[id]
            if any(kind["kind"] is None for kind in need["dep_kinds"])
        ]

print("Ishana is licensed under the Apache License, version 2.0: see LICENSE.")
print("Its binary also contains the software below, under these licenses.\n")

sysroot = pathlib.Path(run("rustc", "--print", "sysroot").strip())
rust = sorted((sysroot / "share/doc/rust/licenses").glob("*"))
wanted = [file for file in rust if file.stem in ("MIT", "Apache-2.0")]
if len(wanted) != 2:
    sys.exit(f"expected the licenses of Rust, found {wanted}")
show(
    "Rust standard library (MIT OR Apache-2.0), https://github.com/rust-lang/rust",
    "Copyright (c) The Rust Project Contributors",
    *(file.read_text() for file in wanted),
)
show(
    "musl libc (MIT), https://musl.libc.org",
    "Copyright © 2005-2020 Rich Felker, et al.",
    next(file for file in wanted if file.stem == "MIT").read_text(),
)

folders = {
    packages[id]["name"]: pathlib.Path(packages[id]["manifest_path"]).parent for id in used
}
for package in sorted((packages[id] for id in used), key=lambda package: package["name"]):
    if package["source"] is None:
        continue
    name, version = package["name"], package["version"]
    folder = folders[name]
    if name in MIMALLOC:
        crate, inside = MIMALLOC_FOLDER
        folder = folders[crate] / inside
    files = sorted(
        file for file in folder.iterdir() if file.is_file() and file.name.upper().startswith(NAMES)
    )
    if not files:
        sys.exit(f"{name} {version} has no license file")
    show(
        f"{name} {version} ({package['license']}), https://crates.io/crates/{name}/{version}",
        *(file.read_text(errors="replace") for file in files),
    )
