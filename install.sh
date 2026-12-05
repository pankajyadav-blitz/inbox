#!/bin/sh
# Install inbox from the latest GitHub release.
#   curl -fsSL https://raw.githubusercontent.com/pankajyadav-blitz/inbox/main/install.sh | sh
# Override the install dir with INBOX_INSTALL_DIR=/usr/local/bin
set -eu

repo="pankajyadav-blitz/inbox"
os=$(uname -s)
arch=$(uname -m)
case "$os" in
  Linux) os="linux" ;;
  Darwin) os="macos" ;;
  *) echo "unsupported OS: $os (build from source with cargo)"; exit 1 ;;
esac
case "$arch" in
  x86_64|amd64) arch="x86_64" ;;
  arm64|aarch64) arch="aarch64" ;;
  *) echo "unsupported architecture: $arch (build from source with cargo)"; exit 1 ;;
esac
asset="inbox-$os-$arch"
dir="${INBOX_INSTALL_DIR:-$HOME/.local/bin}"
url="https://github.com/$repo/releases/latest/download/$asset"
tmp=$(mktemp)
echo "Downloading $url"
curl -fsSL "$url" -o "$tmp"
chmod +x "$tmp"
mkdir -p "$dir"
mv "$tmp" "$dir/inbox"
echo "Installed $dir/inbox"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "Add it to your PATH:  export PATH=\"$dir:\$PATH\"" ;;
esac
"$dir/inbox" --version