#!/usr/bin/env bash
# Unpacks a release archive and checks that the server in it works.
#
# Usage: scripts/check-package.sh <archive>
set -euo pipefail

folder=$(mktemp -d)
trap 'kill "${server:-}" 2> /dev/null || true; rm -rf "$folder"' EXIT
tar -xzf "$1" -C "$folder" --strip-components=1
cd "$folder"

for file in LICENSE README.txt THIRD-PARTY-LICENSES.txt ishana.example.toml ishana.js; do
    test -s "$file" || { echo "$file is missing"; exit 1; }
done
if ldd ishana-server 2> /dev/null | grep -q '=>'; then
    echo "the server needs libraries from the system"
    exit 1
fi
./ishana-server --version
./ishana-server new-key check | grep -q '^ishana_'

sed 's/5656/5690/' ishana.example.toml > ishana.toml
./ishana-server --config ishana.toml &
server=$!
curl --silent --fail --retry 10 --retry-connrefused --retry-delay 1 http://127.0.0.1:5690/health
echo
curl --silent --fail http://127.0.0.1:5690/demo | grep -q '<title>Ishana demo</title>'
kill -TERM "$server"
wait "$server"
server=
echo "the package works"
