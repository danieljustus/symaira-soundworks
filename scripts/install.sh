#!/bin/sh
# Installs symvoice and its model worker.
#
# usage: install.sh <prefix> <symvoice binary> <engine build directory>
#
# Layout:
#   <prefix>/bin/symvoice
#   <prefix>/libexec/symvoice/symvoice-engine   plus the *.bundle directories the
#                                               worker loads at run time (Metal
#                                               shaders of MLX among them)
# symvoice looks for the worker in ../libexec/symvoice relative to itself.
set -eu

if [ "$#" -ne 3 ]; then
    echo "usage: $0 <prefix> <symvoice binary> <engine build directory>" >&2
    exit 2
fi
prefix=$1
cli=$2
engine_dir=$3

[ -x "$cli" ] || { echo "missing: $cli (run make build first)" >&2; exit 1; }
[ -x "$engine_dir/symvoice-engine" ] || { echo "missing: $engine_dir/symvoice-engine (run make engine first)" >&2; exit 1; }
[ -d "$engine_dir/mlx-swift_Cmlx.bundle" ] || { echo "missing: MLX shader bundle in $engine_dir" >&2; exit 1; }

libexec="$prefix/libexec/symvoice"
mkdir -p "$prefix/bin" "$libexec"

# Copy to a new name and rename, so a running symvoice is never half replaced.
cp "$cli" "$prefix/bin/symvoice.new"
mv -f "$prefix/bin/symvoice.new" "$prefix/bin/symvoice"
cp "$engine_dir/symvoice-engine" "$libexec/symvoice-engine.new"
mv -f "$libexec/symvoice-engine.new" "$libexec/symvoice-engine"
for bundle in "$engine_dir"/*.bundle; do
    name=$(basename "$bundle")
    rm -rf "$libexec/$name.new"
    cp -R "$bundle" "$libexec/$name.new"
    rm -rf "$libexec/$name"
    mv "$libexec/$name.new" "$libexec/$name"
done

echo "installed $prefix/bin/symvoice"
echo "installed $libexec/symvoice-engine"
"$prefix/bin/symvoice" version
