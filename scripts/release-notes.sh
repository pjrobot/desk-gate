#!/bin/sh
# Check that a tag can be released, and write the release's notes.
#
# Usage: scripts/release-notes.sh TAG OUT
#
# TAG must be `v` and the version in Cargo.toml, and CHANGELOG.md must have a
# dated section for that version. OUT gets that section without its heading,
# a note on the Windows files and a link to the code signing policy. Stops,
# saying why, otherwise.
set -eu

tag="${1:?usage: release-notes.sh TAG OUT}"
out="${2:?usage: release-notes.sh TAG OUT}"
cd "$(dirname "$0")/.."

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
if [ "$tag" != "v$version" ]; then
    echo "release-notes: the tag is $tag, and Cargo.toml says $version" >&2
    exit 1
fi
if grep -q "^## $version (unreleased)" CHANGELOG.md; then
    echo "release-notes: CHANGELOG.md still says $version is unreleased: give it its date" >&2
    exit 1
fi

# The changelog section for this version, without its heading.
awk -v v="$version" \
    '/^## / { p = (index($0, "## " v " ") == 1 || $0 == "## " v); next } p' \
    CHANGELOG.md > "$out"
if [ ! -s "$out" ]; then
    echo "release-notes: CHANGELOG.md has no section for $version" >&2
    exit 1
fi

cat >> "$out" <<'NOTE'

**Windows.** `desk-gate-windows-x86_64.msi` and `.exe` are a preview and not signed.
They have run on Windows 11 in a virtual machine, not on a physical one. SmartScreen warns about them, and a machine with Smart App Control on
refuses them. [docs/windows.md](https://github.com/pjrobot/desk-gate/blob/main/docs/windows.md)
says what has been run.

[Code signing policy](https://github.com/pjrobot/desk-gate#code-signing-policy)
NOTE
