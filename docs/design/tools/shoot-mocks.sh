#!/usr/bin/env sh
# Renders docs/design/mocks/*.html to PNG with headless Microsoft Edge (Windows). Run from the repo root.
set -eu
EDGE="${EDGE:-/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe}"
MOCKS="docs/design/mocks"
shoot() { # name width height
  out="$(cygpath -w "$PWD/$MOCKS/png/$1.png")"
  url="file:///$(cygpath -m "$PWD/$MOCKS/$2.html")"
  "$EDGE" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=2 \
    --window-size="$3,$4" --screenshot="$out" "$url" >/dev/null 2>&1
  echo "$MOCKS/png/$1.png"
}
mkdir -p "$MOCKS/png"
for m in setup-missing setup-downloading setup-token setup-ready workspace workspace-model-missing scan scan-errors settings; do
  shoot "$m" "$m" 1280 800
done
shoot workspace-min-800x560 workspace 800 560
shoot settings-full settings 1280 1240
