#!/usr/bin/env bash
# Installiert wasm-bindgen (Linux x86_64) nach $1, in der Version aus Cargo.lock
# und mit geprüfter Prüfsumme.
set -euo pipefail

dir=$1
version=$(sed -n '/^name = "wasm-bindgen"\r\{0,1\}$/{n;s/^version = "\(.*\)"\r\{0,1\}$/\1/p}' Cargo.lock)
name="wasm-bindgen-$version-x86_64-unknown-linux-musl"
url="https://github.com/wasm-bindgen/wasm-bindgen/releases/download/$version/$name.tar.gz"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -sSfL --retry 3 -o "$tmp/archive" "$url"
# Die Prüfsummendatei nennt einen anderen Pfad, daher nur die Summe übernehmen
sum=$(curl -sSfL --retry 3 "$url.sha256sum" | cut -d ' ' -f 1)
echo "$sum  $tmp/archive" | sha256sum --check --quiet

mkdir -p "$dir"
tar -xzf "$tmp/archive" -C "$dir" --strip-components 1 "$name/wasm-bindgen"
"$dir/wasm-bindgen" --version
