#!/bin/sh
# emi installer: downloads the source, compiles it, installs the binary and
# puts it on your PATH.
#
#   curl -fsSL https://raw.githubusercontent.com/locodarwin/emi/main/install.sh | sh
#
# Options go after "sh -s --":
#
#   curl -fsSL .../install.sh | sh -s -- --prefix /opt/tools
#
# What it touches: a temporary directory, removed at the end; the binary, in
# ~/.local/bin (/usr/local/bin when run as root); and, only if that directory
# isn't on your PATH yet, one line in your shell's startup file. A machine with
# no Rust, or one too old, gets a copy of it in the temporary directory. It
# never runs sudo. Running it again updates to the newest source.

set -eu

NAME=emi
TITLE=emi
REPO=locodarwin/emi
SYSTEMS="Linux"
# The oldest Rust that compiles it: 1.RUST_MIN.
RUST_MIN=88

say()  { printf '%s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die()  { printf 'error: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

usage() {
  cat <<USAGE
$TITLE installer

Usage: install.sh [options]

  --prefix DIR   install to DIR/bin (default: ~/.local, or /usr/local as root)
  --ref REF      build this branch, tag or commit (default: main)
  --no-path      leave the shell startup files alone
  -h, --help     show this help
USAGE
}

# The command that installs a compiler and tar on this machine.
tools_hint() {
  if   have apt-get; then say "sudo apt-get update && sudo apt-get install -y gcc libc6-dev tar gzip"
  elif have dnf;     then say "sudo dnf install -y gcc tar gzip"
  elif have yum;     then say "sudo yum install -y gcc tar gzip"
  elif have pacman;  then say "sudo pacman -S --needed gcc tar gzip"
  elif have zypper;  then say "sudo zypper install -y gcc tar gzip"
  elif have apk;     then say "sudo apk add gcc musl-dev tar gzip"
  elif have xbps-install; then say "sudo xbps-install -S gcc tar gzip"
  elif [ "$(uname -s)" = Darwin ]; then say "xcode-select --install"
  else return 1
  fi
}

need_tools() {
  hint=$(tools_hint) || die "$1. Install a C compiler, tar and gzip, then run this again."
  # Already root, as in a container: there may be no sudo to call.
  if [ "$(id -u)" -eq 0 ]; then
    hint=$(say "$hint" | sed 's/sudo //g')
  fi
  die "$1. Install what's missing, then run this again:

  $hint
"
}

fetch() {
  if have curl; then
    curl -fsSL -o "$2" "$1"
  elif have wget; then
    wget -q -O "$2" "$1"
  else
    die "curl or wget is needed to download the source"
  fi
}

# The source of $REF, to file $1. A private repository answers the plain
# download as if it weren't there, so one that fails is asked for again through
# the GitHub CLI, where there is one signed in.
fetch_source() {
  fetch "https://github.com/$REPO/archive/$REF.tar.gz" "$1" 2>"$TMP/fetch.log" && return 0
  if have gh && gh auth status >/dev/null 2>&1; then
    gh api "repos/$REPO/tarball/$REF" >"$1" 2>>"$TMP/fetch.log" && return 0
  fi
  cat "$TMP/fetch.log" >&2
  return 1
}

# Whether the cargo on PATH is new enough.
rust_is_new_enough() {
  have cargo && have rustc || return 1
  v=$(rustc --version 2>/dev/null) || return 1
  v=${v#rustc }
  major=${v%%.*}
  minor=${v#*.}
  minor=${minor%%.*}
  case $major$minor in '' | *[!0-9]*) return 1 ;; esac
  [ "$major" -gt 1 ] || [ "$minor" -ge "$RUST_MIN" ]
}

# Rust in the temporary directory, from its own installer. Nothing of it
# outlives this script.
get_rust() {
  say "No Rust 1.$RUST_MIN or newer here: downloading a temporary copy (about 200 MB)..."
  RUSTUP_HOME=$TMP/rustup
  CARGO_HOME=$TMP/cargo
  export RUSTUP_HOME CARGO_HOME
  unset RUSTUP_TOOLCHAIN
  fetch https://sh.rustup.rs "$TMP/rustup.sh" || die "couldn't download Rust from https://sh.rustup.rs"
  sh "$TMP/rustup.sh" -y -q --no-modify-path --profile minimal \
    --default-toolchain stable >"$TMP/rustup.log" 2>&1 || {
    cat "$TMP/rustup.log" >&2
    die "couldn't set up Rust. Install it from https://rustup.rs, then run this again."
  }
  PATH=$CARGO_HOME/bin:$PATH
}

# Add line $2 to startup file $1 unless it is already there.
add_line() {
  if [ -f "$1" ] && grep -qxF -- "$2" "$1"; then
    return 0
  fi
  mkdir -p "$(dirname "$1")" 2>/dev/null || return 1
  # The blank line also ends a last line that has no newline.
  { printf '\n# Added by the %s installer\n%s\n' "$NAME" "$2" >>"$1"; } 2>/dev/null || return 1
  say "Added $BINDIR to PATH in $1"
}

# Put $BINDIR on the PATH of new shells.
set_path() {
  # Written as $HOME where possible, so the line suits a shared dotfile and
  # Olly and Molly recognize each other's.
  # shellcheck disable=SC2016 # $HOME is for the startup file to expand
  case $BINDIR in
    "$HOME"/.local/bin) dir='$HOME/.local/bin' ;;
    *)                  dir=$BINDIR ;;
  esac
  now="export PATH=\"$dir:\$PATH\""
  line="case \":\$PATH:\" in *\":$dir:\"*) ;; *) $now ;; esac"
  when="New terminals will find $NAME."

  shell=$(basename "${SHELL:-sh}")
  ok=yes
  if [ "$EDIT_PATH" = no ]; then
    ok=no
  else
    case $shell in
      bash)
        add_line "$HOME/.bashrc" "$line" || ok=no
        # A login shell reads only the first of these, which usually, but not
        # always, goes on to read .bashrc.
        login=$HOME/.profile
        for f in "$HOME/.bash_profile" "$HOME/.bash_login"; do
          if [ -f "$f" ]; then login=$f; break; fi
        done
        if ! { [ -f "$login" ] && grep -q bashrc "$login"; }; then
          add_line "$login" "$line" || ok=no
        fi
        ;;
      zsh)
        add_line "${ZDOTDIR:-$HOME}/.zshrc" "$line" || ok=no
        ;;
      fish)
        add_line "${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish" \
          "contains -- \"$dir\" \$PATH; or set -gx PATH \"$dir\" \$PATH" || ok=no
        now="set -gx PATH \"$dir\" \$PATH"
        ;;
      *)
        add_line "$HOME/.profile" "$line" || ok=no
        when="Your shell will find $NAME the next time you log in."
        ;;
    esac
  fi

  say ""
  if [ "$ok" = yes ]; then
    say "$when To use it in this terminal, run:"
  else
    [ "$EDIT_PATH" = no ] || warn "couldn't write your shell's startup file"
    say "$BINDIR is not on your PATH. Add this to your shell's startup file:"
  fi
  say ""
  say "  $now"
}

main() {
  PREFIX=
  REF=main
  EDIT_PATH=yes
  while [ $# -gt 0 ]; do
    case $1 in
      --prefix)   [ $# -ge 2 ] || die "--prefix needs a directory"; PREFIX=$2; shift ;;
      --prefix=*) PREFIX=${1#*=} ;;
      --ref)      [ $# -ge 2 ] || die "--ref needs a branch, tag or commit"; REF=$2; shift ;;
      --ref=*)    REF=${1#*=} ;;
      --no-path)  EDIT_PATH=no ;;
      -h|--help)  usage; exit 0 ;;
      *)          usage >&2; die "unknown option: $1" ;;
    esac
    shift
  done

  system=$(uname -s)
  case " $SYSTEMS " in
    *" $system "*) ;;
    *) die "$TITLE doesn't support $system" ;;
  esac

  [ -n "${HOME:-}" ] || die "HOME is not set"
  if [ -z "$PREFIX" ]; then
    if [ "$(id -u)" -eq 0 ]; then PREFIX=/usr/local; else PREFIX=$HOME/.local; fi
  fi
  case $PREFIX in
    *[:\$\"\`\\]*) die "--prefix can't contain any of : \$ \" \` \\" ;;
    /*) ;;
    *)  die "--prefix needs an absolute path, not '$PREFIX'" ;;
  esac
  BINDIR=${PREFIX%/}/bin

  # Everything that can be checked is, before anything is downloaded.
  if ! have tar || ! have gzip; then
    need_tools "tar and gzip are needed to unpack the source"
  fi
  # Rust links through cc, by that name.
  have cc || need_tools "no C compiler was found"

  # Not /tmp, which is often memory: a build and a Rust can take 1.5 GB.
  base=/var/tmp
  [ -d "$base" ] && [ -w "$base" ] || base=/tmp
  TMP=$(mktemp -d "${TMPDIR:-$base}/$NAME-install.XXXXXX") || die "couldn't make a temporary directory"
  trap 'rm -rf "$TMP"' EXIT
  trap 'exit 1' HUP INT TERM

  # A compiler with no C library headers is a common half-installed state.
  printf '#include <stdio.h>\nint main(void) { return puts("ok") < 0; }\n' >"$TMP/probe.c"
  cc "$TMP/probe.c" -o "$TMP/probe" >/dev/null 2>&1 ||
    need_tools "the C compiler can't build a program"

  mkdir -p "$BINDIR" 2>/dev/null || :
  [ -w "$BINDIR" ] || die "can't write to $BINDIR. Choose another place with --prefix DIR."

  say "Downloading $TITLE ($REF)..."
  fetch_source "$TMP/source.tar.gz" ||
    die "couldn't download $REF from https://github.com/$REPO"
  mkdir "$TMP/source"
  tar -xzf "$TMP/source.tar.gz" -C "$TMP/source" || die "couldn't unpack the source"
  # The archive holds one directory, named after the repository and the ref.
  set -- "$TMP"/source/*/
  [ -f "$1/Cargo.toml" ] || die "the download isn't $TITLE's source"
  src=$1

  rust_is_new_enough || get_rust
  say "Compiling, which takes a minute or two..."
  if ! (cd "$src" && CARGO_TARGET_DIR="$TMP/target" cargo build --release --locked) >"$TMP/build.log" 2>&1; then
    cat "$TMP/build.log" >&2
    die "the build failed; the output is above"
  fi
  built=$TMP/target/release/$NAME
  version=$("$built" --version) || die "the new binary doesn't run"

  # Into place in one step, so that a running emi is no obstacle.
  new=$BINDIR/.$NAME.new.$$
  { cp "$built" "$new" && chmod 755 "$new" && mv -f "$new" "$BINDIR/$NAME"; } || {
    rm -f "$new"
    die "couldn't install to $BINDIR"
  }
  say "Installed $version to $BINDIR/$NAME"

  # Under sudo, neither PATH nor HOME says anything about the person's own shell.
  if [ "$(id -u)" -eq 0 ] && [ -n "${SUDO_USER:-}" ]; then
    say ""
    say "Run it with: $NAME (if that isn't found, add $BINDIR to your PATH)"
    return 0
  fi

  case ":$PATH:" in
    *":$BINDIR:"*)
      found=$(command -v "$NAME" || :)
      if [ "$found" != "$BINDIR/$NAME" ] && [ -n "$found" ]; then
        warn "another $NAME comes first on your PATH: $found"
      fi
      say ""
      say "Run it with: $NAME"
      ;;
    *) set_path ;;
  esac
}

# Last, so a download that was cut short runs nothing.
main "$@"
