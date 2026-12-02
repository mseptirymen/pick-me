#!/bin/sh
# Install pick-me on Linux from a GitHub release.
#
#   sh -c "$(curl -fsSL https://raw.githubusercontent.com/mseptirymen/pick-me/main/install.sh)"
#
# Environment:
#   VERSION=0.2.0   install a specific release instead of the latest
#   PREFIX=~/.local/bin   install the binary somewhere else
#
# Nothing here needs root. Uninstall with `sh -c ... --uninstall`.
set -eu

REPO=mseptirymen/pick-me
BASE_URL="https://github.com/$REPO"

fail() {
  printf 'pick-me: %s\n' "$*" >&2
  exit 1
}

bin_dir=${PREFIX:-${XDG_BIN_HOME:-${HOME}/.local/bin}}

if [ "${1:-}" = "--uninstall" ]; then
  if [ -x "$bin_dir/pick-me" ]; then
    "$bin_dir/pick-me" --remove-desktop-entry || fail "could not remove the desktop entry"
  fi
  rm -f "$bin_dir/pick-me"
  printf 'Removed %s\n' "$bin_dir/pick-me"
  exit 0
fi

[ "$(uname -s)" = Linux ] ||
  fail "this installer is for Linux; on macOS use: brew install mseptirymen/tap/pick-me"

case "$(uname -m)" in
  x86_64 | amd64) target=x86_64-unknown-linux-gnu ;;
  aarch64 | arm64) target=aarch64-unknown-linux-gnu ;;
  *) fail "no prebuilt binary for $(uname -m); build from source: https://github.com/$REPO" ;;
esac

version=${VERSION:-}
if [ -z "$version" ]; then
  release=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest") ||
    fail "could not ask GitHub for the latest release; retry with VERSION=x.y.z"
  version=$(printf '%s' "$release" |
    sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -1)
  [ -n "$version" ] || fail "could not read the latest version; retry with VERSION=x.y.z"
fi

name="pick-me-$version-$target"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

printf 'Downloading %s\n' "$name.tar.gz"
curl -fsSL "$BASE_URL/releases/download/v$version/$name.tar.gz" -o "$tmp/$name.tar.gz" ||
  fail "no $name.tar.gz in release v$version"
curl -fsSL "$BASE_URL/releases/download/v$version/SHA256SUMS" -o "$tmp/SHA256SUMS" ||
  fail "no SHA256SUMS in release v$version"

if ! (cd "$tmp" && grep "  $name.tar.gz\$" SHA256SUMS | sha256sum -c -); then
  fail "checksum mismatch for $name.tar.gz"
fi

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -f "$tmp/$name/pick-me" ] || fail "the archive does not contain pick-me"

mkdir -p "$bin_dir"
# Replace by rename, not by copy: copying over a running binary fails with ETXTBSY, and a
# rename leaves the running process on its old inode until it restarts.
stage="$bin_dir/.pick-me.new.$$"
cp "$tmp/$name/pick-me" "$stage"
chmod 755 "$stage"
mv -f "$stage" "$bin_dir/pick-me"
printf 'Installed %s\n' "$bin_dir/pick-me"

"$bin_dir/pick-me" --version
if pgrep -x pick-me > /dev/null 2>&1; then
  printf '\nRestart pick-me (Quit in the tray) to run the new version.\n'
fi
"$bin_dir/pick-me" --install-desktop-entry ||
  fail "installed the binary but could not write the desktop entry"

case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) printf '\n%s is not on your PATH; add it, for example:\n  export PATH="%s:$PATH"\n' "$bin_dir" "$bin_dir" ;;
esac

cat <<'EOS'

Screen capture needs a tool for your compositor: grim (wlroots, Hyprland),
spectacle (KDE), or ImageMagick's import on X11.

Nothing starts at login. Start `pick-me` once, or bind it, for example in Hyprland:

  hl.bind("CTRL + ALT + C", hl.dsp.exec_cmd("pick-me --toggle"))
EOS
