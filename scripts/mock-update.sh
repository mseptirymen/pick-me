#!/bin/sh
# Prepare a local mock update feed and an old debug binary for testing in-app updates.
#
# Usage: scripts/mock-update.sh [empty-mock-dir]
# With no argument a fresh temp directory is created and its path printed.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)

[ "$(uname -s)" = Linux ] || {
  echo "pick-me: the mock update fixture is for Linux" >&2
  exit 1
}

case "$(uname -m)" in
  x86_64 | amd64) target=x86_64-unknown-linux-gnu ;;
  aarch64 | arm64) target=aarch64-unknown-linux-gnu ;;
  *) echo "pick-me: no prebuilt target for $(uname -m)" >&2; exit 1 ;;
esac

if [ "$#" -gt 0 ]; then
  mock_dir=$1
  if [ -e "$mock_dir" ] && [ -n "$(ls -A "$mock_dir" 2>/dev/null || true)" ]; then
    echo "pick-me: $mock_dir exists and is not empty" >&2
    exit 1
  fi
else
  mock_dir=$(mktemp -d "${TMPDIR:-/tmp}/pick-me-mock-update.XXXXXX")
fi

mkdir -p "$mock_dir/bin" "$mock_dir/feed" "$mock_dir/package" "$mock_dir/data" "$mock_dir/config"
target_dir=${CARGO_TARGET_DIR:-$root/target}
exe="$target_dir/debug/pick-me"

echo "Building the current version..."
PICK_ME_VERSION_OVERRIDE= cargo build --manifest-path "$root/Cargo.toml" >/dev/null
old_version=$("$exe" --version)
old_semver=${old_version##* }
old_major=${old_semver%%.*}
fixture_version="$((old_major + 1)).0.0"
cp "$exe" "$mock_dir/bin/pick-me"
chmod 755 "$mock_dir/bin/pick-me"

restore() {
  PICK_ME_VERSION_OVERRIDE= cargo build --manifest-path "$root/Cargo.toml" >/dev/null 2>&1 || true
}
trap restore EXIT

echo "Building the mock $fixture_version release binary..."
PICK_ME_VERSION_OVERRIDE="$fixture_version" cargo build --manifest-path "$root/Cargo.toml" >/dev/null
new_version=$("$exe" --version)

asset="pick-me-$fixture_version-$target"
pkg="$mock_dir/package/$asset"
mkdir -p "$pkg"
cp "$exe" "$pkg/pick-me"
chmod 755 "$pkg/pick-me"
cp "$root/LICENSE" "$pkg/LICENSE"

echo "Packaging $asset.tar.gz and SHA256SUMS..."
tar -czf "$mock_dir/feed/$asset.tar.gz" -C "$mock_dir/package" "$asset"
(cd "$mock_dir/feed" && sha256sum "$asset.tar.gz" > SHA256SUMS)

today=$(date -u +%Y-%m-%dT%H:%M:%SZ)
cat > "$mock_dir/feed/latest.json" <<EOF
{
  "tag_name": "v$fixture_version",
  "published_at": "$today",
  "body": "## New\n- Mock release served from a local update feed.\n\n## Changes\n- Verifies checksum, archive allowlist, staging, and restart.\n\n## Fixes\n- None (test fixture)."
}
EOF

restore
trap - 0 2>/dev/null || true

printf '\nMock update feed ready at %s\n\n' "$mock_dir"
printf 'Old binary: %s (%s)\n' "$mock_dir/bin/pick-me" "$old_version"
printf 'Fixture release: %s (%s)\n\n' "$asset" "$new_version"
printf 'Run the old build with:\n\n  PICK_ME_MOCK_UPDATE_DIR="%s/feed" XDG_DATA_HOME="%s/data" XDG_CONFIG_HOME="%s/config" "%s/bin/pick-me" --open\n\n' \
  "$mock_dir" "$mock_dir" "$mock_dir" "$mock_dir"
printf 'Open Settings, choose Update to %s, review the modal, then choose Update now.\n' "$fixture_version"
printf 'The app verifies and installs the fixture binary, then restarts on %s.\n' "$fixture_version"
