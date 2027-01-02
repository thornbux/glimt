# Changelog

All notable changes to Glimt. The format follows [Keep a Changelog](https://keepachangelog.com/),
and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.9.0] - 2027-01-02

### Added

- With "Remember file lists for faster loading" on, a tree on a network share mounted with cifs (SMB), NFS or
  sshfs is read once: what each folder holds is kept as soon as it is read, and a folder whose modification
  time is the same is not read again the next time, also when Glimt was closed midway. F5 reads every folder.
  It is needed to see a change on a share that does not give a changed folder a new time (such as an exFAT
  disk shared by another computer), and a folder put in place of another one with exactly the same time. A
  folder with a link in it is always read.
- A large folder on a network share, opened without its subfolders, shows its images while it is read.
  Before, only a folder opened with its subfolders did.

### Changed

- While a slideshow is paused, the reading of a tree on a slow share gives way to the images you go to, as
  it does without a slideshow.

## [1.8.1] - 2027-01-02

### Fixed

- On a slow share, the next image no longer waits many seconds while a tree is read. Glimt reads several
  folders at once there, and since 1.8.0 also beside a large one, so a server that works on one call at a
  time was never free for an image. While you go from image to image, the reading now pauses for the image
  shown and for those read ahead, for as long as the server's own pace asks for, and a tree on a slow share
  is read more slowly. During a slideshow it is read as before.

## [1.8.0] - 2027-01-02

### Fixed

- With Include Subfolders on a slow share, the images of a large folder show and are counted as their names
  come, unless something else is mounted below the folder opened. On SMB and NFS mounts and sshfs, the folders
  after it no longer wait for it. The list stood still until the whole folder was read, which took half an hour
  for 100,000 images on one server.
- A tree on a slow share is no longer read more slowly while the image shown is one that cannot be decoded.
- Another folder opened while a large one is read ends that reading at the next name. It went on to the
  folder's end, and both waited for the same disk.
- Glimt's own title bar: close, maximize and minimize work while a dialog is open, a dialog as high as the
  window gets the clicks in it, and Tab comes to the menus before the window's buttons.

## [1.7.0] - 2027-01-02

### Fixed

- An image that a share could not be asked about, in a folder that could be read, stays in the list and is
  told, and is read again at the next change. So do the images of such a subfolder with Include Subfolders. A
  link, for example, left the list with no word while the share failed for a moment, and came back only when
  its folder was read again, as with F5.
- After a listing that failed, another sort order no longer lets an edit of the image opened by name be saved
  without the check that it is still the same file.

## [1.6.0] - 2027-01-02

### Added

- Preferences → Look: all menus behind one button, in one row with the toolbar. Off by default.
- Preferences → Look: a title bar that Glimt draws itself, in the row of the menus, with the buttons that
  close, maximize and minimize the window, in place of the desktop's. Off by default. Where the menus are
  hidden, with the file list hidden for example, the desktop's title bar comes back.

## [1.5.0] - 2027-01-02

### Changed

- With Include Subfolders on a cifs (SMB), NFS or sshfs share, Glimt finds out how many folders to read at
  once: two at first, and more, up to eight (four on sshfs), as long as the share then gives clearly more.
  On a server with one slow disk, where more did not help, an image waits behind fewer reads; the tree itself
  is read no faster there. A line in the terminal tells how many were read at once.

### Fixed

- A system that refuses another thread while a tree on a share is read makes the reading slower, and no
  longer ends it with an error.

## [1.4.0] - 2027-01-01

### Changed

- Zooming with the keys and buttons, 1:1 and the fit modes glides to the new size, as the wheel does. It
  does not when the desktop is set to reduce animation.

### Fixed

- A tree on a share that does not answer when it is opened holds two threads, where 1.3.0 held eight (four
  on sshfs), and a system that refuses another thread no longer leaves it listed for good.
- Copy for Sharing makes no copy, and says why, when the XMP to keep is too long for a JPEG. It made one
  without the XMP, untold.
- An image of an added format whose thumbnail meets the memory limit gets one once the limit is raised and
  the folder is opened again. It was marked as having none until the file or the version of Glimt changed.

## [1.3.0] - 2027-01-01

### Changed

- With Include Subfolders, a tree on a network share is listed 2 to 6 times as fast, as several of its
  folders are read at once: eight on cifs (SMB) and NFS, four on sshfs. A share opened in the file
  manager (gvfs) is read one folder at a time, as before.

## [1.2.0] - 2027-01-01

### Changed

- The list always holds the files of every type, and the Types menu only chooses what it shows. A type
  turned on comes without the folder being read again, also in a folder opened without it and while a
  large folder is read. By date, size or EXIF date, its files are looked at first, unless they were
  shown since the folder was last read. With automatic refresh off, they are the files as last read. A
  collection is still read again.
- With Remember file lists for faster loading on, a folder does not show its saved list the first time
  it is opened after this update, as the saved lists now hold every type.

### Fixed

- With Remember file lists for faster loading on, the list of a very large tree is saved: up to 512 MiB
  before it is packed, where 256 MiB was the limit. A larger one is no longer packed in vain.
- The list of a tree with a folder that you may not read, such as lost+found, is saved too.
- Marks and settings no longer wait while the saved list of a large tree is packed, and an older list no
  longer takes the place of a newer one.
- Preferences and the manual say that the daily check for updates shows glimt.pario.no your IP
  address and, since 1.1.0, the name Glimt. They said only the address.

## [1.1.0] - 2027-01-01

### Added

- The EXIF of a TIFF is read: the info panel shows the camera and the date taken, the sort by date and
  the `exif:` search find them, and a copy keeps them. That of a BigTIFF is still not read.

### Changed

- A type turned off in the Types menu leaves the list at once, and comes back at once when it is
  turned on again, without the folder being read again. A type that was off when the folder was read,
  or is turned on after the folder, the list or its order changed, still needs a read.
- The update check gives the website the name Glimt, without a version. Before, it gave the name
  and version of curl.

### Fixed

- Text in the info panel that could not be saved is no longer counted as saved. While the image is
  shown, it is saved with the next change in the panel, or when a field is left again. A comment or
  alt text that another window or program has written meanwhile is not replaced, and Glimt says so.
  A keyword ticked in the tree, or added to the selected files, goes out of the panel again when it
  could not be saved.
- In a window as narrow as a phone's, long menu titles no longer push a job's Stop out of the status
  bar, and an open list of jobs stays open. A hidden status bar stays between jobs that follow each
  other.
- Copy Files to Clipboard no longer stops the window while a slow disk answers, and it tells when
  files are no longer there. A path copied while an image is still on its way to the clipboard is no
  longer replaced by that image.

## [1.0.0] - 2026-12-30

The first stable release. The names of settings, options, `--remote` commands and actions, and the
files Glimt keeps, stay valid through all of 1.x: names are added, and an old one is never taken away.
The program is that of 0.144.1 but for what is below.

What Glimt 1.0 is, for those who meet it here:

- An image viewer for Linux that shows the first image of 500,000 about as soon as that of five.
- It shows RAW, HEIC and the other formats a photographer meets, with the colours of the screen's
  profile, and takes more formats through programs you add.
- Stars, keywords and comments go to XMP sidecars that darktable and digiKam read, and a Lightroom
  Classic catalog can be imported.
- Copy and Move never overwrite a file, and Undo takes back a move, a rename or a trashed file.
- Scripts steer it with `glimt --remote`, and the interface is in fifteen languages.

### Changed

- Five settings have names that say what they do: enlarge_small_images (was enlarge),
  use_desktop_profile (desktop_profile), make_missing_sidecars (new_sidecars), sort_manager_moves
  (sort_move) and pane_names (layout_names). A settings file with the old names is still read, and
  the next save writes the new ones. An older Glimt reads that file without these five choices.

### Security

- The D-Bus library is zbus 5.19.2: before, a message from another program of the same session could
  use up memory or cut Glimt off from the desktop (RUSTSEC-2026-0724, RUSTSEC-2026-0740,
  RUSTSEC-2026-0741).

## [0.144.1] - 2026-12-29

The new candidate for 1.0, in place of 0.144.0: without serious faults in use, it becomes 1.0.0.

### Fixed

- In full screen the zoom buttons lie at the bottom, and move up only while the film strip or a
  notice shows. Before, they always kept clear of the strip, which on a phone held sideways put them
  in the middle of the image. The strip shows when the pointer is at the bottom well beside the
  buttons, no longer on them, and nearer the bottom than before.

## [0.144.0] - 2026-12-29

The new candidate for 1.0, in place of 0.143.0: without serious faults in use, it becomes 1.0.0.

### Added

- View → Show Status Bar, also in Preferences and as the setting status_bar, hides the bar at the
  bottom. It is on by default. A hidden bar shows while work on files takes more than a second, for
  its progress and its Stop. An offer of a newer version is not seen while the bar is hidden.
- The View menu has Sort and File Types, which were only in the status bar.

### Fixed

- In a narrow window the status bar's texts no longer lie on top of each other. The number of images
  and a job's progress are cut to make room for its Stop, and what has no room is left out: first
  the zoom, then the file's size, then the image's. An offer of a newer version waits for a
  wider window.

## [0.143.0] - 2026-12-28

The candidate for 1.0: without serious faults in use, it becomes 1.0.0.

### Added

- Each release has a Flatpak bundle again, glimt-X.Y.Z-x86_64.flatpak, built and tested with the
  other packages. `flatpak install --user` of the file fetches its runtime from Flathub.

### Changed

- The setting xmp_stars is named write_xmp_stars, as it writes stars to XMP sidecars and
  read_xmp_stars reads them. A settings file with the old name keeps its choice, and the next save
  writes the new name.

### Fixed

- A crop or another saved copy of a photo from some old Minolta cameras no longer holds the
  camera's preview of the whole photo in its EXIF. That preview starts with a wrong byte, so Glimt
  did not see it. Copies made before keep it.

## [0.142.0] - 2026-12-28

### Added

- Preferences says under the language when it is a machine translation that no native speaker has
  read yet, with where to send a correction. That is all but English and Norwegian bokmål.

### Fixed

- Undo of a move or a rename can be tried again when the network folder was away for a moment. It
  said that another file had taken the photo's place, and let go of it.
- The buttons over the image work on a touch screen: a tap shows them, and the next one presses.
- In full screen, the zoom buttons no longer lie hidden under a tall message, where a click on it
  zoomed.

## [0.141.0] - 2026-12-28

### Changed

- **`%u` and `%U` in a tool of your own now give the files' addresses**, such as
  `file:///photos/a%20b.jpg`, as the desktop entry standard says. They gave plain file names. If a
  tool in `~/.local/share/glimt/tools` has one of them and its program wants file names, write `%f`
  for `%u` and `%F` for `%U`.

### Added

- The EXIF of Canon CR3 files: camera, lens, date, exposure, GPS place and orientation. They are
  found and sorted by them, copies keep them, and a photo taken upright shows upright.

### Fixed

- Find Duplicates no longer offers a file as its own copy when a share is away for a moment.
- A Rename Many of so many files that its log could not be read back does not start. Ended halfway,
  it left photos with hidden names.
- A file dialog that crashes, or ends with another status than Cancel's, is told, with its reason.
  It was taken for Cancel.
- Turning off "Show videos in the file list" takes the videos out of the list at once, also on a
  slow share.
- A text list that starts with a byte order mark, as some Windows programs write, keeps its first
  file.
- `glimt --action-list | head` and the like end without an error.
- A crop drops the faces that the image's XMP marks also when they are written without a prefix.

## [0.140.0] - 2026-12-28

**If you have shared crops of camera RAW files, look at them again:** a crop that an earlier version
made may hold the whole photo, hidden in its EXIF. New crops do not.

### Fixed

- A crop or another copy made of a camera RAW no longer holds the whole photo in its EXIF. **Crops
  that an earlier version made may have it.** It was found in those of Panasonic (RW2) and Nikon
  (NEF) files, and other cameras' files with a preview in the camera maker's own data may have it
  too: make such crops again before you share them, or remove their EXIF.
- A JPEG made from a RAW whose EXIF is too large for one, as Nikon's, keeps the camera, the date and
  the rest, without the camera maker's own data. It lost all of it. Other programs also read the EXIF
  in a copy of an Olympus (ORF) or Panasonic RAW.
- A crop, or a turned or mirrored copy, no longer has the faces and names that the image's XMP marks,
  as they point at the old frame, nor a panorama's measures. No copy says it has a video or an HDR
  gain map that it does not have.
- A search with a term that cannot be read, such as `-stars:3-5` or `-re:[`, finds nothing and says
  why. It showed every file. `stars:0` finds every file.
- F5 also reads the keywords, comments and dates again that `exif:` and `date:` search.
- A menu opened with the keyboard, by a screen reader or by a tap no longer closes by itself. It
  closes as before once the mouse has been over it and left.
- Copying to a disk whose files belong to another user, such as a memory card mounted without `uid=`,
  works, and so does saving a sidecar there again.
- A photo that another program saved anew is also shown in a collection, and with "Refresh the folder
  when files change" off.

### Changed

- The help names a limit: the EXIF of a TIFF and of a Canon CR3 is not read.

## [0.139.0] - 2026-12-28

### Changed

- Nothing in how Glimt works. Its source code keeps more to each module: some 360 functions,
  constants, types and fields that no other module uses are private, and the tests share their
  set-ups.

## [0.138.0] - 2026-12-28

### Changed

- Nothing in how Glimt works. The comments in its source code were gone through and cut by a quarter,
  so that they say why the code does what it does.

## [0.137.0] - 2026-12-28

### Added

- "Blurred copy of the image behind it" in Preferences → Look (off by default): a blurred, dark copy
  of the image fills the window around it, in place of the background colour. A transparent image,
  several images at once and the projector keep the colour.

### Fixed

- After a click on Next or Previous that reached the end of the list, the other buttons over the
  image go two seconds after the pointer stopped, as they do elsewhere (#442).

## [0.136.0] - 2026-12-27

### Added

- Buttons over the image while the pointer moves: Previous and Next at its sides, and in full screen
  the zoom at the bottom. Previous and Next change the image also when it is zoomed, where the arrow
  keys move the view. "Show buttons over the image when the pointer moves" in Preferences → Image
  turns them off.

### Fixed

- A large JPEG whose part on screen could not be decoded, such as from a share away for a moment, is
  tried again at full resolution when it is shown again after another image (#391).
- Decoding of the part on screen of a large JPEG stops when another image is chosen in the grid (#406).
- A collection left while it is read is no longer looked through to its end in the background, which
  took long on a share (#405).

## [0.135.0] - 2026-12-27

### Fixed

- "Make missing XMP sidecars when a folder is opened": a `glimt --remote … --wait` no longer waits
  until all of them are made (#438), and a folder that failed to open gets them once F5 has read it
  (#437). They are made 10,000 at a time, so in a folder with hundreds of thousands of images the
  window no longer stops for a moment each time the writing begins or goes on after a delete (#439).
  When you leave the folder, the rest are made the next time you open it. A Stop is no longer undone
  by a delete or an edit right after it, and the number told at the end counts all that were made,
  also before a pause for other work.
- A photo that is changed, or whose name another photo takes, while Check Sidecars or the setting
  above reads its metadata no longer gives that metadata to its sidecar, also on a disk where Glimt
  cannot tell files apart by their inode. Check Sidecars tells that the file was changed (#439).

## [0.134.0] - 2026-12-27

### Added

- "Make missing XMP sidecars when a folder is opened" in Preferences, off by default, makes new
  sidecars from the stars, keywords, comments and alt texts inside the images, for the file types
  chosen in Check Sidecars. Stars given in Glimt go before those in the image when "Also write stars
  to XMP sidecars" is on. It never changes a sidecar that is there, leaves subfolders and the folder
  open when you turn it on alone, and makes none on memory cards, USB disks or network folders. It
  stops for a delete, a move or a rename, and goes on afterwards.

### Fixed

- With subfolders shown, some changes were not seen until F5 (#432): a photo that was edited in
  place goes to its new place in an order by date or size once Glimt reads it again, a folder whose
  modification time was put back after a change is read again, and the images of a subfolder that a
  network folder failed to answer for stay in the list.
- Check Sidecars tells the stars that will be written when you change them after the check, tells how
  many comments it leaves out and why, and asks you to try again in a moment while the files of a
  collection are still being checked, instead of refusing to write to them afterwards (#436).

## [0.133.0] - 2026-12-27

### Added

- Edit → Check Sidecars… finds the images in the list or the selection with stars, keywords, a
  comment or an alt text that their XMP sidecar lacks, by file type, and writes them to new or
  existing sidecars once you say yes. A field that a sidecar has is never changed, nor are the image
  files.

### Fixed

- With stars read from files and a `stars:` search shown, a star given no longer has every file of
  the folder read again when Glimt writes it to a sidecar, but only the file that changed (#434).

### Changed

- The manual tells what a slideshow reads ahead: the images it shows next, in random order too.

## [0.132.0] - 2026-12-27

### Added

- Stars that other programs have set can be shown: "Also read stars from XMP sidecars and image
  files" in Preferences, off by default. The file list, the image info in full screen, `stars:` in the
  search field and `--remote info` then tell them for files without stars in Glimt, from the sidecar
  (`photo.jpg.xmp`) when it has a rating, and else from inside the image (JPEG, TIFF, PNG, WebP, and
  RAW files that are TIFFs, such as DNG, NEF, CR2, ARW, ORF and RW2). `Alt+0` hides them in Glimt.
  Reading them writes nothing to the files.

### Fixed

- On a network folder that is still being read, a delete or a move out of the folder no longer looks
  at each file once more for its size before the first one goes (#433).

## [0.131.0] - 2026-12-26

### Fixed

- Keywords, comments and alt texts that another program wrote inside an ORF or RW2 file (Olympus,
  OM System and Panasonic, and Leica's RWL) are shown, a copy keeps them, and an edit no longer hides
  them behind a new sidecar without them. The search finds the keywords and comments (#327).
- The folder's size in the status bar is right after a move out of a subfolder or out of several
  folders shown together, and, with several folders or a collection open, after F5 during a delete.
  Before, it kept counting the files that were gone until the folder was read again, which with Auto
  refresh off was at the next F5 (#424).
- The size of a folder opened while a large delete or move began in another is no longer made too
  small by it.
- On a network folder that has been read, a delete or a move out of the folder no longer looks at each
  file first for a size that is not counted there.

## [0.130.0] - 2026-12-26

### Changed

- With subfolders shown, a file or folder made, renamed or removed reads only the folder it is in
  again, and the folders in that one that are new or changed. Before, a change in the open folder
  itself read the whole tree, and one in a subfolder everything below it, which takes long on a
  share with many folders. Everything below the changed folder is still read when there is a link
  in the tree, and on a disk or share that does not number its files lastingly, such as SMB or a
  camera card (#423).

## [0.129.0] - 2026-12-26

### Changed

- Cleaned up inside: tests and checks that are no longer needed are merged or gone, and the tests
  share one way to make their temporary folders, about 3,600 lines fewer in all. Nothing changes in
  use.

## [0.128.0] - 2026-12-25

### Added

- When several jobs run at once, such as a copy and a move, a button in the status bar, "2 jobs",
  opens a list of them, each with its progress and, while it can be stopped, a Stop of its own.
  Before, the one Stop ended them all.
- After Stop, a file job says "Stopping…" until it has ended, in the status bar, in the list of jobs
  and in Find Duplicates.
- The question before Find Duplicates deletes files permanently says when no file of a group would
  be left: "No copy is left of 2 groups.", or "No file is left of 2 groups." when they were not found
  by checksum.

### Changed

- Find Duplicates shows only the delete of files that it found, with a Stop for that one. While
  another job runs, the window says that it waits. Before, it showed any job, and its Stop ended
  every one.

### Fixed

- Stop is no longer offered where it did nothing: during Back Up Glimt's Data, and while an Undo of a
  delete brings the files back from the trash. Before that, while the Undo waits for the marks to be
  saved, Stop still ends it.
- Esc with a menu or a drop-down list open in the main window closes only that. Before, the
  menu stayed open, and Esc left full screen or stopped the slideshow instead.
- Find Duplicates counts a file that the search could not look at when it tells how a delete went,
  and Move Folder to Trash takes the folder's files out of the groups shown.

## [0.127.0] - 2026-12-25

### Added

- Find Duplicates tells how a delete of the files it found went, in a line above the groups, such
  as "1,200 files moved to the trash. No duplicates left." or "4 of 6 files moved to the trash.
  2 are still there." It also tells how many may still be there, as on a network share that did
  not answer, how many are no longer there because something else took them away, and whether the
  delete was stopped. The line stays until the next search, the next delete of files it found,
  or an Undo that brings one of them back.
- Find Duplicates can delete the checked files permanently, with a button beside the one that
  moves them to the trash. It always asks first, also with "Confirm permanent file delete" off.
  With "Use no trash at all" on it is the only one of the two; before, the window moved files to
  the trash also then. As before the trash, the window warns when the groups were not found by
  checksum, and leaves a file alone that changed after the search, or whose group has an
  unchecked file that did.

### Changed

- When a delete, move, copy, rename, or keyword or star write has handled its last file and only
  finishes its work, the status bar and Find Duplicates show "Finishing…" without a Stop. Before,
  they showed a full count and a Stop that did nothing. The same goes for a Rename Many that was
  stopped or failed, while it puts the old names back. Keywords or stars written to one file
  show no Stop, as Stop never reached such a write.
- With subfolders shown, changes in several of them have Glimt read only those folders again, and
  no longer the whole tree, which on a network share could take minutes. A delete, move or copy,
  or its Undo, that needs the list read again also reads only the folders it worked in. A change
  in the open folder itself still reads the whole tree. So does a change when more than 1,000
  folders changed, when a disk was newly mounted in the tree, or when a folder of the tree is
  reached only through a link or has two names. On a local disk Glimt still goes through the whole
  tree in the background for the size in the status bar, with a rest after each time.
- While Glimt deletes, moves or renames files in the folders shown, it reads the list again for
  changes on disk only when it is done. Before, a long delete on a network share had the tree
  read again and again, which slowed the delete. F5 still reads at once.

### Fixed

- A file that the disk said was deleted for good, but that Glimt could not see was gone, comes
  back into the list if it is still there, and the notice at the end of a long delete counts only
  the files that surely went. Before, the file stayed out of the list and was counted as deleted.
- When the trash refuses files on a network share, Glimt asks whether to delete them for good
  without looking at each file once more.
- Find Duplicates takes a file out of its groups when a delete finds that it is no longer there.
- When the trash refused a copy checked in Find Duplicates and Glimt asks whether to delete it for
  good, the copy now stays if the unchecked file of its group was edited after the search. Before,
  it was deleted, though it could be the last copy of the original.
- Find Duplicates no longer keeps a file checked that its list does not show. When the unchecked
  file of a group was deleted or moved from the main list, the checked copy beside it left the
  window but stayed checked, and the next Move to Trash took it too. When a larger group loses its
  only unchecked file, its checked files are now unchecked, so that no click takes every copy. A
  group you checked in full stays checked.
- With subfolders shown, images new in a subfolder could be missing from the list after Glimt read
  that subfolder again, until the next time it was read.
- With subfolders shown, the images of a hidden folder that a new link leads to no longer go
  missing from the list when the folder around it changes.
- With subfolders shown and the list sorted by date, file creation date or size, a photo that
  another program saved anew in a subfolder now goes to its new place when Glimt reads that
  subfolder again. Before, it kept its old place until F5. On an NFS share it still does so when
  the program wrote into the photo's own file and did not replace it. When the list is sorted by
  an EXIF date, such a photo can still keep its old place.
- With subfolders shown, the folder's size in the status bar is now right after another program
  adds, removes or changes photos in one subfolder, in a large tree after a while. Before, it
  stayed as it was until Glimt read the whole tree again.
- With "Remember file lists for faster loading" on, the list kept of a folder with its subfolders
  now follows when Glimt reads only some of the subfolders again. Before, it stayed as at the last
  read of the whole tree, and that older list showed first the next time the folder opened.

## [0.126.0] - 2026-12-20

### Fixed

- When Glimt meets an error of its own while it changes the colour profile, names the window or
  runs a tool, it now says so; before, it said nothing. The colour profile shows "Could not
  change the colour profile, because Glimt met an error" and keeps the profile it had.
  `--remote name` answers "not done: Glimt met an error while it named the window", and
  Window → Set Window Name… shows the same in a notice. A tool shows "{name}: Glimt met an error
  while it ran the tool".
- When Glimt cannot open or read one of the logs or Rename Many plans it keeps to finish a job
  cut short (a disk error, a permission refused), a start now names the file, once at each start,
  and keeps it for a later start. A Rename Many with such a plan is not asked about at that start.
- Saving a turned photo, or a copy over a photo, now tells "Could not save" with the name of one
  of those logs that cannot be read, or of a Rename Many plan that renames the photo and cannot
  be opened.
- In the start's question about a Rename Many cut short, Finish the renaming and Put the old
  names back now name a plan that cannot be opened by then, rename nothing and ask again, as they
  did for one that cannot be read.
- Before, Glimt took such an error opening or reading a log or plan for another window's work
  or for nothing left to do, and said nothing. A log or plan that another Glimt window holds, or
  has finished and removed, is still passed over without a word, at the start and when saving.

## [0.125.0] - 2026-12-20

### Changed

- Find Duplicates shows a box for each step of its search, green when done, and names the step
  that runs with its count, such as "Reading checksums… 12,400 of 18,000". Before, one
  "Comparing…" count started again at each step. By name the search has one step, by size or
  dimensions two, by checksum five and by similarity three.
- If Glimt ends suddenly (a power cut, a crash) in the middle of a Delete for good, the next start
  no longer forgets the stars and marks of the photos that went, nor takes them out of the
  collection shown; they may stay at their names, as after a Move. In ordinary use they go with
  the photos as before.
- If Glimt was stopped in a Delete for good just after a photo went but before it noted so, the
  photo's sidecar, hidden for the moment, now gets its name back at the next start, without a
  word. Before, that start kept it hidden and said so, and a later start deleted it. A photo
  changed since keeps its sidecar hidden, and the start says so, as before.
- A Delete for good of photos without sidecars no longer writes a log of the job, so on a full
  disk, or where Glimt cannot write its own folder (~/.local/state/glimt), it no longer tells
  that a log was not written. With sidecars, the log holds only the sidecars it hides for the
  moment.
- A log of a Delete for good that a start cannot finish is left as it was found.
- After a sudden end, a start holds back only the files of a Rename Many it puts right. Files of
  a Delete for good or a Rename Folder it could not finish yet, as on a card that is not there,
  are no longer refused a rename, move, delete or mark for the rest of the session.

### Fixed

- After a rename (F2, Rename Many or its Undo) of the image shown before it had loaded, or a
  Move of it or a Rename Folder of its folder while a collection was shown, the image stayed
  blank and the busy pointer stayed until another image was chosen.

## [0.124.0] - 2026-12-19

### Changed

- The crop bar's Save Copy and Cancel buttons have a background, as in windows and dialogs.
- Glimt 0.106 and older left files of their own behind after a sudden end; a start no longer
  reads, removes or tells about them. A backup still leaves them out.
- If Glimt ends suddenly (a power cut, a crash) in the middle of a Rename Folder, the next start
  no longer moves the stars, marks and collection entries of its files to the new name; they may
  stay at the old path. Photos are never lost. In ordinary use they follow the folder as before.
- A Rename Folder to another case of its name, stopped between its two renames, still gets the
  new name at the next start, or its old name back when another folder has taken the new one,
  also once a card or share that was not there is back. When neither name is free, the start
  keeps it for a later start and says so.
- A Rename Folder to another name now goes through when Glimt cannot write its own folder
  (~/.local/state/glimt); before, the folder kept its name.

## [0.123.0] - 2026-12-18

### Changed

- Buttons and drop-down lists inside windows and dialogs have a background, so that they no
  longer read as text beside the labels; the menu bar, toolbar and status line keep flat buttons.
  Buttons that remove files (Move to Trash, Delete, Move N checked to trash) are red.
- Find Duplicates shows a Move to Trash or another file job while it runs, with a bar and Stop,
  and Find and its buttons for the groups are off until the job ends. Before, only the status
  line told it.
- After a sudden end of Glimt in the middle of a Move or its Undo (a power cut, a crash), or a
  share that stopped answering in the middle of one of its steps, the next start no longer moves
  stars, marks and collection entries to the files' new names, and no longer brings a sidecar
  left at its photo's old name to the photo; photos and sidecars are never lost (ADR 0011). A
  Move log that an older Glimt left from such an end is removed at the start without repair: if
  your Glimt was ended in the middle of a job, start it once before you upgrade (#342).
- After a sudden end of Glimt in the middle of a Move to Trash, its Undo or a Move Folder to
  Trash (a power cut, a crash), or a share that stopped answering in the middle of one of their
  steps, the next start no longer forgets the stars and marks of the files that went to the
  trash or takes them out of the collection shown, no longer gives back the stars, marks and
  collection places of the files the Undo had put back, and no longer takes a sidecar left in
  the trash, or a photo whose sidecar the trash refused, back out of the trash. A sidecar may
  then stay in the trash or at its photo's old name; photos and sidecars are never lost (ADR
  0011). A log of these jobs that an older Glimt left is removed at the start without repair:
  if your Glimt was ended in the middle of one, start it once before you upgrade (#363, #375,
  #377). An Undo from the trash now also puts back a file whose details in the trash cannot be
  read, instead of leaving it there. Move Folder to Trash now runs when its log cannot be
  written (a full disk), and a Move, a Move to Trash and their Undos no longer warn that their
  log was not saved.

## [0.122.0] - 2026-12-18

### Fixed

- Opening another folder, or another order in the Sort menu, while a list was still being put
  in order by date, size or EXIF date stops the looks at its files (#399). Before, only the
  waits stopped, and the old list went on looking at every remaining file, on a share for a
  long time.
- A part of a large JPEG being decoded by djpeg stops within a tenth of a second when the view
  leaves it, fitted again or on another image, and one still waiting is not started (#388).
  Before, it ran on to its end beside the next part.

## [0.121.0] - 2026-12-13

### Changed

- View → Include Subfolders is now Include Subfolders This Session: it turns the subfolders on
  or off until Glimt quits and no longer saves the setting, and so do File → Open Folder
  Recursive and `--remote subfolders on|off`. The lasting choice is Preferences → Include
  subfolders when Glimt starts, which turns them on or off in the window at once too.
- Another order in the Sort menu, Ascending or Case no longer reads the folder again (#396). An
  order by the names puts the list in it at once, with no look at a file; Ascending and Case keep
  what each file is sorted by; and Date, Created, Size and the EXIF dates look up only the files
  already listed, in the background. The shown image and the selection stay on their files, a
  collection is saved in the new order, and with Remember file lists the list is saved in it.
  While the folder is still being read, its reading starts again in the new order, as before.

### Fixed

- Check for Updates no longer reads the user's ~/.curlrc (#374), whose options could make every
  check fail (an `-o`) or follow a redirect (`-L`). A proxy set only in ~/.curlrc is no longer
  used for the check; one set in the environment (`https_proxy`) still is.
- A delete, Move to Trash, Move or Copy that had errors and was stopped tells "Stopped: x of y"
  beside its "… failed (n): first". Before, the Stop was not told, so nothing said that the
  files after it were not reached. A `--wait` answers as before.
- Leave, in the dialog of renames cut short, tells each plan it could not leave. Before, with
  two plans open in another window, or two asked about again, only the last of them was told.
  A `--wait`'s "not done:" names the last plan told.
- A keyword, star or Lightroom write to sidecars that fails tells why, beside the count of files
  it failed on ("Could not save the keywords: …" beside "… of 2 files"), and a Stop after a
  failure is told too. Before, only the count was told. A `--wait`'s "not done:" now names the
  first failure's words instead of the count.
- The Lightroom import holds the photos of its collections until it has added them (#359). A
  Move, delete, rename or Rename Many of them started meanwhile is refused with "Still working
  on these files", and so is the import while such work runs on them. Before, an entry could be
  written at a name that the work then moved, and name another photo or none.
- A collection renamed to another case of its name (Trip to trip) on a disk that ignores case and
  renames plainly, such as FAT through FUSE, is renamed (#381). Before, it was refused with
  "There is a collection called … already".
- An Undo of a Move in which one photo's work breaks puts the other photos back, and keeps the
  broken one in the Undo (#352). Before, the Undo stopped there until the next start.
- One EIO at the moment Glimt probes a disk, as sshfs or a soft NFS mount answers while the
  server is away, no longer decides the way of renaming for the whole run: such an answer is
  kept only once a second probe finds it again (#379).
- On ext4 or f2fs, in a folder that ignores case (chattr +F) on a disk that keeps it elsewhere,
  a.jpg and A.jpg are no longer taken for two names of one file, as only the folder's listing
  can show both (#380).
- A case-only rename of a name that is not UTF-8, as on a FAT card mounted with an iso8859-1
  charset, is done again, as in 0.118 (#383). Before, it was refused as a name that exists.
- On rclone with --vfs-case-insensitive, a case-only rename in a folder that also holds a name
  that is not ASCII, such as Ærø.jpg, is done (#384). Before, it was refused as a name taken.

## [0.120.0] - 2026-12-12

### Fixed

- A JPEG too large for one texture or one decode, such as a scan of 44100×13201 (#369), shows
  full detail when zoomed in: the part on screen, with a margin, is decoded by djpeg
  (libjpeg-turbo-progs, now recommended by the .deb and .rpm) at the zoom shown and drawn over
  the image (on graphics with small textures, the middle of it), and again when the view
  leaves it. Before, the view kept the image at the window's
  size, a blur at any zoom, without a word. Without djpeg, when djpeg fails, and for a JPEG
  turned by EXIF while Auto-rotate is on, the JPEG is decoded whole: at the largest texture when
  it fits one decode, else at the largest of 1/2, 1/4 and 1/8 that fits (one whose file is too
  small for the pixels its header claims still is not), and "Not shown at full resolution"
  tells the size shown or why. djpeg may use no more memory than the part it gives, so a
  baseline JPEG stored in separate scans for each colour, which djpeg would hold whole, is
  always decoded whole this way. A progressive JPEG too large for one decode
  stays at the window's size, and is told the same way, as is any other image whose full
  resolution fails or comes smaller than the image.
- A folder of the tree that cannot be read (Include Subfolders on), or one of several folders
  shown together that cannot be read (also with Include Subfolders off), is left out, told once,
  and its images stay in the list; it is no longer watched, and is read again only when a
  listing reads it with a folder above it or beside it: by F5, by opening the folder again, by a
  change of what the list shows or of its order, by a file operation of Glimt's that reads the
  folder again, or by a change seen in a folder above it or in another of the folders shown
  together. A subfolder that a change had read again, and that can no longer be read, keeps its
  images in the list and is told once, and is no longer watched either; the rest of the tree is
  not read again. One that is gone by then (renamed or removed) leaves the list without a
  notice, and the folder above it is read again. A folder opened that cannot be read, also when
  its share drops for a moment, is told and no longer watched: F5, or opening it again, lists it
  once it can be read. Before, on a cifs share, where a folder without access answers a new
  time at each look, the tree was read again from the start over and over, and might never
  finish, and a folder opened that could not be read was told again every few seconds (#382).

## [0.119.0] - 2026-12-11

### Fixed

- A folder or photo renamed to another case of its name (photos to Photos, a.jpg to A.jpg) by
  Rename Folder, Rename or Rename Many, on a disk that ignores case, such as a FAT or exFAT card
  or rclone with --vfs-case-insensitive, is renamed, through a hidden name in two renames.
  Before, a folder's new name counted as taken, and on rclone a photo's sidecar's did too. A
  start after a kill between a folder's two renames renames it on, and one after both makes the
  marks and collection entries follow the new spelling, told by the folder's listing; a Glimt
  older than 0.119 started then leaves the folder at its hidden name (.glimt-rename-…-folder),
  with nothing lost. If a folder's second rename fails and putting it back fails too, it stays
  at its hidden name, which is told, and the next start puts it right. On rclone, in a folder
  that holds a name with letters outside ASCII (such as Ærø.jpg), such a rename can be refused
  and told, and the folder or photo keeps its old name: rclone folds those letters in ways
  Glimt cannot tell from the folder's names, so there Glimt does not trust the folder's listing
  over a look that still finds the old spelling at the new name for a moment.
- A photo with another hard link (such as a hard-link backup), renamed to another case of its
  name (a.jpg to A.jpg) on a disk that ignores case and has hard links (an NFS share of a Mac's
  disk, NTFS with ignore_case), alone or by Rename Many, is renamed. Before, its one name in
  its folder was removed, so the photo was left only at its other link.
- Glimt asks each mount once per run, with hidden names of its own (.glimt-probe-…) that it
  removes again, how it can rename without writing over a file, and renames only in that way.
  A mount made after another was unmounted is asked anew. An answer that tells nothing of the
  disk, such as a full disk or a share that did not answer, is asked again a minute later,
  and is never taken for a disk without hard links.
  On a disk with hard links but no such rename in one step (sshfs, NFSv3, NTFS through
  FUSE), a rename, a move on that disk or a move to the trash whose link fails for a moment is
  told as failed. Before, Glimt then renamed after a look at the new name, which writes over a
  file that another program puts there in that moment. On rclone, s3fs and MTP, which can do
  neither, the rename after a look stays, a limit decided in docs/adr/0010.
- A copy or move to another disk whose new name cannot be looked at once the copy has it, or
  whose copy cut short there cannot be removed, names the copy that may be left at the new
  name. A file of another program's that got the copy's freed inode is no longer removed as the
  copy cut short. Where the disk cannot tell a file's birth time, a copy cut short is kept and
  told.

## [0.118.0] - 2026-12-10

### Added

- Help → Check for Updates… asks glimt.pario.no whether a newer Glimt is out, and says that one
  is available, that Glimt is up to date, or why it could not check. Preferences → Start and
  system can check once a day, a few seconds after the start; that is off until turned on, and
  is silent when it cannot check. A newer version shows in the status bar, where a click opens
  the download page and Dismiss hides it until a still newer version is out. The site sees only
  the IP address, and nothing is downloaded.

### Fixed

- An Undo of a Move to Trash cut off by a power cut no longer loses the marks and stars of the
  photos it had put back: it writes down which files come back, and makes that lasting, before
  the first of them leaves the trash.
- The start after Glimt was killed during a Move to Trash, when the trash had refused a photo's
  own sidecar (photo.jpg.xmp), takes the photo back out of the trash beside the sidecar. Before,
  the photo stayed in the trash and its sidecar at the old name, parted from it. Adobe's
  sidecar (photo.xmp) is not looked for yet.
- A Move to Trash that takes a photo back out of the trash beside the sidecar the trash refused,
  at once or at the start after a kill, on a share that did the rename and lost its answer, keeps
  the photo's marks and stars and its log for the next start, which looks again. Before, the
  photo counted as gone, and its marks and stars were lost.
- The start after Glimt was killed during a Move to Trash, or after a Move to Trash that kept its
  log for it, looks in the trash for what the job sent there from the time the job began. Before,
  it looked only from the job's last write to its log, which a large job makes long after its
  first photos went. A photo taken back out of the trash beside the sidecar the trash refused
  then stayed in the trash, apart from its sidecar, and lost its marks and stars, and the
  sidecar of a photo that stayed stayed in the trash. A log that Glimt 0.117 wrote anew at a
  start is still read from its last write.
- An Undo of a Move to Trash leaves a file in the trash, and says so, when the look at it there
  fails, as on a share that drops for a moment; an Undo again puts it back. Before, it put the
  file back without the note by which the start after a kill knows it, so a kill or a lost answer
  could cost it its marks and stars and leave its sidecar in the trash.
- The start after Glimt was killed during an Undo of a Move to Trash takes a photo's sidecar
  back out of the trash beside the photo it had put back. Before, the photo was back without
  its keywords, comment and alt text, and the sidecar stayed in the trash.
- Leaving the names of a Rename Many cut short as they are, at the window's Leave or at a start
  after a kill, looks at the names between two looks at their folders, so a card pulled out
  during the looks keeps the plan, as an unmounted card does. Before, its names looked gone, the
  plan went, and the photos' marks stayed at their old names.
- Leaving the names as they are while the card of their files is not mounted, or while the plan
  cannot be read, asks about the renames again at once, and holds their files until the user
  answers, as a refused Put back or Finish does. Before, the plan was asked about only at the
  next start, and nothing held its files in between.
- Leaving the names as they are tells a plan that could not be opened, or that another window
  has open, also when another plan is asked about again in the same Leave. Before, only the plan
  asked about again was told.
- A start keeps a Rename Many plan that cannot be read as one, holds its files and names it as
  damaged, at every start, as it keeps a log it cannot read. Before, it was kept without a word.

## [0.117.0] - 2026-12-09

### Fixed

- Unticking a type in the status bar's Types menu no longer closes Glimt when the files left out
  put the place of the image the status bar told about past the end of the list: every type
  unticked, Images in a folder of images, or RAW in a folder of RAW and JPEG files with one of
  the last files shown. After a delete, a type left out or a listing that gives the image
  in a pane another place, the status bar also no longer tells, for a frame, about the file
  now at its old place.
- The start after Glimt was killed during a Rename Many, when the user puts the old names back,
  keeps a photo at its new name when the sidecar that another window wrote there cannot go back
  with it, and asks again at the next start, as the window's own undo does. Before, it put the
  photo back and left the sidecar at the new name, parted from its photo.
- A Rename Many that failed or was stopped, or that a start after a kill put back, keeps its plan
  until the window has given back to each photo the mark or stars set at its new name while the
  job ran, and a start after a kill before then gives them back again from each new name that
  had no mark when the job began. Before, the plan went first, and such a kill left the mark at
  the new name, which no file had, and a later file of that name showed it.
- The start after Glimt was killed during a Rename Many, when the user leaves the names as they
  are, keeps the plan until the window has made the marks and collections follow the photos
  renamed. Before, the plan went first, and a second kill then left the marks at the old names,
  in a swap on the other photo.
- Leaving the names of a Rename Many cut short as they are, while the card or share of its files
  is not mounted, leaves nothing: Glimt says that their folder cannot be looked at now, and asks
  again at the next start. Before, every name looked gone, the plan went, and the photos' marks
  and stars stayed at their old names. A start without the card keeps a plan whose names were
  left as they are or put back, holds its files back and says so, until the card is back.

## [0.116.0] - 2026-12-03

### Fixed

- Undo of a Move to Trash of two RAW files of one name stem puts Adobe's sidecar (`IMG_1.xmp`)
  back with the RAW file that the move took it with, also when the other cannot come back because
  a new file has its name. Before, it came back only with the first of the two, and stayed in the
  trash when that one could not come back.
- The start after Glimt was killed during a Move to Trash brings back Adobe's sidecar of a RAW
  file that stayed by any case of its name (`IMG_1.Xmp`, `img_1.xmp`), as the move finds it, when
  no other RAW file of its name stem is in the folder. Before, it looked only for `IMG_1.xmp` and
  `IMG_1.XMP`, and a sidecar of another case stayed in the trash.
- A Move to Trash counts a sidecar that the trash could not take by the trash's answer, not by a
  look at its name afterwards. On a share whose cache then said the sidecar was gone, the Undo
  of a photo that went without it found the sidecar in the way, and the photo stayed in the trash.
- A Move to Trash takes a photo back out of the trash when one of its sidecars may not have gone
  with it. It now takes that sidecar back too when a share did its move and lost the answer, from
  the trash if it is there. So does a photo that the trash refused, also a RAW file that stayed
  for Adobe's sidecar of its name stem (`IMG_1.xmp`). Before, the photo came back or stayed
  without it, and the sidecar stayed in the trash.

## [0.115.0] - 2026-12-02

### Changed

- egui and eframe 0.38 (from 0.37). The font stack is one again: egui shapes text with the same
  harfrust, skrifa and read-fonts as resvg, so two crates fewer go into the build with SVG (three
  older copies of the font crates gone, one small crate of the renderer's added to every build).
  The manual's tables of options and commands show them in a box with rounded corners, a single-line
  text field shows its text centred in the field and on whole pixels, and the hover highlight of
  the panels' resize lines and of the scroll bars fades in.
- The keyboard focus ring shows on every widget that the keyboard or a screen reader gave the
  focus, not only once Tab had moved it there: also on a menu's entry reached with the arrow keys
  after the menu was opened with the mouse, and where a screen reader such as Orca put the focus.
  A press of the mouse still takes the focus and the ring away; text fields show their own focus,
  and the image area none.
- The Help Manual's lists wrap under their text, not back under the dash, and the keys in the
  manual and in Help → Keyboard Shortcuts are drawn as key caps. The text is selected, copied
  and read by a screen reader as before.
- The info panel's rows, the print and Save As dialogs' settings and the Lightroom import's
  folders are striped row by row, as the window of every EXIF field, the Help windows' tables and
  Preferences' keys already were. The login dialog's fields are not. The stripes now stand out
  from the panel and the window in every theme, where Dark's were hardly seen (1.04:1). They are
  worked out from the theme's colours, so a theme's `faint` colour now fills only the days of Pan
  view's calendar.

### Fixed

- After a power cut during a Move, the Undo of a Move, a delete for good or a Move to Trash, the
  next start makes the marks and stars follow the files that were moved, and forgets those of the
  files deleted, as after a crash or `kill -9`. Each job's log now holds the steps of its files on
  disk before they go: a Move writes them 1,024 files at a time, and a delete up to 100.
  Before, these lines were not synced, and a power cut could keep a file at its new name, or
  deleted, while it lost the file's line. The marks then stayed at the old name, where the next
  file of that name showed them, and after a Move to Trash the sidecar of a photo that stayed
  could stay in the trash.
- A Copy stopped by a crash, `kill -9` or a power cut no longer leaves the copy of a photo
  without the copies of its sidecars. The copy now takes its name only after the copies of its
  sidecars have theirs. A stop in between leaves the copies of the sidecars beside the name the
  photo's copy was to take, with that copy whole under a hidden `.glimt-tmp-` name in the same
  folder. A copy taken back because a sidecar could not be copied is removed after the copies of
  its sidecars, and no look at its name decides that any more.
- On Wayland, a text field with the keyboard focus (the folder field, the search, Preferences,
  the info panel's keywords and comment, a rename) no longer makes the window draw itself again at
  the screen's refresh rate for as long as the field has the focus (egui 0.38).
- Moving the window no longer draws it again (egui 0.38). Its place is still remembered for the
  next start, as every way to close the window draws a frame first.
- A second right-click on a file or folder in the list, or on a keyword of the info panel's tree,
  while its menu is open opens the menu again at the pointer; before, it closed the menu
  (egui 0.38).
- Dim text is readable in every theme. The info panel's field names, the dialogs' and
  Preferences' notes, the hints in text fields and the keys and icons in the menus keep a contrast
  of at least 4.5:1 (WCAG AA) on the panel, a window, a striped row, a text field, a menu row
  under the pointer and the calendar's days, and still read as dimmer than the text; before, they
  had about 2.5:1 to 2.9:1 in the Dark, Light and Desktop themes. A theme of the user's gets the
  same, unless its own text is fainter than that. To leave room for it, the text of the Dark
  theme, and of the Desktop theme on a dark desktop, is a brighter grey. The keys of a menu row
  that is on, such as Show Info Panel's Ctrl+K while the panel shows, are in the row's own colour,
  as its icon is, where the dim grey could hardly be seen on the accent.
- Text on the accent is readable in every theme: a selected item, the folder path's current
  folder, a menu row that is on, selected text and a key of the Keyboard Map keep a contrast of at
  least 4.5:1. The accent is darkened under white text (or lightened under black text) only as
  far as that needs, as Dark's and GNOME's blue were at 3.3:1 and 3.8:1; in Nord and the High
  Contrast themes the theme's text colour was drawn on the accent (1.4:1 to 2.4:1), and now the
  selection's own is. Links keep 4.5:1 on the panel, a window and a striped row, mixed from the
  accent as little as that needs. Check Images shows its count beside the progress bar, where it
  was on the bar and could not be read in some themes. Save as Theme still writes the accent
  itself.
- Rename, Rename Many and their Undo keep their plan until the marks, stars and collection
  entries have followed the new names, and so does Finish when a start puts a Rename Many that
  was cut short right. Before, the plan went first, and Glimt killed in that moment (a logout's
  SIGKILL, `kill -9`) left the marks and stars at the old names, after a swap on the other photo.
  The next start now follows such a plan without asking: each photo gets the marks and stars it
  had at its old name when the job began, or when Finish began, which loses a mark changed there
  while the job or Finish ran, and the entries of a swap or shift go through its hidden names, so
  that a follow the window had made before the kill moves nothing back to the other photo. A plan
  that Glimt 0.114 left is asked about as before. Until the plan goes, a mark, a star, an add to
  or a removal from a collection (also by the Lightroom import) or another file operation on its
  files is refused ("Still working on these files"), so that a start after a kill does not undo
  it or move the entry to the other photo of a swap. An add to a collection now holds its files
  until it is written, as other writes do: a Move, Copy, delete, rename, Rename Many or Undo of
  them, a turn saved, a crop, Save As, a tool, or a rename or Move to Trash of a folder above
  them, is refused until then. A mark, a star, a keyword or comment edit and another add of them
  are not. Beside a plan or a job log of its files, the add itself is refused only while work
  that moves, renames, deletes or creates their names runs: a Move, a delete, a rename (F2 or
  Rename Many), Export Frames, the Undo of a rename, a Move or a Move to Trash, a rename or Move
  to Trash of the folder above, or the finish or put-back of a Rename Many cut short. A Copy of
  them, keywords being written, a rotation being saved, another add or a folder still being read
  does not refuse it. When the plan cannot note that the entries of a swap reached its hidden
  names, this is told, and the entries and the files wait for the next start. Put back and Leave
  the names as they are still remove the plan before the marks follow.

## [0.114.0] - 2026-12-02

### Changed

- No Flatpak bundle is built with the releases until 1.0. The other packages (the tar.gz, the
  .deb, the .rpm and the AppImage) are as before, and the manifest in flatpak/ still builds one
  by hand.

### Fixed

- An SVG in which a shape's gradient links into a loop of other gradients, or in which clip
  paths clip each other in a ring through the shapes inside them, is drawn at once without the
  part that loops (resvg 0.50). Before, the first took 30 seconds and was then refused as not
  drawn in time, and the second was refused because the program that draws it ran out of
  stack.
- Keywords, a comment or alt text typed in the info panel are checked against the file the
  panel read also when it read the photo before the folder's listing knew its inode number: a
  photo that Glimt had just written anew (a turn saved, a tool's change), before the folder was
  read again, and a photo opened on its own (from the file manager, the command line, File →
  Open or `--remote open`), before its folder was listed. On a disk that keeps inode numbers,
  when another program put another file at the name after the panel read it, the edit is
  refused and told, and the folder is read again. Before, the edit was saved unchecked into
  that other file's sidecar. On a FAT or exFAT card, whose inode numbers are made up, a photo
  written anew is still not checked by its inode, and the inode that the panel's read found for
  a photo opened on its own, a saved file list's row or a collection's entry counts only until
  the listing comes; after it, the edit is saved as any edit on the card is. Before, the edit
  of such a row or entry was checked against that inode for as long as the panel kept it, and
  could be refused once the card's driver had made up another, so that it had to be typed
  again.
- Rename Many: when the names are left as they are after a swap cut short, the sidecar of one
  photo of the swap is no longer moved to the other. Before, a sidecar that a failed step left at
  its photo's old name, which the other photo was to take, could be moved to that other photo as
  if another window had written it there. A sidecar that another window wrote for the photo
  that had none, at a name that the plan moved the other photo's sidecar from or to, now stays
  at that name too.
- A Move, a Copy or the Undo of a Move takes a photo back when one of its sidecars cannot follow
  it. When the answer to that way back is lost (a share that does not answer, or a look before
  it that fails so), each sidecar that could not follow now stays where its failed step left it,
  and the message says that the photo may be at either of its names, and where the sidecar may
  be. The log of a Move or its Undo stays for the next start, as before. Before, a sidecar whose
  own move had lost its answer too was finished at the photo's new name while the photo counted
  as back at its old one, and nothing was told, so the two could end apart. A sidecar that
  surely stayed was told as if the photo were at its new name. The sidecars that had followed
  such a photo stay at their new names, and each is now told too, with both of the photo's
  names; before, nothing named them. When the photo did go back, a sidecar that had followed a
  moved photo and whose own way back lost its answer is now put beside it, as one that could not
  follow is; such a sidecar that cannot be put beside it, and a copied sidecar whose removal lost
  its answer, are told at both of their names. Before, each was told as being at its new name.
- Copy To copies only the photo picked, with its own sidecars. The file that the copy opens is
  held to the photo picked: when another program put another file at the photo's name, or wrote
  the photo, after it was looked at and before it was opened, nothing is copied, and the photo
  is told as changed meanwhile. A photo listed through a link is copied from the file the link
  leads to, while the name still holds that link. Once the sidecars are copied (they are copied
  by their names), the photo's name is looked at again. When it holds another file then, or the
  photo is gone, or the look fails, the copy and the sidecars copied for it are taken back while
  a file is surely at the photo's name, and the user is told why. When no file is surely there,
  as when the photo is gone, the copy stays with those sidecars, and the user is told to check
  them. Before, the copy could get the other file's pixels, or the photo's pixels with the other
  file's sidecar (#347).
- A sidecar that the start's repair of a Move cut short moves to its photo, or that a Move or its
  Undo puts beside a photo that went back, is on disk in both of its folders before the Move's
  log is removed. Before, a power cut or a USB stick pulled out without unmounting it right after
  could leave the sidecar apart from its photo, with no log left to put it right (#337).

## [0.113.0] - 2026-11-30

### Changed

- Files that leave the list no longer take the rest of the selection with them. When Show
  Hidden Files is turned off, the Types menu leaves out a type, a Delete or Move takes files out
  of the list, or Collection → Remove takes them out of the collection, the other selected files
  stay selected, also those the search hides. Before, nothing was selected after it.
- The answer to a question about files (Delete, Rename, Rename Many, New Collection, and the
  delete for good of what the trash refused) finds each file again by its name and, where the
  folder's listing knows it, its inode. A name that another program gave to another file while
  the question was open, and the folder was read again, is left out, as a file gone meanwhile
  is: in silence while other files asked about are still there, and with "The files asked about
  are no longer in the list: nothing was done" when none is. Before, it was found by its name:
  Delete and Rename then left that other file alone as changed and said so, and New Collection
  took it in. In the same way, a click on a row of Check Images whose name another file has taken
  since the check shows nothing, where it showed that other file.

### Fixed

- Keywords, comments, alt text and stars, also those of a Lightroom import, look up the
  folder of each sidecar again for each change, as another window does. Before, a window kept
  what it found for a folder the first time for the rest of the session, also after another
  disk was mounted there with the same device and folder numbers, and could then take another
  sidecar lock than a window started later: the two could write one sidecar at once, and one
  change could be lost.
- Keywords, a comment or alt text from the info panel that are saved while the entries of a
  collection or of a saved file list are still being checked wait for the listing, as before,
  and are then left out when another program put another file at the photo's name after the
  panel read it, with "The metadata edited for 1 file was not saved, as the list no longer has
  them". Before, they went into the sidecar of that other file. Where the folder's file system
  keeps no inodes (a FAT card), nothing tells the two files apart, and the edit is saved as
  before.
- Keywords, a comment or alt text typed in the info panel for a photo that the panel could not
  look at when it read it, as on a share that dropped for a moment, are checked against the file
  the folder's listing found at the name, as an edit read without such a failure is. When
  another program has put another file at the name since, the edit is not saved, "NAME: another
  file has taken its name: the folder is read again" is told, and the folder is read again.
  Before, the edit was saved unchecked, into the sidecar of that other file. Where the listing
  knows the file by no inode (a FAT card) or has not checked the entries of a collection or saved
  file list yet, the edit is saved as before.
- Export Frames and Save This Frame look whether the image is still the one shown after each
  frame is read, before it is saved, and stop with "Could not save the frames: NAME: the file was
  changed meanwhile" when another file has taken its name. Before, they looked only before the
  frames were read, so the frames of a file put at the name in that moment were saved. Save As
  and Crop read the image's sidecar, and the metadata of an image too large to be read whole,
  before they look, so a copy no longer takes them from another photo put at the name right
  after the look.

## [0.112.0] - 2026-11-30

### Changed

- Three causes of a failed picture are now told in the language of the interface: a picture
  with more pixels than Glimt decodes, an added format's image too large, and an SVG whose
  drawing did not end in time. Check Images and the thumbnails decide by the kind of failure,
  not by its words, so a translated cause changes nothing in what they do with the file.
- Check Images lists a picture that the image, TIFF or JPEG XL reader refuses by its own memory
  limit as one that could not be checked, as it lists one larger than Glimt decodes, and no
  longer as broken. The same holds for a TIFF that the image reader does not take, which Glimt
  then tries with the TIFF reader (such as grey of floats, of signed or 32-bit integers, or of
  2 or 4 bits, which it shows that way), when the TIFF reader finds it larger than Glimt
  decodes, or its read failed, as on a share that dropped; the thumbnail of one whose read
  failed is no longer marked failed. A PNM or HDR picture whose header claims a size too large
  to be counted, and an ICO whose entry claims too many colour planes or bits per pixel or too
  large a hotspot, are now listed as broken, and no longer as not checked.
- An added format whose program the time limit stopped is told as not ended in time, also when
  it wrote a word such as "memory" before, and no longer as out of memory under its limit.

### Fixed

- A file copied, or moved to another disk (Copy To, Move and Back Up, and the sidecars that go
  with them), is now looked at under its new name once its copy is closed, and the step goes on
  only when the look finds a file of all that was copied: a move removes the original only then.
  On a mount that sends a file when it is closed (rclone with its default cache mode, MTP), an
  upload that failed at that moment went unseen, and a photo moved there from another disk was
  removed from its old place though it never arrived whole. Now the move fails and is told, and
  the original keeps its name. A copy cut short at its new name is taken away only while that
  name still holds the copy Glimt wrote; a file that another program put there meanwhile is
  kept. The copy is also closed before it takes its new name, and every file Glimt writes whole
  (a sidecar, a collection, the settings, a thumbnail, a PDF) takes its name only once a look at
  its temporary file, after it is closed, finds all that was written.

## [0.111.0] - 2026-11-29

### Fixed

- After Glimt was stopped during a Move, a photo that the Move had already moved could be
  renamed, moved or deleted at its new name while the next start still looked at the Move's log
  (on a share that did not answer, say), and its marks and stars stayed at its old name without
  a word. Now every file waits until the start has read the job logs that a kill left, and the
  files those logs name wait until the start has decided about them, or for the rest of the
  session when it keeps them in a log for a later start: a rename, move, copy, delete, tool,
  crop, turn saved, mark or star on one, a copy, move, rename, save or new folder that would
  take its name, or stars imported from Lightroom, is refused with a notice, and a crop, Export
  Frames or Copy for Sharing takes its name for one already taken. The name of a photo that a
  delete for good cut short waits the same way, for the rest of the session in which a start
  found the photo gone, as only the next start finishes it. Keywords, comments and alt text are
  still written to its sidecar. A photo that another program moved or deleted at its new name
  before the start is now told, when its old name can be looked at, and its marks stay at its
  old name.
- After Glimt was stopped during a Move, another photo put at a moved photo's old name before
  the next start (a camera gives its names again) took the moved photo's marks and stars. Now
  the marks follow the moved photo when its new name holds it, and the other photo keeps its
  own sidecar. When the new name holds nothing, the marks stay at the old name, and the file
  there is told.

## [0.110.0] - 2026-11-28

### Changed

- Six causes of a failure are now told in the language of the interface: a program that gave
  too much output or failed without saying why, lp from CUPS that could not start, a portal
  that failed, a colour profile that is not RGB, and a TIFF page in a colour format Glimt
  cannot show.

### Fixed

- `--remote … --wait` sent right after a start waits until the Moves, deletes, Undos from the
  trash and folder jobs that a kill cut short are put right (their files' marks, stars and
  collection entries follow them, are forgotten, or come back), and until the title shows the
  window's ID. The plans of a Rename Many cut short are asked about at once, also while the
  window waits for no input; `--wait` does not wait for that answer.

## [0.109.0] - 2026-11-28

### Changed

- Structural work, with nothing changed for the user: each act on a file now takes a proof
  that the file was checked right before it, a second name of a file goes only with a proof
  that it is the same file, and a rename hands its folder's sync on as a value.

## [0.108.0] - 2026-11-28

### Added

- Each release has a Flatpak bundle, glimt-X.Y.Z-x86_64.flatpak, built and smoke-tested with
  the other packages, in SHA256SUMS and with its attestation. `flatpak install --user` of the
  file fetches its runtime from Flathub. Glimt itself comes to Flathub with 1.0.

## [0.107.0] - 2026-11-28

### Changed

- --random, --layout and --fade apply only to the window they start, and are no longer saved to
  the settings: a script's glimt --random no longer makes every later start random. The View
  menu and Preferences still save these settings as before.
- A few names were made clearer before 1.0 freezes them. In the settings file, sort=date is
  sort=modified, show_subfolders is include_subfolders and remember_dir is remember_folder, and
  the window state's last_dir is last_folder; the action ThumbnailGrid (in keys= and
  --remote run) is ImageAreaGrid. A settings file of an older Glimt keeps every choice: the old
  names are read once, and the next save writes the new ones. A script that runs
  --remote run ThumbnailGrid must run ImageAreaGrid.
- --remote info's line size is file_size, as the template field %file_size% is named. A script
  that reads the size key must read file_size.
- A job log names the log it was written from in a from-log record (old-log before); a log
  that a kill left under an older Glimt is still read.

## [0.106.0] - 2026-11-28

### Added

- A date filter in the search field: date:2024, date:2024-06 or date:2024-06-15, or a range
  such as date:2024-06..2024-08 (date:..2023 and date:2024.. leave an end open), ends included.
  It finds photos by their EXIF date original, or by the modification time for a file without
  one, and combines with the other terms; a date it cannot read is told under the field.

## [0.105.0] - 2026-11-28

### Added

- Remember file lists for faster loading (Preferences, off by default): a folder opened again,
  also at the start, shows its list from the last time at once while it is read again, and the
  list read then takes its place. Actions on its files wait until it is read. The lists are
  kept in ~/.cache/glimt/lists, readable only by you; Clear saved lists removes them, and so
  does turning the setting off.

### Changed

- Marks and stars set on a collection's entries before Glimt has checked them are refused with
  a message, until the collection is read. Before, they were written without a look, under a
  name where there might be no file, and the next file of that name showed them.

### Fixed

- The files kept in the list from a folder that could not be read go into their places in the
  list's order. Before, they stayed after the file they followed, and the files of the folder's
  next parts or a rename could land in the wrong places beside them (#285). In EXIF date order
  they dropped out of the list and the selection.
- The list of the files that a Rename Many cut short left under the wrong names is saved only
  at a name ending in .txt or .m3u. Before, a name picked in the chooser could be an image or a
  collection, which the list's text then replaced (#329).

## [0.104.0] - 2026-11-27

### Added

- While a folder or a tree is read, a thin line pulses at the bottom of the file list, right
  above the status bar. Preferences → File list turns it off, and it is left out when the
  desktop asks for less motion (animations off).
- File → Save List As… saves the list as the window shows it (only the matches while a search
  is on, in their order) as a plain .txt list, which Glimt opens again as a list: one image on
  each line, relative to the list's folder, or absolute for an image outside it.

## [0.103.0] - 2026-11-27

### Added

- While a folder or a tree is read, the status bar counts the folders and images read so far
  ("Reading folders… 1,234 folders, 56,789 images") in place of "Reading folder…", so a long
  read of a tree on a share shows that it moves.

### Fixed

- Find Duplicates' "Move to Trash Anyway", clicked after "Uncheck all", no longer asks to move
  the image shown to the trash, which nobody checked.

## [0.102.0] - 2026-11-27

### Fixed

- A name that holds a backslash is shown with the backslash doubled, so the text "\n" in a name
  is no longer taken for a line break. A FUSE mount whose source is one plain word, which can be
  a user's name, is shown as "fuse" in a notice, not by that word.
- A collection's name and the name of a theme of your own are shown with their line breaks and
  marks of direction as escapes, as file names are, in the menus and the notices.
- More names are shown with their line breaks and marks of direction as escapes, as file names
  are: an added format's and a tool's name, a program's, a printer's and a keyword's, a colour
  profile's path and name, a network address and its server, a file system's type, the folders
  and collections of a Lightroom catalog, and the window's name (--name) and ID in the title and
  when Identify shows it. So is the reason that a library or a program such as ffmpeg gives when
  something fails.
- When sqlite3 cannot be started, Import Lightroom Catalog says that it needs sqlite3 in the
  language in use, not in English.

### Changed

- Text read from a file, such as an EXIF field, a keyword or a comment, is shown on one line in
  the window title, the full screen info, a print's caption and the notices, with a line break
  written as "\n" and its backslashes as they are. The info panel still shows a comment with
  its own line breaks. The names of tools and of applications in Open With are shown on one line
  too.
- Internal: every text shown to the user is now a type of its own that only translated texts,
  escaped names and a few named kinds of text make, so a name that was not escaped cannot reach
  the window. Nothing else changes in use.

## [0.101.0] - 2026-11-26

### Fixed

- A turn or an edit that Glimt saves at closing, and whose save failed at once, closed the
  window without saying so. The window now stays open with the failure on screen.

### Changed

- Internal: choices that each caller had to pass right, such as delete to the trash or for good,
  copy or move, and whether a job writes sidecars, are now types that the compiler checks, so a
  wrong value cannot be passed. Nothing changes in use.

## [0.100.0] - 2026-11-26

### Fixed

- A folder on a file system that Glimt does not know to be local, such as virtiofs, VirtualBox's
  shared folders (vboxsf), Ceph, AFS or Lustre, is treated as a share, as SMB and NFS are. A
  lost or cached answer there no longer counts as a step that did nothing, Delete offers to
  delete for good instead of making a trash there, background reads go through the share's
  gate, and the status bar does not sum the sizes there (#322).
- Save As, Crop, a turned PNG or WebP and Copy for Sharing read the photo's file once, and are
  refused with the photo's name when it or its EXIF or XMP cannot be read. Before, they wrote
  the copy, or the turned photo's own file, without its keywords, comment, stars, camera, date
  and place, and a turned PNG or WebP without its text, DPI, gamma or colour profile, untold. A
  copy with its metadata stripped is still made (#325).
- The info panel and the search show the keywords, comment and alt text inside a TIFF or a DNG
  whose XMP is long for its first image, such as a Photoshop TIFF with a long history or a DNG
  with a small preview, or a DNG whose first image is the raw sensor data. Before, they showed
  none, and a keyword added then started a sidecar that hid the file's own keywords. Save As and
  Crop of such a TIFF or DNG keep its XMP; before, the copy left out its keywords, untold.
- A keyword, comment or alt text is not saved, and the failure is told, when the XMP inside the
  photo cannot be read, such as on a share that stopped answering or in a file cut short.
  Before, a sidecar was started without the photo's own keywords and hid them from then on.

## [0.99.0] - 2026-11-26

### Fixed

- A write that fails while a close waits for it no longer leaves the notice that Glimt closes
  when the file operations are done above the failure, as the window stays open.
- A video, HEIC or AVIF asked for while the image area has no width or height yet is decoded,
  instead of failing as too large and staying failed for the folder, and so is one much wider
  or taller than its box, such as a panorama's thumbnail (#211).
- When the reading of the `exif:` search's index ends unexpectedly, it is told once and not
  started again for the whole folder at once, round after round (#186).
- A decode that keeps the processor busy for over two minutes on a slow machine no longer makes
  the folder's other thumbnails wait until it ends (#255).
- An XMP prefix is read as the Description that writes it binds it. A `dc:subject` that another
  Description writes in another namespace with the same prefix is no longer shown among the
  keywords, taken out by an edit or written back as a keyword, and Copy for Sharing names and
  writes it in its own namespace (#173).
- A comment or alt text written without a language beside one written as x-default no longer
  reads back as the old text after an edit (#181).
- Copy for Sharing names an XMP tag written with the prefix `group` by its namespace, and a
  PNG keyword that starts with `group:` as "PNG text group:…", so leaving either out leaves
  out the same parts of the file before and after the choice is saved. A keyword left out in
  an older saved choice stays left out (#215).
- A listing of a tree can no longer be made to leave out an image until its end by names made
  to share a hash (#288).
- A sidecar that another window wrote at a photo's new name while Rename Many ran now goes with
  the photo when the next start puts the names back, finishes them or leaves them as they are
  after Glimt was stopped, as the window's own undo moves it. So does one that an undo cut short left at the old name
  or at a hidden name of a swap (#310).
- Marks and stars that another window set on a photo under its new name while Rename Many ran
  now stay with the photo, added to its own marks and stars: under its new name when the
  renames go through, and back under its old name when they are stopped or fail, also when the
  next start puts them right after Glimt was stopped. Before, the photo's earlier marks were put
  over them, or they stayed behind at the new name. An old mark that a file deleted outside Glimt left at the new name still never
  goes on the photo (#311).
- A share's error that broke off a Move at the very moment the user pressed Stop is now told,
  no longer taken for the Stop (#304).
- On NFSv3, a rename whose link the server made but answered "already there" no longer leaves
  a second name or a second copy, such as two copies of an image cropped (#307).
- A minimized window takes the changes that the folder watcher sees as they come, where they
  piled up until the window was shown again (#188).
- A Move to Trash or a Move Folder to Trash whose trash failed is judged by what each file's
  move answered, not by a look at its old name, which a share's cache may still show. A file
  that may have gone all the same keeps its marks until the next start puts them right. When
  gio fails partway, each file on a local disk is judged by its own name, so the files that
  went can be undone and a photo that stayed gets its sidecar back (#308).
- On a share, the folder watcher's first look at its folders and a tool's look at the files
  it is given wait for the image the window waits for, as every other look in the background
  does (#294).
- A notice that comes in the same moment as a failed write, such as Add to Collection's
  "added" when the collection could not be saved, is shown above the failure, no longer taken
  away by it (#301).
- The EXIF window draws the fields kept of the image before as unavailable while the next
  image is read, as the info panel does, so a screen reader no longer reads them as the new
  image's (#192).
- A network mount through FUSE without a type of its own, such as davfs2, is named "fuse" in
  the delete question and the other messages, no longer by its address, which can hold a user
  name (#312).
- A file or folder name with line breaks, other control characters or a mark that turns the
  text around is shown with them as escapes (`\n`, `\u{202e}`) in every question, notice and
  label, so a planted name can no longer add a sentence of its own to the delete question
  (#189).
- Check Images' Select Them no longer selects a file that another program wrote anew in place
  since the check, which may now be a good photo (#202).
- The start after Glimt was stopped no longer takes another card or stick in the same reader
  or port, in the same boot, for the one a job worked on: not a card cloned with dd, which has
  the same volume (#272), nor in the Flatpak a second ext4 stick (#314). Their marks are kept
  until the right one is back.
- A job stopped on a card whose volume was noted is finished at a start in a later boot where
  no volume can be read, as after a switch to the Flatpak, instead of keeping its log for good
  (#278).
- A folder behind a bind mount of the same disk that is not mounted yet at the start no longer
  counts as deleted, so the marks of its files are kept (#270).
- In the Flatpak, a file on the host's bind mount of a folder from another disk goes into the
  trash at the mount's top, as on the host, instead of being offered for deletion for good
  (#161). A bind mount of a folder of the same disk no longer gets a trash at its top, which
  the host's file managers do not list (#162).
- A Flatpak window and a native window now keep each other out of a sidecar while one edits
  it. The Flatpak asks for the host's Glimt runtime folder for this (#170).
- A tool whose program's path is not UTF-8 is started by that path. A program that could not
  run, or that needs the Flatpak's permission, is named with escapes in the failure told, as a
  file name is.
- Remove Thumbnails of Deleted Files reads the thumbnail cache after the image the window waits
  for when the home folder is on a share. The status bar's sizes no longer read udev's data
  before the image the window waits for.
- After gio fails to trash files on a share, the files left are no longer looked up in the
  mount table again for each comparison of their sort.

## [0.98.0] - 2026-11-24

### Added

- The folder path above the folder list is a button for each folder, and a click on one opens
  that folder. A long path keeps its last folders and puts the first ones behind "…". A click
  on the empty part after the folders, or Tab to it, turns the path into the text field to
  type a path in, as before; Esc turns it back.

### Fixed

- Glimt no longer hangs at start when `$XDG_STATE_HOME` and `$XDG_DATA_HOME` are one folder and
  the marks file cannot be looked at, and every window now locks the marks file by the file its
  name leads to, also through the link left at its old name, so two windows never write it
  under different locks.
- The move of the marks file at start no longer removes its old name when a look at either name
  fails, as on a share for a moment. Through a linked folder both names may be one file, and
  every mark was lost. Both are kept now, and Glimt says so.
- A share that stopped answering no longer holds up the background work (thumbnails, images
  read ahead, sizes) on another share for five seconds: each share now takes its turns on its
  own, also each smb:// share that GNOME Files mounts. With Include Subfolders, the local
  thumbnails of a tree no longer wait behind a stalled share mounted inside it (#292, #264).
- On a share, the work waiting for its turn takes it as soon as it is free, no longer up to
  20 ms later (#293).
- With the Fastest preset, the image the window waits for on a share no longer waits up to
  five seconds behind the images read ahead: one decoder is always left for it (#295).
- After a job on a memory card was cut short, the next start no longer takes another card in
  the same reader for the one the job worked on where the card's volume cannot be read, as in
  the Flatpak or when an entry of /dev/disk/by-uuid cannot be read, so the marks of the other
  card's photos are no longer forgotten. The card is told by the number the kernel gave it
  when it was put in, and where nothing tells, the job waits for a later start with its marks
  (#305, #306). That number holds only until the computer restarts: after a restart, such as
  after a power cut, a FAT or exFAT card is told by its device alone there, as before.
- A WebDAV folder mounted with davfs2, an Azure container mounted with blobfuse2 and a phone
  mounted with go-mtpfs now count as network folders: Delete no longer offers the trash there,
  and their sizes are no longer summed over the network (#257).
- With Include Subfolders, a change in one subfolder that holds a link to another part of the
  tree, or to its top, no longer reads that part again, and the folders that Auto Refresh
  watches no longer grow at each change. What the watcher saw change between two readings of a
  tree no longer grows either (#290, #291).
- A collection sorted by date or EXIF on a share no longer holds up the slideshow's next image
  while it is read again: its looks at the photos wait for the image, as a folder's do (#286).
- The thumbnails of a folder whose share stopped answering are no longer queued again each
  time the folder is opened while the share is down (#262).
- Copy for Sharing with neutral names into a folder that can be written to but not read, such
  as a drop box, no longer looks at every earlier copy's name, which took minutes on a share
  (#220).
- Rename Many and its Undo hold the sidecar locks of one photo at a time, so a rename that
  hangs on a share holds up few sidecar writes in other windows. Before, they held those of
  every photo for the whole job, nearly all 64 for 100 photos (#153). A photo changed after
  the renames were planned, or whose sidecar Glimt wrote since, now stops the whole Rename Many
  and puts back the names already changed. Before, that photo was left alone and the others
  were renamed.
- An edit of keywords, stars or a comment made while Rename Many runs is saved when the rename
  ends, also when a collection opened meanwhile is still being read. Before, it waited for
  that collection, and was lost when its listing failed (#263).

## [0.97.0] - 2026-11-24

### Fixed

- A rename on a share that dropped its answer is judged the same way everywhere. On rclone,
  s3fs and MTP, which give a renamed file a new time, such a rename now counts as done when the
  file is at its new name; before, it was always told as failed. A rename is no longer tried
  when the look at its file just before it fails, so it cannot be done without Glimt knowing.
  On a file system that keeps a file's inode number through a rename (ext4, xfs, btrfs, tmpfs,
  NFS and the like), a copy of the photo, or another folder, that another program put at the
  new name meanwhile is no longer taken for it; on FAT, exFAT, SMB and FUSE file systems it
  still can be. A sidecar that a share lost in a failed move or Undo from the trash is told,
  no longer reported as beside its photo, and in a move whose photo could not go back it is
  told as at either name or at neither, no longer as at its old name. Undo from the trash
  remembers a photo whose way back into the trash lost its answer, so a later Undo finds it,
  and a sidecar that is a link is no longer told as left at its old name when it may have
  moved. A move to another disk keeps a new version saved at the old name right as the copy
  began.
- A job log kept for a later start and written anew no longer forgets the older log it was
  itself written from. When the start had failed to remove that older log, the next start read
  it as a log of its own and gave its marks, stars and collection places again, over changes
  made since or to another file that took the name (#279).
- A hidden folder that Glimt left in its folder of job logs, when it was killed while it began
  a job's log, is removed at a later start (#273).
- Outside the Flatpak, a start after a kill no longer forgets the marks and stars of photos
  when another card is in the reader at the same path. That was possible when the card's
  volume could not be noted, or when the card was swapped during the start. On a card or stick
  whose volume is not known, the job's log now waits until the start can tell the card. Where
  no volume can be read at all, as in the Flatpak, a FAT or exFAT card is still told by its
  device alone, as before, so that a job killed on it still finishes. There another card in
  the same reader can still be taken for it.
- A start that keeps a job's log because it cannot finish it yet, as with a card or share that
  is not there, now says so once, with the folder of the logs. Before, such a log stayed
  without a word.

## [0.96.0] - 2026-11-24

### Changed

- The notices at the foot of the image are easier to see and read: near-white text on a dark
  card, at most 70 % of the image's width and wrapped over several lines. Each failed write,
  and each thing Glimt tells at its start, is a message of its own, so that none hides
  another. An error or a refusal has a red stripe and a warning sign, and an ordinary notice,
  such as Saved, a blue stripe; a job log that could not be saved, also by an Undo beside
  another error, now counts as a failed write, which `--remote … --wait` reports. A name with
  a line break refused by a mark or by Add to Collection is told as an error, under what was
  added. Before, every notice was
  one long line of light red text on a see-through band across the whole image.
- Marks and stars are kept in `~/.local/share/glimt/marks` (`$XDG_DATA_HOME`), beside the
  collections, where backups look for the data you made, instead of `~/.local/state/glimt`. The
  first start moves the file there, before the window opens, and never loses it: when the move
  fails, Glimt says so and keeps the marks where they were. It leaves a link in the old place,
  so a Glimt 0.95 window still open goes on with the same file. When both places hold a marks
  file with different marks (an old backup copied back), the new one is used, the old one is
  left as it is, and Glimt says so at each start and in `glimt --check-config`. A backup script
  of your own needs the new path.
- Before 1.0 freezes them, names that misled are renamed. Each old name is no longer read.
  Unless a line below says otherwise, its setting goes back to its default once, and
  `glimt --check-config` names its line:
  - the settings `exif_rotate`, `print_template` and `thumb_size` are now `auto_rotate`,
    `print_caption_template` and `thumbnail_size`;
  - the photo papers of `print_paper` are stored as `10x15cm` and `13x18cm` (the dialog still
    shows "10 × 15 cm" and "13 × 18 cm");
  - the languages Norwegian bokmål and nynorsk are stored as `nb` and `nn`. A stored `no_nb`
    or `no_nn` now gives bokmål, and `glimt --check-config` does not name it: nynorsk users
    choose Norsk nynorsk once more;
  - the actions `Icons` and `Pause` are now `IconGrid` and `PauseSlideshow`, in `keys=` and in
    `--remote run`; their menu labels and keys are unchanged;
  - the EXIF fields of the full screen info and the print caption are named as `--remote info`
    names them: `%file_size%`, `%taken%`, `%exposure%`, `%aperture%`, `%iso%`,
    `%focal_length%`, and `%camera%`, `%lens%`, `%exposure_bias%`, `%flash%` and `%gps%`,
    instead of the info panel's labels (`%Taken%`, `%Focal length%` …). The default full screen
    info follows by itself. A template of your own is kept, but its old EXIF fields are left
    empty, and Glimt does not tell this: rename them by hand.

### Removed

- The old names that 0.74.0 to 0.80.0 renamed are no longer read, now that 1.0 is near: the
  settings' old keys (such as `trash`, `delay`, `osd`, `icons` and `low_memory`), the window
  state's `window_pos`, the retired `app_name_first`, the actions' old names in `keys=` and
  `--remote run` (such as `Up`, `Home`, `Escape`, `Prev` and `ExifRotate`), `--remote prev`,
  and the theme name `Contrast`. Such a setting goes to its default, the theme `Contrast` to
  the desktop's look, and `glimt --check-config` names the line of an old key or action. Use
  the new names, which every version since 0.80.0 reads.
- Tools are no longer read from the old folder `~/.local/share/glimt/plugins`, nor added formats
  from `~/.local/share/glimt/decoders` or with the old header `[Glimt Decoder]`. Glimt leaves
  those folders as they are, and while they hold desktop files it says so at each start and in
  `glimt --check-config`: move their desktop files into `tools` and `formats`, and give an added
  format the header `[Glimt Format]`.

### Fixed

- The print dialog remembers PDF file as the choice also when CUPS has a printer. Before, it
  chose CUPS's default printer again at every print, because "PDF file" was stored as an empty
  value, which also meant that nothing was chosen yet.

## [0.95.2] - 2026-11-23

### Fixed

- A slideshow on a network share that serves one request at a time, such as an SMB share opened
  in GNOME Files over Wi-Fi, moves on as soon as the share has brought the next image, also with
  Include Subfolders in a tree of many folders. Before, an image could stand for many seconds,
  the title stood still with it, and Page Down changed the title but its image came late
  (reported for 0.95.1), because Glimt's own looks in the background (the folder watcher, the
  reading of the tree, the thumbnails, the images read further ahead and the other readers)
  stood in the share's queue before the next image. They now wait for the image the window
  waits for, one at a time, and the folder watcher takes at most a tenth of the share's time.
- A slideshow with Include Subfolders started on a tree that is already read whole plays it
  without reading the tree again, and a change that the folder watcher sees in one subfolder of
  a tree reads only that subfolder again, with the folders added or removed below it. Before,
  both read the whole tree again, which on a network share takes minutes (reported for 0.95.1).

## [0.95.1] - 2026-11-22

### Changed

- No Flatpak bundle is built with the releases until 1.0. The other packages are as before.
- Several folders shown together are one list in the sort order. In Name order the list is now
  in name order, whatever order the folders were given in. Before, each folder's images came
  in the order the folders were given.

### Fixed

- A slideshow with Include Subfolders shows the subfolders' images while the tree is still
  read, in random order and in name order, also when it was started with `--slideshow`, of one
  folder or of several, while the folder opened was still being read, or after another sort
  order was chosen. Before, it played only the images of the folder
  opened until the whole tree was read, which on a network share can take minutes, and it
  stood still in a folder with no images of its own. The next images are read ahead and stay the next ones
  when more of the tree comes, so a new part of the tree no longer takes away a decode the next
  slide waits for. A round never waits for the tree: it shows each image listed once, and those
  read later join it. With Repeat the next round begins at once, and without it the slideshow
  stops once every image listed so far has been shown, also when more of the tree is still
  being read (#256).
- The file list stays in its sort order during a slideshow, also in random order, and only
  grows as a tree is read. The slideshow picks its images itself, among those the search shows:
  in name order the next one in the list that the round has not shown, also after an image
  shown by hand, in random order any of them. R changes only how the
  next image is picked, at once, and the round goes on. ← goes back through the images shown and
  → forward again, Home starts over from the first image, and a stop keeps the image shown,
  selected and scrolled to in the list. Before, the slideshow put its own order into the list.
- While a tree is read, its images go into the list in the sort order chosen, also by date,
  size, EXIF date, number or extension, descending and without Case, and each image is looked
  at once. After another order is chosen, the list is put in the new order in the background,
  and the tree's images go in by it from then on. Before, they went in by name until the whole tree was read.
- In a slideshow, ←, →, Home and End clear the selection, also with Shift, so Delete, Move or a
  keyword after them acts on the image shown. Before, they acted on a selection made before the
  slideshow.
- Show Hidden Files turned off, or a type left out in the Types menu, takes those images out of
  the list at once. Before, a tree read on a share kept them, and the slideshow showed them,
  until the tree was read again.
- On a network share, the reading of a tree pauses between folders, for up to a second each,
  and in an order by date, size or EXIF date also between its looks at the images, for up to a
  second in every hundred looks, also while the list is put in another sort order and when the
  whole list is sorted, while an image that the window waits for is read: the shown
  one, the next one for the slideshow or an arrow key, or another pane. Before, the image was
  read behind the tree. With
  many images in a tree, each part of it costs the window no more in random order than in name
  order (#256).
- The file list, the folder tree and Pan view no longer keep the processor busy for about a
  second after they scroll to one of their last rows, as a slideshow often does. Before, they
  scrolled past their end and sprang back, drawing every frame they could meanwhile.

## [0.95.0] - 2026-11-20

### Changed

- Glimt no longer reads the logs that Glimt 0.92 or older left in `renames/`, `moves/` and
  `deletes/` after a kill. An empty such folder is removed at the start. One that still holds a
  log is kept, and the start says to run Glimt 0.94 once to put it right.

### Fixed

- A Move to a network share whose file had to go back, because a sidecar could not follow, and
  whose way back may have been done, keeps its log again, so the next start makes the marks and
  stars follow the file. Before, the log went and they could stay at the old name.
- An Undo from the trash that could not tell whether one file came back no longer gives the
  other files their marks, stars and collection places again at the next start, over changes
  made since or to another file that took the name.
- File → Back Up made while a job finished could fail as not whole, when the job's log was
  removed while the backup copied it, and it counted the job logs among the files backed up.
  The backup no longer looks at the job logs it leaves out (#271).
- A job killed on a FAT or exFAT camera card is now told from another card in the same reader
  by the card's volume. Before, the start could take the other card's files for those of the
  job and forget marks and stars, or not follow a photo that a Move took off the card (#266).
- A job killed on a camera card or USB stick (FAT, exFAT, ext4, NTFS and any other file system
  on a disk) now finishes when the card or stick comes back under another device number, as it
  does when the reader or stick is plugged in in another order. Before, its
  log stayed at every start until the card got its old device number again.
- A Move on a share that lost the answer to a rename no longer takes another file at the new
  name for the photo, and one it cannot tell about keeps its log, so that the next start makes
  the marks follow the photo when it is at its new name (#176).
- Rename Folder, Undo from the trash, Move Folder to Trash, Delete and Move to Trash on a share
  that lost the answer to a step now keep their log too, so that the next start gives the marks
  and stars to the files where they went. Undo again of a file that came out of the trash
  without an answer now counts it as back, where before it failed every time.
- A step put back on a share that lost its answer now keeps the job's log too: Undo from the
  trash that puts a photo back into the trash, as its sidecar cannot come out, a Move that takes
  a photo back for the same reason, and a Delete whose look after the photo went failed. Before,
  a photo put back into the trash lost its .trashinfo, and its marks were given to a name where
  it may not have been.
- File → Back Up left out the logs of Glimt 0.92 and older in `renames/` only, so a backup could
  hold those in `moves/` and `deletes/`, which a restore put right again. And a log that Glimt
  0.93 or 0.94 had written anew in `jobs/` when a kill came is now removed at the start, so the
  start no longer asks to run Glimt 0.94 for it, which would put its job right a second time.
- A start that cannot find a FAT card's volume, or cannot look at a folder, now keeps a killed
  job's log for a later start, rather than take another card's photo for the one that stayed.

## [0.94.0] - 2026-11-20

### Fixed

- File → Back Up made while a Rename Many ran copied its plan, as the backup left out only the
  plan folder of before 0.93. After a restore, the next start asked about the plan and could put
  the old names back. The backup leaves out the job logs again, of the jobs running and of those
  a kill cut short.

## [0.93.0] - 2026-11-20

### Changed

- A Move, and the Undo of one, keep their log in the new job log format in
  `$XDG_STATE_HOME/glimt/jobs/`. The next start still puts right, once, a Move log that
  Glimt 0.92 or older left in `moves/` after a kill, and removes it. A job log of a newer Glimt
  is left alone, and the start says so.
- A Delete, a Move to Trash and Save As's sidecar set aside keep their log in the same format.
  The next start puts right, once, a delete log that Glimt 0.92 or older left in `deletes/`,
  and moves one it cannot finish yet into `jobs/`, where no older Glimt reads it again (#224).
- A photo deleted for good when Glimt was killed, without a record that its delete was done,
  keeps its marks and its sidecar put aside at the next start, which says so. A later start
  finishes the delete when the photo is still gone, or gives the sidecar back when it is there.
- Rename Many keeps its plan in the same format. The next start writes a plan that Glimt 0.92
  or older left in `renames/` after a kill anew in `jobs/`, removes the old one, and asks about
  it as before, so the files get their names and keep their marks.
- A delete or Move to Trash cut short by a kill on a card keeps the marks of its files while
  another card is mounted at the same path, on a file system that keeps its folders' inodes
  (not FAT or exFAT), and finishes when the first card is back (#179).
- A photo that a delete for good finds gone only after an error, as on a share that lost the
  answer, keeps its sidecars under their hidden names, which Glimt tells, rather than delete
  them, as another program may have moved the photo away at that moment (#176).
- Undo from the trash keeps a job log of the marks, stars and collection places it puts back,
  so that Glimt killed while the files come back no longer loses them: the next start gives
  them to each file that is back (#235).
- Rename Folder and Move Folder to Trash keep a job log. After a kill, the next start makes the
  marks and collection entries follow a renamed folder, or forgets them for a trashed one, so a
  later folder of the old name does not show them (#248).

### Fixed

- A job that starts while another window starts no longer finds its new log taken by that
  window's look for logs left by a kill. Rename Many and Rename Folder refused to start then,
  and a Move or a delete went on without its log (#268).

## [0.92.0] - 2026-11-19

### Changed

- The status bar tells about the shown image in a compact line, `1800 × 1200 · 920.0 kB · 5 / 16`,
  instead of Geeqie's `( 1800 x 1200 ) 920,000 bytes [5/16]`.
- The selection in the file list and the icon grids is a soft, rounded tint of the selection
  colour with an outline in its full colour, and thumbnails have rounded corners, as the
  theme's buttons.
- The file list, the icon grids, the folder list and the folder tree fade their content out at
  the top or bottom edge where there is more to scroll to.
- The file list and the info panel (Ctrl+K) slide in and out instead of popping, also for full
  screen and Hide File List.

## [0.91.0] - 2026-11-19

### Changed

- A folder on simple-mtpfs, jmtpfs, onedriver, google-drive-ocamlfuse, goofys or juicefs counts
  as a network folder, whose sizes the status bar no longer sums. The Help Manual names ftp://,
  dav:// and davs:// as network locations Glimt can open.
### Fixed

- An edit made on a collection before its entries were checked is no longer written to a folder
  entry when Rename Many ends, or over a newer edit when another folder opens first. When the
  collection's listing fails or another folder opens, the edit is told as not saved, and
  `--remote … --wait` answers "not done".
- A delete log that a later start must finish keeps only the files still to be done, so each
  start no longer looks at every file of a long delete again.
- A sidecar that is a symbolic link and cannot be moved with its photo is now told, and stays
  at its old name. Before, the failure was dropped without a word.
- A decode or thumbnail worker that a broken file ends is replaced at once, rather than leaving
  its place empty.
- A page of thumbnails on a share that stopped answering no longer uses up the thumbnail workers.
  Its later thumbnails wait until the share answers, and other folders' thumbnails go on.
  This holds also with Include Subfolders, however many subfolders the thumbnails come from.
### Fixed

- A random slideshow with the subfolders starts at once with the images already listed,
  instead of showing no slide until the whole tree is read, which on a share can take minutes.
### Fixed

- A save no longer looks at the photo for Rename Many's plans when no plan moves it, and no
  longer holds the photo's sidecar lock while it notes the plans.
- An added format's program is no longer stopped as too slow while Glimt waits for room in the
  memory budget, and its output takes no more of the budget than the most it may write.
### Fixed

- Copy for Sharing looks that each image is still the one picked after it has read it, so a
  photo given its name meanwhile no longer gives the copy its EXIF and XMP, and a sidecar
  written at a copy's name while it is made no longer goes to the copy.
- A sidecar written where a link was no longer takes the permissions of the file the link
  points to, and a file written again keeps no set-ID bit.
- A keyword, star, comment or alt text set on a collection's entry before its listing has checked
  it is written once the listing has, so a folder named there gets no sidecar and the edit is
  kept.
- Find Duplicates' Move to Trash looks at each group's unchecked files just before the trash, so
  an original edited while the question is open keeps its copy.

## [0.90.0] - 2026-11-18

### Fixed

- A keyword or alt-text edit no longer holds up other sidecar writes while it reads the image's
  own XMP, and a save after a Rename Many no longer holds up other windows' saves while it looks
  at the photo on a share.
- Save As over a file writes down the sidecar it sets aside, so that the next start gives it
  back when Glimt was killed, or a share lost the rename's answer, before the copy took the name.
- When a share cannot tell whether Save As's copy took the name, the message also says that the
  replaced file's marks and stars were left at the name.
- Rename Many's repair after a crash renames nothing when its list of the files cannot be read,
  rather than renaming by the names alone without checking each file.
- A share that stops answering no longer stops the decoding of other images: a decode stuck
  there gives its part of the memory budget back after 10 seconds.
- An added format's program counts what it writes in the memory budget while it runs.
- At start, a screen profile on a home folder that stopped answering no longer holds up the
  first images.
- In the Flatpak, a desktop portal that stops answering ends Print and Open With after 30
  seconds instead of holding them for good.
- Undo of a Move keeps a log as a Move does, so that the marks and collections of the files
  moved back follow them at the next start when Glimt is killed before they followed.
- After Glimt was killed during a delete, the next start takes back from the trash only the
  sidecars trashed at the time of the delete, and Adobe's sidecar only to a RAW file that owns
  it alone. Before, a sidecar the user trashed on purpose later could come back.
- A sidecar left hidden by a killed Delete for good is named when its photo changed since, and
  its log stays when the sidecar cannot be looked at. A lasting refusal to give it back is told
  once, not at every start.
- Delete for good makes a sidecar given back after a failed delete lasting before its log goes,
  and syncs the folder of its log's sidecar note once instead of once per photo.

## [0.89.0] - 2026-11-18

### Fixed

- A save whose look at the file failed on a share before the rename leaves no hidden copy of the
  image in its folder. When a rename may have been done and the new version is kept, the error
  names where.
- A second click on Remove thumbnails of deleted files while one runs says so. Before, nothing
  happened, and after a crash of the removal no later click did anything.
- The notice that a place is still opening goes when it opens, also with a warning under it.
- A `keys=` item without "=" in the settings is kept, and `--check-config` tells it. Before, it
  was dropped without a word at the next save.
- Showing the shown image again tries its full-resolution decode again when that failed.
- Add to Collection on a collection that another window renamed or moved to the trash says it
  is gone. Before, it made the collection again under its old name.
- A click on Save… in Save As is kept while the original's format is still looked up, and
  saves when it is known. Before, it was forgotten.
- A setting changed while a slider is dragged is saved also when Esc or a quit closes
  Preferences before the button is let go.
- `glimt *` in a folder with a file named like an option, such as `--kiosk`, opens that file
  instead of taking it as the option.
- Copy for Sharing remembers a left-out PNG keyword with a space at either end under its own
  name.
- A lock warning or a failed write stays under later notices for a few seconds, so that it can
  be read. Before, a notice that came a moment later hid it.
- The user's own keys are kept after a panic that was caught while they were being set.
- A file that cannot be looked at for a moment, such as on a share that drops, shows no size and
  no date in the list, the info panel and Find Duplicates until it can. Before, it showed as 0
  bytes from 1970 until the folder was read again.
- A collection entry under a folder that was replaced by a file, or through a loop of links, is
  left out as gone. Before, it stayed as a broken row until the collection was opened again.
- A copy saved whose folder could not be synced to disk afterwards gets its sidecar, and the
  notice says it may not be on the disk yet. Before, it was told as not saved, without its
  sidecar.
- On a share that loses its answers, a save keeps its temporary file when the rename may have
  been done, Save As tells where the replaced file's sidecar may be instead of taking it for none,
  and Delete without the trash no longer says that a sidecar it removed could not be deleted.
- Remove thumbnails of deleted files no longer keeps the busy pointer on for ever when a share
  stops answering, starts no second run while one runs, and skips a broken thumbnail.
- A collection that is a link to another file is not written when another program changed that
  file since Glimt read it.
- A `--remote` command whose line is cut off by its time limit before its line break is
  answered "not done" and never run, and so is a `select` longer than the window takes. Before,
  the window closed without an answer, which read as done, or ran the part that came.
- A `--remote` client that waited for its turn behind sixteen others has its time counted from
  when it connected, so the window never does its command after the client gave up.
- `glimt --wait --remote` says "no answer" when the window let go of a command it could not
  wait for. Before, it said that the window did not know `--wait`.
- The window takes a `select` or `info` of at most 64 MB of paths, and the `--remote` client
  reads an answer of at most 1 GB, so a program on the socket cannot fill the memory.
- Copy for Sharing leaves out bytes hidden after the tables of a JPEG's frame, scan header or
  tables, which it kept also when every tag was left out.
- A crafted JPEG of millions of tiny segments, or whose index names one large image thousands
  of times, no longer takes gigabytes of memory or minutes of work.
- Save This Frame and Export Frames read no more frames of an animation with a large canvas
  than the view does, instead of up to 1,000 whole canvases.
- The example HDF5 format reads a group linked into itself once, instead of following it until
  Python stops it.

## [0.88.0] - 2026-11-18

### Fixed

- `glimt --wait --remote prev` and the other old command words work with `--wait` too. Before,
  the window answered that it did not know the command.
- A collection or a plain list (such as a `.m3u`) shows only the files a folder would: images of
  the types shown, and no hidden names unless Show Hidden is on. Before, it showed every file it
  named, music, documents and dot files among them.
- Copy Path to Clipboard keeps a name that is not UTF-8, such as one in Latin-1, so that the
  path pasted into a terminal names the file.
- When the window grows or a page of a multi-page image is decoded again, the sharp image stays
  on screen until the new one is ready. Before, the file's blurry thumbnail stood in, stretched
  over the whole view.
- When the trash refuses a file that the list no longer shows, the notice says so, instead of
  saying that another folder is open.
- Copy for Sharing keeps a JPEG's second image only when it is truly an HDR gain map. Before,
  an image whose XMP named the gain map's namespace only in a comment or in another document's
  part was taken for one, and its pixels went into the copy also when the extra images were left
  out.
- Save As and Save This Frame refuse to save when a look at the chosen name fails, such as on a
  share that drops for a moment. Before, such a failure was taken for another file, so the image
  itself could be written over and its sidecar lost.
- A search with an `exif:` term that is not known yet, such as `-exif:canon` before the EXIF of
  the folder has been read, shows no files until it is. Before, it showed every file, also those
  it hides.
- Select Mark also selects the files that another window marked a moment before, once the marks
  have been read again. Before, it selected by the marks this window held.

## [0.87.0] - 2026-11-17

### Fixed

- A window's name is told to hold at most 64 bytes, not 64 letters, as Glimt counts it: a
  name of 33 letters such as æ was refused with a message that allowed it. Help's table of
  differences also names the `--remote` commands `name` and `identify`.
- A sidecar or a collection that another program writes while Glimt changes it keeps what that
  program wrote, and Glimt says that its own change could not be saved. Before, Glimt wrote the
  file it had read back over it, so a keyword added in another XMP editor, or an image a script
  added to a collection, was lost. A failed look at a Rename Many plan that was cut short now keeps
  the plan and says why, instead of taking it for one another window had put right.
- The `.deb` and the `.rpm` install the X11 and Wayland libraries that the window needs. Before,
  on a minimal system without a desktop, Glimt installed but could not open its window.

## [0.86.0] - 2026-11-17

### Added

- Copy for Sharing has a box of its own for the file name, under Date and time and Photographer
  and copyright. Ticked, the copies are named image-1.jpg, image-2.jpg and so on, numbered past
  every file and leftover sidecar in the folder, and Remove All ticks it too. Before, a copy
  always kept the original's name, such as PXL_20231004_142355.jpg, and the date and time in it,
  also when the user left the date out.

### Fixed

- On a network folder (SMB, NFS, a gvfs share, sshfs, rclone), or a tree with one mounted in a
  folder below it, such as a NAS at ~/Pictures/nas, the status bar no longer sums the sizes of
  the folder, its subfolders, the selection or the search's matches, and says "not counted on a
  network folder" instead. A local FUSE folder, such as a KDE Vault or a mergerfs pool, is
  still summed. Each sum looked at every file over the network, and a tree's read the whole
  tree again after each listing. For a few seconds after Play Video, Open With or a tool
  starts a program, the reading of the tree and the watch for its changes wait, so the program
  reads the start of its file first. Before, a video started while Include Subfolders still
  read a large tree on a share took long to start.
- An added format whose program is not installed (the shell's "exec: convert: not found"), or
  whose Python script lacks a module, is no longer called broken: Check Images lists its files
  as not checked, and their thumbnails come once the program is installed. Before, every .xcf
  or .psd was listed as broken, for Select Them to select.
- In a folder of an added format, the shown image no longer waits behind the thumbnails and the
  images read ahead. Each of their programs held 512 MB of the memory that decodes share for
  its whole run, up to 30 seconds; now only what it wrote, once it has written it.
- Sorting by date, the "exif:" search, the info panel, Copy for Sharing and a turned save count
  a file they read whole in the memory that decodes share. Before, a RAW or HEIC whose EXIF is
  not near its start was read whole outside it, up to 512 MB in each thread of the pass.
- With several folders shown together, a Copy, Move or Copy for Sharing into one of them shows
  the new files at once. With Include Subfolders on, one into a folder that is not shown no
  longer reads all the folders shown again. Before, the copies came only when the watch saw
  them, and every such copy read the whole trees again.
- Find Duplicates' Move to Trash keeps the checked files of a group, and says so, also when the
  group's unchecked file could not be looked at during the search, or is a link whose target
  was edited since. Before, such a file was taken as unchanged, and a copy that the edit had
  made the last of the original went to the trash.
- A `--remote` command that waits (for a folder being opened or read, or behind a Delete or
  Rename question) is never done once its client has stopped waiting: it is answered "not
  done" before then. Before, the client was told "no answer", and the command was done later,
  so a script that tried again moved two images, or its select replaced the user's selection.
- A `--remote select` that is not done, because its time ran out while it waited, the window
  closed or another `open` took its place, prints nothing, says why on standard error and exits
  with 3. Before, the window closing or another `open` made it print every path, as if none of
  the files were in the list, and exit 0.
- `--remote open`, `select` and `info` keep a carriage return at the end of a path, and the
  client refuses to send a path with one (exit 2), as an older window takes it off. Before,
  `open "/pics/Trip\r"` opened /pics/Trip.
- A build without the release tests' hooks answers `--remote where` as a command it does not
  know. Before, it answered with the selected files' paths.
- Check Images lists a file that could not be checked apart from the broken ones, without a
  mark in the list, and Select Them leaves it out: ffmpeg not installed, a share away for a
  moment, a program that ran out of time, or a picture larger than Glimt decodes. Before, they
  were all called broken, and a user who trusted that could delete good photos.
- The view, the thumbnails and Check Images count the file they read, and the picture from
  ffmpeg or an added format, in the memory that decodes share. Before, only the pixels counted,
  and a downloaded folder of small JPEGs that each end in 500 MB of zeros took gigabytes, up to
  12 GB with CPU use "full" on 16 cores, until the system ended Glimt.
- Save As over a file, and a turn saved, keep the file's sidecar as it was when the file cannot
  be replaced at the last step, as when another computer holds it open on a share or it is
  another user's file in a shared folder. Before, Save As had already removed the sidecar with
  its keywords and stars, and a turn left a sidecar that said the image was turned.
- Crop never takes a name whose sidecar is there without its image, as when the earlier crop was
  moved away without its sidecar. Before, the new crop took the name and removed that sidecar,
  the only copy of the earlier crop's keywords and stars. Save As refuses such a name, and Copy
  for Sharing passes over it.
- A crop or Save As of a photo with a very long name (near 255 bytes) is saved whole with its
  sidecar, or not at all, and a copy saved without a sidecar it could not write is told as
  saved. Before, the crop was told as failed while it was saved without its sidecar and marks,
  a new copy on each try, and a photo whose sidecar's name would be too long could not be
  cropped or saved as a copy.
- Save As and a turn saved on a share that loses its answer at the last step look whether the
  file was replaced: a copy that took the name is saved with its own sidecar. When the share
  cannot say for sure that it was, nothing is put back, and the error says where the replaced
  file's sidecar was set aside (also when the share lost its answer to that step, before the
  file was replaced), or that the turned image's sidecar already says what the new image does.
  Before, the sidecar could stay under a hidden name, told only as "Input/output error", or a
  saved copy was told as not saved, without its sidecar.
- Delete for good on a share that loses its answer while it sets a photo's sidecar aside under
  a hidden name, or gives it back after the photo could not go, names that hidden name, and the
  next start gives the sidecar back to the photo. When the photo was moved or changed since, or
  another sidecar took the name, the start leaves the hidden sidecar and names it once. Before,
  the photo stayed, its sidecar stayed hidden, the only message was "a.jpg.xmp: Host is down",
  and nothing ever put it back.
- Save As, Save This Frame and Copy for Sharing say why they do not use a name where only a
  sidecar is, left without its image: the notice names that sidecar and says to move or delete
  it, and a look that failed says so. Before, it said "entity already exists", or that the
  folder had files of those names, which the file list does not show.
- Copy for Sharing with File name ticked numbers its copies past every name in the folder, also
  past image-1000, from one reading of the folder. Before, the first copy of each later job in
  such a folder was left out as if its name were taken.
- A choice of Copy for Sharing saved by a later Glimt, with a group this one does not know, no
  longer leaves the extra images, the maker note and the other blocks out of every copy.

## [0.85.0] - 2026-11-16

### Fixed

- "Add the keywords to the selected" in the info panel keeps a keyword that holds a comma
  ("Smith, John", as Lightroom and digiKam write a person's name) whole. Before, every selected
  file got "Smith" and "John" instead, and the shown one got them beside its "Smith, John".
- With the grid in the image area (G), the status bar tells about the image shown now. Before,
  it told about the image shown before G, or about a file of another folder.
- Shift+Space and Shift+Backspace browse as Space and Backspace, as the help says, and no
  longer select a range that the next Delete acts on. Of the keys, only the arrows, Page
  Up/Down, Home and End select a range with Shift, and a menu item or the wheel never does. A
  click with Shift still selects a range.
- In Compare (E), Alt+Right and a click on the right half show the compared image in the first
  pane. Before, with two files selected, Alt+Right showed the next image in the list, which
  neither half showed, and a click on the right half did nothing.
- A slideshow without Repeat, started on an image that the search hides, shows every match once
  before it stops. Before, it stopped at once and showed none.
- Crop, Save As, Copy Image, Save This Frame and Export Frames copy only the file whose picture
  was shown. Before, a file that had taken its name since, through a sync tool or another
  window's Rename Many, was copied in its place, cropped with the other picture's part, and
  given its marks and stars.
- An image too large to decode at full resolution stays on screen after a zoom and a larger
  window or another page. Before, it was replaced by "Could not open …: image too large" until
  another image was shown.
- Pan view draws the selected files as the file list does, and a click there selects as in the
  list: Ctrl adds a file, Shift the images between in the order Pan view shows them, by day, and
  a plain click shows the file alone. A right-click there leaves the selection as it is. Before,
  a click kept the selection that Pan view did not show, and an action on the selection acted on
  it.
- A refresh does not select again a name that another file has taken since, as after another
  window's Rename Many or a swap by another program. Before, it selected the photo that now
  had the name, and Delete, Move or stars then acted on a file the user never picked.
- A folder that cannot be read (one the user may not open, or a share that failed for a
  moment) is told, and the list shown stays with its selection. Before, it was listed as
  empty without a word, and a refresh that failed emptied the list, so the files came back
  unselected.
- A folder among several shown together, a subfolder of a tree with Include Subfolders, or an
  entry of a collection that cannot be read (a locked folder, a damaged folder on a USB disk,
  an entry through a file) is left out and told once, and the rest is listed. The images of
  it that were shown already stay in the list, with their selection. Before, it failed the
  whole listing every time, so no image was shown, and a collection held every file operation
  back.
- A plain list (.m3u, .txt) keeps only the window's own changes, and only while it is shown.
  Before, two copies of every list shown stayed in memory until Glimt closed, 70 MB for a list
  of 500,000 photos.
- Move First, Last, Earlier and Later on an image that the search hides says that the search
  hides it. Before, it did nothing and said nothing.
- A path chosen from Open Recent that is gone leaves the recent file too. Before, it left only
  the menu of that window, and came back in other windows and after a restart.
- A collection that cannot be read leaves Go → Back and Forward as they were. Before, the
  place shown went onto Back and Forward was emptied, though nothing opened.
- With Save Orientation on, a turn whose save was refused at closing, because Rename Many or
  other work was still changing the file, is saved when that work ends, before the window
  closes. Before, the window closed without the turn, and the notice that it was not saved was
  hidden at once by the notice that Glimt closes when the file operations are done.
- The search in Preferences finds the choices that the sections offer from their lists: the
  rendering intents and profiles of colour management, the slideshow's fades, the themes, the
  languages and the histogram's RGB. Before, a search for "perceptual", "long", "Nord" or
  "Deutsch" said that no setting has these words.
- The projector's window title is in the language of the interface.
- About → Credits no longer names Noto Emoji, which Glimt does not ship.
- A search by marks or stars shows the new matches after a change of them, wherever its term
  stands (`sunset stars:3`, `-mark:1`, in a group), and whichever way the marks changed: a key,
  a Lightroom import or another window. Before, only a search that began with `mark:` or
  `stars:` followed, and only a key, so a photo given one star kept its row, and Select All
  took it in.
- A move in a collection, or a Sort, keeps every entry that the window does not list in its
  place, such as one on a disk that is not mounted. Before, such an entry went to the end of
  the collection, and stayed there after the disk came back.
- Move Earlier and Move Later under a search move an image one row as the rows show it, and an
  image the search hides keeps its place. Before, the image passed the hidden one, and a first
  press showed no change. A search that shows the images in another order than the
  collection's, such as a fuzzy search, now refuses a move or a drag with a notice, as it would
  land elsewhere than it shows.
- F5 and Auto Refresh read a plain list (.txt, .m3u) again: an image a script added shows, and
  one it took out goes, while what the window took out or moved stays. Before, the list was
  never read again after it opened, and Delete could act on a file it no longer named.

## [0.84.0] - 2026-11-13

### Fixed

- A cropped copy saved with Save As keeps no EXIF thumbnail of the whole frame, also when the
  file's first directory lies after the thumbnail, as a turn saved by Glimt leaves it. Before,
  such a copy kept the camera's thumbnail of what was cut away.
- An Undo of a rename back to a name with a character that a camera card refuses stays to be
  done again when it could not start: the card refused the name, other work on the files was
  still running, or the look at the card did not answer. Before, the Undo was lost, and the
  next Ctrl+Z said that there was nothing to undo.
- With the home folder on NFS, a Rename Many cut short by a crash is offered to be put right at
  the next start, and the marks and stars follow the files of a Move that was killed. Before,
  every plan and log was opened to be read only and so could not be locked on NFS, and each
  looked held by another window, without a word.
- A setting whose value has a line break, such as the name of a downloaded theme file or of an
  ICC profile picked as the screen or input profile, is saved as its default. Before, its
  second line was read as another setting, so a file named so could turn off Delete to trash
  and the question before a delete.
- An edit of the alt text in the info panel leaves the extended description as the sidecar has
  it, and the other way round, also when only the image holds them. Before, the panel wrote
  back both as it had read them, so a description that another window or digiKam saved
  meanwhile was cleared.
- The first sidecar of a photo whose comment is in several languages keeps them all, also when
  it is made by adding a keyword or a tag. Before, it kept only the language shown, so darktable,
  digiKam and Lightroom, which read the sidecar first, lost the others.
- Keywords, the comment, the alt text, the stars and the orientation are found in an XMP
  packet by their namespace, whatever prefix it binds them to (`ns1:subject`). Before, such a
  sidecar showed no keywords, and an edit wrote a second keyword list beside its own, which
  exiv2, darktable and digiKam refuse. A sidecar that Glimt 0.83 wrote such a second list in
  shows the keywords of both, and an edit keeps them all in one list.
- A Move to another disk leaves the file where it was, and says so, when a new version of it
  was saved at its name while it was copied (by a sync client or an editor). Before, the name
  was removed after the copy, and the new version with it.
- A Move, its Undo and a Delete without the trash on a share that did the step but lost its
  answer count the file as moved or deleted, so its sidecars and marks go with it. Before, they
  stayed at the old name, where the next file of that name took them.
- A sidecar or collection written again on a share that failed to answer for a moment is not
  written as a new file. Before, it could lose its permissions (a private sidecar became
  readable by all), its tags from the file manager and its ACL.
- Undo of a delete to the trash looks up the trash folders once for each folder, not once for
  each file and sidecar, and a delete to the trash without gio puts the trash's records of a
  batch of files with one sync, not one for each file, on ext3, ext4, XFS, Btrfs, F2FS and
  bcachefs. Any other file system still has each record synced, as a sync of the whole does not
  reach the disk there or does not empty the disk's cache: FAT, ext2, NTFS, a disk through
  FUSE (ntfs-3g, exfat-fuse), an encrypted home folder (eCryptfs), a share and a file system not
  known. Before, undoing a delete of 500,000 files took more than ten million system calls, and
  a delete of 10,000 photos on an ext4 disk without gio took 10,000 syncs. A record in a trash on a stick is read
  only up to 64 KB, so a large one planted there no longer fills memory at the Undo.
- Glimt killed during a Delete or a Move to Trash (a logout that does not wait, a third close)
  no longer leaves the stars and marks of the files already gone at their names: the next start
  forgets them, and takes those files out of the collection that was shown. Only a name surely
  gone from a folder that is there counts: a file at the name keeps its marks, and so does one
  on a stick or share not back yet, whose log waits for a later start. A Move to Trash sends
  each photo's sidecar with it, so a kill no longer leaves the sidecar of a photo that went at
  its name, and the next start takes back from the trash the sidecar of a photo the kill came
  before. Before, the next photo of that name showed the stars and keywords of the one deleted.
- Glimt killed, or the computer cut off by a power cut, during a Delete without the trash,
  just after it put a photo's sidecar aside under a hidden name, no longer leaves the sidecar
  hidden: the next start puts it back beside the photo, or deletes it when the photo went. A
  different photo copied to that name meanwhile does not get it. Before, the photo stayed
  without its keywords, comment, alt text and stars, which only a look at the folder's hidden
  files could find.
- A Rename Many that swaps names undoes the swap when the state disk is full at its middle step.
  Before, a kill just after such a swap made the next start take it for one not begun, and
  Finish swapped the photos back and put the marks on the other photo.
- A marks file that cannot be read, as on a share that fails for a moment, is told, and read
  again at the next refresh, also when it comes back unchanged. Meanwhile the window keeps the
  marks it showed, but puts back its own changes that the file has not shown to hold, each on
  the file it was about, also after a delete or a move. Before, it was taken
  for a file without marks, so the window showed none until another window wrote the file, and
  a Lightroom import that keeps Glimt's stars rated over the stars that the file held.

## [0.83.0] - 2026-11-13

### Added

- Copy for Sharing says in its dialog how many of the selected images have the same name as
  another one from another folder, as with View → Include Subfolders, and can give a copy whose
  name is taken a new name, "NAME-2.EXT". The box is ticked when there are such images. Before,
  the second image of a name was left out, and the message said only that the folder had files
  of those names.

### Fixed

- When the log of a Move or the plan of a Rename Many could not be removed after it was done,
  its list of files is kept too. Before, the list went, and the next start took the log by its
  names alone, which could give a later photo of that name the stars and keywords of another.
- Without a runtime folder ($XDG_RUNTIME_DIR unset, or not the user's own), the window says
  once that a change another Glimt window makes to a sidecar at the same moment may be lost,
  as it does when a lock cannot be had. Before, sidecars were then edited without the locks
  between windows, and nothing was said.
- Find Duplicates' Move to Trash leaves out the checked files of a group whose unchecked file
  was changed after the search, and says so, as they may now be the last copies of the
  original. Before, only the checked files were looked at, so an edit of the file kept could
  send its last copy to the trash.
- Ctrl+Z pressed while a Move or a rename waits for its folder, as on a share that is slow to
  answer, says that Glimt is still working on the files. Before, it undid the operation before
  it, and the Move then left its own Undo.
- Copy for Sharing keeps the markers that a few JPEG files need to be shown (DNL, and DHP and
  EXP of hierarchical JPEG). Since 0.82 they were left out of every copy, so a copy of such a
  file could not be opened.
- With View → Include Subfolders on a slow share, such as SMB over wireless, the next image is
  shown while the folders below are still read. Before, only the first image showed until the
  whole tree was read, as each part of it that came put the next image's decode back in line.
  The images read ahead are decoded once, not again for each part that comes.
- While Include Subfolders reads the folders below on a slow share, the thumbnails of the file
  list, the icon grid, the grid in the image area (G) and the film strip are made once. Before,
  each part of the tree that came put them back in line, so they were asked for again and
  again until the whole tree was read.
- While Include Subfolders reads the folders below, the file list no longer reads the size and
  date of the rows on screen again for each part of the tree that comes, which on a slow share
  kept it busy until the whole tree was read.
- On a memory card (FAT, exFAT), an SMB share mounted with noserverino or an sshfs folder, a
  sidecar is locked by its folder's real path, so two windows that write it at once wait for
  each other, also when one reaches its folder through a link. Since 0.82 the lock went by the
  folder's inode number, which those file systems make up and can change, so the two could
  take different locks and one change could be lost. A 0.81 window still open after an upgrade
  to 0.82 or later takes other locks for sidecars on other disks than the new windows do, and a
  0.82 window still open after an upgrade to 0.83 takes other locks for sidecars on these file
  systems; close it after upgrading.

## [0.82.0] - 2026-11-12

### Fixed

- After Rename Many renamed the shown image, another image could be shown and selected in its
  place when the folder was read again while the rename ran, as on an sftp:// folder. Keys
  pressed then, such as stars or Move, acted on that image. The renamed image now stays shown
  under its new name. This was there in 0.81.1 too.
- Rename Many and the trash without gio take a rename that a network or cloud mount answered
  with "no such file" as one that may have been done, as NFS and SMB answer so to a rename sent
  again after its answer was lost. Before, Rename Many could leave a file under a hidden name,
  and the trash could drop a file's .trashinfo.
- A Move of two RAW files of one name stem, and its Undo, move each file's own sidecar right
  after the file. Before, it waited until the job's end, so a kill in between left the photo
  and its sidecar apart, and a photo that then went back lost Lightroom's sidecar of the stem.
- A sidecar whose move a share may have done without saying so ends beside its photo under one
  name, also in the trash's Undo. Before, it could stay under both names while the message said
  the photo was with its sidecar.
- Leave the names as they are, after a repair of Rename Many that stopped half way, keeps the
  marks of a photo that is back at its old name when its new name cannot be looked at.
- Find Duplicates' Move to Trash leaves out a file that changed after the search, and says so.
  Before, a file edited after a search by checksum went to the trash as a copy.
- Delete for good, asked after the trash refused files on a network or cloud mount, deletes
  only the files as they were first picked, not another file put at a name since.
- A folder picked on FAT, exFAT or FUSE is told by its time too before it is deleted, moved or
  renamed, as its inode may be given to another folder. Where the file system does not know
  the time (some FUSE and MTP mounts), the folder is told by its inode as before.
- A name that another file has taken since the folder was read loses the old photo's `exif:`
  entry, Pan view date and thumbnail.
- Files picked before a question keep their paths once, not three or four times, and a list
  with subfolders reads the mount table once, not once for each folder.
- A shared file (settings, marks, keyword tree, recent list, collections, sidecars) whose lock
  cannot be had, as on NFS without lockd, is still edited, and the window says once for each
  folder of locks that a change another window makes at the same moment may be lost. The
  warning is shown under the other notices of the frame it comes in, so a "Saved" that comes
  in the same frame does not hide it. It is not a failed write, so a command sent with `--wait`
  is still done and a close goes on. Before, it said nothing.
- Marks and stars set where there is no marks file, as neither `$HOME` nor `$XDG_STATE_HOME` is
  set, are told as not saved. Before, they were dropped without a word.
- Stars above 5 in the marks file, which a later Glimt may write, are kept when this one
  writes the file, and shown as 5. Before, they were written back as 5.
- Two windows saving photos of one Rename Many plan cut short at the same moment both keep
  their change to the plan's list of files. Before, one could be lost, and that photo's repair
  was refused.
- A window renamed with `--remote name` keeps its remote control when another window of that
  name starts at the same moment. Before, the starting window could remove the renamed
  window's new socket and take the name.
- Two windows that reach one folder by two paths, through a link or a bind mount, wait for each
  other's sidecar writes there. Before, both could read the old sidecar, and the last write
  dropped the other's keywords or stars.
- Copy for Sharing lists a JPEG's markers that a decoder does not need, such as JPG0, as tags
  that Remove All leaves out, instead of copying them whatever they hold. An Adobe segment
  keeps only its 12 bytes, so text after them is no longer carried.
- After Glimt was killed during a Move, the next start lets the marks, stars and sidecar of a
  file that went follow it only when its new name still holds that file. Before, a photo that
  another program put there since, or a later photo of that name when the Move's log outlived
  it, got them. Each log now has a list of the files it moves in `moves/files`, beside it,
  which older versions leave alone; a log without one is read as before. A file is told by its
  size and its time to the 2 seconds that any disk keeps, so the marks still follow a file
  moved to an exFAT, FAT or NTFS disk or an SMB share.
- A `--remote` command line that is not UTF-8 is answered "not done: not UTF-8". Before, the
  window closed the connection without an answer, which the client read as done.
- The folder of the remote control sockets is made private through the folder itself, opened
  without following a link. Before, where `$XDG_RUNTIME_DIR` is a shared folder such as /tmp,
  another user could swap it for a link in the moment before it was checked.
- Open Several Folders opens a folder whose name holds a line break as itself. Before, zenity's
  answer was split at every line break, and other folders were opened. An answer that is not a
  list of full paths opens nothing, and says so.
- A window size or position in the window state that is infinite, not a number or larger than
  32,767 is not used.
- A collection entry written through a link to a folder whose name holds a line break is kept.
  Before, it was taken out of the collection with a notice when another entry changed.
- Check Images and the view read an animation with a large canvas no further than 2 GB of
  canvases. Before, a small crafted GIF of many tiny frames on a huge canvas took minutes.
- Without gio, a file moved to the trash on another disk goes into the trash folder at that
  disk's top that Glimt checked, and Undo reads that same folder, opened once without following
  a link. Before, another user who can write at the disk's top, or who owns its `.Trash`, could
  swap the folder for a link in the moment after the check, and get the file, or have Undo
  bring back a file of theirs.
- In the Flatpak, a file that the trash portal refused, in a folder that the sandbox shows by a
  mount of that folder alone (such as /srv), is no longer put in a `.Trash-UID` there, where the
  host's file managers never look. The window asks whether to delete it for good instead. A
  disk or btrfs subvolume that the host mounts itself still gets its own trash.
- The HDF5 added format reads only what the file holds. Before, a downloaded file could show
  another file of the user's through external storage, a link to another file or a virtual
  dataset, and it was saved as a thumbnail.
- `glimt --wait --remote` commands that wait for their work no longer keep other clients out:
  sixteen of them made even a plain query say "no answer". A window waits for up to 64 at once,
  and one more is told at once that it was not done.
- `--wait --remote-all`, and `--wait` to a name that several windows share, send the command to
  every window before waiting for any, so each starts its work at once instead of after the
  work of the one before. Every window's answer is read at once, so a long `info` or
  `selection` from one window is not cut short while another window's answer is read.
- An answer of `--remote current`, `selection` or `select` that ends inside a path, as when the
  window closed meanwhile, is printed as far as it came and told as not done (exit 3). Before,
  it was taken as the whole answer.
- A window that crashes while `--wait` waits for its work is told as closed, not as a Glimt
  that does not know `--wait`.
- A window that starts under heavy load no longer takes the socket left by a Glimt gone for a
  running one, which gave it its name with its process ID, or no remote control at all.
- The keywords, comment, alt text, stars and orientation are read and written only as the
  photo's own XMP properties. Before, those of another document inside a property, such as a
  placed image in Photoshop's xmpMM:Pantry, were read as the photo's, and an edit, a turn or a
  copy took them out or changed them.
- XMP with CDATA sections, comments or processing instructions is read as XML reads it. The
  info panel shows a CDATA section's text without its markup, a rating or keyword is never
  written into a Description that is commented out nor with a prefix that only a comment
  declares (which darktable and digiKam refused), and a keyword or comment with an XML
  comment inside it is replaced, not written a second time beside it.
- A motion photo whose XMP ExifTool has rewritten, as when it geotags a photo, counts as whole
  only when its video is all there, while the file changed in the last minute, as one fresh
  from the phone does. The lengths in its directory are read by their namespaces, also as
  ExifTool 12.87 and later write them (GContainer, GItem) or without a prefix, with the padding
  after the main image. The depth images of a portrait photo in Dynamic Depth count too, also
  when its directory is in the extended XMP, where Android writes it; a photo whose extended XMP
  lacks a part, or is longer than the 16 MiB no camera comes near, is read by its main XMP alone.
  A photo with both directories is measured by the longer one, as both list the same images.
  Before, such a photo still being copied in could be turned and lose its video or depth
  images.
- A Move that cannot move a sidecar, such as someone else's in a shared folder, and copies it
  instead says that the sidecar is still at the old name, where a later file of that name would
  take it. Before, it said nothing.
- A few images on a share that stopped answering no longer stop every other image and
  thumbnail from being decoded. A decode or thumbnail worker, or the info panel's reader, that
  waits more than ten seconds is given up, and another takes its place. The info panel, the
  EXIF window and the full screen info keep what they read of the image before for half a
  second at most while the next image is read, and the panel shows them disabled meanwhile:
  its fields cannot be edited and its GPS link cannot be clicked. Before, a read that never
  answered left the EXIF of the image before it, GPS link included, under every later name. The
  panel no longer blinks at each image either, as its keyword fields and keyword tree stay
  while the next image is read.
- In Import Lightroom Catalog, a folder typed on a share that stopped answering no longer keeps
  every later field from showing its check mark.
- `--remote`: a client has ten seconds for its whole command, not for each read, and each record
  of `info` is waited for as long as the first at most. Before, clients that sent a byte now and
  then, or a file on a share that stopped answering, could hold all sixteen of the window's
  client threads, and every other `--remote` got no answer.
- A Move, Copy or Copy for Sharing to a folder on a share that stopped answering is given up
  after a minute, with a notice, and its files are free again. Before, they stayed held until
  Glimt ended, and a delete or rename of them was refused.
- A delete holds at most four of the 64 sidecar locks at a time, so a trash call that hangs on a
  share holds up few sidecar writes in other windows. Before, it held about 51 of them.

## [0.81.1] - 2026-11-11

0.81.0 was tagged but never published, because its release workflow stopped on the test that
the first line below fixes.

### Fixed

- The renames cut short that a new window looks for at the start are added to those already
  asked about, instead of taking their place. Only the tests could meet the race this closes,
  on a slow build machine; it stopped the build of 0.81.0, and the tests no longer find each
  other's plans in the test home they share.
- The release workflow tries the system packages of the AppImage's smoke test again after a
  pause, so a short failure of the package mirror's name no longer stops a release.

## [0.81.0] - 2026-11-11

### Added

- `glimt --wait --remote COMMAND` (and `--wait --remote-all`) waits until the work the command
  started has ended, with the settings or other files it changed written, and exits with 3 and
  the reason when a write failed meanwhile. Without `--wait`, a command is done when the window
  takes it, as before, and a write that fails afterwards shows only in the window.

### Fixed

- `glimt --remote name` to a window that is minimized or on another workspace is answered at
  once. Before, it waited until its time ran out and said "no answer", although the window took
  the name. Such a window also reads a folder opened with `--remote open`, and takes a file
  job's report, while it is not shown, so its busy pointer goes and a `--wait` is answered.
- A window whose remote control socket, left by a Glimt gone, cannot be removed prints why, at
  start and at a rename, and shares the name under its process ID. Before, it said that a Glimt
  of that name was running when none was.
- The PDF that the print portal prints is made readable by its user alone. Before, other users
  of the computer could read it in the moment before its name was removed.
- A print whose page image could not be made fails and says so. Before, that page printed
  blank without a word.
- Open Themes Folder and Open the Tools Folder say so when the folder cannot be made. Before,
  nothing happened.
- `--wait` waits for Save As's look-up of the image's format, which Save… waits for too.
- About decodes Glimt's logo in the background, as every image is decoded.
- A Move or Copy onto a disk with room for a photo but not for its sidecar puts the photo back,
  with what had followed, and says so. Before, the photo was left at the target without its
  keywords and the sidecar at the source, where a later file of that name would pick it up. The
  Undo of a Move does the same, also for two RAW files of one name stem moved together. A photo
  that cannot go back either keeps every sidecar that reached it, and the message says where
  the photo and the sidecar left apart are. An Undo whose photo went back to its sidecars stays
  to be tried again also when a share did not answer the look at the photo.
- Move to Trash takes a photo back out of the trash when its sidecar could not go there, and
  says so, and Undo from the trash leaves a photo in the trash when its sidecar cannot come
  back. Before, the photo went one way and its keywords the other. A sidecar whose way back
  may have gone through, on a share that lost its answer, keeps its photo out of the trash
  with it.
- A sidecar that a Move killed halfway left at its photo's old name follows the photo at the
  next start, as its stars already did.
- Delete for good keeps a photo whose sidecar cannot be deleted, with it, and says so. Before,
  the photo went and the sidecar stayed at its name, where a later file of that name would
  show its keywords.
- "Put the old names back" after a Rename Many cut short, chosen later, renames nothing while
  another file has taken one of its photos' names since, and says so. Before, that file was
  renamed. A sidecar that was written meanwhile, by a keyword saved, goes back with its photo.
- A Rename Many cut short on a share, a FUSE mount or a card is put right after the reboot,
  which gives such a disk another number, and after Glimt itself turned a photo or saved a copy
  over it meanwhile. When the repair is still refused, because another program changed a
  photo, the question offers to save or copy the list of the files not under the names they
  were to get, hidden names included, and then to leave the names as they are. Before, the
  question came back at every start with no way out.
- A keyword, stars or a rename that waits while another window's Rename Many swaps its photo's
  name is refused, and no longer goes on the other photo.
- Marks and stars of a move read from a record (a Rename Many cut short, or a Move's log found
  at the start) never follow a file to a name where nothing is, where a later file of that name
  would get them. Leaving the names of a Rename Many cut short, after a repair that stopped half
  way, gives the marks and collection entries only to the files at their new names. A name that
  a share does not answer for keeps the move, and says so, so that a swap never gives one
  photo's marks to the other. A Leave whose plan another window has open, or that cannot be
  opened, says so and is asked about again.
- Stars on many files of a network share no longer make Glimt look at each file first, which
  held the settings and a close for minutes on a large folder.
- A folder in Open Recent that a share did not answer for at once is no longer forgotten as
  gone, and a sidecar that could not be looked at is not written to, as it may be a link.
- A Stop, or a second Ctrl+Q, during Export Frames or Rename Many is told as a stop, so the
  window closes. Before, it was told as a failed write, and the window stayed open.
- A backup fails, and names what it could not look at, rather than leave out a file or folder
  on a share that did not answer for a moment. A tool's own program that could not be looked
  at is run and its failure told, rather than another program of the same name.
- Rename and Rename Many rename nothing when their plan cannot be saved (a full disk), and say
  so (#90). Before, Rename Many went on without it, and as the marks file in the same folder
  could not be saved either, most photos of names that swap showed another photo's stars.
- Stars and marks that follow files moved or renamed are kept when the marks file cannot be
  written, and saved with the next write. Before, the window took back the file as it was, so
  the files showed the stars of the names they took.
- A window no longer puts what was meant for one photo on another when another window's Rename
  Many, or any other program, swapped or shifted names in its folder. When the folder is read
  again, a name that another file has taken is shown, read into the info panel and given its
  thumbnail anew. A keyword, a comment, alt text, stars, marks, a rename, a delete or a tool on
  a file whose name another file has taken since is refused and told, and the folder is read
  again. A turn is saved only into the picture that was decoded and shown. FAT, exFAT and other
  file systems that do not keep a file's number are not told apart this way.
- Delete for good keeps a photo's sidecar, with its keywords and stars, when the photo could not
  be looked at after the delete, as on a share that dropped for a moment. Before, the sidecar
  was deleted while the photo might still be there. A name counts as gone only when the system
  says that it is not there, also for a move, a rename and the trash.
- A move, rename or copy on rclone, s3fs or MTP never renames over a name that it could not
  look at, nor over a link that points nowhere. Before, a failed look let the rename go over
  the file there.
- A link or pipe put in Glimt's runtime folder no longer empties the file it points to, nor
  holds the remote control or a sidecar write for good. The lock files there are opened as the
  collections' are: never through a link, never emptied, and only a regular file.
- A photo turned, or changed by a tool, after a move of many thousands of files no longer holds
  the window while Glimt looks up the real path of every moved file. `--remote selection` with
  500,000 files selected answers in some 10 ms rather than 50 ms.
- Print to File and Copy for Sharing that could not write their files keep a closing window
  open with the failure shown, as other failed writes do. Before, the window closed over it,
  and the PDF or the copies looked made. So does Save as Theme, which a close did not wait
  for at all.
- A file that breaks the work on it (a damaged sidecar or picture that makes a reader fail)
  costs only that file in a delete, a move, a copy, keywords and stars written to sidecars, and
  a print's captions. The files after it are still done, the Undo and the marks follow those
  that were, and the failure is shown. Before, the work stopped there without a word: no Undo,
  the marks of the files moved stayed under their old names, and a close went ahead.
- A Lightroom import says that the sidecars are still being written, instead of naming their
  keywords and stars imported before they were.
- A Rename Many plan, a Move's log or the window's state file that Glimt could not remove is
  told. Before, a plan left behind was offered again at the next start, where putting its old
  names back would have undone the finished rename. A backup that holds a copy of a running
  Rename Many's plan is told as not whole.
- A delete for good or a move to the trash confirmed in its dialog, also the question to delete
  for good what a share's trash refused, leaves a file alone, and says so, when another photo
  took its name while the dialog was open (another window, a sync program). Before, the other
  photo was deleted in its place. Rename and Rename Many do the same for the files they asked
  about, and so do a folder trashed or renamed from the folder tree.
- Save As, Save This Frame and Print to File replace only the file the file chooser let them
  replace. A file put at the name while the copy or the PDF was made, or at a name that was free
  when it was picked, is left as it is, and the save says why. Save As and Copy for Sharing no
  longer copy another photo that took the name of the one picked while their dialog was open.
- Rename Collection leaves alone a file that another program put at the collection's name while
  its dialog was open, and says so. Before, that file was renamed.
- A RAW photo moved back to its sidecar, because Adobe's sidecar of its name stem could not
  follow, goes back only while it is still the photo that was moved. Before, a file another
  program put at the new name meanwhile was moved instead.
- Remote control is not started in a runtime folder that cannot be made private to the user,
  and the reason is printed. Before, it listened there.
- A move to another disk whose source could not be removed, and whose copy then could not be
  taken back, says that the file may be under both names. Before, it said only that the source
  could not be removed.

## [0.80.1] - 2026-11-11

### Fixed

- A move or rename on an NFS, SMB or sshfs share, or a move from one to another disk, no longer
  removes the only copy of the photo when the share removed the old name but its answer was
  lost. Neither name is removed then, and the error says that the file may be under both names
  or only the new one, and to check both before removing either. Rename Many's repair and a
  move into the trash by hand no longer remove a name, or a file's `.trashinfo`, on what the
  share's cache still shows either. A Rename Many whose step on a share may have been done
  keeps its plan, and the next start puts the names right.
- A turn of a photo that changed while the turn was saved is not saved, and the window says
  that the file was changed meanwhile. Before, a JPEG still being copied into the folder was
  turned from the part copied so far and written back cut off, and a slow PNG or WebP turn could
  be saved over another photo that another window had given the name.
- Move To and Copy To leave a picked file where it is, and say so, when another photo took its
  name while the folder chooser was open (a Rename Many, another window, a sync program).
  Before, the other photo was moved or copied in its place.
- A PNG turned, cropped or saved as a copy keeps its XMP and EXIF in every form other programs
  write them: ImageMagick's raw profiles, XMP compressed, and either after the pixels, where
  ExifTool adds them. Before, such a chunk was dropped without being read, so the keywords or the
  camera and date were lost from a turned file. A chunk of either is now dropped only when the new
  file holds that kind anew, and an HDR PNG keeps its colour chunks (cICP, mDCV, cLLI).
- A write that fails while Glimt waits to close, such as keywords typed for a photo on a
  read-only folder and then Ctrl+Q, or a crop, Save As, Export Frames, Undo or folder rename on
  a full disk, keeps the window open with the failure shown, and prints it in the terminal.
  Close again to close. Before, the window closed as the failure came, and the keywords were
  lost without a word. Failed moves, copies and deletes are printed in the terminal too. A
  close at logout (SIGTERM or SIGHUP) prints the failure and still closes, so the session does
  not wait for it and Glimt still saves its state.
- A failed write stays on screen when another notice comes at the same moment. Before, a
  Lightroom import's "imported" could hide "Could not save the keyword tree".
- A window closed twice while files are written still waits, when it closes, for the last
  folder and window size and for the marks to be saved. Only a third close ends at once.
- Glimt killed during a Move (a logout that does not wait, Ctrl+C in the terminal, a third
  close) no longer loses the marks, stars and collection entries of the files already moved. A
  Move keeps a log of its files while it runs, and the next start makes them follow. Before, they
  followed only when the whole Move ended. When the log cannot be written, as on a full home
  disk, the Move goes on as before and says so.
- A turn is not saved to a JPEG, PNG or WebP whose end is not there yet, as one still being
  copied in that paused for a moment, and the window says that the file looks incomplete. A
  phone's motion photo or a camera's JPEG with a second image (MPF) counts as whole only when
  its video or second image is all there, while the file changed in the last minute. An older
  file whose own lengths of these are wrong, as an editor may leave them, is turned as before.

## [0.80.0] - 2026-11-10

### Added

- Preferences → Memory and CPU sets the most memory an added format's program may take, 4096 MB
  by default (the setting `added_format_memory_mb`), for Java with a large heap. A program that
  runs out of it is told so, with the limit, and finds it in `GLIMT_FORMAT_MEMORY_MB`; the
  Bio-Formats example keeps Java's heap under it.

### Changed

- Copy Image to Clipboard moves from the Select menu to Edit, beside Crop and Orientation. It
  copies the shown image, while Copy Path and Copy Files in the Select menu copy the selection.
- The Help Manual's differences from Geeqie name each key that Geeqie 3.2 changed, such as
  Ctrl+C, Ctrl+M, Ctrl+R and Ctrl+T, and what "/" does. Glimt keeps its keys.
- Before 1.0, a few names that misled their reader are renamed: the settings `low_memory`,
  `fade` and `icons` are now `one_malloc_arena`, `slideshow_fade` and `icon_grid`, and the
  actions `CopyFiles`, `ExifRotate`, `Escape`, `Up` and `Home` are now `CopyFilesToClipboard`,
  `AutoRotate`, `LeaveFullScreen`, `ParentFolder` and `HomeFolder`. The old names keep working
  for good, in the settings file, in `keys=` and with `--remote run`, and Glimt writes the new
  ones. The option `--fade` keeps its name.

### Fixed

- `--remote-all` exits with 3, not 1, when one window does not answer within 10 seconds while
  another answered, so a script that retries on 1 no longer does the command twice in the
  windows that did it. It exits with 1 only when no window took the command or none answered.
  The man page names every case of exit 2.
- A window that listens for `--remote` with remote control off, as a named window does, becomes
  the Glimt used last when it gets the focus, so plain `--remote` goes to it.
- `glimt --remote open smb://nas/photos` mounts the share, as `glimt smb://nas/photos` does,
  and the commands sent after it wait for the mount. Before, it opened `smb:/nas/photos` in the
  working folder, which does not exist.
- A tool's `%f` or `%u` inside a word, as in `--input=%f`, is filled in with each file, as an
  added format's is. Before, the tool ran once with the text as it was, and no file.
- A tool's or added format's `%f` inside a "quoted" word, such as `sh -c "exiftool %f"`, stays
  as it is, as the desktop entry specification says. Before, the file's name was put into the
  shell script's text, and a downloaded file named `x$(command).jpg` ran the command. An added
  format whose `%f` is only inside quotes, such as `sh -c "convert %f ppm:-"`, is therefore no
  longer loaded, and Glimt says so at start and in `glimt --check-config`. Rewrite it with `%f`
  as a word of its own, read by the script as `"$1"`: `sh -c "convert \"$1\" ppm:-" sh %f`.
- Printing on both sides with orientation Automatic turns every page as the first one, so the
  back of a landscape page is no longer upside down.
- A CMYK JPEG or TIFF with its CMYK profile in the file, as print and stock photos often are,
  shows in its colours. Before, the view, the thumbnails (also in the shared cache that file
  managers read), prints, Copy Image and Export Frames showed it nearly black.
- Export Frames writes a 16-bit page with a colour profile in 16 bits, as one without a profile.
  Before, it came out in 8 bits.
- A file with `;` in its path has its thumbnail in the shared cache under the name GNOME and KDE
  give it. Before, each program made a thumbnail of its own.
- Remember Last Folder keeps only a place that opened. Closing the window while several folders
  were shown together kept `/`, and the next start listed the whole disk; closing it before a
  slow folder had opened lost the folder remembered.
- A path that is not there, among several opened, is left out. Before, it stood for its parent
  folder, whose images were shown with the others.
- After Rename Many, the new names and the removal of its plan are on disk before the marks and
  collections follow them, also when no plan could be kept. A power cut right after could
  otherwise put the marks on the wrong photos at the next start.
- When Rename Many was cut short with its plan on another disk than the photos, putting it right
  at the next start could leave a photo under a hidden `.glimt-rename-*` name with no plan left
  to find it. A repair that cannot finish now puts back the steps it did.
- When Rename Many swapped names on a card or stick that was pulled out before its first renames
  reached it, the next start took the swap as finished. Finishing it moved the marks, stars and
  collection entries of each photo to the other, and putting back the old names swapped the
  photos themselves. Such a swap is now known as not begun. A swap whose first renames the disk
  says it could not keep is undone at once, with the error told.
- When Rename Many failed and could not give every file its old name back, a keyword, comment,
  alt text or star set meanwhile is no longer written to the old name, which may hold another
  photo by then. It is left out, and the user is told with the rename's error.
- A collection that came with a download, with a pipe or a link planted as its hidden lock file
  `.NAME.gqv.lock`, no longer hangs the window at Rename Collection or stops every later
  collection edit, and a link there no longer makes an empty file where it points. Rename
  Collection now renames in the background, so another window's edit on a share that stopped
  answering no longer holds the window either.
- `--remote select` and `info` with more than 100,000 files are refused by the window too, with
  "not done", not only by Glimt's own client. Another program on the socket could freeze the
  window with millions of paths.
- The programs of added formats get a memory limit of 4 GB. Before, a small downloaded file
  whose header claimed a huge picture could make an example script take gigabytes.
- A setting of a few values with a value it does not take, such as `layout=3x3` or
  `print_paper=letter`, is put back to its default, and `glimt --check-config` tells the line.
  Before, the check said the file was fine, and the window fell back to another value without a
  word. The language setting takes a language's own code too, so `language=nb`, `nn` or `pt`
  gives that language, as `LANG=nb_NO` does, and no longer English. A language Glimt does not
  have still shows English, and a layout it does not know in `slideshow_one_image_at_a_time`
  is kept, so that a value of a later Glimt is not lost; the check tells both.
- Every action can be given a key of its own in Preferences → Keyboard and in `keys=`, also one
  without a default key, such as Toolbar or Open With. Before, such a key was kept and never
  used, without a word. `glimt --check-config` tells an own key that names no action or a key
  it cannot read.
- A change of the settings whose save failed, as on a full disk, is written by the next save
  that works. Before, that save put the file's old value back, and the change was lost at the
  next start.
- Taking out one of two keywords that differ only in letter case, such as "rose" beside
  "Rose", keeps the other. Before, both went from the sidecar.
- Turning a PNG keeps its XMP (keywords, title, description) and its EXIF when they come after
  the pixels, where ExifTool adds XMP. Before, the turned PNG that replaced the file had lost
  them. A copy (Save As, Crop) keeps them too.
- An empty `<dc:subject/>` or `<dc:description/>` in a sidecar is read as empty. Before, the
  keywords and comment were read from the lists after it, such as the keyword tree, and a
  keyword edit wrote them into the sidecar.
- Copy for Sharing leaves out the EXIF of a crafted PNG or WebP whose tags all name one large
  value, and copies a tag named twice once. Before, such a file could make Glimt fill the
  computer's memory.
- Find Duplicates shows the busy pointer while it compares, until its groups are listed, as
  other work in the background does.
- The window no longer waits for the disk where a home folder or a share that stopped answering
  could hold it. The theme menu and Preferences read the theme files in the background, and a
  colour profile chosen is read there. Save As no longer reads a WebP file in every frame of its
  dialog. New Collection, Set Window Name, Rename Many, Print to a file, opening a file, Import
  Lightroom Catalog and Edit → Tools look up what they need in the background too, and so do
  the file dialog for a colour profile and a tool's check of the file types it takes. Open
  Recent, the Sort Manager's folders, the keyword tree and the window's state are read before
  the window opens, the window's state once instead of twice.

- Zoomed in, Alt+arrow changes the pane and Shift+arrow extends the selection again. Before,
  both moved the image, as only an arrow pressed alone should.
- The screen saver stays off while the projector is full screen, also when the main window is
  not, as during a slideshow on a projector.
- The keyword tree in the info panel lays out only the keywords on screen, and is built only
  when it changes, so a tree of thousands of keywords from a Lightroom import no longer slows
  every frame. A keyword's children open with the caret before it.
- Check Images stopped before the end says how far it got, not "None broken.".
- Esc in a text field or an open list of Preferences only leaves the field or closes the list.
  Before, it closed Preferences as well.
- The Help Manual names Refresh under View and New Window under Window, and the keyboard map
  and shortcut list leave the Delete key out while Enable Delete key is off.
- The Help Manual says that a change on a network share shows by itself within seconds, and
  that a caching mount such as rclone or s3fs can hold it back until its cache expires.
- A keyword, comment, alt text or star written while Rename Many runs, also by Import Lightroom
  Catalog, is saved to its photo under the photo's new name. Before, when the new names swapped
  with old ones, it landed on the photo that took the old name. An edit in the info panel not saved yet follows its file through
  a move or rename too.
- Stop in the status bar, or closing the window a second time, no longer drops the info panel's
  save of keywords, comment or alt text that waits behind a long job, such as a Lightroom
  import. Before, the edit was lost without a word while the panel showed it as saved.
- Going back to an image whose edit in the info panel was not saved yet shows the edit. Before,
  while the next image was still being read, the panel could show the file as it was, and a
  later edit wrote the old alt text or comment back.

## [0.79.0] - 2026-11-10

### Changed

- A folder that takes more than three seconds to open, as on a share that stopped answering,
  shows a notice that it is still opening and that opening another folder stops the wait.
  Before, only the busy pointer showed it.
- With Include Subfolders on, Auto Refresh now sees an image added to, removed from or renamed in
  a subfolder, not only in the folder opened. The watcher still looks once a second, which works
  on network shares too: at the open folders every second, and at up to 1,000 subfolders a
  second, so a tree of 10,000 subfolders is looked through in ten seconds. After a listing,
  a change waits four times as long as the listing took before the folder is read again, so a
  sync client writing into a large tree has it read at most a fifth of the time; a small folder
  is read again at once.
- Rename, Rename Many, New Folder and Rename Folder refuse a new name that starts with a dot, which
  the list hides, unless hidden files are shown. Before, Rename Many with `.#` gave `.1.jpg`,
  `.2.jpg` …, and the files vanished from the list. Collections refused such names already, by
  the same rule now.
- Copy for Sharing knows the namespace that digiKam 4 wrote its keyword list in, so Place alone
  keeps that list. Before, any ticked box left it out, as a tag Glimt did not know.

### Fixed

- Find Duplicates offers "Check all but the first of each group" only when comparing by
  checksum, the one way that finds copies. By name, size, dimensions or likeness a group may
  hold different photos, and Move to Trash now warns so and asks before it goes on, also with
  confirming turned off.
- A file whose name has a line break is refused, with a notice, when it is added to a
  collection or given a mark or stars. Glimt's files keep a name on a line, so such a file
  seemed added or marked and was left out at the next save without a word (#92). The same
  notice comes when such a name is reached otherwise: a file moved, copied or renamed into a
  folder whose name has a line break, a folder renamed to one, or stars from a Lightroom
  catalog. A moved file's marks are then forgotten under its old name too.
- Delete to the trash works without `gio` (a `.deb` installed without its recommended packages,
  a tar.gz or AppImage on a small system): Glimt moves the files into the trash itself, as the
  trash spec says. A file on another disk, such as a USB stick, goes into `.Trash/UID` or
  `.Trash-UID` at the top of that disk, also when it is reached through a link, and is named
  there from that top, so the stick restores to its own folders wherever it is mounted; a file
  on a network share is refused, as gio refuses it. A large delete syncs the trash once for
  each hundred files, not twice for each file.
- A file moved into the trash by Glimt itself has its `.trashinfo` on disk before it moves, so
  a power cut cannot leave it in the trash without one.
- Undo of a delete waits for the marks as long as their writing takes, and shows in the status
  bar with Stop meanwhile. Before, it waited 5 seconds and could bring the files back without
  their marks and stars. A stopped Undo puts nothing back and can be done again.
- A move on one disk and a folder rename are on disk before the marks and collections follow
  them, so a USB stick pulled out right after cannot leave a file and its marks under
  different names.
- Undo of a move keeps the files that could not go back (a name taken, a share that did not
  answer) to be undone again, as Undo of a delete does.
- Stop during a copy or move acts inside a large file, such as a video copied to a slow stick,
  and leaves no part of it behind.
- A window started with a `--name` that another window took by a rename at the same moment
  shares the name under its own ID, as when the name is taken already. Before, it was left
  without remote control.
- Renaming a window to the name of a Glimt that hangs no longer hangs the renamed window too:
  a socket that has not taken the connection after half a second counts as taken.
- A third SIGTERM or SIGHUP ends Glimt at once also while it waits at its end for a write to a
  share that stopped answering, as the man page says, with exit status 143. Before, only
  SIGKILL ended it there.
- Go → Back and Forward change their history when the place has been looked up, not when they
  are asked for. Back pressed twice before a slow share answers goes back one step, and a
  folder clicked meanwhile no longer leaves Forward holding the place the user is on.
- File → Import Lightroom Catalog looks at the catalog's root folders, and at the folders typed
  for them, in the background. Before, the window's thread looked at each of them in every
  frame while the dialog was open, so a share that stopped answering held the window.
- Move, Copy and Copy for Sharing hold their files back from other work from the moment they
  are asked for, while the folder's real path is looked up. Before, a delete and a rename in
  that moment could hand a Move to a slow share another file of the same name.
- A Copy or Move looks up the file system of the folder it goes to in the background, with the
  folder's real path, to refuse a name that a camera card does not allow. Before, the window's
  thread looked it up, which a share that stalled in that moment held.
- A Move of two RAW files of one name stem, such as `r.cr2` and `r.nef`, where the second could
  not go or was not reached after Stop, leaves Lightroom's `r.xmp` where it is, as it belongs to
  neither. Before, it went with the first when that one went first. The Undo of such a move
  does the same when one of them cannot go back.
- Marks and stars set one after another while the last one is still being saved go to the
  marks file in one write, not one write each. With 500,000 files marked, a write takes about
  0.4 s, so 500 mark keys took over three minutes to save, longer than a close waits for them.
- A turned PNG or WebP, a sidecar, a file saved over by name and a file moved to another disk
  keep their extended attributes, as `mv` does: the user's own (`user.*`, where KDE's Dolphin
  and Gwenview keep tags, ratings and comments) and the file's ACL. Before, they were lost. A
  copy keeps the user's own but not the ACL, as `cp` does. The owner is not kept, as only root
  may give a file to another user.
- A turned PNG keeps its Photoshop resources ("Raw profile type 8bim"), where ImageMagick keeps
  the IPTC caption, copyright and keywords, without the thumbnail and the copies of the EXIF
  and XMP among them. Before, a turn dropped them, as a crop or copy still does.
- The manual says that a turned PNG with a palette, or of 1, 2 or 4-bit grey, keeps every pixel
  but is saved in full colour or 8-bit grey, so its file grows. It said a PNG lost nothing.
- Cleaning the thumbnail cache removes a thumbnail only when its file is surely gone. Before, an
  error from a share that answered badly for a moment counted as gone, and the thumbnail went.
- An edit of a collection that waits for a share that stopped answering no longer holds the
  settings, marks and Open Recent saved after it: collections are written in a thread of their
  own (#103).
- Rename Many tells when it cannot write its plan (a full disk, a read-only state folder) and runs
  without it, as a crash halfway is then not put right at the next start. Before, the user was
  not told.
- When Glimt closes while a write still runs after its five seconds' wait (a share that stopped
  answering), it says so on the terminal. Before, it ended without a word.
- A saved collection that cannot be written after its images were moved or renamed is told in
  the window. Before, it kept the old names without a word. The open collection, when none of
  the moved images was in its list yet, is told so too.
- A write of the settings, marks, Open Recent or a collection that Glimt broke off with an error
  of its own is told in the window, as every failed save is. Before, the change was lost
  without a word. A sidecar write broken off so is told too.
- README no longer says that Lightroom reads Glimt's sidecars: it reads only its own photo.xmp
  beside a RAW file. Immich reads their ratings, comments and keyword tree.
- Copy for Sharing keeps only a property's own value: a tag written inside a property that the
  copy keeps, such as a GPS position inside a gain map's value or a keyword list, is left out
  unless that tag is kept too.
- Preferences in Norwegian names the Delete key as the menus do, in "Use no trash at all".

## [0.78.0] - 2026-11-10

### Added

- `glimt --action-list` prints the actions that `glimt --remote run` takes, one to a line: the
  action's name, a tab and its menu label in English, as Geeqie's `--action-list` does. Its form
  is frozen in 1.x, so scripts can read it. `glimt --help` now points to it instead of listing
  the names itself.
- `glimt --remote info` prints what Glimt knows about the image shown, and `info FILE…` about
  the files named: the size, date, dimensions, format, orientation, stars, marks, keywords,
  comment, alt text and the info panel's EXIF fields, as a key, a tab and a value on each line,
  with a blank line after each file. A value's backslash, tab and line breaks are written as
  `\\`, `\t`, `\n` and `\r`, a `;` inside a keyword as `\;`, and the path keeps its bytes, so a
  script can undo them. Each file is sent as soon as it is read, so 100,000 files answer too,
  and an answer cut short by a window that closes exits with 3. Its form is frozen in 1.x, so
  scripts and AI assistants can read it.
- Window → Set Window Name… and `glimt --remote name NAME` give a running window a new
  `--name`, which `--remote` reaches it by from then on; without a name, its process ID does.
  With remote control off in Preferences, a window listens while it has a name, as with
  `--name` at start.
- `glimt --remote-all identify` shows each window's ID large over the image for a few seconds,
  and `%id%` puts it in the window title: its name, or its process ID when it has none.
- Several windows may share a `--name`, and `glimt --name NAME --remote` reaches each of them.
  A window that shares its name with one started before it shows its own ID beside the name,
  as `left (4242)`, and `--name 4242` reaches it alone, as it reaches a window without a name.

### Changed

- Saving a file that has other names (hard links), such as a turned image, a copy saved over
  it or its sidecar, tells that the other names keep the old version, once the save went
  through. A job over many such files tells it once, with their count. The save gives the
  name a new file, so the other names are not changed with it. Before, they were left behind
  without a word.
- SIGTERM and SIGHUP, as a logout, a session manager or `kill` sends them, close Glimt as
  Ctrl+Q does: it waits while files are copied, moved or saved, so the marks follow the moved
  files, and writes its state. Each further signal counts as closing again (the second stops
  the files after the one at hand, the third ends at once), and SIGKILL always ends it at once.
  A signal that was ignored when Glimt started, as `nohup glimt` ignores SIGHUP, stays
  ignored. Before, either signal ended Glimt halfway through a job.

### Fixed

- The IMG_1.xmp that Lightroom, Camera Raw, Bridge and Capture One write beside a RAW file IMG_1.CR2
  now goes with it when Glimt moves, copies, renames, deletes or trashes it, and comes back with an
  Undo. Before, it stayed behind, and the next IMG_1.CR2 in that folder got Lightroom's edits and
  keywords. IMG_1.XMP, as Capture One and Photo Mechanic name it, goes too. An IMG_1.JPG or
  IMG_1.DNG beside the RAW file leaves it alone, as Lightroom keeps their metadata inside them, and
  two RAW files of one name (IMG_1.CR2 and IMG_1.NEF) leave it where it is, unless both are moved
  together, in any order, and it goes along. The manual no longer says that Lightroom reads Glimt's
  own IMG_1.CR2.xmp.
- A network share that stops answering (a NAS gone to sleep, Wi-Fi lost) no longer hangs the
  window. Opening a folder, a file or a collection, Open Recent, the file list's size and date
  columns, the status bar's file size, editing a collection, turning random order off, and
  Copy and Move to a folder now look at the disk in the background, and the window stays
  responsive while the share is silent. A `glimt --remote` command sent after `open` waits
  until the place to open has been looked up, so it acts on that place, also in a minimized
  window. `--remote quit` does not wait, and a further `--remote open` replaces the look-up,
  as a click in the folder tree does, so a script can leave a share that stopped answering;
  the commands that waited for the old place are answered that they were not done. A command
  that waits longer than a client does lets its place go, so waiting ones never keep the
  next clients out.
- An Undo of a move, and other work in the background, now lets go of its files before the
  busy pointer goes. On a busy computer, an operation started on the same files at that moment
  was refused with "Still working on these files".
- A Copy to or Move to a folder that is closed at once now waits for the copy or move, as
  closing does for every file operation. While the folder's real path was looked up, a close
  went through, and the files were not copied. The busy pointer now also stays until the window
  has taken what work in the background sent back, such as a report or a turn saved.
- With Remember Last Folder on, Glimt opens its window at once when the last folder is on a
  share that stopped answering, and opens the current folder when the last one is gone.
  Before, it hung before it showed a window.
- Find Duplicates no longer looks at each file's size as its row is drawn, which a share that
  stopped answering held for ever.
- A file renamed and then at once deleted is taken out of the open collection. Before, the
  collection could keep the new name of a file in the trash.
- A turn saved after another program removed the file is told as not saved. Before, it was
  taken as saved, and a JPEG with Auto Rotate off was told "Saved".
- The file list's size and date columns answer the rows on screen first. On a slow share,
  after scrolling through a large folder, they waited behind every row scrolled past.

## [0.77.0] - 2026-11-09

### Changed

- Copy for Sharing keeps an iPhone's HDR gain map as it keeps an Ultra HDR one, so the copy
  still shows brighter highlights on an HDR screen. The gain map keeps its image data and
  Apple's few words that mark it, without its own EXIF or other tags, and the main image keeps
  the two numbers of its maker note that say how bright it may get (the HDR headroom and gain),
  without the rest of the maker note. Before, the gain map went with the extra images.
- Inside, Cargo.toml's lints deny `unwrap`, `expect` and undocumented `unsafe`, a mutex is
  locked in one way that survives a panic, a write's result is never dropped, and the rules in
  AGENTS.md start with the ones never broken, with the release runbook in `docs/RELEASING.md`.
  The release workflow smoke-tests the AppImage and the Flatpak before anything is published,
  and the release tests copy real photos for sharing (Ultra HDR, an iPhone's, a drone's, a
  Lightroom export and one with content credentials) and check what the copies keep.

### Fixed

- The Help Manual names every order of the sort menu (file creation date and the two EXIF
  dates were missing), and says that a tool still running is stopped from Edit → Tools.
- A power cut, or a USB stick pulled out without unmounting it, no longer loses a file moved
  to another disk, its copy and its source both. A saved sidecar, a turned image and the
  settings are on disk with their names when Glimt says they are saved, so an older
  version cannot come back, and Rename Many's plan is on disk before its first rename. File →
  Back Up waits until the backup is on the disk, so a stick pulled out right after holds all
  of it.
- An Undo of a move to the trash puts the files' names on disk before it removes their
  .trashinfo files, so a power cut right after cannot leave a file hidden in the trash's
  folder where no trash view lists it.
- When the disk reports that Rename Many's renames did not reach it, Glimt says so, and the
  plan goes as after any finished Rename Many. A plan kept there made the next start move the
  marks and stars again, erasing them or swapping a swap's back onto the wrong files.
- Copy for Sharing: unticking a tag named like a group's word in the saved choice, such as a
  PNG keyword `group:place`, no longer unticks that group.
- A close of a minimized or covered window no longer loses what a file job reported a moment
  before, so the marks and saved collections follow the files it moved.
- An Undo of a delete puts back the marks and stars that another window set on those files a
  moment before, also when this window had not read them yet, and not a mark or stars cleared
  just before the delete. The marks file is read for it in the background, not in the window.
- A collection open in one window follows the images that another window moves or renames,
  as an open folder does, instead of keeping their old names until it is opened again.
- Folders shown together are read again when an image is added, removed or renamed in one of
  them, as an open folder is, instead of never.
- A screen reader reads out a notice given twice within one frame, such as two refusals of
  `--lock-settings` close together, also the second time.

## [0.76.0] - 2026-11-08

### Changed

- File → Open With Default App opens the selected files, as the Open With submenu beside it
  does, rather than only the shown image. It is in the file list's right-click menu too. It
  asks before it opens more than five, as Nautilus does, because each file starts a program of
  its own, and in the Flatpak a Cancel in the desktop's chooser ends the rest.
- The settings file names the full screen info's setting `full_screen_info`, as the menu and
  the action do, instead of `osd`, and its template `full_screen_info_template` instead of
  `osd_template`. The old keys are still read.
- The layouts whose slideshow changes one image at a time, as the menu says, are kept as
  `slideshow_one_image_at_a_time` instead of `layout_turns`. The old key is still read.
- Preferences has no checkbox for the window title "Glimt - image name" any more: the custom
  window title says the same with `%app% - %name%`. A settings file with `app_name_first=true`
  gets that title once, unless it has a title of its own.
- The light theme for low vision is called High Contrast Light instead of Contrast, so its name
  says what it is beside High Contrast. A settings file with `theme=Contrast` still gets it,
  without a problem told, and the next save writes the new name. A theme of your own named
  Contrast stays yours, and Save as Theme takes the name no more.
- The action Previous Page is named `PreviousPage` in `keys=` and `glimt --remote run`, beside
  `NextPage`, instead of `PrevPage`. The old name is still read.
- `glimt --remote` waits for the window's answer to every command, and exits with 3 when the
  command was not done: a `run` refused while a dialog is open or a text field has the focus,
  by a kiosk, or with no image to act on, or a command the window does not know, with the reason on standard error. Before, it exited
  with 0, as if it had been done. `--remote-all` exits with 3 when any window did not do it.
  A minimized or hidden window answers at once too, and shows what the command changed once it
  is shown again.
  A command line longer than 64 KB is answered as not done, "too long".
- The example formats and the manual write `[Glimt Format]` as the desktop file's header,
  after 0.75.0 renamed decoders to formats. Files with `[Glimt Decoder]` are read as before, and
  the manual says that the other `%` codes in `Exec` are kept for later.
- In the templates of the full screen info, the print caption, the page header and footer and
  the window title, `%%` is a `%`. Before, it was an empty field, which could take its part of
  the line along. In an added format's `Exec`, `%%f` is the text `%f`, not a `%` and the file.
  A single `%` in the page header or footer still leaves the page numbers after it filled in,
  as in `Scale 100% · page %page% of %pages%`.
- The marks file keeps what this Glimt does not understand: marks above 6, and lines of two
  fields and a path that it cannot read, stay as they are when a mark is changed, so a later
  Glimt can add to the file without an older one deleting it. Other damaged lines still go.

### Fixed

- A minimized window that is asked to close, from the taskbar or with `glimt --remote quit`,
  waits for the files being copied, moved or saved, as a shown window does, and closes once
  they are done. Before, it ended at once, halfway through the job, and the marks of the files
  already moved stayed on their old names.
- Import Lightroom Catalog drops a plan made for root folders that were changed while it was
  being made, so Import never writes onto the files of the folders given first. Next makes a
  plan for the folders as they are now.
- A file renamed or moved in Glimt, or a folder of them, now keeps its place in every saved
  collection, as in Geeqie, not only in the one open. Before, an entry stayed on the old name
  and could later show another file that took that name.
- Import Lightroom Catalog takes only the images that are there now. The stars of a photo
  deleted long ago no longer wait on its name for the next photo of that name, and a catalog
  from elsewhere can no longer have a sidecar written beside a file that is no image. It looks
  for them in the background, so the window does not stand still for a catalog on a share,
  and says how many it did not find, so that their drive can be mounted and the import done
  again.
- A JPEG whose EXIF orientation is not one of the eight values is turned from upright when its
  orientation is saved, as the view shows it. Before, a value of 9 or more was taken as 8, and
  the saved file showed another turn than the view.
- Marks and stars that another window set a moment before a move or delete in this one now
  follow the file or go with it too, also while this window's own marks are still being saved.
- Edit → Undo (Ctrl+Z) pressed while a delete to the trash or a move is still running says to
  try again in a moment, instead of undoing the operation before it.
- Copy Path puts a backslash before `$`, `` ` ``, `"` and `\` in the quoted path, so a file
  name such as `$(command).jpg` pasted into a terminal runs nothing. A `!` goes in single
  quotes, `"a"'!'"b.jpg"`, so bash and zsh do not put an earlier command line in its place.
- Rename and Rename Many refuse a new name that is another file's sidecar, such as `a.jpg.xmp`
  beside `a.jpg`, which would have made the renamed image that file's sidecar.
- A last folder whose name holds a line break is not remembered, rather than written into the
  window state as two lines. A keyword with a line break, which a sidecar can hold, is not put
  into the keyword tree, whose file would read it back as two.
- Two backups made at the same moment each get a folder of their own.
- A program Glimt runs for its answer is no longer signalled by its time limit after it has
  ended, when a program it left behind keeps its errors open.
- Pan view keeps the dates it has read when the list changes: after a rename, a refresh, a new
  sort or a shuffle it reads only the files that are new, rather than every file again, which
  took minutes in a large folder with EXIF date. A folder that a sync client keeps adding to
  now gets its whole timeline. A name that a rename, move, copy, delete or Undo in Glimt gave
  another file, and a file whose turn was saved, has its date read again, and F5 reads every
  date again.
- A network share that answers late is no longer opened over the folder you opened while
  waiting for it.
- The projector's keys wait while a dialog is open in the main window, as the main window's
  do: Space there no longer moves to the next image behind the Delete question.
- A start option after the file or folder is read as an option, as Geeqie reads its own:
  `glimt a.jpg --fullscreen` starts in full screen, rather than showing the current folder
  together with a.jpg's. Any other argument there is still a file or folder, and after `--`
  every argument is.
- An edit of the keywords field in the info panel changes only the keywords added or taken out
  there. Keywords that another window, a Lightroom import or a background job wrote to the
  shown image after the panel read it are kept, and so is a keyword that holds a comma. Such a
  keyword ("Smith, John") is taken out or changed whole when it is edited in the field.
- A keyword hierarchy that only the image holds, as a JPEG exported from Lightroom, goes whole
  into the sidecar that adding a keyword makes, so its box in the keyword tree stays ticked and
  other programs still read it as a hierarchy. Taking Oslo out of Places|Norway|Oslo keeps
  Places|Norway, instead of writing Norway as a keyword at the top of the tree.
- A keyword taken out or added in Glimt shows so in digiKam. digiKam reads its own keyword
  list (digiKam:TagsList) and Microsoft's before dc:subject, so Glimt now writes them again
  from the keyword tree it writes, also over the image's own. A hierarchy that only one of
  these lists holds is kept and written into each. An edit of the comment alone leaves every
  keyword list as it is, and MediaPro's catalog sets and ACDSee's categories stay. A keyword
  with a "/" in its name, which Lightroom allows, stays out of these two lists, where the "/"
  would be read as one more level. When one of them already holds it, as Music/AC/DC beside
  Lightroom's Music|AC/DC, it is read as that keyword, not as a new level DC under AC.
- A comment, alt text or extended description in several languages keeps them all when it is
  edited. The panel shows the default language (x-default), or else the first, and an edit
  replaces only that one; before, it showed the first and wrote it alone as the default.
- A control character in a comment or keyword, such as a form feed pasted from a PDF, or the
  noncharacter U+FFFE or U+FFFF, is left out of the sidecar. Written there, it made the sidecar unreadable for darktable and digiKam.
- A sidecar whose namespace is declared with spaces around the equals sign, or whose first
  description has a '>' in a value, keeps being XML when keywords or stars are written. An old
  packet's xap:Rating is changed instead of getting a second rating beside it.
- A line of the keyword tree file (`~/.config/glimt/keywords`) that is not UTF-8 keeps its
  bytes when the tree changes, and the rest of the tree shows at the start instead of none.
- An SVG made to take gigabytes of memory, or to keep drawing for hours, no longer ends Glimt
  or keeps a decoder busy for good. SVGs are drawn in a process of their own, which may take
  four times the picture it draws and 512 MB besides, and 30 seconds, and one that needs more
  is told as not shown. So that a photo linked or embedded in an SVG fits there, an SVG shows
  linked pictures of at most 32 megapixels each and 96 MB of files together, where it took
  256 MB of them before. The process also ends with Glimt, when Glimt quits or is killed while
  it draws, and at 30 seconds of processor time of its own. The system's fonts are read once
  for all of them, not again for each SVG with text.
- The images decoded at the same time (the view's, the thumbnails, Print and Check Images) take
  at most 2 GB together. A folder of images that each claim nearly the limit of one decode no
  longer takes gigabytes at once; such an image waits until there is room. The images take
  their turns, so a large one is not passed by smaller ones for good, and the shown image goes
  before the thumbnails and the images read ahead. Glimt's own logo in About takes nothing
  from them, so About no longer waits for a large image being decoded.
- An SVG shows only the pictures in its own folder or below it, as a browser shows an SVG used
  as an image, not a picture named by its whole path, through `..` or through a link, as an
  archive may unpack one. A link is not followed even to see where it leads, so a link to a
  network share does not mount it.
- A thumbnail in the shared cache that is larger than its size (128 or 256 pixels), as another
  program may write one, is made again rather than used at its size.
- A file whose thumbnail runs out of time twice (a video or SVG made to stall) is marked as
  having none, as a broken file is, instead of costing 30 seconds at every visit.
- Export Frames saves at most the first 1,000 frames of an animation, as many as the view keeps,
  so an animation of a million tiny frames is not hours of work and gigabytes of files. An ICO
  has at most as many sizes too.
- `glimt --check-config` on an account with no settings file yet says that the defaults are
  used and exits with 0, as Glimt starts without a problem then. It said that the file cannot be
  read and exited with 1. A FILE named on the command line that is not there still exits with 1.
- Glimt's remote control serves at most 16 clients at once, and reads a command other than
  `select` up to 64 KB, so a program that connects to its socket again and again, or sends
  without end, can no longer take a thread for each and 400 MB of memory for each line.

## [0.75.0] - 2026-11-08

### Added

- File → Copy for Sharing… copies the selected JPEG, PNG and WebP images into a folder you
  choose, without the metadata you leave out, to publish them. The dialog lists the tags the
  images have, in groups that can each be left out whole: place, camera and lens with their
  serial numbers, date and time, photographer and copyright, software, keywords, comment and
  alt text, and the preview inside the file, and More tags for the rest; Remove All leaves out
  every one. The pixels are copied byte for byte, so nothing is lost, and the orientation, the
  colour profile and the gain map of an Ultra HDR photo (or one marked as ISO 21496-1 says) are
  always kept, so a copy looks as the original.
  What Glimt's sidecar says, such as alt text, goes into the copy's own XMP. The dialog starts
  with the last choice. The originals are never changed, and a file already in the folder is
  never written over.

### Fixed

- `glimt --remote run ACTION` does nothing while a text field has the focus, as the keys do
  nothing then, so a script no longer takes the focus from the search field or a name being
  typed. The named commands, such as `next` and `open`, still act, as a remote control's
  buttons.
- A screen reader reads out a notice again when it is given again with the same text, such as
  a second refused action; before, it heard only the first.

### Changed

- Plugins are called tools now: Edit → Plugins is Edit → Tools, and their folder is
  ~/.local/share/glimt/tools (/usr/share/glimt/tools for the system). Decoder plugins, which
  let Glimt open more formats, are called formats, in ~/.local/share/glimt/formats. The old
  folders, plugins and decoders, still work and are always read; a desktop file of the same
  name in the new folder comes first. The desktop files keep their format. Edit → Tools →
  Open the Tools Folder opens the old folder while there is no new one.
- Added formats that take the same file ending are tried in the order of their names without
  ".desktop", so raw.desktop now comes before raw-dcraw.desktop, which came first before.
- The examples are in examples/tools and examples/formats (/usr/share/doc/glimt/examples/ in
  the packages), each desktop file named for the program it runs: describe.desktop runs
  glimt-describe, and the ImageMagick ones are dicom-imagemagick.desktop and
  fits-imagemagick.desktop. A copy of a renamed example next to the old copy shows twice in
  Edit → Tools: remove the old one.
- Inside, the check that the file list is drawn only by its known views also watches the
  functions that draw one row or cell of it, which a new view could call directly.
- Inside, the check that every modal dialog is in the one list of what is open compares the
  modal's name with whole names in that list, so a new modal named "confirm" no longer passes
  on `confirm_delete`, and it reads a call that is split over several lines.
- Inside, the check that keys are read in one place also sees the keys held down
  (`keys_down`).
- Inside, the check that every file operation is in the contract sees work that counts itself
  as writing however the counter is named, also after a `use`.
- Inside, the check that every action on the selection reaches its targets follows the files
  `targets()` gives back to where they are used, so an action that asks for them and then acts
  on the shown image fails it, and `asked_targets()` no longer counts as `targets()`.

## [0.74.0] - 2026-11-08

### Changed

- Names that say what they hold or do, before they are frozen in 1.0. Settings: `trash` is
  `delete_to_trash`, `delay` `slideshow_delay`, `random` `slideshow_random`, `own_profile`
  `use_image_profile`, `videos` `list_videos`, `sort_case` and `search_case`
  `sort_case_sensitive` and `search_case_sensitive`, and `exif_panel` `info_panel`. Actions in
  `keys=` and `--remote run`: `HideTools` is `HideFileList`, `Overlay` `FullScreenInfo`, `Play`
  `PlayVideo`, `Faster` and `Slower` `SlideshowFaster` and `SlideshowSlower`, `Keywords`
  `FocusKeywords`, `Copy` and `Move` `CopyTo` and `MoveTo`, `ViewFilter` `NextFilter`,
  `ExifPanel` `InfoPanel` and `Prev` `Previous`. `glimt --remote prev` is `glimt --remote
  previous`. The old names are still read, always; Glimt writes the new ones, and the first
  save takes the old keys out of the settings file. An older Glimt that shares the file then
  uses its defaults for those eight settings, and `--remote-all previous` does not reach a
  window of 0.73 or older, which still takes `prev`.
- The EXIF panel is the info panel (View → Show Info Panel, Ctrl+K), as it also holds the
  keywords, comment, alt text and marks.
- `--check-config` says when a settings file sets a setting under both its old and new name.
- Inside, about 450 names of the code were renamed so that a reader new to it knows what each
  is from its name, and a check keeps the old ones from coming back.

## [0.73.0] - 2026-11-07

### Fixed

- Print to File saved the PDF over an image when the name chosen was an image's, such as
  `a.jpg`; it now asks for a name ending in .pdf.
- A double-click in the side panel's file list with Ctrl or Shift held did not open the file
  clicked.

### Changed

- Checks that keep Glimt's rules in one place and fail when new code goes around them: the
  names frozen in 1.x (settings and their values, `--remote` commands, options and exit codes)
  are pinned in `src/frozen-1.0.txt`; clippy refuses the calls that delete or change a file
  outside Glimt's own ways; every file operation, also the trash, its Undo and a folder renamed,
  is in the file contract; every key read, modal and view of the file list has its one place;
  and a dialog about files opens only with the files it asks about.

## [0.72.0] - 2026-11-07

### Added

- `glimt --remote run ACTION` does an action by its name, as in `keys=`: zooming, browsing,
  selecting, the panels and windows, the settings. Only the actions that change no file,
  sidecar, mark or collection are taken, not even through a window the user then clicks in, and
  none while a dialog asks the user; `glimt --help` lists them, and another name exits with 2.
- A plugin whose desktop file has `MimeType=` (such as `image/x-canon-cr2;` or `image/*`) is
  given only the selected files of those types, and Glimt says how many it leaves out.

### Fixed

- With `XDG_DATA_DIRS` set but empty, the system's plugins and decoders were not found.

## [0.71.0] - 2026-11-07

### Added

- A screen reader such as Orca reads out every notice as it comes ("Copied 3 files", an error,
  an action the search stops), without moving the focus.

### Fixed

- The Lightroom import's screenshot showed only the main window.
- A test of the pointer in full screen that failed now and then.

### Changed

- The screenshots are the same in every run, so a changed one means a changed look.

## [0.70.0] - 2026-11-07

### Added

- When the search hides some of the selected files, the status bar counts them ("2 selected but
  hidden by the search"), and Delete's question says how many it leaves out. An action on the
  selection acts on the files the search shows, as before (#80).

### Fixed

- A test of `--remote-all` that failed now and then while another test started a process.

### Changed

- A new screenshot for the website: the thumbnails in the image area (G).

## [0.69.0] - 2026-11-07

The findings of a full audit of 0.68.0, fixed by class, and the hardening of #79.

### Fixed

- When the search hides every selected file, Delete, Move, Copy, Rename, Print, plugins, Open
  With, keywords, marks and collections no longer act on the shown image instead; they say the
  search hides the files. Find Duplicates' Move to Trash, Check Images' Select, New Collection,
  Rename Many and `--remote select` leave the selection as it was and say why when the search
  hides some of their files, where Find Duplicates wrongly said the files were gone.
  `--remote selection` prints nothing then.
- Undo of a rename leaves alone a file that has taken the new name since, and Undo of a move or
  rename no longer moves back another file at the name, also one the file system gave the same
  inode. A turn saved after a rename keeps it undoable, and an Undo that fails stays to be done
  again.
- Keywords, comment, alt text, stars and the keyword path written again into XMP replace the old
  value in every form it has, including a rating in single quotes, instead of writing it twice,
  which darktable and digiKam refuse as broken XML.
- A collection or list entry named through a link to a folder (such as /home on Fedora
  Silverblue) shows its marks and stars, is found by `--remote select`, and Remove and reordering
  work on it; the file keeps the user's spelling. Opening such a collection no longer jumps back
  to the first image, and renaming a folder moves its entries.
- With Include Subfolders, an image under a link to a folder inside the tree is listed by its
  real path, so `--remote select` finds it.
- A copy of a HEIC, AVIF, JPEG XL or RAW photo keeps the EXIF the info panel shows, and a copy of
  a WebP whose EXIF starts with "Exif" gets EXIF other programs read. A copy's EXIF no longer
  carries the source's pixel fields. A PNG or WebP turned keeps its whole EXIF block.
- The info panel, the date sort and copies read Exif and GPS directories whose pointers have the
  TIFF type IFD, as libtiff writes them.
- HEIC and AVIF photos (an iPhone's Display P3) are shown, thumbnailed and saved in their own
  colours. Thumbnails cached before keep their old colours until `~/.cache/thumbnails` is
  cleared.
- Every page of a multi-page TIFF keeps its own colour profile, pages after the first of a 1-bit
  TIFF such as a fax are shown, and Export Frames writes float pages as 16-bit PNG.
- Save This Frame and Export Frames save the frames turned as the view shows them.
- Photos whose EXIF date is written with dashes sort among the others and share their day in Pan
  view.
- A cached thumbnail is used only when its size matches the file, so a burst renumbered in the
  same second gets its own thumbnails.
- Two names count as one file only when their size and time agree too; on a share without inodes
  that ignores case, Save As to the same name in other case is refused instead of writing over the
  image.
- A search with thousands of nested `(` no longer crashes Glimt; groups nest up to 32 deep.
- `--remote-all` no longer removes the socket of a Glimt that is just starting.
- Keywords and Comment (Ctrl+K) turns the EXIF panel on as the menu does.

### Changed

- Every action name, also one without a default key, is pinned for `keys=`.
- The release tests clean old build folders first, stop when Docker has little space left, and
  remove their container and image however they end.
- New screenshots for the website and the README, with the View menu's new items.

## [0.68.0] - 2026-11-06

### Added

- View → Thumbnail Size chooses Small, Medium or Large thumbnails from the window, not only in
  Preferences.
- View → Show File Names Under Thumbnails (also in Preferences) turns off the names in the grids
  of thumbnails, so more rows fit; a name still shows when the pointer rests on it and is still
  read by a screen reader.

### Fixed

- On a share that gives every file inode 0 (sshfs with `-o use_ino`), Find Duplicates no longer
  keeps one file of the folder, the backup no longer takes every folder for one it copies, Save
  As and Rename Many no longer take two files for one, and Undo of a move no longer moves back
  another file put at the moved name since.
- With Include Subfolders, a folder link whose real path cannot be worked out is not followed.
- An animated GIF, WebP or APNG that claims a huge size gets no frames made.
- A file operation refused after a folder's listing broke says the listing stopped, instead of
  "try again in a moment".
- A turn saved while another window renames the photo keeps the photo and its sidecar in step.
- A collection row dragged from outside the selection lets go of the images a search held back.
- Pan view lays its rows out again when the thumbnail size or the file names under them change.
- Changing the file list's settings in Preferences keeps the shown image in view, as the menus
  do.

## [0.67.0] - 2026-11-06

The findings of a full audit of 0.66.0, fixed by class, each in one place with a check that
fails when new code opens the class again.

### Added

- `--` on the command line ends the options, so a file named like an option (`-h`, `--x.jpg`)
  opens: `glimt -- -h`.
- Diagrams of how Glimt is built in `docs/architecture/`: the code's layout, a frame and its
  threads, from a folder to pixels, a change on disk, and the checks.

### Fixed

- A search no longer loses the selection while a query is typed (`re:`, `exif:` while its index
  is read, an unfinished pattern, a typo). The files a search hides are held back, never acted
  on, and selected again when the search shows them.
- Moving or removing images in a collection right after it opens is no longer undone when its
  listing finishes, and an image taken out of a plain `.txt` or `.m3u` list stays out.
- With Include Subfolders, a tree on sshfs mounted with `-o use_ino` (every inode 0) is listed
  whole, not empty.
- Several folders opened at once list their files by their real paths, so marks, stars and
  `--remote select` work as when one folder is opened, and a folder named twice is listed once.
- Undo of a delete finds a file named through a link to another disk in that disk's trash.
- Copy To, Move To and sort folders follow the destination's links before they start, so a
  move refused by a FAT card behind a link keeps the files in the list, and a destination
  written with `..` is no longer refused wrongly (#77).
- Esc that leaves a text field, such as the folder path or the search, no longer also leaves
  full screen, stops the slideshow or goes back to the grid, and the first key after closing a
  name prompt with Esc is no longer lost.
- The file list scrolls to the image shown after full screen or Hide File List.
- A PNG cropped or saved as a copy after a quarter turn keeps its DPI across and down the right
  way round, so a 204×98 dpi scan no longer prints stretched.
- Crop and Save As of a 32-bit float TIFF or JPEG XL as PNG works; it failed before.
- A copy keeps the image's colour profile only when it fits the pixels written: a grey JPEG
  stays grey with its profile, and a CMYK JPEG's profile is no longer put on RGB pixels.
- An image is shown turned by the orientation the info panel reads, in every format: a PNG with
  it only in its EXIF text chunk, and a WebP whose EXIF chunk starts with "Exif\0\0". A PNG with
  Adobe RGB only in that text is shown as Adobe RGB. Thumbnails cached before stay as they were
  until `~/.cache/thumbnails` is cleared.
- Leaving thumbnail and pixel-size properties out of a derived file's XMP is linear on hostile
  packets and never cuts through an XML comment (#78).
- A size just under a megabyte or gigabyte reads "1.0 MB" or "1.0 GB", not "1000.0 kB".

### Changed

- With Include Subfolders, a link to a folder is followed only when it leads inside the folder
  opened, so a downloaded folder cannot list your other folders for Select All and Delete. A
  link from the tree to another drive or a NAS is no longer listed; open that folder itself.
  The Help Manual and Differences from Geeqie say so.
- A part chosen for cropping is never saved while the grid of thumbnails covers the image.
- Sorting by EXIF date and searching read each PNG once.
- The README keeps building from source and what the website does not have; the describe
  plugin and the Help Manual point to glimt.pario.no.

## [0.66.1] - 2026-11-06

### Fixed

- Enter on a focused Cancel in the questions before Delete, Delete Permanently, a folder or a
  collection to the trash no longer deletes. Enter and Esc in dialogs, the crop, the pan view and
  Check Images answer only when no button or text field has the keyboard focus, never as a key
  held down repeats, and never with Ctrl or Alt.
- Esc or Q back to the grid in the image area ends a crop of the image it leaves; the next
  Enter in the grid saved the part as a copy.
- A PNG whose EXIF is kept in a "Raw profile type exif" text chunk, as digiKam, GIMP and older
  ImageMagick write it, keeps its date taken, camera and GPS when turned, cropped or saved as a
  copy; the info panel and sorting by date read it too.

## [0.66.0] - 2026-11-06

A release of fixes from a full audit of 0.65.0, each class of finding fixed in one place, with a
test or a check of the source that fails when new code opens the class again.

### Fixed

- Saving a turn, a sidecar, a collection, Save As or Print to File no longer replaces a
  read-only file; it says "the file is read-only", as Geeqie refuses it. A turn refused that
  way, or on a full disk, leaves the photo's sidecar as it was, and a sidecar that cannot be
  written is named in the error.
- Saving a rotation also sets the orientation in the photo's `.xmp` sidecar, so digiKam shows
  it turned the same way.
- A crop or Save As copy no longer keeps a thumbnail of the whole photo in its XMP, its sidecar
  or a PNG's Photoshop resources, nor Lightroom's crop or darktable's history, which made those
  programs crop it again. Its sidecar's orientation and pixel sizes match the copy. A photo
  turned in place keeps its own edits.
- Thumbnails in the shared cache, prints, Copy Image and exported frames are in the image's own
  colours whatever the colour settings are. Colour management off, or a profile chosen for
  images without one, changed what other programs got.
- A very large JPEG zoomed in on a large screen is refused instead of being decoded at half
  size into gigabytes of memory, as the other formats already were, and so is a TIFF page that
  claims more than the limit.
- Thumbnails and the print of a turned photo shrink it before turning it, so a large TIFF with
  an EXIF orientation no longer holds two full copies at once.
- Copy Image in the file list's right-click menu copied the shown image, not the file
  right-clicked; it is no longer in that menu (Edit → Copy Image copies the shown image). Open
  With there lists the applications for the selected files, which it opens, not for the shown
  image.
- A Ctrl+ or Shift+double-click in the grid in the image area opens the image clicked, not the
  one shown before.
- With Thumbnails and File Details on, the grid in the image area no longer draws thumbnails
  over the side panel's names.
- View → Thumbnails in Image Area is no longer ticked on an image opened from the grid, where
  choosing it goes back to the grid.
- A screen reader hears the grid in the image area as it hears the image, and the names of the
  grid's cells, the filmstrip, the file list's rows with thumbnails or details, the pan view's
  days, the panes of a layout, the projector's image and a video's play button.
- Glimt no longer crashes when the projector is open on an empty folder, or when the last image
  is deleted while it is open.
- Rename, Rename Folder and Rename Collection answered with the name unchanged no longer rename
  a file whose name is not UTF-8 or starts with a space.
- A slideshow that changes one pane at a time goes on from its last image after the list is
  read again, instead of starting from the top.
- Undo from the trash puts back every file it can, also after one that cannot come back.
- Find Duplicates no longer counts one file reached through a bind mount as its own duplicate,
  and Include Subfolders does not read a folder mounted inside itself again.
- The backup copies a settings, themes or collections folder that is a link (such as one kept
  in a dotfiles repository), and never a folder into itself.
- A folder opened while a collection was still being checked allows file operations at once,
  and a list whose listing broke allows none until it is read whole.

### Changed

- Find Duplicates takes hard links of one file as one file: deleting one frees no space. The
  Help Manual and Differences from Geeqie say so.
- Thumbnails show each image in its own colours, not with the profile chosen for images without
  one; the Help Manual says so.
- AGENTS.md: findings are fixed by their class, at the root, right the first time; an action
  names what it acts on; a new way to show the list has a checklist.

## [0.65.1] - 2026-11-06

### Fixed

- A lossy WebP turned and saved keeps its ICC profile and its colours. Its pixels went to sRGB
  through the view's colour settings, so with colour management off a Display P3 or Adobe RGB
  photo lost its profile and its colours for good, and with an input profile for images
  without one each save shifted them further.
- A list or collection keeps only files. A folder named in a downloaded `.gqv`, `.m3u` or
  `.txt` was an entry, shown as a broken image, and deleting it moved the whole folder to the
  trash. Until a list just opened has been checked, no file operation starts.

## [0.65.0] - 2026-11-06

### Added

- View → Thumbnails in Image Area (G) shows the files as a grid of thumbnails where the image
  is. The arrow keys move in it, ↑ and ↓ a row; Enter or a double-click shows the image there,
  and Esc or G goes back to the grid. A slideshow started from it shows the images. While it is
  on, the side panel lists the names. Geeqie has no such view.
- The interface in Brazilian Portuguese, Czech and Norwegian Nynorsk: English and fourteen more
  languages now.
- `po/glimt.pot`, a template for a new translation, written by `tools/pot.py` and kept in step
  by a test; CONTRIBUTING.md says how to send one.

### Changed

- Help → About's licence heading in British English, as the rest of the interface.
- A locale given as a translation's own code, such as `LANGUAGE=no_nn`, picks that translation
  before one of the same language.

## [0.64.0] - 2026-11-06

### Fixed

- Copy To, Move To and the sort folders' buttons onto a camera card reached through a link
  (`~/card` → `/media/u/CARD`) say which characters the card refuses and copy or move nothing,
  as they do for the card's own folder, also with a sort folder saved before. The link is
  followed in the job's background thread before the first file, and the folder is kept and
  shown as it was picked.
- A Copy To or Move To of many files with a name a camera card refuses stops at the first such
  name, instead of first making a path of every one in the window's thread.

### Changed

- `tools/check.sh --clean` removes the build folders of checkouts that are gone, which had
  filled the disk of the release tests' Docker.
- Dependabot leaves zbus at 5 until AccessKit takes zbus 6, so the full build has one copy.

## [0.63.0] - 2026-11-06

### Fixed

- Copy To, Move To and the sort folders' buttons onto a camera card (FAT or exFAT) say which
  characters it refuses (`: ? * " < > | \`) before copying or moving anything, instead of
  copying the other files and failing on that one with "Invalid argument".
- Renaming a folder on a camera card to a name with one of those characters says so before
  trying, instead of giving only "Invalid argument".
- Rename Many's preview of the first new name warns when a camera card would refuse it.
- A folder mounted at a name that is not UTF-8 is known by its own file system, so a camera
  card or share there gets the same plain messages and questions as any other.
- A folder mounted over another mount that was there before it, such as a share mounted at
  `/mnt` after a card at `/mnt/card`, is known by the file system that is on top.
- Rename and Rename Many on an exFAT card mounted through exfat-fuse (`fuseblk`) say which
  characters it refuses, as on a card the kernel mounts, when udev knows the card's file system.
- An Enter held down no longer answers the question to delete for good what the trash refused:
  only a new press of Enter does.
- Files the trash refused on a network or cloud folder, when another folder was opened before
  the question to delete them for good, are named in a notice that says they are still there,
  instead of being dropped without a word.
- The question to delete for good what the trash refused opens also in a folder that keeps
  changing, such as a sync folder taking in uploads with auto refresh on. It waited for the
  folder to be still before.
- A file the trash refused twice is counted once in the question to delete it for good.

## [0.62.0] - 2026-11-06

### Fixed

- The Help Manual's table of differences from Geeqie says English and eleven more languages,
  not ten.
- The example describe plugin makes its change again when Glimt writes the sidecar at the moment
  the plugin saves it, instead of writing over what Glimt wrote.

### Changed

- Delete to the trash on a network or cloud folder (an rclone or s3fs mount, smb:// and sftp://
  folders, cifs, NFS), where gio has no trash, asks whether to delete the files for good
  instead of only showing gio's error.
- A rename that a share, cloud folder or phone refuses names the type of its mount
  (`fuse.rclone`, `fuse.gvfsd-fuse`, `cifs` …).
- Rename and Rename Many on a camera card (FAT or exFAT) say which characters it refuses
  (`: ? * " < > | \`) before renaming anything, instead of failing halfway with "Invalid
  argument".
- The Help Manual and README tell what to expect of network and cloud folders: slow the first
  time, F5 for changes made from another computer, no trash, and the limits above.
- The release tests rename, move, tag, delete and Rename Many on an rclone mount and in an
  sftp:// folder that Glimt mounts with gio.

## [0.61.0] - 2026-11-06

### Fixed

- A copy saved with Save As, Crop or Save This Frame to a slow share no longer holds up the
  keywords, comments and stars written to other files meanwhile.
- A change in Preferences no longer waits for an image with a large colour profile being decoded,
  nor makes every other image being decoded wait behind it.
- Printing and Open With in the Flatpak end with a message when the desktop portal restarts
  while its dialog is open, instead of waiting 30 minutes for an answer that never comes.

### Changed

- The example plugins open an image's XMP sidecar without following a link and give exiftool what
  they read from the open file on its standard input, so a link put in its place after a check is
  never read or written through. The describe plugin reads the sidecar again after the model has
  answered, so a keyword or stars Glimt wrote meanwhile are kept.
- Every crate is at its newest compatible version, and a weekly pull request keeps them there:
  `cargo update` with the files that follow `Cargo.lock`, checked by CI before it is merged.
- `tools/check.sh` builds its image again when `rust:1` moves on, and its turns are kernel locks
  that a killed check lets go of at once.
- The release tests rename on a real FAT file system: a change of case and a swap.

## [0.60.0] - 2026-11-06

### Fixed

- Undo of a move no longer moves back another image saved over the moved file with Save As or
  Save This Frame, and still moves back a file whose turn was saved, also through a folder opened
  by a link.
- Undo of a move works on FAT, exFAT and FUSE file systems, whose files can get a new inode number
  between the move and the Undo.
- Undo from the trash puts a photo back beside its own sidecar when the delete could not trash the
  sidecar, instead of refusing.
- A collection whose file is a link is no longer written through: the link is replaced by the
  collection, and the file it pointed to stays as it was, with none of its text copied in.
- Save Every Frame always saves into a folder made new for it, never into one another export just
  made.
- A copy saved with Save As, Crop or Save This Frame waits while another write holds its sidecar.
- A sidecar that is swapped for a link at the moment it is read is not read through.
- Trash by hand in the Flatpak takes a file whose name is 246 bytes or longer.
- Rename keeps a hard link whose name differs only in case from the file's on ext4, instead of
  taking it for the same name.
- A portal request (printing, Open With in the Flatpak) takes its answer only from the portal
  itself, and one that gets no answer no longer leaves a thread waiting.
- Find Duplicates: Stop leaves at once, also while a large file is read on a slow share, and
  Similarity finds every match in a block and finds left-out matches again on all cores.
- A slow or crafted colour profile no longer holds up the other images being decoded, and the
  info panel's colour profile row no longer holds up Preferences.
- A thumbnail of a file changed while its thumbnail was being made shows the new contents,
  whichever worker answers first.
- Open With asks again after an empty answer or a failed lookup, instead of showing no
  applications for that type until Glimt is closed.
- A collection is opened with one system call per entry instead of two.
- Clean Thumbnails also removes the failure markers older versions of Glimt left.
- A rename that a share, cloud folder or phone cannot do is told in plain words.

### Changed

- The translations are in `po/` instead of `src/`.
- The checks before a commit build with `--profile quick`, and `tools/check.sh` runs them in
  Docker with mold and sccache: a small change is checked in seconds instead of minutes. CI runs
  on a push to any branch.
- Every checkbox is drawn through a helper that names it for the release tests, and clippy refuses
  egui's own checkbox and the other widgets that would draw an unnamed clickable text.
- The release tests' search-panel check fails when a screenshot is missing, and the list-width
  checks first see the image where it must be.

## [0.59.0] - 2026-11-05

### Fixed

- Undo of a move leaves a file alone that another program put where the moved file was, and tells
  so, instead of moving that file back under the old name.
- Undo from the trash no longer puts a photo back where a sidecar of its name has appeared since
  (written by another program, or synced in), which gave the photo that sidecar's keywords and
  left its own in the trash.
- Putting Rename Many right after a crash keeps its plan when a file cannot be looked at (a share
  that answers with an I/O error), instead of deleting the plan while files still have hidden
  names.
- Printing and Open With in the Flatpak stop waiting for a desktop portal that never answers after
  30 minutes, so the window can close.
- An empty or relative `$XDG_RUNTIME_DIR` is ignored, so the remote-control sockets and sidecar
  locks no longer go into `./glimt` of the current folder.
- Renaming a file, moving one file, Save As and Crop no longer look at the disk on the window's
  thread to tell whether a folder was renamed, which could hang the window on a share that stopped
  answering.
- The info panel waits only for the sidecar writes of the shown file before reading it again: a
  long job on other files no longer holds back a plugin's new description, and an image shown
  again while its own save is still queued is read once that save is written.

### Changed

- The release tests run a commit from before 0.58.0 again, and each section starts in the same
  working folder and without the variables an earlier section set.

## [0.58.0] - 2026-11-05

### Fixed

- A video or plugin-decoded file whose thumbnail timed out on a slow share, or failed with an I/O
  error, is tried again later instead of keeping the no-thumbnail icon for good.
- With a screen reader, an image a search hides is read as not among the matches, not as a dash of
  the number of matches. Its place is read in the chosen language.
- A Preferences search for an action that is not built in no longer lists every keyboard shortcut.
- Preferences → Keyboard shortcuts can give an action Ctrl+C or Ctrl+X, which before left the row
  waiting for a key. A key given to Ctrl+X runs, and the keyboard's own Copy key runs Copy.
- With the Pan view open, a delete or a move out of the list no longer makes it read the date of
  every file again.
- Deleting images while the Pan view still reads the days of a large folder no longer starts the
  reading over.
- Deleting or moving other files no longer resets the shown image's zoom and turn, nor saves its
  turn early with Save Orientation on.
- Next on the last image, Previous on the first, a click on the shown image's own row or pane, a
  slideshow of one image, opening the file already shown and turning Random order on or off no
  longer reset the image's zoom, page and turn, or write the turn into the file at once.
- With Compare on, deleting or moving other files no longer throws away the shown image's decode,
  which made it be decoded again.
- With Compare on and a search, a delete or a refresh no longer blanks the compared image until it
  is decoded again.
- A Lightroom catalog sqlite3 cannot read is told by its reason alone, without part of the query.
- Keywords added to many selected files show in the info panel at once. Before, the panel could read
  the shown file before its keywords were written, and a later edit there took them off again.
- After a plugin changes the shown photo (describing it, say), the info panel shows its new
  keywords, comment and alt text, and the screen reader reads them, not only after another photo and
  back. Before, an edit in the panel could save the old ones over the plugin's.
- A plugin that starts a program in the background (an editor, xdg-open) no longer counts as
  running, holding its files, until that program closes.
- A delete, move or rename of files a plugin is still working on waits until the plugin ends, as for
  every other file operation.
- The delete, Rename Many and New Collection dialogs keep naming the files they asked about when the
  list changes while they are open, and New Collection adds those files, not the selection of the
  moment.
- New Folder and Rename Collection act on the folder or collection they asked about, also when a
  script opened another one while the dialog was open.
- A window opened just as another one finished a Rename Many no longer offers to put right renames
  that were already done.
- Printing a contact sheet of slow images (videos, HEIC, RAWs on a share) to a printer is no longer
  cut off as "No answer from the print server".
- Finishing a Rename Many of many files cut short by a crash no longer takes minutes.
- clippy's message for Command::new names host_command for the user's own programs, which
  external::command cannot reach in a Flatpak.
- The release tests fail when NEW does not show a text they click (a renamed label or a build
  without the test hooks), instead of carrying on with a note, and NEW is never built without the
  test hooks.
- Three release checks (a collection moved to the trash, a copy closed twice, a long error) passed
  when their action never ran; each now needs to see the action happen.
- run.sh and the screenshots' run.sh take tests.sh, samples.txt and shots.sh from the commit they
  test, not from the working tree.
- The release tests' kiosk, --lock-settings, Crop and printing checks that expect nothing to happen
  each show in their own section that the keys reach the window.
- The release tests' summary counted no failure of cargo audit, so an audit failing alone ended in
  "0 checks failed".
- The release workflow built the Flatpak in a folder inside the source the manifest copies.
- The weekly run with five million broken inputs skipped two tests that fed them, as their names
  lacked survives_broken; a source test now keeps every such test named so.
- A source test checks that each name in a row of AGENTS.md's code layout is defined in that row's
  file, so a function moved to another module takes its name to that module's row.
- Enter in a text field, such as the toolbar's folder path, no longer saves a crop being chosen.
- Open With and the video player no longer keep a thread and everything the opened application
  prints on its errors for as long as it stays open.
- A video player or Open With program that fails without printing why now shows its exit status,
  where it showed an empty notice.
- A damaged video or HEIC shows ffmpeg's last error line, not up to 64 KB of its errors over the
  image and in Check Images.
- Find Duplicates by dimensions groups camera RAW files by the size of the photo, not of the small
  thumbnail in their header, which put a whole folder of NEFs in one group, and it reads only the
  first part of a RAW where it can; %dimensions% in a print caption shows the photo's size too.
- Save This Frame and Save as PDF suggest a file beside the image, also in a collection, several
  folders or with subfolders, where they suggested one in / or in the top folder.
- Choosing a key in Preferences ends when the Keyboard shortcuts header or Preferences is closed.
  Before, Esc stopped closing Preferences, and a key pressed later in another field became the
  action's key.
- The notice after a keyword is set on or taken off several files is one sentence each language can
  word in its own order, and the EXIF window's title is translated.
- Alt+Right in Two Above Each Other (and Alt+Down in Two Side by Side) no longer goes to the other
  pane as the other arrow does.
- In a build without video, Enter no longer runs Play Video, which did nothing there.
- A kiosk whose quit is held back no longer lets every other action through.
- The info panel names a JPEG XL's own colour profile instead of saying it is taken as sRGB.
- Open With in the Flatpak no longer hangs on a pipe named in a collection or on the command line.
- An animated GIF cut short in a download shows the frames that came, not only its first frame as a
  still.
- An SVG that claims a huge size no longer takes hundreds of megabytes: it is drawn at the size it
  is shown.
- Add to Collection no longer holds up the window while it writes a large collection.
- Esc in a dialog shown over Preferences (a share's login, an interrupted Rename Many, a folder
  delete) closes only that dialog, not Preferences with it.
- In the Flatpak, Undo of a move to the trash finds the host's trash also where the host has its own
  XDG_DATA_HOME.
- A message from work in the background (a wallpaper set, Open With, the video player, a missing
  file dialog) shows at once, not only after the mouse moves.
- A file renamed or moved in a collection, or renamed in place, leaves the search's matches it no
  longer fits and joins those it now fits.
- The EXIF panel, the sort menu, the Types menu, theme and filter names, the CPU and memory levels,
  several Preferences texts, dialogs and notices now show in the chosen language; a test fails on a
  new text left untranslated.

### Changed

- A test checks that the man page has an entry for every start option and remote command.
- A test checks that `full` holds every optional feature and that README's feature table lists each.
- A test checks that the .deb, .rpm, tar.gz, AppImage and Flatpak install the same files.
- CONTRIBUTING.md and the pull request template point at AGENTS.md's checks instead of an incomplete
  copy.
- CI, the release workflow and the release tests no longer install graphics development packages,
  which the build does not need.
- Moving files to the trash has one function, trash::trash, so no caller can skip the Flatpak's
  fallback for a file the portal refuses.
- Opening a file of the folder already shown (File → Open File, a drop, --remote open, Back) goes to
  it at once, without reading the folder, its thumbnails and its EXIF index again.
- The toolbar's Refresh and Show Thumbnails buttons show the same icons as their menu items.
- Temporary files left by a crash are hidden (.glimt-tmp-*), so a file manager no longer shows them.
- Counts and sizes are written as each language writes numbers (1.200 Dateien, 2,3 MB, 1 200 filer),
  no longer in the English form in every translation.
- Move Collection to Trash asks before the collection's file goes to the trash, as Move Folder to
  Trash does.
- The release tests click file rows, the print dialog's page text and the toolbar by their text
  instead of at fixed places.
- Every button, selectable row and radio button is drawn through a menus helper (button,
  icon_button, button_enabled, small_button, selectable, choice, radio, radio_choice) that names it
  for the release tests, and clippy refuses egui's own elsewhere, so the folder list's rows, Check
  Images' broken files and the choices in Preferences, Print and Save As can be clicked by their
  text too.
- A whole selection is set through set_selection, which also tells what follows it: the title, the
  range's end and the size in the status bar.
- Whether Glimt runs in a Flatpak is asked one way, external::in_flatpak, also in a build without
  the portals, and the host's folders one way, config::host_xdg_dir.
- An operation edits the open collection only through collections::edit_told, which keeps the
  plain-list rule and the message for a collection gone.
- Every sidecar is read through xmp::own_sidecar, which skips a link.
- The user's own keys and the animation limit have one setter each, and a source test keeps every
  process-wide copy of a setting written only by its setter.
- Actions that need a file are refused once, at the top of App::run, and a test runs every action in
  an empty folder.
- A decoder made directly is decoded only through decode::from_decoder, after the size limit, and
  clippy refuses the image crate's own from_decoder.
- A panic in a worker is caught in one place, threads::caught, and a source test refuses a second
  way.
- SVG has a module of its own (svg.rs), with its limits and their tests.
- The release tests start each section clean (section()): no stubs or homes left by a section
  before, whichever part run.sh starts it in.

## [0.57.0] - 2026-11-05

### Fixed

These come from the review on the unreleased branch `readability-0.53`, each ported to the
layout of 0.56: the fixes where a file, a sidecar, a mark or a setting could be lost or end up
on the wrong file.

- Save As over a file no longer loses that file's sidecar when the image cannot be written, for
  example on a full disk.
- Save As or Save This Frame over a file whose sidecar cannot be removed leaves that file as it
  was, no longer with the copy's pixels under its old keywords and stars.
- Save As and Crop give the copy the marks and stars of the original, matching the sidecar it
  gets, as Copy does.
- Save As refuses to save over another name (a hard link) of the image itself, as it refuses the
  image's own name.
- Save As to JPEG of an image with more than 64 KB of embedded XMP (a long Photoshop or darktable
  history) makes the copy without that XMP instead of failing.
- Undo of a delete puts back every file it can when one of them is no longer in the trash or its
  name was taken, instead of none, and says how many came back.
- An Undo of a move to the trash that was refused (a new file had taken a name) or stopped partway
  no longer throws away the stars, marks and collection places of the files not put back; Ctrl+Z
  tries them again. Those never replace the Undo of a delete made while it ran.
- Undo of a move to the trash no longer leaves a restored photo's sidecar in the trash when a
  later file cannot be put back.
- Undo of a move to the trash finds a file whose name is not UTF-8, such as one from an old
  Latin-1 archive.
- Undo of a rename no longer crashes Glimt when an empty folder was opened after the rename.
- With Save Orientation on, a turn of the image shown when Glimt closes is saved, also one made
  after the first close while Glimt waits for file operations.
- An own key that this build cannot read, written by a newer Glimt, is no longer lost when keys
  are changed in Preferences, nor one for an action this build does not have.
- Renaming a file to the same name in other letter case (IMG_0001.JPG to img_0001.jpg) works on a
  camera card (FAT, exFAT), where Glimt said the name existed already. A rename onto another name
  of the same file (a hard link) that differs by more than letter case is refused, so that name
  stays.
- A delete tells of a sidecar it could not remove with its photo, instead of leaving it behind
  without a word.
- A sidecar that is a link pointing nowhere goes with its photo when it is renamed, as it does when
  the photo is moved or deleted, and such a link at a new name counts as taken.
- A file renamed, moved or deleted in Glimt takes its thumbnail, size, date, Check Images' mark and
  exif: index entry with it: a file given its name afterwards (Rename Many swapping two names, a
  rename to the name of one deleted) showed the old file's thumbnail and matched searches by the
  old file's EXIF.
- A copy is held back while Rename Many, a move or a delete is still working on its files, and
  says to try again: it could copy one photo with another photo's sidecar while Rename Many
  swapped their names. A copy now holds its own files too while it runs, so a turn of one of them
  is not saved, and a rename or a delete of them waits, until the copy is done.
- A collection opened while another one's sort was still being read keeps its own order: the sort
  reached it and rewrote its file in that order.
- The describe example plugin keeps the keywords and description an image holds in its own XMP: a
  new sidecar starts with them.

## [0.56.0] - 2026-11-04

### Security

These come from a review on the branch `readability-0.53`, which was never released. Each is
ported to the layout of 0.55.

- A sidecar that is a link is no longer read: a downloaded photo.jpg.xmp pointing at another XMP
  file of yours showed that file's keywords, comment and alt text for the photo in the info
  panel and found the photo by them in the search.
- Save As and Save This Frame over a file that is a link replace the link, no longer the file it
  points to.
- Print to File over a link, such as one in a downloaded folder, replaces the link and no longer
  writes the PDF over the file it points to.
- A JPEG larger than 512 MB (a sparse file in a download), whatever its name says, is refused,
  not read whole into memory by the decoder until Glimt is stopped. A large TIFF or PNG, which is
  read by seeking, still opens (issue #48).
- A JPEG XL file is decoded within a memory limit of 2 GB, enough for a camera's photo, where
  jxl-oxide had none.
- A crafted image whose EXIF names one large part from many text fields can no longer make the
  info panel or a print caption take gigabytes and crash Glimt: each field's text is read up to 4
  KB.
- Plugins and decoders are no longer read from the current folder when an XDG data variable is
  empty or holds a relative path.
- An SVG's linked picture is decoded from the bytes Glimt's limits checked; usvg read the file a
  second time, so a file swapped in between got past the limits (issue #38).
- The example plugins (Describe and Read Aloud) leave a sidecar that is a link alone, as Glimt
  does (issue #46).

### Fixed

- A delete no longer takes a link whose target is gone for a file it deleted, which removed the
  link's own sidecar and its entry in the collection when the delete had failed (issue #35).
- A permanent delete takes the photo's sidecar along also when the sidecar is a link that points
  nowhere, instead of leaving it behind under the name.
- The release tests no longer stop for hours when a window cannot start: every `--remote` call
  ends after 30 seconds, and Xvfb runs with `-noreset`, so a window started just as the last one
  closed is not refused. A check shows a lossy 24 MP JPEG XL within its new memory limit.

## [0.55.0] - 2026-11-04

### Changed

- Every part of the window keeps its state to itself now; Glimt itself works as before. What
  is open (`Folder`: the folder or collection, its listing, the way back, the login to a
  share) and the list with everything that holds a place in it (`List`: the selection, the
  decoded images, the panes, a drag, the search matches) have private fields, as do the
  desktop's look, Open With, the remote control listener, Check Images and the Lightroom
  import. The windows of pan view, Find Duplicates, Save As and Print, whose fields were
  private already, are now held to it by the test too. The rest of the program changes
  them through methods named for what happens, such as `list.select_one(i)`,
  `list.places_changed()` or `folder.relist_later()`. The test that keeps a part's fields
  private covers all of them.

## [0.54.0] - 2026-11-04

### Changed

- The window's parts keep their state to themselves; Glimt itself works as before. Each of
  the 14 parts of `App` (the slideshow, the zoom, the file operations, the search, the
  dialogs …) has private fields, and the rest of the program calls methods named for what
  happens, such as `slideshow.toggle_pause()` or `zoom.fit()`. A rule that belongs to a part,
  such as when the selection's size is worked out or what the kiosk allows, is now in that
  part. What belongs to the image shown (`Viewing`) moved to `viewer/view.rs`, beside the code
  that uses it. A new test fails when a part's field is made public again.
- The comments of the fourteen files with the most in the older clipped style are rewritten
  in plain sentences, with "because", "when" and "so" written out. Six doc comments that stood
  above the wrong item are back above their own. AGENTS.md lists where the older style is
  left.
- The layout test of imports no longer counts a commented-out `#[macro_export]`.

## [0.53.0] - 2026-11-03

### Changed

- The source is in folders by what it does; Glimt itself works as before. `src/` holds only
  `main.rs`, `cli.rs` and eight folders, in the order a reader meets the program: `model/`
  (what is open), `viewer/` (the image area), `ui/` (the window around it), `features/`,
  `images/` (from file to pixels and back), `metadata/`, `files/` (how files change on disk)
  and `support/`. AGENTS.md lists the modules folder by folder.
- `main.rs` is down from about 1,200 lines to 560. The command line is in `cli.rs`, the list of
  files in `model/list.rs`, the trash in `files/trash.rs`, the safe writes and renames in
  `files/file_io.rs`, `--back-up` in `files/backup.rs`, and the test helpers in modules of
  their own.
- A new test keeps the layout: a module file directly in `src/`, or a folder's file with more
  than its `mod` lines, fails it.

## [0.52.0] - 2026-11-02

### Changed

- The source reads more like a reader expects, and stays that way; Glimt itself works as
  before. The window's state, 170 fields side by side in `App`, is in structs of the modules
  that use it (`self.slideshow`, `self.folder`, `self.work`, `self.thumbs` …), each with its
  own constructor. Every file has its items in one order (imports, constants, types, the
  `App` block, functions, tests), tests sit beside the code they test, and functions over 120
  lines are split by what their parts do. Imports name the module that defines them, and three
  modules have names that say what they hold: `listing.rs`, `xmp.rs` and `decoder_plugins.rs`.
- Tests in `src/source_rules.rs` keep the layout AGENTS.md describes: a file out of order, a
  test in main.rs that belongs elsewhere, a field more in `App`, a function too long, an
  import through main.rs, a module missing from AGENTS.md or a comment too wide fails them,
  so the layout cannot drift back unnoticed. They read the code with comments and strings
  blanked, so neither is taken for code.

## [0.51.0] - 2026-11-02

### Changed

- The source is organised for whoever reads it next; Glimt itself works as before. `main.rs`,
  a third of the code at 11,600 lines, is down to about 3,100: the window's parts are each in
  a module of their own (the image area, the file list, menus, dialogs, the info panel,
  folders, the selection, the slideshow, Check Images and more), and helpers for text and
  threads are in `format.rs` and `threads.rs`. Every module names what it uses instead of
  `use crate::*`, two tuples of five and six fields became structs with named fields, and long
  comments are wrapped. AGENTS.md lists the modules.

## [0.50.0] - 2026-11-01

### Changed

- The Flatpak is fit for Flathub: Glimt's own programs (the file dialog, the trash, ffmpeg,
  sqlite3) are the runtime's, in the sandbox, and go through the desktop portals there, so the
  host needs none of them installed. **Plugins, decoder plugins, a video player of your own, the
  applications listed in Open With, and network shares (smb://, sftp://) run on the host, which
  the Flatpak now reaches only after**
  `flatpak override --user --talk-name=org.freedesktop.Flatpak io.github.thornbux.Glimt`;
  until then they say so.
- In the Flatpak, File → Print offers the System print dialog, the desktop's own, which picks
  the printer; full screen keeps the screen saver off through the inhibit portal; and without
  the host permission, Open With → Choose Application… shows the desktop's application chooser.
- In the Flatpak a read-only file, which the trash portal refuses, goes into the trash by hand,
  as the trash spec says, and Undo puts it back.
- GNOME's Large Text is read from the desktop portal, as the dark style already was, instead of
  from gsettings.

### Added

- `tools/flathub-manifest.py` writes the Flathub repository's manifest and crates for a release.
- An optional feature `portals` (in `full`) for the portals that pass a file or wait for a
  dialog.

## [0.49.0] - 2026-11-01

### Added

- A `.*` button beside the search field switches between fuzzy search and regular expressions,
  as the setting in Preferences → File List does. It is lit while regular expressions are on,
  and the Case checkbox shows beside it then.

### Fixed

- The hint text in the empty search field is shown in the chosen language; it was English in all.
- An ICO with more than 256 sizes shows its best size first, and each size as a page; one past
  the 256th was left out.
- A background job split over several cores can no longer put results on the wrong images if
  one of its parts fails: it stops instead.

## [0.48.0] - 2026-11-01

### Added

- Every size of an ICO file is shown, as pages: the largest first, as before, and Ctrl+Page
  Down and Ctrl+Page Up go to the next and previous size. Save This Frame, Export Frames, Crop,
  Save As and Copy Image take the size shown.
- A Code of Conduct (Contributor Covenant) for the project.

### Changed

- Find Duplicates by similarity groups the images on all cores, and compares fewer pairs:
  100,000 images in 4–10 s instead of 25–86 s, with the same groups. The progress bar now also
  counts the grouping, where it stood still before.
- Deleting files for good goes in chunks of 100, as moving them to the trash does, instead of
  taking the sidecar locks for each file on its own.
- The Flatpak builds without the network, from the crates listed in
  `flatpak/cargo-sources.json`, as Flathub requires.

### Fixed

- In full screen, Glimt no longer redraws the window every half second while only the shown
  image is being decoded.

## [0.47.0] - 2026-10-31

### Fixed

- In a full-screen slideshow the busy pointer no longer flashes up at each image not preloaded:
  the shown image being decoded no longer keeps a still pointer from hiding.
- In full screen the pointer hides when work that kept it ends, even if nothing else redraws
  the window; it could stay on the screen until the mouse moved.
- The Preferences search finds the preload estimate under Memory and CPU ("Up to ≈ … MB, each
  image at most …").

## [0.46.0] - 2026-10-31

### Changed

- New Folder makes the folder in the background: on a share that stopped answering the window
  no longer freezes until it is made. Opening a path is the last of these left in the window.
- A delete holds the sidecars of one chunk of files at a time, not of every file for the whole
  job, so a keyword saved in another window meanwhile waits for one chunk, not thousands.

### Fixed

- Undo of a move to the trash takes the move's own file, not another file of the same name
  trashed in the two seconds before the move.
- Rename Many keeps its plan on the disk once a swap's files are all under hidden names: after a
  power cut that lost every count of a finished swap, the next start took it for not begun, and
  finishing it would have swapped the files back.
- A `--remote` command that connected just as Glimt closed is answered too; it could get an
  empty answer, which `select` reads as "all found".
- Two threads of one Glimt never hold one sidecar at once, also when the lock file in the
  runtime folder could be made for one of them and not the other.

## [0.45.0] - 2026-10-31

### Added

- In full screen the pointer hides when the mouse has been still for two seconds, and comes
  back when it moves; while work goes on (the folder read or sorted again, as after a
  slideshow, or a file job) it stays, as the busy pointer, and so it does while a window or
  menu is open. Preferences → Image turns it off.
- A search field at the top of Preferences: only the sections with the words typed show, in
  English or in the language shown, and Keyboard shortcuts only the actions it finds.

## [0.44.0] - 2026-10-31

### Security

- A Lightroom catalog whose tables Glimt reads include a virtual table or a view is refused
  before anything is read from it: sqlite3's safe mode lets a virtual table through, and one
  such as zipfile reads any file it is given into the import.
- Undo of a move to the trash passes over an entry dated in the future: a trash folder on a
  memory stick from someone else could hold one of the same name, which came back instead of
  your file (yours stayed in the trash).

### Fixed

- A keyword or star saved while its photo is moved, renamed or deleted (or moved back by Undo)
  no longer leaves a sidecar under the old name, which a later file of that name would take
  over: the operation waits for the write, and a write that waited finds the photo gone.
- Putting back a Rename Many cut short by a power cut puts every file back: the count of the last
  steps done can be lost then, and a photo was left under a hidden temporary name. The steps
  done are now found by the names too.
- glimt --remote select sent just as Glimt closes is answered (none of its paths selected), not
  left with an empty answer that reads as all found: closing waits for each client still
  connected, up to a second, and answers what it sends.
- Rename Folder runs in the background: a folder on a network share that stopped answering no
  longer holds the window until the share comes back.
- Importing a Lightroom catalog works for a user whose sqliterc changes sqlite3's output (such
  as .mode json): sqlite3 is started without it.
- A very long strip (10000×5) is sharp again after the window grows: since 0.43.2 it was only
  decoded again when its short side grew by more than a pixel too.
- The Help Manual can be made narrow: the tables' long texts wrap to the window's width, where
  before the widest row of Differences from Geeqie set the window's least width.

## [0.43.2] - 2026-10-31

### Fixed

- A photo in a window of some sizes is no longer decoded again and again, using every core and
  showing its thumbnail with no size or zoom in the status bar: on a HiDPI screen a 4000×2657
  JPEG came out two pixels narrower than the scale shown, which counted as too small. Full
  screen and back stopped it.

## [0.43.1] - 2026-10-30

### Security

- A sidecar that is a link (photo.jpg.xmp pointing at another of your files, such as a private
  key, in a downloaded folder) is no longer copied through by Crop, Save As, Save This Frame, Copy
  or a move to another disk: the copy gets no sidecar, and a move takes the link as itself.
- An SVG whose entities would grow to gigabytes (100 KB of text can) is refused instead of using
  up the memory, which ended Glimt each time its folder was opened; also inside another SVG.

### Fixed

- A rotation is not saved while Rename Many or a move is still working on the photo, where it
  could be saved over another photo that took its name; Glimt says so instead.
- Sort by name puts a collection in name order with Case on, the default: it kept the collection's
  own order.
- Refresh (F5) in a folder that has not changed shows the image again, also one an editor saved
  under its own name: it asked for nothing, and the busy pointer turned until the next image.

## [0.43.0] - 2026-10-30

### Added

- Edit → Plugins has Stop for a plugin that is still running, such as a script that hangs: it ends
  the plugin and what it started, and its runs on further files are not made.

### Changed

- The setting that saves thumbnails, the manual and the README say that saved thumbnails are small
  copies of the pictures, which stay readable after the photos are on an encrypted volume or a
  stick taken away.

### Fixed

- A GPS position stored as degrees alone, one value where the standard has three, is shown in the
  EXIF panel instead of no GPS at all.
- Two Glimts with the same process ID on two computers sharing a home folder, or in two
  containers, never use the same temporary file when they save at the same moment.
- A glimt --remote select that waits for a folder to be read is answered for that folder: another
  script's command sent after it, such as open, waits its turn. At most 64 commands wait; one more
  is told to try again.

### Security

- Remote control is used only in the user's own runtime folder: where XDG_RUNTIME_DIR is set to a
  folder others can write, another user could otherwise have answered glimt --remote. A command is
  read no further than the largest select.
- A network address that begins with - is refused before it reaches gio, which would read it as an
  option such as unmount or eject.

## [0.42.2] - 2026-10-30

### Security

- A password written into a network address (smb://user:secret@nas/share) is no longer put on
  gio's command line, where every user of the computer could read it in the process list, nor
  shown in Connecting to…: it is given to gio when gio asks for it.

## [0.42.1] - 2026-10-30

### Security

- A sidecar (photo.jpg.xmp) that is a link is no longer written through: a downloaded folder could
  point it at another XMP file of yours, which adding a keyword, a comment or stars then
  rewrote. Glimt now says the sidecar is a link and leaves both alone.
- File → Import Lightroom Catalog reads a catalog with sqlite3's safe mode, which refuses the
  functions that write or read other files: on sqlite3 older than 3.30 (RHEL 8 has 3.26), a
  catalog with a view in the place of a table could write files when it was read. Importing now
  needs sqlite3 3.37 or newer, and says so on an older one.
- Undo after a move to the trash reads a trash folder at the top of a disk (.Trash-1000,
  .Trash/1000) only when it is your own folder, as the trash specification asks: another user who
  can write on that disk could otherwise have Undo put their file in the place of yours.
- A copied file no longer keeps a set-user-ID or set-group-ID bit, as cp does: a program another
  user had made so could be copied into one that runs as you.

## [0.42.0] - 2026-10-29

### Added

- A window title of your own in Preferences → Window: a template of %name%, %path%, %folder% and
  %app%, as the full screen information has. Left empty, the title is as before.
- Window → Set Window Title… gives this window a title of its own, as a template, until it closes;
  left empty, the one in Preferences again.
- glimt --remote title TEXT gives a window a title of its own from a script, and title alone the
  one in Preferences again.

### Changed

- Every file operation is held to one contract in the tests: run on a folder with sidecars, stars
  and a collection, it must bring them along and wait while other work changes its files; a new
  operation fails the tests until it joins.

### Fixed

- A random slideshow with the images in subfolders no longer ends at once when started on the last
  image without Repeat: it now waits for its shuffled list.
- A mark or star that could not be saved (a full disk) no longer stays shown in the window as if
  it were saved.
- A random slideshow with the images in subfolders and without Repeat shows every image: it
  started its round where the shown image had landed in the shuffled list and ended after the
  images behind it.
- A random slideshow of a collection with "Include the images in subfolders" on for the
  slideshow plays in random order: it played the collection in its own order.
- The size of the selected files in the status bar no longer stays on calculating until the
  pointer moves.
- With hundreds of thousands of files marked, each mark or star key after the first no longer
  reads the whole marks file again: the window takes what it wrote itself.
- In a large folder sorted by EXIF date, giving an image keywords, stars or alt text no longer
  reads every file's EXIF again: the folder read again keeps its order when no name is new.
- Full screen no longer waits for the screen saver inhibitor to be looked for: in the Flatpak that
  asked the host on every F.
- A collection shown while one of its images is renamed or moved keeps the image, with auto
  refresh on: a refresh that started just before the rename was reported brought the old name
  back, which dropped the image from the list, and a later move of it no longer changed the
  collection's file.
- Large folders stay quick in four more places: a search sums the size of its matches once typing
  pauses, not at each letter, and an exif: search looks through the index in parallel; Shift+Up or
  Down changes only the rows between the old and new end of the selection; a delete no longer
  looks at every name in the list and every mark for each file; the folder tree draws only the
  rows on screen, opened at the folder shown.
- Two glimt --remote select sent while a folder is still being read both get their answer, in the
  order sent: the second took the first one's place, and the first script got no answer, which it
  read as every file found.
- Editing a collection that Geeqie wrote keeps Geeqie's own lines (its #geometry and comments):
  they were dropped the first time Glimt took an image out or put them in order.
- Crop, Save As, Save Frame and Export Frames keep a file name that is not UTF-8 (a Latin-1
  café.jpg) as it is in the new file's name, instead of a replacement character.
- A file with a long name (over about 230 bytes) can be saved turned and given keywords, stars and
  comments: the temporary file was named after it with more added, past the limit of 255 bytes.
- An EXIF field that says it has no values, or fewer than are read, shows nothing instead of a
  number made of the bytes beside it (an aperture of count 0, a GPS position with one value).
- The status bar's Renaming and the message when the keyword tree cannot be saved are in every
  language; three texts no longer shown anywhere are gone from the translations.
- Stars and marks set in another Glimt window follow the files this window moves or renames, and
  go with those it deletes, also while a move started in this window is still running: this window
  decided from its own copy of them, which did not have them yet.

## [0.41.1] - 2026-10-28

### Fixed

- A playlist opened by its name in its own folder (glimt show.m3u) shows its images: its entries
  were joined to an empty folder name and every one was left out. A collection or list opened by a
  relative name is kept in Open Recent and as the last folder by its full path, so another window
  opens that file and not one of the same name where it was started.

## [0.41.0] - 2026-10-26

### Fixed

- Save This Frame refuses to save over the animation it comes from: a still took its place, and
  since this version its sidecar, marks and stars would have gone with it.
- Save As or Save This Frame over a file in the list shows the new image, not the old one's
  thumbnail and pixels, and the old one's marks and stars go, as its sidecar did.
- An exif: search finds files renamed, moved or copied into the folder, new ones a refresh
  brought, and those of subfolders once Include Subfolders is on: the index never read their
  names, so no search found them.
- Undo, Save As, Crop and moving a collection to the trash wait while other work changes the same
  files, as Copy, Move and Delete do: an Undo could run in the middle of a Rename Many, and a
  delete in the middle of an Undo. An Undo held back stays to be done.
- Asking the desktop for its colour profile, dark style and text size, the Open With list's names
  and whether a program is installed all end after 30 seconds: each could wait for good.
- A --remote command sent as another window takes the focus goes to that window: the file naming
  it was emptied before it was written, and the command went to any window.
- Save as Theme writes the theme whole or not at all: a full disk left half a theme, whose name
  was then taken.
- Open Recent keeps the folders two windows open at the same moment, and never writes over a list
  it cannot read.
- Save This Frame over another file leaves that file's sidecar behind: the frame showed its
  keywords.
- Select → Copy Image copies the image as it is shown: turned by hand, and the page of a multi-
  page TIFF shown. It copied it unturned and its first page.
- Deleting or moving to the trash on a share that stopped answering ends with an error after two
  minutes, instead of running for good with Stop unable to end it: gio trash had no time limit.

### Changed

- What belongs to the image shown (its page, frame, turn not saved yet and crop) is kept together
  and made anew when another image is shown, so nothing of one image can stay for the next.
- Every file the windows share (the settings, marks and stars, the keyword tree, the sort
  manager's folders, the recent list) is read, changed and written in one function, under its
  lock, never over a file it cannot read; clippy refuses the lock anywhere else.
- What happened to files on disk is told in one report, and one place brings along everything that
  follows a file (marks, the collection, a turn not saved, decoded images, thumbnails, details,
  the exif: index); a separate channel for files a plugin edited is gone.
- Every file operation names the files it changes when it starts, and the check for other work on
  them is made there, by the job or the background work itself, so no operation can leave it out.
- The window's state can be made in a unit test without a window (App::with, tests::app_on), so
  the logic behind the list, the selection and file operations is tested in milliseconds instead
  of only through the release tests' virtual display.
- Reading a file whole, writing, renaming, copying and starting or waiting for a program each go
  through one function, and clippy refuses the raw calls everywhere else (clippy.toml), so the
  next feature cannot leave them out; the few places that must do otherwise say why. Every program
  Glimt waits for is stopped the same way.

## [0.40.1] - 2026-10-25

### Fixed

- Answering the repair of a cut-short Rename Many in a second window as well no longer moves marks
  and collection entries a second time (a swap's marks swapped back, a renamed file's lost), nor
  can it do the steps again on a plan the first window had just put right.
- Crop and Save As on page 2 or later of a multi-page TIFF save that page, not the first.
- Crop ends when its image is no longer the one shown (deleted or renamed meanwhile, the folder
  read again, another turn or page): Enter saved the part chosen from the next image.
- Save As over another file gives the copy its own sidecar, or none when saved without metadata:
  the replaced file's keywords, comment and stars stayed on it. A crop never takes a sidecar left
  at its name.
- A crop saved shares only what was kept: the camera's EXIF thumbnail of the whole frame stayed
  inside the copy, unlinked but readable by any tool that looks for a JPEG in it. The same holds
  for an image saved turned.
- Undo of a large move to the trash, and deleting many images from a large collection, no longer
  take minutes (each file was looked for through the whole trash or the whole collection), with
  closing waiting for them.
- Undo of a move to the trash gives the files their marks and stars back, and their places in the
  collection shown; both were gone for good.
- Undo of a move to the trash works on USB disks and shares without one-step renames (FAT, NTFS
  and exFAT through FUSE): it failed there every time.
- Undo of a move to the trash puts back what that move put there and nothing more: not an older
  sidecar of the same name from the trash, which belonged to another file and brought its keywords
  and stars along.
- A folder that came with a download cannot take Glimt down any more: a sidecar linked to
  /dev/zero or a pipe in its place, a large HEIC or AVIF without EXIF, or a keyword of a million
  '&' filled memory, blocked a thread for good or took hours. Every file is now read whole only if
  it is a file and of 512 MB at most, and a test holds every read in the code to that.
- A print to a printer longer than two minutes is printed: lp was ended two minutes after it
  started, while the PDF was still being made for it; now only after two minutes in which it takes
  nothing.
- HEIC, AVIF and video frames show at once when Glimt was started from a terminal: ffmpeg was
  handed the terminal for its input, stopped itself there, and each file waited 30 seconds for
  nothing.

### Changed

- Glimt renames in one way: one step where the file system can, else a link and an unlink, else a
  rename after looking; moves, copies, new files, folders, collections and Undo all use it.
- Every program Glimt may stop starts with the same safe defaults (a process group of its own, no
  terminal for its input, its output and errors read), and is stopped the same way, TERM and then
  KILL, also by the watchdog of lp and gio mount, which in a Flatpak could not reach the program
  on the host.

## [0.40.0] - 2026-10-22

### Added

- The .deb and .rpm install the example plugins and decoders in
  /usr/share/doc/glimt/examples, and the tar.gz has them in examples/, ready to copy to
  ~/.local/share/glimt/plugins or decoders.
- Edit → Undo (Ctrl+Z): the last files or folder moved to the trash come back from it, the last
  files moved go back, and the last renamed get their old names. Never over a file that has
  taken the name since; one step, in the window that did it.
- File → Set as Wallpaper: the shown image as the desktop's background, through the desktop
  portal (GNOME and KDE, also from the Flatpak), which keeps a copy of its own.
- File → Open Recent: the last ten folders and collections opened, shared by the windows, with
  Clear Recent. Kept in ~/.local/state/glimt/recent; Preferences → Keep a list of recent
  folders, when off, keeps none and deletes the one there.
- A checkerboard behind transparent images (Preferences → Checkerboard behind transparent
  images, off by default), so black on transparent is seen on the black background; opaque
  images look as before.
- Edit → Crop… (Shift+C): drag over the image to choose a part, and Enter saves it as a new
  file beside the image (NAME-cropped), as the view shows it; the image itself is never
  changed. JPEG at the quality set in Preferences (92 by default), PNG and WebP as they were,
  other formats as PNG, with the EXIF, XMP and sidecar.
- File → Save As… (Ctrl+Shift+S): the shown image saved again as JPEG, PNG or WebP (lossless
  or lossy), at its size or smaller (longest side or percent), at a quality of your choice,
  and if asked without EXIF and GPS, XMP and sidecar; never over the image itself.
- The interface in Danish, Dutch, Finnish, French, German, Icelandic, Italian, Polish, Spanish
  and Swedish too, by the system's language or chosen in Preferences; nouns after a number take
  each language's form (Polish's three, Icelandic's 21 as one, French's 0 as one).

## [0.39.0] - 2026-10-21

### Fixed

- A program installed while Glimt runs (zenity, sqlite3, ffmpeg) is found without a restart: only
  a program that is there is remembered, one that is not is asked for again.
- glimt --remote open of a folder or file whose name ends in a space opens it as named, instead of
  a trimmed name that is not there.
- Escape closes the Check Images window, as it closes the pan view; a check still running stops.

### Changed

- egui and eframe 0.37 (from 0.36.2), with accesskit 0.25: the same look and keys; the names in
  keys= are unchanged, as the test pins them. The arrow after Sort by and All types in the status
  bar and the arrow keys of the Keyboard Map are from the fonts Glimt ships, as egui no longer
  bundles the emoji fonts that drew them; a test holds every sign of the UI text to those fonts.
- The release tests click menu items, buttons and choices by their text (a test-hooks build's
  glimt --remote where LABEL), not by screen coordinates, so a change to the look no longer breaks
  them.
- The file list and everything indexed into it (the shown image, selection, panes, decoded slots,
  search matches, drags) are one List, made anew when the list is read again: nothing indexed can
  outlive its list, whatever is added later; what follows a file is carried over by name in one
  place.
- Every receiver of a background thread's answer is a Receiving, whose only ways to read tell once
  when the thread is gone and forget it, so no new receiver can leave the window waiting for a
  thread that broke.
- The manual (Help → Help Manual, and the user guide on the website) is in short paragraphs and
  lists instead of one block of text per chapter; every fact and key as before.
- The rule that a file which is there but cannot be read is never written over (the settings,
  marks, the keyword tree, the sort manager's folders, a sidecar) is one function, where each had
  its own copy.

## [0.38.5] - 2026-10-20

### Changed

- Preferences is in ten sections, each with a heading and an icon: Look, Keyboard, Image,
  Slideshow, File list, Deleting, Colour management, Memory and CPU, Video, Start and system; the
  settings are grouped by what they are about instead of one long list.
- A plugin's edits and a repair's renames ask for the folder to be read again by name (relist) in
  the one report every file operation sends, instead of posing as a failed delete.
- What holds places in the file list is let go in one place (list_changed) when the list is read
  again or files are taken out, the selection is restored by name in one place, the thumbnails'
  look change in one, and the folder watcher ends with the old list in one, instead of the same
  lines written by hand in two or three places each.

### Fixed

- The rating set in a sidecar, the keywords set in one, the info and print template, ffprobe's
  sizes, the desktop's theme answers, colord's device list and plugin desktop files are fed broken
  input in every test run, as the other parsers are.
- A plugin, Open With or Play Video program's output is not kept in memory while it runs (a
  converter writing a 2 GB file to its output would be), only its errors.
- A Rename Many that could not put every name back and could keep no plan for the next start (no
  state folder, a full disk) says where the files are, instead of promising a repair that cannot
  come.
- The orientations that turn an image a quarter, the test for a JPEG by name and which files
  another program reads are each written once, where they were in three, five and two places that
  had to change together.
- A PDF printed to a file and a new thumbnail are written through the one write-beside-and-rename
  every file Glimt writes goes through, instead of two copies of it; a later change to that one
  reaches them too.
- Open Several Folders after a file of a type the Types menu leaves out (a RAW with RAW off, a
  video with videos off) lists by the menu again, instead of keeping that type listed for the
  folders too.
- With --lock-settings (a kiosk, a shared machine) a change to the keyword tree lasts for the
  session only, as the other settings do, instead of being written to the tree file.
- Renaming a folder or a collection, and a new collection's file, never land over one of that name
  made by another window or program between the look and the rename (RENAME_NOREPLACE, as a moved
  file); one rule for all three.
- A file that breaks the EXIF reader costs only itself in the exif: index, instead of its whole
  share of the folder (1/N of the files) silently left out of every exif: search.
- Check Images and sorting RAW files by EXIF date read a file through the usual size limit, so a
  file that claims gigabytes (a sparse or damaged one) is refused instead of read whole.
- Asking gio for a share's local path before mounting it, the Open With list (gio info and gio
  mime) and lpstat have the usual time limit, and lp is ended after two minutes without an answer,
  instead of Connecting…, an Open With list at … or the busy pointer for ever while a server does
  not answer; the mount's own watchdog is the one every such program uses.
- A folder listing, the selection's size or the subfolders whose thread broke no longer leave the
  busy pointer, Reading folder…, auto refresh or a waiting --remote select stuck for the window's
  life: told once, and nothing waits; and the Pan view stops reading an old list's days when the
  folder or its order changes, instead of starting the new ones only after every old file was
  read.
- A layout's other panes keep their files when the folder is read again (auto refresh, another
  sort order, a file added), as the shown image does, instead of keeping their places in the list,
  which are other files' then: a slideshow one pane at a time no longer shows another image in a
  pane after a refresh.
- A Rename Many cut short by a crash and finished at the next start tells marks, stars and
  collections about the renames, so they follow the files as after a finished Rename Many; and the
  list is read again when the steps are done, not before.
- Keywords, a comment or the alt text typed in the panel are written as a sidecar job like every
  other sidecar write, so Move, Rename and Delete of that image wait until they have landed,
  instead of the new keywords being left under the old name while the photo moves without them.
- Rename and Rename Many run as a job like every other writer: closing waits for them (since
  0.38.2 the window could close in the middle of a batch, and the next start said it was a crash),
  the status bar counts them and Stop puts the names done so far back; and Copy, Move, Delete,
  Rename Folder, Move Folder to Trash and plugins wait while a Rename Many runs, as a step would
  find its file gone and the undo could not put the others back.
- HEIC, AVIF and video frames are decoded no larger than the view (ffmpeg scales them), with the
  real size from ffprobe for the zoom and the status bar, instead of a whole 48 MP frame for each
  image shown or preloaded; the print and thumbnails report their real size too.
- A settings file with a byte that is not UTF-8 (a path in another encoding) is saved again like
  any other, instead of every later save being refused with "cannot be read".


## [0.38.4] - 2026-10-20

### Added

- An icon before every item of the menus and submenus, from the Phosphor set the toolbar uses.
- glimt --remote slideshow, random and fullscreen take on or off, so a script sets a state instead
  of flipping whatever the window was in; without the word they go to the other, as before.

### Changed

- The settings that are one of a few are written by name (fit_mode=width, fade=long,
  histogram=rgb, thumb_size=large, toolbar_icons=large, view_filter=inverted, cpu_use=full), so
  that a longer list in a later version cannot change what a saved number means; the numbers of
  before are still read.
- The size an image is decoded to goes with its decode job (the view's box, turned with the shown
  image when that is turned by hand, at least the projector's), instead of one shared box set in
  one frame and read in the next; neighbours of a turned image are decoded at their own size at
  once.
- A move or copy reports its moved files and the gone ones in one message, so their marks follow
  before the gone ones are forgotten whatever the timing; nothing depends on two messages' order
  any more.
- A rename step is done, undone and put right after a crash by one and the same code
  (journal::step), so a case fixed for one of them holds for the others.
- Closing waits for everything being written through one count held by every writer (file jobs, a
  turned image, a print, keywords, the settings), instead of a list of counters a new writer had
  to be added to; a third close ends at once without waiting for anything.

### Fixed

- The Pan view shows the days read so far while a large folder is still being read, every half
  second, instead of nothing until every date is known; Escape closes it.
- Include Subfolders is kept across starts, as the other View toggles are, now that a large tree
  shows its top folders at once; since 0.38.0 the saved setting was turned off at every start.
- Release tests of daily use: the zoom and fit keys, the wheel and a drag, Open With (the default
  application and the list), the clipboard read back, and the Norwegian interface in a real
  window; closing is waited for instead of a fixed second, and the first image before the keys.
- A plugin that is an editor no longer keeps the busy pointer on for as long as it stays open: a
  plugin runs without it, as Open With does; its failure is still told.
- A kiosk always listens for --remote quit, also with remote control turned off in the settings;
  where it cannot (no $XDG_RUNTIME_DIR), it says so and Ctrl+Q closes it, instead of a kiosk
  nothing but kill ends.
- glimt --remote open takes one path: two words are refused as two paths (exit 2), instead of
  being joined into the name of a file that is not there.
- A PDF printed to a file and a new thumbnail are written like every other file Glimt writes:
  never through a link planted at the temporary file's name, and a PDF that was a link stays one.
- Mounting a share that never answers (a NAS asleep, a VPN down) gives up after a minute and says
  so, and reading a Lightroom catalog has the usual time limit, instead of Connecting… and the
  busy pointer for ever.
- A damaged GIF, animated WebP or APNG whose frame header claims gigabytes is refused, instead of
  a failed allocation ending Glimt at once; damaged JPEG, TIFF, PNG, WebP, HEIC, colour profile
  and marks files are fed to their readers in every test run too.
- Renaming a collection waits for an edit of it under way in another window, so the edit lands in
  the renamed file instead of in a new file of the old name.
- glimt --remote select or current sent while the window is still reading a large folder, or has a
  dialog open, comes back as no answer (exit 1) once the time is up, never as an empty answer with
  exit 0 that a script takes for every file selected; and one client waiting holds up no other.
- The print dialog's preview shows a photo with its own colour profile in the print's colours, as
  the page will have them. One small decode for thumbnails, the preview and the print, where there
  were three.
- A file whose decoder crashes gets its failure mark in the thumbnail cache like any other,
  instead of being decoded again on every visit.
- A background thread that ends without its answer (it broke on a file) is told once, and nothing
  waits for it any more: Rename Many is not refused for the rest of the session, closing does not
  wait for ever, the Pan view, Find Duplicates and the exif: search do not stay at Comparing or
  Calculating. Find Duplicates leaves out only the file that broke its reader, not the whole share
  of the list that worker had.
- The exif: index and the Pan view's days stop being read when the folder is left or the window
  closed, instead of reading every file to the end for no one and keeping the busy pointer on.
- A move within a file system is one step that never replaces a file (renameat2 with
  RENAME_NOREPLACE), so a crash or a forced close in the middle no longer leaves the photo under
  two names; file systems without it keep the way of before.
- Renaming one file runs in the background, as Rename Many does, so a share that stalls no longer
  holds the window; one path for both.
- A collection's file loses an image only once it is really deleted, in one place for Delete and
  Move Folder to Trash alike: a delete that fails or is stopped leaves the collection as it was,
  in its order, instead of taking the images out first and putting them back at the end.
- An image that could not be read (a share away for a moment) is read again when it is shown
  again, instead of the failure being kept for the session; the keywords edited mark their own
  file for the exif: search, not the one shown; panes are filled again after a delete; the
  selection's size follows a refresh; Open Folders includes the subfolders as the menu says, also
  after a collection.
- Copy, Move, Rename, Delete and the folder operations wait while keywords are being written to
  the files, as they wait for a turned image being saved, so a batch of keywords no longer misses
  the files moved before their turn; a file moved meanwhile counts as failed, not done.
- Save Orientation with Auto Rotate off writes the turn on the pixels as the view showed them,
  instead of on the file's EXIF orientation, which turned the photo wrong for every viewer that
  reads it.
- A slideshow of the subfolders in random order stopped before its listing arrived no longer
  leaves the folder in random order, shuffled again at every refresh.
- In the Flatpak, whether a program is on the host is asked of the shell once (host_has) and
  remembered: the file dialogs, Open, the screen saver inhibitor and the Lightroom import decide
  their fallbacks the same way, and the release tests run them as a Flatpak.
- A slideshow asks for its next frame itself, whatever it did in this one, so no layout, order or
  search can leave it standing still; its moves are one decision, tested over every combination.
- Rename, Rename Many, Copy and Move refuse a new name whose sidecar is another file's also when
  the file has no sidecar of its own, so a photo never shows a stranger's keywords; one rule for
  all four. A sidecar that cannot go with its copied or moved photo is told, instead of left
  behind in silence.
- A turned image whose save lands after the file was deleted, moved or renamed is not made again
  under its old name, whatever operation moved it: the save is refused and told. A plugin run on
  an image being saved turned waits, as Delete does, and its own report no longer ends that save's
  guard.
- In the Flatpak, Open With lists the programs installed as Flatpaks and the user's own, not only
  the distribution's: the host's programs get the host's data folders, not the sandbox's.

## [0.38.3] - 2026-10-19

### Fixed

- Glimt is offered under Open With for Panasonic's older .raw files too, which it reads.
- The Pan view's calendar shows the weekdays in Norwegian too in the Norwegian interface.
- glimt --remote open with a file name that is not UTF-8 opens it when no Glimt is running, and
  else says it cannot send it, instead of opening a name with a replacement character that is
  no file.
- %dimensions% in printed captions is the size shown, upright, also for a portrait turned by EXIF
  and for RAW files, instead of the stored size or a RAW's thumbnail.
- A folder is not renamed or moved to the trash while a turned image in it is being saved, which
  left a hidden temporary file as large as the image behind.
- A move whose source cannot be removed (someone else's file in a shared folder) leaves no second
  name behind in the folder it went to.
- Open With finds the applications installed on the system also in the Flatpak, where it said none
  were found, and no longer lists the Flatpak Glimt itself.
- A RAW photo whose preview is less than twice the view's size (a 24 MP camera on a 4K screen) is
  read only as far as its preview, not whole.
- The images after one turned a quarter by hand are decoded at their size at once, not too small
  first, and a turned photo on the projector is sharp.
- Keywords, comments and alt text are written through the same thread as stars and tags, in the
  order they were made, and closing waits for them; a share that stopped answering no longer holds
  up the saving of settings and stars.
- Move and Copy refuse a photo whose sidecar name in the folder is taken by another file's, as
  Rename does, instead of giving the photo that file's keywords and stars and leaving its own
  behind.
- A Rename Many whose plan could not be written (a full disk) leaves no half plan behind, which
  the next start would offer to finish and so undo the renames.
- With Auto Rotate off, files no thumbnail could be made of are marked and not tried again on
  every visit, as with it on (since 0.38.2).
- Ctrl+Shift+C copies the image to the clipboard, as the menu says, instead of opening Copy to
  Folder.
- A slideshow in a layout that changes one image at a time goes on with Fade off, or in power
  saving, instead of standing still once its images are loaded.
- A slideshow in random order in a layout that changes one image at a time goes on into a new
  round, instead of shuffling the whole list on every frame and standing still.
- Full screen in the Flatpak, on a host where no screen saver inhibitor runs, stays smooth,
  instead of trying again on every frame and drawing about five frames a second (since 0.38.2).
- New Collection works on a new install again, where the collections folder is not there yet,
  instead of saying the collection could not be saved (since 0.38.2).

## [0.38.2] - 2026-10-19

### Fixed

- In the Pan view, an image whose camera left its EXIF date blank is under No date, instead of a
  day of its own with a heading of dashes.
- Find Duplicates stopped halfway shows no result, instead of saying it found no duplicates among
  all the images.
- Exposure times from 0.3 to 0.8 s show as such in the EXIF panel and overlay, instead of 1/3 s,
  1/2 s or 1/1 s.
- A copy of a private photo is not readable by others while it is written; it gets the photo's
  permissions once whole.
- In the Flatpak, the projector window has Glimt's icon and stays with Glimt in the dock, instead
  of an entry of its own with a generic icon.
- Plugins and decoders whose desktop file starts with a comment are found, instead of silently
  left out.
- Putting a cut-short Rename Many right no longer now and then does nothing, when Glimt started
  another program at that moment.
- With Auto Rotate off, thumbnails are made as the image is stored, also in a folder seen before,
  instead of taken upright from the shared cache.
- In the Flatpak, a host without zenity falls back to kdialog for the file dialogs, opening with
  the default program falls back to xdg-open, and the screen saver is kept off by systemd-inhibit
  where gnome-session-inhibit is missing; a host with neither file dialog says so instead of doing
  nothing.
- Rename refuses a new name whose sidecar is left over from another file, as Rename Many does,
  instead of giving the renamed photo that file's keywords and stars.
- A sidecar moved along with its image to another drive is on disk there before the original goes,
  as the image is, so a stick pulled out or a power cut no longer loses its keywords.
- Rename Many that cannot put every name back after a failure (a share that stopped answering)
  keeps its plan and says so, so the next start offers to put the files right, instead of saying
  nothing was renamed.
- Keywords, comments and stars still waiting to be written when their folder is renamed no longer
  make a folder of the old name again, full of sidecars of nothing.
- A link planted beside a collection or a photo in a shared folder, where Glimt puts its lock or
  temporary file, no longer empties the file it points to.
- Marks and stars of files moved to another folder go along with them also when the move's two
  reports arrive between two frames, instead of now and then being forgotten.
- A slideshow in random order goes on when a search hides the shown image or shows only one,
  instead of shuffling the whole list on every frame and standing still.
- An image turned a quarter by hand in Fit, Fit Width or Fit Height is decoded once at the size
  shown, instead of too small first and then again.
- Zooming in a layout of several panes decodes each pane's image at full size once, instead of
  again and again on every frame with the panes never sharp.

## [0.38.1] - 2026-10-19

### Fixed

- Sentences of the Norwegian interface that were half English ("3 filer copied to …", the status
  bar's "selected" and "bytes", the file dialogs' titles) are Norwegian throughout.
- Images printed on small photo paper with a wide margin are decoded for the room they get, not
  for less (since 0.38.0).
- Landscape pages printed on both sides turn on the short edge, so the backs are the right way up
  (since 0.38.0).
- glimt --remote subfolders takes only on or off, and tells anything else as an unknown command
  instead of doing nothing (since 0.38.0).
- Enter in a text field of the Print dialog (the page text, the template) ends the typing instead
  of printing at once (since 0.38.0).
- Turning Include Subfolders on during a slideshow in random order keeps it random: the images
  found so far came in name order and took the shuffled list's place (since 0.38.0).
- The images of a tree found so far wait one at a time for the window: a window not drawn while a
  large tree was read could gather a copy of the list for every quarter second.
- With Include Subfolders on, a tree is read in name order and opens on its first image, also in
  another sort order, instead of on an image of its last subfolder (since 0.38.0); its first
  images show as soon as they are found, also inside one large subfolder.

### Changed

- The images of a large tree found so far come less often as the list grows, never taking more
  than a fifth of the reading's time to copy.

## [0.38.0] - 2026-10-19

### Added

- The interface in Norwegian bokmål (src/no_nb.po), chosen by the system's language (LANG) or in
  Preferences → Language; a text not translated shows in English, and the Help Manual, the command
  line and --remote stay English.
- The Print dialog shows the first page as it will print: the images, their text and the page
  text, laid out as the PDF is.
- Printing on both sides of the paper, on a printer that can.
- Text at the top and the bottom of every printed page, with %page% and %pages% for the page
  numbers, as Geeqie's page text.
- The text under each printed image comes from a template, as the full screen info's: the file
  name by default, or its date, camera, keywords, comment and other EXIF fields, as Geeqie's image
  text.
- Printing can fill each box with its image, cut to the box, for even contact sheets and
  borderless photo prints.
- One image a page prints at a size of one's own, 10 to 100 % of the room it has, centred, as
  Geeqie's Image size.
- A margin of one's own around the printed page, 0 to 50 mm, instead of always 10 mm.
- Printing turns the paper by the image as before, or always portrait or landscape; a contact
  sheet on landscape paper turns its grid with it.
- Printing on A3, A5, Legal and photo paper of 10 × 15 and 13 × 18 cm, beside A4 and Letter.
- glimt --remote subfolders on|off turns Include Subfolders on or off.

### Changed

- The About page links to glimt.pario.no and to Glimt's MIT License.
- Include Subfolders is off at every start: kept on, a start in a folder with many subfolders read
  the whole tree before any folder showed.

### Fixed

- With Include Subfolders on, the images of a folder's tree show as they are found, a subfolder at
  a time, in name order; the sort asked for comes when the whole tree is read.
- With Include Subfolders on, a folder's own subfolders show at once, before its whole tree is
  read; and opening another folder meanwhile stops reading the tree, which went on in the
  background until its end.

## [0.37.2] - 2026-10-18

### Fixed

- A thumbnail is written whole or not at all: on a full disk a cut-off PNG could land in the
  thumbnail cache other programs share.
- Folders added to the sort manager in two windows at the same moment both stay: its file is
  locked while it is read and written, as the keyword tree's.
- Keywords, a comment and alt text are saved in the background, not in the window's thread: a
  sidecar on a slow or stalled share no longer freezes the window when a field is left or the next
  image shown.
- Rename Many keeps the letters of names that are not UTF-8 (Latin-1 from an old camera or a
  Windows zip) where the pattern has *, instead of turning them into "�" for good.
- A collection's file is no longer written again when a move or rename leaves its images as they
  were, nor called gone for an unrelated folder renamed while it is shown.
- Renaming or moving a file with many marked files is quick again: all marks are looked through
  only when a folder is renamed (since 0.37.0).
- Two Glimt windows from different builds (an AppImage and a distribution's package) wait for each
  other's sidecar writes too: the lock is chosen by a fixed hash of the path, not Rust's own,
  which may differ between Rust releases.
- A sidecar on a share that stopped answering no longer holds up the sidecar writes of other
  images in the window, nor through them the window itself (since 0.37.1).
- Closing Glimt no longer waits for a plugin's program to end, such as an editor opened from Glimt
  (since 0.37.1).
- A decoder program that leaves a helper running with its error output open is stopped after its
  time limit too, instead of holding a decoding thread for good (since 0.37.0).
- A turn not saved yet is saved into its file under the new name after Rename, Rename Many or
  Rename Folder, instead of being dropped (since 0.37.0).
- The turn and mirror keys in an empty folder no longer end Glimt (since 0.37.0).

### Security

- A lossy WebP saved turned is no longer briefly readable by others while it is made: ffmpeg hands
  it over in memory, and Glimt writes it through its own temporary file, private from the start,
  as every other format.
- A JPEG, RAW or SVG file larger than Glimt decodes (512 MB) is refused by its size before it is
  read: a sparse or crafted file of gigabytes in a folder could fill memory and end Glimt when its
  thumbnail was made.

### Changed

- The About page shows Glimt's logo beside its name and version.

## [0.37.1] - 2026-10-18

### Changed

- Glimt prints the median, 90 % and slowest of its frames at exit, in the window thread's
  processor time, and the release tests check the median with 500,000 files selected and the
  Delete dialog open: the slowest frame on the clock varied from 20 to 64 ms between two runs of
  the same build, as it counts other threads' work too.

### Fixed

- Keywords, a comment, alt text or stars saved for the same image by two Glimt windows at the same
  moment both stay in its XMP sidecar: each window now waits for the other's write, through a lock
  in Glimt's runtime folder, not a file beside the photo.
- Closing Glimt while it prints to a PDF, moves files or a folder to the trash, puts a cut-short
  Rename Many right, runs a plugin or imports Lightroom collections waits for that to end, as it
  does for copies and moves, instead of ending it halfway.

## [0.37.0] - 2026-10-18

### Fixed

- The busy pointer goes when background work ends however it ends, also when a worker thread
  panics: each one now holds a guard instead of counting by hand.
- ffmpeg, ffprobe and decoder programs are all stopped after 30 seconds, with every program they
  started and also on the host in the Flatpak: ffmpeg's own limit counted only its working time,
  so one waiting on a share that stopped answering held the image for good.
- A turn not saved yet is saved into the file it was made on, whatever happens to the list
  meanwhile, and not at all when another program removed that file.

### Changed

- Delete, Rename and Rename Many act on the files they asked about, found by name wherever the
  list put them meanwhile (another image shown by --remote, the folder read again), instead of
  doing nothing when the list changed; nothing is done only when another folder is shown or the
  files are gone.
- A window writes only its own change to a collection's file (images taken out, renamed, added or
  put in order), never its whole list, so what other windows changed meanwhile always stays.
- Glimt prints its slowest frame at exit, beside the first image's time, and the release tests
  check it with 500,000 files selected, renamed, deleted and searched.

## [0.36.1] - 2026-10-18

### Changed

- The release workflow also checks the build without optional features, as people building from
  source get it, before it publishes.

### Security

- A file written again gets its permissions before its contents, so a private photo or sidecar is
  never readable by others while it is written.
- An SVG's pictures count by their decoded size, at most 1 GB for one SVG: a small plain picture
  that is large once decoded, named a thousand times, can no longer hold the decoding for minutes.
- An SVG gzipped twice is refused: its inner layer would have been unpacked without a limit, which
  a small file could use to take all memory.

### Fixed

- A file saved over under its own name by another program shows its new size and date in the list
  after the folder is read again.
- Turning Random Order on in a slideshow keeps the shown image and the ones read ahead, instead of
  decoding them all again.
- A file of the same name opened in another folder opens fitted, not at the zoom and place of the
  image shown before.
- A turned image that another program removes or renames no longer passes its turn, or its zoom,
  to the image shown in its place, where moving on wrote the turn into that file.
- Each Rename Many writes its plan to a file of its own, so a plan left by a crash is never
  written over by a new Rename Many of a Glimt that got the same process ID after a restart.
- Putting the old names back after a Rename Many cut short between the two halves of one rename
  now works, instead of leaving a photo under a hidden name and asking again at every start.
- Rename Folder while a collection is shown takes the collection's images in that folder along to
  the new name, in the collection's file too.
- A collection that another window emptied stays empty when this window saves it, instead of
  getting back every image.
- A failed delete puts back only the images it took out of the collection shown: not a folder that
  could not go to the trash, nor the images of another collection opened meanwhile; also when the
  same collection is opened again meanwhile.
- A PNG saved turned a quarter swaps its resolution across and down (pHYs), so a scan with unequal
  DPI does not print stretched.
- A PNG saved turned leaves out ImageMagick's copies of its EXIF and XMP ("Raw profile type"
  text), which still held the old orientation, so Geeqie and digiKam no longer turn it a second
  time.
- The man page says --name takes at most 64 bytes, and fewer in a Flatpak.
- The Bio-Formats decoder example cleans up its temporary folder and stops bfconvert when Glimt
  stops it after 30 seconds, instead of leaving them in /tmp.
- Find Duplicates by checksum counts its byte-by-byte check in the progress and stops it on
  Cancel, instead of sitting at 100 % while it reads every duplicate again.
- A key given to an action is taken from the action that had it, as the notice says: from another
  action's own key too, and a default key taken so no longer shows for that action in the menus
  and the Keyboard Map.

## [0.36.0] - 2026-10-18

### Added

- The AppStream file names each release and its date, so software centres show Glimt's version;
  the release workflow checks it is there, and publishes only a tag that is on main.

### Changed

- RAW thumbnails read the first 8 MB of the file, where cameras put the preview, and only read the
  rest when it is not there; showing a RAW file reads it once, not twice.
- Colour management changes an image a megabyte at a time: a large photo printed, exported or
  saved with its own profile no longer needs a second full-size copy.
- An image turned by its EXIF orientation is shrunk to the view first and then turned, not turned
  whole: a 100 MP PNG turned by EXIF no longer needs a second full-size buffer for a moment.
- Giving an action a key another action has says so: the new one takes it, and the other no longer
  answers to it.
- The Keyboard Map takes the list of keys once per frame, not twice for each key on it.
- The list of keys in use is made again only when an own key changes, not sorted many times in
  every frame.
- The size of a selection is worked out without making the selected files' paths in the window's
  thread, and Select All shows the folder's size, summed already.
- A mark: or stars: search, and Select by Mark, go from the marked files to the list instead of
  making a path for every file: in a folder of 500,000 each key press no longer costs tens of
  milliseconds.

### Fixed

- Printing when no image can be read (HEIC without ffmpeg, say) says so, and sends nothing to the
  printer nor puts an empty PDF in place of the file chosen.
- A thumbnail that failed because the file could not be read for a moment (a share or a stick
  away) is tried again later, instead of the file being marked as having none until it changes.
- ffprobe, which reads how a HEIC or AVIF photo is tiled, is stopped after 30 seconds as ffmpeg
  is: a file that kept it busy would hold the decoding with it.
- A file whose name is not UTF-8 (a Latin-1 "røntgen.dcm") is listed and shown by its decoder
  plugin, instead of being left out.
- Turning a JPEG changes the orientation in its XMP too, which Lightroom and digiKam write beside
  the EXIF's, so programs that read the XMP first no longer show it the old way.
- A --name too long for the socket's path (in a Flatpak from about 47 characters) is refused at
  the start with a message that says so, and a socket that cannot be made tells why, instead of
  saying a Glimt of that name runs.
- Find Duplicates by checksum compares the files of a group byte by byte before it offers them for
  the trash, instead of trusting a 64-bit hash.
- A plugin's command passes %% as %, as the desktop file specification says, instead of leaving it
  out.
- A collection renamed or moved to the trash in another window, or by another program, is not made
  again under its old name when this window changes it: Glimt says it is gone.
- A sidecar, collection or settings file written again keeps its permissions: one made private
  (0600) no longer becomes readable by others after a keyword edit.
- Saving settings keeps the settings file's comments, blank lines and order, so notes written in
  it by hand are no longer lost at the first change in a menu.
- The Help Manual names the thumbnail sizes as Preferences does: Small, Medium or Large.
- Files still being deleted when their folder is left and opened again no longer stay in its list
  once they are gone, also with auto refresh off.
- New Folder in a collection, or with several folders shown together, says it needs a folder
  shown, instead of trying to make the folder in /.
- The place [n/m] the status bar tells for an image in another pane is worked out again after a
  new search, which may have as many matches as the one before.

## [0.35.0] - 2026-10-18

### Changed

- The release tests allow 100 ms and 20 MB of slack beside the 1.5 times limit, as a few hundred
  ms vary by more than half when something else runs.

### Security

- An SVG takes at most 256 MB of linked or embedded pictures: a small one naming the same large
  picture a thousand times can no longer take all memory.
- A gzipped SVG (.svgz) is unpacked with a limit of 64 MB: one made of zeros, a few MB on disk,
  can no longer take all memory and end Glimt when its folder is opened. A gzipped SVG inside
  another SVG is not drawn.

### Fixed

- With Fit Width or Fit Height, an image shown larger after the window grew (or went full screen)
  is decoded again at the size shown, not at full resolution, which took many times the memory.
- An image taken out of a collection in one window no longer comes back when another window that
  shows the same collection saves it.
- A delete in a collection that fails, or is stopped, keeps the images that are still there in the
  collection, instead of taking them out of its file for good.
- A settings file Glimt cannot read, such as one with a byte that is not UTF-8 or the wrong
  permissions, is no longer replaced by the defaults at the first change in a menu: Glimt says it
  cannot save, and reads the rest of a file with a stray byte.
- Marks and stars follow a folder that is renamed, and go with one moved to the trash, instead of
  staying under the old paths, where a new folder of the same name got them.
- Marks and stars follow their files through a Rename Many that swaps or shifts names, instead of
  being lost or given to the wrong file.
- A Rename Many cut short in the middle of one rename, with the file under both names, is put
  right at the next start instead of being asked about at every start.
- Two windows that both found a Rename Many cut short no longer both put it right: the second one,
  which would rename the files again, does nothing.
- Rename Many cut short by a crash is put right by what was done, which the plan now counts: a
  swap of names finished at the next start is no longer done a second time, which undid it, and
  putting the old names back after a crash before the first rename changes nothing.
- A video, HEIC or plugin file that ffmpeg or the plugin cannot read is marked as having no
  thumbnail, as other files are, instead of being tried again on every visit; TypeScript sources
  named .ts, a video ending too, no longer start ffmpeg twice each time their folder opens. A
  program that is not installed still leaves no mark.
- The errors of ffmpeg and decoder plugins are read with a limit, the last 64 KB, so a damaged
  video cannot fill memory with them; and an error naming a file in another encoding is told, not
  lost.
- SVG thumbnails are drawn at the thumbnail's size, not at 2048 pixels and shrunk: a folder of
  icons gets its thumbnails many times faster, with a fraction of the memory.
- Closing Glimt waits for Export Frames, Save This Frame and Back Up Glimt's Data as it does for
  copies, and a frame is written whole or not at all, also over a file the dialog let it replace.
- A second file dialog does not open while one is open: its answer replaced the first one's, so a
  Copy to Folder could become a move, or nothing.
- Saving a JPEG's orientation reads and writes it in the background, as PNG and WebP already were,
  so the window no longer stops while a large photo on a share or a slow stick is written.
- Moving images of a collection no longer checks each file in the window's thread first, which
  froze it for seconds with thousands of files on a share; the collection follows the files that
  were moved, and only those.
- Rename Folder while several folders are shown together keeps the renamed folder's images in the
  list, read under its new name.
- Rename and a confirmed delete act when the folder was read again while their dialog was open, as
  long as the same files are meant, instead of saying the list changed: a folder another program
  writes to is read again every second.
- Rename Many keeps the view where it was: with Include Subfolders, several folders shown together
  or a slideshow with subfolders, it no longer opens the shown file's own folder.
- A screen reader hears the image's name as the list shows it, not the whole path, in a collection
  or several folders shown together.
- Back from a folder opened while a collection was shown goes back to the collection, not to the
  folder of its image.
- Save as Theme no longer writes over a theme file of the same name, which may be hand-edited, nor
  makes one named as a built-in theme, which would hide that one for good: it asks for another
  name.
- Rename with one file selected, by a right-click in the list say, renames that file, as Delete
  and Move take it, not the image shown beside it.
- When the folder is read again (another program writing to it, or Glimt's own sidecars and saves
  beside the files), the shown image keeps its zoom, turn and place and the images read ahead
  stay; a refresh in which nothing changed does nothing at all.
- README: it no longer promises that sidecars keep what another window wrote at the same moment;
  settings, collections, marks and the keyword tree do.
- Printing shrinks each image before it goes to sRGB, and decodes a JPEG at a fraction of its size
  when that is enough: a large photo with its own profile no longer takes hundreds of MB for a
  moment.
- A PNG saved turned keeps its text (a comment, the prompt an AI tool wrote), its DPI, its time
  and its gamma and colour space, instead of only its profile, EXIF and XMP: a 300 dpi scan no
  longer prints at 72 after a turn.

## [0.34.1] - 2026-10-17

### Changed

- `examples/test-model.py` is in `examples/plugins`, beside the plugin it stands in a model for.
- The marks file's lock is `.marks.lock`, as Glimt's other files' are: a 0.34.0 and a 0.34.1
  window open at once do not wait for each other while writing marks.
- The code is easier to find one's way in: Preferences, file operations and the windows of Find
  Duplicates, pan view, Lightroom import and printing are in their features' modules, and names
  and comments say what things hold. Nothing changes in how Glimt works.

## [0.34.0] - 2026-10-17

### Added

- An AppStream metainfo file in every package, so software centres show Glimt with a description
  and screenshots.
- THIRD-PARTY-LICENSES.txt: the license texts of the crates built into Glimt, in every package
  (deb, rpm, tar.gz, AppImage and Flatpak), as their licenses ask; `tools/sbom.py` writes it.

### Changed

- With many files selected, the Rename Many, New Collection and delete dialogs no longer list the
  whole selection in every frame; Back keeps the last 200 places; Preferences saves when a slider
  is let go, not in every frame it is dragged.
- CI builds Glimt with Rust 1.95 too, the oldest that `rust-version` promises.
- The release workflow runs the tests on the tagged code before it builds the packages.

### Fixed

- A delete or move of hundreds of thousands of files no longer freezes the window when it ends:
  which files were gone was looked up twice for each, in the window's thread.
- Import Lightroom Catalog writes stars and keywords to the sidecars through the same writer as
  stars and keywords set by hand, in the order they were made: a star given during a long import
  could be overwritten by Lightroom's.
- When a Rename Many ends while another image is shown than when it began, the list is read again:
  the shown entry took the renamed image's new name, and with Save Orientation on its turn was
  written into the renamed file.
- Closing Glimt also waits for a Rename Many and for a turned PNG or WebP being saved; closing a
  second time stops the file operations after the file at hand, so no half copy is left behind
  under a hidden name, and only a third close ends at once.
- A write of a sidecar or of Glimt's own files that panics no longer ends its writer thread: every
  later write would have been dropped without a word, and the busy pointer stayed.
- Marks and stars changed just before Glimt closes, or moved with files whose move it waited for,
  are written before it ends: their writer was not waited for.
- A backup into one of the folders it copies (glimt --back-up ~/.local/share/glimt) is refused: it
  copied itself into itself until the paths were too long.
- The keyword tree keeps what other Glimt windows added or removed: each window wrote its own copy
  over the file, so one's new keyword went with the other's next change.
- New Window keeps --lock-settings: the new window was not locked, so Preferences opened there and
  its changes were saved.
- A kiosk (--kiosk) saves no settings: the keys it allows (the slideshow's speed and order, the
  overlay, the histogram, the layout) changed the settings file, and lasted after a restart.
- `--remote` with a command Glimt does not know, such as `nxet`, stops with an error instead of
  sending it; a window that does not answer in time gives exit status 1, and `--name` takes at
  most 64 characters, so its socket path fits.
- glimt --remote select of a linked image selects the link, as the list shows it, not the file it
  points to, which Delete would then have removed; only the links in its folders are followed.
- A --remote select waits only while Delete or Rename asks, as the notes said: it waited for any
  dialog, Preferences too, so a script got no answer and the selection changed later.
- A slideshow's fade draws the image before at the size it was shown, in Fit Width, Fit Height,
  Fill or zoomed, instead of jumping to fit the window as it goes.
- A slideshow in several panes stops at the end of the list when Repeat is off, and shuffles again
  for a new round, also when the number of images is not a multiple of the panes.
- A projector window smaller than the view, or one whose edge is dragged, no longer has every
  image decoded again; only one that grows past the view's size does.
- With Fit Width or Fit Height, the images read ahead are decoded as large as they will be shown,
  not to the shape of the image shown now, so one of another shape is not blurred and decoded
  again when it comes.
- Save This Frame on the first frame of a GIF too large to animate reads it as a still image
  instead of failing.
- Pan view: a file that crashes its date reader no longer gives the files read after it in the
  same thread other files' dates.
- A PNG or WebP saved turned sets the orientation in its XMP upright too, as in its EXIF, so
  programs that read the XMP do not turn it again.
- A JPEG with fill bytes (0xff) before a marker has its EXIF read from the head of the file and
  its orientation saved, instead of being taken for one without segments.
- A lossless WebP with transparency, turned and saved with its EXIF, keeps its transparency in
  other viewers: the extended header now says it has alpha.
- Documentation: when `--check-config` and `--back-up` exit with 1, Stop for the trash (after the
  100 at hand), the JPEG 2000 example with `-protocol_whitelist file` as in examples/decoders, and
  the Flatpak's settings file.
- sbom.cdx.json's serial number comes from the crates' names and versions, so the file is the same
  on every machine.
- README: install one decoder of each pair (FITS, DICOM) instead of every example, as the first by
  name takes the files even without the modules it needs.

## [0.33.0] - 2026-10-17

### Changed

- CI builds with --locked and checks that sbom.cdx.json matches Cargo.lock; the release workflow
  takes the tag through the environment and only as vX.Y.Z, and runs the Flatpak build in an image
  pinned by its digest; the weekly parser run takes other broken inputs each week; Dependabot no
  longer proposes versions of png, tiff, winit and arboard that image and eframe do not use.

### Fixed

- Rename Many in a collection keeps the renamed images in it when the list changed while it ran
  (an image taken out meanwhile): they were looked for by their old names on disk, and the
  collection was saved empty.
- Marks and stars set in another Glimt window are read again when a window gets the focus: each
  window knew only what was there when it started, so marking by mark (Select by Mark, mark:1)
  missed them and pressing a mark's key set it again instead of taking it off.
- A camera RAW file whose sensor data holds a JPEG start and frame marker by chance shows its real
  preview: the chance one claimed a far larger size and was taken, failed, and left a failed-
  thumbnail mark in the shared cache.
- Copy Image to Clipboard, printing and Find Duplicates by likeness survive a decoder that panics
  on a broken file, as showing it does: the busy pointer stayed for good, a PDF was left half
  written, or a share of the files went uncompared.
- Stars written to XMP sidecars go on past a file whose sidecar cannot be written, and are written
  in the background with the keywords, in one order: they stopped at the first failure, and a
  thousand files on a network share held the window.
- Holding Shift+↓ or Shift+Page Down in a selection of hundreds of thousands no longer stutters:
  the size of the selection is worked out once it has stayed the same a moment, not in every step.
- Thumbnails of HEIC and AVIF photos and of videos are made by ffmpeg at thumbnail size: it handed
  over the whole picture first, about 300 MB for a 48 MP phone photo, in each thumbnail thread.
- Printing a contact sheet says how many images went on how many pages (80 images on 4 pages), not
  80 pages.
- With Include Subfolders on, a folder is read once, not twice (500,000 files took both readings);
  a folder given to Open Several Folders inside another one given has its images listed once, not
  twice.
- Settings are merged and written in the background, as every toggle in a menu saves them; a lock
  beside the settings file and beside each collection keeps two windows saving at once from losing
  one's change; Glimt waits for the last write before it ends.
- A thumbnail's source in the shared cache is read with the same URI decoding as lists (a % before
  two hex digits only); the thumbnail and WebP readers get tests with thousands of broken files,
  as every parser of file contents has.
- An image whose own profile is sRGB (as most exports from Lightroom and Photoshop are) is no
  longer run through a colour transform to sRGB, which changed nothing and held a second copy of
  the image while zoomed.
- The EXIF panel reads a photo's EXIF block, its sidecar and its own XMP once each, not six times
  in all: slow on a network share.
- Import Lightroom Catalog leaves out an image whose path in the catalog leads out of its root
  folder (with .. or as an absolute path), which would have put a sidecar outside the folder
  chosen.

## [0.32.0] - 2026-10-17

### Changed

- The decoder examples no longer take .ics and .ids (Bio-Formats; .ics is also a calendar
  invitation, and each started Java for nothing), .dic (DICOM; also a spelling dictionary) or .vsi
  (whole slides too large to read); their files say how to add them back.

### Security

- glimt --remote refuses a command with a line break, as in a file name given to open: the window
  read what followed it as a command of its own, so a downloaded file named "x⏎quit.jpg" opened
  from a script closed Glimt.

### Fixed

- A rectangle being dragged in the grid, or images of a collection being dragged, when the list
  changed under them (auto refresh, a delete finishing) held places of the old list: the selection
  then took other files, which Delete would have acted on.
- Check Images no longer reports phone motion photos (a video after the JPEG) as cut off: it
  looked for the JPEG's end only in the last 64 KB, which a video of megabytes after it may lack.
- A --remote select that comes while Delete or Rename asks waits until the question is answered:
  the answer acted on the files the script selected meanwhile, so Enter on "Permanently delete
  a.jpg?" could delete every file the script named.
- A second Rename Many while one is running is refused: it wrote over the first one's plan for a
  crash, and the first one's renamed files were not followed in the list or the collection.
- A backup to a folder that is not there (a typo, a disk not mounted) is refused instead of made,
  one with nothing to copy says so instead of "0 files", a file that cannot be copied is named,
  and the plan of a Rename Many running meanwhile is left out, which restored later would rename
  files again. The README says where the Flatpak keeps the folders to restore.
- After Tab, a click on the button or menu that had the keyboard focus took the ring away but left
  the focus there, so every shortcut stopped working: a click now puts the focus away.
- The projector shows the frame of an animation stepped to with Ctrl+Page Down, as the main window
  does: it went on playing.
- After a new sort order or a refresh moved the shown file in the list while every decoding thread
  was busy, its image could stay undecoded, with the image before it on screen under its name.
- A projector larger than the main window (full screen on a big screen) shows the image sharp: it
  was decoded for the main window only, and stretched.
- Fit Width, Fit Height and Fill the View decode an image to the size they show it at, not at full
  resolution: a 6000×4000 photo took 96 MB instead of 10, and was slower to show.
- A rectangle dragged in the grid after Ctrl+A in a large folder no longer copies the whole
  selection in every frame: only when it touches other cells.
- A rectangle dragged past the top or bottom of the grid of icons keeps selecting as the grid
  scrolls: it moved with the screen instead of the images, and the rows scrolled out of view were
  dropped from the selection.
- glimt --remote select finds files given through a linked folder (as ~/Pictures may be): the
  window lists the folder with its links followed, so none matched and all were printed as not in
  the list.
- A setting the running Glimt does not know (written by a newer one beside it, as a Flatpak next
  to a .deb) no longer gives a notice at every start; glimt --check-config still lists it.
- Marks and stars that cannot be saved (a full disk, a folder that cannot be written) are told in
  the window, as the settings are: they were lost without a word.
- The NIfTI decoder example reads only the first volume of a series: in FSL's own orientation
  (LAS) it read the whole series before turning it, gigabytes for an fMRI run, and was then
  stopped after 30 seconds.
- The DICOM decoder example shows colour pictures right with pydicom 3, which gives YCbCr as RGB
  already: turned again, a JPEG-compressed ultrasound or dental photo came out green and purple.
  With pydicom 3 it also decodes only the frame shown, not every frame of a clip.
- The HDF5 decoder example shows a file's largest dataset, not the first one listed: of a climate
  file it showed lat_bnds, a strip two pixels wide, instead of the temperatures.
- A frame of a large animation stepped to, then zoomed in, stays shown and counted right: the
  full-resolution decode keeps fewer frames, and the view showed the first while the status bar
  said "frame 11/3".
- Save This Frame of a TIFF's first page follows Auto Rotate, as the view does: with it off, the
  PNG was still turned by the EXIF orientation.
- Save This Frame and Export Frames decode an animation once, not first all of it to learn that it
  is animated.
- A plain list's relative paths with .. name the image as its folder does, so its stars are the
  same; file://localhost/ URIs are read, those of another computer left out, and a % not followed
  by two hex digits is kept as it is.
- The hint after a failed network mount names the server, also when the address has a user and
  password (smb://user:pw@nas/share gave "try user.local") or an IPv6 address.

## [0.31.0] - 2026-10-17

### Added

- glimt --back-up FOLDER copies Glimt's data to a new folder glimt-backup-DATE in FOLDER, as File
  → Back Up Glimt's Data… does, without a window: for cron or a systemd timer.
- The status bar counts the files of a copy, move, delete, keywords set on many files or a
  Lightroom import as they go (Copying 120 of 3,000…), with a Stop button that ends it after the
  file at hand; one that took more than two seconds says when it is done.

### Fixed

- Ctrl+Shift+↑, ↓, Home or End (File → Move in Collection) in an empty collection closed Glimt.
- The ImageMagick decoder examples name the format before the file (psd:, tga:, exr:, xcf:, fits:,
  dcm:), one desktop file each: ImageMagick went by the file's bytes, so a file from the internet
  named .psd could reach Ghostscript or another of its coders. graphics.desktop and
  science.desktop are now photoshop, tga, exr, imagemagick-fits and imagemagick-dicom.
- Check Images stops when another folder or collection opens: it went on, and marked files of the
  new list that had the name of a broken file in the old one, which Select Them then selected.
- Rename Collection and Move Collection to Trash are no longer offered for a plain list (.txt,
  .m3u), which Glimt promises never to write: renaming made show.m3u a .gqv, and trashing sent the
  user's own list away.
- A decoder plugin that takes too long is stopped in the Flatpak too: there it runs on the host,
  which the kill of its process group did not reach, so a hanging one kept a decoding thread busy.
  It now gets TERM, which flatpak-spawn passes on, KILL a second later, and flatpak-spawn's
  --watch-bus.
- Closing Glimt while files were being copied or moved stopped it halfway, without a word, and
  could leave a half-copied file under its real name: closing now waits for them (a second close
  does not), and a copy is written under a hidden name and gets its own when whole.
- A collection played as a random slideshow keeps its own order: taking an image out, or moving or
  renaming one, while it was shuffled saved the random order over the one you set, and stopping
  the slideshow left it shuffled. Moving images in it waits until random order is off.
- Marks and stars follow the files Glimt copies, moves and renames (also with Rename Many), and go
  with those it deletes: they were kept by the old path, so every star was lost by a rename, and a
  new photo with a deleted one's name got its marks.
- Find Duplicates no longer takes one file reached twice, through a linked folder, for its own
  duplicate: checked and moved to the trash, the only copy went.
- Saving a turned PNG or WebP keeps the XMP inside it (keywords, comment, alt text other programs
  wrote there), as it keeps the EXIF: it was dropped.

## [0.30.0] - 2026-10-16

### Added

- File → Open Folder Recursive…: opens a folder with the images of every folder below it, as
  View → Include Subfolders, which turns it off again.
- `--lock-settings`, or a file `/etc/glimt/lock-settings` an administrator puts there, for a
  shared or public computer: Preferences do not open, the sort manager's folders stay as they
  are, View → Theme neither saves a theme nor opens the themes folder or the browser, and the
  settings file is never written, so what is changed in the menus lasts only
  until Glimt closes.
- `glimt --check-config [FILE]` tells what is wrong in the settings file, line by line: lines
  that are not `setting=value`, settings that do not exist or are set twice, values that
  cannot be read or are out of range, with the value used instead. It exits with 1 when
  anything is wrong.
- The Help Manual has a chapter on the command line, with the options and remote commands
  from the same lists as `glimt --help`, and covers what it left out: Back and Forward,
  Refresh, New Window, deleting for good, Select None and Invert, Copy Path, playing videos,
  the thumbnail cache and more.

### Changed

- Glimt tells in its window what is wrong in the settings file when it starts (the first
  problem, and how many more), and when it cannot read or save a file; before, a wrong value
  silently took the default and a failed save was told only on the terminal.

### Fixed

- Thumbnails on a scaled screen (150 % and more, or a larger size of menus and lists) were
  drawn smaller than their box, from the 128-pixel cache; they come from the 256-pixel one
  then, and fill the box. Zoom 1:1 was checked sharp at 100 to 200 %.

## [0.29.0] - 2026-10-16

### Added

- Window → Projector: a second window with only the image, for another screen or a projector,
  while you browse in the main one. It follows the shown image and the slideshow, shows the
  same part of the image when zoomed, and a yellow ring where the pointer is over the image in
  the main window (Window → Show the Pointer on the Projector). F or a double-click makes it
  full screen on the screen it was dragged to; its arrow and slideshow keys work too. Nothing
  is decoded twice: both windows show the same textures.
- Zoom modes as ImageGlass has them: H fits the width and W the height, as Geeqie's keys, and
  View → Zoom → Fill the View fills the window, cut at the sides. They stay for the next images
  until X fits whole images again, and are remembered; a zoomed image is decoded sharp enough.
- Frames of animations: Ctrl+Page Down and Up stop a GIF, WebP or APNG at the next or previous
  frame (the status bar says which), and A plays on; for a TIFF they go through its pages as
  before. For such a file, File → Save This Frame… saves the frame or page shown as a PNG, and Export Frames…
  every one, at full size, into a new folder (never over a file).
- Animated PNG (APNG) plays, as animated GIF and WebP do; it showed only its first frame.
- Selecting with a rectangle in the grid of icons (Ctrl+I), as Geeqie and file managers do: drag
  over the images, which are selected as the rectangle touches them, added to the selection
  with Ctrl or Shift. A click still opens an image; the grid scrolls at its edges; in a
  collection the rectangle starts between the images, as dragging one moves it.

## [0.28.0] - 2026-10-16

### Changed

- The menu bar follows the pointer: with a menu open, pointing at another menu opens it, and the
  open menu closes 0.4 s after the pointer has left the bar and every open menu and submenu. A
  menu opened from the keyboard stays while the mouse is still.

### Fixed

- Browsing fast onto a video showed the photo before it under the video's play button until
  ffmpeg had its frame. While an image is decoded, its own thumbnail now stands in for it when
  there is one; a video without one shows only the play button, a photo the image before.
- Network folders: the message of a mount that failed stayed under the images after another
  address was mounted, or another folder opened, so it looked as if the old address was tried
  again. "Connecting to …" now shows which address is tried, a new folder takes the message
  away, and a long message wraps on a dark band instead of running off both sides.
- A server name the system cannot look up made Samba fail with "Invalid argument" after the
  login; the message now says the name is not found and suggests name.local or the IP address.
- The fields of the login dialog for a network folder were a few letters wide.

## [0.27.0] - 2026-10-16

### Added

- In a collection, images are dragged in the file list to another place, a line showing where they
  go; the list scrolls at its edges.
- View → Filter shows images and thumbnails in greyscale, inverted or with more contrast, for low
  vision; Shift+G goes to the next filter.
- A Read Aloud plugin in examples/plugins: the alt text of the selected images, or their comment,
  or their name, spoken through speech-dispatcher, for those who see poorly but use no screen
  reader.
- A ring in the accent colour shows where the keyboard focus is once Tab has moved it, also in the
  menus and on the flat toolbar buttons, where egui draws none; a click puts it away, as in GNOME.

### Fixed

- The orange mark of Check Images shows in the grid of thumbnails (Ctrl+I) too, not only in the
  list.

## [0.26.0] - 2026-10-16

### Added

- File → Back Up Glimt's Data… copies Glimt's own files (settings, marks and stars, collections,
  keyword tree, plugins and decoders) to a new folder glimt-backup-DATE wherever you choose; the
  README and the manual say how to restore them, and that keywords and comments are in the
  sidecars beside the photos.
- Import Lightroom Catalog writes each image's keywords into its XMP sidecar, with their place in
  the keyword tree, beside those it has: what Lightroom keeps only in its catalog unless it writes
  XMP. A box in the import (kept for the next one) turns it off; the keywords of virtual copies go
  to their file once.
- File → Check Images… opens every image of the list in the background, as the viewer would, and
  lists the ones that cannot be: broken files, JPEGs cut off in copying, and files that are no
  image under an image's name. They are marked in the file list; a click shows one, Select Them
  selects them all, to move or delete.
- Images of a collection put in order with keys: Ctrl+Shift+Up and Down move the selected ones (or
  the shown one) a place earlier or later, Ctrl+Shift+Home and End to the start or end (also in
  File → Move in Collection). The order is saved at once, and the slideshow plays it.
- The size of the menus, lists and text, from 50 to 300 % in Preferences, and larger still when
  GNOME's Large Text or text scaling is on (a box turns that off). egui's own Ctrl+0, which reset
  it, is off.
- Glimt takes its High Contrast theme while the desktop asks for high contrast (GNOME's and KDE's
  accessibility settings, through the XDG desktop portal), whatever theme is chosen; a box in
  Preferences turns that off.

### Fixed

- A window closed while the menus and lists were larger than 100 % opened smaller the next time:
  its size is kept in the desktop's units.

## [0.25.1] - 2026-10-16

### Added

- Sony's pixel-shift .arq, GoPro's .gpr and Panasonic's older .raw files, shown by their preview
  as the other RAW files.

### Changed

- glimt --help and the man page say that --slideshow plays a collection or a plain list (.txt,
  .m3u) in its order, and the man page has more examples: from one image to remote control.

## [0.25.0] - 2026-10-16

### Added

- Plain lists of images open as collections: a .txt or .m3u file with one image on each line,
  relative to the list or absolute, # for comments, also file:// lines as music players write
  them. glimt --slideshow show.txt plays it in its order. Glimt never writes such a list: an image
  taken out or another order stays in the window.

### Changed

- README, man page and manual brought up to date with 0.22–0.25: a Formats chapter with every
  format Glimt reads itself, combined searches, decoder plugins, screen readers, alt text in the
  sidecar, the remote-control sockets and the Rename Many journal among the files, the programs
  decoders and printing need, and all the checks to run before a commit.

## [0.24.2] - 2026-10-16

### Added

- Groups in searches: parentheses as words of their own, sunset ( exif:canon | exif:nikon ), and
  -( … ) to leave a group out; a regular expression keeps its own parentheses and bars
  (re:^(IMG|DSC)).

## [0.24.1] - 2026-10-15

### Added

- Search terms combined: terms one after the other must all match (sunset exif:canon stars:3), a -
  before exif:, re:, mark: or stars: means it must not (sunset -exif:iphone), and | between terms
  means either (exif:canon | exif:nikon). A search of one term works as before.

### Fixed

- A long message where the image should be (a file that cannot be opened, a decoder's error) is
  broken into lines inside the image area, instead of being cut off at both sides.

## [0.24.0] - 2026-10-15

### Added

- Decoder plugins: a desktop file in ~/.local/share/glimt/decoders names a program that turns a
  format Glimt does not read itself into an image, so it is listed and shown with thumbnails.
  examples/decoders has JPEG 2000 (ffmpeg) and FITS, DICOM and OpenEXR (ImageMagick); the README
  says how to write one, and which formats go into Glimt itself.
- Radiance HDR (.hdr), read by the image library Glimt has already, tone-mapped to the screen: the
  average brightness made middle grey and the highlights rolled off instead of cut.
- Decoder plugins for medicine and research in examples/decoders: NIfTI brain scans (the middle
  axial slice), whole pathology slides through OpenSlide (.svs, .ndpi, .mrxs …) and HDF5 and
  NetCDF-4 data (the first dataset of two or more dimensions). A decoder's endings may have two
  parts, as .nii.gz.
- Zeiss .lsm microscopy and .gel gel scans, which are TIFF files under other names: listed and
  shown, their first page.
- A Bio-Formats decoder in examples/decoders: microscope files as Fiji reads them (Zeiss .czi,
  Leica .lif, Nikon .nd2, Olympus .oib/.oir, ICS and more), their first plane scaled to 8 bits,
  through Bio-Formats' bfconvert.
- An MRC decoder in examples/decoders, for cryo-electron microscopy: a micrograph, or the middle
  section of a map or tomogram (.mrc, .mrcs, .map, .rec, .st, .ali), through mrcfile.
- A FITS decoder in examples/decoders, through astropy: the first image of a telescope file, also
  compressed (.fits.fz, .fits.gz), with the zscale stretch astronomers use. Decoders are read in
  the order of their file names, so when two take the same ending the first does; science.desktop
  is left for FITS and DICOM through ImageMagick alone.
- A DICOM decoder in examples/decoders, through pydicom and GDCM: X-ray, CT, MR, ultrasound,
  panoramic and intraoral X-rays, also compressed (JPEG, JPEG 2000, JPEG-LS), in the window the
  file names and with MONOCHROME1 the right way; no patient field is read out or kept.
- NeXus files (.nxs) from neutron and synchrotron sources in the HDF5 decoder, as they are HDF5.
- Decoders for graphics in examples/decoders, through ImageMagick: Photoshop (.psd, .psb) as
  saved, TGA and OpenEXR (graphics.desktop), and GIMP's .xcf with its layers put together
  (xcf.desktop); transparency kept.

### Changed

- The README, man page and manual say that remote commands reach only Glimt on the same computer,
  through a private socket, never over the network, and how to reach another computer (ssh).

## [0.23.1] - 2026-10-15

### Added

- Grey TIFFs of floats or signed numbers, as science writes them (height models, microscopy):
  shown stretched from their lowest value to their highest, on every page. Before, they could not
  be shown.
- BMP, ICO (the largest of its sizes), QOI and PNM (PBM, PGM, PPM, PAM) images, listed and
  shown as the other everyday formats.
- Alt text and Extended description in the EXIF panel: IPTC's fields for accessibility in XMP
  (Iptc4xmpCore:AltTextAccessibility and ExtDescrAccessibility), read from the sidecar or the
  image and saved to the sidecar when edited. A screen reader reads the alt text first, and the
  example AI plugin writes its description there too.

## [0.23.0] - 2026-10-15

### Added

- Screen readers such as Orca (the accessibility feature, in the packages): the menus, buttons,
  lists and dialogs, and the shown image read as its name, place, stars, keywords and comment each
  time you browse. Built without it, Glimt has none of the extra crates it needs.

## [0.22.2] - 2026-10-15

### Added

- examples/plugins: a plugin that writes a description of each selected image as its comment, made
  by a vision model on this computer (Ollama), with the README's notes on using scripts and AI
  safely.
- glimt --remote current, selection and select PATH…: a script, or an AI assistant you run, can
  ask which image is shown and which files are selected, and select files for you. Paths come with
  a NUL byte after each, so names with line breaks stay whole; select only selects, and no remote
  command changes a file.

### Security

- The folder of the remote-control sockets is made private to the user (0700), even where
  $XDG_RUNTIME_DIR is not.

### Fixed

- With both Start in the last used folder and Remember the window size and position turned off,
  the folder and window kept from before are forgotten at exit, instead of coming back when a
  setting is turned on again.
- Saving the orientation of a damaged JPEG, whose JFIF segment claims to be longer than the file,
  says the file is cut off instead of closing Glimt. Found by the new fuzz test of the orientation
  write.
- Building from source needs Rust 1.95 (egui's), not 1.89 as README said; Cargo.toml says so too,
  so an older Rust gets a clear message.
- A collection that lists a file twice shows it once, so Find Duplicates can move its checked
  files to the trash instead of saying they are no longer all in the list.

## [0.22.1] - 2026-10-15

### Changed

- Thumbnails: a file none can be made of gets a marker in the shared cache (fail/glimt-VERSION),
  as the freedesktop specification says, so it is not decoded again at each start until it
  changes. HEIC, AVIF and videos get none, as ffmpeg may come later.

### Fixed

- Rename Collection: a name that is taken only in Glimt's own collection folder is free for a
  collection elsewhere.
- Import Lightroom Catalog without $HOME: the collections are not saved, and the message says why,
  instead of landing in the folder Glimt was started from.
- Keyword tree: Remove from the tree on a level with levels below it (Places, with only
  Places|Norway|Oslo kept) removes it with them, instead of nothing.
- File list with thumbnails and no columns: it can no longer be dragged narrower than a thumbnail
  with a little of its name.
- Two Glimt of the same --name started at once after a crash: the second no longer takes the first
  one's new remote socket away.
- Auto refresh keeps the selection: when another program writes into the folder, Delete and Move
  still act on the selected files, not only the shown one.
- Video player command: a path or argument with spaces works in "quotes", as in a desktop file's
  Exec line.
- A decode asked for before the page, the colours or the turned file changed no longer takes the
  place of the new one: a TIFF page is not decoded twice, the slideshow waits for the next image,
  and the old colours or the unturned image no longer show for a moment.
- Marks and stars set in two windows at nearly the same moment: neither change is lost.
- A PNG or WebP whose EXIF Glimt cannot read can be saved turned: the EXIF is kept as it is,
  instead of the save being refused.
- A PNG or WebP saved turned leaves out its EXIF thumbnail, which other programs showed the old
  way up.

## [0.22.0] - 2026-10-15

### Added

- A Rename Many cut short by a crash or a power cut is found at the next start: Glimt offers to
  put the old names back or to finish. Before, files could be left under hidden temporary names
  and seem to be gone.
- A calendar in the Pan view (Ctrl+J): the months with images, a week to a row, each day with
  its first image and how many it has. A click on a day shows it in the timeline.

### Changed

- Building from source needs Rust 1.89 or newer (file locks).

### Security

- The release is built in a job that can only read; checksums, the signed build provenance and
  publishing happen in a job of their own that builds nothing. Before, every crate's build script
  ran where the signing token could be asked for.

### Fixed

- Saving a turned PNG or lossless WebP on a disk that filled up could replace the photo with a
  cut-off file: images are now encoded in memory and written to disk in full before they replace
  the old file. Glimt's own files are also on disk before they replace the old ones, so a crash
  never leaves an empty one.
- A setting, the keyword tree, a collection or a sidecar reached through a symbolic link (a
  dotfiles repository) had the link replaced by a plain file at the first save; it is now written
  where the link points.
- A single crafted file can no longer stall or freeze Glimt:
  - a fake RAW file made of JPEG start markers took minutes on every decode;
  - a GIF of 100,000 tiny frames froze the window, and a huge canvas took twice the limit;
  - a TIFF of 100,000 pages took minutes to count;
  - ffmpeg had no time limit and its whole output was held, gigabytes for a crafted HEIC;
  - a decoder crash ended the EXIF panel for the session, and could end a sort by EXIF date.
- Only files are images in the list. A folder named like an image (`2019.jpg`) was listed as a
  broken image, so Delete could send the whole folder to the trash; a pipe or a link to a device
  named `a.jpg` could block Glimt or fill its memory as soon as the folder opened. Such entries
  are now a folder or left out, and nothing that is not a file is ever read as an image.
- An SVG could show any local file as a picture, and read a device such as /dev/zero until
  memory ran out; a picture inside it was decoded at any size. Linked pictures are now only
  files under 64 MB, and none may claim more pixels than an image Glimt opens.
- Moving photos to another disk (a USB stick, an SD card) removed the originals as soon as the
  copies were written, before they were on the disk: pulled out right after, both could be lost.
  A copy is now on disk before the original goes, and keeps its modification time, so sorting by
  date still works after copying or moving to another disk.
- Printing to a PDF emptied the file chosen before the images were read: choosing one of the
  images being printed lost that image's page, and a write error halfway left a broken PDF in
  place of the old file. The PDF is now written beside it and takes its place when it is whole.
- With two windows open, adding a folder to the sort manager in one dropped the folders the
  other had added, and a crash while saving could leave half the list. A change now goes to the
  list as it is on disk, written whole or not at all.
- Keywords written by other programs are kept as they are:
  - Lightroom's levels above a keyword (Places, Norway for Places|Norway|Oslo) no longer
    become keyword paths of their own when Glimt saves; one written so by 0.21.0 goes again.
  - Ticking a keyword or adding keywords leaves the comment as it was, in every language.
  - Keywords that differ only in letter case ("Rose", "rose") are both kept; only a keyword
    added in another case than one the image has is left out.
- Copying, moving or renaming a photo replaced a sidecar already at the new name, with the
  keywords of another file; it is now kept, and Rename Many checks the sidecars' new names too.
- Moving on from an image could rewrite its keywords and comment without any edit: a keyword
  with a comma ("Smith, John") was split in two, a comment lost its last line break, and a JPEG
  with keywords inside got a new sidecar just from being shown. Fields left as they were shown
  are now never written.
- Editing a comment while keywords were being set on many files in the background could take
  a keyword off a file again; a tick quickly followed by an untick could leave files ticked; and
  the keyword tree paths inside an exported JPEG were lost when a box was ticked. Saving now
  writes only the fields that were edited, ticks are written in the order they were made, and
  the paths come from where the keywords do.
- Import Lightroom Catalog:
  - it looked for the wrong lock file, so a catalog open in Lightroom was read anyway;
  - a virtual copy counted as a photo of its own, so one file could get two star ratings;
  - a folder typed as `~/Pictures` or `Pictures` gave collections that opened empty: `~/` is the
    home folder now, and a relative path is left out;
  - with stars in XMP, photos deleted since got a sidecar of their own.
- / did nothing in full screen or with the tools hidden (Ctrl+H), but still turned the search
  field on: it now brings the file list back with the cursor in its search.
- Showing several folders together (`glimt /a /b`) emptied the folder tree until a refresh.
- Find Duplicates read each listed file's size on every frame, slow on a network share.
- One edited keyword or comment threw away the index of the `exif:` search: in a large folder the
  next search read every file again. Only the files changed are read again now.
- Changing the thumbnail size, Auto Rotate or colour management while thumbnails or the
  neighbouring images were being made kept some of them in the old size, turn or colours until
  Glimt started again; they are now made again in the new look.
- Scrolling fast through a search, or through the Pan view, made a thumbnail for every image
  passed instead of skipping those out of view; only the ones shown, and some around them, are
  made now.
- Rename Many held the window while it checked and renamed every file, minutes for thousands on
  a network share; it now runs in the background. It also never replaces a file another program
  made under a new name meanwhile, and checks the sidecars' new names too.
- The man page ran two entries of its FILES section into the one before, printed the
  ENVIRONMENT line twice and left out the keyword tree's file. About now credits every crate
  built in, with its licence.
- File names that do not fit in the list are cut in the middle with "…", so their end and
  extension show ("fjord_s…ise.jpg"); they were cut off at the end, also before stars.
- With the size and date columns and thumbnails, the list was too narrow to show any name: it
  is now at least wide enough for the thumbnail, a name and both columns.

## [0.21.0] - 2026-10-15

### Added

- / puts the cursor in the file name search (Go → Search File Names), and shows the field if it
  was hidden.

### Changed

- The `.deb` and `.rpm` recommend `sqlite3`, which Import Lightroom Catalog needs.
- New screenshots in the README, made by `tools/screenshots/run.sh` from generated pictures.

### Fixed

- Counts of one are singular: "1 image", "1 collection", "1 page sent", "1 image has other
  stars", where Glimt said "1 images" in the status bar, dialogs and messages.
- In the Flatpak, Import Lightroom Catalog without sqlite3 on the host said the catalog could
  not be read; it now says that sqlite3 is missing.

## [0.20.0] - 2026-10-15

### Added

- File → Import Lightroom Catalog… reads a Lightroom Classic catalog (`.lrcat`) through the
  `sqlite3` program: its collections become Glimt's collections, its keywords go into the
  keyword tree and its stars into the marks, with each of its folders where it is now. Before
  it does, it says which collections are there already and how many images have other stars,
  and asks whose stars to keep. Tested with a catalog made with Lightroom's tables, not yet
  with one from Lightroom itself.
- File → Rename Collection… and Move Collection to Trash, for the open collection. Its images
  stay where they are, and a collection is never renamed over another.

### Changed

- Every keyword is also written as a keyword tree path (lr:hierarchicalSubject), as Lightroom
  writes them: Immich reads only those, so keywords typed in the EXIF panel showed there as no
  tags. A keyword taken away takes its paths along.
- Keywords that differ only in letter case ("Oslo", "oslo") are one keyword, on an image and in
  the keyword tree; the first spelling stays. A sidecar that has one twice shows it once.

### Fixed

- With two keyword tree paths ending in the same keyword (Places|Norway|Oslo and Events|Oslo),
  turning one off took the keyword off the image although the other path was still on, and
  both boxes were ticked when only one was set.

## [0.19.0] - 2026-10-15

### Added

- The image info in full screen (I) follows a template in Preferences, as Geeqie's overlay:
  fields such as %name%, %keywords% and %Camera% (each EXIF panel label), `|` between parts
  that are left out when their fields are empty, and `\n` for a new line.

### Security

- Every action in the workflows that build and sign the releases is pinned to a commit;
  checkout and the artifact actions were pinned to a tag, which can be moved.

## [0.18.0] - 2026-10-15

### Added

- A keyword tree in the EXIF panel (Ctrl+K), as Geeqie's: keywords in levels, typed as
  Places|Norway|Oslo, each with a box that shows whether the image has it and sets it on the
  selected images, or takes it off. The level path goes into the sidecar as
  lr:hierarchicalSubject, which darktable, digiKam and Lightroom read.

### Fixed

- The Help Manual's differences from Geeqie no longer say that printing puts one image on
  each page: contact sheets of 2 to 20 came in 0.17.0.

## [0.17.5] - 2026-10-15

### Security

- ffmpeg and ffprobe open only local files of the formats Glimt lists. A file named like a
  video but holding a playlist (concat, HLS) was followed to the files or addresses it named,
  and its preview, made as soon as the list showed it, showed what it pointed to.
- Each release has SHA256SUMS and a build provenance signed by GitHub for every file, so a
  download can be checked (see Installing in the README).
- The crates are checked for known vulnerabilities every week, and Dependabot proposes updates
  of the crates and of the pinned actions.

### Changed

- Every parser of file contents is tested with thousands of damaged inputs in each test run,
  and five million every week.

## [0.17.4] - 2026-10-14

### Fixed

- A turn not saved yet went into the wrong file when Rename Many gave the shown image's old
  name to another file, and was lost when the open folder was renamed.
- Deleting, moving or renaming a PNG or WebP while its turn was being saved brought it back
  under its old name; these wait until the save is done now.
- Two windows saving the same image's turn at once could leave it corrupt: each has a
  temporary file of its own now.
- Copy and move never replace a file another window put at the destination a moment before.
- Collections keep the entries of files on a drive that is not plugged in, are not written
  over when they cannot be read, keep an entry whose move was refused, are not undone by a
  remove while being read, and Rename Many in a large collection no longer freezes the
  window (nor drops the entries when it fails).
- Find Duplicates leaves symbolic links out, so the real file is not trashed for its link.
- Keywords and a comment stored in the image itself can be cleared.
- A sidecar or the marks file that cannot be read is not written over, and keywords and
  ratings are declared where they are written in sidecars laid out as exiftool does.
- Turning a JPEG whose EXIF block is cut short no longer writes past it, and an animated GIF
  named .png or .webp is not saved as its first frame.
- Settings that a newer Glimt wrote stay when an older one saves, and a theme with a text size
  of NaN is left out.
- Comparing with a large selection no longer copies it every frame, and the colour
  conversions kept for different ICC profiles no longer grow without end.
- Sorting RAW (RAF, CR3 …) and HEIC files by EXIF date reads the first MB of each, not the
  whole file.
- A second Glimt started with the same --name at the same moment can no longer take the first
  one's socket.
- The Flatpak has the license texts, as the other packages have.

### Changed

- The release stops when the man page is not at the tag's version too, and every release test
  that expects nothing to change has one beside it where something must.
- The README has Getting started, Troubleshooting and Privacy, and SECURITY.md says how to
  report a vulnerability.
- Clearer code: tests beside the code they test, and run(), new(), Preferences and the image
  area split by job. Nothing changes for the user.

## [0.17.3] - 2026-10-14

### Fixed

- Searching in a large folder with thumbnails on no longer slows down and gathers memory:
  thumbnails are kept by the rows shown, not by the files between the first and last match.
- Pan view shows thumbnails for every day, also those far from what the file list shows,
  and no longer keeps a core busy asking for them.
- Add to Collection and moving files in a collection are quick with hundreds of thousands
  of files; before, Select All in a large folder froze the window.
- A collection keeps the images another window (or Add to Collection) put in it while it was
  open here, and a move that cannot happen (a file of that name there) keeps its entry.
- Files deleted or moved while the folder was being read no longer come back in the list.
- Two windows no longer undo each other's settings: each writes only what it changed.
- Auto Rotate on or off turns the thumbnails in the list too.
- Two windows changing the keywords of one image no longer write the same temporary file.
- The Flatpak's window has its own app ID, so Wayland shows Glimt's icon for it.
- "Open with" offers Glimt for HEIC, AVIF, JPEG XL, SVG and RAW files, and several selected
  files open in one window, at the first of them.
- The man page shows Ctrl+P, Shift+S and Ctrl+J as entries of their own.
- The .deb has Glimt's license text, and both packages name the OpenGL and xkbcommon
  libraries the window needs.

### Changed

- The release stops when the tag's version is not the one in Cargo.toml or has no section
  here, and the release tests fail when Glimt does not open a window.
- Clearer code for people reading it: names that say what they hold, App's fields and
  methods in groups by feature, one way to replace a file safely, shortcut notes that say
  when to do more. Nothing changes for the user.

## [0.17.2] - 2026-10-14

### Added

- An AppImage in each release, `glimt-X.Y.Z-x86_64.AppImage`: one file that runs on systems
  with glibc 2.28 or newer, as the tar.gz does. New Window starts the AppImage again.

### Fixed

- A file that claims a huge size (a broken or crafted GIF, WebP or progressive JPEG) no longer
  closes Glimt by asking for gigabytes: it is refused with "image too large". The limit, 512 MB
  decoded, which PNG and TIFF had already, now holds for every format: a WebP with alpha larger
  than about 11,500×11,500, or a progressive JPEG over about 180 megapixels, is refused too.
- Turning an animated PNG is refused, as for animated WebP; before, it was saved as its first
  frame and lost the animation.
- A second Glimt started with the same `--name` no longer takes over the first one's remote
  socket, which left the first one unreachable once the second closed. It says so and takes
  no commands.

### Security

- The release workflow pins the actions from others to a commit, and only the jobs that
  publish get a token that can write releases.

## [0.17.1] - 2026-10-14

### Fixed

- With Save orientation on, a turn could be saved into another file: one in the new folder
  when another folder opened, or a neighbour when the list changed by a delete, a refresh or
  random order in a slideshow; deleting the last image of the list could close Glimt. The
  turn is now saved before the folder or the list changes.
- Rename, Rename Many and a delete confirmation act on the files they asked about: a
  slideshow step, `--remote next` or an auto refresh while the dialog was open made them
  rename or trash other files. Now the slideshow waits, and the answer is refused with a
  notice if the list or the shown image changed.
- Saving a turn through a symbolic link turns the file it points to; before, the link was
  replaced by a turned copy and the file stayed as it was.
- Turning a JPEG whose orientation field holds several values (a broken or crafted file) is
  refused; before, two bytes of the picture could be overwritten.
- A JPEG with an empty APP1 segment no longer stops the EXIF panel for the rest of the
  session.

### Changed

- The code is split into modules (colour, config, decode, files, save, external programs,
  actions) and the window's frame into a method per part; nothing changes for the user.

## [0.17.0] - 2026-10-14

### Added

- The slideshow fades from one image to the next, in every pane of a layout: Short (0.4 s,
  the default), Long (1 s) or Off in Preferences, or --fade off|short|long. Browsing by hand
  still shows the next image at once, and CPU use Power saving turns fading off.
- A film strip in full screen: with the pointer at the bottom of the screen, thumbnails of
  the images before and after the shown one, which is outlined; a click shows that image.
  Not in kiosk mode.
- Printing several images on a page, as Geeqie's contact sheet: Images per page 1, 2, 4, 6,
  9, 12 or 20 in the Print dialog, in a grid with each file name below (cut to fit). The
  images are scaled to their cell, so the PDF stays small.

### Changed

- The exif: search index and pan view read the files on two threads at most when Glimt uses
  one malloc arena (the default): more threads waited for each other in the allocator, and
  2,000 files took 551 ms on four threads against 128 ms on two. Find Duplicates, which
  spends its time decoding, still uses every core.

## [0.16.0] - 2026-10-14

### Added

- glimt --kiosk for a picture screen: full screen with only the image; browsing, zoom,
  layouts and the slideshow work, but no menus or panels, nothing that changes files, and
  Escape, Ctrl+Q and closing the window are refused. glimt --remote quit ends it. The man
  page says how to run it as a kiosk session (cage, GNOME Kiosk).
- CPU use in Preferences, below Memory use: Power saving (thumbnails one at a time;
  searches, the EXIF index, Find Duplicates and pan view on two cores), Balanced (the
  default, as before) or Full (thumbnails on every core too). It takes effect at once.
- Several folders as one list, for a slideshow across folders that are not inside each
  other: glimt --slideshow ~/Holiday ~/Family, File → Open Several Folders…, or Show Together
  with These Images in a folder's right-click menu. Names show as folder/file, random order
  mixes all of them, and Include Subfolders takes in the folders below each.

### Changed

- With several panes (a layout, or Compare), the status bar tells about the pane under the
  pointer, which gets a thin outline, else the first: its size, bytes, place in the list and
  its own zoom, with a small map of the panes beside it that shows which pane it is.

## [0.15.0] - 2026-10-13

### Added

- View → Show Hidden Files lists files and folders whose names start with a dot, as Geeqie's
  setting; off by default. Hidden images were listed before, hidden folders not.
- Layouts: L changes to the next layout, U to two above each other and Y back to one image, as
  in Geeqie. A click on a pane makes its image the shown one, and zoom and moving a zoomed
  image apply to every pane, at full resolution when zoomed in.
- The mouse wheel and dragging work over every pane, and over the compared half (E); Alt+arrow
  makes the image in the pane beside, above or below the shown one, as Geeqie's Alt+arrows
  move between panes.
- Case beside the search field when it is a regular expression always (Preferences), as the
  checkbox of Geeqie's file filter: upper and lower case told apart.
- Start options before the file or folder: --slideshow, --random, --fullscreen and
  --layout 1|2x1|1x2|2x2, for example glimt --fullscreen --layout 2x2 --random --slideshow
  ~/Pictures. Random order and the layout are kept, as the View menu keeps them.
- glimt --version (or -V) prints the version.
- Named instances: glimt --name left starts a Glimt called left (shown in its title), and
  glimt --name left --remote slideshow reaches only that one.
- random as a remote command: glimt --remote random turns random order on or off.

## [0.14.0] - 2026-10-13

### Added

- Memory use in Preferences: Low, Medium (the default) or High set preloading, the images decoded
  at once, the limit for animations and the malloc arena together; Details shows them, and
  other values are Custom. Low takes about 40 % less memory at its peak (173 against 286 MB for
  a 12 MP photo); Medium or High keep browsing quick on slow storage such as SMB or NFS.

### Changed

- A JPEG much larger than the window is decoded at 1/2, 1/4 or 1/8 of its size while decoding,
  instead of whole and then scaled down: a 12 MP photo takes 6 MB instead of 44 MB on its way to
  the window and about a third less time, and the peak memory while browsing photos drops from
  about 286 to 180 MB. Zoom 1:1 still shows every pixel.
- Thumbnails of JPEG files are made the same way, at 1/8: under 1 MB each instead of 38 MB for a
  12 MP photo, and a third faster.
- The JPEG preview in a RAW file is decoded the same way, for the window and for thumbnails: the
  peak memory while browsing RAW files drops from about 300 to 180 MB.

## [0.13.0] - 2026-10-13

### Added

- Regular expressions in the search field: re: for file names, exif:re: for the EXIF, keywords
  and comments, ignoring case. A pattern that is not one says why under the field.
- A setting for the search field: fuzzy (the default) or a regular expression always, from the
  first letter and in list order, as Geeqie's file filter.
- Folders can be renamed or moved to the trash with all in them: right-click a folder in the
  list or the folder tree. Renaming the open folder, or one above it, follows it.
- A Types menu beside the sort menu, as the file classes of Geeqie's file filter: the list shows
  images, RAW files and videos, or only some of them. A file opened directly is always listed.

### Fixed

- Menus taller than the window scroll, instead of running off it or over the menu bar.
- With the desktop's screen profile, the first images are no longer shown in sRGB and a moment
  later again in the screen's colours: at start they wait for colord, at most 150 ms.

## [0.12.0] - 2026-10-13

### Added

- A screen profile (Preferences → Colour management → Choose…): photos are converted from their
  own ICC profile straight to the screen's, for calibrated and wide-gamut screens. Without one
  nothing changes: the screen is taken to be sRGB.
- View → Colour Management, as in Geeqie: the profile of images without one (sRGB, Adobe RGB,
  Display P3 or a file), and whether an image's own profile is used. A photo whose EXIF says
  Adobe RGB, as from a camera set to it, is shown as Adobe RGB. The EXIF panel says which
  profile an image is shown from.
- The desktop's screen profile, from colord as GNOME and KDE set it, on X and Wayland; it goes
  before a chosen one, and can be turned off under View → Colour Management.
- The rendering intent under View → Colour Management (perceptual, relative colorimetric,
  saturation, absolute colorimetric), for ICC profiles with tables for each.

### Changed

- The Dark theme has a look of its own: deeper neutral greys and its own blue, instead of the
  desktop's accent, so it no longer looks the same as Desktop on a dark desktop.
- The Light theme likewise: soft neutral greys and its own deeper blue, instead of the
  desktop's accent, so it no longer looks the same as Desktop on a light desktop.
- Themes are easier to find: View → Theme lists them, and Theme comes first in Preferences.

### Fixed

- Pan view said "1 images" for a day or a list with one image.

## [0.11.1] - 2026-10-12

### Added

- A Flatpak bundle, `glimt-X.Y.Z-x86_64.flatpak`, in each release.

### Changed

- Find Duplicates by dimensions reads a JPEG's size from the start of the file, not the whole
  file: much faster in large folders and on network shares.
- Find Duplicates by similarity rules out most pairs before comparing them in full, so large
  folders no longer take hours.
- Printing writes the PDF page by page, to the printer or the file, instead of holding it all in
  memory.

### Fixed

- Find Duplicates could move the shown image to the trash, instead of the checked files, when
  the list had changed since they were checked.
- Keywords added to many files in the background could undo a rating or comment saved meanwhile
  in the same sidecar, or the reverse.
- Adding to a collection that could not be read replaced it with only the new images.
- A file in a subfolder or a collection that could not be deleted stayed hidden, and a collection
  was saved without it.
- The pan view showed the old days after the list changed order (another sort, random order),
  and a click could open another image.
- The sort manager lost folders whose names are not UTF-8.
- In the Flatpak, two windows could write the same temporary collection file.

## [0.11.0] - 2026-10-12

### Added

- Layouts (View → Layout): two images side by side, two above each other, or four, also in
  full screen and in the slideshow, which changes them all together or one at a time; the
  file names in every pane or none.
- Themes (Preferences → Theme): Dark (the default), Light, Desktop, Nord, and High Contrast
  and Contrast for low vision. Own themes are `key=value` files in `~/.config/glimt/themes`;
  Save as Theme… starts one from the look shown.

### Changed

- A newer look: the Inter typeface, Phosphor icons, rounder and roomier widgets, and the
  desktop's accent colour.

### Fixed

- Open Collection (O) failed before the first collection was made, as its folder was not there.
- The release build no longer warns that Zig's linker ignores an optimisation setting.

## [0.10.0] - 2026-10-12

### Added

- Collections, as in Geeqie: lists of images from any folders, made with C or File → Add to
  Collection and opened with O or File → Collections, shown in the file list. They are Geeqie
  `.gqv` files, so Geeqie's collections open too.
- Find Duplicates (D), as in Geeqie: groups of the images in the list that are identical, have
  the same name, size or dimensions, or look alike; checked files go to the trash.
- Keywords and a comment for each image, as in Geeqie, in the EXIF panel (Ctrl+K, Alt+K):
  saved to the XMP sidecar `photo.jpg.xmp` that darktable and digiKam read, and found by
  `exif:` searches. Keywords inside the image are shown too, and can be added to many files.
- Printing (Ctrl+P), as in Geeqie: the selected images one per page, to a printer through CUPS
  or into a PDF file, on A4 or Letter, with the file names below if chosen.
- Pan view (Ctrl+J), as Geeqie's timeline: the images of the list as thumbnails under a
  heading for each day, by file or EXIF date; fast also with 300,000 files.
- Plugins, as in Geeqie: desktop files in `~/.local/share/glimt/plugins` run their command on
  the selected files from Edit → Plugins, and the files are shown again afterwards.
- The sort manager (Shift+S), as in Geeqie: a list of folders on the right; a click on one
  copies or moves the selected files there.

### Changed

- Renaming, moving, copying and deleting take a file's XMP sidecar along.
- The release workflow stops on crates with known vulnerabilities (`cargo audit`), and no
  longer uses actions that run on Node.js 20.

## [0.9.4] - 2026-10-12

### Changed

- A PNG or WebP turned and saved keeps its EXIF block (camera, date, place), also a lossy
  WebP, and its orientation is set upright, as the pixels are saved as the view showed them.
  Files with EXIF were left alone before.
- Sorting by EXIF date and the `exif:` search read only the start of a JPEG, where its EXIF
  block is, not the whole file: much faster in large folders and on network shares.
- With Auto Rotate Using EXIF off, new thumbnails are no longer saved to the shared cache,
  where the file manager showed them on their side.
- A message from a background job keeps the selection; only a failed delete or move reads the
  folder again.
- Faster in large folders: "Sort by number", the status bar and slideshow while searching, and
  the total size in the list with subfolders, which no longer holds a second list of the tree.
- The release workflow uses other projects' actions pinned to a commit.

### Fixed

- Two images with the same name and another extension (`a.png`, `a.webp`) saved turned at the
  same time could replace one with the other's bytes.
- A PNG or WebP turned again, or saved again, while it was still being saved could end up
  broken or turned twice; a decoder crash while saving left the busy pointer on.
- Rename Many failing halfway left files under hidden temporary names; the renames done are
  now undone, and the message names the file instead of a temporary name.
- After an image was saved turned, the status bar and the list still showed its old size.
- Moved files stayed in the list with subfolders, and files moved or copied into a folder the
  list shows only appeared with auto refresh on.
- In the Flatpak, a window opened with Ctrl+N took over the first one's remote control, and
  windows could write the same temporary marks, config or thumbnail file.
- Values from ffprobe that are not numbers no longer reach ffmpeg's filter for HEIC photos.

## [0.9.3] - 2026-10-12

### Added

- A Flatpak manifest, `flatpak/io.github.thornbux.Glimt.yml`, to build a Flatpak from the source.

### Changed

- Saving the rotation of a PNG or WebP runs in the background, so a large one no longer freezes
  the window; files with an EXIF block are left alone, as saving them again would lose it.
- "Open With" reads the applications in the background.

### Fixed

- An SVG claiming a huge size, or a huge JPEG XL or RAW preview, could use gigabytes of memory
  and end Glimt; SVGs are drawn at most 8192 pixels wide, the others refused above 512 MB.
- A decoder crashing on a broken file stopped all later images or thumbnails.
- Marks and stars set in two Glimt windows were lost from the one that saved first.
- A wrong password for a network share was sent again at every prompt.
- Messages from background jobs reopened the folder, which ended random order and the list
  with subfolders, and the message itself disappeared before it was seen.
- Renaming a file in a subfolder, in the list with subfolders, moved it to the top folder.

## [0.9.2] - 2026-10-12

### Added

- An `.rpm` package for Fedora and RHEL in each release.

### Fixed

- The `.deb` asked for glibc 2.34 although Glimt needs only 2.28, so it would not install on
  Debian 10 and 11 or Ubuntu 20.04.

## [0.9.1] - 2026-10-12

### Added

- A manual page, `docs/glimt.1`.
- Release packages: a `.deb` and a `.tar.gz` with every feature, for glibc 2.28 and newer.

### Changed

- New thumbnails are saved to the shared cache (`~/.cache/thumbnails`) by default, as file
  managers do; Preferences can turn it off.

## [0.9.0] - 2026-10-12

The first release. Glimt is not 1.0 yet: it is in daily use, but expect rough edges.

### Viewing

- Fast browsing with the images on each side decoded in advance, scaled to the window; full
  resolution only when zoomed in.
- Folders of any size: the file list draws only what is visible, also with 300,000 files.
- Zoom, fit, 1:1, keep zoom between images, full screen, rotate, mirror and flip the view.
- Formats: JPEG, PNG, WebP, GIF and TIFF, animated GIF and WebP, pages of multi-page TIFFs, and
  camera RAW files (CR2, CR3, NEF, ARW, DNG, ORF, RAF, RW2, PEF and more) by their embedded
  preview.
- Optional features: video previews (`video`), HEIC (`heic`), AVIF (`avif`), JPEG XL (`jxl`),
  SVG (`svg`), and Geeqie's marks and stars (`marks`); `full` has all of them.
- Colour management: embedded ICC profiles converted to sRGB.
- Compare two images side by side, at the same zoom.
- Histogram, image information over the image, EXIF panel and a window with every EXIF field;
  the GPS position opens a map.
- Slideshow with random order, repeat, and optionally the images of all subfolders.

### Finding and organising

- File list as rows or a grid of thumbnails, in three sizes, from the shared freedesktop cache.
- Folder list or tree, folder path field, network shares (`smb://`, `sftp://`) mounted with gio.
- Fuzzy search on file names, search in EXIF (`exif:`), and with marks, by mark and stars.
- Sorting by name, number, date, EXIF date, size and extension.
- Copy, move, rename (several files with a pattern), delete to the trash or permanently.
- Save the rotation to the file: JPEG through its EXIF orientation without touching the pixels,
  PNG and WebP without further loss.
- Stars also to XMP sidecars for darktable and digiKam.
- Copy the image or the files to the clipboard, open with another application, drop files on the
  window.

### Control

- Geeqie's keyboard shortcuts, with every difference listed in the help; own shortcuts in
  Preferences.
- Remote control from the command line: `glimt --remote` and `--remote-all`.
- Remembers the folder, window size and position.

[Unreleased]: https://github.com/thornbux/glimt/compare/v1.9.0...HEAD
[1.9.0]: https://github.com/thornbux/glimt/compare/v1.8.1...v1.9.0
[1.8.1]: https://github.com/thornbux/glimt/compare/v1.8.0...v1.8.1
[1.8.0]: https://github.com/thornbux/glimt/compare/v1.7.0...v1.8.0
[1.7.0]: https://github.com/thornbux/glimt/compare/v1.6.0...v1.7.0
[1.6.0]: https://github.com/thornbux/glimt/compare/v1.5.0...v1.6.0
[1.5.0]: https://github.com/thornbux/glimt/compare/v1.4.0...v1.5.0
[1.4.0]: https://github.com/thornbux/glimt/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/thornbux/glimt/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/thornbux/glimt/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/thornbux/glimt/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/thornbux/glimt/compare/v0.144.1...v1.0.0
[0.144.1]: https://github.com/thornbux/glimt/compare/v0.144.0...v0.144.1
[0.144.0]: https://github.com/thornbux/glimt/compare/v0.143.0...v0.144.0
[0.143.0]: https://github.com/thornbux/glimt/compare/v0.142.0...v0.143.0
[0.142.0]: https://github.com/thornbux/glimt/compare/v0.141.0...v0.142.0
[0.141.0]: https://github.com/thornbux/glimt/compare/v0.140.0...v0.141.0
[0.140.0]: https://github.com/thornbux/glimt/compare/v0.139.0...v0.140.0
[0.139.0]: https://github.com/thornbux/glimt/compare/v0.138.0...v0.139.0
[0.138.0]: https://github.com/thornbux/glimt/compare/v0.137.0...v0.138.0
[0.137.0]: https://github.com/thornbux/glimt/compare/v0.136.0...v0.137.0
[0.136.0]: https://github.com/thornbux/glimt/compare/v0.135.0...v0.136.0
[0.135.0]: https://github.com/thornbux/glimt/compare/v0.134.0...v0.135.0
[0.134.0]: https://github.com/thornbux/glimt/compare/v0.133.0...v0.134.0
[0.133.0]: https://github.com/thornbux/glimt/compare/v0.132.0...v0.133.0
[0.132.0]: https://github.com/thornbux/glimt/compare/v0.131.0...v0.132.0
[0.131.0]: https://github.com/thornbux/glimt/compare/v0.130.0...v0.131.0
[0.130.0]: https://github.com/thornbux/glimt/compare/v0.129.0...v0.130.0
[0.129.0]: https://github.com/thornbux/glimt/compare/v0.128.0...v0.129.0
[0.128.0]: https://github.com/thornbux/glimt/compare/v0.127.0...v0.128.0
[0.127.0]: https://github.com/thornbux/glimt/compare/v0.126.0...v0.127.0
[0.126.0]: https://github.com/thornbux/glimt/compare/v0.125.0...v0.126.0
[0.125.0]: https://github.com/thornbux/glimt/compare/v0.124.0...v0.125.0
[0.124.0]: https://github.com/thornbux/glimt/compare/v0.123.0...v0.124.0
[0.123.0]: https://github.com/thornbux/glimt/compare/v0.122.0...v0.123.0
[0.122.0]: https://github.com/thornbux/glimt/compare/v0.121.0...v0.122.0
[0.121.0]: https://github.com/thornbux/glimt/compare/v0.120.0...v0.121.0
[0.120.0]: https://github.com/thornbux/glimt/compare/v0.119.0...v0.120.0
[0.119.0]: https://github.com/thornbux/glimt/compare/v0.118.0...v0.119.0
[0.118.0]: https://github.com/thornbux/glimt/compare/v0.117.0...v0.118.0
[0.117.0]: https://github.com/thornbux/glimt/compare/v0.116.0...v0.117.0
[0.116.0]: https://github.com/thornbux/glimt/compare/v0.115.0...v0.116.0
[0.115.0]: https://github.com/thornbux/glimt/compare/v0.114.0...v0.115.0
[0.114.0]: https://github.com/thornbux/glimt/compare/v0.113.0...v0.114.0
[0.113.0]: https://github.com/thornbux/glimt/compare/v0.112.0...v0.113.0
[0.112.0]: https://github.com/thornbux/glimt/compare/v0.111.0...v0.112.0
[0.111.0]: https://github.com/thornbux/glimt/compare/v0.110.0...v0.111.0
[0.110.0]: https://github.com/thornbux/glimt/compare/v0.109.0...v0.110.0
[0.109.0]: https://github.com/thornbux/glimt/compare/v0.108.0...v0.109.0
[0.108.0]: https://github.com/thornbux/glimt/compare/v0.107.0...v0.108.0
[0.107.0]: https://github.com/thornbux/glimt/compare/v0.106.0...v0.107.0
[0.106.0]: https://github.com/thornbux/glimt/compare/v0.105.0...v0.106.0
[0.105.0]: https://github.com/thornbux/glimt/compare/v0.104.0...v0.105.0
[0.104.0]: https://github.com/thornbux/glimt/compare/v0.103.0...v0.104.0
[0.103.0]: https://github.com/thornbux/glimt/compare/v0.102.0...v0.103.0
[0.102.0]: https://github.com/thornbux/glimt/compare/v0.101.0...v0.102.0
[0.101.0]: https://github.com/thornbux/glimt/compare/v0.100.0...v0.101.0
[0.100.0]: https://github.com/thornbux/glimt/compare/v0.99.0...v0.100.0
[0.99.0]: https://github.com/thornbux/glimt/compare/v0.98.0...v0.99.0
[0.98.0]: https://github.com/thornbux/glimt/compare/v0.97.0...v0.98.0
[0.97.0]: https://github.com/thornbux/glimt/compare/v0.96.0...v0.97.0
[0.96.0]: https://github.com/thornbux/glimt/compare/v0.95.2...v0.96.0
[0.95.2]: https://github.com/thornbux/glimt/compare/v0.95.1...v0.95.2
[0.95.1]: https://github.com/thornbux/glimt/compare/v0.95.0...v0.95.1
[0.95.0]: https://github.com/thornbux/glimt/compare/v0.94.0...v0.95.0
[0.94.0]: https://github.com/thornbux/glimt/compare/v0.93.0...v0.94.0
[0.93.0]: https://github.com/thornbux/glimt/compare/v0.92.0...v0.93.0
[0.92.0]: https://github.com/thornbux/glimt/compare/v0.91.0...v0.92.0
[0.91.0]: https://github.com/thornbux/glimt/compare/v0.90.0...v0.91.0
[0.90.0]: https://github.com/thornbux/glimt/compare/v0.89.0...v0.90.0
[0.89.0]: https://github.com/thornbux/glimt/compare/v0.88.0...v0.89.0
[0.88.0]: https://github.com/thornbux/glimt/compare/v0.87.0...v0.88.0
[0.87.0]: https://github.com/thornbux/glimt/compare/v0.86.0...v0.87.0
[0.86.0]: https://github.com/thornbux/glimt/compare/v0.85.0...v0.86.0
[0.85.0]: https://github.com/thornbux/glimt/compare/v0.84.0...v0.85.0
[0.84.0]: https://github.com/thornbux/glimt/compare/v0.83.0...v0.84.0
[0.83.0]: https://github.com/thornbux/glimt/compare/v0.82.0...v0.83.0
[0.82.0]: https://github.com/thornbux/glimt/compare/v0.81.1...v0.82.0
[0.81.1]: https://github.com/thornbux/glimt/compare/v0.81.0...v0.81.1
[0.81.0]: https://github.com/thornbux/glimt/compare/v0.80.1...v0.81.0
[0.80.1]: https://github.com/thornbux/glimt/compare/v0.80.0...v0.80.1
[0.80.0]: https://github.com/thornbux/glimt/compare/v0.79.0...v0.80.0
[0.79.0]: https://github.com/thornbux/glimt/compare/v0.78.0...v0.79.0
[0.78.0]: https://github.com/thornbux/glimt/compare/v0.77.0...v0.78.0
[0.77.0]: https://github.com/thornbux/glimt/compare/v0.76.0...v0.77.0
[0.76.0]: https://github.com/thornbux/glimt/compare/v0.75.0...v0.76.0
[0.75.0]: https://github.com/thornbux/glimt/compare/v0.74.0...v0.75.0
[0.74.0]: https://github.com/thornbux/glimt/compare/v0.73.0...v0.74.0
[0.73.0]: https://github.com/thornbux/glimt/compare/v0.72.0...v0.73.0
[0.72.0]: https://github.com/thornbux/glimt/compare/v0.71.0...v0.72.0
[0.71.0]: https://github.com/thornbux/glimt/compare/v0.70.0...v0.71.0
[0.70.0]: https://github.com/thornbux/glimt/compare/v0.69.0...v0.70.0
[0.69.0]: https://github.com/thornbux/glimt/compare/v0.68.0...v0.69.0
[0.68.0]: https://github.com/thornbux/glimt/compare/v0.67.0...v0.68.0
[0.67.0]: https://github.com/thornbux/glimt/compare/v0.66.1...v0.67.0
[0.66.1]: https://github.com/thornbux/glimt/compare/v0.66.0...v0.66.1
[0.66.0]: https://github.com/thornbux/glimt/compare/v0.65.1...v0.66.0
[0.65.1]: https://github.com/thornbux/glimt/compare/v0.65.0...v0.65.1
[0.65.0]: https://github.com/thornbux/glimt/compare/v0.64.0...v0.65.0
[0.64.0]: https://github.com/thornbux/glimt/compare/v0.63.0...v0.64.0
[0.63.0]: https://github.com/thornbux/glimt/compare/v0.62.0...v0.63.0
[0.62.0]: https://github.com/thornbux/glimt/compare/v0.61.0...v0.62.0
[0.61.0]: https://github.com/thornbux/glimt/compare/v0.60.0...v0.61.0
[0.60.0]: https://github.com/thornbux/glimt/compare/v0.59.0...v0.60.0
[0.59.0]: https://github.com/thornbux/glimt/compare/v0.58.0...v0.59.0
[0.58.0]: https://github.com/thornbux/glimt/compare/v0.57.0...v0.58.0
[0.57.0]: https://github.com/thornbux/glimt/compare/v0.56.0...v0.57.0
[0.56.0]: https://github.com/thornbux/glimt/compare/v0.55.0...v0.56.0
[0.55.0]: https://github.com/thornbux/glimt/compare/v0.54.0...v0.55.0
[0.54.0]: https://github.com/thornbux/glimt/compare/v0.53.0...v0.54.0
[0.53.0]: https://github.com/thornbux/glimt/compare/v0.52.0...v0.53.0
[0.52.0]: https://github.com/thornbux/glimt/compare/v0.51.0...v0.52.0
[0.51.0]: https://github.com/thornbux/glimt/compare/v0.50.0...v0.51.0
[0.50.0]: https://github.com/thornbux/glimt/compare/v0.49.0...v0.50.0
[0.49.0]: https://github.com/thornbux/glimt/compare/v0.48.0...v0.49.0
[0.48.0]: https://github.com/thornbux/glimt/compare/v0.47.0...v0.48.0
[0.47.0]: https://github.com/thornbux/glimt/compare/v0.46.0...v0.47.0
[0.46.0]: https://github.com/thornbux/glimt/compare/v0.45.0...v0.46.0
[0.45.0]: https://github.com/thornbux/glimt/compare/v0.44.0...v0.45.0
[0.44.0]: https://github.com/thornbux/glimt/compare/v0.43.2...v0.44.0
[0.43.2]: https://github.com/thornbux/glimt/compare/v0.43.1...v0.43.2
[0.43.1]: https://github.com/thornbux/glimt/compare/v0.43.0...v0.43.1
[0.43.0]: https://github.com/thornbux/glimt/compare/v0.42.2...v0.43.0
[0.42.2]: https://github.com/thornbux/glimt/compare/v0.42.1...v0.42.2
[0.42.1]: https://github.com/thornbux/glimt/compare/v0.42.0...v0.42.1
[0.42.0]: https://github.com/thornbux/glimt/compare/v0.41.1...v0.42.0
[0.41.1]: https://github.com/thornbux/glimt/compare/v0.41.0...v0.41.1
[0.41.0]: https://github.com/thornbux/glimt/compare/v0.40.1...v0.41.0
[0.40.1]: https://github.com/thornbux/glimt/compare/v0.40.0...v0.40.1
[0.40.0]: https://github.com/thornbux/glimt/compare/v0.39.0...v0.40.0
[0.39.0]: https://github.com/thornbux/glimt/compare/v0.38.5...v0.39.0
[0.38.5]: https://github.com/thornbux/glimt/compare/v0.38.4...v0.38.5
[0.38.4]: https://github.com/thornbux/glimt/compare/v0.38.3...v0.38.4
[0.38.3]: https://github.com/thornbux/glimt/compare/v0.38.2...v0.38.3
[0.38.2]: https://github.com/thornbux/glimt/compare/v0.38.1...v0.38.2
[0.38.1]: https://github.com/thornbux/glimt/compare/v0.38.0...v0.38.1
[0.38.0]: https://github.com/thornbux/glimt/compare/v0.37.2...v0.38.0
[0.37.2]: https://github.com/thornbux/glimt/compare/v0.37.1...v0.37.2
[0.37.1]: https://github.com/thornbux/glimt/compare/v0.37.0...v0.37.1
[0.37.0]: https://github.com/thornbux/glimt/compare/v0.36.1...v0.37.0
[0.36.1]: https://github.com/thornbux/glimt/compare/v0.36.0...v0.36.1
[0.36.0]: https://github.com/thornbux/glimt/compare/v0.35.0...v0.36.0
[0.35.0]: https://github.com/thornbux/glimt/compare/v0.34.1...v0.35.0
[0.34.1]: https://github.com/thornbux/glimt/compare/v0.34.0...v0.34.1
[0.34.0]: https://github.com/thornbux/glimt/compare/v0.33.0...v0.34.0
[0.33.0]: https://github.com/thornbux/glimt/compare/v0.32.0...v0.33.0
[0.32.0]: https://github.com/thornbux/glimt/compare/v0.31.0...v0.32.0
[0.31.0]: https://github.com/thornbux/glimt/compare/v0.30.0...v0.31.0
[0.30.0]: https://github.com/thornbux/glimt/compare/v0.29.0...v0.30.0
[0.29.0]: https://github.com/thornbux/glimt/compare/v0.28.0...v0.29.0
[0.28.0]: https://github.com/thornbux/glimt/compare/v0.27.0...v0.28.0
[0.27.0]: https://github.com/thornbux/glimt/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/thornbux/glimt/compare/v0.25.1...v0.26.0
[0.25.1]: https://github.com/thornbux/glimt/compare/v0.25.0...v0.25.1
[0.25.0]: https://github.com/thornbux/glimt/compare/v0.24.2...v0.25.0
[0.24.2]: https://github.com/thornbux/glimt/compare/v0.24.1...v0.24.2
[0.24.1]: https://github.com/thornbux/glimt/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/thornbux/glimt/compare/v0.23.1...v0.24.0
[0.23.1]: https://github.com/thornbux/glimt/compare/v0.23.0...v0.23.1
[0.23.0]: https://github.com/thornbux/glimt/compare/v0.22.2...v0.23.0
[0.22.2]: https://github.com/thornbux/glimt/compare/v0.22.1...v0.22.2
[0.22.1]: https://github.com/thornbux/glimt/compare/v0.22.0...v0.22.1
[0.22.0]: https://github.com/thornbux/glimt/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/thornbux/glimt/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/thornbux/glimt/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/thornbux/glimt/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/thornbux/glimt/compare/v0.17.5...v0.18.0
[0.17.5]: https://github.com/thornbux/glimt/compare/v0.17.4...v0.17.5
[0.17.4]: https://github.com/thornbux/glimt/compare/v0.17.3...v0.17.4
[0.17.3]: https://github.com/thornbux/glimt/compare/v0.17.2...v0.17.3
[0.17.2]: https://github.com/thornbux/glimt/compare/v0.17.1...v0.17.2
[0.17.1]: https://github.com/thornbux/glimt/compare/v0.17.0...v0.17.1
[0.17.0]: https://github.com/thornbux/glimt/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/thornbux/glimt/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/thornbux/glimt/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/thornbux/glimt/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/thornbux/glimt/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/thornbux/glimt/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/thornbux/glimt/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/thornbux/glimt/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/thornbux/glimt/compare/v0.9.4...v0.10.0
[0.9.4]: https://github.com/thornbux/glimt/compare/v0.9.3...v0.9.4
[0.9.3]: https://github.com/thornbux/glimt/compare/v0.9.2...v0.9.3
[0.9.2]: https://github.com/thornbux/glimt/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/thornbux/glimt/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/thornbux/glimt/releases/tag/v0.9.0
