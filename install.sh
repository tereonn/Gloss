#!/bin/sh
# Installs gloss on Linux or macOS from the latest GitHub release:
#
#   curl -fsSL https://raw.githubusercontent.com/tereonn/Gloss/main/install.sh | sh
#
# Puts the binary in ~/.local/bin and adds that directory to PATH in the shell's startup file
# when it is not there yet. Settings, all optional:
#   GLOSS_VERSION      the release to install, e.g. v0.1.0; the latest when not set
#   GLOSS_INSTALL_DIR  where to put the binary; ~/.local/bin when not set
set -eu

REPO="tereonn/Gloss"

say() { printf '%s\n' "$*"; }
fail() {
    printf 'gloss install: %s\n' "$*" >&2
    exit 1
}

# Returns the target of the release built for this system.
target() {
    os=$(uname -s)
    arch=$(uname -m)
    # A shell run under Rosetta reports x86_64 on an Apple Silicon Mac.
    if [ "$os" = Darwin ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
        arch=arm64
    fi
    case "$os/$arch" in
        Linux/x86_64 | Linux/amd64) echo x86_64-unknown-linux-gnu ;;
        Darwin/arm64 | Darwin/aarch64) echo aarch64-apple-darwin ;;
        *)
            fail "there is no ready build for $os $arch. Build it with Rust instead:
  cargo install --locked --git https://github.com/$REPO gloss"
            ;;
    esac
}

# Returns the tag of the latest release.
latest() {
    url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest") ||
        fail "cannot reach GitHub"
    tag=${url##*/}
    case "$tag" in
        v*) echo "$tag" ;;
        *) fail "found no release of gloss" ;;
    esac
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# Returns the startup file of the user's shell, where PATH is set.
startup_file() {
    case "$(basename "${SHELL:-sh}")" in
        zsh) echo "${ZDOTDIR:-$HOME}/.zshrc" ;;
        bash)
            if [ "$(uname -s)" = Darwin ]; then
                echo "$HOME/.bash_profile"
            else
                echo "$HOME/.bashrc"
            fi
            ;;
        fish) echo "$HOME/.config/fish/conf.d/gloss.fish" ;;
        *) echo "$HOME/.profile" ;;
    esac
}

# Adds `dir` to PATH in the shell's startup file, unless PATH or the file has it already.
add_to_path() {
    dir=$1
    case ":$PATH:" in
        *":$dir:"*) return ;;
    esac
    file=$(startup_file)
    if [ -f "$file" ] && grep -qF "$dir" "$file"; then
        say "Open a new terminal to have $dir in PATH."
        return
    fi
    mkdir -p "$(dirname "$file")"
    case "$file" in
        *.fish) line="fish_add_path \"$dir\"" ;;
        *) line="export PATH=\"$dir:\$PATH\"" ;;
    esac
    printf '\n# Added by the gloss installer.\n%s\n' "$line" >>"$file"
    say "Added $dir to PATH in $file; open a new terminal to use gloss."
}

main() {
    command -v curl >/dev/null 2>&1 || fail "curl is needed"
    command -v tar >/dev/null 2>&1 || fail "tar is needed"

    target=$(target)
    version=${GLOSS_VERSION:-$(latest)}
    dir=${GLOSS_INSTALL_DIR:-$HOME/.local/bin}
    archive="gloss-$version-$target.tar.gz"
    url="https://github.com/$REPO/releases/download/$version/$archive"

    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT

    say "Downloading gloss $version for $target"
    curl -fsSL -o "$tmp/$archive" "$url" || fail "cannot download $url"
    curl -fsSL -o "$tmp/$archive.sha256" "$url.sha256" || fail "cannot download $url.sha256"

    expected=$(cut -d ' ' -f 1 <"$tmp/$archive.sha256")
    [ "$(sha256 "$tmp/$archive")" = "$expected" ] || fail "the download is damaged: its SHA-256 does not match"

    tar -xzf "$tmp/$archive" -C "$tmp"
    mkdir -p "$dir"
    # Replaced in one step, so a running gloss keeps its own file.
    cp "$tmp/gloss" "$dir/.gloss.new"
    chmod 755 "$dir/.gloss.new"
    mv -f "$dir/.gloss.new" "$dir/gloss"
    say "Installed $dir/gloss"

    if ! "$dir/gloss" --version >/dev/null 2>&1; then
        say "Warning: $dir/gloss does not start on this system. Build it with Rust instead:"
        say "  cargo install --locked --git https://github.com/$REPO gloss"
    fi

    add_to_path "$dir"
}

main
