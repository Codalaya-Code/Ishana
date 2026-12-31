#!/usr/bin/env bash
# Builds the server for Linux and packs it for a release, in target/dist.
#
# Usage: scripts/package.sh [x86_64|aarch64]
set -euo pipefail
cd "$(dirname "$0")/.."

arch=${1:-$(uname -m)}
# musl makes one file that runs on any Linux, however old.
target=$arch-unknown-linux-musl
version=$(cargo pkgid --package ishana-server | sed 's/.*[#@]//')
name=ishana-server-$version-linux-$arch

rustup target add "$target"
# The memory allocator is written in C, so it needs a C compiler for musl.
compiler=CC_${target//-/_}
if [[ -z ${!compiler:-} ]]; then
    command -v musl-gcc > /dev/null || { echo "musl-gcc is missing: sudo apt install musl-tools"; exit 1; }
    export "$compiler=musl-gcc"
fi
cargo build --release --locked --package ishana-server --bin ishana-server --target "$target"

folder=target/dist/$name
rm -rf "$folder"
mkdir -p "$folder"
cp "target/$target/release/ishana-server" LICENSE ishana.example.toml examples/demo/ishana.js "$folder"
python3 scripts/licenses.py "$target" > "$folder/THIRD-PARTY-LICENSES.txt"
cat > "$folder/README.txt" <<TEXT
Ishana $version

Start the server with ./ishana-server, and open http://127.0.0.1:5656/demo

The data is saved in a folder named ishana-data. This is a beta, so do not use it
in production yet.

ishana-server             the server
ishana.example.toml       every setting, with its default value
ishana.js                 a small JavaScript client (MIT OR Apache-2.0)
LICENSE                   the server's license (Apache-2.0)
THIRD-PARTY-LICENSES.txt  licenses of the libraries inside the server

Docs    https://github.com/Codalaya-Code/Ishana/tree/v$version/docs
Source  https://github.com/Codalaya-Code/Ishana/tree/v$version
TEXT
tar -czf "$folder.tar.gz" --owner=0 --group=0 -C target/dist "$name"
echo "$folder.tar.gz"
