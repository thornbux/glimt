//! The Help menu's pages: manual, keyboard shortcuts, keyboard map and About.

use crate::support::format::ShownText;
use crate::support::threads::{self, Busy, Unwaited};
use crate::ui::actions::Action;
use crate::ui::actions::shortcuts_in_effect;
use crate::ui::menus::{DrawShown, PaintShown, ShownPart, ShownTip};
use eframe::egui;
use egui::Key;

/// The keyboard map's main rows.
const ROWS: [Row; 6] = [
    &[
        ("Esc", Some(Key::Escape), 1.0),
        ("", None, 0.5),
        ("F1", Some(Key::F1), 1.0),
        ("F2", Some(Key::F2), 1.0),
        ("F3", Some(Key::F3), 1.0),
        ("F4", Some(Key::F4), 1.0),
        ("", None, 0.5),
        ("F5", Some(Key::F5), 1.0),
        ("F6", Some(Key::F6), 1.0),
        ("F7", Some(Key::F7), 1.0),
        ("F8", Some(Key::F8), 1.0),
        ("", None, 0.5),
        ("F9", Some(Key::F9), 1.0),
        ("F10", Some(Key::F10), 1.0),
        ("F11", Some(Key::F11), 1.0),
        ("F12", Some(Key::F12), 1.0),
    ],
    &[
        ("`", Some(Key::Backtick), 1.0),
        ("1", Some(Key::Num1), 1.0),
        ("2", Some(Key::Num2), 1.0),
        ("3", Some(Key::Num3), 1.0),
        ("4", Some(Key::Num4), 1.0),
        ("5", Some(Key::Num5), 1.0),
        ("6", Some(Key::Num6), 1.0),
        ("7", Some(Key::Num7), 1.0),
        ("8", Some(Key::Num8), 1.0),
        ("9", Some(Key::Num9), 1.0),
        ("0", Some(Key::Num0), 1.0),
        ("-", Some(Key::Minus), 1.0),
        ("=", Some(Key::Equals), 1.0),
        ("Bksp", Some(Key::Backspace), 2.0),
    ],
    &[
        ("Tab", Some(Key::Tab), 1.5),
        ("Q", Some(Key::Q), 1.0),
        ("W", Some(Key::W), 1.0),
        ("E", Some(Key::E), 1.0),
        ("R", Some(Key::R), 1.0),
        ("T", Some(Key::T), 1.0),
        ("Y", Some(Key::Y), 1.0),
        ("U", Some(Key::U), 1.0),
        ("I", Some(Key::I), 1.0),
        ("O", Some(Key::O), 1.0),
        ("P", Some(Key::P), 1.0),
        ("[", Some(Key::OpenBracket), 1.0),
        ("]", Some(Key::CloseBracket), 1.0),
        ("\\", Some(Key::Backslash), 1.5),
    ],
    &[
        ("Caps", None, 1.75),
        ("A", Some(Key::A), 1.0),
        ("S", Some(Key::S), 1.0),
        ("D", Some(Key::D), 1.0),
        ("F", Some(Key::F), 1.0),
        ("G", Some(Key::G), 1.0),
        ("H", Some(Key::H), 1.0),
        ("J", Some(Key::J), 1.0),
        ("K", Some(Key::K), 1.0),
        ("L", Some(Key::L), 1.0),
        (";", Some(Key::Semicolon), 1.0),
        ("'", Some(Key::Quote), 1.0),
        ("Enter", Some(Key::Enter), 2.25),
    ],
    &[
        ("Shift", None, 2.25),
        ("Z", Some(Key::Z), 1.0),
        ("X", Some(Key::X), 1.0),
        ("C", Some(Key::C), 1.0),
        ("V", Some(Key::V), 1.0),
        ("B", Some(Key::B), 1.0),
        ("N", Some(Key::N), 1.0),
        ("M", Some(Key::M), 1.0),
        (",", Some(Key::Comma), 1.0),
        (".", Some(Key::Period), 1.0),
        ("/", Some(Key::Slash), 1.0),
        ("Shift", None, 2.75),
    ],
    &[
        ("Ctrl", None, 1.5),
        ("Alt", None, 1.5),
        ("Space", Some(Key::Space), 7.0),
        ("Alt", None, 1.5),
        ("Ctrl", None, 1.5),
    ],
];
/// The keys above the arrows.
const NAV: [[(&str, Key); 3]; 2] = [
    [
        ("Ins", Key::Insert),
        ("Home", Key::Home),
        ("PgUp", Key::PageUp),
    ],
    [
        ("Del", Key::Delete),
        ("End", Key::End),
        ("PgDn", Key::PageDown),
    ],
];
/// (label, key, column, row).
const ARROWS: [(&str, Key, f32, f32); 4] = [
    ("↑", Key::ArrowUp, 1.0, 0.0),
    ("←", Key::ArrowLeft, 0.0, 1.0),
    ("↓", Key::ArrowDown, 1.0, 1.0),
    ("→", Key::ArrowRight, 2.0, 1.0),
];

pub(crate) const MANUAL: &[(&str, &str)] = &[
    (
        "Opening images",
        "Start Glimt with a folder or an image (glimt ~/Pictures), drop one on the window, use \
         File → Open Folder…, type a path in the folder field above the folder list and press \
         `Enter`, or click a folder in the list. ⬆ .. goes to the parent folder.\n\n\
         The folder field shows the path as a button for each folder: a click opens that folder. \
         When the path is too long, the first folders are behind … at its start. A click on the \
         empty part after the folders, or `Tab` to it, turns it into a text field to type a path \
         in; `Esc` turns it back.\n\n\
         Network shares work too: type smb://server/share (or sftp://…, ftp://… or WebDAV's \
         dav://… and davs://…) and Glimt mounts it with gio, asking for user, domain and password \
         if the share needs them (a password saved in the keyring from Files is used without \
         asking).\n\n\
         A folder on another computer or in a cloud (a share, an rclone or s3fs mount) is slow the \
         first time, while its images and their thumbnails come over the network. A change made \
         there from another computer shows by itself within seconds, as Glimt looks at the open \
         folders once a second, but a mount that keeps its listing for a while (rclone's \
         dir-cache-time, s3fs's stat cache) holds it back until that expires, often for \
         minutes. The trash does not \
         work there, so `Delete` asks whether to delete the files for good instead. Where the file \
         system cannot rename a file in one safe step (rclone, s3fs, a phone), Glimt looks first \
         that the new name is free, and a rename the file system refuses names its type. A camera \
         card (FAT or exFAT) allows none of : ? * \" < > | \\ in a name: Rename, Rename Many, \
         Copy, Move and Rename Folder say so before they start, and Rename Many's preview warns \
         of it. An exFAT card mounted through FUSE (fuseblk) is known only where udev's data can \
         be read, so not in the Flatpak: there the card's own error tells.\n\n\
         Several folders show as one list:\n\n\
         - glimt ~/Holiday ~/Family\n\
         - File → Open Several Folders… (one folder only where kdialog stands in for zenity)\n\
         - Show Together with These Images in a folder's right-click menu.\n\n\
         A slideshow then goes through all of them, and random order mixes them.\n\n\
         The toolbar's arrows (Go → Back and Forward) go to the folders shown before, Up to the \
         parent and Home to the home folder. `F5` (View → Refresh) reads the folder again; with \
         Refresh the folder when files change (Preferences, on by default) Glimt does so itself, \
         looking at the open folders once a second. With Include Subfolders on it looks at the \
         subfolders too, up to 1,000 a second in turn, so a change deep in a tree of 10,000 \
         folders shows within ten seconds. With Start in the last used folder, Glimt opens that \
         one when it is given none.\n\n\
         `Ctrl+N` (Window → New Window) starts another Glimt in the same folder; `Ctrl+W` and `Ctrl+Q` \
         close it. Starting Glimt a certain way, and controlling it from scripts, is under Command \
         line at the end.",
    ),
    (
        "Browsing",
        "The keys along the list:\n\n\
         - `Space`, `Page Down` and `→` show the next image\n\
         - `Backspace`, `Page Up` and `←` the previous\n\
         - `Home` and `End` the first and last.\n\n\
         The images on each side are decoded in advance, so browsing is instant. Click a name in \
         the file list to show it.\n\n\
         In a TIFF with several pages, `Ctrl+Page Down` and `Ctrl+Page Up` go to the next and previous \
         page, and in an ICO to its next and previous size, the largest first. In an animation \
         (GIF, WebP, APNG) they stop it at the next or previous frame, and `A` plays on.\n\n\
         For such a file, File → Save This Frame… saves the frame or page shown as a PNG, and \
         Export Frames… every one of them, at full size, in a new folder.",
    ),
    (
        "Zoom",
        "`X` fits the image to the window, `Z` shows it 1:1, `+` and `-` zoom. `H` fits the width and `W` the \
         height, and View → Zoom → Fill the View fills it (cut at the sides): these stay for the \
         next images until `X`.\n\n\
         The mouse wheel zooms towards the pointer; with Mouse wheel zooms off in Preferences it \
         browses, and `Ctrl`+wheel zooms. Preferences also say whether Zoom to Fit enlarges images \
         smaller than the window (on by default), whether the zoom and position are kept when \
         changing image, and the colour behind the image, or a blurred, dark copy of the image \
         there, or a checkerboard behind a transparent one. A zoomed image larger than the window \
         can be dragged or moved with the arrow keys.\n\n\
         - `]` and `[` rotate the view\n\
         - `Shift+R` turns it upside down\n\
         - `Shift+M` mirrors and `Shift+F` flips it (Edit → Orientation).\n\n\
         The next image is shown as it is. `Alt+X` turns Auto rotate using EXIF off and on, to see \
         an image as it is stored.\n\n\
         Edit → Orientation → Save Orientation to File stores the rotation in a JPEG as its EXIF \
         orientation, without touching the pixels; a setting does it on every change of image. PNG \
         and WebP are turned and saved again with their EXIF data: PNG and lossless WebP without \
         losing a pixel, a lossy WebP as lossy again (through ffmpeg, at the quality set in \
         Preferences). A PNG with a palette, or of 1, 2 or 4-bit grey, is saved in full colour or \
         8-bit grey, so its file grows.\n\n\
         Edit → Crop… (`Shift+C`): drag over the image to choose the part to keep, then `Enter` (or \
         Save Copy) saves it as a new file beside the image, NAME-cropped, as the view shows it \
         (turned, mirrored); `Esc` cancels. The image itself is never changed. JPEG is saved at the \
         quality set in Preferences, PNG and WebP as they were, other formats as PNG; EXIF, XMP \
         and the sidecar go along.\n\n\
         File → Save As… (`Ctrl+Shift+S`) saves the shown image again, as the view shows it: as \
         JPEG, PNG or WebP (lossless or lossy), at its size or smaller (the longest side in \
         pixels, or a percentage; never larger), at a quality of your choice. Remove EXIF and GPS \
         leaves out the camera, date and place, the XMP and the sidecar, for sharing. The file \
         dialog asks where; the image itself is never replaced. From a RAW file its built-in \
         preview is saved; an animation is not saved.\n\n\
         File → Copy for Sharing… copies the selected JPEG, PNG and WebP images into a folder \
         you choose, without the metadata you leave out, to publish them. The pixels are copied \
         as they are, so nothing is lost. The dialog lists the tags the images have, in groups: \
         place (GPS), camera and lens with their serial numbers, date and time, photographer and \
         copyright, software, keywords, comment and alt text, and the preview inside the file. \
         A group's box leaves out all of it; Show lists its tags, each with a box of its own. \
         A tag that says more than one thing is listed under each of its groups and goes when \
         any of their boxes is ticked: GPSDateStamp is under place and date, and a file name, \
         which can hold the date and in a path your name, under date and photographer. More \
         tags holds every other tag, and whole blocks such as a phone's extra images (MPF) or \
         the maker note. A tag that Glimt does not know is listed there too, but may say \
         anything, so it goes when any group's box is ticked; untick it there to keep it. A \
         block goes as soon as any tag of a group it can hold is left out, as \
         it may hold that tag again. Content credentials (C2PA) are never copied: they vouch \
         for the file's exact bytes, which every copy changes, so they would call it tampered \
         with. Remove All ticks every box. The orientation and the \
         colour profile are always kept, as without them the copy would look different, and so \
         is an HDR photo's gain map (Ultra HDR, an iPhone's, or one marked as ISO 21496-1 \
         says), the image after the main one that brightens it on an HDR screen, without its \
         own metadata. For an iPhone's, the maker note keeps only the two numbers that say how \
         bright the photo may get (the HDR headroom and gain), also when it is left out. The \
         dialog \
         starts with what you left out last time, but a tag you untick under a ticked group is \
         kept for this copy only: the next time the group leaves out all of it again. Copy… \
         asks for the folder. A copy has \
         the original's file name, which can hold the date (IMG_20231004_…), unless the box File \
         name, under date and photographer, is ticked: then the copies are named image-1.jpg, \
         image-2.jpg and so on, numbered past every name in the folder and every sidecar left \
         there. Remove All ticks it too.\n\n\
         Glimt's sidecar is not copied, but what it says goes into the copy's own XMP, so alt \
         text written in Glimt reaches the published copy; its tags are in the dialog like the \
         others. IPTC keywords, caption, creator and place go into the copy's XMP too. Other \
         formats are not copied, and a file whose own name the folder already has is skipped, \
         or given the name NAME-2.EXT when you tick that; the notice at the end counts them. \
         A sidecar left there without its image keeps its name taken too: a copy left out for \
         one is told with the sidecar's path, so you can move or delete it. The originals are never changed.",
    ),
    (
        "Slideshow",
        "The keys of the slideshow:\n\n\
         - `S` starts and stops\n\
         - `P` pauses\n\
         - `R` switches random order on and off\n\
         - `Ctrl+=` and `Ctrl+-` change the delay.\n\n\
         Browsing during a slideshow gives the new image the full delay. `←` goes back through the \
         images shown and `→` forward again, and past the newest one `→` shows the next image. `Home` \
         starts over from the first image, and `End` shows the last one. The file list stays in \
         its sort order, also in random order, and a stop keeps the image shown. With \"Include \
         the images in subfolders\" in Preferences it shows those too, as they are read; the list \
         goes back to the folder when the slideshow stops, unless the image shown is in a \
         subfolder.\n\n\
         Each image fades into the next, in every pane of a layout. Preferences sets the fade to \
         Off, Short (the default) or Long, and CPU use Power saving turns it off. Browsing by hand \
         shows the image at once.",
    ),
    (
        "Selecting and file operations",
        "In the grid of icons (`Ctrl+I`), drag a rectangle to select every image it touches, added \
         to the selection with `Ctrl` or `Shift` held (in a collection, start it between the images, \
         as dragging an image moves it).\n\n\
         - `Ctrl`+click toggles a file\n\
         - `Shift`+click or `Shift` with the arrow keys, `Page Up/Down`, `Home` and `End` selects a range \
         (outside a slideshow: in a slideshow the arrow keys, `Home` and `End` show another image \
         and clear the selection, also with `Shift`, so `Delete` and the like act on the image shown)\n\
         - `Ctrl+A` selects all (the matches while searching)\n\
         - `Ctrl+Shift+A` none\n\
         - `Ctrl+Shift+I` inverts the selection.\n\n\
         Copy, Move, Rename and Delete act on the selected files, otherwise on the shown image; \
         right-click a file for a menu with them. While a search hides every selected file, they \
         and the other actions on the selection (Print, Copy Path, keywords, collections) do \
         nothing and ask you to clear the search first. Find Duplicates, Check Images and the \
         Rename and New Collection dialogs do the same when the search hides any of the files \
         they act on. While it hides only some of them, an action acts on the files it shows, the \
         status bar counts the selected files it hides, and Delete's question says how many it \
         leaves out. `Delete` moves files to the trash and `Shift+Delete` \
         deletes them for good. Both ask first, as set under Deleting in Preferences, which can \
         also turn the `Delete` key off or use no trash at all. Without gio Glimt moves the files \
         into the trash itself; a file on another disk, such as a USB stick, goes into the \
         .Trash/UID or .Trash-UID folder at the top of that disk, and a file on a network share is \
         refused, as gio refuses it.\n\n\
         Edit → Undo (`Ctrl+Z`) puts back what this window did last: files or a folder moved to the \
         trash come back from it, moved files go back, renamed ones get their old names, with \
         their marks and stars. Undo of a delete also puts files back in the collection shown, \
         and first waits for the marks to be saved. Stop in the status bar during that wait ends \
         the Undo: the files stay in the trash, to be undone again. Once they come back, no Stop is \
         shown. A file is never \
         put back over one that has taken its name since; it stays where it is, to be undone \
         again.\n\n\
         While files are copied, moved, deleted or given keywords, the status bar counts them \
         (Copying 120 of 3,000…), and Stop ends it (to the trash: after the 100 at hand). With \
         several jobs at once, a button such as 2 jobs opens the list of them, where each has a \
         Stop of its own while it can be stopped. A copy \
         or move is stopped also in the middle of a large file, and no part of that file is left \
         behind. One that took long says when it is done. A copy is written under a hidden name \
         and gets its own when whole, and closing Glimt waits for these to end (close again to \
         stop them). So does a logout, or a SIGTERM or SIGHUP, which closes Glimt as `Ctrl+Q` \
         does.\n\n\
         Rename with several files selected asks for a pattern: * is the old name and # a number \
         (### gives 001); existing files are never overwritten. If a crash or a power cut stops it \
         halfway, the next start offers to put the old names back or to finish. When that is \
         refused, because another program changed a photo since, the question offers a way out: \
         save or copy the list of the files not under the names they were to get (a hidden \
         .glimt-rename- name among them), then leave the names as they are and rename those \
         files by hand. Nothing is renamed or deleted then. A new name that starts with a dot, \
         of a file or a folder, is refused unless View → Show Hidden Files is on, as the list \
         would hide it.\n\n\
         When Glimt was stopped in the middle of a rename or Rename Many (a crash, kill -9, a \
         power cut), the next start puts it right: the marks and stars follow the files \
         renamed, and those files wait until it has. A sidecar that a delete for good had put \
         aside under a hidden name goes back beside its photo's name, also when the photo went \
         just as Glimt stopped, and goes only with a photo whose delete was finished; the marks \
         and stars of the photos deleted may stay at their names. A Rename Folder to another case of its name that was stopped between its \
         two renames gets its new name at the next start, or its old name back when another \
         folder has taken the new one by then; when neither name is free, the start keeps the \
         job for a later one and says so. After a Move, a Move to Trash, a Move \
         Folder to Trash, a Rename Folder, or the Undo of a Move or from the trash cut short, \
         the photos and sidecars are where the job left them (a sidecar may be in the trash, or \
         at its photo's old name), but marks and stars may stay at the old names or be lost. \
         When it cannot finish one yet, because it cannot be sure what became of a file (on a \
         card or stick that is not there or may not be the one the job worked on, or on a share \
         that does not answer), it keeps the job for a later start and says so. Until then it \
         refuses to rename, move, copy, delete, crop or turn the files of a Rename Many, to run a tool on them \
         or to change their marks and stars, and to put another file or folder at their names (a \
         crop, Export Frames or Copy for Sharing gives its file another name instead); keywords, \
         comments and alt text are still written.\n\n\
         File → Open Recent has the last ten folders and collections opened, in every window; \
         Clear Recent there empties it, and Preferences can keep none at all.\n\n\
         File → Open With (also in the right-click menu) opens them in another application, such \
         as GIMP, and Open With Default App in the desktop's own, after asking when there are \
         more than five, as each starts a program of its own. File → Set as Wallpaper makes \
         the shown image the desktop's background, through the desktop portal (GNOME and KDE), \
         which keeps a copy of its own. `Ctrl+Shift+C` copies the image \
         itself to the clipboard, to paste into other programs. Select → Copy Files to Clipboard \
         copies the files, to paste in a file manager, and Copy Path to Clipboard their paths, \
         quoted for a terminal or unquoted. The quoted paths keep every byte of a name, also \
         of one that is not UTF-8; the unquoted ones put the replacement character in place \
         of such a byte.\n\n\
         Right-click a folder, in the list or the tree, to rename it or move it and all in it to \
         the trash; File → New Folder (`Ctrl+F`) makes one.",
    ),
    (
        "Finding and sorting",
        "Type three or more letters in the search field above the file list (/ puts the cursor \
         there, and shows the field if it was hidden): the list shows the matching names, best \
         first, ignoring case and gaps (like fzf). With Include Subfolders the names of the \
         subfolders count too; re:word[^/]*$ finds the word in the file names only.\n\n\
         Start with exif: to search the EXIF, keywords and comments instead, for example \
         exif:canon 2024:05 for photos from a Canon camera taken in May 2024; every word must \
         match. Start with re: for a regular expression instead, ignoring case: \
         re:^img_\\d+\\.jpe?g$, or exif:re:canon.*2024:0[5-7] for the EXIF.\n\n\
         Start with date: for the day a photo was taken: date:2024, date:2024-06 or \
         date:2024-06-15, or a range such as date:2024-06..2024-08, ends included; date:..2023 \
         and date:2024.. leave one end open. The day is the EXIF date original as the camera \
         wrote it, or for a file without one its modification time in the computer's local time. \
         A date has no spaces, so the words after it search the names (date:2024 beach).\n\n\
         The .* button beside the field (or the setting in Preferences → File list) makes the \
         field a regular expression always, from the first letter and in list order, as Geeqie's \
         file filter; Case beside it then tells upper and lower case apart. Plain words then find \
         the names that contain them, but . ( ) [ ] + * ? | ^ $ and \\ have their meaning in a \
         pattern. The first EXIF search in a folder reads all files once, which takes \
         a while in large folders.\n\n\
         With the marks feature, `1–6` toggle a mark, `Ctrl+1–6` select the files with it and `Alt+0–5` \
         give stars. mark:2 or stars:3 in the search field shows those files; a setting also \
         writes the stars to XMP sidecars for darktable and digiKam. Another setting, off until you \
         turn it on, shows and finds the stars that other programs have set, for the files without \
         stars in Glimt: those in the sidecar (photo.jpg.xmp) if it has a rating, or else those \
         inside the image. `Alt+0` then hides them in Glimt; the image is left as it is, and so is the \
         sidecar unless stars are also written to sidecars. The first \
         stars: search in a folder then reads all files, and they are read again when the folder \
         changes. `F5` reads them again too, which shows stars that another program changed in a \
         sidecar already there.\n\n\
         These can be combined:\n\n\
         - terms one after the other must all match (sunset exif:canon stars:3)\n\
         - a - before exif:, re:, mark:, stars: or date: means it must not (sunset -exif:iphone)\n\
         - | between terms means either (exif:canon | exif:nikon); | binds loosest.\n\n\
         Parentheses group, as words of their own with spaces around them: sunset ( exif:canon | \
         exif:nikon ), and -( … ) leaves a group out; a regular expression keeps its own \
         (re:^(IMG|DSC)). The words after a prefix other than date: belong to it, so a search of \
         the names comes first. Combined, the list is in its own order.\n\n\
         The sort menu at the bottom left sorts by name, number, date, file creation date, \
         EXIF date original, EXIF date digitized, size or extension; the Types menu beside it \
         chooses what the list shows: images, RAW files and videos. The date is when the file \
         was last changed, its modification time. Both are in the View menu too.\n\n\
         View → Show Status Bar, or Preferences, hides the bar at the bottom. It then shows only \
         while a copy, a move or other work on files takes more than a second, for its Stop.",
    ),
    (
        "Keywords and comments",
        "The info panel (`Ctrl+K`) shows the keywords and comment of the image below its EXIF; `Alt+K` \
         puts the cursor in the keywords, separated by commas.\n\n\
         They are saved when you leave the field, to the sidecar photo.jpg.xmp that darktable and \
         digiKam also read (as dc:subject and dc:description); keywords written into the image by \
         other programs are shown too. With several files selected, a button adds the keywords to \
         all of them. exif: searches find keywords and comments. Renaming, moving, copying and \
         deleting in Glimt take the sidecar along, and beside a RAW file also the photo.xmp (or \
         photo.XMP) that Lightroom, Camera Raw and Capture One write for it, which Glimt does not \
         read or change. A DNG, like a JPEG, keeps that metadata inside, and has none. When two \
         RAW files share that name, photo.xmp stays where it is, unless both are moved \
         together.\n\n\
         The keyword tree below them, as Geeqie's, holds keywords in levels (type \
         Places|Norway|Oslo and Add): a box is ticked when the image has that keyword, and a click \
         sets it on the selected images, or the shown one, or takes it off. The path goes into the \
         sidecar too, as lr:hierarchicalSubject, which darktable and digiKam read. \
         digiKam's own keyword list (digiKam:TagsList) and Microsoft's are read with it and \
         written again from it when Glimt writes the keywords, so digiKam reads Glimt's. \
         Right-click a keyword to remove it from the tree, with the levels below it.\n\n\
         Below the comment, Alt text and Extended description are IPTC's fields for accessibility \
         (Iptc4xmpCore:AltTextAccessibility and ExtDescrAccessibility): what the picture shows, \
         for someone who cannot see it. Screen readers and web pages read them; they are saved to \
         the sidecar too, when edited.",
    ),
    (
        "Printing",
        "File → Print (`Ctrl+P`) prints the selected images, or the shown one, one per page, as \
         large as fits or at an Image size of 10 to 100 %, or several on a page as a contact sheet \
         (Images per page: 2 to 20, in a grid). The dialog shows the first page as it will \
         print.\n\n\
         - Paper: A4, Letter, A3, A5, Legal, or photo paper of 10 × 15 and 13 × 18 cm\n\
         - Orientation: by the image (a wide one alone goes landscape; on both sides of the \
         paper every page turns as the first one), portrait or landscape\n\
         - Margin: 0 to 50 mm.\n\n\
         Fill each box cuts each image to its box instead of fitting it in. The text under each \
         image comes from a template, as the full screen info's: %name% by default, or %taken%, \
         %camera%, %keywords%, %comment% and the other fields. Text at the top and bottom of each \
         page may hold %page% and %pages%. In each of these templates %% is a %.\n\n\
         It goes to a printer through CUPS (lp), on both sides of the paper if the printer can, or \
         into a PDF file; in the Flatpak, the System print dialog choice hands it to the \
         desktop's own, which picks the printer. Every choice is remembered.",
    ),
    (
        "Tools",
        "Edit → Tools runs a program on the selected files, or the shown \
         one, as Geeqie's plugins do, and shows them again afterwards.\n\n\
         A tool is a desktop file in ~/.local/share/glimt/tools (the menu opens that folder), \
         for example Name=Rotate and Exec=mogrify -rotate 90 %f:\n\n\
         - %f runs it once for each file, also inside a word, as --file=%f, but not inside \
         a \"quoted\" word such as a shell script's, where it stays %f; such a script gets the \
         file as $1, as in sh -c \"exiftool \\\"$1\\\"\" sh %f, and Glimt says when it starts \
         that a tool has %f only inside quotes\n\
         - %F once for all\n\
         - %u and %U do the same with the files' addresses, as file:///photos/a%20b.jpg; a \
         program that wants file names, as most do, needs %f or %F\n\
         - without any of them it runs once in the folder.\n\n\
         A program next to the desktop file is found there. New tools show after a restart. The \
         files are given to the program directly, never through a shell. With MimeType= in the \
         desktop file, as image/x-canon-cr2;image/x-nikon-nef; or image/*, the tool is given \
         only the files of those types, and Glimt says how many it leaves out. The types are \
         those shared-mime-info names, not their aliases or parent types.\n\n\
         A tool that is still running, such as an editor left open, is listed at the bottom of \
         the menu as Stop and its name, which ends it and what it started.\n\n\
         /usr/share/doc/glimt/examples/tools (examples/tools in the tar.gz and the \
         source) has one that writes a description of each image as its \
         comment and alt text, made by a model on this computer, and one that reads the alt text \
         of the selected images aloud (speech-dispatcher), without a screen reader.",
    ),
    (
        "Formats",
        "Glimt reads:\n\n\
         - JPEG, PNG, WebP, GIF, WebP and PNG (APNG) animations\n\
         - TIFF (every page; grey TIFFs of floats from science stretched to show)\n\
         - BMP, ICO, QOI, PNM, Radiance HDR (tone-mapped), Zeiss LSM and .gel scans\n\
         - camera RAW files through their embedded preview\n\
         - HEIC, AVIF and video through ffmpeg, JPEG XL and SVG, in the builds that have them, as \
         the packages do.\n\n\
         The EXIF of a BigTIFF is not read: it shows no camera and no date taken, is not found or \
         sorted by them, and a copy of one has none.\n\n\
         A video shows as a still frame from it; `Enter` (File → Play Video) plays it in the player \
         set in Preferences, a command line such as mpv --fs, or else in the desktop's default \
         player.\n\n\
         A format of your own teaches Glimt one it does not read itself, such as JPEG 2000, FITS, \
         DICOM or OpenEXR: a desktop file in ~/.local/share/glimt/formats that starts with \
         [Glimt Format] and has Name=, Extensions=jp2;j2k and an Exec command that writes the image \
         (PNM, PNG …) to its standard output, %f being the file (also inside a word, but not a \
         \"quoted\" one) and %% a %. A shell script in quotes gets the file as $1, from a %f of \
         its own after it: sh -c \"convert \\\"$1\\\" ppm:-\" sh %f. A format whose %f is only \
         inside quotes is not loaded, and Glimt says so when it starts. \
         The other % codes are kept for later, so do not use them. Such files are then listed and \
         shown as any other, with thumbnails. The command runs without a shell, for 30 seconds at \
         most, and with at most 4096 MB of memory, which Preferences → Memory and CPU can raise for \
         a program such as Java; the program finds that limit in GLIMT_FORMAT_MEMORY_MB. When it \
         runs out of memory, Glimt says so.\n\n\
         /usr/share/doc/glimt/examples/formats (examples/formats in the tar.gz and the \
         source) has formats for:\n\n\
         - JPEG 2000 (ffmpeg)\n\
         - FITS from telescopes (astropy)\n\
         - DICOM from medical and dental imaging, also compressed (pydicom)\n\
         - FITS and DICOM through ImageMagick\n\
         - NIfTI brain scans\n\
         - whole pathology slides (OpenSlide)\n\
         - microscope files (Bio-Formats)\n\
         - cryo-EM maps (MRC) and HDF5, NetCDF-4 and NeXus data\n\
         - Photoshop, TGA and OpenEXR, and GIMP's own files (ImageMagick).\n\n\
         New formats are seen after a restart.",
    ),
    (
        "Sort manager",
        "`Shift+S` shows the sort manager on the right, as in Geeqie: a list of folders, added with \
         Add This Folder or Add….\n\n\
         A click on a folder copies the selected files, or the shown one, there, or moves them \
         with Move chosen; × takes the folder off the list. Handy for sorting a card's photos into \
         albums.",
    ),
    (
        "Pan view",
        "`Ctrl+J` (View → Pan View) shows the images of the list as a \
         timeline, as Geeqie's pan view does: thumbnails under a heading for each day, oldest \
         first, by the file date or, with EXIF date ticked, the date the photo was taken.\n\n\
         A large folder shows the days read so far while the rest is read. A click shows the \
         image, a double click also closes the view, as `Escape` does. `Ctrl`+click adds an image \
         to the selection, and `Shift`+click selects the images between, in the order the view \
         shows them.\n\n\
         Calendar shows the months that have images, a week to a row, each day with its first \
         image and how many it has; a click on a day shows it in the timeline. With Include \
         Subfolders it covers the whole tree.",
    ),
    (
        "Collections",
        "A collection is a list of images from any folders, as in Geeqie.\n\n\
         - `C` makes a new one of the selected files (or the shown image)\n\
         - File → Add to Collection (also in the right-click menu) adds to one\n\
         - File → Collections or `O` opens one.\n\n\
         The file list then shows its images, which browse, sort and play as a slideshow like a \
         folder. As in a folder, it shows only the files of the types the window lists (the \
         types menu beside the sort menu), and names that start with a dot only with View → \
         Show Hidden Files; the entries left \
         out stay in the collection. `Delete` takes the shown or selected images out of the \
         collection, leaving the files.\n\n\
         Drag them in the file list to another place (a line shows where they go), or `Ctrl+Shift+↑` \
         and `↓` move them one place earlier or later, `Ctrl+Shift+Home` and `End` to the start or end \
         (File → Move in Collection), and the slideshow plays that order. Renaming and moving in \
         Glimt keep them in it.\n\n\
         File → Rename Collection… and Move Collection to Trash act on the open collection (not on \
         a plain list, which is yours); its images stay where they are. Each change is saved at \
         once, as a Geeqie .gqv file in \
         ~/.local/share/glimt/collections; Geeqie's own collections open too (`O`, or a .gqv file on \
         the command line).\n\n\
         A plain list opens the same way: a .txt or .m3u file with one image on each line, \
         relative to the list or absolute, # for comments, as a script or a music player writes \
         it; glimt --slideshow show.txt plays it in its order. What changes in the window stays \
         there: Glimt never changes the list's file.\n\n\
         File → Save List As… saves the list as the window shows it, in its order (only the \
         matches while a search is on), as a new plain list ending in .txt or .m3u: one image on \
         each line, relative to the list's folder (absolute for an image outside it), under a \
         first line that names the Glimt that saved it. An image whose name holds a line break \
         cannot be written on a line, and is left out and told. While a folder is still being \
         read, it waits until the list is whole.\n\n\
         File → Import Lightroom Catalog… reads a Lightroom Classic catalog (.lrcat, with \
         Lightroom closed) through the sqlite3 program, 3.37 or newer:\n\n\
         - its collections become Glimt's (named with their sets, as Travel - Norway; one of the \
         same name gets the images it lacks)\n\
         - its keywords go into the keyword tree\n\
         - its stars into the marks.\n\n\
         Lightroom keeps the folders where they were on its computer: say where each is now. Next \
         then says what the import will do: the collections that are there already, the images \
         not found there (on a drive not mounted, or deleted), which are left out, and the images \
         whose stars in Glimt differ, where you choose whose stars to keep. Stars go to the XMP \
         sidecars too when they are set to.\n\n\
         A box (kept for the next import) also writes each image's keywords into its XMP sidecar, \
         with their place in the tree, beside the keywords it has: what Lightroom kept only in its \
         catalog, unless it was set to write XMP. Smart collections, colour labels and flags are \
         left out.",
    ),
    (
        "Backing up",
        "Marks, stars, collections, the keyword tree and the settings are in Glimt's own files, \
         not in the photos.\n\n\
         File → Back Up Glimt's Data… copies them to a new folder glimt-backup-DATE wherever you \
         choose, and glimt --back-up FOLDER does the same from a script or a timer, without a \
         window. To restore, close Glimt and copy them back (Files and privacy on \
         glimt.pario.no says how).\n\n\
         Keywords, comments and alt text are in the XMP sidecars beside the photos, and go with a \
         backup of the photo folders.",
    ),
    (
        "Updates",
        "Help → Check for Updates… asks glimt.pario.no whether a newer Glimt is out, and says \
         what it found. Preferences → Start and system can check once a day, a few seconds after \
         the start; that is off until you turn it on. The site sees your IP address \
         and the name Glimt, without its version, and Glimt downloads nothing.\n\n\
         A newer version shows in the status bar, when the bar is shown and has room for it: a \
         click opens the download page, and Dismiss hides it until a still newer version is out.",
    ),
    (
        "Checking images",
        "File → Check Images… opens each image of the list in the background, as the viewer would, \
         and lists those that cannot be:\n\n\
         - broken files\n\
         - photos cut off in copying (a JPEG without its end, which shows grey at the bottom)\n\
         - files that are no image under an image's name.\n\n\
         They get an orange mark in the file list too, in the grid of thumbnails as well, until \
         another folder is shown.\n\n\
         A file that could not be checked for a reason that says nothing about it is listed \
         after them, without a mark: ffmpeg not installed, a share away for a moment, a program \
         that ran out of time, or a picture larger than Glimt decodes.\n\n\
         A click on one shows it, Select Them selects them all, to move or delete; Stop or \
         `Escape` ends a long check. A folder of 100,000 photos takes some minutes.",
    ),
    (
        "Checking sidecars",
        "Edit → Check Sidecars… finds the images with stars, keywords, a comment or an alt text \
         that their XMP sidecar (photo.jpg.xmp) lacks, in the list or among the selected files. \
         Choose the file types: RAW files are checked and others are not until you turn them on, \
         and Glimt remembers the choice. CR3, RAF, HEIC and other types in grey are not checked, as \
         Glimt does not read the keywords and stars in them.\n\n\
         Check only reads. Write Sidecars… then asks, and makes new sidecars or adds to those \
         there. It never changes a field that a sidecar has, also an empty one, and never the \
         image files. Stars given in Glimt go before those in the image. Untick a field under \
         Missing to leave it out; but a sidecar with neither keywords nor a comment gets both, as \
         it would otherwise hide the other in the image. For the same reason a comment is left \
         out for a sidecar with a keyword tree alone when the image has keywords.\n\n\
         With \"Make missing XMP sidecars when a folder is opened\" in Preferences, off by default, \
         Glimt makes them by itself, for the same file types. It looks in the folder opened and not \
         in its subfolders, only makes new sidecars, and never on memory cards, USB disks or \
         network folders. Stars given in Glimt go into them only when \"Also write stars to XMP \
         sidecars\" is on. The folder open when you turn it on is looked in the next time it is \
         opened. A sidecar you delete is made again the next time the folder is opened.\n\n\
         darktable and digiKam read these sidecars. Lightroom and other Adobe programs do not: for \
         a RAW file they read photo.xmp, which Glimt leaves alone.",
    ),
    (
        "Finding duplicates",
        "`D` (File → Find Duplicates) opens a window that compares the images in the list by:\n\n\
         - checksum (identical files; only files of the same size are read)\n\
         - name\n\
         - size\n\
         - dimensions\n\
         - how alike they look (95, 90 or 85%, from the thumbnails).\n\n\
         Turn on View → Include Subfolders This Session first to search a whole tree.\n\n\
         A row of boxes shows the steps of the search, and the line below it the step running \
         and its count.\n\n\
         Each file is compared once. Two names of one file, by a hard link or a path through a \
         link or a bind mount, are no duplicates of each other: trashing one would free no space, \
         or lose the only copy.\n\n\
         The groups found are listed; click a name to show it, check the ones to remove (or, \
         by checksum, check all but the first of each group) and move them to the trash or delete \
         them permanently. The permanent delete cannot be undone, so it always asks first, also \
         with Confirm permanent file delete off in Preferences; with Use no trash at all on, it \
         is the only one offered. When no file of a group would be left, the question \
         says so. Only the checksum finds copies, so in the other ways the \
         window warns before either. A copy is left alone when it, or a file of its group that \
         is not checked, changed after the search. \
         Afterwards a line above the groups tells how many files went, how many are or may still \
         be there, and whether any duplicates are left.",
    ),
    (
        "Themes",
        "View → Theme, or Theme at the top of Edit → Preferences, changes the look:\n\n\
         - Dark (the default)\n\
         - Light\n\
         - Desktop (light or dark and the accent colour as the desktop)\n\
         - Nord\n\
         - for low vision, High Contrast (white on black) and High Contrast Light (black on white), both with \
         larger text.\n\n\
         Themes are small text files:\n\n\
         - Save as Theme… writes the look shown as one to edit\n\
         - Open Themes Folder shows where they go (~/.config/glimt/themes)\n\
         - Get More Themes… opens the collection on GitHub.\n\n\
         Without an accent colour of its own, a theme takes the desktop's. When the desktop asks \
         for high contrast (GNOME's and KDE's accessibility settings), Glimt shows High Contrast \
         whatever theme is chosen; a box in Preferences turns that off.\n\n\
         Preferences also sets the size of the menus, lists and text, from 50 to 300 %, and makes \
         them larger still when GNOME's Large Text or text scaling is on.\n\n\
         View → Filter shows the images and thumbnails in greyscale, inverted or with more \
         contrast, and `Shift+G` goes to the next filter; the files stay as they are.",
    ),
    (
        "Projector",
        "Window → Projector opens a second window with only the image, for another screen or a \
         projector, while you browse in this one: it follows the shown image, the slideshow and, \
         when zoomed, shows the same part of the image.\n\n\
         Drag it to the other screen and press `F` or double-click it for full screen there (Wayland \
         lets no program choose the screen). `Esc` leaves full screen, and the arrow keys and the \
         slideshow keys work in it too.\n\n\
         A yellow ring shows on it where the pointer is over the image here, to point things out; \
         Window → Show the Pointer on the Projector turns it off.",
    ),
    (
        "Layouts",
        "View → Layout shows several images at once: two side by side, two above each other, or \
         four (2 × 2). `L` changes to the next, `U` to two above each other and `Y` back to one.\n\n\
         The first pane is the shown image; the others show the images that follow it in the list, \
         so with random order (`R`) they are random too.\n\n\
         Zoom and moving a zoomed image apply to every pane, with the mouse wheel and dragging \
         over any of them, and a click on a pane or `Alt`+arrow makes the image there the shown one. \
         The status bar tells about the pane under the pointer (outlined), else the first: its \
         size, place and zoom, with a small map of the panes beside it that shows which.\n\n\
         For each layout, the slideshow either changes all images together or one at a time, round \
         the panes; choose in the same menu, as well as Show File Names, in every pane or none. \
         With full screen (`F`) the panes fill the screen, as two or four borderless pictures.",
    ),
    (
        "Panels",
        "What the window shows beside the image:\n\n\
         - `T` shows thumbnails, Small, Medium or Large in View → Thumbnail Size\n\
         - `Ctrl+I` shows the file list as a grid of icons (`↑` and `↓` move a row)\n\
         - View → Show File Names Under Thumbnails turns the names in the grids off, so more \
         rows fit; a name still shows when the pointer rests on its thumbnail, and a screen \
         reader still reads it\n\
         - `G` shows the files as a grid of thumbnails in the image area: the arrow keys move in \
         it, `Enter` or a double-click shows the image there, and `Esc` or `G` goes back to the grid\n\
         - `Ctrl+T` shows the folders as a tree\n\
         - View → Include Subfolders This Session lists the images of every folder below until \
         Glimt quits (File → Open Folder Recursive… opens a folder with it on); Preferences → \
         Include subfolders when Glimt starts turns it on at each start. A link to a folder is \
         followed only when it leads to a folder inside the one opened, so a downloaded folder \
         cannot bring in your other folders. Refresh the folder when files change then watches the subfolders too\n\
         - View → Show Hidden Files lists files and folders whose names start with a dot\n\
         - `K` shows a histogram (RGB, brightness, off) and `J` makes it logarithmic\n\
         - `A` stops and starts animations\n\
         - `E` compares side by side: the next image, or the other of two selected files, at the \
         same zoom and position\n\
         - `Ctrl+K` the info panel (its GPS position opens a map)\n\
         - `Ctrl+E` a window with every EXIF field\n\
         - `Ctrl+H` hides the file list\n\
         - `F` or `F11` shows the image full screen, `Esc` leaves full screen.\n\n\
         In full screen the pointer hides when the mouse has been still for two seconds, and \
         comes back when it moves; while work goes on (a folder read or sorted, a file job) it \
         stays, as the busy pointer, and also while a window or menu is open. Preferences → \
         Image turns this off.\n\n\
         Buttons for the previous and the next image show at the sides of the image while the pointer \
         moves over it, and in full screen the zoom's at the bottom too. Previous and Next change \
         the image also when it is zoomed, where the arrow keys move the view. Preferences → Image turns them off.\n\n\
         In full screen, `I` shows or hides the name, place and EXIF over the image. Preferences → \
         Image info template says what it shows, in Geeqie's form: %name%, %keywords%, %camera%, \
         %taken% and the other fields that Preferences lists, | between parts that are left out when empty, \\n for a \
         new line, %% for a %.\n\n\
         Preferences → Custom window title makes the window's title from a template of %name%, \
         %path%, %folder%, %app% and %id% (what glimt --name or --remote reaches it by), such as \
         %app%: %folder%. Window → Set Window Title… gives \
         this window a template of its own until it closes, as glimt --remote title does.\n\n\
         Moving the pointer to the bottom (beside the zoom buttons, when they are on) shows a film \
         strip of the images around the shown one; a click on one shows it. Thumbnails are read from ~/.cache/thumbnails, which the file \
         manager shares; new ones are saved there only with Save new thumbnails on in \
         Preferences. They are small copies of the pictures, kept in the home folder after the \
         files: those of photos on an encrypted volume or a stick that is taken away stay \
         readable there, also after Remove thumbnails of deleted files, which keeps those of disks \
         not plugged in. Turn the setting off before looking at such photos.\n\n\
         With Remember file lists for faster loading on in Preferences, the list of each folder \
         or tree read whole is kept in ~/.cache/glimt/lists, one for each order, and one more with \
         hidden files shown, with the files of every type, also those the Types menu does not \
         show. A folder opened again shows that list at once while it is read again, and \
         the list read then takes its place, with the image shown and the selection. Until it \
         has come, actions on the files (delete, move, rename, keywords) wait, and so do the \
         thumbnails. On a network share mounted with cifs (SMB), NFS or sshfs what each folder holds is kept there too, \
         as soon as it is read, and a folder whose modification time is the same is not read again, \
         so a large tree is read once, also when Glimt was closed before it had read all of it; \
         Refresh (F5) reads every folder; use it when a share does not show a new file, as some \
         do not change a folder's time. The lists name the files of each folder, so turn the setting off before \
         looking at private folders. Clear saved lists removes them all, and so does turning \
         the setting off.\n\n\
         View also shows or hides the toolbar, the status bar and the folder path, and \
         Preferences the search \
         field and each file's size and date in the list. While a folder is read, a thin line \
         pulses at the bottom of the file list; Preferences turns it off, and it is left out when \
         the desktop asks for less motion (animations off). A click opens a menu; with one open, \
         pointing at another opens that, and it closes a moment after the pointer leaves. \
         Preferences can put all menus behind one button, in one row with the toolbar, and can \
         let Glimt draw the title bar itself in the row of the menus: drag the window by the \
         title or resize it at its edges, and double-click the title to maximize it. Full \
         screen, also the projector's, keeps the screen saver off, unless Preferences say \
         otherwise.",
    ),
    (
        "Colour",
        "Photos with an ICC profile (Adobe RGB, Display P3 …) are shown in their own colours: \
         converted to sRGB, or, for a calibrated or wide-gamut screen, straight to the screen \
         profile chosen under View → Colour Management (also in Preferences).\n\n\
         The desktop's screen profile, which GNOME and KDE keep in colord, goes before the chosen \
         one when there is one; Use the desktop's screen profile off leaves it out.\n\n\
         A photo without one whose EXIF says Adobe RGB, as from a camera set to it, is taken as \
         Adobe RGB; other images without one as sRGB, or the profile chosen there for them (Adobe \
         RGB, Display P3 or a file). Use the image's own profile off takes that one for every \
         image. Thumbnails follow neither of these two: they show each image in its own \
         colours, as other programs show them, with images without a profile as sRGB.\n\n\
         The info panel (`Ctrl+K`) says which profile an image is shown from. The rendering intent \
         there decides how colours the target cannot show are brought in; only profiles with \
         tables for each intent (LUT profiles) tell them apart.\n\n\
         With a screen profile every image is converted, a few milliseconds each in the \
         background; files Glimt writes and the thumbnails it shares with other programs stay \
         sRGB.",
    ),
    (
        "Screen readers",
        "With the accessibility feature (in the packages), a screen reader such as Orca reads the \
         menus, buttons, lists and dialogs.\n\n\
         The image itself is read as its alt text, its name and place in the list, its stars, \
         keywords, comment and extended description, again each time you browse: the image area \
         keeps the keyboard focus while nothing else has it, and the arrow keys and every shortcut \
         still work there. The grid of thumbnails in the image area (`G`) reads out the chosen \
         image the same way. The notices at the foot of the image, such as a copy that failed \
         or an action the search stops, are read out as they come, without moving the focus.\n\n\
         `Tab` moves to the panels and menus, and a ring in the accent colour shows where the \
         keyboard focus is; a click puts it away. Write the alt text yourself in the info panel, \
         or let a tool write it (see Tools).",
    ),
    (
        "Preferences",
        "Edit → Preferences (`Ctrl+O`) has the settings: preloading, slideshow, thumbnails, the \
         theme, what is shown, window and memory use, and how deleting works.\n\n\
         The search field at the top takes the keys when Preferences opens: only the sections \
         with every word typed show, in English or in the language shown, and Keyboard shortcuts \
         only the actions it finds. `Esc` clears it, and closes Preferences when it is empty.\n\n\
         Language: the interface in English, Czech, Danish, Dutch, Finnish, French, German, \
         Icelandic, Italian, Norwegian bokmål and nynorsk, Polish, Brazilian Portuguese, Spanish \
         or Swedish, by the system's language (LANG) or as chosen; a text not translated shows in \
         English, and this manual stays English. \
         All but English and Norwegian bokmål are machine translations, which a line there says. \
         Under Keyboard shortcuts, Change gives an action the next key you press; \
         Reset gives it Geeqie's keys back.\n\n\
         Memory use at the top sets several at once:\n\n\
         - Low decodes one image at a time and preloads one on each side\n\
         - Medium (the default) four and two\n\
         - High eight and five.\n\n\
         A slideshow does not preload on each side. It reads ahead the images it shows next, in \
         random order too: the next slide and as many after it as the setting says, and the one \
         `←` goes back to. So with five, that is the next six and one back.\n\n\
         Details shows them, and other values are Custom. One malloc arena among them is \
         glibc's limit on its memory pools (M_ARENA_MAX); with another C library or allocator it \
         does nothing, and the setting one_malloc_arena is ignored. On slow storage such as SMB or NFS \
         shares, Medium or High keep browsing quick, as the next images are read while you look; \
         Low waits for each file.\n\n\
         CPU use below it:\n\n\
         - Power saving makes thumbnails one at a time and runs searches, the EXIF index, Find \
         Duplicates and pan view on two cores, kinder to a laptop battery\n\
         - Balanced (the default) makes two thumbnails at once and runs the rest on every core\n\
         - Full makes thumbnails on every core too.\n\n\
         It takes effect at once.",
    ),
    (
        "Command line",
        "glimt [OPTIONS] [FILE_OR_FOLDER …] opens a file with the rest of its folder, a folder at \
         its first image, or several folders as one list (glimt ~/Holiday ~/Family).\n\n\
         The options before them start it a certain way: glimt --fullscreen --layout 2x2 --random \
         --slideshow ~/Pictures shows four random images at a time on the whole screen, and glimt \
         --slideshow show.txt plays a list in its order. As in Geeqie, they may also come after \
         the files (glimt a.jpg --fullscreen); after -- every argument is a file.\n\n\
         glimt --remote COMMAND sends a command to the Glimt used last, glimt --remote-all to \
         every one: next, previous, slideshow or open PATH from a script or a desktop shortcut. \
         current, selection and select PATH … tell a script (or an AI assistant) what is shown and \
         selected, or select files for you; they print each path followed by a NUL byte, and none \
         of them changes a file. info, or info FILE …, prints what Glimt knows about the image \
         shown or the files named: a line for each key, such as file_size, modified, width, stars, \
         keywords, comment or exif.camera, with a tab before its value, and a blank line after \
         each file. The keys stay the same, so a script can read them. A backslash, tab, line \
         feed or carriage return in a value is written as \\\\, \\t, \\n or \\r, and a ; inside a \
         keyword as \\;. run ACTION does an action by its name in your own keys, such \
         as glimt --remote run ZoomIn or run ImageAreaGrid; glimt --action-list lists the \
         actions it takes with their labels. They are those that change no file, sidecar, mark \
         or collection, not even through a window you then click in, and run does nothing while \
         a dialog asks you or you type in a text field.\n\n\
         A command is done when the window has taken it, and what it writes, such as the \
         settings, is written after that. glimt --wait --remote COMMAND waits until that work \
         has ended, and exits with 3 and the reason when a write failed meanwhile, so a script \
         knows that the change was kept.\n\n\
         They reach only the Glimt windows of the same user on this computer, through a private \
         socket, never over the network; for another computer, run the command there (ssh). \
         Several can be told apart by name: start them with glimt --name left and glimt --name \
         right, and glimt --name left --remote slideshow reaches only the left one. Windows that \
         share a name all do what is sent to it. Window → Set Window Name…, or glimt --remote \
         name NAME, gives a window a new name, and an empty one leaves it with none. With \
         remote control off in Preferences, a window listens while it has a name, as with \
         --name at start, and stops when the name is taken away. glimt \
         --remote-all identify shows each window's name, or its process ID when it has none, \
         which --name reaches it by too. A window that shares its name with one started before \
         it shows its own ID beside the name, as left (4242), and --name 4242 reaches it \
         alone.\n\n\
         glimt --kiosk is for a picture screen: full screen with only the image, browsing and the \
         slideshow but nothing that changes files, and no way out but glimt --remote quit (in a \
         kiosk session such as cage or GNOME Kiosk, the desktop's keys are gone too). Where remote \
         control cannot work, without $XDG_RUNTIME_DIR, `Ctrl+Q` closes it. glimt --remote stays \
         the operator's control of a kiosk: open, subfolders, random, the slideshow, next and \
         previous, title and the queries work, but fullscreen and a run of an action the kiosk \
         does not allow are refused.\n\n\
         glimt --lock-settings, or a file /etc/glimt/lock-settings put there by the administrator, \
         is for a shared computer: Preferences do not open, and what is changed in the menus lasts \
         only until Glimt closes.\n\n\
         glimt --check-config tells what is wrong in the settings file, line by line, and Glimt \
         tells the first of these problems when it starts. Under a heading of its own, \
         --check-config also lists the tools and added formats that have %f only inside quotes; \
         these do not change its exit code. man glimt says more, with examples. The options and \
         commands:",
    ),
];

/// What, Glimt, Geeqie. Shown in the Help Manual (F1).
const DIFFERENCES: &[(&str, &str, &str)] = &[
    (
        "Language",
        "English and fourteen more (Czech, Danish, German, French, Polish …), by LANG or chosen \
         in Preferences; the manual in English",
        "Some 40 languages by LANG only",
    ),
    (
        "R",
        "Toggles random order in the slideshow, also while it runs",
        "Nothing since Geeqie 3.2; Refresh before",
    ),
    ("Refresh", "F5", "Ctrl+R since Geeqie 3.2; R before"),
    (
        "Status bar",
        "1800 × 1200 · 920.0 kB · 5 / 16",
        "( 1800 x 1200 ) 920,000 bytes [5/16]",
    ),
    // Glimt keeps the keys that Geeqie 3.2 changed. These rows give each one, as Geeqie's
    // data/accels.ini has it at the tags v3.1 and v3.2.
    (
        "Ctrl+C",
        "Copies the selected files to a folder",
        "Copies their paths since Geeqie 3.2; copying to a folder has no key",
    ),
    (
        "Ctrl+M",
        "Moves the selected files to a folder",
        "Nothing since Geeqie 3.2, where Move is Ctrl+Shift+M",
    ),
    (
        "Ctrl+R",
        "Renames the selected files",
        "Refresh since Geeqie 3.2, where Rename is F2",
    ),
    (
        "Ctrl+T",
        "Shows the folders as a tree",
        "Thumbnails on and off; the folder tree is Ctrl+Shift+T since Geeqie 3.2",
    ),
    (
        "Ctrl+O",
        "Preferences",
        "Open File; Preferences is Ctrl+, since Geeqie 3.2",
    ),
    (
        "V",
        "Full screen, as F and F11",
        "View in a new window; no longer full screen since Geeqie 3.2",
    ),
    (
        "Backspace, Shift+Space",
        "Backspace shows the previous image, Shift+Space the next, as Space",
        "Shift+Space shows the previous image since Geeqie 3.2, and Backspace nothing",
    ),
    (
        "Slideshow faster and slower",
        "Ctrl+= and Ctrl+-",
        "+ (Shift+=) and - since Geeqie 3.2, where Ctrl+= and Ctrl+- zoom",
    ),
    (
        "Ctrl+Shift+← and →",
        "Nothing",
        "The previous and next folder, since Geeqie 3.2",
    ),
    (
        "Ctrl+Shift+S",
        "Save As",
        "Also saves a collection under another name in its file list, since Geeqie 3.2",
    ),
    (
        "/",
        "Puts the cursor in the search field",
        "Search and Run Command",
    ),
    (
        "Remote control",
        "glimt --remote with next, previous, first, last, slideshow, random, fullscreen (each also \
         with on or off), subfolders on|off, open, title, name, identify, quit, current, \
         selection, select, info or run ACTION (an action that changes no file); --remote-all sends it to every window",
        "The options themselves go to the running Geeqie (geeqie --next, --tell, \
         --get-selection, --file= …), and there are many more",
    ),
    (
        "Shift+G",
        "Goes to the next view filter: greyscale, inverted, more contrast, none",
        "Greyscale on and off",
    ),
    (
        "Random order",
        "R, the View menu and Preferences",
        "Only in Preferences",
    ),
    (
        "Thumbnail size",
        "Small, Medium or Large, in View → Thumbnail Size and in Preferences",
        "One of a list of fixed sizes, from 24×24 to 256×256, in Preferences only",
    ),
    (
        "File names in the grid",
        "View → Show File Names Under Thumbnails, also in Preferences; for every grid",
        "Show filename text in the icon view's right-click menu",
    ),
    (
        "Arrow keys",
        "←/↑ previous, →/↓ next image; they move a zoomed image that is larger than the window",
        "Scroll a zoomed image, move in the file list",
    ),
    (
        "Mouse wheel",
        "Zooms by default; a setting makes it go to the next or previous image",
        "Next or previous image",
    ),
    (
        "Esc / Q",
        "Stops the slideshow and leaves full screen; never quits",
        "Esc leaves full screen; Q shows four panes, and no longer leaves full screen since \
         Geeqie 3.2",
    ),
    (
        "Slideshow delay",
        "Whole seconds 1–60, Ctrl+= / Ctrl+- change it by 1 s",
        "Tenths of a second, Faster/Slower change it by 0.5 s",
    ),
    (
        "Browsing in a slideshow",
        "The new image gets the full delay; ← and → go back and forth through the images shown; \
         ←, →, Home and End clear the selection, also with Shift",
        "",
    ),
    (
        "Include Subfolders This Session",
        "Follows a link to a folder only when it leads inside the folder opened, and reads each \
         folder once",
        "Follows every link to a folder",
    ),
    (
        "Small images",
        "\"Enlarge small images to fit the window\", on by default",
        "\"Allow enlargement\"",
    ),
    (
        "Order of a collection",
        "Drag and drop in the file list, or Ctrl+Shift+↑, ↓, Home and End; saved at once",
        "Drag and drop in the collection window",
    ),
    (
        "Deleting in a collection",
        "A file deleted takes its entry out of the collection shown; Undo (Ctrl+Z) puts it back \
         in its place. Other collections keep theirs",
        "The open collection drops the entry, unsaved and without undo, and asks to save the \
         change when it is closed. Other collections keep theirs",
    ),
    (
        "An image twice in a collection",
        "A collection file that names an image twice (edited by hand) shows it once, and writes \
         it once at its next change",
        "Shows and keeps both entries",
    ),
    (
        "Close Window (Ctrl+W)",
        "Same as Quit (one window per process)",
        "Closes one of several windows",
    ),
    (
        "Keypad / and *",
        "/ puts the cursor in the search field, as the other /; * does nothing (+ and - zoom, as in Geeqie)",
        "Zoom 1:1 and fit",
    ),
    (
        "Marks and stars (marks feature)",
        "1–6 toggle, Ctrl+1–6 select, Alt+0–5 stars (main keyboard); kept in ~/.local/share/glimt/marks; mark: and stars: in the search field",
        "Alt+keypad for stars, kept in XMP; marks filter buttons",
    ),
    (
        "Copy, Move (Ctrl+C, Ctrl+M)",
        "Target folder from a file dialog; never overwrites",
        "Own dialog",
    ),
    (
        "Files of one name",
        "photo.cr2 and photo.jpg are two files; photo.jpg.xmp follows photo.jpg, and Lightroom's \
         photo.xmp follows the RAW file",
        "Grouped as one entry (File Filters → Grouping), moved, copied, renamed and deleted together",
    ),
    (
        "New Window (Ctrl+N)",
        "A new process in the same folder",
        "A new window in the same process, saved layouts",
    ),
    (
        "Keywords and comment",
        "In the info panel (Ctrl+K) with a keyword tree, whose boxes show the shown image's \
         keywords; kept in the sidecar photo.jpg.xmp; found by exif: searches",
        "Info sidebar with a keyword tree that can also mark images and hide keywords; kept in \
         the image, a sidecar or Geeqie's own folder",
    ),
    (
        "Crop (Shift+C)",
        "Edit → Crop…: a part dragged over the image is saved as a copy beside it, NAME-cropped",
        "A plugin on a selection drawn over the image",
    ),
    (
        "Save As (Ctrl+Shift+S)",
        "File → Save As…: another format (JPEG, PNG, WebP), smaller, without EXIF and GPS",
        "None; a plugin (Edit → Plugins) can convert or resize",
    ),
    (
        "Copy for Sharing",
        "File → Copy for Sharing…: copies of the selection without the tags left out (place, \
         camera, dates …), the image data unchanged, the sidecar's alt text inside",
        "None; a plugin (Edit → Plugins) can run exiftool",
    ),
    (
        "Print (Ctrl+P)",
        "Its own dialog with a preview of the first page: 1 or 2 to 20 images per page, image and \
         page text from templates, paper, orientation, margins, two-sided; to a CUPS printer or \
         a PDF file; no font choice",
        "GTK print dialog: several images per page, image and page text with a font, page setup",
    ),
    (
        "Set as Wallpaper",
        "File → Set as Wallpaper, through the desktop portal",
        "A plugin (Edit → Plugins)",
    ),
    (
        "Folder path",
        "A button for each folder, which opens it; a click after them types a path",
        "A text field to type a path in",
    ),
    (
        "Open Recent",
        "The last ten folders and collections",
        "Collections only",
    ),
    (
        "Tools (plugins)",
        "Desktop files in ~/.local/share/glimt/tools, in Edit → Tools; no hotkeys or menu paths",
        "Desktop files in geeqie/applications, also with hotkeys, filters and menu paths",
    ),
    (
        "Sort manager (Shift+S)",
        "Copies or moves; kept in ~/.config/glimt/sort-folders",
        "Also links, copies the path, and undoes the last one",
    ),
    (
        "Pan view (Ctrl+J)",
        "A timeline by day, or a calendar, in a window over the main one",
        "Its own window: timeline, calendar, folder tree and grid, with zoom",
    ),
    (
        "Collections (C, O)",
        "Shown in the file list of the main window; C makes one of the selected files; saved at every change",
        "Own window: C opens an empty one, S saves, drag to change the order",
    ),
    (
        "Find Duplicates (D)",
        "Compares the images in the list, hard links of one file as one file; checked files go \
         to the trash. Check all but the first is offered only by checksum, and the trash warns \
         first in the other ways, which group images that may differ",
        "Files and folders dropped on its window; more methods, two sets, results to a \
         collection; hard links of one file are duplicates; Select group 2 duplicates in \
         every method, deleted without a warning about it",
    ),
    (
        "Layouts (View → Layout)",
        "1, 2 side by side, 2 above each other or 2 × 2, from the list; the slideshow changes them together or in turn",
        "Split view (E, U, Y) with a file list for each pane; one image in a slideshow",
    ),
    (
        "Images as icons (Ctrl+I)",
        "Ctrl+I switches between list and icons",
        "Ctrl+I icons, Ctrl+L list",
    ),
    (
        "Thumbnails in the image area (G)",
        "A grid of thumbnails where the image is; Enter or a double-click shows the image there, \
         Esc goes back to the grid",
        "None",
    ),
    (
        "Search field",
        "Above the file list; fuzzy (like fzf) by default, re: for a regular expression, exif:, \
         mark:, stars: and date:, combined with -, | and ( ); the .* button beside it (or a \
         setting) makes it a regular expression always, as Geeqie's, with a Case checkbox beside it",
        "File filter (View → Show File Filter): a regular expression, with a Case checkbox",
    ),
    (
        "Undo (Ctrl+Z)",
        "The last move to the trash, move or rename in this window",
        "None",
    ),
    (
        "Folders",
        "Right-click in the list or the tree: rename, or move to the trash with all in it; never \
         deleted permanently",
        "Rename and delete (to the trash or permanently, as for files) in the folder pane's menu",
    ),
    (
        "Fit the width (H) and height (W)",
        "Modes that stay for the next images until X, with Fill the View as a third, as \
         ImageGlass has them",
        "One zoom of the shown image",
    ),
    (
        "Menu bar",
        "With a menu open, pointing at another opens it; the menu closes a moment after the \
         pointer leaves the bar and the menus",
        "Pointing at another opens it too; a menu stays open until a click",
    ),
    (
        "One row at the top",
        "Two settings in Preferences → Look, both off: all menus behind one button in the row of \
         the toolbar, and a title bar that Glimt draws in the row of the menus",
        "The menus in a row, under the desktop's title bar",
    ),
    (
        "File types",
        "Types menu beside the sort menu: images, RAW and videos; a file opened directly is \
         listed whatever it says",
        "File classes in the file filter, and each file type in Preferences → File Filters",
    ),
    (
        "Hidden files",
        "View → Show Hidden Files, for files and folders; off by default; no key (Ctrl+H hides \
         the file list)",
        "Preferences → Files, and the folder pane's menu",
    ),
    (
        "A new name starting with a dot",
        "Refused in Rename, Rename Many, New Folder and Rename Folder unless hidden files are \
         shown, as the list would hide the file",
        "Taken",
    ),
    (
        "Compare (E)",
        "E shows the next image (or the other of two selected) beside the shown one, at the same zoom \
         and offset; U and Y as in Geeqie; L the next layout; a click on a pane or Alt+arrow shows \
         the image there in the first pane",
        "E, U and Y split into panes with an image each; Y back to one",
    ),
    (
        "Colour management",
        "The image's own profile, Adobe RGB from its EXIF, or a chosen one for images without, \
         to sRGB or a screen profile, the desktop's from colord when it has one; the profile \
         used is in the info panel; absolute colorimetric is shown as relative colorimetric",
        "The same, with the profile used in the status bar, the desktop's from X \
         (_ICC_PROFILE, so not on Wayland), and absolute colorimetric keeping the paper white \
         of the profile",
    ),
    (
        "Files on the clipboard",
        "Select → Copy Files to Clipboard copies them for a file manager; no Cut (Ctrl+X)",
        "Ctrl+C copies, Ctrl+X cuts",
    ),
    (
        "Histogram (K, J)",
        "In the image's corner: K cycles off, RGB and brightness, J logarithmic",
        "In the overlay: K cycles channels, J modes",
    ),
    (
        "Behind the image",
        "A colour, or a blurred, dark copy of the image (Preferences → Look; off by default)",
        "A colour",
    ),
    (
        "Buttons over the image",
        "Previous and Next at the sides while the pointer moves or after a tap, and the zoom in full \
         screen; Preferences → Image turns them off",
        "None",
    ),
    (
        "Image info in full screen (I)",
        "On or off; its template has no :limit, :extra or markup",
        "I cycles through several overlay layouts; :limit, :extra and markup in the template",
    ),
    (
        "Window title",
        "\"name - Glimt\", or a template of %name%, %path%, %folder%, \
         %app% and %id% (Preferences), or one window's own (Window → Set Window Title…)",
        "The image name and Geeqie; no title of the user's own",
    ),
    (
        "Thumbnail cache",
        "The shared ~/.cache/thumbnails; new ones are saved only if the setting is on",
        "Own cache, or the shared one",
    ),
    (
        "Refresh on change",
        "Setting, on by default; checks the open folders once a second, and with Include \
         Subfolders up to 1,000 subfolders a second in turn",
        "Setting",
    ),
];

const MOUSE: &[(&str, &str)] = &[
    ("Mouse wheel", "Zoom, or next/previous image (Preferences)"),
    ("Ctrl+mouse wheel", "Zoom"),
    ("Drag", "Move a zoomed image"),
    ("Double-click", "Full Screen"),
    ("Ctrl+click in the list", "Select or unselect a file"),
    (
        "Shift+click in the list",
        "Select the files from the last one clicked",
    ),
    (
        "Drag in the grid of icons",
        "Select with a rectangle (Ctrl or Shift: add to the selection)",
    ),
    (
        "Drag in a collection's list",
        "Move the images to another place",
    ),
];

/// Libraries and assets Glimt is built with, and their licenses.
const CREDITS: &[(&str, &str, &str)] = &[
    (
        "egui / eframe",
        "Emil Ernerfeldt and contributors",
        "MIT or Apache-2.0",
    ),
    (
        "winit, glutin",
        "The winit and glutin contributors",
        "Apache-2.0",
    ),
    ("sctk-adwaita", "Window frame on Wayland", "MIT"),
    (
        "AccessKit (accessibility builds)",
        "The AccessKit contributors: screen readers",
        "MIT or Apache-2.0",
    ),
    (
        "image, png, zune-jpeg",
        "The image-rs and zune contributors",
        "MIT or Apache-2.0",
    ),
    ("fast_image_resize", "Kirill Kuzminykh", "MIT or Apache-2.0"),
    (
        "jpeg-decoder, tiff",
        "The image-rs contributors",
        "MIT or Apache-2.0; MIT",
    ),
    ("moxcms", "Radzivon Bartoshyk", "BSD-3-Clause or Apache-2.0"),
    ("regex", "The Rust Project Developers", "MIT or Apache-2.0"),
    ("arboard", "The arboard contributors", "MIT or Apache-2.0"),
    (
        "resvg, usvg (SVG builds)",
        "The resvg authors",
        "Apache-2.0 or MIT",
    ),
    (
        "jxl-oxide (JPEG XL builds)",
        "Wonwoo Choi",
        "MIT or Apache-2.0",
    ),
    (
        "Inter",
        "The Inter Project Authors",
        "SIL Open Font License 1.1",
    ),
    ("Phosphor Icons", "Phosphor Icons", "MIT"),
    ("Ubuntu font", "Dalton Maag", "Ubuntu Font Licence 1.0"),
    ("emoji-icon-font, Hack", "Font authors", "MIT"),
    (
        "ffmpeg (optional, run as a program)",
        "The FFmpeg developers",
        "LGPL-2.1 or GPL",
    ),
];

/// Decoded once in a thread of their own. `None` inside when the logo could not be decoded.
static LOGO_PIXELS: std::sync::OnceLock<Option<egui::ColorImage>> = std::sync::OnceLock::new();

/// (label, key, width in key units); `None` keys are drawn but never used.
type Row = &'static [(&'static str, Option<Key>, f32)];

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Manual,
    Shortcuts,
    Keymap,
    About,
}

impl Page {
    fn title(self) -> ShownText {
        // The window's title in the interface's language; the pages themselves stay English.
        crate::support::lang::tr(match self {
            Page::Manual => "Help Manual",
            Page::Shortcuts => "Keyboard Shortcuts",
            Page::Keymap => "Keyboard Map",
            Page::About => "About Glimt",
        })
    }
}

/// How the keyboard map's key is used, which its look shows.
#[derive(Clone, Copy)]
enum KeyUse {
    /// Without Ctrl, Shift or Alt.
    Alone,
    /// Only with Ctrl, Shift or Alt.
    WithModifiers,
    Unused,
}

impl KeyUse {
    /// The fill of the key and the colour of its name on it. A key used alone is filled with the
    /// selection's colour, one used with modifiers has a tint of it, and an unused key no fill,
    /// under the dim text.
    fn look(self, visuals: &egui::Visuals) -> (egui::Color32, egui::Color32) {
        match self {
            KeyUse::Alone => (visuals.selection.bg_fill, visuals.selection.stroke.color),
            KeyUse::WithModifiers => (
                visuals.selection.bg_fill.gamma_multiply(0.45),
                visuals.strong_text_color(),
            ),
            KeyUse::Unused => (
                visuals.widgets.inactive.weak_bg_fill,
                visuals.weak_text_color(),
            ),
        }
    }
}

/// Closing the window sets `page` to `None`. The keys shown leave out the Delete key when
/// `delete_key` is off, as the keys read do.
pub fn window(ctx: &egui::Context, page: &mut Option<Page>, delete_key: bool) {
    let Some(shown) = *page else { return };
    let mut open = true;
    let drawn = crate::ui::menus::window(shown.title())
        .id(egui::Id::unique("help"))
        .open(&mut open)
        .collapsible(false)
        .default_width(560.0)
        .default_height(520.0)
        .show(ctx, |ui| {
            crate::ui::menus::framed_buttons(ui);
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::vertical().show(ui, |ui| match shown {
                Page::Manual => manual(ui),
                Page::Shortcuts => shortcuts(ui, delete_key),
                Page::Keymap => keymap(ui, delete_key),
                Page::About => about(ui),
            });
        });
    // Noted by its title, so the release tests see which help window is open.
    if let Some(drawn) = drawn {
        crate::support::test_hooks::noted(&drawn.response, &shown.title());
    }
    if !open {
        *page = None;
    }
}

fn manual(ui: &mut egui::Ui) {
    for (heading, text) in MANUAL {
        ui.show_strong(english(heading));
        ui.show_parts(&paragraphs(ui, text));
        // The same lists as glimt --help, so they are never behind.
        if *heading == "Command line" {
            table(ui, "options", crate::cli::START_OPTIONS);
            ui.add_space(4.0);
            table(ui, "commands", crate::features::remote::COMMANDS);
        }
        ui.add_space(6.0);
    }
    crate::ui::menus::collapsing(english("Differences from Geeqie")).show(ui, |ui| {
        grid(ui, "differences", 3).show(ui, |ui| {
            ui.show_strong(ShownText::default());
            ui.show_strong(english("Glimt"));
            ui.show_strong(english("Geeqie"));
            ui.end_row();
            for (what, glimt, geeqie) in DIFFERENCES {
                ui.show_label(english(what));
                ui.show_label(english(glimt));
                ui.show_label(english(geeqie));
                ui.end_row();
            }
        });
    });
}

/// Each line on its own, so that an item of a list ("- ") wraps onto rows that start under its
/// text, not under the dash. A key's name stands between backticks in the manual, such as `Ctrl+N`,
/// and is drawn as a key cap without them.
fn paragraphs(ui: &egui::Ui, text: &'static str) -> Vec<ShownPart> {
    let (format, cap) = (body_format(ui), key_cap_format(ui));
    let font = &format.font_id;
    let dash = (ui.ctx()).fonts_mut(|f| f.glyph_width(font, '-') + f.glyph_width(font, ' '));
    let mut parts = Vec::new();
    for line in text.split_inclusive('\n') {
        let wrap_indent = if line.starts_with("- ") { dash } else { 0.0 };
        // Every second piece between the backticks is a key's name.
        for (i, piece) in line.split('`').enumerate() {
            if !piece.is_empty() {
                let format = if i % 2 == 1 { &cap } else { &format };
                parts.push(ShownPart {
                    text: english(piece),
                    format: format.clone(),
                    wrap_indent,
                });
            }
        }
    }
    parts
}

/// Its columns share the window's width, so long texts wrap and the window can be made narrow.
fn grid(ui: &egui::Ui, id: &str, columns: usize) -> egui::Grid {
    let each = ui.available_width() / columns as f32 - ui.spacing().item_spacing.x;
    egui::Grid::new(id)
        .striped(true)
        .max_col_width(each.max(80.0))
}

/// Two columns, the first in code.
fn table(ui: &mut egui::Ui, id: &str, rows: &[(&'static str, &'static str)]) {
    grid(ui, id, 2).show(ui, |ui| {
        for (what, does) in rows {
            ui.show_styled(ShownText::untranslated(what), egui::RichText::code);
            ui.show_label(english(does));
            ui.end_row();
        }
    });
}

/// Every shortcut of an action on one row, in menu order, then the mouse.
fn shortcuts(ui: &mut egui::Ui, delete_key: bool) {
    let ctx = ui.ctx().clone();
    let mut rows: Vec<(Action, Vec<ShownText>)> = Vec::new();
    // Remove from Collection is listed also outside a collection, as its key works in one.
    for (action, mods, key) in shortcuts_in_effect(delete_key, true) {
        let text = ShownText::keys_of(&ctx, &egui::KeyboardShortcut::new(mods, key));
        match rows.iter_mut().find(|r| r.0 == action) {
            Some(row) => row.1.push(text),
            None => rows.push((action, vec![text])),
        }
    }
    rows.sort_by_key(|r| r.0 as usize);
    let (cap, between) = (key_cap_format(ui), body_format(ui));
    grid(ui, "shortcuts", 2).show(ui, |ui| {
        for (action, keys) in rows {
            let mut parts = Vec::new();
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    parts.push(ShownPart {
                        text: english(", "),
                        format: between.clone(),
                        wrap_indent: 0.0,
                    });
                }
                parts.push(ShownPart {
                    text: key,
                    format: cap.clone(),
                    wrap_indent: 0.0,
                });
            }
            ui.show_parts(&parts);
            ui.show_label(action.label());
            ui.end_row();
        }
        for (what, does) in MOUSE {
            ui.show_label(english(what));
            ui.show_label(english(does));
            ui.end_row();
        }
    });
}

/// In the box of inline code, outlined in the weak text's colour, which every theme sets apart from
/// the box.
fn key_cap_format(ui: &egui::Ui) -> egui::TextFormat {
    let code = ui.visuals().code;
    egui::TextFormat {
        background: code.bg_color,
        expand_bg: 0.0,
        background_margin: code.margin,
        background_corner_radius: code.corner_radius,
        background_stroke: egui::Stroke::new(1.0, ui.visuals().weak_text_color()),
        ..body_format(ui)
    }
}

/// In the label's own colour.
fn body_format(ui: &egui::Ui) -> egui::TextFormat {
    egui::TextFormat::simple(
        egui::TextStyle::Body.resolve(ui.style()),
        egui::Color32::PLACEHOLDER,
    )
}

/// The keys Glimt uses are highlighted; hover a key to see what it does.
fn keymap(ui: &mut egui::Ui, delete_key: bool) {
    ui.show_label(english(
        "Highlighted keys do something; bright ones also without Ctrl, Shift or Alt.",
    ));
    ui.show_label(english("Hover a key to see its actions."));
    ui.add_space(8.0);
    let unit = 34.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(unit * 19.5, unit * 6.6), egui::Sense::hover());
    // Once for the map, not twice for each of its keys.
    let all = shortcuts_in_effect(delete_key, true);
    let draw = |ui: &mut egui::Ui, label: &'static str, key: Option<Key>, at: egui::Rect| {
        let actions: Vec<ShownText> = key
            .map(|k| {
                all.iter()
                    .copied()
                    .filter(|s| s.2 == k)
                    .map(|(a, m, k)| {
                        let keys = ShownText::keys_of(ui.ctx(), &egui::KeyboardShortcut::new(m, k));
                        ShownText::join([&keys, &a.label()], &english(": "))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let plain =
            key.is_some_and(|k| all.iter().any(|s| s.2 == k && s.1 == egui::Modifiers::NONE));
        let used = match (plain, actions.is_empty()) {
            (true, _) => KeyUse::Alone,
            (false, false) => KeyUse::WithModifiers,
            (false, true) => KeyUse::Unused,
        };
        let (fill, color) = used.look(ui.visuals());
        let r = at.shrink(2.0);
        ui.painter().rect_filled(r, 4.0, fill);
        ui.painter().show_text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            english(label),
            egui::FontId::proportional(12.0),
            color,
        );
        if !actions.is_empty() {
            let id = ui
                .scope_id()
                .with(("key", label, at.min.x as i32, at.min.y as i32));
            ui.interact(r, id, egui::Sense::hover())
                .tip(ShownText::join(&actions, &english("\n")));
        }
    };
    for (y, row) in ROWS.iter().enumerate() {
        let mut x = 0.0;
        // A gap under the function keys, as on a keyboard.
        let top = rect.min.y + y as f32 * unit + if y > 0 { unit * 0.3 } else { 0.0 };
        for &(label, key, width) in *row {
            let at = egui::Rect::from_min_size(
                egui::pos2(rect.min.x + x * unit, top),
                egui::vec2(width * unit, unit),
            );
            if !label.is_empty() {
                draw(ui, label, key, at);
            }
            x += width;
        }
    }
    let left = rect.min.x + 15.5 * unit;
    for (y, row) in NAV.iter().enumerate() {
        for (x, &(label, key)) in row.iter().enumerate() {
            let min = egui::pos2(left + x as f32 * unit, rect.min.y + (1.3 + y as f32) * unit);
            draw(
                ui,
                label,
                Some(key),
                egui::Rect::from_min_size(min, egui::vec2(unit, unit)),
            );
        }
    }
    for (label, key, x, y) in ARROWS {
        let min = egui::pos2(left + x * unit, rect.min.y + (4.3 + y) * unit);
        draw(
            ui,
            label,
            Some(key),
            egui::Rect::from_min_size(min, egui::vec2(unit, unit)),
        );
    }
}

fn about(ui: &mut egui::Ui) {
    // The logo as tall as the five lines beside it, so the two line up.
    ui.horizontal(|ui| {
        if let Some(logo) = logo(ui.ctx()) {
            let tall = 5.0 * ui.text_style_height(&egui::TextStyle::Body)
                + 4.0 * ui.spacing().item_spacing.y;
            ui.add(egui::Image::new(&logo).fit_to_exact_size(egui::vec2(tall, tall)));
        }
        ui.vertical(|ui| {
            ui.show_heading(english(concat!("Glimt ", env!("CARGO_PKG_VERSION"))));
            ui.show_label(english("A fast, memory-frugal image viewer for Linux."));
            ui.show_label(english("Glimt is Norwegian for \"glimpse\": a quick look."));
            ui.show_weak(english("Copyright © 2026 Hans-Henry Jakobsen"));
            // Opened by the desktop's browser (gio, xdg-open), as Show on OpenStreetMap.
            ui.horizontal(|ui| {
                for (text, url) in [
                    ("glimt.pario.no", "https://glimt.pario.no"),
                    (
                        "MIT License",
                        "https://github.com/thornbux/glimt/blob/main/LICENSE",
                    ),
                ] {
                    if crate::ui::menus::link(ui, english(text))
                        .tip(english(url))
                        .clicked()
                    {
                        crate::files::external::open_url(url);
                    }
                }
            });
        });
    });
    ui.add_space(8.0);
    crate::ui::menus::collapsing(english("Credits"))
        .default_open(true)
        .show(ui, |ui| {
            ui.show_label(english(
                "Inspired by Geeqie (geeqie.org); Glimt shares no code with it.",
            ));
            ui.show_label(english("Written with Claude Code (Anthropic)."));
            ui.add_space(4.0);
            grid(ui, "credits", 3).show(ui, |ui| {
                for (what, who, license) in CREDITS {
                    ui.show_label(english(what));
                    ui.show_weak(english(who));
                    ui.show_label(english(license));
                    ui.end_row();
                }
            });
        });
    crate::ui::menus::collapsing(english("Licence (MIT)")).show(ui, |ui| {
        ui.show_label(english(include_str!("../../LICENSE")));
    });
}

/// Made once its pixels are decoded, which starts the first time About is shown, then kept in
/// egui's memory. `None` until then.
fn logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    static DECODE_STARTED: std::sync::Once = std::sync::Once::new();
    let id = egui::Id::unique("glimt-logo");
    if let Some(logo) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(logo);
    }
    let Some(pixels) = LOGO_PIXELS.get() else {
        let ctx = ctx.clone();
        DECODE_STARTED.call_once(|| {
            // The logo is drawn when it comes.
            drop(threads::spawn(
                Busy::NoPointer(Unwaited::LookUp),
                move || decode_logo(&ctx),
            ))
        });
        return None;
    };
    let logo = ctx.load_texture("glimt-logo", pixels.clone()?, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, logo.clone()));
    Some(logo)
}

/// Into `LOGO_PIXELS`. Asks `ctx` for a frame to draw it in.
fn decode_logo(ctx: &egui::Context) {
    let decoded = crate::images::decode::decode_glimts_own_image(crate::LOGO);
    let pixels = decoded.ok().map(|img| {
        let img = img.into_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw())
    });
    LOGO_PIXELS.get_or_init(|| pixels);
    ctx.request_repaint();
}

/// A text that stays English: the Help Manual, the shortcuts' and keyboard map's pages and About
/// show the interface's words only in their titles.
fn english(text: &'static str) -> ShownText {
    ShownText::untranslated(text)
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    /// WCAG AA (4.5), in every built-in theme on a dark and on a light desktop. Risk: the strong
    /// text on a key used alone, which is the accent.
    #[test]
    fn a_keys_name_is_readable_on_the_keyboard_map() {
        use crate::support::choices::BUILT_IN;
        use crate::ui::file_list::contrast;
        use crate::ui::theme::{apply, built_in_theme};
        for (name, _) in BUILT_IN {
            for desktop_dark in [true, false] {
                let ctx = egui::Context::default();
                apply(&ctx, &built_in_theme(name), Some(desktop_dark), None);
                let visuals = ctx.global_style().visuals.clone();
                for used in [super::KeyUse::Alone, super::KeyUse::WithModifiers] {
                    let (fill, text) = used.look(&visuals);
                    let ratio = contrast(text, visuals.window_fill.blend(fill));
                    assert!(ratio >= 4.5, "{name}, dark desktop {desktop_dark}: {ratio}");
                }
            }
        }
    }

    /// The fonts are read from the definitions the window gets, with egui's own as the features
    /// built in choose them.
    #[test]
    fn the_credits_name_the_fonts_that_ship() {
        // Each font by its name in the definitions, and the credit that names it.
        const CREDITED_AS: &[(&str, &str)] = &[
            ("Inter", "Inter"),
            ("Phosphor", "Phosphor Icons"),
            ("Ubuntu-Light", "Ubuntu font"),
            ("Hack", "Hack"),
            // A subset of emoji-icon-font, which egui bundles always.
            ("egui-icons", "emoji-icon-font"),
            ("emoji-icon-font", "emoji-icon-font"),
            ("NotoEmoji-Regular", "Noto Emoji"),
        ];
        let loaded = crate::ui::theme::font_definitions().font_data;
        let credits: Vec<&str> = (super::CREDITS.iter())
            .flat_map(|c| c.0.split(", "))
            .collect();
        for name in loaded.keys() {
            let credit = CREDITED_AS.iter().find(|c| c.0 == name.as_str());
            let credit = credit.unwrap_or_else(|| panic!("{name} has no line in CREDITED_AS"));
            assert!(credits.contains(&credit.1), "{name} is not credited");
        }
        let shipped =
            |credit: &str| (CREDITED_AS.iter()).any(|c| c.1 == credit && loaded.contains_key(c.0));
        for (_, credit) in CREDITED_AS {
            if !shipped(credit) {
                assert!(
                    !credits.contains(credit),
                    "{credit} is credited, not shipped"
                );
            }
        }
    }

    /// Besides English, in DIFFERENCES.
    #[test]
    fn the_language_row_counts_the_languages() {
        const WORDS: [&str; 16] = [
            "no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
            "eleven", "twelve", "thirteen", "fourteen", "fifteen",
        ];
        let more = WORDS[crate::support::lang::LANGUAGES.len()];
        let row = super::DIFFERENCES
            .iter()
            .find(|r| r.0 == "Language")
            .unwrap();
        assert!(
            row.1.starts_with(&format!("English and {more} more")),
            "{}",
            row.1
        );
    }

    /// Every command of `remote::COMMANDS`, in DIFFERENCES.
    #[test]
    fn the_remote_control_row_names_every_command() {
        let row = super::DIFFERENCES
            .iter()
            .find(|r| r.0 == "Remote control")
            .unwrap();
        let words: Vec<&str> = (row.1.split(|c: char| !c.is_ascii_alphabetic()))
            .filter(|w| !w.is_empty())
            .collect();
        let missing: Vec<&str> = (crate::features::remote::COMMANDS.iter())
            .map(|c| c.0.split(' ').next().unwrap())
            .filter(|c| *c != "where" && !words.contains(c))
            .collect();
        assert!(missing.is_empty(), "the row lacks {missing:?}");
    }

    /// Each order is a whole item of the list, so "date" is not taken as named by "file creation
    /// date".
    #[test]
    fn the_manual_names_every_sort_order() {
        let sentence = super::MANUAL
            .iter()
            .find_map(|(_, text)| text.split("The sort menu").nth(1))
            .and_then(|rest| rest.split(';').next())
            .and_then(|list| list.split("sorts by ").nth(1))
            .unwrap();
        let items: Vec<&str> = (sentence.split(", "))
            .flat_map(|item| item.split(" or "))
            .map(str::trim)
            .collect();
        for (_, _, label) in crate::model::listing::SORTS {
            let order = label.strip_prefix("Sort by ").unwrap();
            assert!(
                items.contains(&order),
                "the manual's sort list lacks {order}: {items:?}"
            );
        }
    }

    /// A full stop between two letters in the manual is in a name, such as a.jpg, and never the end
    /// of a sentence whose space was lost.
    #[test]
    fn the_manual_has_a_space_after_each_full_stop() {
        const NAMES: &[&str] = &[
            "tar.gz",
            "show.txt",
            "photo.xmp",
            "photo.XMP",
            "photo.jpg.xmp",
            "glimt.pario.no",
            "exif.camera",
            "a.jpg",
            "file:///photos/a%20b.jpg",
        ];
        for (heading, text) in super::MANUAL {
            for word in text.split_whitespace() {
                let word = word.trim_matches(|c: char| !c.is_alphanumeric());
                let joined = word.as_bytes().windows(3).any(|w| {
                    w[0].is_ascii_alphabetic() && w[1] == b'.' && w[2].is_ascii_alphabetic()
                });
                assert!(
                    !joined || NAMES.contains(&word),
                    "{heading}: {word} lacks a space after its full stop, or is a name to list"
                );
            }
        }
    }

    /// Risk: a part left out drops text from the manual and from what a screen reader hears.
    #[test]
    fn the_manual_is_drawn_whole_with_its_lists_indented() {
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            for (heading, text) in super::MANUAL {
                let parts = super::paragraphs(ui, text);
                let drawn: String = parts.iter().map(|p| p.text.as_str()).collect();
                assert_eq!(drawn, text.replace('`', ""), "{heading}");
                let mut is_item = None;
                for part in &parts {
                    let text = part.text.as_str();
                    let item = *is_item.get_or_insert_with(|| text.starts_with("- "));
                    assert_eq!(part.wrap_indent > 0.0, item, "{heading}: {text}");
                    if text.ends_with('\n') {
                        is_item = None;
                    }
                }
            }
        });
    }

    /// Between two backticks on one line, so that Glimt draws it as a key cap and the website's
    /// manual.py as a <kbd>.
    #[test]
    fn the_manual_marks_keys_in_pairs() {
        for (heading, text) in super::MANUAL {
            for line in text.lines() {
                let marks = line.matches('`').count();
                assert!(
                    marks % 2 == 0 && !line.contains("``"),
                    "{heading}: a key's mark without its pair, or empty: {line}"
                );
            }
        }
    }
}
