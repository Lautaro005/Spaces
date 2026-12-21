#!/bin/sh
# Spaces installer for macOS and Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.sh | sh
#
# Options (after `sh -s --`)
#   --user        macOS: install into ~/Applications instead of /Applications
#   --build       build from source instead of downloading a release (needs git, node, cargo)
#   --restart     open the app when done, also if the update fails (used by the in-app update button)
#   --wait-pid N  close the running app (process N) only after the download, and wait until it is gone
#   --uninstall   remove Spaces (your spaces folder and ~/.spaces stay)
#
# What it does
#   macOS  /Applications/Spaces.app (or ~/Applications) + `spaces` command
#   Linux  ~/.local/opt/spaces/Spaces.AppImage + spaces-bridge + app menu entry + `spaces` command
#          (spaces run isolated with bubblewrap: install it with your package manager)
set -eu

REPO="${SPACES_REPO:-Lautaro005/Spaces}"
BRANCH="${SPACES_BRANCH:-main}"
BIN_DIR="${SPACES_BIN_DIR:-$HOME/.local/bin}"
APP_NAME="Spaces"
OS="$(uname -s)"
ARCH="$(uname -m)"
USER_ONLY=0
BUILD=0
RESTART="${SPACES_RESTART:-0}"
UNINSTALL=0
WAIT_PID="${SPACES_WAIT_PID:-}"
OB_HOME="${SPACES_HOME:-$HOME/.spaces}"

c_ink='\033[1m'; c_gold='\033[38;2;194;65;12m'; c_ok='\033[38;2;63;98;18m'; c_dim='\033[2m'; c_off='\033[0m'
say()  { printf "${c_gold}▸${c_off} %s\n" "$1"; }
ok()   { printf "${c_ok}✓${c_off} %s\n" "$1"; }
fail() { printf '\033[1;31merror:\033[0m %s\n' "$1" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || fail "$1 is required"; }

while [ $# -gt 0 ]; do
  case "$1" in
    --user) USER_ONLY=1 ;;
    --build) BUILD=1 ;;
    --restart) RESTART=1 ;;
    --wait-pid) shift; WAIT_PID="${1:-}" ;;
    --uninstall) UNINSTALL=1 ;;
    -h|--help) sed -n '2,17p' "$0" 2>/dev/null || true; exit 0 ;;
    *) fail "unknown option: $1" ;;
  esac
  shift
done

case "$OS" in
  Darwin)
    if [ "$USER_ONLY" = 0 ] && [ -w /Applications ]; then APP_DIR="/Applications"; else APP_DIR="$HOME/Applications"; fi
    APP="$APP_DIR/$APP_NAME.app"
    ;;
  Linux)
    APP_DIR="$HOME/.local/opt/spaces"
    APP="$APP_DIR/Spaces.AppImage"
    BRIDGE="$APP_DIR/spaces-bridge"
    DESKTOP_FILE="$HOME/.local/share/applications/spaces.desktop"
    ICON="$HOME/.local/share/icons/hicolor/512x512/apps/spaces.png"
    ;;
  *) fail "this script supports macOS and Linux. On Windows run: irm https://raw.githubusercontent.com/$REPO/main/install.ps1 | iex" ;;
esac

if [ "$UNINSTALL" = 1 ]; then
  say "Removing $APP_NAME"
  curl -fsS -m 3 -X POST -H "X-Spaces: 1" "http://127.0.0.1:$(cat "$OB_HOME/port" 2>/dev/null || echo 47990)/api/quit" >/dev/null 2>&1 || true
  pkill -x spaces 2>/dev/null || true
  rm -rf "/Applications/$APP_NAME.app" "$HOME/Applications/$APP_NAME.app" 2>/dev/null || true
  rm -f "$BIN_DIR/spaces"
  if [ "$OS" = "Linux" ]; then rm -rf "$APP_DIR" "$DESKTOP_FILE" "$ICON"; fi
  ok "Done. Your spaces were not touched; settings stay in ~/.spaces (delete it to start fresh)."
  exit 0
fi

printf "\n  ${c_ink}Spaces${c_off} ${c_dim}— your local AI mini apps${c_off}\n\n"
need curl

TMP="$(mktemp -d)"
LAUNCHED=0
DONE=0
STOPPED=0
TAG=""

# Tells the reopened app how the update went (Settings → About shows it once).
result() { # $1 = ok|error, $2 = message
  if [ "$RESTART" = 1 ] || [ -n "$WAIT_PID" ]; then
    mkdir -p "$OB_HOME" 2>/dev/null || true
    msg="$(printf '%s' "$2" | tr '"\\' "''" | tr -d '\n')"
    printf '{"ok": %s, "version": "%s", "message": "%s", "at": %s}\n' \
      "$([ "$1" = ok ] && echo true || echo false)" "$(printf '%s' "$TAG" | sed 's/^v//')" "$msg" "$(date +%s)" \
      > "$OB_HOME/update-result.json" 2>/dev/null || true
  fi
}

launch() {
  [ "$LAUNCHED" = 1 ] && return 0
  LAUNCHED=1
  [ -n "${SPACES_NO_OPEN:-}" ] && return 0
  if [ "$OS" = "Darwin" ]; then
    [ -d "$APP" ] && open "$APP" >/dev/null 2>&1 || true
  elif [ -x "$APP" ]; then
    if [ -x "$BIN_DIR/spaces" ]; then
      ( cd / && nohup "$BIN_DIR/spaces" >/dev/null 2>&1 & ) || true
    else
      ( cd / && nohup "$APP" >/dev/null 2>&1 & ) || true
    fi
  fi
}

cleanup() {
  code=$?
  if [ -n "${MNT:-}" ]; then hdiutil detach "$MNT" -quiet >/dev/null 2>&1 || true; fi
  rm -rf "$TMP"
  # The in-app update closed the app: open it again whatever happened (the new version, or the
  # old one if the update failed), so it never just disappears.
  if [ "$DONE" = 0 ] && [ "$STOPPED" = 1 ]; then
    result error "the update stopped (code $code); see $OB_HOME/update.log"
    [ "$RESTART" = 1 ] && launch
  fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

# Closes the running app and waits until it is really gone: a process that is still exiting
# would keep the single-instance lock and the new one would just focus it and quit.
stop_app() {
  STOPPED=1
  if [ -n "$WAIT_PID" ] && kill -0 "$WAIT_PID" 2>/dev/null; then
    kill -TERM "$WAIT_PID" 2>/dev/null || true
    i=0
    while kill -0 "$WAIT_PID" 2>/dev/null && [ $i -lt 50 ]; do sleep 0.2; i=$((i + 1)); done
    kill -KILL "$WAIT_PID" 2>/dev/null || true
  fi
  # Asks Spaces to stop its spaces first (POST /api/quit), then makes sure it is gone.
  for p in "$(cat "$OB_HOME/port" 2>/dev/null || true)" 47990; do
    [ -n "$p" ] && curl -fsS -m 3 -X POST -H "X-Spaces: 1" "http://127.0.0.1:$p/api/quit" >/dev/null 2>&1 || true
  done
  pkill -x spaces 2>/dev/null || true
  i=0
  while pgrep -x spaces >/dev/null 2>&1 && [ $i -lt 50 ]; do sleep 0.2; i=$((i + 1)); done
  pkill -9 -x spaces 2>/dev/null || true
  sleep 0.5
}

install_bundle_mac() { # $1 = folder that contains Spaces.app
  [ -d "$1/$APP_NAME.app" ] || fail "unexpected download contents"
  mkdir -p "$APP_DIR"
  # Copy next to the old one first, then swap: if macOS refuses to replace the app, the old
  # one is still whole and opens again.
  NEW="$APP_DIR/.$APP_NAME.app.new"
  rm -rf "$NEW"
  ditto "$1/$APP_NAME.app" "$NEW" 2>/dev/null || cp -R "$1/$APP_NAME.app" "$NEW" || fail "could not copy the app to $APP_DIR"
  xattr -dr com.apple.quarantine "$NEW" 2>/dev/null || true
  stop_app
  if [ -d "$APP" ]; then
    if ! mv "$APP" "$TMP/old.app" 2>/dev/null; then
      rm -rf "$NEW"
      fail "macOS did not let the installer replace $APP. Allow it in System Settings → Privacy & Security → App Management, or run: spaces update"
    fi
  fi
  if ! mv "$NEW" "$APP"; then
    mv "$TMP/old.app" "$APP" 2>/dev/null || true
    fail "could not put the new app in $APP"
  fi
}

install_appimage() { # $1 = the downloaded AppImage
  mkdir -p "$APP_DIR"
  cp "$1" "$APP.new" || fail "could not write $APP_DIR"
  chmod +x "$APP.new"
  stop_app
  mv -f "$APP.new" "$APP" || fail "could not replace $APP"
}

# Checks a download against the release's SHA256SUMS.txt. A mismatch, or a missing entry, stops
# the install.
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1
  else echo ""
  fi
}
verify_download() { # $1 = asset URL, $2 = downloaded file
  SUMS_URL="$(printf '%s\n' "$URLS" | grep '/SHA256SUMS\.txt$' | head -n1)"
  [ -n "$SUMS_URL" ] || fail "this release has no SHA256SUMS.txt: not installing it"
  curl -fsSL "$SUMS_URL" -o "$TMP/SHA256SUMS.txt" || fail "could not download SHA256SUMS.txt"
  name="$(basename "$1")"
  want="$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1; exit }' "$TMP/SHA256SUMS.txt")"
  [ -n "$want" ] || fail "SHA256SUMS.txt has no entry for $name"
  got="$(sha256_of "$2")"
  [ -n "$got" ] || fail "sha256sum or shasum is needed to check the download"
  [ "$got" = "$want" ] || fail "the download does not match its SHA256 ($name): not installing it"
  ok "Checksum verified ($name)"
}

if [ "$BUILD" = 1 ]; then
  need git; need node; need npm; need cargo
  say "Building from source ($REPO@$BRANCH) — this takes a few minutes"
  git clone --depth 1 --branch "$BRANCH" "https://github.com/$REPO.git" "$TMP/src" >/dev/null 2>&1 || fail "could not clone $REPO"
  (cd "$TMP/src/apps/desktop" && npm ci --silent) || fail "npm ci failed"
  if [ "$OS" = "Darwin" ]; then
    # Signed ad hoc, so macOS can remember what you allow.
    (cd "$TMP/src/apps/desktop" && APPLE_SIGNING_IDENTITY=- npx tauri build --bundles app) || fail "build failed"
    install_bundle_mac "$TMP/src/target/release/bundle/macos"
  else
    (cd "$TMP/src/apps/desktop" && npx tauri build --bundles appimage) || fail "build failed"
    install_appimage "$(ls "$TMP"/src/target/release/bundle/appimage/*.AppImage | head -n1)"
    (cd "$TMP/src" && cargo build --release -p spaces-core --bin spaces-bridge) || fail "bridge build failed"
    install -m 755 "$TMP/src/target/release/spaces-bridge" "$BRIDGE"
  fi
  TAG="source ($BRANCH)"
else
  say "Looking up the latest release"
  JSON="$(curl -fsSL -H 'Accept: application/vnd.github+json' "https://api.github.com/repos/$REPO/releases/latest")" \
    || fail "no release found for $REPO yet. Build it instead: add -s -- --build"
  TAG="$(printf '%s' "$JSON" | grep -o '"tag_name": *"[^"]*"' | head -n1 | sed 's/.*"\([^"]*\)"$/\1/')"
  URLS="$(printf '%s' "$JSON" | grep -o '"browser_download_url": *"[^"]*"' | sed 's/.*"\(https[^"]*\)"$/\1/')"
  if [ "$OS" = "Darwin" ]; then
    URL="$(printf '%s\n' "$URLS" | grep '\.dmg$' | head -n1)"
  else
    case "$ARCH" in x86_64|amd64) ;; *) fail "no Linux build for $ARCH yet; use --build" ;; esac
    URL="$(printf '%s\n' "$URLS" | grep -i 'amd64\.AppImage$' | head -n1)"
  fi
  [ -n "$URL" ] || fail "release $TAG has no download for $OS yet; use --build"
  say "Downloading $APP_NAME $TAG"
  curl -fL --progress-bar "$URL" -o "$TMP/download" || fail "download failed"
  verify_download "$URL" "$TMP/download"
  if [ "$OS" = "Darwin" ]; then
    MNT="$TMP/mnt"
    mkdir -p "$MNT"
    hdiutil attach "$TMP/download" -nobrowse -readonly -mountpoint "$MNT" -quiet || fail "could not open the disk image"
    install_bundle_mac "$MNT"
    hdiutil detach "$MNT" -quiet >/dev/null 2>&1 || true
    MNT=""
  else
    install_appimage "$TMP/download"
    # The part of Spaces that runs inside each sandbox, without the app's GUI libraries.
    BURL="$(printf '%s\n' "$URLS" | grep 'spaces-bridge-linux-x86_64$' | head -n1)"
    [ -n "$BURL" ] || fail "release $TAG has no spaces-bridge for Linux"
    curl -fsSL "$BURL" -o "$TMP/bridge" || fail "could not download spaces-bridge"
    verify_download "$BURL" "$TMP/bridge"
    install -m 755 "$TMP/bridge" "$BRIDGE"
  fi
fi

mkdir -p "$BIN_DIR"
if [ "$OS" = "Darwin" ]; then
  cat > "$BIN_DIR/spaces" <<WRAP
#!/bin/sh
# Installed by the Spaces installer (github.com/$REPO)
case "\${1:-}" in
  ""|start) exec open "$APP" ;;
  *) exec "$APP/Contents/MacOS/spaces" "\$@" ;;
esac
WRAP
else
  cat > "$BIN_DIR/spaces" <<WRAP
#!/bin/sh
# Installed by the Spaces installer (github.com/$REPO)
APP="$APP"
export SPACES_BRIDGE="$BRIDGE"
if ! { [ -e /dev/fuse ] && { ldconfig -p 2>/dev/null | grep -q 'libfuse\.so\.2'; }; }; then
  export APPIMAGE_EXTRACT_AND_RUN=1
fi
case "\${1:-}" in
  ""|start) nohup "\$APP" >/dev/null 2>&1 & exit 0 ;;
  *) exec "\$APP" "\$@" ;;
esac
WRAP
  mkdir -p "$(dirname "$DESKTOP_FILE")" "$(dirname "$ICON")"
  curl -fsSL "https://raw.githubusercontent.com/$REPO/main/apps/desktop/src-tauri/icons/icon.png" -o "$ICON" 2>/dev/null || true
  cat > "$DESKTOP_FILE" <<ENTRY
[Desktop Entry]
Type=Application
Name=Spaces
Comment=Your local AI mini apps
Exec=$BIN_DIR/spaces
Icon=spaces
Categories=Development;Utility;
Terminal=false
StartupWMClass=Spaces
ENTRY
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$(dirname "$DESKTOP_FILE")" >/dev/null 2>&1 || true
fi
chmod +x "$BIN_DIR/spaces"
ok "Installed $APP_NAME $TAG → $APP"

case ":$PATH:" in
  *":$BIN_DIR:"*) ok "Open it from your apps or run: spaces" ;;
  *)
    say "Add $BIN_DIR to your PATH to use the spaces command:"
    printf '    echo '\''export PATH="%s:$PATH"'\'' >> ~/.%src && exec $SHELL\n' "$BIN_DIR" "$(basename "${SHELL:-sh}")"
    ;;
esac
if [ "$OS" = "Linux" ] && ! command -v bwrap >/dev/null 2>&1; then
  say "Spaces isolates each space with bubblewrap, which is not installed. Install it with:"
  printf '    sudo apt install bubblewrap   # or: sudo dnf install bubblewrap / sudo pacman -S bubblewrap\n'
fi
DONE=1
result ok "installed $TAG"
# macOS always opens the app after installing; Linux only when asked (the in-app update).
if [ "$OS" = "Darwin" ] || [ "$RESTART" = 1 ]; then launch; fi
