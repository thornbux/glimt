#!/bin/bash
# Makes Glimt's generated demo pictures in FOLDER, the same bytes in every run: fourteen
# landscapes with EXIF, two near copies of them for Find Duplicates, and three pictures in each
# of the subfolders City, Coast and Mountains. shots.sh makes the screenshots of these, and a test
# or a screenshot that needs more pictures makes them here. They are drawn, never anyone's own.
#
#   tools/screenshots/pictures.sh FOLDER    FOLDER: a new or empty folder
set -eu
# The EXIF below numbers the pictures in the order of a glob. The C locale gives that order on a
# desktop too, as it is the locale of the Docker image that makes the screenshots.
export LC_ALL=C
if [ $# -ne 1 ]; then
    echo "usage: $0 FOLDER (a new or empty folder for the pictures)" >&2
    exit 2
fi
for tool in convert exiftool; do
    if ! command -v "$tool" >/dev/null; then
        echo "$0: needs ImageMagick (convert) and exiftool, and $tool is not installed." >&2
        echo "On Debian or Ubuntu: apt install imagemagick libimage-exiftool-perl" >&2
        exit 1
    fi
done
mkdir -p -- "$1"
# Never over anyone's pictures: only a folder with nothing in it, hidden files too. A folder
# that cannot be listed stops here, as set -e takes the failed assignment.
contents=$(ls -A -- "$1")
if [ -n "$contents" ]; then
    echo "$0: $1 holds files already. Give a new or empty folder; nothing was written." >&2
    exit 1
fi
cd -- "$1"
mkdir City Coast Mountains
# A landscape: a sky from $2 to $3, two ridges in $4 and $5, a sun in $6, peaks shifted by $7,
# and a little grain, as a photo has: the same each time, so only views that changed differ.
land() {
    o=$7
    convert -size 1800x1200 gradient:"$2"-"$3" \
        -fill "$4" -draw "polygon 0,700 $((300+o)),430 $((560+o)),640 $((870+o)),330 $((1150+o)),620 $((1450+o)),400 1800,560 1800,1200 0,1200" \
        -fill "$5" -draw "polygon 0,900 $((450+o)),760 $((900+o)),930 $((1350+o)),800 1800,880 1800,1200 0,1200" \
        -fill "$6" -draw "circle $((1300-o)),300 $((1360-o)),300" \
        -seed 1 -attenuate 0.4 +noise Gaussian -quality 90 "$1"
}
land alpine_lake.jpg '#7ec8f0' '#d8f0ff' '#3c7a2a' '#25501c' '#ffffff' 0
land autumn_hills.jpg '#f6c27a' '#ffe9c4' '#c46a1c' '#8a4512' '#fff3c4' 120
land desert_dunes.jpg '#f2b867' '#fde2b0' '#e0913a' '#b8682a' '#fff8e0' -80
land evening_ridge.jpg '#3a2a5e' '#c0607a' '#2a2244' '#1a1530' '#ffd27a' 60
land fjord_sunrise.jpg '#f5ae6a' '#fbd7a8' '#3d5a80' '#293241' '#fff2c4' 0
land glacier_morning.jpg '#a8d8ff' '#f0f8ff' '#c8dcea' '#8aa8c0' '#ffffff' -150
land harbour_dusk.jpg '#1f3a5f' '#e07a5f' '#2b2d42' '#14141f' '#ffd166' 200
land lake_mirror.jpg '#89c2d9' '#e0f4ff' '#2a6f4e' '#1b4332' '#ffffff' -40
land misty_valley.jpg '#b8c4cc' '#eef2f4' '#7d8f99' '#5b6b73' '#f4f4f4' 90
land northern_lights.jpg '#0b1d2e' '#1f6f5c' '#14213d' '#0b0f1e' '#c8ffe0' -120
land red_cliffs.jpg '#f4a261' '#ffe5c2' '#b5452c' '#7a2a1a' '#fff1d0' 30
land summer_meadow.jpg '#8ecae6' '#e8f6ff' '#6a994e' '#386641' '#fffbe0' -60
land sunflower_field.jpg '#9ad1f5' '#e9f7ff' '#e9b824' '#4f772d' '#fffde0' 150
land sunrise_bay.jpg '#ff9e6d' '#ffd6b8' '#4a6fa5' '#1d3557' '#fff4d6' -100
# Near copies, for Find Duplicates by similarity.
convert fjord_sunrise.jpg -resize 1200x800 -modulate 103 fjord_sunrise_small.jpg
convert lake_mirror.jpg -quality 60 lake_mirror_copy.jpg
for f in harbour lights skyline; do land City/$f.jpg '#2b2d42' '#8d99ae' '#1d1e2c' '#0d0e16' '#ffd166' 40; done
for f in beach cove lighthouse; do land Coast/$f.jpg '#90e0ef' '#caf0f8' '#0077b6' '#03045e' '#ffffff' -30; done
for f in peak pass summit; do land Mountains/$f.jpg '#adb5bd' '#f8f9fa' '#495057' '#212529' '#ffffff' 10; done
# EXIF on the pictures of FOLDER itself, not of its subfolders: dates spread over July, for the
# Pan view and the calendar.
n=0
for f in *.jpg; do
    n=$((n + 1))
    exiftool -q -overwrite_original -Make=FUJIFILM -Model=X-T5 -LensModel="XF16-55mmF2.8 R LM WR" \
        "-DateTimeOriginal=2025:07:$(printf %02d $(((n - 1) / 4 + 1))) 1$((n % 10)):2$((n % 6)):00" \
        -ISO=$((100 * (n % 4 + 1))) -FNumber=5.6 -ExposureTime=1/$((125 * (n % 3 + 1))) \
        -FocalLength=23 "$f"
done
# One date for every picture, so the file list's dates are the same in every run.
find . -name '*.jpg' -exec touch -d '2025-07-28 18:30:00' {} +
