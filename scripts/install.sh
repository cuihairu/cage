#!/bin/sh
# Cage one-shot install (Linux / macOS): downloads the binary over an
# anonymous direct link from the rolling nightly Release (no Actions
# artifacts, no token of any kind), verifies SHA256 and installs it into
# ~/.local/bin (overridable via CAGE_INSTALL_DIR). Windows uses install.ps1.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/cuihairu/cage/main/scripts/install.sh | sh
#   ./install.sh                # install the latest nightly (adds the install dir to PATH by default)
#   ./install.sh --no-path      # do not touch PATH, only print how to add it manually
#   ./install.sh --path         # legacy spelling (writing PATH is now the default)
#   ./install.sh v0.1.0         # install a given Release tag (that tag's Release must carry the platform asset)
#   ./install.sh --uninstall    # uninstall
#
# Requires: curl or wget; sha256sum or shasum; tar + gzip.

set -eu

REPO="${CAGE_REPO:-cuihairu/cage}"
TAG=""
INSTALL_DIR="${CAGE_INSTALL_DIR:-$HOME/.local/bin}"
AUTO_PATH=1
UNINSTALL=0

# Argument handling: the first non-flag argument is the Release tag (default nightly)
for arg in "$@"; do
  case "$arg" in
    --uninstall) UNINSTALL=1 ;;
    --path) AUTO_PATH=1 ;;   # legacy spelling: writing PATH is now the default
    --no-path) AUTO_PATH=0 ;;
    -h|--help)
      sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    --*) echo "install.sh: unknown option: $arg" >&2; exit 1 ;;
    *)
      if [ -n "$TAG" ]; then
        echo "install.sh: multiple versions given ('$TAG' and '$arg')" >&2
        exit 1
      fi
      TAG="$arg"
      ;;
  esac
done
[ -n "$TAG" ] || TAG=nightly

BIN_NAME=cage
INSTALL_DIR="${INSTALL_DIR%/}"

uninstall() {
  if [ -f "$INSTALL_DIR/$BIN_NAME" ]; then
    rm -f "$INSTALL_DIR/$BIN_NAME"
    echo "removed $INSTALL_DIR/$BIN_NAME"
  else
    echo "install.sh: $INSTALL_DIR/$BIN_NAME not found (nothing to uninstall)" >&2
    exit 1
  fi
  echo '若安装目录已不在使用，可从 shell profile 移除对应的 PATH 行。'
}

if [ "$UNINSTALL" = 1 ]; then
  uninstall
  exit 0
fi

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=macos ;;
  MINGW*|MSYS*|CYGWIN*)
    echo 'install.sh: Windows 请使用 install.ps1（PowerShell）' >&2
    exit 1
    ;;
  *) echo "install.sh: unsupported OS: $(uname -s)" >&2; exit 1 ;;
esac

case "$(uname -m)" in
  x86_64|amd64) arch=x86_64 ;;
  aarch64|arm64) arch=aarch64 ;;
  *) echo "install.sh: unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac

ASSET="$BIN_NAME-$TAG-$os-$arch.tar.gz"
BASE_URL="https://github.com/$REPO/releases/download/$TAG"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

fetch() {
  # fetch <url> <outfile>: curl first, wget fallback, anonymous direct link
  if command -v curl >/dev/null 2>&1; then
    curl -fSL --retry 3 --proto '=https' -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    echo 'install.sh: 需要 curl 或 wget 之一（安装后重试）' >&2
    exit 1
  fi
}

hash_of() {
  # hash_of <file>: cross-platform sha256 (GNU sha256sum / BSD shasum / busybox)
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    echo 'install.sh: 需要 sha256sum 或 shasum 之一（校验用）' >&2
    exit 1
  fi
}

echo "下载 $ASSET ..."
fetch "$BASE_URL/$ASSET" "$TMP/$ASSET"
fetch "$BASE_URL/SHA256SUMS" "$TMP/SHA256SUMS"

expected="$(sed -n "s/^SHA256 ($ASSET) = \([0-9a-fA-F]\{64\}\)\$/\1/p" "$TMP/SHA256SUMS")"
if [ -z "$expected" ]; then
  echo "install.sh: SHA256SUMS 中找不到 $ASSET（该 Release 缺此平台资产或校验单不完整）" >&2
  exit 1
fi
actual="$(hash_of "$TMP/$ASSET")"
if [ "$actual" != "$(echo "$expected" | tr 'A-F' 'a-f')" ]; then
  echo "install.sh: SHA256 校验失败" >&2
  echo "  期望: $expected" >&2
  echo "  实际: $actual" >&2
  exit 1
fi
echo "SHA256 校验通过"

tar xzf "$TMP/$ASSET" -C "$TMP"
mkdir -p "$INSTALL_DIR"
mv "$TMP/$BIN_NAME" "$INSTALL_DIR/$BIN_NAME"
chmod +x "$INSTALL_DIR/$BIN_NAME"

# add_path_line <profile>: idempotently write the install dir into a shell
# profile (running twice leaves a single line).
# Backs up to <profile>.bak-<date> before writing; a write failure is spelled
# out explicitly, never silently skipped.
add_path_line() {
  local line profile bak
  profile="$1"
  line="export PATH=\"$INSTALL_DIR:\$PATH\""
  if [ -f "$profile" ] && grep -qs "PATH=.*$INSTALL_DIR" "$profile"; then
    echo "PATH 配置已存在于 $profile（跳过）"
    return 0
  fi
  if [ -f "$profile" ]; then
    bak="$profile.bak-$(date +%Y%m%d)"
    if ! cp -p "$profile" "$bak" 2>/dev/null; then
      echo "install.sh: 警告：备份 $profile 失败（$bak），继续写入" >&2
    fi
  fi
  if printf '\n# added by cage install.sh\n%s\n' "$line" 2>/dev/null >> "$profile"; then
    echo "已写入 $profile：$line"
    echo "执行 source $profile 或重开终端生效"
  else
    echo "install.sh: 警告：写入 $profile 失败，PATH 未配置。" >&2
    echo "  请手动添加：export PATH=\"$INSTALL_DIR:\$PATH\"" >&2
  fi
}

if [ "$AUTO_PATH" = 1 ]; then
  case "${SHELL:-}" in
    *zsh) profile="$HOME/.zshrc" ;;
    *bash)
      # bash login shells (ssh / bash -l / su) do not read .bashrc; only
      # interactive non-login shells do; anchor on the login profile so both
      # kinds of session get the PATH.
      if [ -f "$HOME/.bash_profile" ]; then
        profile="$HOME/.bash_profile"
      else
        profile="$HOME/.profile"
      fi
      ;;
    *) profile="$HOME/.profile" ;;
  esac
  add_path_line "$profile"
else
  case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *)
      echo
      echo "注意：未把 $INSTALL_DIR 加入 PATH（--no-path）。手动加入："
      echo "  export PATH=\"$INSTALL_DIR:\$PATH\""
      ;;
  esac
fi

echo
echo "安装完成：$INSTALL_DIR/$BIN_NAME"
"$INSTALL_DIR/$BIN_NAME" --version
