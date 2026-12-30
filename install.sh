#!/bin/sh
# Installs mshell to ~/.cargo/bin, where the key bindings and the shell functions look for it.
#
# In a clone of the repository it builds mshell first. Anywhere else it downloads the latest release.
set -eu

URL=https://github.com/martasskv5/mshell/releases/latest/download
ARCHIVE=mshell-x86_64-linux.tar.gz

fail() {
    printf 'install.sh: %s\n' "$*" >&2
    exit 1
}

main() {
    # Piped into a shell, $0 is the shell and there is nothing next to it.
    here=
    case $0 in *install.sh) here=$(cd "$(dirname "$0")" && pwd) ;; esac
    [ "$(id -u)" != 0 ] || fail "run this as your user, not as root"

    if [ -n "$here" ] && [ -f "$here/Cargo.toml" ]; then
        command -v cargo >/dev/null || fail "building needs Rust: https://rustup.rs"
        cargo install --locked --path "$here"
    else
        [ "$(uname -sm)" = "Linux x86_64" ] || fail "there is a release for x86_64 Linux only"
        tmp=$(mktemp -d)
        trap 'rm -rf "$tmp"' EXIT
        trap 'exit 1' HUP INT TERM
        for file in "$ARCHIVE" "$ARCHIVE.sha256"; do
            curl -fsSL --proto '=https' -o "$tmp/$file" "$URL/$file" || fail "could not download $file"
        done
        (cd "$tmp" && sha256sum --quiet -c "$ARCHIVE.sha256") || fail "the download is damaged"
        tar -xzf "$tmp/$ARCHIVE" -C "$tmp"
        "$tmp/mshell/mshell" --version >/dev/null || fail "mshell does not run here, update the system first"
        install -Dm755 "$tmp/mshell/mshell" "$HOME/.cargo/bin/mshell"
    fi
    echo "Installed $("$HOME/.cargo/bin/mshell" --version). To set up a fresh Arch: ~/.cargo/bin/mshell bootstrap"
}

# On the last line, so that a download cut short runs nothing.
main "$@"
