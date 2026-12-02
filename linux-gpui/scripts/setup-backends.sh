#!/usr/bin/env bash
# Set up everything the C/Rust backends need beyond cargo:
#   - the IronRDP, ryll and FreeRDP submodules (patched upstream sources),
#   - the FFmpeg, dav1d, libva and OpenSSL sources FreeRDP is built against,
#   - the prebuilt LibVNC and TigerVNC libraries from the upstream release.
#
# Run once after cloning, and again after `cargo clean`.
#   ./scripts/setup-backends.sh [debug|release]
set -euo pipefail

profile="${1:-debug}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

git submodule update --init --depth 1 \
  third_party/ironrdp third_party/ryll third_party/freerdp \
  third_party/ffmpeg third_party/dav1d third_party/libva third_party/openssl
./patch.sh -n ironrdp ryll freerdp
"$root/linux-gpui/scripts/fetch-backends.sh" "$profile"
