#!/bin/sh
# Packs the app with symsound and its model worker into a signed, notarized disk image, and the
# same signed symsound and worker into an archive for the Homebrew formula.
#
# usage: package-dmg.sh <app> <symsound binary> <engine build directory> <output directory>
#
# Layout of the archive (symsound finds the worker in ../libexec/symsound):
#   bin/symsound
#   libexec/symsound/symsound-engine   plus the *.bundle directories
#
# Layout inside the app (CoreKit's BinaryLocator finds a tool in Contents/Resources, and
# symsound finds the worker next to itself):
#   Contents/Resources/symsound
#   Contents/Resources/symsound-engine   plus the *.bundle directories it loads at run time
#
# Environment:
#   SIGN_IDENTITY   codesign identity (default: "Developer ID Application")
#   NOTARY_KEY      path to the App Store Connect API key (.p8)
#   NOTARY_KEY_ID   its key ID
#   NOTARY_ISSUER   its issuer ID
#   NOTARIZE=0      sign only, skip notarization (for a local trial)
set -eu

if [ "$#" -ne 4 ]; then
    echo "usage: $0 <app> <symsound binary> <engine build directory> <output directory>" >&2
    exit 2
fi
app_in=$1
cli=$2
engine_dir=$3
out=$4
identity=${SIGN_IDENTITY:-Developer ID Application}
notarize=${NOTARIZE:-1}

[ -d "$app_in/Contents" ] || { echo "missing app: $app_in (run make apple-release)" >&2; exit 1; }
[ -x "$cli" ] || { echo "missing: $cli (run cargo build --release -p symsound)" >&2; exit 1; }
[ -x "$engine_dir/symsound-engine" ] || { echo "missing: $engine_dir/symsound-engine (run make engine)" >&2; exit 1; }
[ -d "$engine_dir/mlx-swift_Cmlx.bundle" ] || { echo "missing: MLX shader bundle in $engine_dir" >&2; exit 1; }
if [ "$notarize" = 1 ]; then
    : "${NOTARY_KEY:?set NOTARY_KEY, NOTARY_KEY_ID and NOTARY_ISSUER, or NOTARIZE=0}"
    : "${NOTARY_KEY_ID:?}" "${NOTARY_ISSUER:?}"
fi

name=$(basename "$app_in" .app)
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app_in/Contents/Info.plist")
stage="$out/stage"
app="$stage/$name.app"
dmg="$out/$(echo "$name" | tr ' ' '-')-$version.dmg"
cli_archive="$out/symsound-$version-macos-arm64.tar.gz"

rm -rf "$stage"
mkdir -p "$stage"
ditto "$app_in" "$app"
res="$app/Contents/Resources"
ditto "$cli" "$res/symsound"
ditto "$engine_dir/symsound-engine" "$res/symsound-engine"
for bundle in "$engine_dir"/*.bundle; do
    ditto "$bundle" "$res/$(basename "$bundle")"
done

sign() {
    codesign --force --timestamp --options runtime --sign "$identity" "$@"
}

# Inside out: nested code first, then the app. Signing the app without entitlements drops the
# get-task-allow entitlement of a development build, which notarization refuses.
find "$app/Contents" -type f -perm -u+x ! -path "*/MacOS/*" | while read -r file; do
    if file -b "$file" | grep -q Mach-O; then
        sign --identifier "com.symaira.soundworks.$(basename "$file")" "$file"
    fi
done
sign "$app"
codesign --verify --deep --strict --verbose=2 "$app"
"$res/symsound" version

notarize() {
    [ "$notarize" = 1 ] || return 0
    result="$out/notary-$(basename "$1").json"
    xcrun notarytool submit "$1" -k "$NOTARY_KEY" -d "$NOTARY_KEY_ID" -i "$NOTARY_ISSUER" \
        --wait --output-format json > "$result"
    status=$(/usr/bin/plutil -extract status raw -o - "$result")
    if [ "$status" != Accepted ]; then
        echo "notarization of $1: $status (details: xcrun notarytool log <id>, see $result)" >&2
        exit 1
    fi
}

# The app gets its own ticket, so it opens offline after it was copied out of the image.
zip="$out/$name.zip"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
notarize "$zip"
rm -f "$zip"
[ "$notarize" = 1 ] && xcrun stapler staple "$app"

root="$out/dmg-root"
rm -rf "$root" "$dmg"
mkdir -p "$root"
ditto "$app" "$root/$name.app"
ln -s /Applications "$root/Applications"
hdiutil create -volname "$name" -srcfolder "$root" -fs HFS+ -format UDZO -ov "$dmg" > /dev/null
rm -rf "$root"
codesign --force --timestamp --sign "$identity" "$dmg"
notarize "$dmg"
if [ "$notarize" = 1 ]; then
    xcrun stapler staple "$dmg"
    xcrun stapler validate "$dmg"
    spctl --assess --type execute --verbose=2 "$app"
fi

# The command line alone, from the files signed (and notarized with the app) above: the same bytes,
# so Apple already knows them.
tree="$out/cli-root"
rm -rf "$tree" "$cli_archive"
mkdir -p "$tree/bin" "$tree/libexec/symsound"
ditto "$res/symsound" "$tree/bin/symsound"
ditto "$res/symsound-engine" "$tree/libexec/symsound/symsound-engine"
for bundle in "$engine_dir"/*.bundle; do
    ditto "$res/$(basename "$bundle")" "$tree/libexec/symsound/$(basename "$bundle")"
done
codesign --verify --strict "$tree/bin/symsound" "$tree/libexec/symsound/symsound-engine"
COPYFILE_DISABLE=1 tar -C "$tree" -czf "$cli_archive" bin libexec
rm -rf "$tree"

(cd "$out" && shasum -a 256 "$(basename "$dmg")" > "$(basename "$dmg").sha256" \
    && shasum -a 256 "$(basename "$dmg")" "$(basename "$cli_archive")" > checksums.txt)
echo "built $dmg"
echo "built $cli_archive"
