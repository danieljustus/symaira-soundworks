#!/bin/sh
# Installs symsound and its model worker.
#
# usage: install.sh <prefix> <symsound binary> <engine build directory>
#
# Layout:
#   <prefix>/bin/symsound
#   <prefix>/libexec/symsound/symsound-engine   plus the *.bundle directories the
#                                               worker loads at run time (Metal
#                                               shaders of MLX among them)
# symsound looks for the worker in ../libexec/symsound relative to itself.
set -eu

if [ "$#" -ne 3 ]; then
    echo "usage: $0 <prefix> <symsound binary> <engine build directory>" >&2
    exit 2
fi
prefix=$1
cli=$2
engine_dir=$3

[ -x "$cli" ] || { echo "missing: $cli (run make build first)" >&2; exit 1; }
[ -x "$engine_dir/symsound-engine" ] || { echo "missing: $engine_dir/symsound-engine (run make engine first)" >&2; exit 1; }
[ -d "$engine_dir/mlx-swift_Cmlx.bundle" ] || { echo "missing: MLX shader bundle in $engine_dir" >&2; exit 1; }

libexec="$prefix/libexec/symsound"
mkdir -p "$prefix/bin" "$libexec"

# Copy to a new name and rename, so a running symsound is never half replaced.
cp "$cli" "$prefix/bin/symsound.new"
mv -f "$prefix/bin/symsound.new" "$prefix/bin/symsound"
cp "$engine_dir/symsound-engine" "$libexec/symsound-engine.new"
mv -f "$libexec/symsound-engine.new" "$libexec/symsound-engine"
for bundle in "$engine_dir"/*.bundle; do
    name=$(basename "$bundle")
    rm -rf "$libexec/$name.new"
    cp -R "$bundle" "$libexec/$name.new"
    rm -rf "$libexec/$name"
    mv "$libexec/$name.new" "$libexec/$name"
done

# The name before the renaming keeps working for one version.
# ponytail: drop this link one version after the renaming.
ln -sfn symsound "$prefix/bin/symvoice"

echo "installed $prefix/bin/symsound (and the link symvoice)"
echo "installed $libexec/symsound-engine"
"$prefix/bin/symsound" version
