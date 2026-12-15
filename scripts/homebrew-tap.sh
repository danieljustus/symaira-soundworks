#!/bin/sh
# Writes the Homebrew formula `symsound` (the command line and its worker) and the cask
# `symsoundworks` (the app, which links the same `symsound`) for a published release, with the
# SHA-256 digests GitHub reports for its assets.
#
# usage: homebrew-tap.sh <version> [<tap checkout>]
#
# With a tap checkout the files are only written there (to look at or audit). Without one the tap
# is cloned, the files go to a branch `symsound-<version>`, and a pull request is opened with
# auto-merge: the tap merges it once its `Validate formulae and casks` check passes.
set -eu

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    echo "usage: $0 <version> [<tap checkout>]" >&2
    exit 2
fi
version=${1#v}
repo=danieljustus/symaira-soundworks
tap_repo=danieljustus/homebrew-tap
dmg="Symaira-Soundworks-$version.dmg"
archive="symsound-$version-macos-arm64.tar.gz"

digest() {
    found=$(gh release view "v$version" --repo "$repo" --json assets \
        --jq ".assets[] | select(.name == \"$1\") | .digest")
    case "$found" in
        sha256:*) echo "${found#sha256:}" ;;
        *) echo "release v$version has no asset $1 with a SHA-256 digest" >&2; exit 1 ;;
    esac
}
dmg_sha=$(digest "$dmg")
archive_sha=$(digest "$archive")

if [ "$#" -eq 2 ]; then
    tap=$2
    publish=0
else
    tap=$(mktemp -d)/homebrew-tap
    gh repo clone "$tap_repo" "$tap" -- --quiet
    git -C "$tap" switch -q -c "symsound-$version"
    publish=1
fi
mkdir -p "$tap/Formula" "$tap/Casks"

cat > "$tap/Formula/symsound.rb" <<EOF
# typed: false
# frozen_string_literal: true

# Written by scripts/homebrew-tap.sh in danieljustus/symaira-soundworks. DO NOT EDIT.
class Symsound < Formula
  desc "Local text-to-speech, voice library and audio production"
  homepage "https://github.com/$repo"
  url "https://github.com/$repo/releases/download/v$version/$archive"
  sha256 "$archive_sha"
  license "Apache-2.0"

  # The command line and its model worker. The app comes with the cask, which links this same
  # \`symsound\`, so install either one: Homebrew cannot declare a conflict between a formula and
  # a cask, and a second install fails at the link step. Apple Silicon only.
  depends_on arch: :arm64
  depends_on macos: :sequoia

  def install
    bin.install "bin/symsound"
    # symsound looks for its worker in ../libexec/symsound next to itself.
    (libexec/"symsound").install Dir["libexec/symsound/*"]
  end

  def caveats
    <<~EOS
      This formula installs the command line only. The app is the cask, which
      links the same \`symsound\` command, so install either one:
        brew install --cask danieljustus/tap/symsoundworks
      The models are downloaded on first use; \`symsound doctor\` says what is
      in place. FFmpeg is needed for chapter marks, MP3 and M4B.
    EOS
  end

  test do
    assert_match "symsound #{version}", shell_output("#{bin}/symsound version")
    assert_path_exists libexec/"symsound/symsound-engine"
  end
end
EOF

cat > "$tap/Casks/symsoundworks.rb" <<EOF
# frozen_string_literal: true

# Written by scripts/homebrew-tap.sh in danieljustus/symaira-soundworks. DO NOT EDIT.
cask "symsoundworks" do
  version "$version"
  sha256 "$dmg_sha"

  url "https://github.com/$repo/releases/download/v#{version}/Symaira-Soundworks-#{version}.dmg"
  name "Symaira Soundworks"
  desc "Local text-to-speech, voice library and audio production"
  homepage "https://github.com/$repo"

  livecheck do
    url :url
    strategy :github_latest
  end

  # The cask is the app and the command line: it links the \`symsound\` inside the app bundle,
  # which finds its worker next to itself. The formula \`symsound\` installs the command line
  # alone; installing both fails at the link step. Apple Silicon only.
  depends_on arch: :arm64
  depends_on macos: :sequoia

  app "Symaira Soundworks.app"
  binary "#{appdir}/Symaira Soundworks.app/Contents/Resources/symsound"

  # The voice library under ~/.config/symsound is user data and is not zapped.
  zap trash: [
    "~/Library/Caches/com.symaira.soundworks",
    "~/Library/Preferences/com.symaira.soundworks.plist",
    "~/Library/Saved Application State/com.symaira.soundworks.savedState",
  ]
end
EOF

ruby -c "$tap/Formula/symsound.rb" > /dev/null
ruby -c "$tap/Casks/symsoundworks.rb" > /dev/null
echo "wrote $tap/Formula/symsound.rb and $tap/Casks/symsoundworks.rb for $version"
[ "$publish" = 1 ] || exit 0

git -C "$tap" add Formula/symsound.rb Casks/symsoundworks.rb
# The fresh clone has no identity of its own: commit as this repository does, not as the global one.
here=$(dirname "$0")
git -C "$tap" -c user.name="$(git -C "$here" config user.name)" \
    -c user.email="$(git -C "$here" config user.email)" \
    commit -q -m "symsound and symsoundworks $version"
git -C "$tap" push -q -u origin "symsound-$version"
url=$(cd "$tap" && gh pr create --repo "$tap_repo" --head "symsound-$version" \
    --title "symsound and symsoundworks $version" \
    --body "Formula \`symsound\` and cask \`symsoundworks\` for https://github.com/$repo/releases/tag/v$version, written by \`scripts/homebrew-tap.sh\`.")
gh pr merge "$url" --squash --auto --delete-branch
echo "opened $url (merges when the tap check passes)"
