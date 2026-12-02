#!/bin/bash
# Builds the static site into build/. Requires curl for the webfont.
set -euo pipefail
cd "$(dirname "$0")"

die() {
    echo "$@" >&2
    exit 1
}

rm -rf build
mkdir build
cp index.html build/index.html
cp zh.html build/zh.html
cp style.css build/style.css

ua='Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36'

font() {
    css=$(set -e; curl -fsS -A "$ua" "https://fonts.googleapis.com/css2?family=$1&display=swap")
    url=$(set -e; awk '/\/\* latin \*\//{f=1} f && /src: url\(/{sub(/.*url\(/, ""); sub(/\).*/, ""); print; exit}' <<<"$css")
    test -n "$url" || die "no latin subset in the google fonts css for $1"
    curl -fsS -o "$2" "$url"
    echo "$2"
}
font 'Roboto:wght@400..700' build/roboto.woff2

icon=../linux/metadata/icon.png
test -f "$icon" || die "missing $icon"
cp "$icon" build/icon.png

echo "built website/build"
