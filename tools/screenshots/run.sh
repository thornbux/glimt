#!/bin/sh
# Screenshots for the README and the website: builds this checkout (or NEW) in Docker, as the
# release tests do, and runs shots.sh under the same virtual X display, with generated pictures
# only. The pictures land in docs/screenshots/; compare them with git diff before committing.
#
#   tools/screenshots/run.sh [NEW]      NEW: a git ref, default HEAD
set -e
cd "$(git rev-parse --show-toplevel)"
new=${1:-HEAD}
work=${XDG_CACHE_HOME:-$HOME/.cache}/glimt-screenshots
rm -rf "$work"
mkdir -p "$work/new" "$work/out"
git archive "$new" | tar -xm -C "$work/new"
# The tests of NEW as committed, not the working tree's, so a run checks that commit only.
cp "$work/new/tools/release-tests/tests.sh" "$work/new/tools/screenshots/shots.sh" "$work/"
# /home/you holds the pictures, as the tests run without the right to make a folder in /home.
docker run --rm --shm-size=1g --tmpfs /home/you:mode=1777 -e SHOTS=1 -v "$work:/t" \
    -v glimt-target:/work-target -v glimt-cargo:/usr/local/cargo/registry \
    rust:1 bash /t/tests.sh
# The shots are at scale 2, and as full-colour PNGs they took 4-6 MB each (100 MB in all), which
# every retake adds to git's history again. pngquant (Debian's, in a container of its own) makes
# them 256-colour PNGs with dithering: a fraction of the size, and alike on the screen. A shot it
# cannot make within the quality is kept as it was.
docker run --rm -v "$work/out:/out" debian:stable-slim sh -c '
    apt-get update -qq >/dev/null && apt-get install -y -qq pngquant >/dev/null || exit 1
    for f in /out/*.png; do
        pngquant --quality=70-95 --speed 1 --strip --force --ext .png "$f" || echo "pngquant kept $f"
    done'
n=0
for f in "$work"/out/*.png; do
    case ${f##*/} in x-*) continue ;; esac
    cp "$f" docs/screenshots/
    n=$((n + 1))
done
echo "screenshots in docs/screenshots: $n"
