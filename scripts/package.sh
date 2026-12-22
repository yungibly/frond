#!/usr/bin/env bash
# Packs a release build into dist/frond-VERSION-TARGET.tar.gz, then unpacks it
# again and tries what came out.
#   package.sh TARGET
set -euo pipefail

target="${1:?usage: package.sh TARGET}"
root="$(cd "$(dirname "$0")/.." && pwd)"
version="$("$root/scripts/version.sh")"
name="frond-$version-$target"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/in/$name" "$work/out" "$root/dist"
cp "${CARGO_TARGET_DIR:-$root/target}/$target/release/frond" "$root/README.md" "$work/in/$name/"
tar -C "$work/in" -czf "$root/dist/$name.tar.gz" "$name"

tar -C "$work/out" -xzf "$root/dist/$name.tar.gz"
frond="$work/out/$name/frond"
export FROND_HOME="$work/home"
[ "$("$frond" --version)" = "frond $version" ]
echo '<h2>CHAPTER I</h2><p>It was a dark and stormy night.</p>' > "$work/book.html"
"$frond" --dump "$work/book.html" 60 20 | grep -q 'stormy night'
"$frond" today
echo "dist/$name.tar.gz"
