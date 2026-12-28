# Sourced by tests.sh with SHOTS=1 (tools/screenshots/run.sh), after its setup: makes generated
# pictures with pictures.sh (never anyone's own), and saves each view of Glimt as
# /t/out/NAME.png, the names in docs/screenshots. Clicks assume the 1280×800 window of tests.sh.
# The window is drawn at scale 2 (2560×1600 pixels), so the shots are sharp on a 2x screen: the
# places below are in the window's points, and these helpers double them.
export WINIT_X11_SCALE_FACTOR=2
move() { xdotool mousemove $(($1 * 2)) $(($2 * 2)) 2>/dev/null; }
click() { move $1 $2; xdotool click 1 2>/dev/null; sleep ${3:-1}; }
# As tests.sh's, but `where` answers in points.
click_text() {
    local at
    until_drawn "$2"
    at=$(where "$2")
    case $at in
        [0-9]*) move ${at% *} ${at#* }; xdotool click $1 2>/dev/null ;;
        *) fail "new: $2 is not on the screen" ;;
    esac
}

# As tests.sh's, without the buttons over the image: they show for two seconds after the pointer
# moved, so by chance in one shot and not in the next.
config() { printf '%s\n' image_buttons=false "$@" >$XDG_CONFIG_HOME/glimt/config; }

echo "-- screenshots"
P=/home/you/Pictures
# The generated pictures, with their EXIF, from the commit the screenshots are made of.
bash /t/new/tools/screenshots/pictures.sh $P/Summer || { echo "FAIL making the pictures"; exit 1; }
printf 'Places|Norway|Lofoten\nPlaces|Norway|Senja\nSeasons|Summer\nSeasons|Autumn\nNature|Mountains\nNature|Sea\n' \
    >$XDG_CONFIG_HOME/glimt/keywords
# The shown image's keywords and comment, set in the tree.
cat >$P/Summer/fjord_sunrise.jpg.xmp <<XMP
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
 <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:lr="http://ns.adobe.com/lightroom/1.0/">
  <dc:subject><rdf:Bag><rdf:li>Senja</rdf:li><rdf:li>Summer</rdf:li><rdf:li>Sea</rdf:li></rdf:Bag></dc:subject>
  <dc:description><rdf:Alt><rdf:li xml:lang="x-default">First light over the fjord</rdf:li></rdf:Alt></dc:description>
  <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Norway|Senja</rdf:li><rdf:li>Seasons|Summer</rdf:li><rdf:li>Nature|Sea</rdf:li></rdf:Bag></lr:hierarchicalSubject>
 </rdf:Description></rdf:RDF></x:xmpmeta>
XMP
# A Lightroom catalog made on a Mac, of the same pictures.
sqlite3 /home/you/Lightroom.lrcat <<SQL
CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, absolutePath);
CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, rootFolder, pathFromRoot);
CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, folder, baseName, extension);
CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, rootFile, rating);
CREATE TABLE AgLibraryCollection (id_local INTEGER PRIMARY KEY, creationId, name, parent);
CREATE TABLE AgLibraryCollectionImage (id_local INTEGER PRIMARY KEY, collection, image);
CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, name, parent);
CREATE TABLE AgLibraryKeywordImage (id_local INTEGER PRIMARY KEY, image, tag);
INSERT INTO AgLibraryRootFolder VALUES (1, '/Volumes/Photos/');
INSERT INTO AgLibraryFolder VALUES (2, 1, 'Summer/');
INSERT INTO AgLibraryFile VALUES (3, 2, 'fjord_sunrise', 'jpg'), (4, 2, 'lake_mirror', 'jpg'), (5, 2, 'red_cliffs', 'jpg');
INSERT INTO Adobe_images VALUES (6, 3, 5), (7, 4, 4), (8, 5, 3);
INSERT INTO AgLibraryCollection VALUES (9, 'com.adobe.ag.library.group', 'Travel', NULL),
    (10, 'com.adobe.ag.library.collection', 'Norway 2025', 9), (11, 'com.adobe.ag.library.collection', 'Best of', NULL);
INSERT INTO AgLibraryCollectionImage VALUES (12, 10, 6), (13, 10, 7), (14, 11, 6), (15, 11, 8);
INSERT INTO AgLibraryKeyword VALUES (16, NULL, NULL), (17, 'Places', 16), (18, 'Norway', 17), (19, 'Senja', 18);
INSERT INTO AgLibraryKeywordImage VALUES (20, 6, 19);
SQL
# The window, without the rest of the virtual screen, once it is at rest: a list that scrolls to
# the shown image moves for a moment, and a shot taken then differed from run to run, so git
# diff showed pictures changed that were not.
cshot() {
    local i
    import -window root -crop 2560x1600+0+0 +repage /t/out/$1.png
    for i in $(seq 20); do
        sleep 0.5
        import -window root -crop 2560x1600+0+0 +repage /t/out/$1-next.png
        [ "$(compare -metric AE /t/out/$1.png /t/out/$1-next.png null: 2>&1 | cut -d' ' -f1)" = 0 ] \
            && break
        mv /t/out/$1-next.png /t/out/$1.png
    done
    rm -f /t/out/$1-next.png
}

# A5, as the names on a contact sheet have one size and so are larger on a small sheet.
config print_per_page=4 print_paper=A5
start $P/Summer/fjord_sunrise.jpg
sleep 3
cshot main
# The View menu open: the icons before every item, and the submenus.
click 173 11; sleep 1; cshot view-menu; click 173 11; sleep 1   # closed by a second click
# Off the menu bar, or View stays highlighted in the shots after it.
move 700 400; sleep 1
key ctrl+o; sleep 2; cshot preferences; key Escape; sleep 1
# Preferences found by a search: "fuzzy" is only in the File list settings. Esc clears the search, then closes.
key ctrl+o; sleep 2; xdotool type fuzzy; sleep 1; cshot preferences-file-list
key Escape; key Escape; sleep 1
# The crop bar (Shift+C) over a part dragged over the image.
key shift+c; sleep 1
move 800 200; xdotool mousedown 1; sleep 0.3; move 1000 400; sleep 0.3; move 1200 600; sleep 0.3
xdotool mouseup 1; move 700 790; sleep 1; cshot crop-bar; key Escape; sleep 1
key ctrl+i; sleep 2; cshot icon-grid; key ctrl+i
# The thumbnails in the image area (G), with time for every thumbnail to come.
key g; sleep 4; move 700 790; sleep 1; cshot thumbnail-grid; key g
move 700 400
key ctrl+t; sleep 1; cshot folder-tree; key ctrl+t
key e; sleep 2; cshot compare; key e
key k; sleep 1; cshot histogram; key k; key k
key ctrl+k; sleep 2
# The tree's branches open from the bottom up, so the rows above stay where they are: Seasons,
# then Places and Norway under it, below the alt text and description fields. Nature stays
# closed, so all of it fits in the window.
click 1029 636; click 1029 612; click 1047 636
move 700 400; sleep 1; cshot keyword-tree; key ctrl+k
key f; sleep 2; cshot full-screen-info
# The film strip: the pointer at the bottom of the full screen, with time for its thumbnails.
move 640 790; sleep 3; cshot film-strip; key Escape
# Fuzzy search: "sun" in the field above the file list.
click 120 284; xdotool type sun; sleep 2; cshot fuzzy-search; key ctrl+a; key BackSpace; key Escape
# A contact sheet: the first page of the PDF, as a picture.
answer /tmp/sheet.pdf
key ctrl+a; key ctrl+p; sleep 1; key Return
for i in $(seq 60); do [ -s /tmp/sheet.pdf ] && sleep 2 && break; sleep 1; done
pdftoppm -png -r 142 -f 1 -l 1 -singlefile /tmp/sheet.pdf /t/out/contact-sheet
quit

# Other stars in Glimt than in the catalog, for the import to ask about.
mkdir -p $XDG_DATA_HOME/glimt
printf '0\t3\t%s\n' $P/Summer/fjord_sunrise.jpg >$XDG_DATA_HOME/glimt/marks
start $P/Summer/fjord_sunrise.jpg
sleep 3
answer /home/you/Lightroom.lrcat
# By the texts, as tests.sh does: a fixed place missed the menu item once File grew, and a
# click beside the dialog's field closed it.
menu File "Import Lightroom Catalog…"; sleep 3
menu /Volumes/Photos/; xdotool type /home/you/Pictures/; sleep 1
menu Next; sleep 2
move 700 650; sleep 1
cshot lightroom-import
quit

config layout_names=true
start --layout 2x2 $P/Summer/alpine_lake.jpg
sleep 4
cshot layout
quit

# Without thumbnails, so the names have room beside the size and date.
config file_details=true info_panel=true thumbnails=false
start $P/Summer/red_cliffs.jpg
sleep 3
cshot exif-and-columns
quit

config
start $P/Summer
sleep 3
# Find Duplicates (D) by similarity, 95 %: only the near copies, with the two smaller ones
# checked, so the buttons that remove them can be used.
key d; sleep 1; click 402 82; click 372 218; click 505 82 4   # Find, beside the method
click 37 309; click 37 380
move 900 600; sleep 1
cshot duplicates
quit

# Find Duplicates while it runs: a box for each step, the first ones done. 800 copies of the
# pictures, so the search by similarity takes some seconds. Each copy has a byte of its own at
# its end: with hard links to the same 16 pictures the search was over before the shot.
A=$P/Archive
mkdir -p $A
for i in $(seq -w 1 50); do
    for f in $P/Summer/*.jpg; do b=${f##*/}; { cat $f; echo $i; } >$A/${b%.jpg}_$i.jpg; done
done
config
start $A
sleep 3
key d; sleep 1; click 402 82; click 372 218; click 505 82 0
move 900 600; sleep 0.5
import -window root -crop 2560x1600+0+0 +repage /t/out/duplicates-running.png
until_at_rest
quit
rm -rf $A

# The start's question about a Rename Many cut short, from a plan of two renames not begun.
plan_in_jobs $XDG_STATE_HOME/glimt/jobs/crashed 0 $P/Summer/lake_mirror.jpg \
    $P/Summer/lake_mirror_2025.jpg $P/Summer/red_cliffs.jpg $P/Summer/red_cliffs_2025.jpg
start $P/Summer/alpine_lake.jpg
until_drawn "Put the old names back" 30
move 900 700; sleep 1; cshot rename-many-question
menu "Put the old names back"; until_at_rest
quit

config theme=Light
# The first image, so the file list behind the windows needs no scrolling: scrolled to one
# further down, it came to rest at one of two places, which changed the shots from run to run.
start $P/Summer/alpine_lake.jpg
sleep 3
key ctrl+i; sleep 2; cshot light-theme; key ctrl+i
# The Pan view by the EXIF date, which spreads the pictures over July.
key ctrl+j; sleep 2; click 205 82; sleep 3; cshot pan
click 140 82; sleep 2; cshot calendar; key ctrl+j
click 276 11; click 313 84 2   # Help → Keyboard Map
cshot keyboard-map
quit
