# Releasing Glimt

The steps of a release, and how the packages are built and checked. The rules a release follows (the
two tracks, the audit before the tag, the release tests on the tagged commit), the bar its findings
are ranked against and the limits decided are below. Only the maintainer decides that a release is
made: no version, tag or push for a release happens without the maintainer asking for it, or the
standing authorization below covering it.

## The rules a release follows

- **A minor release (X.Y.0)** has one main thing, a feature or a piece of structural work, and small
  fixes beside it. What else is ready waits for the next one: the time an audit takes grows faster
  than the change it reads.
- **A dot release (X.Y.Z)** fixes only *must fix* bugs of the release before it, nothing else: no
  hardening, no refactoring, no feature. What else is found waits: a should fix for the next minor,
  and hardening until it has a reason (*Hardening waits for a reason*). A must fix still closes its
  whole class at the root, as docs/CODE_STYLE.md, *Fix the root, once*, says: the should findings of
  the same class, which that one fix in the shared place also closes, go with it. Findings of other
  classes wait.
- **Audited before the tag, not after.** The audit reads the diff without the author's
  conclusions (another agent, or another session). It has two ordinary rounds, decided by the
  maintainer on 2026-12-25:
  1. Round 1 reads all the release's own changes (everything since the last tag). What it finds
     that must or should be fixed (*What must be fixed, and when*) is fixed on the release branch.
  2. Round 2 reads those fixes, and all text of the release. After it, only a must fix holds the
     release back. A should fix becomes an issue for the next minor release, except a wrong text,
     which is corrected at once, and hardening an issue as always.

  A must fix found in round 2 or later is fixed, and its fix is read by one more round, until no
  must fix is left. A release is never tagged with a must fix known.
- **A fix that brings a new fault is taken out, not patched.** When an audit, a test or a dry run
  finds a fault that a fix of this release made, that fix is reverted and its finding becomes an
  issue, unless the finding is a must fix or the release would then be worse than the last one.
  Those are fixed at the root.
- **Text has no round of its own.** The CHANGELOG, comments and documents are read once, in
  round 2. A wrong line found there is corrected by the main session from the auditor's text, and no
  round follows for it.
- **The tests start early.** Once the features are merged, the dry run, the release tests and the
  tests under load (the unit tests of the modules it changes, again and again on a computer kept
  busy) run beside the audit, so that what they find is fixed with its findings.
- **The release tests run on the very commit that gets the tag**
  (`tools/release-tests/run.sh`). A change after the run means a new run, also for a release on
  the same day as the last one.
- **Only the maintainer starts a release.** A branch may be pushed for CI at any time. `main`,
  a tag, a version bump and the website change only when the maintainer asks, or under the
  standing authorization below.
- **A standing authorization.** Since 2026-11-28 the maintainer has authorized each next
  planned release to be rolled out without asking for the bump, the tag, `main` or the website,
  once its audit is done with no must fix known and every check is green (GitHub's own run of the
  release tests is not waited for, see *The steps*), until the maintainer withdraws it. It does
  not cover 1.0: its work, branch, bump and tag wait for the maintainer's explicit yes.
  Everything else is asked as before (AGENTS.md, *What an agent decides, and what it asks*),
  and a red check stops the rollout and is reported.

## What must be fixed, and when

Audits always find more; this is the bar their findings are ranked against, so a release is
not spent polishing whatever the last one dug up.

- **Must fix** — blocks a release, and is the only reason for a dot release:
  - a user's file or sidecar lost, changed or written over wrongly, or its marks, stars or
    collection entry lost or put on another file in ordinary use (after a sudden end of Glimt
    in the middle of a job, Glimt's own data is best effort: [0011](adr/0011-after-a-sudden-end.md));
  - a crash, or a window or operation that hangs, in normal use;
  - a wrong result in normal use: another file shown, saved, moved or deleted than the one
    meant, a feature that does not do what it says;
  - a security hole with a realistic way in: a file or folder that came with a download,
    another user on the computer, a program that can reach Glimt's socket.
- **Should fix** — fixed on the release branch when round 1 of a minor release finds it, and
  otherwise in the next minor release: slowness at the scale in AGENTS.md's *Goals*
  (500,000 files), a risky piece of logic without its check, debt that makes the next bug of a known
  kind likely (see the classes in AGENTS.md's *How to add things*, src/files/AGENTS.md and
  docs/ARCHITECTURE.md).
- **Hardening** — never in a dot release: what needs something planted in Glimt's own
  folders, a deliberate race between two windows at the same moment, scale far past the goals,
  a stalled share that only delays, or a sudden end of Glimt in the middle of a job (or a share
  that stops answering mid-step) that touches only Glimt's own data or a sidecar's place
  ([0011](adr/0011-after-a-sudden-end.md)). Noted as a GitHub issue labelled `hardening`, where it
  waits (*Hardening waits for a reason*).

An audit or review ranks each finding against this bar and says why; one it cannot place is
should fix. A wrong number or text that leads to no wrong act on a file is a should fix, never a
must fix.

### Hardening waits for a reason

A hardening issue goes into a release only for one of two reasons: a user in ordinary use can meet
it, and then it is ranked again as must or should fix, or a fix of its class at the root
(docs/CODE_STYLE.md, *Fix the root, once*) closes it on the way. Otherwise it waits, also when a
release has room for it. A release is never made of hardening issues alone. Its audit reads only
hardening code, finds more hardening in it, and those findings become the next release.

### Limits that are decided, not chased

Some questions have no sure answer, such as which card is in the reader after a restart, or
whether a rename went through when a share lost its answer. A guess for each finding (a path, a
serial number, a UUID, a boot id) closes that finding and opens the next one, and the edge only
moves. Such a question gets a limit that the maintainer decides: what Glimt does when it cannot
tell, chosen so that no file or mark is lost or put on another file (a mark after a sudden end
of Glimt is best effort, [0011](adr/0011-after-a-sudden-end.md)). Glimt then keeps both
names, keeps the log, lets the marks wait for a later start, and tells the user. The limit is
written in a `shortcut:` comment where the code decides it, and as a line in the list below.

An audit does not report a case that a listed limit covers. A finding that shows the limit itself
loses a file or a mark, or puts one on another file, is a must fix of the limit, except a mark
after a sudden end (0011). A new limit, or a
change to one, is the maintainer's to decide (AGENTS.md, *What an agent decides, and what it asks*).

The limits decided, one record each in [docs/adr/](adr/):

- [0001](adr/0001-one-version-at-a-time.md): all windows that run at once are one version.
- [0002](adr/0002-a-card-after-a-restart.md): after a restart, a card whose volume cannot be
  read is told apart by its device alone.
- [0003](adr/0003-a-card-that-cannot-be-told-apart.md): in the same boot, a card that cannot be
  told from the one a job cut short is not taken for it.
- [0004](adr/0004-a-rename-made-as-a-link-and-an-unlink.md): a hard link made by another
  program between the look and the link counts as the rename done.
- [0005](adr/0005-the-nfs-attribute-cache.md): on NFS, a write may be refused once as changed
  after its read.
- [0006](adr/0006-a-kill-before-rename-manys-plan-goes.md): a kill before Rename Many's plan
  goes gives back the marks the photos had when the job began, and of names put back, takes no
  mark back from a new name that held one then.
- [0007](adr/0007-two-windows-reorder-one-collection.md): two windows that reorder one
  collection at once end in the later one's order.
- [0008](adr/0008-a-job-log-on-a-share-that-stopped-answering.md): a job log on a share that
  stopped answering waits, and the files of a plan of Rename Many wait with it.
- [0009](adr/0009-a-mark-at-a-name-a-cut-short-swap-reuses.md): after a swap cut short and its
  names left, a mark set during the job at a reused name follows the pair the plan has there.
- [0010](adr/0010-a-plain-rename-where-the-disk-has-no-other-way.md): where the disk has
  neither RENAME_NOREPLACE nor links, and when a file is written again, a file another program
  puts at the name between the look and the rename is written over.
- [0011](adr/0011-after-a-sudden-end.md): after a sudden end of Glimt in the middle of a job,
  photos and sidecars are kept, a sidecar may stay at the old name, and stars, marks and
  collection entries are best effort.

## The steps

A release gathers its work on a release branch, `release-X.Y.Z`. Each feature or fix is a
branch made from it and merged back into it; `main` gets the release branch only at the tag.

1. **The Flatpak image.** Dependabot does not move a container's digest, so take the tag's
   current digest (the command is in `release.yml`), which brings the image's fixes. This
   step comes first, so the audit covers it.
2. **The audit.** Two rounds, and more only for a must fix (*The rules a release follows*). The dry
   run, the release tests and the tests under load run once beside round 1, on the commit it reads.
3. **The version,** set after the audit's last round. The version in `Cargo.toml` and in the
   header of `docs/glimt.1`, a section in `CHANGELOG.md` with its link
   (`source_rules::every_release_in_the_changelog_has_its_link`), and a `<release>` line in `assets/io.github.thornbux.Glimt.metainfo.xml`. New command-line
   options go in the man page too. The release workflow checks each, and CI validates the
   metainfo and the desktop file (`appstreamcli`, `desktop-file-validate`). After the bump, run
   `cargo update -p glimt --offline`, `python3 tools/sbom.py` and `python3 tools/flatpak-sources.py`
   (through `tools/check.sh "…"` on a computer without cargo), so `Cargo.lock`, `sbom.cdx.json`
   and `flatpak/cargo-sources.json` follow the version; CI refuses a commit where they do not.
   The main session reads this commit itself, and steps 4 to 6 run on it.
4. **The release tests.** `tools/release-tests/run.sh` on the very commit that gets the tag
   (below), a full run, never `QUICK=1`. When that run is green on the maintainer's test machine,
   the tag does not wait for GitHub's own run of the same tests on the same commit. That run is
   read when it ends, and a failure in it is examined like any other. One already red before the tag
   stops the tag.
5. **The dry run.** Start the Release workflow by hand on the release branch, which builds and
   smoke-tests every package and publishes nothing. The branch must be on GitHub first
   (`git push origin release-X.Y.Z`; delete it there afterwards):
   `gh workflow run release.yml --ref release-X.Y.Z -f dry_run=true -f tag=none`. The tag's
   run skips clippy and the tests only when a dry run passed on the very commit the tag names
   (its log says which way it went), so a dry run on the commit to be tagged also makes the
   tag's run faster.
6. **By hand.** The checks below that no script makes, and CI on the release branch
   (`gh run list --branch release-X.Y.Z`): the last run of each workflow, on the commit to be
   tagged, is green (*Release tests* is not waited for, as step 4 says), and every earlier run
   that failed was read and its cause found and fixed. A test that fails now
   and then on CI's slower runners is a bug of the test or of Glimt, never noise: in 0.101.0 one
   stopped the tag's workflow and hid a real bug, and another had failed on the release branch
   of 0.100.0 unseen.
7. **The tag.** `main` is fast-forwarded to the tested commit
   (`git merge --ff-only release-X.Y.Z`). If it cannot be, the release branch is first rebased
   onto `main` or merged with it, and steps 2 to 6 run again on the new commit. The tag
   `vX.Y.Z` is an annotated tag (`git tag -a vX.Y.Z -m "Glimt X.Y.Z"`) on that same commit, and
   `main` and the tag are pushed together (`git push --atomic origin main vX.Y.Z`), so the
   workflow never sees the tag before `main` holds it. The release workflow builds and
   publishes the packages (below).
8. **After the tag.** Check that the Release workflow ended green, with every package,
   the Flatpak bundle among them, `SHA256SUMS` and the attestations.
   When the workflow fails before it publishes the release, find the cause first. A fix that
   needs code is a new commit on the release branch. With the maintainer's yes the tag is taken
   back (`git push origin :refs/tags/vX.Y.Z`, `git tag -d vX.Y.Z`): no release of that version
   was published, so the version is still free, and the fixed commit gets it. The fix's
   CHANGELOG line goes into that version's section (not under [Unreleased]), the fix is audited,
   and steps 4 to 6 run again on the new commit before it is tagged. This is no dot release: a
   dot release fixes a published release (*The rules a release follows*). A tag whose release was
   published is never moved.
9. **Flathub and the website.** Glimt is not on Flathub yet, so nothing is sent there. Once
   Glimt is on Flathub, a pull request to its repository follows each tag (below). The website
   (glimt-web) is updated when the maintainer asks. Its `release.json`, which the update check
   of every Glimt since 0.118.0 reads, is updated by glimt-web's `tools/manual.py` at each
   release, so a website deploy after the tag is what offers the new version.

## The release tests

Run `tools/release-tests/run.sh` on the release branch, on the very commit that gets the tag.
A change after the run means a new run. A release on the same day as the last one gets the
whole suite too, never a patch release on trust.

**The limits a release is held to.** The rule is 1.5 times the last release, and 1.5 times a
fixed reference, Glimt 0.110.0 (`reference` in `tools/release-tests/run.sh`), so that
slowdowns that each stay within 1.5 times the release before cannot add up past it: the
release tests fail when, in a folder of 500,000 files, the first image takes more than 1.5
times the last release's time or the reference's, or RssAnon is more than 1.5 times the last
release's or the reference's, or when sorting 3,000 JPEGs by EXIF date takes more than 1.5
times the last release's time or the reference's. Each is the best of two runs of each
version, with a slack of 100 ms or 20 MB (`within` in `tests.sh`),
and every version runs on the same machine in the same run. They also fail when the median
frame takes more than 10 ms of the window thread's processor time with all 500,000 files
selected. The maintainer sets these numbers, and an agent does not change them. The other
timings and memory figures in the release tests (`note` lines) are only printed, to compare:
they stop nothing.

The run builds the branch, the last release and the fixed reference (Glimt 0.110.0, `reference`
in `run.sh`) with every feature in Docker (`rust:1`), and runs `tools/release-tests/tests.sh`
there. The last release goes through a section only when the section is new or changed since it, which
shows that the section fails there, or when the section compares the two, and through the timings.
The last release and the reference are built once and kept by their commits in the volume
`glimt-target`, a binary of about 50 MB each. The reference is built in the last release's build
folder, which holds most of its crates already. Each run has a virtual X display, an ordinary
user, a separate `HOME` and XDG folders, generated pictures, and a script named `zenity` early
in `PATH` that answers for the file dialog. The checks run in as many containers at once as
Docker's processors and memory allow (two processors and 2.5 GB each, 1 to 6; `PARTS=N` to
choose). Each container has its own display, `/tmp` and `HOME`, and the timings run alone after
them. A part may start at any section, so a section makes what it needs itself (a function in
the head of `tests.sh` for files that several sections use).

A run needs about 25 GB free in Docker, and stops at the start when it has less. It removes no
build folders itself: `tools/check.sh --clean` frees the room, but it also removes the build
folders of other clones of the repository, so an agent asks the maintainer before it runs it.

Each check prints PASS or FAIL. Timings and memory are printed for each version, to compare.
The rule for the timings and memory that fail a run is 1.5 times the last release, and 1.5
times the fixed reference (AGENTS.md, *Goals that decide every change*): the time to the first
image and RssAnon in a folder of 500,000 files, and the time to sort 3,000 JPEGs by EXIF date.
The reference keeps slowdowns that each stay within 1.5 times the release before from adding up
past it. Each version runs twice, in turn with the others on the same machine, and the best of
its two runs counts, because one run can be slow by chance. `within` in `tests.sh` then passes
the new value when it is at most 1.5 times the last release's, and 1.5 times the reference's,
plus a slack of 100 ms or 20 MB, because a few hundred milliseconds vary by more than half when
something else runs on the machine. A version fails the check only when neither of its runs gave
a number. The
median frame with all 500,000 files selected must also take at most 10 ms of the window
thread's processor time. The other timings are only printed. `QUICK=1` leaves out the large
folder and the EXIF timings. Screenshots of the steps are in
`~/.cache/glimt-release-tests/out`. Among the checks:

- **Saving turned:** a PNG, a lossless WebP and a lossy WebP with EXIF orientation 6, turned and
  saved with Auto Rotate on and off: EXIF kept, orientation 1, pixels as the view showed them.
- **Saves at once:** `a.png` and `a.webp` of 6000×4000 turned one after the other: both whole.
- **Subfolders:** with Include Subfolders This Session on and auto refresh off, copy and move to
  the folder and to subfolders; the list must follow.
- **A failed delete** in a read-only subfolder: the file is in the list again.
- **Thumbnails:** with Auto Rotate off, nothing new in `$XDG_CACHE_HOME/thumbnails`.
- **Rename Many failing halfway:** names that swap and one too long (over 255 bytes); every name
  kept, no `.glimt-rename-*` left. A read-only file is no test, as Linux renames it.
- **Find Duplicates:** the checked files go to the trash, or for good after a question, but none
  goes once the list changed.
- **Pan view:** after another sort order each date keeps its image.
- **Printing** 80 images to a PDF: 80 pages, and memory that does not grow with them.
- **Real files:** each of `samples.txt` (RAW of eight makes, DICOM, FITS, NIfTI, a slide, HEIC,
  AVIF, JPEG XL …), downloaded once by `run.sh` and checked by sha256, is shown.
- **Copy for Sharing of real photos** of `samples.txt` (a Pixel's Ultra HDR, an iPhone's HDR, a
  DJI drone's, a Lightroom export, content credentials), with Remove All and with Place: no
  place, serial number, maker note, credentials or keyword left, the gain maps and pixels kept.
- **A failing environment,** made to fail on purpose: a full disk (a 16 MB tmpfs) during a Move,
  a Copy, a turned save and a sidecar write; a share (a FUSE pass-through) that removes a file
  but answers its unlink with an error while its cache still finds the name, under a Move and a
  Rename; a JPEG still being written when it is turned with Save Orientation on; `kill -9`
  during a Move, the Undo of a Move and a Rename Many, then a new start; a read-only folder or sidecar under a
  keyword save that Ctrl+Q waits for; the trash failing partway (its disk full, a small ext2,
  as gio refuses a tmpfs, and gio failing on some files), then Undo; the marks file, a
  collection and Rename Many's plan on a full disk; a photo and its sidecar split by a full
  disk under a Move and a Copy; a Move to another disk whose unlink of the source is refused;
  a read that fails (EIO, from the share) under a Copy, a Move, Copy for Sharing and Save As;
  Copy for Sharing, Crop and Save As onto a full disk; `kill -9` during a turn's save, a
  sidecar write and a Lightroom import. No photo, sidecar or star lost or put on another file,
  and the failure told. Each makes sure that its fault did happen. The full disks and the share
  need `--privileged`, which `run.sh` gives the parts with those checks (`faults=yes`).
- **Large folder** (500,000 hard links) and **sorting 3,000 JPEGs by EXIF date:** "first image"
  time and RssAnon of the three versions.

## Known vulnerabilities and updates

`cargo audit` runs in the release workflow, which stops on a vulnerable crate. Warnings, such
as an unmaintained crate, do not stop it. `.cargo/audit.toml` lists the advisories left out,
each with its reason; a new one needs the maintainer's yes. Between releases,
`.github/workflows/audit.yml` runs it every Monday and when `Cargo.lock` changes, and
Dependabot (`.github/dependabot.yml`) proposes updates of the crates and the pinned actions.
`.github/workflows/update.yml` opens a pull request every Tuesday with `cargo update` (also of
the crates that Cargo.toml does not name) and the files made from Cargo.lock. It starts CI on
that pull request, and says when the Flatpak image's digest has moved.

## By hand

These need a desktop, so no script checks them:

- The Flatpak, with two windows (Ctrl+N), which its smoke test does not open: `--remote next`
  goes to the focused one, `--remote-all next` to both, and `--remote-all quit` closes both.
- In the Flatpak, Delete and Ctrl+Z (the trash portal), also of a read-only file, which the
  portal refuses, so Glimt moves it to the trash by hand.
- File → Open File (the file chooser portal).
- Print through the System print dialog (the print portal); its Print to File shows the PDF.
- Full screen: an Inhibit call to the portal, and a Close call after it, seen in
  `dbus-monitor`.
- Open With → Choose Application… (the chooser, cancelled).
- A video and a HEIC (the runtime's ffmpeg).
- File → Set as Wallpaper (the wallpaper portal).
- A tool: without the host permission it says how to give it, and with the permission it runs.
- Orca reads a notice that is shown twice aloud twice (an action refused twice, such as a
  setting changed under `--lock-settings`).

The release workflow's smoke test, `tools/package-smoke.sh`, checks before each package is
published that every package draws an SVG, and that the AppImage also draws it in a New Window
after the first window closed. The Flatpak bundle is installed for the user in Flathub's image
and draws its SVG in the sandbox, in a dry run and for a tag alike; the checks of the Flatpak
above, with two windows and the portals, stay by hand. The `.deb` and the `.rpm` are installed
for it in a bare Ubuntu 20.04 and AlmaLinux 8, with only their own dependencies, so a library
of X11 missing from their lists stops the release. The test runs on X11 alone, so a missing
Wayland library is not seen; those names are kept by hand.

## Packages

A tag `vX.Y.Z` pushed to GitHub runs `.github/workflows/release.yml`. It builds against glibc
2.28 with cargo-zigbuild and publishes a `.tar.gz`, a `.deb`, an `.rpm`, an AppImage and a
Flatpak bundle (*The Flatpak*). Both package formats are described in `Cargo.toml`
(`[package.metadata.deb]` and `[package.metadata.generate-rpm]`). A new installed file goes in
both lists (`source_rules::packages_install_the_same_files`), in the Flatpak manifest, and in
the tar.gz and AppImage steps. To build and check the packages locally, after
`cargo build --release --features full`:

```sh
cargo deb --no-build -o /tmp/pkg/          # cargo install cargo-deb
dpkg-deb -I /tmp/pkg/*.deb; dpkg-deb -c /tmp/pkg/*.deb
cargo generate-rpm -o /tmp/pkg/            # cargo install cargo-generate-rpm
```

- The packages' dependencies are written by hand, for glibc 2.28. `dpkg-shlibdeps` rounds glibc
  up to 2.34, and cargo-generate-rpm's own list has `[WEAK]` symbol versions that dnf cannot
  resolve. OpenGL (EGL) and xkbcommon are named too: the window loads them as it opens, so no
  tool finds them.
- `examples/tools` and `examples/formats` are installed as examples, not as active tools: in
  `/usr/share/doc/glimt/examples/` in the `.deb` and `.rpm` (scripts 755, so they work when
  copied), and as `examples/` in the tar.gz. Glimt reads `/usr/share/glimt/{tools,formats}`,
  but nothing is put there. Each example needs programs the package cannot count on (Ollama,
  spd-say, exiftool, ImageMagick, Python modules), and it
  would sit in the menu for everyone and fail. A user copies the ones wanted to
  `~/.local/share/glimt/{tools,formats}` (Edit → Tools → Open the Tools Folder). The examples
  are not in the AppImage or the Flatpak, as no README is: their files are out of the user's
  reach. A new example script is installed by the globs already there.
- A local build links against the build machine's glibc. Only the release binary runs on 2.28.
- To test an `.rpm` without rpm tools, use a container with its storage on `/tmp`:
  `podman --root /tmp/pod --runroot /tmp/podrun --storage-driver vfs run --rm -v /tmp/pkg:/pkg:Z
  registry.fedoraproject.org/fedora:latest bash -c 'dnf -y install /pkg/*.rpm && glimt --help'`
  (also `docker.io/library/almalinux:8` for glibc 2.28). Remove the storage afterwards with
  `podman unshare rm -rf /tmp/pod /tmp/podrun`.

Each release also gets `SHA256SUMS` of its files and a build provenance for each file, signed
by GitHub through `actions/attest-build-provenance`; `gh attestation verify FILE -R
thornbux/glimt` checks it. A new file to publish goes in both, in the release job.

### The AppImage

The AppImage holds the same binary, its desktop file, icons, man page and licenses. OpenGL,
Wayland and X11 come from the system, as for the tar.gz. `appimagetool` and the type2 runtime
(which needs no libfuse2) are pinned releases with their sha256 in `release.yml`; change both
together. Inside the AppImage, `$APPIMAGE` names the AppImage file itself, and New Window starts
that file, because the binary's mount goes away when the first window closes. It does so only
when the binary is inside `$APPDIR`, because every program started from an AppImage inherits
its `$APPIMAGE`.

### The Flatpak

The release workflow builds a Flatpak bundle, `glimt-X.Y.Z-x86_64.flatpak`, from
`flatpak/io.github.thornbux.Glimt.yml` in Flathub's `freedesktop-26.08` image, pinned by its
digest (change both with `runtime-version`), in its job `flatpak`, beside the other packages.
It runs in a dry run and for a tag alike, also when the tag's run skips clippy and the tests,
and it smoke-tests the bundle (*By hand*). The release job waits for it and publishes the
bundle with the other packages, in `SHA256SUMS` and the attestations, so a broken Flatpak
stops the release. The SDK is installed in a folder of the job's own, as an update of the image's
stopped the tag of 0.114.0 (#355). The bundle goes on the GitHub release only: publishing to Flathub waits until
after 1.0.0 and for the maintainer's yes (*Flathub*). The bundle names Flathub as its runtime's repository, so
`flatpak install --user glimt-X.Y.Z-x86_64.flatpak` fetches the runtime from there. It builds
without the network, as Flathub does: the crates are sources in `flatpak/cargo-sources.json`,
so a `Cargo.lock` changed without it fails there. Its Rust is pinned in the manifest by version and
checksum (static.rust-lang.org's archives), and the release workflow tests, lints and builds
the packages with that same version. A new Rust is a change of both archives' lines there. To
build it locally: its runtime, SDK and Rust take about 4 GB, so they can live on `/tmp` through
`FLATPAK_USER_DIR`:

```sh
export FLATPAK_USER_DIR=/tmp/fp/flatpak
flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak-builder --user --install --install-deps-from=flathub --force-clean \
    --state-dir=/tmp/fp/state /tmp/fp/build flatpak/io.github.thornbux.Glimt.yml
flatpak run io.github.thornbux.Glimt
```

- Glimt's own external programs go through `command()` or `stoppable_command()` in
  `src/files/external.rs`. In the Flatpak these run the runtime's programs, in the sandbox
  (Flathub allows no `flatpak-spawn --host`). The user's own programs, and those only the host
  has, go through `host_command()` or `stoppable_host_command()`. These run on the host after
  `flatpak override --user --talk-name=org.freedesktop.Flatpak io.github.thornbux.Glimt`, and
  give an error that says so without it.
- To run it in a virtual X display, add `--nosocket=wayland --nosocket=fallback-x11
  --socket=x11`, and `--filesystem=/tmp/...` for test files: `/tmp` is private in the sandbox.

### Flathub

Not in use until after 1.0.0 and the maintainer's yes. Flathub's rules (read 2026-12-28) allow no
AI-made content in its manifest and no AI tool to open or write the pull request, and AI-made code
must be disclosed, so the maintainer writes and sends both, and what follows must be gone through
first. Glimt's repository there does not exist yet,
and no job of the release workflow sends anything to Flathub. Then Flathub builds from its own
repository, `flathub/io.github.thornbux.Glimt`, not from this one.
After each release tag, `python3 tools/flathub-manifest.py vX.Y.Z <its checkout>` writes there
the manifest with Glimt from the tag (and its commit) and `cargo-sources.json`, for a pull
request. Flathub builds it and publishes once it is merged. Check it with Flathub's linter:

```sh
docker run --rm -v <dir>:/m ghcr.io/flathub/flatpak-builder-lint manifest /m/io.github.thornbux.Glimt.yml
```

On a local build (`builddir`), the linter's only complaints are the screenshots and icons not
mirrored, which Flathub's builder does.
