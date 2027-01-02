#!/bin/bash
# Release tests, run by run.sh in a rust:1 container with the work folder at /t. As root this
# installs the tools, builds /t/new and /t/old with every feature, starts a virtual X display,
# runs the tests as an ordinary user (so file permissions count) and then cargo audit.
#
# Each check prints PASS or FAIL and only NEW is checked. OLD, the last release, goes through
# the same steps where that tells something: memory and timings, and the bugs NEW fixes.
#
# The clicks and colour probes assume Glimt's default window (1280×800 at the top left) and
# layout; a change to the layout needs the coordinates here changed too. Screenshots of every
# step are in out/, to look at when a check fails.

# run.sh runs it in steps (STEP): "prepare" installs and builds, once; "run" runs SCRIPT, a part
# of the checks, in each of several containers at once; "audit" runs cargo audit. Without STEP,
# all of it in one container, with every check (the screenshots and the quick scripts).
if [ "$(id -u)" = 0 ]; then
  if [ "$STEP" != run ] && [ "$STEP" != audit ]; then
    export DEBIAN_FRONTEND=noninteractive
    # run.sh keeps the tools in an image of their own (STEP=tools), made again when this block
    # or rust:1 changes, and prepares in it.
    if [ ! -e /opt/tools-installed ]; then
    echo "-- installing tools"
    # A failed install (an unreachable mirror) stops here: without Xvfb every check would fail.
    apt-get update -qq >/dev/null
    apt-get install -y -qq xvfb xdotool x11-utils xclip imagemagick libimage-exiftool-perl ffmpeg \
        poppler-utils libglib2.0-bin colord-data python3 procps libgl1-mesa-dri libegl1 libgl1 \
        libxkbcommon-x11-0 libxcursor1 libxrandr2 libxi6 libx11-xcb1 sqlite3 libjpeg-turbo-progs shared-mime-info python3-nibabel python3-h5py python3-openslide python3-mrcfile python3-astropy python3-pydicom python3-gdcm libgdcm-tools default-jre-headless unzip dosfstools rclone fuse3 sshfs gvfs gvfs-fuse gvfs-backends openssh-server dbus python3-fusepy >/dev/null || { echo "FAIL installing the tools"; exit 1; }
    # Bio-Formats for its format is no Debian package: its release, checked against the hash
    # it had when added.
    curl -sfL --connect-timeout 20 --max-time 600 -o /tmp/bftools.zip \
        https://github.com/ome/bioformats/releases/download/v8.5.0/bftools.zip
    echo "07a3bb1d3de84da3a709655a1008cb2d9b19becc5bad4ae4112633aec9380478  /tmp/bftools.zip" \
        | sha256sum -c --quiet && (cd /opt && unzip -q /tmp/bftools.zip) \
        || { echo "FAIL installing bftools"; [ "$STEP" = tools ] && exit 1; }
    fi
    # The end of the tools' block, which run.sh's key of the tools image ends at.
    if [ "$STEP" = tools ]; then touch /opt/tools-installed; exit 0; fi
    # tools/screenshots/run.sh (SHOTS=1) needs only this version.
    # ref is the fixed reference of the timings (run.sh's reference).
    for v in new $([ -z "$SHOTS" ] && echo old ref); do
        # Each built once and kept by its commit, which never changes, so the version tested before
        # its release is there as the last release of the next. The reference is built in the last release's build folder, which holds most of
        # its crates already, as it is built only once.
        case $v in
            new) commit=${NEW_COMMIT:-} target=new ;;
            old) commit=$OLD_COMMIT target=old ;;
            ref) commit=$REF_COMMIT target=old ;;
        esac
        kept=/work-target/old-builds/$commit
        if [ -n "$commit" ] && [ -x $kept ]; then
            echo "-- $v: the build kept from an earlier run"
            cp $kept /opt/glimt-$v
            continue
        fi
        echo "-- building $v"
        # With the click hook of the tests. Only an older release may be from before it had one:
        # NEW without it would turn every click by text into a failure, so its errors are shown.
        (cd /t/$v && export CARGO_TARGET_DIR=/work-target/release-tests-$target \
            && if [ $v = new ]; then cargo build -q --release --locked --features full,test-hooks
               else cargo build -q --release --locked --features full,test-hooks 2>/dev/null \
                   || cargo build -q --release --locked --features full; fi) || exit 1
        cp /work-target/release-tests-$target/release/glimt /opt/glimt-$v
        if [ -n "$commit" ]; then
            # Only this run's: a version that a run is past is not needed again.
            mkdir -p /work-target/old-builds
            find /work-target/old-builds -type f ! -name "$OLD_COMMIT" ! -name "$REF_COMMIT" \
                ! -name "${NEW_COMMIT:-}" -delete
            cp /opt/glimt-$v $kept
        fi
    done
    [ "$STEP" = prepare ] && exit 0
  fi
  status=0
  if [ "$STEP" != audit ]; then
    useradd -m tester
    chmod 777 /t/out
    # A FAT file system, as on a camera card, for the check of case-only renames. Mounting it
    # needs a loop device, which run.sh gives only the part with that check, with --privileged.
    # Without one, that check fails and says so. The pattern does not match its own line.
    # Containers started at the same moment can take the same free loop device, and the one
    # that loses fails, so the mount is tried again a few times. The kernel then makes a new
    # device, but a privileged container's /dev is a copy taken when it started and lacks the
    # new device's node, so each try makes the node of the device that losetup -f names (as
    # "/dev/loopN (lost)" when the node is missing). Before, the container that lost the last
    # free loop device of the host never mounted.
    loop_mount() {
        local try dev
        for try in {1..20}; do
            dev=$(losetup -f) && dev=${dev%% *} && { [ -e "$dev" ] || mknod "$dev" b 7 "${dev#/dev/loop}"; }
            mount -o loop${3:+,$3} "$1" "$2" 2>/dev/null && return
            sleep 0.$((RANDOM % 9 + 1)) # not in step with the others
        done
    }
    if grep -q '^card=/mnt/[c]ard' "${SCRIPT:-/t/tests.sh}" \
        && truncate -s 16M /opt/card.img && mkfs.vfat -n CARD /opt/card.img >/dev/null \
        && mkdir -p /mnt/card; then
        loop_mount /opt/card.img /mnt/card uid=$(id -u tester),gid=$(id -g tester)
        # And one whose files all show as root's, which everyone may write, as an fstab line with
        # only umask=000 mounts a disk.
        truncate -s 16M /opt/open-card.img && mkfs.vfat -n OPEN /opt/open-card.img >/dev/null \
            && mkdir -p /mnt/open-card
        loop_mount /opt/open-card.img /mnt/open-card umask=000
    fi
    # The sftp:// folder of the check of network folders: an sshd on localhost that lets the
    # tester in with a key. ssh finds its keys in the home folder of /etc/passwd, not in $HOME.
    if grep -q '^fuse=[y]es' "${SCRIPT:-/t/tests.sh}"; then
        mkdir -p /run/sshd && ssh-keygen -A >/dev/null && /usr/sbin/sshd
        su tester -c 'mkdir -p ~/.ssh && ssh-keygen -q -t ed25519 -N "" -f ~/.ssh/id_ed25519 \
            && cp ~/.ssh/id_ed25519.pub ~/.ssh/authorized_keys \
            && ssh-keyscan -H localhost >~/.ssh/known_hosts 2>/dev/null'
    fi
    # The checks of a failing environment (faults=yes): a small tmpfs at /mnt/full and a small
    # ext2 at /mnt/disk, which they fill, and at /mnt/lossy a FUSE pass-through of /opt/lossy
    # whose unlink of a file named lost-* removes it but answers EIO, and then answers stat of
    # that name from a cache for 30 seconds, as a share whose reply was lost does (NFS, SMB,
    # sshfs). Its read of a file named bad-* fails past the first 256 KiB while /tmp/lossy-eio
    # is there. A look at a path, an open, a read or a statfs that starts with a line of
    # /tmp/lossy-stall (such as /stall-view) waits while that line is there, as on a share that
    # stopped answering. A folder whose path starts with a line of /tmp/lossy-slow is read in
    # half a second, and each read of a file there takes 0.3 s, as on a share far away. A link
    # or rename to a path that starts with a line of /tmp/lossy-slow-renames is done at once and
    # answered 0.3 s later, so that a process killed while it waits for the answer has made the
    # step and nothing after it. An unlink of a path that is a line of /tmp/lossy-hold-unlink is
    # done at once and answered when that line is gone, as on a share where a delete takes long,
    # and is logged (UNLINK and the path). It writes each EIO it gives, each call it holds (STALL
    # and the path) and each slow read of a folder or a file or slow answer of a step (READDIR, READ or
    # RENAME, the path and the time) to /tmp/lossyfs.log, so that a check knows that the fault
    # did happen. A look at a path that is a line of /tmp/lossy-looked is logged (LOOK and the
    # path), and one at a path that is a line of /tmp/lossy-tick answers a new modification time
    # each time and is logged (TICK and the path). A second one over /opt/lossy, at /mnt/share, is
    # mounted with the subtype sshfs, which Glimt takes for a share (mount_table::is_network), and
    # logs to /tmp/sharefs.log. A third one over /opt/lossy, at /mnt/gvfs, is mounted with the
    # subtype gvfsd-fuse, as GNOME Files mounts an smb:// share, and serves its calls one at a
    # time with 40 ms before each, as gvfsd-smb over Wi-Fi does, so every look Glimt makes there
    # stands in one queue with the reads of the image the window waits for. It logs each call
    # (CALL, the call, the path and the time) to /tmp/gvfsfs.log. All need --privileged, which
    # run.sh gives the parts with these checks; without it those checks fail.
    if grep -q '^faults=[y]es' "${SCRIPT:-/t/tests.sh}"; then
        mkdir -p /mnt/full /mnt/disk /mnt/lossy /mnt/share /mnt/gvfs /opt/lossy && chown tester: /opt/lossy
        mount -t tmpfs -o size=16m,uid=$(id -u tester),gid=$(id -g tester) full /mnt/full
        # gio refuses to trash on a tmpfs, so the trash's full disk is a small ext2 at
        # /mnt/disk, as a USB stick is, on a loop device tried again as the card's is.
        truncate -s 16M /opt/disk.img && mkfs.ext2 -q -b 4096 -m 0 /opt/disk.img
        loop_mount /opt/disk.img /mnt/disk
        chown tester: /mnt/disk
        # A stick at /mnt/stick that the tester takes out and puts back (`stick off`, `stick on`)
        # with the same files and device: a bind mount of the tmpfs at /opt/stick, which root
        # unmounts and mounts again as /tmp/stick-wanted says. The mount point stays, empty.
        mkdir -p /opt/stick /mnt/stick
        mount -t tmpfs -o size=768m,uid=$(id -u tester),gid=$(id -g tester) stick /opt/stick
        mount --bind /opt/stick /mnt/stick
        (while sleep 0.1; do
            case $(cat /tmp/stick-wanted 2>/dev/null) in
                off) mountpoint -q /mnt/stick && umount /mnt/stick ;;
                on) mountpoint -q /mnt/stick || mount --bind /opt/stick /mnt/stick ;;
            esac
        done) &
        cat >/opt/lossyfs.py <<'PY'
import errno, os, sys, time
from fusepy import FUSE, FuseOSError, Operations, fuse_get_context

STAT = ("st_mode", "st_nlink", "st_uid", "st_gid", "st_size", "st_atime", "st_mtime", "st_ctime")
STATFS = ("f_bavail", "f_bfree", "f_blocks", "f_bsize", "f_favail", "f_ffree", "f_files",
          "f_flag", "f_frsize", "f_namemax")

class Lossy(Operations):
    def __init__(self, root, delay):
        self.root, self.ghosts, self.delay = root, {}, delay

    def __call__(self, op, *args):
        if self.delay:
            time.sleep(self.delay)
            print("CALL", op, args[0] if args else "", "%.3f" % time.time(), flush=True)
        try:
            return super().__call__(op, *args)
        except OSError as e:
            raise FuseOSError(e.errno or errno.EIO)

    def r(self, path):
        return self.root + path

    def stall(self, path):
        # Waits while a line of /tmp/lossy-stall starts the path. fusepy serves each call in a
        # thread of its own, unless the mount serves them one at a time, so the other paths
        # still answer. A call held is logged once.
        held = False
        while True:
            try:
                with open("/tmp/lossy-stall") as f:
                    stalled = [line.strip() for line in f if line.strip()]
            except OSError:
                return
            if not any(path.startswith(line) for line in stalled):
                return
            if not held:
                print("STALL", path, flush=True)
                held = True
            time.sleep(0.2)

    def owned(self, path):
        uid, gid, _ = fuse_get_context()
        os.lchown(self.r(path), uid, gid)

    def getattr(self, path, fh=None):
        self.stall(path)
        ghost = self.ghosts.get(path)
        if ghost and ghost[1] > time.time():
            return ghost[0]
        st = os.lstat(self.r(path))
        attrs = {k: getattr(st, k) for k in STAT}
        # A look at a path that is a line of /tmp/lossy-looked is logged, and one at a path that
        # is a line of /tmp/lossy-tick answers a new modification time each time, as cifs does
        # for a folder that cannot be read (#382).
        if self.named(path, "/tmp/lossy-looked"):
            print("LOOK", path, flush=True)
        if self.named(path, "/tmp/lossy-tick"):
            attrs["st_mtime"] = time.time()
            print("TICK", path, flush=True)
        return attrs

    def named(self, path, listing):
        # Whether a line of the file `listing` is the path.
        try:
            with open(listing) as f:
                return path in (line.strip() for line in f)
        except OSError:
            return False

    def unlink(self, path):
        if os.path.basename(path).startswith("lost-"):
            st = self.getattr(path)
            os.unlink(self.r(path))
            self.ghosts[path] = (st, time.time() + 30)
            print("EIO", path, flush=True)
            raise FuseOSError(errno.EIO)
        os.unlink(self.r(path))
        # The answer waits while the path is a line of /tmp/lossy-hold-unlink. The other calls
        # are answered meanwhile, but for those that the kernel holds in the same folder.
        if self.named(path, "/tmp/lossy-hold-unlink"):
            print("UNLINK", path, flush=True)
        while self.named(path, "/tmp/lossy-hold-unlink"):
            time.sleep(0.1)

    def link(self, target, source):
        os.link(self.r(source), self.r(target))
        self.answer_late(target)

    def symlink(self, target, source):
        os.symlink(source, self.r(target))
        self.owned(target)

    def rename(self, old, new):
        os.rename(self.r(old), self.r(new))
        self.answer_late(new)

    def answer_late(self, path):
        # A step to a path that a line of /tmp/lossy-slow-renames starts is answered 0.3 s after
        # it was done. The delay is the share's answer, as from a share far away, and no test
        # waits for a time with it.
        try:
            with open("/tmp/lossy-slow-renames") as f:
                slowed = [line.strip() for line in f if line.strip()]
        except OSError:
            return
        if any(path.startswith(line) for line in slowed):
            print("RENAME", path, "%.3f" % time.time(), flush=True)
            time.sleep(0.3)

    def create(self, path, mode, fi=None):
        fd = os.open(self.r(path), os.O_WRONLY | os.O_CREAT | os.O_EXCL, mode)
        self.owned(path)
        return fd

    def mkdir(self, path, mode):
        os.mkdir(self.r(path), mode)
        self.owned(path)

    def open(self, path, flags):
        self.stall(path)
        return os.open(self.r(path), flags)

    def slowed(self, path):
        # Whether a line of /tmp/lossy-slow starts the path.
        try:
            with open("/tmp/lossy-slow") as f:
                slowed = [line.strip() for line in f if line.strip()]
        except OSError:
            return False
        return any(path.startswith(line) for line in slowed)

    def read(self, path, size, offset, fh):
        self.stall(path)
        if self.slowed(path):
            time.sleep(0.3)
            print("READ", path, "%.3f" % time.time(), flush=True)
        # A read of bad-* past its first 256 KiB fails while /tmp/lossy-eio is there, as on a
        # disk with a bad sector, so that a check can show the image first and then fail a copy.
        if (offset + size > 262144 and os.path.basename(path).startswith("bad-")
                and os.path.exists("/tmp/lossy-eio")):
            print("EIO-READ", path, flush=True)
            raise FuseOSError(errno.EIO)
        return os.pread(fh, size, offset)

    def write(self, path, data, offset, fh):
        return os.pwrite(fh, data, offset)

    def truncate(self, path, length, fh=None):
        os.truncate(self.r(path), length)

    def flush(self, path, fh):
        return 0

    def fsync(self, path, datasync, fh):
        os.fsync(fh)

    def release(self, path, fh):
        os.close(fh)

    def readdir(self, path, fh):
        if self.slowed(path):
            time.sleep(0.5)
            print("READDIR", path, "%.3f" % time.time(), flush=True)
        return [".", ".."] + os.listdir(self.r(path))

    def readlink(self, path):
        self.stall(path)
        return os.readlink(self.r(path))

    def rmdir(self, path):
        os.rmdir(self.r(path))

    def chmod(self, path, mode):
        os.chmod(self.r(path), mode)

    def chown(self, path, uid, gid):
        os.lchown(self.r(path), uid, gid)

    def utimens(self, path, times=None):
        os.utime(self.r(path), times, follow_symlinks=False)

    def statfs(self, path):
        self.stall(path)
        st = os.statvfs(self.r(path))
        return {k: getattr(st, k) for k in STATFS}

# A third argument is the subtype of the mount, as a share's program gives it (fuse.sshfs). A
# fourth is a delay in seconds before each call, and the calls are then served one at a time.
kinds = {"subtype": sys.argv[3]} if len(sys.argv) > 3 else {}
delay = float(sys.argv[4]) if len(sys.argv) > 4 else 0
FUSE(Lossy(sys.argv[1], delay), sys.argv[2], foreground=True, allow_other=True,
     default_permissions=True, nothreads=delay > 0, **kinds)
PY
        python3 /opt/lossyfs.py /opt/lossy /mnt/lossy >/tmp/lossyfs.log 2>&1 &
        python3 /opt/lossyfs.py /opt/lossy /mnt/share sshfs >/tmp/sharefs.log 2>&1 &
        python3 /opt/lossyfs.py /opt/lossy /mnt/gvfs gvfsd-fuse 0.04 >/tmp/gvfsfs.log 2>&1 &
        for try in $(seq 50); do grep -q ' /mnt/lossy fuse' /proc/mounts && break; sleep 0.1; done
        for try in $(seq 50); do grep -q ' /mnt/share fuse.sshfs' /proc/mounts && break; sleep 0.1; done
        for try in $(seq 50); do grep -q ' /mnt/gvfs fuse.gvfsd-fuse' /proc/mounts && break; sleep 0.1; done
    fi
    # -noreset: an X server starts over when its last client closes, and refuses every client
    # that comes in that moment. Each check starts and quits Glimt, so a window now and then got
    # XOpenDisplayFailed.
    # The screenshots are at scale 2, so the 1280×800 window is 2560×1600 pixels.
    screen=1600x1000x24; [ -n "$SHOTS" ] && screen=2700x1700x24
    su tester -c "Xvfb :98 -screen 0 $screen -noreset >/tmp/xvfb.log 2>&1 &"
    sleep 2
    su tester -c "QUICK=$QUICK SHOTS=$SHOTS bash ${SCRIPT:-/t/tests.sh}"
    status=$?
    [ -n "$SHOTS" ] || [ "$STEP" = run ] && exit $status
  fi
    echo "-- cargo audit"
    tools=/usr/local/cargo/registry/tools
    # Every run: cargo install builds it again only when crates.io has a newer version, so the
    # copy kept in the glimt-cargo volume does not grow older than the advisory database.
    if ! cargo install -q --locked --root $tools cargo-audit; then
        echo "FAIL cargo audit: the newest cargo-audit could not be installed"
        status=1
    fi
    if (set -o pipefail; cd /t/new && $tools/bin/cargo-audit audit 2>&1 | tail -12); then
        echo "PASS cargo audit: no known vulnerabilities"
    else
        echo "FAIL cargo audit: a crate with a known vulnerability"
        status=1
    fi
    exit $status
fi

# ---------------------------------------------------------------- as the user "tester"

export DISPLAY=:98 LIBGL_ALWAYS_SOFTWARE=1
FAILED=0
pass() { echo "PASS $1"; }
fail() { echo "FAIL $1"; FAILED=$((FAILED + 1)); }
# expect NAME GOT WANT. Two empty values are refused, as a helper that is gone or a command that
# printed nothing would otherwise pass any check. A check that wants nothing uses expect_empty.
expect() {
    if [ -z "$2$3" ]; then fail "$1: nothing to compare, both values are empty"
    elif [ "$2" = "$3" ]; then pass "$1"
    else fail "$1: got '$2', want '$3'"; fi
}
# expect_empty NAME GOT: passes only when GOT is empty.
expect_empty() { if [ -z "$2" ]; then pass "$1"; else fail "$1: got '$2', want nothing"; fi; }
# A command that is not found is a failed check, also inside $( ) or with its errors hidden. Bash
# runs this handler in a separate process, so it signals the script's own shell to count it.
NOT_FOUND=/tmp/commands-not-found
trap 'fail "a command not found: $(tail -n 1 $NOT_FOUND)"' USR1
command_not_found_handle() {
    echo "$1" >>$NOT_FOUND
    kill -USR1 $$
    return 127
}
note() { echo "     $*"; }
# Notes the wall time of the section that ends, and of the part so far, to find the slow ones.
took() {
    [ -n "${SECTION_START:-}" ] && note "took $((SECONDS - SECTION_START)) s, part $SECONDS s"
    SECTION_START=$SECONDS
}

# as_version VERSION [STATE DATA]: the environment of one version, new or old: a fresh HOME and
# XDG folders, and a stand-in for zenity. Sets V, BIN, H and MARKS. STATE and DATA put
# $XDG_STATE_HOME and $XDG_DATA_HOME elsewhere, such as on a disk that a section fills; they are
# set only here, so that $MARKS is always the file that Glimt writes.
as_version() {
    export V=$1 BIN=/opt/glimt-$1 H=/tmp/home-$1
    export HOME=$H XDG_CACHE_HOME=$H/.cache XDG_CONFIG_HOME=$H/.config XDG_RUNTIME_DIR=$H/run \
        XDG_STATE_HOME=${2:-$H/.local/state} XDG_DATA_HOME=${3:-$H/.local/share}
    mkdir -p $XDG_CACHE_HOME $XDG_CONFIG_HOME/glimt $XDG_RUNTIME_DIR /tmp/stub
    chmod 700 $XDG_RUNTIME_DIR
    # The marks file: in $XDG_DATA_HOME/glimt since 0.96.0, and in $XDG_STATE_HOME/glimt in the
    # releases before, which the last release may be.
    export MARKS=$XDG_DATA_HOME/glimt/marks
    if [ $1 = old ]; then
        case "$($BIN --version 2>/dev/null)" in
            "glimt 0."[0-8][0-9].*|"glimt 0.9"[0-5].*) MARKS=$XDG_STATE_HOME/glimt/marks ;;
        esac
    fi
    mkdir -p "$(dirname $MARKS)"
    export PATH=/tmp/stub:/usr/local/bin:/usr/bin:/bin
}
# config SETTING=VALUE…: the settings file.
config() { printf '%s\n' "$@" >$XDG_CONFIG_HOME/glimt/config; }
# The folder of the added formats' desktop files.
formats_dir() { echo $XDG_DATA_HOME/glimt/formats; }
# The start of a section: its title, and NEW with nothing left by a section before, neither in
# the homes nor in /tmp/stub, as run.sh may start a part at any section. The working folder and
# the variables a section exports for itself are reset too; a new one of those goes in the list.
section() {
    took
    echo "-- $1"
    cd /tmp
    unset GLIMT_BFTOOLS LANG FLATPAK_ID
    rm -rf /tmp/stub/* /tmp/home-new /tmp/home-old
    as_version new
}
# Set here, not in a section: run.sh may start a part at any section, so none may count on
# what one before it made. A section's own files are made by the section, or by a function
# here that makes them once (print_pictures).
adobe=/usr/share/color/icc/colord/AdobeRGB1998.icc
# 80 pictures of 3000x2000 in $src, for printing.
print_pictures() {
    src=/tmp/print
    [ -d $src ] && return
    mkdir -p $src
    convert -size 3000x2000 xc: +noise Random -quality 92 /tmp/noise.jpg
    for i in $(seq -w 1 80); do ln /tmp/noise.jpg $src/p$i.jpg; done
}
# plan_in_jobs PLAN DONE FROM TO…: the plan of a Rename Many that a crash cut short, as a job log
# of 0.93 or later (docs/design/log-format.md): its header, a step for each pair of names, with
# no fingerprint, so the repair goes by the names, and a done record for each of the first DONE.
plan_in_jobs() {
    local plan=$1 done=$2 n=0
    shift 2
    mkdir -p "${plan%/*}"
    {
        printf '%s\0' glimt-job 1 rename "$(date +%s%N)" release-tests; printf '\0'
        while [ $# -gt 1 ]; do printf '%s\0' step $n "$1" "$2" -; printf '\0'; n=$((n + 1)); shift 2; done
        for n in $(seq 0 $((done - 1))); do printf '%s\0' done $n; printf '\0'; done
    } >"$plan"
}
# The file or folder the stand-in file dialog answers with.
answer() { printf '#!/bin/sh\necho "%s"\n' "$1" >/tmp/stub/zenity; chmod +x /tmp/stub/zenity; }
# Runs glimt --remote ARGS and ends it after 30 seconds. When no window answers, because X
# refused it, `open` starts a window of its own and a query waits for an answer, and either one
# held a whole part for hours.
remote() { timeout 30 $BIN --remote "$@"; }
# Start Glimt on ARGS and wait for its window; a second try if X refused the first. Sets GPID
# (its process) and WIN (its window), which key, quit and the screenshots use.
start() {
    for try in 1 2; do
        $BIN "$@" 2>/tmp/glimt.err &
        GPID=$!
        for i in $(seq 100); do
            WIN=$(xdotool search --pid $GPID 2>/dev/null | tail -1)
            [ -n "$WIN" ] && break
            kill -0 $GPID 2>/dev/null || break
            sleep 0.2
        done
        [ -n "$WIN" ] && break
        sleep 2
    done
    # Without a window every check that expects nothing to change would pass. The last release
    # may lack an option a new check uses: noted only.
    if [ -z "$WIN" ]; then
        if [ "$V" = new ]; then fail "no window: $*"; else note "old: no window: $*"; fi
        tail -5 /tmp/glimt.err 2>/dev/null | sed 's/^/     /'
    fi
    # The first image, when there is one, before the keys come: under load (six parts at once)
    # a fixed wait is not enough, and a key before the list is read goes to no image.
    for i in $(seq 30); do grep -q "first image" /tmp/glimt.err 2>/dev/null && break; sleep 0.1; done
    # Then a frame drawn with it. Without remote control nobody answers, so a fixed wait stands
    # in; with it, a window that draws no frame fails here, as every check after would.
    if [ -n "$WIN" ]; then
        if [ -z "${XDG_RUNTIME_DIR:-}" ] ||
            grep -qx 'remote_control=false' $XDG_CONFIG_HOME/glimt/config 2>/dev/null; then
            sleep 1.5
        elif ! frame_drawn; then
            if [ "$V" = new ]; then fail "no frame drawn in 15 s: $*"; else note "old: no frame drawn in 15 s: $*"; fi
        fi
    fi
    xdotool windowfocus $WIN 2>/dev/null
    xdotool mousemove 800 400 2>/dev/null
}
# Waits up to 15 s for two answers of the window started last ($GPID, which is its name) to
# `where`, which it answers in a frame, so the frame before the second answer has been drawn.
# "Not done" (3) is an answer too, from a build without the hook. False when none came.
frame_drawn() {
    local answers=0 end=$((SECONDS + 15)) status
    while [ $SECONDS -lt $end ]; do
        timeout 5 $BIN --name $GPID --remote where . >/dev/null 2>&1; status=$?
        if [ $status = 0 ] || [ $status = 3 ]; then
            answers=$((answers + 1)); [ $answers = 2 ] && return 0
        else
            sleep 0.1
        fi
    done
    return 1
}
# The window is raised as well as focused, as a window manager does: Xvfb has none, and eframe
# runs no frame for a covered window, so a key sent to one would wait unread.
key() {
    xdotool windowraise $WIN 2>/dev/null; xdotool windowfocus $WIN 2>/dev/null
    xdotool key "$@" 2>/dev/null; sleep 0.6
}
# A click on each text in turn (a menu, then its item), by the text, not by a place that every
# change to the look would move: the test-hooks build's `--remote where` says where the text
# was drawn, and xdotool clicks there. A text NEW does not show fails, as every check after it
# would test nothing. The last release may lack the text or the hook, so for it this is a note.
menu() {
    for label in "$@"; do click_text 1 "$label"; sleep 0.5; done
}
# A right click on the text, as menu() clicks.
rclick() { click_text 3 "$1"; }
# where LABEL: where the text was drawn, as x y, or nothing when it is not on the screen.
where() { remote where "$1" 2>/dev/null | tr -d '\0'; }
# until_drawn LABEL [SECONDS]: waits until the window has drawn the text LABEL, such as a button of
# a dialog that opens, up to SECONDS (10); false when the time is up. `where` finds only a text
# noted whole, so LABEL is one that a `noted` call gives exactly.
until_drawn() { local label=$1; until_ok '[ -n "$(where "$label")" ]' ${2:-10}; }
# click_text BUTTON LABEL: the click of menu() and rclick(). The text comes a frame or more after
# the click or key that opens its menu, dialog or list, so it is waited for, up to ten seconds,
# and not for a fixed time.
click_text() {
    local at
    until_drawn "$2"
    at=$(where "$2")
    case $at in
        [0-9]*) xdotool mousemove ${at% *} ${at#* } click $1 2>/dev/null ;;
        *) if [ "$V" = new ]; then fail "new: $2 is not on the screen"; else note "old: $2 is not on the screen (or no hook)"; fi ;;
    esac
}
click() { xdotool mousemove $1 $2 click 1 2>/dev/null; sleep ${3:-1}; }
# Closing waits for what is being written (a turned image, the settings): so does this, up to
# ten seconds, before the kill that ends a Glimt that does not listen.
quit() {
    timeout 30 $BIN --remote-all quit >/dev/null 2>&1
    for i in $(seq 50); do kill -0 $GPID 2>/dev/null || break; sleep 0.2; done
    kill $GPID 2>/dev/null
    wait $GPID 2>/dev/null
}
shot() { import -window root /t/out/$1.png; }
# A shot of a screen at rest: shots 0.5 s apart until two are the same, up to 10 seconds, as
# thumbnails come late. A check that the screen changed compares with this, not with any shot.
settled() {
    local i
    shot $1
    for i in $(seq 20); do
        sleep 0.5; shot $1-next
        [ "$(compare -metric AE /t/out/$1.png /t/out/$1-next.png null: 2>&1 | cut -d' ' -f1)" = 0 ] \
            && break
        mv /t/out/$1-next.png /t/out/$1.png
    done
    rm -f /t/out/$1-next.png
}
# Waits for a state instead of a fixed pause, which a loaded machine (six parts at once)
# outruns: until the command succeeds, up to $2 seconds (10), in steps of 0.1 s; false when
# the time is up, and the check after it then says what is wrong.
until_ok() { local n=$(( ${2:-10} * 10 )); until eval "$1" >/dev/null 2>&1; do n=$((n - 1)); [ $n -le 0 ] && return 1; sleep 0.1; done; }
until_current() { until_ok "[ \"\$(remote current 2>/dev/null | tr -d '\\0')\" = \"$1\" ]" ${2:-10}; }
# until_listed FILE [SECONDS]: waits until no folder is being listed and FILE is in the list, up
# to SECONDS (60); false when the time is up. `--remote select` waits while a folder is listed
# and then prints the files that are not in the list, so it prints nothing only then. It also
# shows FILE.
until_listed() {
    local until=$(( $(date +%s) + ${2:-60} ))
    while [ "$(date +%s)" -lt $until ]; do
        remote select "$1" >/tmp/not-listed 2>/dev/null && [ ! -s /tmp/not-listed ] && return 0
        sleep 0.5
    done
    return 1
}
until_file() { until_ok "[ -e \"$1\" ]" ${2:-10}; }
until_gone() { until_ok "[ ! -e \"$1\" ]" ${2:-10}; }
# until_at_rest: waits until the window started last ($GPID) has no work left, up to 90 s; false
# when the time is up. `--wait` answers once no place is opened, no folder read, no thread works
# for the window and no file is written (answer_awaited_outcomes). After a start, that includes
# the start's look at the job logs a kill left, and the marks and log removals that follow it
# (FileOperations::new). `title` sets the title that Preferences gives already.
until_at_rest() { timeout 90 $BIN --name $GPID --wait --remote title >/dev/null 2>&1; }
# never_came WHAT: told when a wait for the step a section's checks are about (the work begun, a
# dialog open) ran out of time. The checks after it would blame the window for the wrong thing,
# so NEW fails here by name. The last release may lack the step, so for it this is a note.
never_came() { if [ "$V" = new ]; then fail "new: $1"; else note "old: $1"; fi; }
# The colour at X,Y of a screenshot: red, green, blue, yellow, magenta, cyan or other.
colour() {
    pixel $1 $2 $3 | {
        read r g b
        hi() { [ $1 -ge 110 ]; }
        lo() { [ $1 -le 90 ]; }
        if hi $r && lo $g && lo $b; then echo red
        elif lo $r && hi $g && lo $b; then echo green
        elif lo $r && lo $g && hi $b; then echo blue
        elif hi $r && hi $g && lo $b; then echo yellow
        elif hi $r && lo $g && hi $b; then echo magenta
        elif lo $r && hi $g && hi $b; then echo cyan
        else echo other; fi
    }
}
# Red or blue at X,Y of an image file, for the pictures that are half red, half blue.
side() { [ "$(convert "$1" -format "%[fx:p{$2}.r>0.5]" info:)" = 1 ] && echo red || echo blue; }
# Rows of the file list with thumbnails, at x 57.
ROWS=(337 419 501 583 665)
rows() { for y in "${ROWS[@]:0:$2}"; do colour $1 57 $y; done | tr '\n' ' ' | sed 's/ $//'; }
# The colour at X,Y of a screenshot as "r g b", 0-255 each.
pixel() {
    convert /t/out/$1.png -format "%[fx:int(255*p{$2,$3}.r)] %[fx:int(255*p{$2,$3}.g)] \
%[fx:int(255*p{$2,$3}.b)]" info:
}
# differ NAME A B: a check that A and B are not the same.
differ() { if [ "$2" != "$3" ]; then pass "$1"; else fail "$1: both '$2'"; fi; }
# matching NAME GEOMETRY EXPR: how many pixels of the screenshot NAME within GEOMETRY make the
# -fx expression EXPR true. ImageMagick 7's convert prints a line "list" before the answer
# when -fx is used, and 6 does not, so only the last line is the count.
matching() {
    convert /t/out/$1.png -crop $2 +repage -fx "$3" -format '%[fx:int(mean*w*h)]' info: |
        tail -1
}
# The colours of a notice, as -fx expressions. An error has a stripe and a warning sign in egui's
# light red (255,128,128), in which releases before 0.96 wrote every notice. An ordinary notice
# has a blue stripe (120,170,255), and the text on the card is near white.
NOTICE_RED='r>0.85 && g>0.38 && g<0.62 && b>0.38 && b<0.62'
NOTICE_BLUE='b>0.9 && r>0.38 && r<0.56 && g>0.58 && g<0.76'
NOTICE_WHITE='r>0.9 && g>0.9 && b>0.9'
# The pixels of a notice in the screenshot NAME, of either kind, at the foot of the image area.
# The pictures of a check that looks for a notice have neither colour.
notice_pixels() { matching $1 1040x300+240+500 "($NOTICE_RED) || ($NOTICE_BLUE)"; }
# until_notice NAME [SECONDS]: shots NAME until one shows a notice, up to SECONDS (10); false
# when none came.
until_notice() { until_notice_drawn notice_pixels "$@"; }
# until_error_notice NAME [SECONDS]: as until_notice, for an error's notice only (red), which a
# failed write must give. An ordinary notice ("Moved", "Saved") in its place does not count.
until_error_notice() { until_notice_drawn error_pixels "$@"; }
# The pixels of an error's notice in the screenshot NAME.
error_pixels() { matching $1 1040x300+240+500 "$NOTICE_RED"; }
# until_notice_drawn COUNT NAME [SECONDS]: shots NAME until COUNT finds a notice in it.
until_notice_drawn() {
    local i
    for i in $(seq $(( ${3:-10} * 2 ))); do
        shot $2
        [ "$($1 $2)" -gt 20 ] && return 0
        sleep 0.5
    done
    return 1
}
# The red value, 0-255, at X,Y of a screenshot.
red() { convert /t/out/$1.png -format "%[fx:int(255*p{$2,$3}.r)]" info:; }
first_image() { grep -o 'first image: [0-9]* ms' /tmp/glimt.err; }
wait_first() { for i in $(seq 240); do grep -q "first image" /tmp/glimt.err && break; sleep 0.5; done; }
rss() { awk '/RssAnon/ {printf "%d MB", $2 / 1024}' /proc/$GPID/status; }
# The smaller of the variable named $1 and the number $2, kept in $1: the best of the runs, as one
# can be slow by chance. within: yes when $1 is at most 1.5 times $2, plus the slack $3 (ms or
# MB): a few hundred ms vary by more than half when something else runs on the machine.
best() { eval "best_seen=\${$1:-}"; { [ -z "$best_seen" ] || [ "${2:-999999}" -lt "$best_seen" ]; } && eval "$1=${2:-999999}"; }
# Never yes without a value of each version: a missing new one would compare as equal, and a
# missing old one (999999, its run gave no number) would let any new value pass the limit.
within() {
    [ "${1:-999999}" != 999999 ] && [ "${2:-999999}" != 999999 ] &&
        [ $(( $1 * 2 )) -le $(( $2 * 3 + ${3:-0} * 2 )) ] && echo yes
}
hwm() { awk '/VmHWM/ {print $2}' /proc/$GPID/status; }
# The control of a check that expects nothing to change: that the keys reach the window at all.
# t turns the thumbnails off, which is saved to the settings file; a key lost on the way leaves
# it as it was. (Full screen would not do: Xvfb has no window manager to resize the window.)
keys_arrive() {
    local before; before=$(md5sum <$XDG_CONFIG_HOME/glimt/config 2>/dev/null)
    key t; sleep 1
    [ "$(md5sum <$XDG_CONFIG_HOME/glimt/config 2>/dev/null)" != "$before" ] && echo yes
    key t; sleep 0.5
}
# Glimt's processor time over three seconds, in ticks of 1/100 s: near 0 when it waits.
cpu() { awk '{print $14 + $15}' /proc/$GPID/stat; }
busy() { local a=$(cpu); sleep 3; echo $(($(cpu) - a)); }
# A part of the shown image chosen for Crop (Shift+C): a drag from 800,200 to 1200,600.
crop_part() {
    xdotool mousemove 800 200 mousedown 1; sleep 0.3; xdotool mousemove 1000 400; sleep 0.3
    xdotool mousemove 1200 600; sleep 0.3; xdotool mouseup 1; sleep 0.5
}
# The small tmpfs and ext2 of the checks of a full disk (faults=yes), and the FUSE share of the
# checks of a share that fails (lossyfs.py above): a section that uses one checks that it is
# mounted.
full=/mnt/full disk=/mnt/disk lossy=/mnt/lossy share=/mnt/share gvfs=/mnt/gvfs
# leave_free BYTES [AT]: the tmpfs (or the file system at AT) full but for BYTES. ext2 counts
# what was written only once it is on the disk, hence the syncs.
leave_free() {
    local at=${2:-$full}
    rm -f $at/.fill
    head -c 20M /dev/zero >$at/.fill 2>/dev/null
    sync -f $at/.fill
    truncate -s -$1 $at/.fill
    sync -f $at/.fill
}
# Pictures without the colours of a notice, which a gradient of blues with noise lacks.
blue_photo() { convert -size $1 gradient:navy-blue -attenuate 0.5 +noise Gaussian -quality 95 $2; }
# What the photo $1 and its sidecar $1.xmp hold, to follow them to their names.
odd_mount_pair() { echo "$(md5sum <$1 | cut -c1-32) $(cat $1.xmp)"; }
# The names in the folder $1, without the note planted beside a stale probe.
odd_mount_names() { ls -A $1 | grep -vxF .glimt-probe-notes.txt | tr '\n' ' '; }
# odd_mount_steps NAME MNT BACK: on a FUSE mount at MNT of the folder BACK, a Rename that
# changes only case, a Move with the sidecar and its Undo, and a Rename Many that changes case
# and swaps names, each photo with a sidecar (#326). All is read from BACK, which holds the true
# names. NEW must show every new name with each photo and sidecar whole under it, no hidden
# name left, and the stale probe of a killed Glimt removed by its own probe, never a file of
# another pattern beside it. OLD is noted. These hold the probe and the way of renaming chosen
# from it (0.119) on real mounts; 0.118 renamed through hidden names and passes most of them.
odd_mount_steps() {
    local name=$1 m=$2 b=$3 want got told p old_pairs
    odd_mount_check() { if [ $V = new ]; then expect "$name: $1" "$2" "$3"; else note "old: $name: $1: $2"; fi; }
    mkdir -p $m/sub $m/many
    blue_photo 64x64 $m/a.jpg; echo "sidecar a" >$m/a.jpg.xmp
    for n in 1 2 3; do blue_photo 64x64 $m/many/IMG_$n.JPG; echo "sidecar $n" >$m/many/IMG_$n.JPG.xmp; done
    # A probe left by a Glimt killed in it (a pid that does not run), and a file of another
    # pattern beside it, which no probe may touch. Made through the mount, as rclone keeps its
    # listing of a folder for minutes and would not see them on the server yet.
    # The sweep takes only names of the probe's own pattern that are over a minute old.
    echo stale >$m/.glimt-probe-999999-0a1b2c3d-0-a; touch -d '5 minutes ago' $m/.glimt-probe-999999-0a1b2c3d-0-a
    echo mine >$m/.glimt-probe-notes.txt
    want=$(odd_mount_pair $b/a.jpg)
    config confirm_trash=false confirm_delete=false
    start $m
    until_current $m/a.jpg 30
    key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a; xdotool type --delay 30 A.jpg; key Return
    told=no
    until_ok "[ \"\$(odd_mount_names $b)\" = 'A.jpg A.jpg.xmp many sub ' ]" 20 \
        || { until_error_notice $name-$V-case 10 && told=yes; }
    shot $name-$V-case
    got="$(odd_mount_names $b)told: $told"
    [ -e $b/A.jpg.xmp ] && got="$got $(odd_mount_pair $b/A.jpg)"
    odd_mount_check "a case-only Rename shows the new case, the photo and sidecar whole" \
        "$got" "A.jpg A.jpg.xmp many sub told: no $want"
    odd_mount_check "the stale probe removed, the file beside it kept" \
        "$(ls -A $b | grep -c '^\.glimt-probe-999999-0a1b2c3d-0-a$') $(cat $b/.glimt-probe-notes.txt 2>/dev/null)" "0 mine"
    p=$(ls $b | grep -ix a.jpg)
    answer $m/sub; key ctrl+m
    until_ok "[ \"\$(odd_mount_names $b/sub)\" = '$p $p.xmp ' ]" 20
    odd_mount_check "a Move within the mount, with its sidecar, whole" \
        "$(odd_mount_names $b)/ $(odd_mount_names $b/sub)$(odd_mount_pair $b/sub/$p 2>/dev/null)" \
        "many sub / $p $p.xmp $want"
    key ctrl+z
    until_ok "[ \"\$(odd_mount_names $b)\" = '$p $p.xmp many sub ' ]" 20
    odd_mount_check "the Move undone, whole" \
        "$(odd_mount_names $b)/ $(odd_mount_names $b/sub)$(odd_mount_pair $b/$p 2>/dev/null)" \
        "$p $p.xmp many sub / $want"
    quit
    # Sorted by name, descending: IMG_3 becomes img_1, IMG_2 img_2 (its case only) and IMG_1
    # img_3, which takes the name IMG_3 had where case folds.
    want=$(for n in 3 2 1; do odd_mount_pair $b/many/IMG_$n.JPG; done)
    old_pairs=$(for n in 1 2 3; do odd_mount_pair $b/many/IMG_$n.JPG; done)
    config sort_ascending=false
    start $m/many
    until_current $m/many/IMG_3.JPG 30
    key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 'img_#'; sleep 0.4
    key Return
    told=no
    until_ok "[ \"\$(odd_mount_names $b/many)\" = 'img_1.JPG img_1.JPG.xmp img_2.JPG img_2.JPG.xmp img_3.JPG img_3.JPG.xmp ' ]" 30 \
        || { until_error_notice $name-$V-many 10 && told=yes; }
    shot $name-$V-many
    quit
    got="$(odd_mount_names $b/many)told: $told"
    [ $told = yes ] && got="$got $(for n in 1 2 3; do odd_mount_pair $b/many/IMG_$n.JPG 2>/dev/null; done | md5sum | cut -c1-8) (old pairs $(echo "$old_pairs" | md5sum | cut -c1-8))"
    [ $told = no ] && got="$got $(for n in 1 2 3; do odd_mount_pair $b/many/img_$n.JPG 2>/dev/null; done)"
    odd_mount_check "Rename Many with a case change and a swap: each photo and sidecar whole under its new name" \
        "$got" "img_1.JPG img_1.JPG.xmp img_2.JPG img_2.JPG.xmp img_3.JPG img_3.JPG.xmp told: no $want"
    odd_mount_check "no hidden name left" \
        "$(ls -A $b $b/many $b/sub | grep '^\.glimt' | grep -vxF .glimt-probe-notes.txt | tr '\n' ' ')none" "none"
}

cd /tmp

# tools/screenshots/run.sh: the pictures for the README and the website, instead of the checks.
if [ -n "$SHOTS" ]; then
    as_version new
    . /t/shots.sh
    exit $FAILED
fi

section "saving turned: PNG, lossless WebP and lossy WebP with EXIF orientation 6"
for rotate in true false; do
    d=/tmp/turned-$rotate
    mkdir -p $d && cd $d
    convert -size 200x200 xc:red -size 200x200 xc:blue +append -depth 8 a.png
    convert a.png -define webp:lossless=true b.webp
    convert a.png -quality 90 c.webp
    exiftool -q -q -overwrite_original -Orientation#=6 -Make=Canon a.png b.webp c.webp
    cd /tmp
    config save_orientation=true auto_rotate=$rotate
    start $d
    for f in a b c; do key bracketright; key space; done
    sleep 6
    quit
    for f in a.png b.webp c.webp; do
        p() { side $d/$f $1; }
        size=$(identify -format '%wx%h' $d/$f)
        # Turned upright by EXIF and then a quarter turn: blue left; without EXIF, red on top.
        if [ $rotate = true ]; then got="$size $(p 10,100) $(p 390,100)"; want="400x200 blue red"
        else got="$size $(p 100,10) $(p 100,390)"; want="200x400 red blue"; fi
        expect "$f, Auto Rotate $rotate: pixels as shown" "$got" "$want"
        expect "$f, Auto Rotate $rotate: EXIF kept, upright" \
            "$(exiftool -s3 -n -Orientation -Make $d/$f | tr '\n' ' ')" "1 Canon "
    done
done

section "a turned lossy WebP keeps its ICC profile and pixels, also with colour management off"
for v in new old; do
    as_version $v
    for cm in true false; do
        d=/tmp/turned-icc-$v-$cm
        mkdir -p $d && cd $d
        convert -size 200x100 xc:'rgb(60,160,60)' -quality 90 a.webp
        exiftool -q -q -overwrite_original "-ICC_Profile<=$adobe" a.webp
        convert -size 20x20 xc:white z.png
        want="$(exiftool -s3 -ProfileDescription a.webp)"
        [ -n "$want" ] || fail "exiftool wrote no ICC profile into a.webp"
        cd /tmp
        config save_orientation=true color_management=$cm
        start $d
        key bracketright; key space
        sleep 6
        quit
        # The red of 60 rounds to 3 in twenties. Converted from Adobe RGB to sRGB it is about 0.
        got="$(identify -format '%wx%h' $d/a.webp) \
$(convert $d/a.webp -format '%[fx:int(p{50,100}.r*255/20+0.5)]' info:) \
$(exiftool -s3 -ProfileDescription $d/a.webp)"
        if [ $v = new ]; then
            expect "colour management $cm: turned, its profile kept, green as it was" \
                "$got" "100x200 3 $want"
        else note "old, colour management $cm: $got"; fi
    done
done

section "saves at once: a.png and a.webp of 6000x4000, turned one after the other"
d=/tmp/at-once
mkdir -p $d && cd $d
convert -size 3000x4000 xc:red -size 3000x4000 xc:blue +append a.png
convert a.png -define webp:lossless=true a.webp
cd /tmp
config save_orientation=true
start $d
key bracketright; key space; key bracketright; key space
# Both saves written: the loop that looked for no temporary file ended at once when a save had not
# begun, and quit kills a window still writing after ten seconds.
until_at_rest
quit
for f in a.png a.webp; do
    expect "$f: whole and turned" \
        "$(identify -format '%wx%h' $d/$f) $(side $d/$f 2000,10) $(side $d/$f 2000,5990)" \
        "4000x6000 red blue"
done
expect "no temporary files left" "$(ls -A $d | tr '\n' ' ')" "a.png a.webp "

section "a turn saved when another folder opens: to the turned image, not the new folder's"
for v in new old; do
    as_version $v
    d=/tmp/turn-open-$v
    mkdir -p $d/one $d/two
    convert -size 200x200 xc:red -size 200x200 xc:blue +append -depth 8 $d/one/a.png
    for f in one/b two/c two/d; do cp $d/one/a.png $d/$f.png; done
    config save_orientation=true
    start $d/one/b.png
    key bracketright
    timeout 30 $BIN --remote-all open $d/two >/dev/null 2>&1
    sleep 4
    quit
    got="$(cd $d && identify -format '%wx%h ' one/a.png one/b.png two/c.png two/d.png)"
    if [ $v = new ]; then
        expect "one/b.png turned, the rest as they were" "$got" "400x200 200x400 400x200 400x200 "
    else note "old: one/a one/b two/c two/d: $got"; fi
done

section "a JPEG turned and left: its orientation field saved, in the background"
d=/tmp/turn-jpeg
mkdir -p $d
convert -size 200x100 xc:red $d/a.jpg
cp $d/a.jpg $d/b.jpg
config save_orientation=true
start $d/a.jpg
key bracketright; key space; sleep 2      # turned clockwise, then the next image
quit
got="$(exiftool -s3 -n -Orientation $d/a.jpg) $(exiftool -s3 -n -Orientation $d/b.jpg)"
expect "a.jpg has orientation 6, b.jpg none" "$got" "6 "

section "Copy to Folder, then Move to Folder while its dialog is open: the copy is done, not a move"
for v in new old; do
    as_version $v
    d=/tmp/two-dialogs-$v
    mkdir -p $d/sub
    convert -size 100x100 xc:red $d/a.jpg
    printf '#!/bin/sh\nsleep 3\necho "%s"\n' $d/sub >/tmp/stub/zenity; chmod +x /tmp/stub/zenity
    config auto_refresh=false
    start $d/a.jpg
    key ctrl+c; key ctrl+m; until_file $d/sub/a.jpg; sleep 1
    quit
    got="$(ls $d | tr '\n' ' ')$(ls $d/sub | tr '\n' ' ')"
    if [ $v = new ]; then expect "a.jpg copied, still in its folder" "$got" "a.jpg sub a.jpg "
    else note "old: $got"; fi
done

section "a turned image renamed before its turn is saved: the turn saved under the new name"
for v in new old; do
    as_version $v
    d=/tmp/turn-rename-$v
    mkdir -p $d
    convert -size 200x200 xc:red -size 200x200 xc:blue +append -depth 8 $d/a.png
    convert -size 64x64 xc:lime $d/c.png
    config save_orientation=true
    start $d/a.png
    key bracketright                 # turned, not saved yet
    key ctrl+r; until_drawn "OK (Enter)"
    key ctrl+a; xdotool type b.png; key Return; sleep 1
    key space                        # moving on saves the turn
    until_ok "[ \"\$(identify -format '%wx%h' $d/b.png)\" = 200x400 ]" 3
    quit
    got="$(identify -format '%wx%h' $d/b.png 2>/dev/null)"
    if [ $v = new ]; then expect "b.png turned" "$got" "200x400"
    else note "old: b.png ${got:-missing}"; fi
done

section "an empty folder: the turn keys leave Glimt running"
for v in new old; do
    as_version $v
    d=/tmp/turn-empty-$v
    mkdir -p $d
    config
    start $d
    arrived=$(keys_arrive)
    key bracketright; key bracketleft; key shift+m
    alive=$(kill -0 $GPID 2>/dev/null && echo runs || echo ended)
    quit
    if [ $v = new ]; then
        expect "the keys reach the window (the control)" "$arrived" yes
        expect "Glimt still runs" "$alive" runs
    else note "old: $alive"; fi
done

section "an image that could not be read, put right by another program: read again when shown again"
d=/tmp/retry
mkdir -p $d
echo "not a picture" >$d/a.png
convert -size 600x400 xc:red $d/b.png
for v in new old; do
    as_version $v
    # No refresh of the folder, which would read everything again: the image itself must be.
    config auto_refresh=false
    # The folder read, so that Right finds b.png. The start waits three seconds for a first
    # image, which a.png never gives, so its read has failed by then.
    start $d/a.png; until_at_rest
    convert -size 600x400 xc:lime $d/a.png
    key Right; sleep 1; key Left; sleep 2
    shot retry-$v
    quit
    if [ $v = new ]; then expect "the image read again, not the old failure kept" "$(colour retry-$v 760 400)" green
    else note "old: $(colour retry-$v 760 400)"; fi
done

section "a turned image removed by another program: its turn goes to no other image"
for v in new old; do
    as_version $v
    d=/tmp/turn-gone-$v
    mkdir -p $d
    convert -size 200x200 xc:red -size 200x200 xc:blue +append -depth 8 $d/a.png
    # b.png green and yellow: shown unturned after a.png goes, its left half green at 400 410.
    convert -size 200x200 xc:lime -size 200x200 xc:yellow +append -depth 8 $d/b.png
    config save_orientation=true auto_refresh=true
    start $d/a.png
    sleep 2
    # The control that the turn was made: a.png's red left half at 400 410 before it, and the
    # turned a.png, upright and narrow, leaving that place. A lost key leaves it red.
    shot turn-gone-before-$v
    key bracketright                 # turned, not saved yet
    shot turn-gone-turned-$v
    rm $d/a.png; sleep 3             # gone, and the folder read again
    shot turn-gone-$v
    key space; sleep 2               # moving on saves a turn, if one is kept
    quit
    got="$(identify -format '%wx%h' $d/b.png)"
    shown=$(colour turn-gone-$v 400 410)
    turned="$(colour turn-gone-before-$v 400 410) $(colour turn-gone-turned-$v 400 410)"
    if [ $v = new ]; then
        expect "a.png red at the left, then turned away from there (the control)" \
            "${turned% *} $([ "${turned#* }" != red ] && echo turned)" "red turned"
        expect "b.png as it was" "$got" "400x200"
        expect "b.png shown unturned" "$shown" green
    else note "old: b.png $got, shown $shown"; fi
done

section "subfolders, auto refresh off: copy and move to the folder and a subfolder"
d=/tmp/subfolders
mkdir -p $d/sub/deep && cd $d
convert -size 300x200 xc:red a.jpg
convert -size 300x200 xc:lime b.jpg
convert -size 300x200 xc:blue sub/c.jpg
convert -size 300x200 xc:yellow sub/d.jpg
cd /tmp
config auto_refresh=false
start $d
remote subfolders on; until_at_rest
answer $d/sub; key ctrl+c; until_file $d/sub/a.jpg; sleep 1
key space; key space; key space; answer $d; key ctrl+m; until_file $d/c.jpg; sleep 1
key Home; key space; answer $d/sub/deep; key ctrl+m; until_file $d/sub/deep/b.jpg; sleep 1
shot subfolders
quit
expect "files on disk" "$(cd $d && find . -name '*.jpg' | sort | tr '\n' ' ')" \
    "./a.jpg ./c.jpg ./sub/a.jpg ./sub/d.jpg ./sub/deep/b.jpg "
# a.jpg, c.jpg, sub/a.jpg, sub/d.jpg, sub/deep/b.jpg
expect "the list follows" "$(rows subfolders 5)" "red blue red yellow green"

section "Include Subfolders saved on: on at the next start, off again by --remote subfolders off"
for v in new old; do
    as_version $v
    d=/tmp/subfolders-start-$v
    mkdir -p $d/sub
    for f in a b; do convert -size 64x64 xc:red $d/$f.jpg; done
    for f in c d e; do convert -size 64x64 xc:blue $d/sub/$f.jpg; done
    config show_subfolders=true
    start $d
    until_at_rest
    key ctrl+a
    listed=$(remote selection 2>/dev/null | tr '\0' '\n' | grep -c .)
    remote subfolders off >/dev/null 2>&1; until_at_rest
    key ctrl+a
    own=$(remote selection 2>/dev/null | tr '\0' '\n' | grep -c .)
    quit
    # --remote subfolders is for this session only, so the setting is still on at the next start.
    start $d
    until_at_rest
    key ctrl+a
    again=$(remote selection 2>/dev/null | tr '\0' '\n' | grep -c .)
    quit
    if [ $v = new ]; then
        expect "on at the start: all five" "$listed" 5
        expect "off by --remote: the folder's own two" "$own" 2
        expect "on again at the next start: all five" "$again" 5
    else note "old: $listed, then $own, then $again at the next start"; fi
done

section "Include Subfolders This Session: on for this run, not kept at the next start"
for v in new old; do
    as_version $v
    d=/tmp/subfolders-session-$v
    mkdir -p $d/sub
    for f in a b; do convert -size 64x64 xc:red $d/$f.jpg; done
    for f in c d e; do convert -size 64x64 xc:blue $d/sub/$f.jpg; done
    config
    start $d
    until_at_rest
    remote subfolders on >/dev/null 2>&1; until_at_rest
    key ctrl+a
    on=$(remote selection 2>/dev/null | tr '\0' '\n' | grep -c .)
    quit
    start $d
    until_at_rest
    key ctrl+a
    next=$(remote selection 2>/dev/null | tr '\0' '\n' | grep -c .)
    quit
    saved=$(grep -c '^include_subfolders=true$' $XDG_CONFIG_HOME/glimt/config)
    if [ $v = new ]; then
        expect "on by --remote: all five" "$on" 5
        expect "the next start: the folder's own two" "$next" 2
        expect "the setting not saved" "$saved" 0
    else note "old: $on, then $next at the next start, saved $saved"; fi
done

section "no busy loop: zoomed panes, a random slideshow behind a search or in panes one at a time"
# The slideshow changes its image every second, which costs some; the old loop costs thousands.
d=/tmp/busy
mkdir -p $d/panes $d/show
for i in 1 2 3 4; do convert -size 3000x2000 xc: +noise Random -quality 85 $d/panes/$i.jpg; done
for i in 1 2 3 4 5 6; do convert -size 64x64 xc:"rgb($((i * 40)),0,0)" $d/show/alpha$i.png; done
convert -size 64x64 xc:blue $d/show/omega.png
for v in new old; do
    as_version $v
    config layout=2x2
    start $d/panes/1.jpg; sleep 3
    key z; sleep 3
    panes=$(busy)
    quit
    # No fade: it draws every frame for its 400 ms, which is wanted, not a busy loop.
    config slideshow_random=true slideshow_repeat=true slideshow_delay=1 slideshow_fade=0
    start --slideshow $d/show; sleep 2
    key slash; xdotool type omega; sleep 2
    slideshow=$(busy)
    quit
    # Four panes, one image at a time, no fade: a new round begins once, then goes on.
    config slideshow_random=true slideshow_repeat=true slideshow_delay=1 slideshow_fade=0 layout=2x2 slideshow_one_image_at_a_time=2x2
    start --slideshow $d/show; sleep 4
    shot turns-a-$v
    turns=$(busy)
    shot turns-b-$v
    quit
    moved=$(for s in a b; do convert /t/out/turns-$s-$v.png -crop 1300x900+260+40 rgb:- | md5sum; done | uniq | wc -l)
    if [ $v = new ]; then
        expect "zoomed panes: Glimt at rest" "$([ $panes -lt 60 ] && echo yes)" yes
        expect "a random slideshow behind a search: Glimt at rest" "$([ $slideshow -lt 300 ] && echo yes)" yes
        expect "a random slideshow in four panes, one at a time: Glimt at rest" "$([ $turns -lt 300 ] && echo yes)" yes
        expect "... and its panes still change" "$moved" 2
    fi
    note "$v: ticks in 3 s: zoomed panes $panes, slideshow $slideshow, panes one at a time $turns (moved: $moved)"
done

section "a delete that fails in a subfolder: the file comes back"
for v in new old; do
    as_version $v
    d=/tmp/failed-delete-$v
    mkdir -p $d/sub && cd $d
    convert -size 300x200 xc:blue a.jpg
    convert -size 300x200 xc:red sub/b.jpg
    convert -size 300x200 xc:lime sub/c.jpg
    chmod 555 sub
    cd /tmp
    config auto_refresh=false confirm_delete=false
    start $d
    remote subfolders on >/dev/null 2>&1; until_at_rest
    key space; key shift+Delete; sleep 3
    shot failed-delete-$v
    # A delete that can succeed, so the check above cannot pass by nothing happening.
    key Home; key shift+Delete; until_gone $d/a.jpg; sleep 1
    quit
    chmod 755 $d/sub
    # a.jpg, sub/b.jpg (not deleted), sub/c.jpg
    if [ $v = new ]; then
        expect "the file is in the list again" "$(rows failed-delete-new 3)" "blue red green"
        expect "a file that can go is deleted" "$(ls $d)" "sub"
    else note "old: $(rows failed-delete-old 3)"; fi
done

section "a delete that fails in a collection: the image stays in the collection"
for v in new old; do
    as_version $v
    d=/tmp/failed-collection-delete-$v
    mkdir -p $d/ro
    convert -size 300x200 xc:blue $d/a.jpg
    convert -size 300x200 xc:red $d/ro/b.jpg
    chmod 555 $d/ro
    printf '#GQview collection\n"%s/a.jpg"\n"%s/ro/b.jpg"\n' $d $d >$d/show.gqv
    config auto_refresh=false confirm_delete=false
    start $d/show.gqv
    until_at_rest
    key End; key shift+Delete; sleep 3     # ro/b.jpg cannot be deleted
    # One that can go: the check above cannot pass by nothing happening.
    key Home; key shift+Delete; until_gone $d/a.jpg; sleep 1
    quit
    chmod 755 $d/ro
    got=$(grep -c 'ro/b.jpg' $d/show.gqv)
    if [ $v = new ]; then
        expect "b.jpg still in the collection" "$got" 1
        expect "a.jpg deleted" "$([ -e $d/a.jpg ] || echo gone)" gone
    else note "old: b.jpg lines in the collection: $got"; fi
done

section "a delete that fails while the same collection is opened again: the image comes back"
for v in new old; do
    as_version $v
    d=/tmp/reopen-delete-$v
    mkdir -p $d
    convert -size 300x200 xc:blue $d/a.jpg
    convert -size 300x200 xc:red $d/b.jpg
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n' $d $d >$d/show.gqv
    # A stand-in gio whose trash fails after 4 seconds: time to open the collection again.
    printf '#!/bin/sh\nsleep 4\necho "trash refused" >&2\nexit 1\n' >/tmp/stub/gio
    chmod +x /tmp/stub/gio
    config auto_refresh=false confirm_trash=false
    start $d/show.gqv
    until_at_rest
    key ctrl+d                       # a.jpg to the trash: out of the list meanwhile
    remote open $d/show.gqv >/dev/null 2>&1
    sleep 1
    shown=$(remote current | tr -d '\0')
    during=$(grep -c 'a.jpg' $d/show.gqv)
    sleep 6
    quit
    rm /tmp/stub/gio
    got=$(grep -c 'a.jpg' $d/show.gqv)
    if [ $v = new ]; then
        # Held out of the list opened again while the delete runs (the control: the delete
        # was under way), but in the collection's file until it is really gone.
        expect "a.jpg held out of the collection opened again while it is deleted" "$shown" "$d/b.jpg"
        expect "a.jpg in the collection's file while the delete runs" "$during" 1
        expect "a.jpg in the collection after the delete failed" "$got" 1
    else note "old: shown $shown, a.jpg lines during $during, after $got"; fi
done

section "a slideshow one pane at a time, the folder read again: the second pane keeps its file"
for v in new old; do
    as_version $v
    d=/tmp/panes-refresh-$v
    mkdir -p $d
    convert -size 300x200 xc:red $d/a.png
    convert -size 300x200 xc:blue $d/b.png
    convert -size 300x200 xc:lime $d/c.png
    config layout=2x1 slideshow_one_image_at_a_time=2x1 slideshow_delay=60 auto_refresh=true
    start $d/a.png
    until_at_rest
    key s; sleep 2                                  # a in the first pane, b in the second
    convert -size 300x200 xc:yellow $d/aa.png       # another program: now at place 1
    sleep 3
    shot panes-refresh-$v
    quit
    got=$(colour panes-refresh-$v 1020 410)
    if [ $v = new ]; then expect "the second pane still shows b.png" "$got" blue
    else note "old: $got"; fi
done

section "a file of the same name opened in another folder: not at the zoom of the one before"
for v in new old; do
    as_version $v
    d=/tmp/same-name-$v
    mkdir -p $d/one $d/two
    convert -size 400x300 xc:blue -fill red -draw 'rectangle 100,75 300,225' $d/one/a.png
    cp $d/one/a.png $d/two/a.png
    config
    start $d/one/a.png
    sleep 2
    key equal; key equal; sleep 1
    # The control that the zoom was made: zoomed in, the red middle reaches 400 410.
    settled same-name-zoomed-$v
    remote open $d/two/a.png >/dev/null 2>&1; until_current $d/two/a.png
    # A screen at rest: `current` is answered in the frame that opens two/a.png, before that
    # frame is drawn, so a shot at once still shows one/a.png zoomed in.
    settled same-name-$v
    quit
    got=$(colour same-name-$v 400 410)
    if [ $v = new ]; then
        expect "one/a.png zoomed in (the control)" "$(colour same-name-zoomed-$v 400 410)" red
        expect "fitted, not zoomed" "$got" blue
    else note "old: $got"; fi
done

section "the folder read again while zoomed in: the zoom stays"
for v in new old; do
    as_version $v
    d=/tmp/refresh-zoom-$v
    mkdir -p $d
    # Blue with a red middle: zoomed in, red reaches the left of the image area.
    convert -size 400x300 xc:blue -fill red -draw 'rectangle 100,75 300,225' $d/a.png
    config auto_refresh=true
    start $d/a.png
    sleep 2
    key equal; key equal; sleep 1
    convert -size 64x64 xc:lime $d/z.png      # another program writes to the folder
    sleep 3
    shot refresh-zoom-$v
    quit
    got=$(colour refresh-zoom-$v 400 410)
    if [ $v = new ]; then expect "still zoomed in" "$got" red
    else note "old: $got"; fi
done

section "a JPEG too large for one decode at 1:1: sharp through djpeg, and told when djpeg fails (#369)"
d=/tmp/huge-jpeg
mkdir -p $d
# 20000×9600 in stripes of 16 pixels, red then blue, written a row at a time: 576 MB at full
# resolution, more than one decode may take (512 MB). So 0.119 shows it at the window's size,
# the stripes a blur, whatever the largest texture side of Xvfb's GL is.
python3 -c 'import sys
o = sys.stdout.buffer
o.write(b"P6\n20000 9600\n255\n")
row = (b"\xff\0\0" * 16 + b"\0\0\xff" * 16) * 625
for _ in range(9600): o.write(row)' | cjpeg -quality 90 -outfile $d/huge.jpg
# At 1:1 the image's middle column 10000 is at x 760: 9992 is red, 10008 blue.
huge_jpeg_stripes() { shot $1; echo "$(colour $1 752 410) $(colour $1 768 410)"; }
for v in new old; do
    as_version $v
    # djpeg itself, noting that it ran.
    printf '#!/bin/sh\necho ran >>/tmp/huge-jpeg-djpeg\nexec /usr/bin/djpeg "$@"\n' >/tmp/stub/djpeg
    chmod +x /tmp/stub/djpeg; rm -f /tmp/huge-jpeg-djpeg
    config
    start $d/huge.jpg
    key z
    until_ok '[ "$(huge_jpeg_stripes huge-jpeg-$v)" = "red blue" ]' 20
    got=$(huge_jpeg_stripes huge-jpeg-$v)
    ran=$([ -s /tmp/huge-jpeg-djpeg ] && echo ran)
    quit
    # A djpeg that fails: the image is decoded whole at a fraction, and the user is told.
    printf '#!/bin/sh\necho "djpeg refused" >&2\nexit 1\n' >/tmp/stub/djpeg
    start $d/huge.jpg
    key z
    told=$(until_notice huge-jpeg-told-$v 20 && echo told)
    quit
    if [ $v = new ]; then
        expect "the stripes sharp at 1:1" "$got" "red blue"
        expect "djpeg decoded the part on screen" "$ran" ran
        expect "djpeg failing: told" "$told" told
    else note "old: $got, djpeg ${ran:-not run}, ${told:-not told}"; fi
done

section "a refresh keeps the selection: a delete after it takes what was selected"
for v in new old; do
    as_version $v
    d=/tmp/refresh-selection-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    config confirm_delete=false
    start $d
    # a and b selected, then a file comes from elsewhere and auto refresh reads the folder.
    menu a.jpg; xdotool keydown ctrl; menu b.jpg; xdotool keyup ctrl
    cp $d/c.jpg $d/new.jpg; sleep 3
    shot refresh-selection-$v
    key shift+Delete; until_gone $d/a.jpg; until_gone $d/b.jpg; sleep 1
    quit
    left=$(ls $d | tr '\n' ' ')
    if [ $v = new ]; then expect "the selected files deleted" "$left" "c.jpg new.jpg "
    else note "old, left: $left"; fi
done

section "--remote current and selection: the paths, each ending in NUL, also with a line break"
for v in new old; do
    as_version $v
    d=/tmp/remote-query-$v
    mkdir -p $d
    for c in a b; do convert -size 300x200 xc:red $d/$c.jpg; done
    convert -size 300x200 xc:red "$d/line
break.jpg"
    config auto_refresh=false
    start $d/a.jpg
    sleep 1
    current=$(remote current | tr '\0' '|')
    menu a.jpg; xdotool keydown ctrl; menu b.jpg; xdotool keyup ctrl
    selection=$(remote selection | tr '\0' '|')
    # The name with a line break, shown: its path read whole, the file found by it.
    key End; sleep 1
    size=$(remote current | xargs -0 stat -c %s 2>/dev/null)
    mode=$(stat -c %a $XDG_RUNTIME_DIR/glimt)
    quit
    if [ $v = new ]; then
        expect "current: the shown image" "$current" "$d/a.jpg|"
        expect "selection: both selected" "$selection" "$d/a.jpg|$d/b.jpg|"
        expect "a name with a line break comes whole" "$size" "$(stat -c %s "$d/line
break.jpg")"
        expect "the sockets' folder only for the user" "$mode" 700
    else note "old: current '$current', folder $mode"; fi
done

section "--remote info: every key of the image shown and of a file named, with its EXIF, keywords and stars"
# Before 0.78.0 the command did not exist, and the client refused it with exit status 2.
for v in new old; do
    as_version $v
    d=/tmp/remote-info-$v
    mkdir -p $d/other
    convert -size 300x200 xc:red $d/a.jpg
    exiftool -q -q -overwrite_original -Make=Canon "-Model=Canon EOS R6" -Orientation#=6 \
        "-DateTimeOriginal=2020:01:02 03:04:05" $d/a.jpg
    cat >$d/a.jpg.xmp <<'EOF'
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:subject><rdf:Bag><rdf:li>beach</rdf:li><rdf:li>sea</rdf:li></rdf:Bag></dc:subject>
<dc:description><rdf:Alt><rdf:li xml:lang="x-default">Sunset</rdf:li></rdf:Alt></dc:description>
</rdf:Description></rdf:RDF></x:xmpmeta>
EOF
    convert -size 40x30 xc:blue $d/other/b.png
    # Marks 1 and 4 (bits 9) and three stars.
    mkdir -p $XDG_STATE_HOME/glimt
    printf '9\t3\t%s\n' $d/a.jpg >$MARKS
    config auto_refresh=false
    start $d/a.jpg
    until_at_rest                    # the marks read
    shown=$(remote info 2>/dev/null)
    named=$(remote info $d/other/b.png 2>/dev/null)
    quit
    pick() { printf '%s\n' "$1" | awk -F '\t' -v keys="$2" \
        'BEGIN { n = split(keys, k, " "); for (i = 1; i <= n; i++) want[k[i]] = 1 }
         $1 in want { printf "%s=%s|", $1, $2 }'; }
    if [ $v = new ]; then
        expect "info: the keys, all and in order" "$(printf '%s\n' "$shown" | cut -f1 | tr '\n' ' ')" \
            "path file_size modified width height format orientation stars marks keywords comment alt_text extended_description exif.camera exif.lens exif.taken exif.exposure exif.aperture exif.iso exif.focal_length exif.exposure_bias exif.flash exif.gps "
        expect "info: the values of the image shown" \
            "$(pick "$shown" "path width height format orientation stars marks keywords comment exif.camera exif.taken")" \
            "path=$d/a.jpg|width=300|height=200|format=jpg|orientation=6|stars=3|marks=1,4|keywords=beach; sea|comment=Sunset|exif.camera=Canon EOS R6|exif.taken=2020:01:02 03:04:05|"
        expect "info: a file named that is not in the list" "$(pick "$named" "path width format stars")" \
            "path=$d/other/b.png|width=40|format=png|stars=0|"
    else note "old: '$shown'"; fi
done

section "--remote to a minimized window: answered at once, the image changes once it is shown"
# eframe runs no ui for a minimized window. In 0.76.0 before its fix, the window answered only
# in its ui, so every command waited 10 s for "no answer" and exited 1.
for v in new old; do
    as_version $v
    d=/tmp/remote-hidden-$v
    mkdir -p $d
    convert -size 1200x800 xc:red $d/a.png
    convert -size 1200x800 xc:blue $d/b.png
    config auto_refresh=false
    start $d/a.png
    # Minimized as a window manager marks it, which is what eframe reads. The test display has
    # no window manager, so the mark is set by hand, and the window is unmapped as well.
    xprop -id $WIN -f _NET_WM_STATE 32a -set _NET_WM_STATE _NET_WM_STATE_HIDDEN
    xdotool windowunmap $WIN 2>/dev/null
    sleep 1
    t0=$(date +%s%N)
    remote next >/dev/null 2>&1
    status=$?
    ms=$(( ($(date +%s%N) - t0) / 1000000 ))
    current=$(remote current 2>/dev/null | tr -d '\0')
    xprop -id $WIN -remove _NET_WM_STATE
    xdotool windowmap $WIN 2>/dev/null
    sleep 2
    xdotool windowfocus $WIN 2>/dev/null
    settled remote-hidden-$v
    shown=$(colour remote-hidden-$v 800 400)
    quit
    if [ $v = new ]; then
        expect "next to a minimized window: exit 0" "$status" 0
        expect "next answered at once (under 3 s: $ms ms)" "$([ $ms -lt 3000 ] && echo yes)" yes
        expect "current answered while minimized" "$current" "$d/b.png"
        expect "the next image is shown once the window is shown" "$shown" blue
    else note "old: exit $status in $ms ms, current '$current', shown $shown"; fi
done

section "--remote quit to a minimized window while copying: it waits, and ends once the copies are whole"
# eframe runs no ui for a minimized window. In 0.76.0 before its fix, a close there met no guard,
# so the window ended halfway through the copy.
# #289: the photos are read from the FUSE share at /mnt/lossy while /tmp/lossy-slow names their
# folder, about 2.5 s a photo, so the copy is still at it when the quit comes on any machine.
# Before, 240 copies of 25 MB on a disk were all done before the quit on a fast machine.
faults=yes
for v in new old; do
    if ! grep -q ' /mnt/lossy fuse' /proc/mounts; then
        fail "no FUSE share at /mnt/lossy: run.sh's containers need --privileged for /dev/fuse"
        break
    fi
    as_version $v
    d=/mnt/lossy/quit-hidden-$v
    rm -f /tmp/lossy-slow
    rm -rf $d; mkdir -p $d/to
    # 20 names of one file of 1 MB, read slowly.
    head -c 1000000 /dev/urandom >$d/000.jpg
    for i in $(seq -w 1 19); do ln $d/000.jpg $d/$i.jpg; done
    config
    start $d
    until_listed $d/19.jpg
    key ctrl+a
    answer $d/to
    echo /quit-hidden-$v >/tmp/lossy-slow
    key ctrl+c
    until_ok '[ -n "$(ls -A $d/to)" ]' || never_came "the copy began no file in 10 s"
    # Minimized as in the section before.
    xprop -id $WIN -f _NET_WM_STATE 32a -set _NET_WM_STATE _NET_WM_STATE_HIDDEN
    xdotool windowunmap $WIN 2>/dev/null
    sleep 0.5
    remote quit >/dev/null 2>&1
    sleep 1
    waited=$(kill -0 $GPID 2>/dev/null && echo waits || echo closed)
    for i in $(seq 240); do kill -0 $GPID 2>/dev/null || break; sleep 0.5; done
    ended=$(kill -0 $GPID 2>/dev/null && echo runs || echo ended)
    quit
    rm -f /tmp/lossy-slow
    whole=$(find $d/to -name '*.jpg' -size 1000000c | wc -l)
    parts=$(ls -A $d/to | grep -c glimt-tmp)
    rm -rf $d
    if [ $v = new ]; then
        expect "the minimized window waits for the copies" "$waited" waits
        expect "it ends once they are done, still minimized" "$ended" ended
        expect "all 20 copies whole, no hidden ones left" "$whole $parts" "20 0"
    else note "old: $waited, then $ended, $whole whole, $parts hidden"; fi
done

section "two jobs at once: a Stop in the list of jobs ends only its own"
# #427: the status bar's one Stop ended every job. Both jobs read their photos slowly, about 2.5 s
# a photo, as in the section before, so both still run when the list is opened.
faults=yes
for v in new old; do
    if ! grep -q ' /mnt/lossy fuse' /proc/mounts; then
        fail "no FUSE share at /mnt/lossy: run.sh's containers need --privileged for /dev/fuse"
        break
    fi
    as_version $v
    d=/mnt/lossy/two-jobs-$v
    moved=/tmp/two-jobs-moved-$v
    rm -f /tmp/lossy-slow
    rm -rf $d $moved; mkdir -p $d/copies $moved
    for i in $(seq -w 1 20); do head -c 1000000 /dev/urandom >$d/copy-$i.jpg; done
    for i in $(seq -w 1 10); do head -c 1000000 /dev/urandom >$d/move-$i.jpg; done
    config
    start $d
    until_listed $d/move-10.jpg
    echo /two-jobs-$v >/tmp/lossy-slow
    answer $d/copies
    remote select $d/copy-*.jpg >/dev/null 2>&1
    key ctrl+c
    until_ok '[ -n "$(ls -A $d/copies)" ]' || never_came "the copy began no file in 10 s"
    answer $moved
    remote select $d/move-*.jpg >/dev/null 2>&1
    key ctrl+m
    until_ok '[ -n "$(ls -A $moved)" ]' || never_came "the move began no file in 10 s"
    if [ $v = new ]; then
        jobs=$(printf '2 jobs \xee\x84\xbc')
        click_text 1 "$jobs"
        until_drawn "Stop, Copying"
        shot two-jobs
        key Escape
        until_ok '[ -z "$(where "Stop, Copying")" ]' || fail "Esc did not close the list of jobs"
        click_text 1 "$jobs"
        click_text 1 "Stop, Copying"
    else
        click_text 1 "Stop"
    fi
    until_at_rest
    copies=$(ls $d/copies | wc -l)
    went=$(ls $moved | wc -l)
    quit
    rm -f /tmp/lossy-slow
    rm -rf $d $moved
    if [ $v = new ]; then
        expect "the copy stopped before its end ($copies of 20)" "$([ $copies -lt 20 ] && echo yes)" yes
        expect "the move went on to its last photo" "$went" 10
    else note "old: $copies of 20 copied, $went of 10 moved"; fi
done

section "SIGTERM while moving to another disk: it waits, ends when every file is moved, marks follow"
# Before 0.78.0 a SIGTERM (a logout, kill) ended Glimt at once, halfway through the move, and the
# marks stayed on the names the moved files had before.
for v in new old; do
    as_version $v
    # From the tmpfs /dev/shm to the disk under /tmp, so each file is copied, not renamed.
    d=/dev/shm/sigterm-$v
    to=/tmp/sigterm-to-$v
    mkdir -p $d $to
    # 240 names of one file of 25 MB, as in the section before: 6 GB written to the disk.
    head -c 25000000 /dev/urandom >$d/000.jpg
    for i in $(seq -w 1 239); do ln $d/000.jpg $d/$i.jpg; done
    mkdir -p $XDG_STATE_HOME/glimt    # a part may start at this section
    for f in $d/*.jpg; do printf '1\t0\t%s\n' $f; done >$MARKS
    config
    start $d
    until_listed $d/239.jpg
    key ctrl+a
    answer $to
    key ctrl+m
    until_ok '[ -n "$(ls -A $to)" ]' || never_came "the move began no file in 10 s"
    kill -TERM $GPID
    sleep 1
    waited=$(kill -0 $GPID 2>/dev/null && echo waits || echo closed)
    for i in $(seq 240); do kill -0 $GPID 2>/dev/null || break; sleep 0.5; done
    ended=$(kill -0 $GPID 2>/dev/null && echo runs || echo ended)
    quit
    moved="$(find $to -name '*.jpg' -size 24415k | wc -l) $(ls -A $d | wc -l)"
    marks="$(grep -c "	$to/" $MARKS) $(grep -c "	$d/" $MARKS)"
    rm -rf $d $to    # 6 GB
    if [ $v = new ]; then
        expect "the window waits for the move" "$waited" waits
        expect "it ends once the files are moved" "$ended" ended
        expect "all 240 moved, none left behind" "$moved" "240 0"
        expect "the marks on the moved files, none on the old names" "$marks" "240 0"
    else note "old: $waited, then $ended, moved and left $moved, marks $marks"; fi
done

section "SIGHUP to a window at rest: it ends at once, and its state is written"
for v in new old; do
    as_version $v
    d=/tmp/sighup-$v
    mkdir -p $d
    convert -size 300x200 xc:red $d/a.jpg
    rm -f $XDG_STATE_HOME/glimt/state
    config
    start $d
    kill -HUP $GPID
    until_ok "! kill -0 $GPID" 5 && ended=ended || ended=runs
    state=$(grep -c . $XDG_STATE_HOME/glimt/state 2>/dev/null)
    quit
    rm -rf $d
    if [ $v = new ]; then
        expect "it ends within five seconds" "$ended" ended
        expect "the state file written" "$([ "${state:-0}" -gt 0 ] && echo written)" written
    else note "old: $ended, state lines ${state:-none}"; fi
done

section "thumbnails in the image area (G): ↓ moves a row, Enter shows the image, Esc the grid"
for v in new old; do
    as_version $v
    d=/tmp/area-grid-$v
    mkdir -p $d
    convert -size 300x200 xc:red /tmp/area-grid.jpg
    for i in $(seq -w 1 40); do ln -f /tmp/area-grid.jpg $d/f$i.jpg; done
    config auto_refresh=false
    start $d/f01.jpg
    n() { remote current | tr -d '\0' | sed 's/.*f0*\([0-9]*\)\.jpg/\1/'; }
    key g; key Down; row=$(n)
    key Return; key Down; one=$(n)
    key Escape; key Down; back=$(n)
    quit
    # The grid's row is its columns; the old release has no grid, and ↓ moves one image.
    cols=$((row - 1))
    if [ $v = new ]; then
        if [ "$cols" -gt 1 ]; then pass "↓ in the grid moves a row ($cols)"
        else fail "↓ in the grid moves a row: went to f$row"; fi
        expect "Enter shows the image: ↓ moves one" "$one" $((row + 1))
        expect "Esc goes back to the grid: ↓ moves a row" "$back" $((one + cols))
    else note "old: ↓ went to f$row, then f$one, f$back"; fi
done

section "the grid in the image area (G) with thumbnails and details on: the side panel has names"
for v in new old; do
    as_version $v
    d=/tmp/grid-names-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    config thumbnails=true file_details=true
    start $d
    key g
    # Thumbnails come late under load: a shot before them would find no red and pass.
    settled grid-names-$v
    quit
    # The side panel below the toolbar, left of the grid: red only where a thumbnail is drawn.
    reds=$(matching grid-names-$v 235x700+0+100 '(r>0.5&&g<0.3&&b<0.3)')
    # The control: the grid right of it has its red thumbnails, so they were drawn at all.
    grid_reds=$(matching grid-names-$v 600x500+300+100 '(r>0.5&&g<0.3&&b<0.3)')
    if [ $v = new ]; then
        expect "no thumbnails over the side panel's names" "$reds" 0
        expect "the grid has its thumbnails (the control)" "$([ "${grid_reds:-0}" -gt 0 ] && echo yes)" yes
    else note "old: $reds red pixels in the side panel"; fi
done

section "View → Thumbnails in Image Area: ticked while the grid shows, not on an image opened from it"
for v in new old; do
    as_version $v
    d=/tmp/grid-tick-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    config
    start $d
    key g; sleep 1
    menu View; sleep 1
    at_grid=$(where "Thumbnails in Image Area")
    shot grid-tick-grid-$v
    menu View; key Return; sleep 1        # the menu closed, then an image opened from the grid
    menu View; sleep 1
    at_image=$(where "Thumbnails in Image Area")
    shot grid-tick-image-$v
    quit
    # A ticked row is filled with the accent (blue, 53 132 228): count it along the row.
    ticked() {
        [ -n "$2" ] || { echo "not shown"; return; }
        local n
        n=$(matching $1 300x1+$(( ${2% *} - 150 ))+${2#* } '(b>0.7&&r<0.4)')
        [ "$n" -gt 100 ] && echo ticked || echo -
    }
    grid=$(ticked grid-tick-grid-$v "$at_grid"); image=$(ticked grid-tick-image-$v "$at_image")
    if [ $v = new ]; then
        expect "ticked while the grid shows" "$grid" ticked
        expect "not ticked on an image opened from the grid" "$image" -
    else note "old: $grid with the grid, $image on an image opened from it"; fi
done

section "View → Thumbnail Size → Large: the grid's thumbnails larger, and the size saved"
for v in new old; do
    as_version $v
    d=/tmp/grid-size-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    config
    start $d
    key g
    # The pointer off the grid, where no cell is lit and no name pops up over the thumbnails.
    xdotool mousemove 1270 790
    settled grid-size-small-$v
    menu View "Thumbnail Size" Large; sleep 1
    xdotool mousemove 1270 790
    settled grid-size-large-$v
    quit
    # The grid in the image area, right of the side panel: red only where a thumbnail is.
    red_in() { matching $1 1000x640+260+110 '(r>0.5&&g<0.3&&b<0.3)'; }
    small=$(red_in grid-size-small-$v); large=$(red_in grid-size-large-$v)
    # The last release before 0.96.0 named the setting thumb_size.
    saved=$(grep -c -E '^thumb(nail)?_size=large$' $XDG_CONFIG_HOME/glimt/config)
    if [ $v = new ]; then
        if [ "$small" -gt 0 ] && [ "$large" -gt $((small * 2)) ]; then
            pass "the thumbnails larger: $small, then $large red pixels"
        else fail "the thumbnails larger: $small, then $large red pixels"; fi
        expect "Large saved" "$saved" 1
    else note "old: $small, then $large red pixels; saved $saved"; fi
done

section "View → Show File Names Under Thumbnails off: no names under the grid's thumbnails"
for v in new old; do
    as_version $v
    d=/tmp/grid-bare-$v
    mkdir -p $d
    for c in a b c d e f; do convert -size 300x200 xc:red $d/$c.jpg; done
    config
    start $d
    key g
    # The pointer off the grid, where no cell is lit and no name pops up over the thumbnails.
    xdotool mousemove 1270 790
    settled grid-bare-on-$v
    menu View "Show File Names Under Thumbnails"; sleep 1
    xdotool mousemove 1270 790
    settled grid-bare-off-$v
    saved=$(grep -c '^grid_names=false$' $XDG_CONFIG_HOME/glimt/config)
    quit
    # The names are light grey on the dark theme: grey pixels brighter than any background.
    # The thumbnails are red and the chosen cell blue, so neither counts.
    text_in() { matching $1 1000x640+260+110 '(r>0.4&&abs(r-g)<0.1&&abs(r-b)<0.1)'; }
    on=$(text_in grid-bare-on-$v); off=$(text_in grid-bare-off-$v)
    if [ $v = new ]; then
        if [ "$on" -gt 100 ]; then pass "names under the thumbnails at first ($on pixels)"
        else fail "names under the thumbnails at first: $on pixels"; fi
        expect "no names once turned off" "$off" 0
        expect "turned off and saved" "$saved" 1
    else note "old: $on, then $off pixels of text; saved $saved"; fi
done

section "Ctrl+ and Shift+double-click in the grid in the image area (G): open the file clicked"
for v in new old; do
    as_version $v
    d=/tmp/grid-ctrl-open-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    config
    start $d
    key g; sleep 1
    # The grid is drawn after the side panel, so where names its cells.
    at=$(where c.jpg)
    if [ -n "$at" ]; then
        xdotool mousemove ${at% *} ${at#* } keydown ctrl click --repeat 2 --delay 100 1 \
            keyup ctrl 2>/dev/null
        sleep 1
    fi
    current=$(remote current 2>/dev/null | tr -d '\0')
    key Escape; sleep 1                    # back to the grid; Shift+double-click on b
    at=$(where b.jpg)
    if [ -n "$at" ]; then
        xdotool mousemove ${at% *} ${at#* } keydown shift click --repeat 2 --delay 100 1 \
            keyup shift 2>/dev/null
        sleep 1
    fi
    shifted=$(remote current 2>/dev/null | tr -d '\0')
    quit
    if [ $v = new ]; then
        expect "Ctrl: the file double-clicked is shown" "$current" "$d/c.jpg"
        expect "Shift: the file double-clicked is shown" "$shifted" "$d/b.jpg"
    else note "old: $current shown after Ctrl, $shifted after Shift"; fi
done

section "Ctrl+ and Shift+double-click in the side panel's file list: open the file clicked"
for v in new old; do
    as_version $v
    d=/tmp/side-ctrl-open-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    config auto_refresh=false
    start $d/a.jpg
    at=$(where c.jpg)
    if [ -n "$at" ]; then
        xdotool mousemove ${at% *} ${at#* } keydown ctrl click --repeat 2 --delay 100 1 \
            keyup ctrl 2>/dev/null
        sleep 1
    fi
    current=$(remote current 2>/dev/null | tr -d '\0')
    at=$(where b.jpg)
    if [ -n "$at" ]; then
        xdotool mousemove ${at% *} ${at#* } keydown shift click --repeat 2 --delay 100 1 \
            keyup shift 2>/dev/null
        sleep 1
    fi
    shifted=$(remote current 2>/dev/null | tr -d '\0')
    quit
    if [ $v = new ]; then
        expect "Ctrl: the file double-clicked is shown" "$current" "$d/c.jpg"
        expect "Shift: the file double-clicked is shown" "$shifted" "$d/b.jpg"
    else note "old: $current shown after Ctrl, $shifted after Shift"; fi
done

section "--remote select while Delete asks: the answer deletes the file it asked about only"
for v in new old; do
    as_version $v
    d=/tmp/select-dialog-$v
    mkdir -p $d
    for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
    config confirm_delete=true
    start $d
    until_at_rest
    key shift+Delete                    # "Permanently delete a.png?"
    until_drawn "Delete (Enter)"
    remote select $d/a.png $d/b.png $d/c.png >/dev/null 2>&1 &
    sleep 1                             # a time for the select to come while the dialog asks
    key Return; sleep 2
    quit
    got="$(ls $d | tr '\n' ' ')"
    if [ $v = new ]; then expect "only a deleted" "$got" "b.png c.png "
    else note "old, left: $got"; fi
done

section "--remote open with a line break in the name: refused, not read as a second command"
for v in new old; do
    as_version $v
    d=/tmp/remote-newline-$v
    mkdir -p $d
    convert -size 64x64 xc:red $d/a.png
    config
    start $d
    sleep 2
    remote open "$d/x
quit" >/dev/null 2>&1; refused=$?
    sleep 1
    running=$(kill -0 $GPID 2>/dev/null && echo running || echo quit)
    quit
    if [ $v = new ]; then expect "refused, Glimt still running" "$refused $running" "2 running"
    else note "old: $refused $running"; fi
done

section "--remote slideshow on twice keeps it running, off twice keeps it stopped: a state, not a toggle"
d=/tmp/remote-on-off
mkdir -p $d
# Five images: the first slide comes at once, then one a second, so 2.5 s in it is on c or d.
for f in a b c d e; do convert -size 64x64 xc:red $d/$f.png; done
config slideshow_delay=1
start $d/a.png; until_at_rest
remote slideshow on >/dev/null 2>&1; remote slideshow on >/dev/null 2>&1; sleep 2.5
moved=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
remote slideshow off >/dev/null 2>&1; remote slideshow off >/dev/null 2>&1; sleep 0.5
was=$(remote current 2>/dev/null | tr -d '\0'); sleep 2.5
still=$(remote current 2>/dev/null | tr -d '\0')
remote random on >/dev/null 2>&1; remote random on >/dev/null 2>&1; sleep 1
quit
# Empty answers are refused: a window that did not answer would pass both.
expect "on twice: running, past a.png" "$([ -n "$moved" ] && [ "$moved" != a.png ] && echo moved)" moved
expect "off twice: stopped, the image stays" "$([ -n "$was" ] && [ "$was" = "$still" ] && echo stays)" stays
expect "random on twice: on" "$(grep -c '^slideshow_random=true$' $XDG_CONFIG_HOME/glimt/config)" 1

section "--remote open of a folder whose name ends in a space: opened as named"
for v in new old; do
    as_version $v
    d=/tmp/remote-space-$v
    mkdir -p "$d/sub "
    convert -size 64x64 xc:red "$d/sub /a.png"
    convert -size 64x64 xc:blue $d/b.png
    config
    start $d
    sleep 2
    remote open "$d/sub " >/dev/null 2>&1; until_current "$d/sub /a.png"
    got=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    quit
    if [ $v = new ]; then expect "the folder's image shown" "$got" "sub /a.png"
    else note "old: $got"; fi
done

section "a selection the search hides part of: the status bar and the delete's question count the hidden files"
for v in new old; do
    as_version $v
    d=/tmp/part-hidden-$v
    mkdir -p $d
    for f in apple banana cherry; do convert -size 64x64 xc:red $d/$f.png; done
    config
    start $d
    remote select $d/apple.png $d/banana.png $d/cherry.png >/dev/null 2>&1
    key slash; xdotool type cherry; sleep 2; key Escape
    status=$(where ", 2 selected but hidden by the search")
    key Delete; until_drawn "Delete (Enter)"
    asked=$(where "Not included, as the search hides them: 2 files")
    key Return; sleep 2
    quit
    got="$(ls $d | tr '\n' ' ')${status:+status} ${asked:+asked}"
    if [ $v = new ]; then expect "cherry deleted alone, the counts in the status bar and the question" "$got" "apple.png banana.png status asked"
    else note "old: $got"; fi
done

section "--remote run ACTION: an action for scripts runs, one that changes files is refused"
for v in new old; do
    as_version $v
    d=/tmp/remote-run-$v
    mkdir -p $d
    for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
    config confirm_trash=false
    start $d/a.png
    remote run Next >/dev/null 2>&1; sleep 1
    shown=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    remote run Delete >/dev/null 2>&1; refused=$?
    sleep 1
    quit
    got="$shown $refused $(ls $d | tr '\n' ' ')"
    if [ $v = new ]; then expect "b shown, Delete refused with 2, every file kept" "$got" "b.png 2 a.png b.png c.png "
    else note "old: $got"; fi
done

section "glimt --action-list: each action once with its label, and --remote run takes the first"
for v in new old; do
    as_version $v
    d=/tmp/action-list-$v
    mkdir -p $d
    convert -size 64x64 xc:red $d/a.png
    $BIN --action-list >$d/list 2>/dev/null; status=$?
    # Its reader is gone before it starts.
    python3 -c 'import os, subprocess, sys
r, w = os.pipe()
os.close(r)
print(subprocess.run([sys.argv[1], "--action-list"], stdout=w, stderr=subprocess.DEVNULL).returncode)' \
        $BIN >$d/unread
    $BIN --action-list >/dev/full 2>/dev/null; on_full=$?
    lines=$(grep -c . $d/list)
    names=$(cut -f1 $d/list | sort -u | grep -c .)
    labelled=$(grep -cP '^[A-Za-z0-9]+\t.+$' $d/list)
    first=$(head -1 $d/list | cut -f1)
    start $d/a.png
    remote run "$first" >/dev/null 2>&1; ran=$?
    quit
    got="$status $([ "$lines" -gt 50 ] && [ "$lines" = "$names" ] && [ "$lines" = "$labelled" ] && echo whole) $ran $(cat $d/unread) $on_full"
    if [ $v = new ]; then expect "exit 0, every line a name once with a label, the first one run, exit 0 unread, 1 on a full disk" "$got" "0 whole 0 0 1"
    else note "old: $got"; fi
done

section "--remote run while a text field has the focus: not done, exit 3 and the reason"
for v in new old; do
    as_version $v
    d=/tmp/remote-not-done-$v
    mkdir -p $d
    for f in a b; do convert -size 64x64 xc:red $d/$f.png; done
    config
    start $d/a.png; until_at_rest     # the list read, so a Next that went through would move
    remote run FocusSearch >/dev/null 2>&1; sleep 1
    remote run Next >/dev/null 2>/tmp/remote-not-done-$v.err; status=$?
    sleep 1
    shown=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    quit
    told=$(grep -c "not done" /tmp/remote-not-done-$v.err)
    got="$status $told $shown"
    if [ $v = new ]; then expect "Next not done: exit 3, the reason told, a.png still shown" "$got" "3 1 a.png"
    else note "old: $got"; fi
done

section "--wait --remote run: done once the setting is written, exit 3 when its folder is read-only"
for v in new old; do
    as_version $v
    d=/tmp/remote-wait-$v
    mkdir -p $d
    convert -size 64x64 xc:red $d/a.png
    config
    start $d/a.png; sleep 1
    timeout 90 $BIN --wait --remote run Toolbar >/dev/null 2>&1; written=$?
    chmod 555 $XDG_CONFIG_HOME/glimt
    timeout 90 $BIN --wait --remote run Toolbar >/dev/null 2>/tmp/remote-wait-$v.err; failed=$?
    # Without --wait the command is done when it is taken, as in 1.x.
    remote run Toolbar >/dev/null 2>&1; plain=$?
    sleep 1
    chmod 755 $XDG_CONFIG_HOME/glimt
    quit
    told=$(grep -c "not done: Could not save" /tmp/remote-wait-$v.err)
    got="$written $failed $told $plain"
    if [ $v = new ]; then expect "--wait: 0 written, 3 and the failure told when read-only, 0 without" "$got" "0 3 1 0"
    else note "old: $got"; fi
done

section "--remote previous and run Previous: each one image back"
d=/tmp/remote-previous
mkdir -p $d
for f in a b c d; do convert -size 64x64 xc:red $d/$f.png; done
config
start $d/d.png; until_at_rest
remote previous >/dev/null 2>&1; sleep 1
after_previous=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
remote run Previous >/dev/null 2>&1; sleep 1
after_run=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
quit
expect "previous and run Previous each one image back" "$after_previous $after_run" "c.png b.png"

section "--remote select while Preferences is open: answered at once"
for v in new old; do
    as_version $v
    d=/tmp/select-prefs-$v
    mkdir -p $d
    for f in a b; do convert -size 64x64 xc:red $d/$f.png; done
    config
    start $d
    until_at_rest                          # the folder read, which a select waits for
    key ctrl+o                             # Preferences
    until_drawn "Keyboard shortcuts"
    start_at=$(date +%s)
    remote select $d/b.png >/dev/null 2>&1
    took=$(( $(date +%s) - start_at ))
    got=$(remote selection 2>/dev/null | tr '\0' ' ' | sed "s|$d/||g")
    quit
    if [ $v = new ]; then expect "b selected at once" "$got $([ $took -lt 5 ] && echo soon)" "b.png  soon"
    else note "old: '$got', ${took}s"; fi
done

section "--remote select through a linked folder: the files are found"
for v in new old; do
    as_version $v
    d=/tmp/select-link-$v
    mkdir -p $d/real
    for f in a b; do convert -size 64x64 xc:red $d/real/$f.png; done
    ln -sfn $d/real $d/link
    ln -sf a.png $d/real/c.png            # a linked image, listed under its own name
    config
    start $d/link
    sleep 2
    missing=$(remote select $d/link/b.png $d/link/c.png 2>/dev/null | tr '\0' ' ')
    got=$(remote selection 2>/dev/null | tr '\0' ' ' | sed "s|$d/real/||g")
    quit
    if [ $v = new ]; then expect "b and the link c selected, none missing" "$got|$missing" "b.png c.png |"
    else note "old: $got|$missing"; fi
done

section "--remote select: right after open, files of the list selected, the others printed"
for v in new old; do
    as_version $v
    d=/tmp/remote-select-$v
    mkdir -p $d/first
    for c in a b "c d"; do convert -size 300x200 xc:red "$d/$c.jpg"; done
    convert -size 300x200 xc:red $d/first/x.jpg
    config auto_refresh=false
    start $d/first
    sleep 1
    # Sent at once after open, while the folder is still being read.
    remote open $d
    missing=$(remote select $d/b.jpg "$d/c d.jpg" /nowhere/e.jpg | tr '\0' '|')
    sleep 1
    selection=$(remote selection | tr '\0' '|')
    current=$(remote current | tr '\0' '|')
    quit
    if [ $v = new ]; then
        expect "select: the file not in the list printed" "$missing" "/nowhere/e.jpg|"
        expect "select: the others selected" "$selection" "$d/b.jpg|$d/c d.jpg|"
        expect "select: the first shown" "$current" "$d/b.jpg|"
    else note "old: '$missing' '$selection'"; fi
done

section "copying 240 files of 25 MB, closed halfway: counted in the status bar, every copy whole"
for v in new old; do
    as_version $v
    d=/tmp/progress-$v
    mkdir -p $d/to
    # 240 names of one file: as much to copy as a fast machine needs to be still at it.
    head -c 25000000 /dev/urandom >$d/000.jpg
    for i in $(seq -w 1 239); do ln $d/000.jpg $d/$i.jpg; done
    config
    start $d
    until_listed $d/239.jpg
    key ctrl+a
    answer $d/to
    key ctrl+c
    # The copy starts once the stand-in file dialog has answered; closed as it begins.
    until_ok '[ -n "$(ls -A $d/to)" ]' || never_came "the copy began no file in 10 s"
    xdotool windowfocus $WIN key ctrl+q 2>/dev/null; sleep 0.3
    shot progress-$v
    waited=$(kill -0 $GPID 2>/dev/null && echo waits || echo closed)
    for i in $(seq 240); do kill -0 $GPID 2>/dev/null || break; sleep 0.5; done
    quit
    whole=$(find $d/to -name '*.jpg' -size 24415k | wc -l)
    parts=$(ls -A $d/to | grep -c glimt-tmp)
    rm -rf $d    # 6 GB
    if [ $v = new ]; then
        expect "the window waits for the copies" "$waited" waits
        expect "all 240 copies whole, no hidden ones left" "$whole $parts" "240 0"
    else note "old: $waited, $whole whole, $parts hidden"; fi
done

section "copying, closed twice: stopped after the file at hand, no hidden half copy left"
for v in new old; do
    as_version $v
    d=/tmp/close-twice-$v
    mkdir -p $d/to
    # 240 names of one file: as much to copy as a fast machine needs to be still at it.
    head -c 25000000 /dev/urandom >$d/000.jpg
    for i in $(seq -w 1 239); do ln $d/000.jpg $d/$i.jpg; done
    config
    start $d
    until_listed $d/239.jpg
    key ctrl+a
    answer $d/to
    key ctrl+c
    until_ok '[ -n "$(ls -A $d/to)" ]' || never_came "the copy began no file in 10 s"
    key ctrl+q; key ctrl+q
    for i in $(seq 120); do kill -0 $GPID 2>/dev/null || break; sleep 0.5; done
    quit
    parts=$(ls -A $d/to | grep -c glimt-tmp)
    copied=$(ls $d/to | grep -c jpg)
    whole=$(find $d/to -name '*.jpg' -size 24415k | wc -l)
    rm -rf $d    # 6 GB
    if [ $v = new ]; then
        expect "no hidden half copy, every copy whole" "$parts $([ $copied = $whole ] && echo whole)" "0 whole"
        expect "copied some, stopped before all 240" "$([ $copied -ge 1 ] && [ $copied -lt 240 ] && echo yes)" yes
    else note "old: $parts hidden, $copied copied, $whole whole"; fi
done

section "thumbnails with Auto Rotate off"
# Its own pictures: run.sh may run this section in a part without the ones before it.
d=/tmp/thumbs
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
convert -size 300x200 xc:lime $d/b.jpg
# The new build, as the last release before 0.96.0 named the setting exif_rotate.
as_version new
rm -rf $XDG_CACHE_HOME/thumbnails
config auto_rotate=false
start $d
sleep 3          # a time that must pass, in which thumbnails are made and none may be saved
quit
expect "none saved to the shared cache" "$(find $XDG_CACHE_HOME/thumbnails -type f 2>/dev/null | wc -l)" "0"
# With it on they are saved: the check above cannot pass by no thumbnails being made.
config auto_rotate=true
start $d
until_ok '[ -n "$(find $XDG_CACHE_HOME/thumbnails -type f 2>/dev/null)" ]'
quit
n=$(find $XDG_CACHE_HOME/thumbnails -type f 2>/dev/null | wc -l)
[ $n -gt 0 ] && pass "with Auto Rotate on, $n saved" || fail "with Auto Rotate on, none saved"

section "stars follow a renamed file, and go with a deleted one"
for v in new old; do
    as_version $v
    d=/tmp/stars-follow-$v
    mkdir -p $d $XDG_STATE_HOME/glimt
    for f in a b; do convert -size 64x64 xc:red $d/$f.png; done
    printf '0\t4\t%s/a.png\n0\t2\t%s/b.png\n' $d $d >$MARKS
    config confirm_delete=false
    start $d
    until_at_rest
    key ctrl+r; until_drawn "OK (Enter)"
    key ctrl+a
    xdotool type x
    key Return; sleep 1
    key Home; key shift+Delete; until_gone $d/b.png; sleep 1    # b, first after the rename
    quit
    got="$(sort $MARKS | tr '\t\n' '  ')"
    if [ $v = new ]; then expect "the four stars on x, none left for b" "$got" "0 4 $d/x "
    else note "old: $got"; fi
done

section "stars that cannot be saved (a folder that cannot be written): told, not lost silently"
for v in new old; do
    as_version $v
    d=/tmp/marks-error-$v
    mkdir -p $d $XDG_STATE_HOME/glimt
    convert -size 64x64 xc:red $d/a.png
    chmod 555 "$(dirname $MARKS)"
    config
    start $d
    until_at_rest
    key alt+3; sleep 2                  # three stars
    told=$(grep -c "Could not save .*marks" /tmp/glimt.err)
    quit
    chmod 755 "$(dirname $MARKS)"
    if [ $v = new ]; then expect "the failed save told" "$told" 1
    else note "old: $told"; fi
done

section "a mark set by another window meanwhile: a mark's key here goes from it"
for v in new old; do
    as_version $v
    d=/tmp/marks-windows-$v
    mkdir -p $d $XDG_STATE_HOME/glimt
    convert -size 64x64 xc:red $d/a.png
    rm -f $MARKS
    config
    start $d
    until_at_rest
    # As if marked in another window: mark 1 on a.png, which this one has not seen.
    printf '1\t0\t%s/a.png\n' $d >$MARKS
    key 1; sleep 2                       # mark 1 toggled: off, as it was on
    got=$(grep -c "a.png" $MARKS)
    quit
    if [ $v = new ]; then expect "the mark taken off" "$got" 0
    else note "old: $got"; fi
done

section "a mark the last release set is kept by the new build, which moves the marks file"
# The last release sets a mark, in $XDG_STATE_HOME before 0.96.0. The new build, started on the
# same home, moves the file to $XDG_DATA_HOME before its window opens, and shows the mark.
d=/tmp/marks-upgrade
mkdir -p $d
convert -size 64x64 xc:red $d/a.png
as_version old
old_marks=$MARKS
config
start $d
until_at_rest
key 1; sleep 2                       # mark 1 on a.png
quit
set_by_old=$(grep -c "a.png" $old_marks 2>/dev/null)
# The new build, on the last release's home.
export V=new BIN=/opt/glimt-new
start $d
until_at_rest
shown=$(remote info $d/a.png 2>/dev/null | awk -F '\t' '$1 == "marks" {print $2}')
quit
expect "the last release set the mark" "$set_by_old" 1
expect "the mark in the new place" "$(grep -c "a.png" $XDG_DATA_HOME/glimt/marks 2>/dev/null)" 1
expect "the mark shown by the new build" "$shown" 1
if [ "$old_marks" != $XDG_DATA_HOME/glimt/marks ]; then
    expect "a link to the new place left at the old one" "$(readlink $old_marks)" $XDG_DATA_HOME/glimt/marks
    # The last release, as a window of it still open after the move, sets mark 2 through the
    # link, so its marks land in the one file that the new build reads.
    export V=old BIN=/opt/glimt-old
    start $d
    until_at_rest
    key 2; sleep 2                   # mark 2 on a.png, beside mark 1
    quit
    expect "the last release's mark after the move in the new place, the link kept" \
        "$(awk -F '\t' '$3 ~ /a.png$/ {print $1}' $XDG_DATA_HOME/glimt/marks) $(readlink $old_marks)" \
        "3 $XDG_DATA_HOME/glimt/marks"
fi

section "stars to XMP for two files, the first one's sidecar not writable: the second still gets them"
for v in new old; do
    as_version $v
    d=/tmp/stars-xmp-$v
    mkdir -p $d/a.png.xmp                # where a's sidecar would go: a folder, so it fails
    for f in a b; do convert -size 64x64 xc:red $d/$f.png; done
    config xmp_stars=true
    start $d
    until_at_rest
    key ctrl+a; key alt+3
    until_ok "grep -q 'Rating=\"3\"\|Rating>3<' $d/b.png.xmp" 3
    got=$(grep -c 'Rating="3"\|Rating>3<' $d/b.png.xmp 2>/dev/null)
    quit
    if [ $v = new ]; then expect "b's sidecar has three stars" "$got" 1
    else note "old: ${got:-none}"; fi
done

section "Rename answered after the folder was read again: the same file renamed"
for v in new old; do
    as_version $v
    d=/tmp/rename-refresh-$v
    mkdir -p $d
    for f in a b; do convert -size 64x64 xc:red $d/$f.png; done
    config auto_refresh=true
    start $d
    key ctrl+r
    convert -size 64x64 xc:blue $d/z.png      # another program writes to the folder
    sleep 3                                   # read again meanwhile
    key ctrl+a
    xdotool type x
    key Return
    quit
    got="$(ls $d | tr '\n' ' ')"
    if [ $v = new ]; then expect "a.png renamed to x" "$got" "b.png x z.png "
    else note "old: $got"; fi
done

section "Rename with one file selected by a right-click: that file renamed, not the one shown"
for v in new old; do
    as_version $v
    d=/tmp/rename-selected-$v
    mkdir -p $d
    for f in a b; do convert -size 64x64 xc:red $d/$f.png; done
    config
    start $d/a.png
    until_at_rest
    rclick b.png                                 # b.png's row: selected, its menu opens
    until_drawn "Delete Permanently…"
    key Escape
    key ctrl+r; until_drawn "OK (Enter)"
    key ctrl+a
    xdotool type x
    key Return
    quit
    got="$(ls $d | tr '\n' ' ')"
    if [ $v = new ]; then expect "b.png renamed to x" "$got" "a.png x "
    else note "old: $got"; fi
done

section "Rename answered after --remote next: the file asked about renamed, not the next image"
for v in new old; do
    as_version $v
    d=/tmp/rename-next-$v
    mkdir -p $d
    for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
    config
    start $d
    key ctrl+r; until_drawn "OK (Enter)"
    timeout 30 $BIN --remote-all next >/dev/null 2>&1
    key ctrl+a
    xdotool type x
    key Return
    quit
    got="$(ls $d | tr '\n' ' ')"
    if [ $v = new ]; then expect "a.png renamed, the others kept" "$got" "b.png c.png x "
    else note "old: $got"; fi
done
as_version new
# The same Rename without the step renames: the check above cannot pass by no dialog opening.
d=/tmp/rename-plain
mkdir -p $d
for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
config
start $d
key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
xdotool type x
key Return
quit
expect "a.png renamed to x" "$(ls $d | tr '\n' ' ')" "b.png c.png x "

section "Rename Many of 20,000 in a collection, an image taken out while it runs: the others stay"
for v in new old; do
    as_version $v
    d=/tmp/rename-collection-$v
    mkdir -p $d
    convert -size 64x64 xc:red $d/00000.jpg
    for i in $(seq -w 1 19999); do ln $d/00000.jpg $d/$i.jpg; done
    printf '#GQview collection\n' >$d/show.gqv
    for f in $(ls $d/*.jpg); do printf '"%s"\n' $f >>$d/show.gqv; done
    config
    start $d/show.gqv
    until_at_rest                       # the collection's entries checked, or it is refused
    key ctrl+a; key ctrl+r
    until_drawn "OK (Enter)" 60 || never_came "the question of Rename Many in 60 s"
    # Rename Many as *_###, in the background, and at once, with nothing selected, the last
    # image out of the collection.
    key Return ctrl+shift+a End Delete
    # Renamed, and the collection written: the window is at rest.
    until_at_rest || never_came "Rename Many still at work after 90 s"
    quit
    kept=$(grep -c '_[0-9]*\.jpg' $d/show.gqv)
    if [ $v = new ]; then expect "the renamed images in the collection" "$([ $kept -ge 19998 ] && echo yes)" yes; fi
    note "$v: $kept renamed in the collection"
done

section "Rename Many, closed at once: the window waits, every file renamed, no plan left"
for v in new old; do
    as_version $v
    d=/tmp/rename-close-$v
    rm -rf $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs; mkdir -p $d
    convert -size 64x64 xc:red $d/00000.jpg
    for i in $(seq -w 1 9999); do ln $d/00000.jpg $d/$i.jpg; done
    config
    start $d
    # Rename Many is refused while the folder is read, and while the start looks at the job logs.
    until_listed $d/9999.jpg; until_at_rest
    key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"
    key Return                         # Rename Many as *_###, in the background
    # Closed as soon as the first file has its new name: the window must wait for the rest, and
    # end by itself once they are renamed. quit kills a window still open after ten seconds,
    # which a slow machine would show as a window that did not wait.
    if until_ok "ls $d | grep -q '_[0-9]*\.jpg'" 60; then
        timeout 30 $BIN --remote-all quit >/dev/null 2>&1
        until_ok "! kill -0 $GPID" 120 || never_came "the window still open 120 s after the close"
    else
        never_came "Rename Many renamed no file in 60 s"
    fi
    quit
    got="$(ls $d | grep -c '_[0-9]*\.jpg') $(ls $d | grep -vc '_[0-9]*\.jpg') $(find $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs -type f 2>/dev/null | wc -l | tr -d ' ')"
    if [ $v = new ]; then expect "10,000 renamed, none left, no plan" "$got" "10000 0 0"
    else note "old: renamed, not renamed, plans: $got"; fi
done

section "Rename Many failing halfway: names that swap, and one too long"
d=/tmp/rename-many
long=$(printf 'b%.0s' $(seq 251))
mkdir -p $d && cd $d
for f in 1 a a2 $long; do convert -size 100x100 xc:blue $f.jpg; done
cd /tmp
config
start $d
key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
xdotool type --delay 30 '*#'; sleep 0.4
key Return; sleep 2
quit
# 1 -> 11, a -> a2 (a name in use: temporary names first), a2 -> a23, the long one too long.
expect "every name kept" "$(ls -A $d | sed "s/$long/LONG/" | tr '\n' ' ')" "1.jpg a.jpg a2.jpg LONG.jpg "
# Without the long one it renames: the check above cannot pass by nothing happening.
rm $d/$long.jpg
start $d
key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
xdotool type --delay 30 '*#'; sleep 0.4
key Return
until_ok "[ \"\$(ls -A $d | tr '\n' ' ')\" = '11.jpg a2.jpg a23.jpg ' ]" 2
quit
expect "renamed with the names swapped" "$(ls -A $d | tr '\n' ' ')" "11.jpg a2.jpg a23.jpg "

section "Rename Many on a FAT card: a change of case and a swap, through the hidden names; a Copy To the card, also through a link"
# A real vfat, where IMG_1.JPG and img_1.JPG are one name. A hard link on ext4 or a faked
# listing (#47) cannot show what the kernel's FAT does, so without the mount this fails.
card=/mnt/card
if ! grep -q " $card vfat " /proc/mounts; then
    fail "no FAT file system at $card: run.sh's containers need --privileged for a loop device"
else
    rm -rf $card/* $card/.glimt-rename-*
    colours=(red green blue)
    for n in 1 2 3; do
        convert -size 64x64 xc:${colours[n - 1]} $card/IMG_$n.JPG
        echo "sidecar $n" >$card/IMG_$n.JPG.xmp
    done
    # What each file holds, to follow it to its new name.
    contents_and_sidecar() { echo "$(md5sum <$1 | cut -c1-32) $(cat $1.xmp)"; }
    want=$(for n in 3 2 1; do contents_and_sidecar $card/IMG_$n.JPG; done)
    # Sorted by name, descending: IMG_3 becomes img_1, IMG_2 img_2 (its case only) and IMG_1
    # img_3, which takes the name IMG_3 had on FAT.
    config sort_ascending=false
    start $card
    key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 'img_#'; sleep 0.4
    key Return
    until_ok "[ \"\$(ls -A $card | tr '\n' ' ')\" = 'img_1.JPG img_1.JPG.xmp img_2.JPG img_2.JPG.xmp img_3.JPG img_3.JPG.xmp ' ]" 2
    quit
    expect "the new names, and no hidden one left" "$(ls -A $card | tr '\n' ' ')" \
        "img_1.JPG img_1.JPG.xmp img_2.JPG img_2.JPG.xmp img_3.JPG img_3.JPG.xmp "
    expect "each image and its sidecar kept, under its new name" \
        "$(for n in 1 2 3; do contents_and_sidecar $card/img_$n.JPG 2>/dev/null; done)" "$want"
    # A Copy To the card of a file whose name FAT refuses copies nothing, and says why before
    # it starts. 0.62.0 copied the others and then failed on that one with the system's error.
    d=/tmp/fat-copy
    rm -rf $d; mkdir -p $d
    for f in a 12:30; do convert -size 64x64 xc:red "$d/$f.jpg"; done
    config
    start $d
    key ctrl+a; answer $card; key ctrl+c; sleep 2; shot fat-copy
    quit
    expect "a Copy To the card with a name FAT refuses copies nothing" "$(ls $card | grep -c '^a.jpg')" 0
    # The same through a link to the card, as ~/card → /media/u/CARD. 0.63.0 looked the mount
    # up by the link's own path, so it copied a.jpg and then failed on 12:30.jpg.
    ln -sfn $card /tmp/card-link
    start $d
    key ctrl+a; answer /tmp/card-link; key ctrl+c; sleep 2; shot fat-copy-link
    quit
    expect "a Copy To the card through a link with a name FAT refuses copies nothing" \
        "$(ls $card | grep -c '^a.jpg')" 0
    # The control: a Copy To of a.jpg alone, the image shown, lands on the card, so a Copy To
    # that copies nothing at all cannot pass the two checks above.
    start $d/a.jpg
    answer /tmp/card-link; key ctrl+c; until_file $card/a.jpg 2
    quit
    expect "a Copy To the card of a name FAT allows lands there" "$(ls $card | grep -c '^a.jpg$')" 1
fi

section "a disk whose files show as another user's: a Copy To it, and its sidecars saved twice"
# Only a real mount refuses the mode and the time of the user's own new file (EPERM).
card=/mnt/card
others=/mnt/open-card
if ! grep -q " $others vfat " /proc/mounts; then
    fail "no FAT file system at $others: run.sh's containers need --privileged for a loop device"
else
    d=/tmp/to-open-card
    rm -rf $d $others/*; mkdir -p $d
    convert -size 64x64 xc:red $d/a.jpg
    config xmp_stars=true
    start $d/a.jpg
    answer $others; key ctrl+c; until_file $others/a.jpg 2
    quit
    expect "a Copy To a disk of another user's files lands there" \
        "$(md5sum 2>&1 <$others/a.jpg)" "$(md5sum <$d/a.jpg)"
    note "old: 0.139.0 says Operation not permitted, and copies nothing"
    cp $d/a.jpg $others/b.jpg
    start $others/b.jpg
    for stars in 2 4; do
        key alt+$stars
        until_ok "grep -q 'Rating[^0-9]*$stars' $others/b.jpg.xmp" 3
    done
    quit
    expect "a sidecar there saved a second time" "$(grep -o 'Rating[^0-9]*[0-9]' $others/b.jpg.xmp | grep -o '[0-9]$')" 4
fi

section "the usual operations on an rclone mount and on an sftp:// folder Glimt mounts with gio"
# Network and cloud folders through FUSE (#30). rclone with its local backend has neither
# RENAME_NOREPLACE nor hard links, so a rename there is the fallback that looks first. gvfsd-fuse,
# where Glimt's own smb:// and sftp:// folders are, has RENAME_NOREPLACE but no hard links. Both
# need /dev/fuse, which run.sh gives this part with --privileged.
fuse=yes
# on_mount NAME DIR [START LOCAL]: Rename, stars, a keyword, Move and its Undo, the trash, and
# Rename Many in DIR, which START (default DIR) opens. The pictures are made in LOCAL
# (default DIR), the folder on the server, as DIR is there only once Glimt has mounted it.
on_mount() {
    local name=$1 d=$2 at=${4:-$2}
    mkdir -p $at/sub
    for f in a b c; do convert -size 64x64 xc:red $at/$f.jpg; done
    printf 'Animals\n' >$XDG_CONFIG_HOME/glimt/keywords
    config confirm_trash=false confirm_delete=false xmp_stars=true info_panel=true
    start ${3:-$d}
    until_current $d/a.jpg 30
    key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a; xdotool type --delay 30 r.jpg; key Return
    until_file $d/r.jpg 20; shot fs-$name-rename
    expect "$name: Rename" "$(ls $d | tr '\n' ' ')" "b.jpg c.jpg r.jpg sub "
    key alt+3; until_file $d/r.jpg.xmp 20
    expect "$name: stars in the sidecar" "$(grep -c 'Rating="3"\|Rating>3<' $d/r.jpg.xmp 2>/dev/null)" 1
    for x in $(seq 1100 4 1240); do xdotool mousemove $x 500; done; sleep 1
    menu Animals
    until_ok "[ \$(grep -c '<rdf:li>Animals</rdf:li>' $d/r.jpg.xmp) = 2 ]" 3
    expect "$name: a keyword in the sidecar" "$(grep -c '<rdf:li>Animals</rdf:li>' $d/r.jpg.xmp 2>/dev/null)" 2
    xdotool mousemove 800 400
    answer $d/sub; key ctrl+m; until_file $d/sub/r.jpg 20; sleep 1; shot fs-$name-move
    expect "$name: Move with its sidecar" "$(ls $d/sub | tr '\n' ' ')" "r.jpg r.jpg.xmp "
    key ctrl+z; until_file $d/r.jpg 20; sleep 1
    expect "$name: the move undone" "$(ls $d | tr '\n' ' ')" "b.jpg c.jpg r.jpg r.jpg.xmp sub "
    # Neither has a trash gio can use: rclone answers it with an input/output error, gvfsd-fuse
    # with "Operation not supported". Glimt asks whether to delete the file for good instead.
    key Home; key ctrl+d; until_drawn "Delete (Enter)" 20; shot fs-$name-trash
    menu "Delete (Enter)"; until_gone $d/b.jpg 20; sleep 1
    expect "$name: the trash refused, deleted for good when asked" "$(ls $d | tr '\n' ' ')" \
        "c.jpg r.jpg r.jpg.xmp sub "
    key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 'n_#'; sleep 0.4
    key Return; until_file $d/n_2.jpg 20; sleep 2; shot fs-$name-rename-many
    quit
    expect "$name: Rename Many with the sidecar" "$(ls $d | tr '\n' ' ')" \
        "n_1.jpg n_2.jpg n_2.jpg.xmp sub "
    note "$name: $(grep -c . $MARKS 2>/dev/null) stars kept in marks"
}
mkdir -p /tmp/rclone-back /tmp/rclone
rclone mount --daemon /tmp/rclone-back /tmp/rclone 2>/dev/null
if ! grep -q " /tmp/rclone fuse.rclone " /proc/mounts; then
    fail "no rclone mount: run.sh's containers need --privileged for /dev/fuse"
else
    on_mount rclone /tmp/rclone/photos
    # A Move from another disk into the mount is a copy and an unlink. rclone, with its default
    # --vfs-cache-mode off, uploads a file at its close, so the copy is closed before it takes its
    # name, and the source is unlinked only once that name holds the whole copy.
    l=/tmp/rclone-local; mkdir -p $l; convert -size 64x64 xc:blue $l/m.jpg
    cp $l/m.jpg /tmp/rclone-m.jpg
    start $l; until_current $l/m.jpg 30
    answer /tmp/rclone/photos; key ctrl+m; until_gone $l/m.jpg 20
    quit
    expect "rclone: a Move from another disk, whole on the server and gone here" \
        "$(cmp -s /tmp/rclone-m.jpg /tmp/rclone-back/photos/m.jpg && echo whole) $(ls $l)" "whole "
    fusermount3 -uz /tmp/rclone
fi
# gio needs a session bus. gvfsd-fuse, which the bus starts, mounts under this XDG_RUNTIME_DIR.
bus=$(dbus-daemon --session --fork --print-address=1 --print-pid=1 --nopidfile)
export DBUS_SESSION_BUS_ADDRESS=$(echo "$bus" | head -1)
if ! timeout 20 ssh -o BatchMode=yes localhost true; then
    fail "no sshd on localhost for the sftp:// folder"
else
    on_mount sftp "$XDG_RUNTIME_DIR/gvfs/sftp:host=localhost$HOME/sftp/photos" \
        "sftp://localhost$HOME/sftp/photos" $HOME/sftp/photos
fi
grep fuse /proc/mounts | sed 's/^/     /'
gio mount -u "sftp://localhost/" 2>/dev/null
# -z: a busy mount (a hung gvfsd-sftp) is let go of all the same, so no later rm walks into it.
fusermount3 -uz $XDG_RUNTIME_DIR/gvfs 2>/dev/null
kill $(echo "$bus" | tail -1) 2>/dev/null
unset DBUS_SESSION_BUS_ADDRESS

section "rclone with files of another user: a case-only Rename, a Move with its sidecar and its Undo, a Rename Many swap, all whole"
# rclone shows the files as another uid's (--uid/--gid), as a mount made for another user or
# by root does. rclone has neither RENAME_NOREPLACE nor hard links, so a rename there is a plain
# one (#326). See odd_mount_steps: guards that 0.118 passes too.
fuse=yes
for v in new old; do
    as_version $v
    b=/tmp/rclone-uid-back-$v m=/tmp/rclone-uid-$v
    mkdir -p $b $m
    rclone mount --daemon --uid $(($(id -u) + 1)) --gid $(($(id -g) + 1)) $b $m 2>/dev/null
    if ! grep -q " $m fuse.rclone " /proc/mounts; then
        fail "no rclone mount: run.sh's containers need --privileged for /dev/fuse"
        continue
    fi
    odd_mount_steps rclone-uid $m $b
    fusermount3 -uz $m
done

section "rclone that ignores case: a case-only Rename, a Move with its sidecar and its Undo, a Rename Many swap, all whole"
# --vfs-case-insensitive, as rclone mounts OneDrive or Dropbox: A.jpg is found as a.jpg, and a
# plain rename of a.jpg to A.jpg answers ok and keeps the name a.jpg. A rename that changes only
# case must not be a copy or a link and an unlink, which would delete the photo (#326). See
# odd_mount_steps: guards that 0.118 passes too.
fuse=yes
for v in new old; do
    as_version $v
    b=/tmp/rclone-fold-back-$v m=/tmp/rclone-fold-$v
    mkdir -p $b $m
    rclone mount --daemon --vfs-case-insensitive $b $m 2>/dev/null
    if ! grep -q " $m fuse.rclone " /proc/mounts; then
        fail "no rclone mount: run.sh's containers need --privileged for /dev/fuse"
        continue
    fi
    odd_mount_steps rclone-fold $m $b
    # Rename Folder of album to Album, a case change of the one entry, through a hidden name: the
    # folder renamed and the photo in it whole. 0.118 refused it as a name taken.
    mkdir -p $m/album; blue_photo 64x64 $m/album/p.jpg
    want=$(md5sum <$m/album/p.jpg | cut -c1-8)
    start $m
    rclick album; until_drawn "Rename Folder…"
    menu "Rename Folder…"; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 Album; sleep 0.4; xdotool key Return
    told=no
    until_ok "[ -d $b/Album ] && [ ! -d $b/album ]" 20 \
        || { until_error_notice rclone-fold-$V-folder 10 && told=yes; }
    shot rclone-fold-$V-folder
    quit
    p=$(ls $b | grep -ix album)
    got="$p told: $told $(md5sum <$b/$p/p.jpg 2>/dev/null | cut -c1-8)"
    if [ $V = new ]; then
        expect "rclone-fold: a folder's case-only rename through a hidden name: renamed, the photo whole" \
            "$got" "Album told: no $want"
    else
        note "old: rclone-fold: a folder's case-only rename: $got"
    fi
    # r3 C1: a photo named Café.jpg in NFD is there, and another photo is renamed to Café.jpg
    # typed in NFC. Measured: rclone's local backend keeps the two forms apart (both names on
    # the server), while a remote that folds them would make the look find the NFD photo and
    # the rename be refused. Either way both photos stay whole, never one written over.
    mkdir -p $m/nfd; blue_photo 64x64 "$m/nfd/$(printf 'Cafe\xcc\x81.jpg')"; blue_photo 32x32 $m/nfd/b.jpg
    nfd_want="$( (md5sum <"$b/nfd/$(printf 'Cafe\xcc\x81.jpg')"; md5sum <$b/nfd/b.jpg) | cut -c1-8 | sort | tr '\n' ' ')"
    start $m/nfd
    until_current $m/nfd/b.jpg 30
    key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
    # Without a UTF-8 locale xdotool stops at the é, and the photo was named Caf, no image (#386).
    LC_ALL=C.UTF-8 xdotool type --delay 30 "$(printf 'Caf\xc3\xa9.jpg')"; key Return
    until_ok "[ ! -e $b/nfd/b.jpg ]" 10 || until_error_notice rclone-fold-$V-nfd 10
    shot rclone-fold-$V-nfd
    # Each photo on the server is in the list once the window has followed the rename (#386).
    nfd_listed=
    for f in $b/nfd/*; do
        until_listed "$m/nfd/${f##*/}" 10 && nfd_listed="$nfd_listed yes" || nfd_listed="$nfd_listed no"
    done
    quit
    got="$(for f in $b/nfd/*; do md5sum <"$f" | cut -c1-8; done | sort | tr '\n' ' ')"
    if [ $V = new ]; then
        expect "rclone-fold: a rename to the NFC spelling of an NFD photo there keeps both photos whole" \
            "$got" "$nfd_want"
        expect "rclone-fold: both photos in the list after that rename" "$nfd_listed" " yes yes"
    else
        note "old: rclone-fold: a rename to the NFC spelling of an NFD photo: $got (want $nfd_want), listed:$nfd_listed"
    fi
    fusermount3 -uz $m
done

section "sshfs over ssh to localhost: a case-only Rename, a Move with its sidecar and its Undo, a Rename Many swap, all whole"
# sshfs has hard links but answers RENAME_NOREPLACE onto a free name with EINVAL (#326). The
# sshd and the tester's key come with fuse=yes. See odd_mount_steps: guards that 0.118 passes
# too.
fuse=yes
for v in new old; do
    as_version $v
    b=/tmp/sshfs-back-$v m=/tmp/sshfs-$v
    mkdir -p $b $m
    timeout 30 sshfs -o BatchMode=yes localhost:$b $m 2>/dev/null
    if ! grep -q " $m fuse.sshfs " /proc/mounts; then
        fail "no sshfs mount: run.sh's containers need --privileged for /dev/fuse, and the sshd"
        continue
    fi
    odd_mount_steps sshfs $m $b
    fusermount3 -uz $m
done

section "Rename Many with Include Subfolders: the view stays on the folder and its subfolders"
for v in new old; do
    as_version $v
    d=/tmp/rename-subfolders-$v
    mkdir -p $d/sub
    convert -size 100x100 xc:blue $d/c.jpg
    convert -size 100x100 xc:red $d/sub/a.jpg
    convert -size 100x100 xc:lime $d/sub/b.jpg
    config auto_refresh=false
    start $d
    remote subfolders on >/dev/null 2>&1; until_at_rest
    key End                       # sub/b.jpg shown, so it is among the renamed
    key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 'x*'; sleep 0.4
    key Return; until_at_rest     # renamed, and the folder read again
    key End; sleep 1              # the folder's own file sorts last, after sub/
    got=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    quit
    if [ $v = new ]; then expect "the folder's own file still in the list" "$got" "xc.jpg"
    else note "old, last: $got"; fi
done

section "Find Duplicates: trash the checked files"
for v in new old; do
    as_version $v
    d=/tmp/duplicates-$v
    rm -rf $H/.local/share/Trash
    mkdir -p $d/other && cd $d
    convert -size 300x200 xc:red a.jpg; cp a.jpg b.jpg; cp a.jpg c.jpg
    convert -size 300x200 xc:lime other/x.jpg
    cd /tmp
    config confirm_trash=false
    # Checked, then another folder opened while the window is open: nothing may be deleted.
    start $d
    # D opens Find Duplicates; then Find. The old one has all four buttons in one row, so it
    # keeps its fixed places.
    key d; click 525 82 2
    if [ $v = new ]; then click_text 1 "Check all but the first of each group"; else click 147 129; fi
    remote open $d/other/x.jpg; sleep 2
    if [ $v = new ]; then
        click_text 1 "Move 2 checked to trash…"
        # "The checked files are no longer all in the list", given in place of the delete.
        expect "the list changed: a notice says so" \
            "$(until_error_notice duplicates-changed && echo told)" told
    else click 459 129 3; fi
    shot duplicates-$v
    quit
    trash=$(ls $H/.local/share/Trash/files 2>/dev/null | tr '\n' ' ')
    if [ $v = new ]; then expect_empty "the list changed: nothing in the trash" "$trash"
    else note "old, in the trash: $trash"; fi
done
as_version new
rm -rf $H/.local/share/Trash
start /tmp/duplicates-new
key d; click 525 82 2; click_text 1 "Check all but the first of each group"
click_text 1 "Move 2 checked to trash…"
told="2 files moved to the trash. No duplicates left."
expect "the window tells how the delete went" "$(until_drawn "$told" && echo told)" told
quit
expect "the list as it was: the checked in the trash" \
    "$(ls $H/.local/share/Trash/files 2>/dev/null | tr '\n' ' ')" "b.jpg c.jpg "
# Permanently: it asks also with the confirmation off, Esc keeps the files, Enter deletes them,
# and none goes to the trash.
rm -rf $H/.local/share/Trash
d=/tmp/duplicates-for-good
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg; cp $d/a.jpg $d/b.jpg; cp $d/a.jpg $d/c.jpg
config confirm_trash=false confirm_delete=false
start $d
key d; click 525 82 2; click_text 1 "Check all but the first of each group"
click_text 1 "Delete 2 permanently…"
expect "permanently: it asks with the confirmation off" \
    "$(until_drawn "Delete (Enter)" && echo asked)" asked
shot duplicates-for-good
key Escape; until_at_rest
expect "permanently: Esc keeps the files" "$(ls $d | tr '\n' ' ')" "a.jpg b.jpg c.jpg "
click_text 1 "Delete 2 permanently…"; until_drawn "Delete (Enter)"; key Return
told="2 files deleted. No duplicates left."
expect "permanently: the window tells how it went" "$(until_drawn "$told" && echo told)" told
quit
expect "permanently: the checked files are gone" "$(ls $d | tr '\n' ' ')" "a.jpg "
expect_empty "permanently: nothing in the trash" "$(ls $H/.local/share/Trash/files 2>/dev/null)"
# With "Use no trash at all" the window has no button for the trash.
cp $d/a.jpg $d/b.jpg
config delete_to_trash=false
start $d
key d; click 525 82 2; click_text 1 "Check all but the first of each group"
expect "no trash: the permanent button" "$(until_drawn "Delete 1 permanently…" && echo drawn)" drawn
expect_empty "no trash: no button for it" "$(where "Move 1 checked to trash…")"
quit

section "pan view: another sort order keeps each date's image"
for v in new old; do
    as_version $v
    d=/tmp/pan-$v
    mkdir -p $d
    n=1
    for c in red lime blue yellow magenta cyan; do
        convert -size 300x200 xc:$c $d/$c.jpg
        touch -d "2024-01-0$n 12:00" $d/$c.jpg
        n=$((n + 1))
    done
    config
    start $d
    key ctrl+j; sleep 2
    click 60 787; click 55 581 3   # the sort menu in the status bar: Sort by date
    shot pan-$v
    quit
    got="$(colour pan-$v 80 173) $(colour pan-$v 80 297) $(colour pan-$v 80 545)"
    if [ $v = new ]; then expect "2024-01-01, -02 and -04" "$got" "red green yellow"
    else note "old: $got"; fi
done

section "pan view far from the file list's rows: its cells get thumbnails"
convert -size 300x200 xc:gray /tmp/gray.jpg
for v in new old; do
    as_version $v
    d=/tmp/pan-far-$v
    mkdir -p $d
    # By name n00 is first in the list; by date n59 is first in pan view, 59 files away.
    for i in $(seq -w 0 59); do cp /tmp/gray.jpg $d/n$i.jpg; done
    convert -size 300x200 xc:red $d/n59.jpg
    convert -size 300x200 xc:lime $d/n58.jpg
    for i in $(seq 0 59); do
        touch -d "2024-01-01 + $((59 - i)) days 12:00" $d/n$(printf %02d $i).jpg
    done
    config
    start $d
    key ctrl+j; sleep 4
    shot pan-far-$v
    quit
    got="$(colour pan-far-$v 80 173) $(colour pan-far-$v 80 297)"
    if [ $v = new ]; then expect "n59 and n58 shown in pan view" "$got" "red green"
    else note "old: $got"; fi
done

section "Escape closes the pan view"
d=/tmp/pan-escape
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
config
start $d
sleep 1; shot pan-esc-before
key ctrl+j; sleep 2; shot pan-esc-open
key Escape; sleep 1.5; shot pan-esc-after
quit
same() { md5sum </t/out/$1.png; }
differ "the pan view opened" "$(same pan-esc-before)" "$(same pan-esc-open)"
expect "closed by Escape" "$(same pan-esc-after)" "$(same pan-esc-before)"

section "pan view: a click selects as in the list, a Shift range in the view's order"
for v in new old; do
    as_version $v
    d=/tmp/pan-select-$v
    mkdir -p $d
    # By name the list is blue, lime, red. By date Pan view shows red, blue, lime, a day to a
    # row (y 173, 297 and 421), so a range differs between the two orders.
    n=1
    for c in red blue lime; do
        convert -size 300x200 xc:$c $d/$c.jpg
        touch -d "2024-01-0$n 12:00" $d/$c.jpg
        n=$((n + 1))
    done
    # The files that --remote selection names (the shown one when none is selected), by name.
    picked() { remote selection 2>/dev/null | tr '\0' '\n' | sed "s|$d/||" | sort | tr '\n' ' '; }
    config
    start $d/red.jpg
    key ctrl+j; sleep 2
    # Ctrl+click on lime adds it to the shown red.
    xdotool mousemove 80 421 keydown ctrl click 1 keyup ctrl 2>/dev/null; sleep 1
    ctrl=$(picked)
    click 80 297                                       # a plain click on blue shows it alone
    alone=$(picked)
    shown=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    # Shift+click on red, the day before blue: red and blue, not lime, which lies between
    # them in the list's order.
    xdotool mousemove 80 173 keydown shift click 1 keyup shift 2>/dev/null; sleep 1
    range=$(picked)
    # A right-click on lime, outside the selection, leaves it as it is.
    xdotool mousemove 80 421 click 3 2>/dev/null; sleep 1
    right=$(picked)
    quit
    if [ $v = new ]; then
        expect "Ctrl+click in pan view selects lime beside the shown red" "$ctrl" "lime.jpg red.jpg "
        expect "a plain click there shows blue alone" "$alone|$shown" "blue.jpg |blue.jpg"
        expect "Shift+click selects the days between in pan view" "$range" "blue.jpg red.jpg "
        expect "a right-click in pan view keeps the selection" "$right" "blue.jpg red.jpg "
    else note "old: Ctrl+click $ctrl; click $alone|$shown; Shift+click $range; right $right"; fi
done

section "a video 8,000 wide and 8 high gets a thumbnail of its shape: ffmpeg is asked for no side of 0"
# ffmpeg 7.1's force_original_aspect_ratio gave the strip's short side 0, which swscale refused;
# ffmpeg then went on with the frame's own height, so 0.98 saved a thumbnail 8 high, not 1.
for v in new old; do
    as_version $v
    d=/tmp/strip-video-$v
    mkdir -p $d
    ffmpeg -v error -f lavfi -i color=c=red:s=8000x8:d=2 -pix_fmt yuv420p $d/strip.mp4
    rm -rf $XDG_CACHE_HOME/thumbnails
    # The sizes of the thumbnails saved to the shared cache, not of the markers of failures.
    strip_thumbnail_sizes() {
        find $XDG_CACHE_HOME/thumbnails -path '*/fail' -prune -o -type f -name '*.png' -print \
            2>/dev/null | xargs -r identify -format '%wx%h ' 2>/dev/null
    }
    config
    start $d
    until_ok '[ -n "$(strip_thumbnail_sizes)" ]' 15
    made=$(strip_thumbnail_sizes)
    quit
    # 128 or 256 wide, by the thumbnail size; the height is what the fix changed.
    if [ $v = new ]; then expect "the strip's thumbnail is 1 high" "${made#*x}" "1 "
    else note "old: $made"; fi
done

section "a video that is a playlist: ffmpeg opens no file it names"
for v in new old; do
    as_version $v
    d=/tmp/playlist-$v
    mkdir -p $d/s
    ffmpeg -v error -f lavfi -i color=c=blue:s=320x240:d=2 -pix_fmt yuv420p $d/real.mp4
    convert -size 300x200 xc:red $d/s/secret.png
    # By its content a concat list, which ffmpeg would follow to s/secret.png.
    printf 'ffconcat version 1.0\nfile s/secret.png\n' >$d/fake.mp4
    config
    start $d/real.mp4
    sleep 3
    shot playlist-real-$v
    key BackSpace; sleep 3   # fake.mp4, before real.mp4
    shot playlist-fake-$v
    quit
    # Beside the play button in the middle.
    got="$(colour playlist-real-$v 500 250) $(colour playlist-fake-$v 500 250)"
    if [ $v = new ]; then expect "a real video shown, the playlist not followed" "$got" "blue other"
    else note "old: $got"; fi
done

section "a video opened with videos off, then Open Several Folders: the folders list no videos"
for v in new old; do
    as_version $v
    d=/tmp/opened-type-$v
    mkdir -p $d/one $d/two
    ffmpeg -v error -f lavfi -i color=c=blue:s=320x240:d=1 -pix_fmt yuv420p $d/v.mp4
    cp $d/v.mp4 $d/one/w.mp4
    convert -size 64x64 xc:red $d/one/a.png
    convert -size 64x64 xc:red $d/two/b.png
    # As zenity answers: the folders with the separator Glimt asks for between them (0.81 asks
    # for a line break, 0.82 for "\n//\n", which no path holds) and a line break at the end.
    cat >/tmp/stub/zenity <<'EOF'
#!/bin/bash
sep='|'
while [ $# -gt 0 ]; do
    case $1 in --separator) sep=$2; shift ;; --separator=*) sep=${1#--separator=} ;; esac
    shift
done
EOF
    echo "printf '%s%s%s\n' $d/one \"\$sep\" $d/two" >>/tmp/stub/zenity; chmod +x /tmp/stub/zenity
    config list_videos=false
    start $d/v.mp4; sleep 2
    # The chooser's answer opens the folders, and then they are read.
    menu File "Open Several Folders…"; until_current $d/one/a.png; until_at_rest
    key ctrl+a
    listed=$(remote selection 2>/dev/null | tr '\0' '\n' | sed "s|$d/||" | sort | tr '\n' ' ')
    quit
    if [ $v = new ]; then expect "the two images only, no video" "$listed" "one/a.png two/b.png "
    else note "old: $listed"; fi
done

section "added formats: the examples show a .jp2 through ffmpeg and a .fits through astropy"
for v in new old; do
    as_version $v
    d=/tmp/decoders-$v
    mkdir -p $d $(formats_dir)
    cp /t/new/examples/formats/* $(formats_dir)/
    ffmpeg -v error -f lavfi -i color=red:s=600x400 -frames:v 1 -c:v jpeg2000 $d/a.jp2
    # Grey, as telescopes write it: dark at the top, light at the bottom.
    convert -size 600x400 gradient:black-white $d/b.fits
    # Compressed, as large telescope archives keep them: brighter upwards, rows counted from the
    # bottom as FITS does.
    python3 -c "import sys, numpy; from astropy.io import fits
fits.CompImageHDU(numpy.fromfunction(lambda y, x: y, (400, 600), dtype=numpy.float32)).writeto(sys.argv[1])" $d/c.fits.fz
    config
    start $d/a.jp2
    sleep 2
    shot decoder-jp2-$v
    key space; sleep 2
    shot decoder-fits-$v
    key space; sleep 2
    shot decoder-fz-$v
    quit
    if [ $v = new ]; then
        expect "a .jp2 through its format" "$(colour decoder-jp2-new 640 400)" red
        top=$(red decoder-fits-new 640 120) bottom=$(red decoder-fits-new 640 700)
        expect "a .fits through its format, stretched" "$([ $top -lt 60 ] && [ $bottom -gt 190 ] && echo yes)" yes
        top=$(red decoder-fz-new 760 120) bottom=$(red decoder-fz-new 760 700)
        expect "a compressed .fits.fz, its top at the top" "$([ $top -gt 190 ] && [ $bottom -lt 60 ] && echo yes)" yes
    else note "old: $(colour decoder-jp2-old 640 400), fits $(red decoder-fits-old 640 700)"; fi
done

section "the ImageMagick fallbacks: a .fits and a .dcm without astropy or pydicom's decoders"
for v in new old; do
    as_version $v
    d=/tmp/decoders-imagemagick-$v
    # Only these two, as on a computer without astropy and pydicom: fits.desktop and
    # dicom.desktop come first by name and would take the files otherwise.
    rm -rf $(formats_dir) && mkdir -p $d $(formats_dir)
    cp /t/new/examples/formats/*-imagemagick.desktop $(formats_dir)/
    # Dark at the top, light at the bottom, both.
    convert -size 600x400 gradient:black-white $d/a.fits
    python3 - "$d" <<'PY'
import sys, numpy
from pydicom.dataset import Dataset, FileMetaDataset
from pydicom.uid import ExplicitVRLittleEndian, generate_uid, SecondaryCaptureImageStorage
meta = FileMetaDataset()
meta.MediaStorageSOPClassUID = SecondaryCaptureImageStorage
meta.MediaStorageSOPInstanceUID = generate_uid()
meta.TransferSyntaxUID = ExplicitVRLittleEndian
ds = Dataset()
ds.file_meta = meta
ds.SOPClassUID, ds.SOPInstanceUID = meta.MediaStorageSOPClassUID, meta.MediaStorageSOPInstanceUID
ds.Modality, ds.Rows, ds.Columns = "OT", 400, 600
ds.SamplesPerPixel, ds.PhotometricInterpretation = 1, "MONOCHROME2"
ds.BitsAllocated, ds.BitsStored, ds.HighBit, ds.PixelRepresentation = 8, 8, 7, 0
ds.PixelData = numpy.fromfunction(lambda r, c: r * 255 / 399, (400, 600)).astype(numpy.uint8).tobytes()
ds.is_little_endian, ds.is_implicit_VR = True, False
ds.save_as(f"{sys.argv[1]}/b.dcm", write_like_original=False)
PY
    config
    start $d/a.fits
    sleep 3
    shot decoder-im-fits-$v
    key space; sleep 3
    shot decoder-im-dcm-$v
    quit
    dark_light() { [ $(red $1 760 120) -lt 60 ] && [ $(red $1 760 700) -gt 190 ] && echo yes; }
    if [ $v = new ]; then
        expect "a .fits through ImageMagick" "$(dark_light decoder-im-fits-new)" yes
        expect "a .dcm through ImageMagick" "$(dark_light decoder-im-dcm-new)" yes
    else note "old: fits $(dark_light decoder-im-fits-old), dcm $(dark_light decoder-im-dcm-old)"; fi
done

section "science formats: a NIfTI volume, an HDF5 dataset and a pathology slide shown"
for v in new old; do
    as_version $v
    d=/tmp/science-$v
    mkdir -p $d $(formats_dir)
    cp /t/new/examples/formats/* $(formats_dir)/
    # Brighter to the front (y) in the volume, brighter downwards in the dataset: the front of a
    # brain slice is shown at the top, a dataset's first row at the top.
    python3 - "$d" <<'PY'
import sys, numpy, nibabel, h5py
d = sys.argv[1]
volume = numpy.fromfunction(lambda x, y, z: y, (40, 50, 30), dtype=numpy.float32)
nibabel.save(nibabel.Nifti1Image(volume, numpy.eye(4)), f"{d}/a.nii.gz")
with h5py.File(f"{d}/b.h5", "w") as f:
    f.create_dataset("data/temperature", data=numpy.fromfunction(lambda r, c: r, (100, 200)))
    # Coordinate bounds as a climate file has them, listed first: not the picture.
    f.create_dataset("data/lat_bnds", data=numpy.full((100, 2), 9.0))
PY
    convert -size 1024x768 xc:red -define tiff:tile-geometry=256x256 -compress jpeg ptif:$d/c.svs
    config
    start $d/a.nii.gz
    sleep 3
    shot science-nifti-$v
    key space; sleep 3
    shot science-hdf5-$v
    key space; sleep 3
    shot science-slide-$v
    quit
    if [ $v = new ]; then
        expect "NIfTI: the front at the top" \
            "$([ $(red science-nifti-new 760 120) -gt 200 ] && [ $(red science-nifti-new 760 700) -lt 60 ] && echo yes)" yes
        expect "HDF5: the first row at the top" \
            "$([ $(red science-hdf5-new 760 200) -lt 60 ] && [ $(red science-hdf5-new 760 620) -gt 200 ] && echo yes)" yes
        expect "a pathology slide through OpenSlide" "$(colour science-slide-new 760 412)" red
    else note "old: $(red science-nifti-old 760 120) $(red science-hdf5-old 760 620) $(colour science-slide-old 760 412)"; fi
done

section "the HDF5 format reads only what the file holds, not the files it names"
d=/tmp/hdf5-elsewhere
mkdir -p $d
head -c 1000000 /dev/urandom >$d/secret
# Each larger than the file's own dataset, so the old example showed the first it found: the
# secret's bytes through external storage, a dataset of another file through a link, and the
# secret again through a virtual dataset.
python3 - "$d" <<'PY'
import sys, numpy, h5py
d = sys.argv[1]
with h5py.File(f"{d}/other.h5", "w") as f:
    f.create_dataset("big", data=numpy.zeros((900, 900), numpy.uint8))
with h5py.File(f"{d}/a.h5", "w") as f:
    f.create_dataset("a_external", shape=(1000, 1000), dtype=numpy.uint8,
                     external=[(f"{d}/secret", 0, 1000000)])
    f["b_link"] = h5py.ExternalLink(f"{d}/other.h5", "/big")
    layout = h5py.VirtualLayout(shape=(800, 800), dtype=numpy.uint8)
    layout[:, :] = h5py.VirtualSource(f"{d}/other.h5", "big", shape=(900, 900))[:800, :800]
    f.create_virtual_dataset("c_virtual", layout)
    f["d_soft"] = h5py.SoftLink("/a_external")
    f.create_dataset("own", data=numpy.ones((30, 40), numpy.uint8))
# A group hard-linked into itself, which the old example followed until Python's recursion
# limit stopped it, or for up to 30 s.
with h5py.File(f"{d}/loop.h5", "w") as f:
    g = f.create_group("a_loop")
    g["self"] = g
    f.create_dataset("own", data=numpy.ones((30, 40), numpy.uint8))
PY
for v in new old; do
    got=$(python3 /t/$v/examples/formats/glimt-hdf5 $d/a.h5 2>&1 | head -c 12 | head -1)
    loop=$(timeout 30 python3 /t/$v/examples/formats/glimt-hdf5 $d/loop.h5 2>&1 | head -c 12 | head -1)
    if [ $v = new ]; then expect "the file's own dataset, 40 by 30" "$got" "P5 40 30 255"
        expect "a group linked into itself is read once" "$loop" "P5 40 30 255"
    else note "old: $got; a loop: $loop"; fi
done
rm -rf $d

section "a NIfTI series in FSL's orientation (LAS, 4D): its first volume, the front at the top"
d=/tmp/nifti-series
mkdir -p $d $(formats_dir)
cp /t/new/examples/formats/* $(formats_dir)/
python3 - "$d" <<'PY'
import sys, numpy, nibabel
# Brighter to the front (y); x runs left (LAS); 20 volumes, only the first read.
series = numpy.fromfunction(lambda x, y, z, t: y, (40, 50, 30, 20), dtype=numpy.float32)
nibabel.save(nibabel.Nifti1Image(series, numpy.diag([-1.0, 1, 1, 1])), f"{sys.argv[1]}/a.nii.gz")
PY
config
start $d/a.nii.gz
sleep 3
shot nifti-series
quit
expect "the front at the top" \
    "$([ $(red nifti-series 760 120) -gt 200 ] && [ $(red nifti-series 760 700) -lt 60 ] && echo yes)" yes

section "the Bio-Formats format: a microscope file (ICS) shown through bftools"
for v in new old; do
    as_version $v
    d=/tmp/bioformats-$v
    mkdir -p $d $(formats_dir)
    cp /t/new/examples/formats/* $(formats_dir)/
    # ICS, which the example leaves out for calendar invitations, added as its comment says.
    sed -i 's/^Extensions=czi;/Extensions=ics;ids;czi;/' $(formats_dir)/bioformats.desktop
    # Dark at the top, light at the bottom, 16 bits as a microscope camera writes.
    convert -size 600x400 gradient:black-white -depth 16 /tmp/gradient.tif
    /opt/bftools/bfconvert -no-upgrade -overwrite /tmp/gradient.tif $d/a.ics >/dev/null 2>&1
    config
    export GLIMT_BFTOOLS=/opt/bftools
    start $d/a.ics
    sleep 5
    shot bioformats-$v
    quit
    unset GLIMT_BFTOOLS
    if [ $v = new ]; then
        expect "an ICS file through Bio-Formats" \
            "$([ $(red bioformats-new 760 120) -lt 60 ] && [ $(red bioformats-new 760 700) -gt 190 ] && echo yes)" yes
    else note "old: $(red bioformats-old 760 700)"; fi
done

section "the MRC format: a cryo-EM map's middle section, its top at the top"
for v in new old; do
    as_version $v
    d=/tmp/mrc-$v
    mkdir -p $d $(formats_dir)
    cp /t/new/examples/formats/* $(formats_dir)/
    # Brighter upwards (y), as MRC counts rows from the bottom.
    python3 - "$d" <<'PY'
import sys, numpy, mrcfile
volume = numpy.fromfunction(lambda z, y, x: y, (20, 400, 600), dtype=numpy.float32)
mrcfile.new(f"{sys.argv[1]}/a.mrc", data=volume).close()
PY
    config
    start $d/a.mrc
    sleep 3
    shot mrc-$v
    quit
    if [ $v = new ]; then
        expect "an MRC map, its top at the top" \
            "$([ $(red mrc-new 760 120) -gt 190 ] && [ $(red mrc-new 760 700) -lt 60 ] && echo yes)" yes
    else note "old: $(red mrc-old 760 120)"; fi
done

section "the DICOM format: an X-ray in the window it names, MONOCHROME1 the right way"
for v in new old; do
    as_version $v
    d=/tmp/dicom-$v
    mkdir -p $d $(formats_dir)
    cp /t/new/examples/formats/* $(formats_dir)/
    # 12 bits brighter downwards, a window over the middle half, and white for zero as some
    # X-ray machines write: shown light at the top, dark at the bottom.
    python3 - "$d" <<'PY'
import sys, numpy, pydicom
from pydicom.dataset import Dataset, FileMetaDataset
from pydicom.uid import ExplicitVRLittleEndian, generate_uid, SecondaryCaptureImageStorage
meta = FileMetaDataset()
meta.MediaStorageSOPClassUID = SecondaryCaptureImageStorage
meta.MediaStorageSOPInstanceUID = generate_uid()
meta.TransferSyntaxUID = ExplicitVRLittleEndian
ds = Dataset()
ds.file_meta = meta
ds.SOPClassUID, ds.SOPInstanceUID = meta.MediaStorageSOPClassUID, meta.MediaStorageSOPInstanceUID
ds.PatientName = "Test^Nobody"
ds.Modality = "DX"
ds.Rows, ds.Columns = 400, 600
ds.SamplesPerPixel, ds.PhotometricInterpretation = 1, "MONOCHROME1"
ds.BitsAllocated, ds.BitsStored, ds.HighBit, ds.PixelRepresentation = 16, 12, 11, 0
ds.WindowCenter, ds.WindowWidth = 2048, 2048
ds.PixelData = numpy.fromfunction(lambda r, c: r * 4095 / 399, (400, 600)).astype(numpy.uint16).tobytes()
ds.is_little_endian, ds.is_implicit_VR = True, False
ds.save_as(f"{sys.argv[1]}/a.dcm", write_like_original=False)
PY
    # The same compressed as JPEG 2000, as dental and hospital equipment often stores it.
    gdcmconv --j2k $d/a.dcm $d/b.dcm
    config
    start $d/a.dcm
    sleep 3
    shot dicom-$v
    key space; sleep 3
    shot dicom-j2k-$v
    quit
    if [ $v = new ]; then
        expect "DICOM: windowed, MONOCHROME1 light at the top" \
            "$([ $(red dicom-new 760 120) -gt 190 ] && [ $(red dicom-new 760 700) -lt 60 ] && echo yes)" yes
        expect "DICOM compressed as JPEG 2000" \
            "$([ $(red dicom-j2k-new 760 120) -gt 190 ] && [ $(red dicom-j2k-new 760 700) -lt 60 ] && echo yes)" yes
    else note "old: $(red dicom-old 760 120)"; fi
done

section "the ImageMagick formats: a Photoshop file and a TGA shown, a PNG named .tga not"
for v in new old; do
    as_version $v
    d=/tmp/graphics-$v
    mkdir -p $d $(formats_dir)
    # Each version's own formats (examples/decoders before 0.75.0): the new ones name the
    # format for ImageMagick.
    cp $(ls -d /t/$v/examples/formats /t/$v/examples/decoders 2>/dev/null | head -1)/* $(formats_dir)/
    convert -size 600x400 xc:lime $d/a.psd
    convert -size 600x400 xc:blue $d/b.tga
    # Another format under an added format's extension, as a file from the internet could be.
    convert -size 600x400 xc:red png:$d/c.tga
    config
    start $d/a.psd
    sleep 3
    shot graphics-psd-$v
    key space; sleep 3
    shot graphics-tga-$v
    key space; sleep 3
    shot graphics-disguised-$v
    # The control: the window still runs and shows c.tga, so "not red" is not a window gone.
    disguised=$(remote current 2>/dev/null | tr -d '\0')
    quit
    if [ $v = new ]; then
        expect "a Photoshop file shown" "$(colour graphics-psd-new 760 412)" green
        expect "a TGA shown" "$(colour graphics-tga-new 760 412)" blue
        expect "the window still runs, at c.tga (the control)" "$disguised" "$d/c.tga"
        differ "a PNG named .tga not read as PNG" "$(colour graphics-disguised-new 760 412)" red
    else note "old: $(colour graphics-psd-old 760 412) $(colour graphics-tga-old 760 412) $(colour graphics-disguised-old 760 412)"; fi
done

section "real files of each format (samples.txt): RAW of eight makes, science and graphics files"
for v in new old; do
    as_version $v
    mkdir -p $(formats_dir)
    cp /t/new/examples/formats/* $(formats_dir)/
    config
    missing=
    for name in $(grep -v '^#' /t/samples.txt | cut -d' ' -f1); do
        # Not downloaded counts as not shown.
        if [ -f /samples/$name ]; then
            start /samples/$name
            for i in $(seq 120); do grep -q "first image" /tmp/glimt.err && break; sleep 0.5; done
            shot sample-$name-$v
            grep -q "first image" /tmp/glimt.err || missing="$missing $name"
            [ $name = canon.cr3 ] && cr3=$(remote info 2>/dev/null | grep -P '^exif.(camera|taken)\t' | cut -f2)
            quit
        else
            missing="$missing $name"
        fi
    done
    if [ $v = new ]; then
        expect "each one shown" "${missing:- none}" " none"
        expect "the camera and date of a CR3" "$(echo $cr3)" "Canon EOS R6 2021:05:12 12:21:21"
    else note "old, not shown:${missing:- none}, CR3: $(echo $cr3)"; fi
done

section "a long error under the image: broken into lines inside the image area"
for v in new old; do
    as_version $v
    d=/tmp/long-error-$v
    mkdir -p $d
    # A broken JPEG whose name alone is wider than the image area, with no space to break at.
    name=$(printf 'a_very_long_name_of_a_broken_photograph_%.0s' 1 2 3 4).jpg
    echo "not a picture" >$d/$name
    config
    start $d/$name
    sleep 3
    shot long-error-$v
    quit
    # The image area starts at x=240. Its first 10 pixels have no text, while the place where
    # the error's lines start has some, so the error was drawn.
    edge=$(convert /t/out/long-error-$v.png -crop 10x400+241+200 -format "%[fx:int(255*maxima.r)]" info:)
    lines=$(convert /t/out/long-error-$v.png -crop 100x100+270+370 -format "%[fx:int(255*maxima.r)]" info:)
    if [ $v = new ]; then expect "the error drawn where its lines start" "$([ $lines -ge 100 ] && echo text)" text
        expect "nothing at the image area's edge" "$([ $edge -lt 40 ] && echo none)" none
    else note "old, at the edge: $edge"; fi
done

section "search terms combined: and, not (-), or (|) and groups ( )"
for v in new old; do
    as_version $v
    d=/tmp/search-terms-$v
    mkdir -p $d
    for f in a_sunset.jpg b_sunset.png c_beach.jpg d_beach.png; do
        convert -size 300x200 xc:red $d/$f
    done
    config
    start $d
    until_at_rest
    # The matches of a search, read back: all of them selected, then asked for. FIRST is the
    # first match's name, clicked to put the keys in the list, where Ctrl+A selects every match.
    found() {
        click 120 284; key ctrl+a; xdotool type "$1"; sleep 2
        menu "$2"; key ctrl+a; sleep 1
        remote selection | tr '\0' '\n' | xargs -n1 basename 2>/dev/null | tr '\n' ' '
    }
    and_not=$(found 'sunset -re:png$' a_sunset.jpg)
    either=$(found 'beach | re:png$' b_sunset.png)
    grouped=$(found '( sunset | beach ) -( re:png$ )' a_sunset.jpg)
    quit
    if [ $v = new ]; then
        expect "sunset and not .png" "$and_not" "a_sunset.jpg "
        expect "beach, or .png" "$either" "b_sunset.png c_beach.jpg d_beach.png "
        expect "a group, and not a group" "$grouped" "a_sunset.jpg c_beach.jpg "
    else note "old: '$and_not' '$either' '$grouped'"; fi
done

section "the .* button beside the search: regular expressions, saved, and the panel stays put"
for v in new old; do
    as_version $v
    d=/tmp/search-mode-$v
    mkdir -p $d
    for f in a.jpg b.jpg c.jpg; do convert -size 300x200 xc:red $d/$f; done
    config
    start $d
    sleep 2
    # The panel's edge and the image's top beside it, before and after: a row wider than the
    # panel widened it every frame, which moved both.
    shot search-mode-$v-0
    menu ".*"; sleep 3
    shot search-mode-$v-1
    view() { convert /t/out/search-mode-$v-$1.png -crop 1280x60+0+60 +repage rgb:- | md5sum; }
    # Both screenshots taken: of two missing ones the empty strips would be the same too.
    same=$([ -s /t/out/search-mode-$v-0.png ] && [ -s /t/out/search-mode-$v-1.png ] \
        && [ "$(view 0)" = "$(view 1)" ] && echo yes)
    mode=$(grep -o '^fuzzy_search=.*' $XDG_CONFIG_HOME/glimt/config)
    # A pattern fuzzy search finds nothing with: a class of two letters at the start.
    click 120 284; key ctrl+a; xdotool type '^[bc]'; sleep 2
    menu b.jpg; key ctrl+a; sleep 1
    found=$(remote selection | tr '\0' '\n' | xargs -n1 basename 2>/dev/null | tr '\n' ' ')
    menu ".*"; sleep 1
    back=$(grep -o '^fuzzy_search=.*' $XDG_CONFIG_HOME/glimt/config)
    quit
    if [ $v = new ]; then
        expect "the button turns regular expressions on, saved" "$mode" fuzzy_search=false
        expect "^[bc] finds b and c" "$found" "b.jpg c.jpg "
        expect "the image beside the list stays where it was" "$same" yes
        expect "pressed again: fuzzy search" "$back" fuzzy_search=true
    else note "old: '$mode' '$found' '$same' '$back'"; fi
done

section "a slideshow from a plain list: its order, relative paths, and the list never written"
for v in new old; do
    as_version $v
    d=/tmp/plain-list-$v
    mkdir -p $d/pics
    convert -size 300x200 xc:red $d/pics/a.jpg
    convert -size 300x200 xc:lime $d/pics/b.jpg
    convert -size 300x200 xc:blue $d/pics/c.jpg
    printf '# shown in this order\npics/c.jpg\n"pics/a.jpg"\n%s/pics/b.jpg\n' "$d" >$d/show.txt
    before=$(md5sum <$d/show.txt)
    config confirm_delete=false
    start $d/show.txt
    until_at_rest
    first=$(remote current | tr '\0' '\n' | xargs -n1 basename 2>/dev/null)
    key space; sleep 1
    second=$(remote current | tr '\0' '\n' | xargs -n1 basename 2>/dev/null)
    # Delete in a list: out of the list in the window only.
    key Delete; sleep 1
    quit
    left="$(ls $d/pics | tr '\n' ' ')$([ "$(md5sum <$d/show.txt)" = "$before" ] && echo same)"
    if [ $v = new ]; then
        expect "the list's order" "$first $second" "c.jpg a.jpg"
        expect "the images and the list untouched" "$left" "a.jpg b.jpg c.jpg same"
    else note "old: '$first' '$second' '$left'"; fi
done

section "the desktop asks for high contrast: Glimt takes its High Contrast theme, unless turned off"
d=/tmp/contrast
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
# The portal's answer for contrast; for the rest nothing, as a desktop without it.
cat >/tmp/stub/gdbus <<'STUB'
#!/bin/sh
case "$*" in
*contrast*) echo "(<uint32 1>,)" ;;
*) exit 1 ;;
esac
STUB
chmod +x /tmp/stub/gdbus
for v in new old; do
    as_version $v
    for follow in true false; do
        config "follow_contrast=$follow"
        start $d
        sleep 3
        shot contrast-$v-$follow
        quit
    done
done
as_version new
# The empty part of the file list: black in High Contrast, grey in the Dark theme.
expect "High Contrast while the desktop asks for it" "$(red contrast-new-true 120 700)" 0
differ "the chosen theme when that is turned off" "$(red contrast-new-false 120 700)" 0
note "old: $(red contrast-old-true 120 700)"

section "the size of menus and lists: a setting, and GNOME's text scaling followed"
d=/tmp/ui-scale
mkdir -p $d
convert -size 3000x2000 xc:red $d/a.jpg
# GNOME's 1.5 as the settings portal says it (gdbus), and as gsettings did before 0.50.0.
cat >/tmp/stub/gdbus <<'STUB'
#!/bin/sh
case "$*" in
*text-scaling-factor*) echo "(<1.5>,)" ;;
*) exit 1 ;;
esac
STUB
printf '#!/bin/sh\necho 1.5\n' >/tmp/stub/gsettings
chmod +x /tmp/stub/gdbus /tmp/stub/gsettings
for v in new old; do
    as_version $v
    # The file list is 240 points wide: twice as wide at 200 %, 1.5 times with GNOME's 1.5.
    for setting in "ui_scale=200 follow_text_scale=false" "ui_scale=100 follow_text_scale=true" \
        "ui_scale=100 follow_text_scale=false"; do
        config $setting
        start $d
        sleep 3
        shot scale-$v-${setting%% *}-${setting##*=}
        quit
    done
done
as_version new
differ "at 200 %, the list where the image began" "$(colour scale-new-ui_scale=200-false 400 400)" red
differ "GNOME's text scaling followed" "$(colour scale-new-ui_scale=100-true 300 400)" red
expect "not followed when turned off" "$(colour scale-new-ui_scale=100-false 300 400)" red
note "old at 200 %: $(colour scale-old-ui_scale=200-false 400 400)"

section "Back from a folder opened in a collection: the collection again"
for v in new old; do
    as_version $v
    d=/tmp/back-collection-$v
    mkdir -p $d/x $d/y
    convert -size 64x64 xc:red $d/x/a.jpg
    convert -size 64x64 xc:blue $d/y/b.jpg
    printf '#GQview collection\n"%s/x/a.jpg"\n"%s/y/b.jpg"\n' $d $d >$d/show.gqv
    config
    start $d/show.gqv
    sleep 2
    remote open $d/y >/dev/null 2>&1; until_current $d/y/b.jpg
    click 22 35 2                             # Back, in the toolbar
    key End; sleep 1
    got=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    quit
    if [ $v = new ]; then expect "the collection's last image" "$got" "y/b.jpg"
    else note "old: $got"; fi
done

section "a collection put in order with keys: one place earlier, then to the end"
for v in new old; do
    as_version $v
    d=/tmp/reorder-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n"%s/c.jpg"\n' $d $d $d >$d/show.gqv
    config
    start $d/show.gqv
    until_at_rest
    key space; key ctrl+shift+Up; sleep 1     # b before a
    key Home; key ctrl+shift+End; sleep 1      # then b, shown first, to the end
    quit
    order=$(grep -o '[abc]\.jpg' $d/show.gqv | tr '\n' ' ')
    if [ $v = new ]; then expect "the collection's new order, saved" "$order" "a.jpg c.jpg b.jpg "
    else note "old: $order"; fi
done

section "a collection put in order by dragging: a, the first row, dropped below c"
for v in new old; do
    as_version $v
    d=/tmp/drag-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n"%s/c.jpg"\n' $d $d $d >$d/show.gqv
    config
    start $d/show.gqv
    until_at_rest
    # Rows at 337, 419 and 501; the lower half of c's row is after it.
    for y in 345 340 337; do xdotool mousemove 100 $y; sleep 0.2; done
    xdotool mousedown 1 2>/dev/null
    for y in $(seq 345 10 525); do xdotool mousemove 100 $y; sleep 0.05; done
    sleep 0.5
    shot drag-line-$v
    xdotool mouseup 1 2>/dev/null
    sleep 1
    quit
    order=$(grep -o '[abc]\.jpg' $d/show.gqv | tr '\n' ' ')
    if [ $v = new ]; then expect "the collection's new order, saved" "$order" "b.jpg c.jpg a.jpg "
    else note "old: $order"; fi
done

section "a collection put in order in the grid in the image area (G): c dropped before a"
for v in new old; do
    as_version $v
    d=/tmp/grid-drag-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n"%s/c.jpg"\n' $d $d $d >$d/show.gqv
    config
    start $d/show.gqv
    until_at_rest
    key g; sleep 1
    # The grid is drawn after the side panel, so where names its cells.
    from=$(where c.jpg); to=$(where a.jpg)
    if [ -n "$from" ] && [ -n "$to" ]; then
        x0=${from% *}; y0=${from#* }; x1=$(( ${to% *} - 30 )); y1=${to#* }
        xdotool mousemove $x0 $y0; sleep 0.3; xdotool mousedown 1 2>/dev/null
        for i in 1 2 3 4 5 6 7 8; do
            xdotool mousemove $(( x0 + (x1 - x0) * i / 8 )) $(( y0 + (y1 - y0) * i / 8 ))
            sleep 0.05
        done
        sleep 0.5; xdotool mouseup 1 2>/dev/null; sleep 1
    fi
    quit
    order=$(grep -o '[abc]\.jpg' $d/show.gqv | tr '\n' ' ')
    if [ $v = new ]; then expect "the grid's drop, saved" "$order" "c.jpg a.jpg b.jpg "
    else note "old: $order (no grid)"; fi
done

section "a collection put in order in the side panel while the grid shows (G): a dropped below c"
for v in new old; do
    as_version $v
    d=/tmp/side-drag-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n"%s/c.jpg"\n' $d $d $d >$d/show.gqv
    # Names without thumbnails: the side panel's rows are where they are with the grid on.
    config thumbnails=false
    start $d/show.gqv
    until_at_rest
    from=$(where a.jpg); to=$(where c.jpg)
    key g; sleep 1
    if [ -n "$from" ] && [ -n "$to" ]; then
        x=${from% *}; y0=${from#* }; y1=$(( ${to#* } + 6 ))
        xdotool mousemove $x $y0; sleep 0.3; xdotool mousedown 1 2>/dev/null
        for i in 1 2 3 4 5 6 7 8; do xdotool mousemove $x $(( y0 + (y1 - y0) * i / 8 )); sleep 0.05; done
        sleep 0.5; xdotool mouseup 1 2>/dev/null; sleep 1
    fi
    quit
    order=$(grep -o '[abc]\.jpg' $d/show.gqv | tr '\n' ' ')
    if [ $v = new ]; then expect "the side panel's drop, saved" "$order" "b.jpg c.jpg a.jpg "
    else note "old: $order"; fi
done

section "a drag in the side panel let go on the grid's empty space (G): the order stays"
for v in new old; do
    as_version $v
    d=/tmp/grid-away-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n"%s/c.jpg"\n' $d $d $d >$d/show.gqv
    # Names without thumbnails: the side panel's rows are where they are with the grid on.
    config thumbnails=false
    start $d/show.gqv
    until_at_rest
    from=$(where a.jpg); to=$(where c.jpg)
    key g; sleep 1
    cell=$(where a.jpg)
    if [ -n "$from" ] && [ -n "$to" ] && [ -n "$cell" ]; then
        x=${from% *}; y0=${from#* }; y1=$(( ${to#* } + 6 ))
        xdotool mousemove $x $y0; sleep 0.3; xdotool mousedown 1 2>/dev/null
        for i in 1 2 3 4 5 6 7 8; do xdotool mousemove $x $(( y0 + (y1 - y0) * i / 8 )); sleep 0.05; done
        sleep 0.5
        # The line is below c; then over the grid below its only row, let go in the same move.
        xdotool mousemove ${cell% *} $(( ${cell#* } + 250 )) mouseup 1 2>/dev/null; sleep 1
    elif [ $v = new ]; then fail "the side panel's rows and the grid's cell are found"
    fi
    quit
    order=$(grep -o '[abc]\.jpg' $d/show.gqv | tr '\n' ' ')
    if [ $v = new ]; then expect "a drag let go off every row ends" "$order" "a.jpg b.jpg c.jpg "
    else note "old: $order (no grid)"; fi
done

section "a notice in the grid in the image area (G): shown over the thumbnails"
for v in new old; do
    as_version $v
    d=/tmp/grid-notice-$v
    mkdir -p $d
    for c in a b c; do convert -size 300x200 xc:red $d/$c.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n"%s/c.jpg"\n' $d $d $d >$d/show.gqv
    config
    start $d/show.gqv
    key g
    settled grid-notice-before-$v
    key ctrl+f; sleep 1                    # New Folder in a collection: a notice, no dialog
    shot grid-notice-after-$v
    quit
    changed=$(compare -metric AE /t/out/grid-notice-before-$v.png \
        /t/out/grid-notice-after-$v.png null: 2>&1 | cut -d' ' -f1)
    if [ $v = new ]; then
        if [ "${changed%.*}" -gt 500 ] 2>/dev/null; then pass "the notice shows ($changed pixels)"
        else fail "the notice shows: $changed pixels changed"; fi
    else note "old: $changed pixels changed"; fi
done

section "a notice's card: a red stripe for an error, a blue one for an ordinary notice"
# The text was light red on a see-through band, hard to read over a light image. Now a dark card
# holds near-white text, with a stripe that tells an error from an ordinary notice.
for v in new old; do
    as_version $v
    d=/tmp/notice-card-$v
    mkdir -p $d
    for c in a b; do convert -size 300x200 xc:gray50 $d/$c.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n' $d $d >$d/show.gqv
    config
    start $d/show.gqv
    key ctrl+f                             # New Folder in a collection: refused, an error
    until_notice notice-card-error-$v
    key ctrl+z; sleep 1                    # Nothing to undo: an ordinary notice
    shot notice-card-info-$v
    quit
    look() {
        echo "$(matching $1 1040x300+240+500 "$NOTICE_RED")" \
            "$(matching $1 1040x300+240+500 "$NOTICE_BLUE")" \
            "$(matching $1 1040x300+240+500 "$NOTICE_WHITE")"
    }
    read red blue white < <(look notice-card-error-$v)
    error="red $red, blue $blue, white $white"
    read red2 blue2 white2 < <(look notice-card-info-$v)
    info="red $red2, blue $blue2, white $white2"
    if [ $v = new ]; then
        if [ "$red" -gt 20 ] && [ "$blue" = 0 ] && [ "$white" -gt 20 ]; then
            pass "an error has a red stripe and near-white text ($error)"
        else fail "an error has a red stripe and near-white text: $error"; fi
        if [ "$blue2" -gt 20 ] && [ "$red2" = 0 ] && [ "$white2" -gt 20 ]; then
            pass "an ordinary notice has a blue stripe and near-white text ($info)"
        else fail "an ordinary notice has a blue stripe and near-white text: $info"; fi
    else note "old: error $error; ordinary $info"; fi
done

section "a rectangle dragged while the folder changes: the selection keeps its files"
for v in new old; do
    as_version $v
    d=/tmp/band-refresh-$v
    mkdir -p $d
    for f in b c d e; do convert -size 64x64 xc:red $d/$f.png; done
    config
    start $d
    until_at_rest
    key ctrl+i; sleep 1
    click 19 313                    # b shown; Ctrl+click on c selects both
    xdotool keydown ctrl; click 131 313; xdotool keyup ctrl
    # Ctrl and a rectangle from below the cells up into the second row, which adds d to b and
    # c; a.png comes meanwhile, before them in the list, and ends the rectangle.
    xdotool keydown ctrl; xdotool mousemove 60 650; sleep 0.3
    xdotool mousedown 1; for y in 640 600 520 460; do xdotool mousemove 70 $y; sleep 0.1; done
    sleep 0.5; convert -size 64x64 xc:blue $d/a.png; sleep 3
    xdotool mousemove 75 455; sleep 0.3; xdotool mouseup 1; xdotool keyup ctrl; sleep 1
    got=$(remote selection 2>/dev/null | tr '\0' ' ' | sed "s|$d/||g")
    quit
    if [ $v = new ]; then expect "b, c and d still selected, not a" "$got" "b.png c.png d.png "
    else note "old: $got"; fi
done

section "a rectangle held at the grid's bottom edge: the grid scrolls, the rows passed stay selected"
for v in new old; do
    as_version $v
    d=/tmp/band-scroll-$v
    mkdir -p $d
    convert -size 64x64 xc:red $d/00.png
    for i in $(seq -w 1 59); do cp $d/00.png $d/$i.png; done
    config
    start $d
    until_at_rest
    key ctrl+i; sleep 2
    xdotool mousemove 60 320; sleep 0.3; xdotool mousedown 1
    for y in $(seq 330 20 750); do xdotool mousemove 60 $y; sleep 0.05; done
    # Held near the edge: the grid scrolls on, a little movement keeps frames coming. How far it
    # scrolls in a time follows how fast the machine draws, so it is held until enough rows have
    # passed, up to a minute, and not for a fixed time (#435). They must stay selected after it.
    held_until=$((SECONDS + 60))
    while [ $SECONDS -lt $held_until ]; do
        for i in 1 2 3 4 5; do
            xdotool mousemove 61 760; sleep 0.1; xdotool mousemove 60 760; sleep 0.1
        done
        [ "$(remote selection 2>/dev/null | tr -cd '\0' | wc -c)" -ge 24 ] && break
    done
    xdotool mouseup 1; sleep 1
    n=$(remote selection 2>/dev/null | tr -cd '\0' | wc -c)
    quit
    if [ $v = new ]; then expect "more than the rows in view selected" "$([ $n -ge 20 ] && echo yes)" yes; fi
    note "$v: $n selected"
done

section "an empty collection: the keys that move images in it leave Glimt running"
for v in new old; do
    as_version $v
    d=/tmp/empty-collection-$v
    mkdir -p $d
    printf '#GQview collection\n' >$d/empty.gqv
    config
    start $d/empty.gqv
    until_at_rest
    arrived=$(keys_arrive)
    key ctrl+shift+Up; key ctrl+shift+End; sleep 1
    running=$(kill -0 $GPID 2>/dev/null && echo running || echo crashed)
    quit
    if [ $v = new ]; then
        expect "the keys reach the window (the control)" "$arrived" yes
        expect "Glimt still runs" "$running" running
    else note "old: $running"; fi
done

section "a collection played in random order: an image taken out of it keeps the others' order"
for v in new old; do
    as_version $v
    d=/tmp/shuffled-$v
    mkdir -p $d
    for c in a b c d e f g h; do convert -size 300x200 xc:red $d/$c.jpg; done
    printf '#GQview collection\n' >$d/show.gqv
    for c in a b c d e f g h; do printf '"%s/%s.jpg"\n' $d $c >>$d/show.gqv; done
    config slideshow_random=true
    start $d/show.gqv
    until_at_rest
    key s; sleep 1          # the slideshow, in random order
    key Delete; sleep 1     # the shown one out of the collection while it runs
    key s; sleep 1          # stopped: the collection in its own order all along
    quit
    order=$(grep -o '[a-h]\.jpg' $d/show.gqv | tr '\n' ' ')
    # Seven left, in the order a to h.
    kept=$([ "$order" = "$(echo $order | tr ' ' '\n' | sort | tr '\n' ' ')" ] && echo $order | wc -w)
    if [ $v = new ]; then expect "saved in its own order" "$kept" 7
    else note "old: $order"; fi
done

section "Check Images: a photo cut off in copying and a file that is no picture found and marked"
for v in new old; do
    as_version $v
    d=/tmp/check-images-$v
    mkdir -p $d
    convert -size 600x400 gradient:red-blue $d/a_whole.jpg
    head -c $(( $(stat -c %s $d/a_whole.jpg) * 2 / 3 )) $d/a_whole.jpg >$d/b_cut.jpg
    echo "not a picture" >$d/c_text.png
    config
    start $d
    until_at_rest
    # File → Check Images…, Check, and the window closed when done to see the list.
    menu File "Check Images…" Check; sleep 4
    shot check-window-$v
    key Escape; sleep 1
    shot check-list-$v
    quit
    # The warning sign at the right end of a row of the list: orange (red 240), or the row's own
    # dark grey or selection blue.
    marked() { [ $(red check-list-$v 214 $1) -gt 200 ] && echo marked || echo -; }
    got="$(marked 346) $(marked 428) $(marked 510)"
    if [ $v = new ]; then expect "the cut and the false one marked, the whole one not" "$got" "- marked marked"
    else note "old: $got"; fi
    # The same marks in the grid of thumbnails (Ctrl+I), on each thumbnail's top left.
    if [ $v = new ]; then
        start $d; until_at_rest
        menu File "Check Images…" Check; sleep 4; key Escape; sleep 1
        key ctrl+i; sleep 2
        shot check-grid-$v
        quit
        # Cells of 112: a_whole and b_cut in the first row, c_text below.
        # Orange (240 140 0), told from a red thumbnail by its green.
        cell() {
            set -- $(pixel check-grid-$v $1 $2)
            [ $1 -gt 200 ] && [ $2 -gt 100 ] && [ $2 -lt 180 ] && echo marked || echo -
        }
        expect "the same marks in the grid" "$(cell 19 322) $(cell 131 322) $(cell 19 426)" "- marked marked"
    fi
done

section "Check Images still running when another folder opens: nothing marked there"
for v in new old; do
    as_version $v
    d=/tmp/check-switch-$v
    mkdir -p $d/a $d/b
    convert -size 600x400 gradient:red-blue $d/whole.jpg
    head -c $(( $(stat -c %s $d/whole.jpg) * 2 / 3 )) $d/whole.jpg >$d/cut.jpg
    # Folder a: 20,000 cut photos, checked for some seconds; b: whole ones named as a's last.
    for i in $(seq -w 1 20000); do ln $d/cut.jpg $d/a/n_$i.jpg; done
    for i in 19998 19999 20000; do cp $d/whole.jpg $d/b/n_$i.jpg; done
    config
    start $d/a
    until_at_rest
    menu File "Check Images…" Check; sleep 2
    # The check runs: a's first files, cut, are marked before b opens.
    shot check-switch-a-$v
    remote open $d/b >/dev/null 2>&1
    sleep 15
    shot check-switch-$v
    quit
    marked() { [ $(red $1 214 $2) -gt 200 ] && echo marked || echo -; }
    before="$(marked check-switch-a-$v 510) $(marked check-switch-a-$v 592)"   # below its window
    got="$(marked check-switch-$v 346) $(marked check-switch-$v 428) $(marked check-switch-$v 510)"
    if [ $v = new ]; then
        expect "Check Images marks the cut files of the folder it began in" "$before" "marked marked"
        expect "the new folder's files not marked" "$got" "- - -"
    else note "old: $before, then $got"; fi
done

section "a settings file with a byte that is not UTF-8: a menu toggle saves, and leaves the rest as it was"
d=/tmp/config-latin1
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
for v in new old; do
    as_version $v
    printf 'slideshow_delay=7\nvideo_player=/opt/caf\351/player\n' >$XDG_CONFIG_HOME/glimt/config
    start $d/a.jpg
    sleep 2
    key t; key t          # Thumbnails off and on: each saves the settings
    sleep 1
    quit
    # The toggles' save adds the keys the file lacked (thumbnails=): none when it was refused.
    got="$(grep -c 'delay=7$' $XDG_CONFIG_HOME/glimt/config) $(grep -c '^thumbnails=' $XDG_CONFIG_HOME/glimt/config)"
    if [ $v = new ]; then expect "saved, the own delay kept" "$got" "1 1"
    else note "old: delay=7 lines, thumbnails lines: $got"; fi
done

section "Select by mark: the files with mark 1 selected"
d=/tmp/select-mark
mkdir -p $d
for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
config
start $d/a.png
until_at_rest
key space; key 1; key space; key 1          # mark 1 on b and c
key ctrl+1; sleep 1                          # Select by Mark 1
got=$(remote selection 2>/dev/null | tr '\0' ' ' | sed "s|$d/||g")
quit
expect "b and c selected" "$got" "b.png c.png "

section "Back Up Glimt's Data: settings, marks and collections copied to a dated folder"
for v in new old; do
    as_version $v
    d=/tmp/backup-$v
    mkdir -p $d/to $XDG_DATA_HOME/glimt/collections $XDG_STATE_HOME/glimt
    convert -size 300x200 xc:red $d/a.jpg
    printf '#GQview collection\n"%s/a.jpg"\n' $d >$XDG_DATA_HOME/glimt/collections/Mine.gqv
    printf '0\t4\t%s/a.jpg\n' $d >$MARKS
    config theme=Light
    answer $d/to
    start $d
    sleep 2
    menu File "Back Up Glimt's Data…"; sleep 3
    quit
    b=$(ls -d $d/to/glimt-backup-* 2>/dev/null | head -1)
    got="$(cat "$b/config/config" 2>/dev/null | grep -c theme=Light) $(ls "$b/data/collections" 2>/dev/null) $(cut -f2 "$b"/{data,state}/marks 2>/dev/null)"
    if [ $v = new ]; then expect "the settings, the collection and the stars in the backup" "$got" "1 Mine.gqv 4"
    else note "old: $got"; fi
done

section "glimt --back-up FOLDER: the same backup without a window, a second one beside the first"
for v in new old; do
    as_version $v
    d=/tmp/backup-cli-$v
    mkdir -p $d/to $XDG_DATA_HOME/glimt/collections
    printf '#GQview collection\n"%s/a.jpg"\n' $d >$XDG_DATA_HOME/glimt/collections/Mine.gqv
    config theme=Light
    $BIN --back-up $d/to >$d/out 2>&1; status=$?
    $BIN --back-up $d/to >/dev/null 2>&1
    got="$status $(ls $d/to | wc -l) $(ls $(ls -d $d/to/glimt-backup-* 2>/dev/null | head -1)/data/collections 2>/dev/null)"
    if [ $v = new ]; then expect "two backups, the collection in them" "$got" "0 2 Mine.gqv"
    else note "old: $got $(head -c 60 $d/out)"; fi
done

section "glimt --back-up: a folder that is not there is refused, a running job's log left out"
for v in new old; do
    as_version $v
    d=/tmp/backup-checks-$v
    mkdir -p $d/to $XDG_DATA_HOME/glimt/collections $XDG_STATE_HOME/glimt/renames \
        $XDG_STATE_HOME/glimt/jobs
    printf '#GQview collection\n' >$XDG_DATA_HOME/glimt/collections/Mine.gqv
    printf '/x\0/y\0' >$XDG_STATE_HOME/glimt/renames/plan
    # A job log, as a Rename Many of 0.93 keeps its plan in jobs/.
    printf 'log\n' >$XDG_STATE_HOME/glimt/jobs/backup-check-log
    $BIN --back-up $d/typo >/dev/null 2>&1; missing=$?
    $BIN --back-up $XDG_DATA_HOME/glimt >/dev/null 2>&1; inside=$?
    [ -d $XDG_DATA_HOME/glimt/glimt-backup-* ] && inside="$inside, made"
    $BIN --back-up $d/to >/dev/null 2>&1
    got="$missing $(ls -d $d/typo 2>/dev/null | wc -l) $(ls $d/to/glimt-backup-*/state 2>/dev/null | grep -c 'renames\|jobs')"
    rm -f $XDG_STATE_HOME/glimt/jobs/backup-check-log
    if [ $v = new ]; then expect "refused, nothing made; no plan or job log in the backup" "$got" "1 0 0"
        expect "a backup into Glimt's own folder refused" "$inside" 1
        # The control: the backup that left the plan out was made, with the collection in it.
        expect "the backup made (the control)" \
            "$(ls $d/to/glimt-backup-*/data/collections 2>/dev/null)" Mine.gqv
    else note "old: $got"; fi
done

section "Faster without a lock: the delay saved (so the two checks below test something)"
d=/tmp/faster-saved
mkdir -p $d
for f in a b; do convert -size 64x64 xc:red $d/$f.png; done
config slideshow_delay=5
start $d
sleep 2
key ctrl+equal; sleep 1
quit
expect "the delay changed" "$(grep -c 'delay=5$' $XDG_CONFIG_HOME/glimt/config)" 0

section "a kiosk: a visitor's keys change no saved setting"
for v in new old; do
    as_version $v
    d=/tmp/kiosk-keys-$v
    mkdir -p $d
    for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
    config slideshow_delay=5
    start --kiosk $d
    until_at_rest
    # The control: End, which a kiosk allows, reaches it. A settings file the keys never
    # reached would also be as it was.
    key End; arrived=$(remote current 2>/dev/null | tr -d '\0')
    key ctrl+equal; key r; key i; sleep 1    # faster, random order, overlay
    timeout 30 $BIN --remote-all quit >/dev/null 2>&1; sleep 1
    quit
    got=$(grep -c 'delay=5$' $XDG_CONFIG_HOME/glimt/config)
    if [ $v = new ]; then expect "a key reaches the kiosk (the control)" "$arrived" $d/c.png
        expect "the delay as it was" "$got" 1
    else note "old: $(grep -E '^(delay|random|overlay)=' $XDG_CONFIG_HOME/glimt/config | tr '\n' ' ')"; fi
done

section "a kiosk without a runtime folder: told, and Ctrl+Q is its way out; with one, Ctrl+Q is refused"
d=/tmp/kiosk-way-out
mkdir -p $d
convert -size 64x64 xc:red $d/a.png
config
runtime=$XDG_RUNTIME_DIR
unset XDG_RUNTIME_DIR
start --kiosk $d
sleep 2
key ctrl+q; until_ok "! kill -0 $GPID" 2
ended=$(kill -0 $GPID 2>/dev/null && echo running || echo ended)
told=$(grep -c 'XDG_RUNTIME_DIR' /tmp/glimt.err)
quit
export XDG_RUNTIME_DIR=$runtime
expect "told, and ended by Ctrl+Q" "$told $ended" "1 ended"
# With remote control, the kiosk stays, and settings off do not turn it off.
config remote_control=false
start --kiosk $d
sleep 2
key ctrl+q; sleep 2
stays=$(kill -0 $GPID 2>/dev/null && echo running || echo ended)
timeout 30 $BIN --remote-all quit >/dev/null 2>&1; until_ok "! kill -0 $GPID" 2
left=$(kill -0 $GPID 2>/dev/null && echo running || echo ended)
quit
expect "Ctrl+Q refused, --remote quit taken (the control)" "$stays $left" "running ended"

section "Edit → Tools from the menu: the tool runs on the shown file, Glimt answering meanwhile"
d=/tmp/tool-menu
mkdir -p $d $XDG_DATA_HOME/glimt/tools
convert -size 64x64 xc:red $d/a.png
# The tool stays, as an editor would.
printf '#!/bin/sh\necho "$@" >>%s/ran\nsleep 20\n' $d >/tmp/stub/stamp; chmod +x /tmp/stub/stamp
printf '[Desktop Entry]\nName=Stamp\nExec=stamp %%f\n' >$XDG_DATA_HOME/glimt/tools/stamp.desktop
config
start $d/a.png; until_at_rest
menu Edit Tools; sleep 1
shot tools-menu
menu Stamp; until_ok "[ -s $d/ran ]" 2
ran=$(cat $d/ran 2>/dev/null)
answer=$(remote current 2>/dev/null | tr -d '\0')
# Still running, it has Stop in the menu, which ends it with its sleep.
menu Edit Tools "Stop Stamp"
until_ok "! pgrep -f /tmp/stub/stamp" 5
left=$(pgrep -f /tmp/stub/stamp >/dev/null && echo running || echo ended)
quit
expect "the tool ran on a.png, and --remote current answered meanwhile" "$ran $answer" "$d/a.png $d/a.png"
expect "Stop Stamp in Edit → Tools ended the tool" "$left" "ended"

section "a tool with MimeType=: given only the selected files of its types"
for v in new old; do
    as_version $v
    d=/tmp/tool-types-$v
    mkdir -p $d $XDG_DATA_HOME/glimt/tools
    convert -size 64x64 xc:red $d/a.png
    convert -size 64x64 xc:red $d/b.jpg
    printf '#!/bin/sh\necho "$@" >>%s/ran\n' $d >/tmp/stub/pngonly; chmod +x /tmp/stub/pngonly
    printf '[Desktop Entry]\nName=PngOnly\nExec=pngonly %%F\nMimeType=image/png;\n' \
        >$XDG_DATA_HOME/glimt/tools/pngonly.desktop
    config
    start $d/a.png; sleep 2
    remote select $d/a.png $d/b.jpg >/dev/null 2>&1
    menu Edit Tools PngOnly; until_ok "[ -s $d/ran ]" 2
    quit
    rm -f $XDG_DATA_HOME/glimt/tools/pngonly.desktop
    got=$(sed "s|$d/||g" $d/ran 2>/dev/null)
    if [ $v = new ]; then expect "the tool ran on a.png only" "$got" "a.png"
    else note "old: $got"; fi
done

section "zoom and fit keys, the wheel and a drag: 1:1 (z), fit (x), the width (h), the height (w), + and -"
d=/tmp/zoom-keys
mkdir -p $d
convert -size 400x300 xc:blue -fill red -draw 'rectangle 100,75 300,225' $d/a.png
config wheel_zoom=true
start $d/a.png; sleep 2
# Fitted, the image is 964 wide from x=278, its red middle from 519. Probes at y=410: x=260
# (left of the fitted image), 470 (blue when fitted, and with the width filled) and 600 (red
# when fitted).
probe() { shot $1; echo "$(colour $1 260 410) $(colour $1 470 410) $(colour $1 600 410)"; }
key z; z=$(probe zoom-z)                       # 400x300 at the centre: 560-960, red 660-860
key x; x=$(probe zoom-x)
key h; h=$(probe zoom-h)                       # 1040 wide from 240, red from 520
key w; w=$(probe zoom-w)                       # the height: as fitted
key equal; key equal; in=$(probe zoom-in)      # 1.56 times: red from 383
key minus; key minus; out=$(probe zoom-out)    # fitted again
key equal; key equal
xdotool mousemove 900 410 mousedown 1; sleep 0.3; xdotool mousemove 950 410; sleep 0.3
xdotool mousemove 1050 410; sleep 0.3; xdotool mouseup 1; sleep 1
drag=$(probe zoom-drag)                        # 150 to the right: red from 533
key x; xdotool mousemove 760 410 click 4 click 4; sleep 1
wheel=$(probe zoom-wheel)                      # two notches in at the centre: about 1.6 times
quit
expect "z: the image at its size" "$z" "other other blue"
expect "x: fitted" "$x" "other blue red"
expect "h: the width filled" "$h" "blue blue red"
expect "w: the height, as fitted" "$w" "other blue red"
expect "+ twice: zoomed in" "$in" "blue red red"
expect "- twice: fitted again" "$out" "other blue red"
expect "dragged to the right: blue where red was" "$drag" "blue blue red"
expect "the wheel zooms in" "$wheel" "blue red red"

section "several folders on the command line: one list, each image with its folder"
d=/tmp/two-folders
mkdir -p $d/one $d/two
convert -size 64x64 xc:red $d/one/a.png
convert -size 64x64 xc:blue $d/two/b.png
config
start $d/one $d/two; until_at_rest
key ctrl+a
listed=$(remote selection 2>/dev/null | tr '\0' '\n' | sed "s|$d/||" | sort | tr '\n' ' ')
quit
expect "both folders' images in one list" "$listed" "one/a.png two/b.png "

section "Open Folder Recursive: the folder with its subfolders, and Include Subfolders on"
d=/tmp/open-recursive
mkdir -p $d/tree/sub/deep $d/start
convert -size 64x64 xc:red $d/tree/a.png
convert -size 64x64 xc:blue $d/tree/sub/b.png
convert -size 64x64 xc:lime $d/tree/sub/deep/c.png
convert -size 64x64 xc:yellow $d/start/s.png
answer $d/tree
config
start $d/start; sleep 2
# The chooser's answer opens the tree, and then it is read.
menu File "Open Folder Recursive…"; until_current $d/tree/a.png; until_at_rest
key ctrl+a
listed=$(remote selection 2>/dev/null | tr '\0' '\n' | sed "s|$d/tree/||" | sort | tr '\n' ' ')
quit
expect "the tree's three images" "$listed" "a.png sub/b.png sub/deep/c.png "
# It is View → Include Subfolders This Session's choice, so the setting is not saved.
expect "Include Subfolders not saved in the settings" "$(grep -c '^include_subfolders=true$' $XDG_CONFIG_HOME/glimt/config)" 0

section "New Folder (Ctrl+F): made in the folder shown"
d=/tmp/new-folder
mkdir -p $d
convert -size 64x64 xc:red $d/a.png
config
start $d; sleep 2
key ctrl+f; until_drawn "OK (Enter)"; xdotool type holiday; key Return; sleep 1
quit
expect "the folder is there" "$([ -d $d/holiday ] && echo yes)" yes

section "Up and Home in the toolbar: the parent folder, then the home folder"
d=/tmp/up-home
mkdir -p $d/sub
convert -size 64x64 xc:red $d/sub/a.png
convert -size 64x64 xc:blue $d/b.png
convert -size 64x64 xc:lime $HOME/h.png
config
start $d/sub/a.png; sleep 2
click 99 35 2                                          # Up
up=$(remote current 2>/dev/null | tr -d '\0')
click 137 35 2                                         # Home
home=$(remote current 2>/dev/null | tr -d '\0')
quit
expect "Up shows the parent's image, Home the home folder's" "$up $home" "$d/b.png $HOME/h.png"

section "one row at the top: every menu behind one button, and Glimt's own title bar closes the window"
d=/tmp/header-bar
mkdir -p $d
convert -size 300x200 xc:red $d/a.png
# The desktop's frame as Glimt asks for it: the third number is 0 for none.
frame() { xprop -id $WIN _MOTIF_WM_HINTS | sed 's/.*= //' | cut -d, -f3 | tr -d ' '; }
config compact_menu=true own_title_bar=true
start $d/a.png
expect "no title bar asked of the desktop" "$(frame)" 0x0
expect_empty "no File in the bar before the button is clicked" "$(where File)"
menu Menu File
until_drawn "Open File…" && pass "File under the button" || fail "File under the button"
key Escape; key Escape
key ctrl+h; until_ok '[ "$(frame)" = 0x1 ]' 5
expect "the desktop's title bar while the file list is hidden" "$(frame)" 0x1
key ctrl+h; until_ok '[ "$(frame)" = 0x0 ]' 5
expect "and not when it is shown again" "$(frame)" 0x0
click_text 1 "Close Window"
until_ok "! kill -0 $GPID" 10 && pass "its own button closes the window" || fail "its own button closes the window"
quit

section "Mirror, Flip and Rotate 180 as shown: the quarters of the image change places"
d=/tmp/turns-shown
mkdir -p $d
convert -size 200x150 xc:red -size 200x150 xc:blue +append \
    \( -size 200x150 xc:lime -size 200x150 xc:yellow +append \) -append $d/a.png
config
start $d/a.png; sleep 2
# Fitted, the image spans x 278-1242 and y 50-772: the top left and bottom right quarters.
corners() { shot $1; echo "$(colour $1 400 150) $(colour $1 1100 650)"; }
plain=$(corners turns-plain)
key shift+m; mirrored=$(corners turns-mirror); key shift+m
key shift+f; flipped=$(corners turns-flip); key shift+f
key shift+r; turned=$(corners turns-180)
quit
expect "as it is: red top left, yellow bottom right" "$plain" "red yellow"
expect "Mirror: blue top left, green bottom right" "$mirrored" "blue green"
expect "Flip: green top left, blue bottom right" "$flipped" "green blue"
expect "Rotate 180: yellow top left, red bottom right" "$turned" "yellow red"

section "Play Video (Enter) runs the player set in Preferences with the file"
d=/tmp/play-video
mkdir -p $d
ffmpeg -v error -f lavfi -i color=c=blue:s=320x240:d=0.2 -pix_fmt yuv420p $d/v.mp4
printf '#!/bin/sh\necho "$@" >>%s/ran\n' $d >/tmp/stub/player; chmod +x /tmp/stub/player
config video_player=/tmp/stub/player
start $d/v.mp4; sleep 2
key Return; until_ok "[ -s $d/ran ]" 2
quit
expect "the player got the video" "$(cat $d/ran 2>/dev/null)" "$d/v.mp4"

section "Save This Frame and Export Frames of an animation, from the File menu"
d=/tmp/frames
mkdir -p $d/out
convert -size 400x300 xc:red $d/a.png
convert -size 400x300 xc:blue $d/b.png
convert -delay 50 $d/a.png $d/b.png $d/anim.gif
config
start $d/anim.gif; sleep 2
answer $d/frame.png
menu File "Save This Frame…"; until_file $d/frame.png 3
answer $d/out
menu File "Export Frames…"; until_ok "[ \$(find $d/out -name '*.png' | wc -l) = 2 ]" 3
quit
expect "the frame saved as PNG, 400x300" "$(identify -format '%wx%h' $d/frame.png 2>/dev/null)" 400x300
expect "both frames exported into a new folder" "$(find $d/out -name '*.png' | wc -l | tr -d ' ')" 2

section "the histogram (K, J) draws over the image, and goes away again"
d=/tmp/histogram-keys
mkdir -p $d
convert -size 400x300 gradient:red-blue $d/a.png
config
start $d/a.png; sleep 2
area() { shot $1; convert /t/out/$1.png -crop 1000x700+260+60 +repage rgb:- | md5sum; }
base=$(area hist-off); key k; rgb=$(area hist-rgb); key j; log=$(area hist-log)
key k; bright=$(area hist-bright); key k; off=$(area hist-off2)
quit
differ "K: the RGB histogram shows" "$base" "$rgb"
differ "J: the logarithmic one differs" "$rgb" "$log"
differ "K: brightness differs from RGB" "$log" "$bright"
expect "K: off again, the image as before" "$off" "$base"

section "full screen info (I): shown in full screen, and hidden by I"
d=/tmp/overlay-key
mkdir -p $d
convert -size 400x300 xc:blue $d/a.png
config
start $d/a.png; sleep 2
key f; sleep 2
corner() { shot $1; convert /t/out/$1.png -crop 500x240+0+0 +repage rgb:- | md5sum; }
on=$(corner osd-on); key i; off=$(corner osd-off); key i; again=$(corner osd-on2)
key Escape
quit
differ "I hides the info" "$on" "$off"
expect "I shows it again" "$again" "$on"

section "Compare (E) and the layouts (L, U, Y, Alt+arrow): the next image beside, below, in a pane"
d=/tmp/layout-keys
mkdir -p $d
convert -size 400x300 xc:red $d/a.png
convert -size 400x300 xc:blue $d/b.png
config
start $d/a.png; sleep 2
# Probes: the left and right halves (y=300), and the top and bottom halves (x=700), where a
# pane's fitted image lies in each layout; a pane edge is never probed.
probe() { shot $1; echo "$(colour $1 500 300) $(colour $1 1020 300) $(colour $1 700 230) $(colour $1 700 590)"; }
key e; sleep 1; compare=$(probe compare-on); key e; sleep 1; alone=$(probe compare-off)
key l; sleep 1; two=$(probe layout-2x1)
key l; sleep 1; above=$(probe layout-1x2)
key l; sleep 1; four=$(probe layout-2x2)
key y; sleep 1; one=$(probe layout-1)
key u; sleep 1; up=$(probe layout-u)
key l; key l; sleep 1                                   # 2x2, then back to 2x1
key alt+Right; sleep 1                                  # the right pane's image shown
pane=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
quit
expect "E: a left, b right" "$compare" "red blue red red"
expect "E again: a alone" "$alone" "red red red red"
expect "L: two side by side" "$two" "red blue red red"
expect "L: two above each other" "$above" "other other red blue"
expect "L: four, a top left and b top right" "$(echo $four | cut -d' ' -f1-2)" "red blue"
expect "Y: one image" "$one" "red red red red"
expect "U: two above each other" "$up" "other other red blue"
expect "Alt+Right shows the right pane's image" "$pane" "b.png"

section "Compare (E): a click on the right half shows the compared image there"
d=/tmp/compare-click
mkdir -p $d
convert -size 400x300 xc:red $d/a.png
convert -size 400x300 xc:blue $d/b.png
for v in new old; do
    as_version $v
    config
    start $d/a.png; until_at_rest
    key e; sleep 1
    click 1020 300                                      # the right half, which shows b
    got=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    quit
    if [ $v = new ]; then expect "the click shows the compared b.png" "$got" "b.png"
    else note "old: a click on the compared half shows $got"; fi
done

section "Preferences → Keyboard shortcuts: Change gives the action the next key"
d=/tmp/key-capture
mkdir -p $d
convert -size 64x64 xc:red $d/a.png
config
start $d/a.png; sleep 2
key ctrl+o; until_drawn "Keyboard shortcuts"
xdotool mousemove 240 300 click 5 click 5 click 5; sleep 1   # down to the Keyboard section
menu "Keyboard shortcuts"; sleep 1
shot key-capture-table
menu "Change Auto Rotate Using EXIF"; key F9; sleep 1
key Escape; sleep 1
quit
expect "the own key in the settings" "$(grep -c 'AutoRotate=F9' $XDG_CONFIG_HOME/glimt/config)" 1

section "the Help windows: Help Manual (F1), Keyboard Shortcuts, Keyboard Map and About open"
d=/tmp/help-windows
mkdir -p $d
convert -size 64x64 xc:red $d/a.png
config
start $d/a.png; sleep 2
# The help windows open, each by the title it is noted by. A menu left open, or another help
# window, would note one of the other titles too, so each check wants its own title alone.
open_help() {
    local title
    for title in "Help Manual" "Keyboard Shortcuts" "Keyboard Map" "About Glimt"; do
        [ -n "$(where "$title")" ] && printf '%s;' "$title"
    done
}
base=$(open_help)
key F1; sleep 2; manual=$(open_help); shot help-manual; key Escape; sleep 1
menu Help "Keyboard Shortcuts"; sleep 2; keys=$(open_help); shot help-keys; key Escape; sleep 1
menu Help "Keyboard Map"; sleep 2; map=$(open_help); shot help-map; key Escape; sleep 1
menu Help "About Glimt"; sleep 2; about=$(open_help); shot help-about
quit
expect_empty "no help window at the start" "$base"
expect "F1 opens the manual, alone" "$manual" "Help Manual;"
expect "Keyboard Shortcuts opens, alone" "$keys" "Keyboard Shortcuts;"
expect "Keyboard Map opens, alone" "$map" "Keyboard Map;"
expect "About opens, alone" "$about" "About Glimt;"

section "Open With: the default application and one from the Open With list, both through gio"
d=/tmp/open-with
mkdir -p $d $XDG_DATA_HOME/applications
convert -size 64x64 xc:red $d/a.png
printf '[Desktop Entry]\nName=Stamp\nExec=true %%f\n' >$XDG_DATA_HOME/applications/stamp.desktop
# A stand-in gio: the type and its applications answered, open and launch written down.
cat >/tmp/stub/gio <<STUB
#!/bin/sh
case "\$1" in
  info) echo "  standard::content-type: image/png" ;;
  mime) printf 'Registered applications:\n\tstamp.desktop\n' ;;
  *) echo "\$*" >>$d/ran ;;
esac
STUB
chmod +x /tmp/stub/gio
config
start $d/a.png; sleep 2
menu File "Open With Default App"; sleep 2
menu File "Open With"; sleep 3                         # the list, from gio
shot open-with
menu Stamp; sleep 2
quit
expect "gio open, then gio launch of the chosen application" "$(cat $d/ran 2>/dev/null | tr '\n' ' ')" \
    "open $d/a.png launch $XDG_DATA_HOME/applications/stamp.desktop $d/a.png "

section "Copy Image copies the image as shown: turned by hand"
for v in new old; do
    as_version $v
    d=/tmp/clipboard-turned-$v
    mkdir -p $d
    convert -size 64x48 xc:red $d/a.png
    config
    start $d/a.png; sleep 2
    key bracketright; sleep 1        # turned a quarter clockwise, not saved
    if [ $v = new ]; then menu Edit "Copy Image to Clipboard"
    else menu Select "Copy Image to Clipboard"; fi   # 0.79 had it in the Select menu
    sleep 3
    size=$(xclip -o -selection clipboard -t image/png 2>/dev/null | identify -format '%wx%h' - 2>/dev/null)
    quit
    if [ $v = new ]; then expect "the turned image, 48x64" "$size" 48x64
    else note "old: $size"; fi
done

section "the clipboard: Copy Path and Copy Files from the Select menu, Copy Image from Edit, read back with xclip"
d=/tmp/clipboard
mkdir -p $d
convert -size 64x48 xc:red $d/a.png
config
start $d/a.png; sleep 2
menu Select "Copy Path to Clipboard"; sleep 1
path=$(xclip -o -selection clipboard 2>/dev/null)
menu Edit "Copy Image to Clipboard"
until_ok "xclip -o -selection clipboard -t image/png | identify -" 3
size=$(xclip -o -selection clipboard -t image/png 2>/dev/null | identify -format '%wx%h' - 2>/dev/null)
menu Select "Copy Files to Clipboard"; sleep 1
files=$(xclip -o -selection clipboard -t text/uri-list 2>/dev/null | tr -d '\r' | grep -c "file://$d/a.png")
quit
expect "the path, quoted" "$path" "\"$d/a.png\""
expect "the image, 64x48 as PNG" "$size" 64x48
expect "the file as a URI" "$files" 1

section "the interface in Norwegian in a real window: LANG changes the menu bar, the language setting rules"
d=/tmp/norsk
mkdir -p $d
convert -size 64x64 xc:red $d/a.png
bar() { convert /t/out/$1.png -crop 300x22+0+0 rgb:- | md5sum; }
config
start $d/a.png; sleep 2; shot lang-en; quit
export LANG=nb_NO.UTF-8
start $d/a.png; sleep 2; shot lang-nb; quit
config language=en
start $d/a.png; sleep 2; shot lang-en-set; quit
unset LANG
differ "LANG=nb_NO: another menu bar" "$(bar lang-en)" "$(bar lang-nb)"
expect "language=en: the English menu bar again" "$(bar lang-en-set)" "$(bar lang-en)"

section "--lock-settings, then New Window: the new window is locked too"
for v in new old; do
    as_version $v
    d=/tmp/lock-new-window-$v
    mkdir -p $d
    for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
    config slideshow_delay=5
    start --lock-settings $d
    sleep 2
    key ctrl+n; sleep 3                   # a new window: Faster pressed there
    other=$(xdotool search --name Glimt 2>/dev/null | grep -vx "$WIN" | tail -1)
    [ $v = new ] && expect "a second window opened" "$([ -n "$other" ] && echo yes)" yes
    # The control: End reaches the new window, whose title then names c.png, not the first one.
    xdotool windowfocus $other key End 2>/dev/null; sleep 1
    arrived="$(xdotool getwindowname $WIN 2>/dev/null) | $(xdotool getwindowname $other 2>/dev/null)"
    xdotool windowfocus $other key ctrl+equal 2>/dev/null; sleep 1
    timeout 30 $BIN --remote-all quit >/dev/null 2>&1; sleep 1
    quit
    got=$(grep -c 'delay=5$' $XDG_CONFIG_HOME/glimt/config)
    if [ $v = new ]; then expect "a key reaches the second window (the control)" "$arrived" "a.png - Glimt | c.png - Glimt"
        expect "the delay as it was" "$got" 1
    else note "old: $(grep '^delay=' $XDG_CONFIG_HOME/glimt/config)"; fi
done

section "the keyboard focus shown: Tab to a toolbar button, a ring in the accent colour"
d=/tmp/focus
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
for v in new old; do
    as_version $v
    config
    start $d
    sleep 2
    key Tab; key Tab; sleep 1
    shot focus-tab-$v
    menu Up; sleep 1        # a click on a button: the ring goes
    shot focus-click-$v
    quit
done
as_version new
# The left edge of the ring around Go, the second Tab stop: the accent (blue, 53 132 228) after
# Tab, the menu bar's dark grey after a click.
ring() {
    for x in 40 41; do
        set -- $1 $(pixel $1 $x 11)
        [ $2 -lt 100 ] && [ $4 -gt 180 ] && { echo ring; return; }
        set -- $1
    done
    echo -
}
expect "Tab shows where the focus is" "$(ring focus-tab-new)" ring
expect "a click takes the ring away" "$(ring focus-click-new)" -
note "old: $(ring focus-tab-old)"

section "view filters: Shift+G shows a red image grey, then inverted, and the filter is kept"
d=/tmp/filters
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
for v in new old; do
    as_version $v
    config
    start $d
    sleep 2
    key shift+g; sleep 2
    shot filter-grey-$v
    key shift+g; sleep 2
    shot filter-invert-$v
    quit
    [ $v = new ] && kept=$(grep -c '^view_filter=inverted$' $XDG_CONFIG_HOME/glimt/config)
done
as_version new
# Red through Rec. 709 greyscale is 53 53 53; inverted it is cyan.
filtered() {
    set -- $(pixel $1 760 412)
    if [ $1 -gt 40 ] && [ $1 -lt 70 ] && [ $1 = $2 ] && [ $2 = $3 ]; then echo grey
    elif [ $1 -lt 30 ] && [ $2 -gt 220 ] && [ $3 -gt 220 ]; then echo cyan
    else echo "$*"; fi
}
expect "greyscale" "$(filtered filter-grey-new)" grey
expect "inverted" "$(filtered filter-invert-new)" cyan
expect "the filter kept in the settings" "$kept" 1
note "old: $(filtered filter-grey-old)"

section "Tab to a menu, then a click on that same menu: the shortcuts work again"
for v in new old; do
    as_version $v
    d=/tmp/focus-click-$v
    mkdir -p $d
    for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
    config
    start $d
    until_at_rest
    key Tab; key Tab; sleep 0.5         # Go, the second Tab stop
    click 52 11; click 52 11            # Go opened and closed by clicks
    key End; sleep 1
    got=$(remote current 2>/dev/null | tr -d '\0' | sed "s|$d/||")
    quit
    if [ $v = new ]; then expect "End shows the last image" "$got" "c.png"
    else note "old: $got"; fi
done

section "the projector shows the frame of an animation stepped to"
for v in new old; do
    as_version $v
    d=/tmp/projector-frame-$v
    mkdir -p $d
    # Red for 20 s, then blue: stepped to, the blue frame is shown at once.
    convert -delay 2000 -size 300x200 xc:red xc:blue $d/a.gif
    config
    start $d/a.gif
    sleep 2
    menu Window Projector; sleep 1
    key ctrl+Next; sleep 1             # the next frame: blue
    p=$(xdotool search --name "Glimt Projector" 2>/dev/null | head -1)
    # `key` raised the main window over the projector, and the shot takes what is on top.
    [ -n "$p" ] && xdotool windowraise $p 2>/dev/null; sleep 1
    [ -n "$p" ] && import -window $p /t/out/projector-frame-$v.png
    quit
    if [ $v = new ]; then expect "the blue frame on the projector" "$(colour projector-frame-new 480 300)" blue
    else note "old: $(colour projector-frame-old 480 300 2>/dev/null)"; fi
done

section "a projector larger than the main view: the image sharp there"
d=/tmp/projector-sharp
mkdir -p $d
# Stripes 4 pixels wide: kept at the projector's scale, grey at the main view's.
convert -size 3200x2000 xc: -fx 'i%8<4' $d/a.png
convert $d/a.png -resize 50% $d/half.png
for v in new old; do
    as_version $v
    config
    start $d/a.png
    sleep 2
    menu Window Projector; sleep 1
    p=$(xdotool search --name "Glimt Projector" 2>/dev/null | head -1)
    # As full screen on a large screen; Xvfb has no window manager to make it so.
    xdotool windowsize $p 1600 1000 2>/dev/null; sleep 4
    rm -f /t/out/projector-sharp-$v.png
    [ -n "$p" ] && import -window $p /t/out/projector-sharp-$v.png
    quit
    # How far from the picture at the projector's scale (0.5 exactly): RMSE in tenths of a
    # percent; decoded for the main view and stretched, it is blurred and off by more. No
    # number (no projector, no shot) leaves it empty, which fails.
    eval "off_$v=$(compare -metric RMSE /t/out/projector-sharp-$v.png $d/half.png null: 2>&1 \
        | grep -o '([0-9.e+-]*)' | tr -d '()' | awk '{print int($1 * 1000)}')"
done
as_version new
expect "the stripes as they are on the projector" "$([ ${off_new:-999} -le 50 ] && echo yes)" yes
note "off by (tenths of a percent): new $off_new, old $off_old"

section "the keyword tree: a box sets the keyword, with its place in the tree"
d=/tmp/keywords
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
printf 'Animals\nPlaces|Norway|Oslo\n' >$XDG_CONFIG_HOME/glimt/keywords
config info_panel=true
start $d
sleep 2
# Frames drawn as the pointer moves: a panel that grows with each moves the boxes away.
# The tree's boxes are below Keywords, Comment, Alt text and Extended description.
for x in $(seq 1100 4 1240); do xdotool mousemove $x 500; done
sleep 1
shot keywords-before
# The Animals box: on, then off again.
menu Animals; sleep 2
shot keywords-on
on=$(cat $d/a.jpg.xmp 2>/dev/null | grep -c '<rdf:li>Animals</rdf:li>')
menu Animals; sleep 2
off=$(cat $d/a.jpg.xmp 2>/dev/null | grep -c '<rdf:li>Animals</rdf:li>')
quit
expect "a box sets the keyword and its tree path" "$on" 2
expect "a box clears them again" "$off" 0

section "two windows writing one sidecar at once: each waits for the other, both changes kept"
for v in new old; do
    as_version $v
    d=/tmp/sidecar-two-$v
    mkdir -p $d
    convert -size 300x200 xc:red $d/a.jpg
    printf 'Animals\nPlaces|Norway|Oslo\n' >$XDG_CONFIG_HOME/glimt/keywords
    config info_panel=true xmp_stars=true
    # Every sidecar lock held from outside, as by another window in the middle of its write.
    rm -f /tmp/locks-held
    python3 -c "
import fcntl, os, time
d = os.environ['XDG_RUNTIME_DIR'] + '/glimt/sidecar-locks'
os.makedirs(d, mode=0o700, exist_ok=True)
held = [open(f'{d}/{i}', 'w') for i in range(64)]
for f in held:
    fcntl.flock(f, fcntl.LOCK_EX)
open('/tmp/locks-held', 'w').close()
time.sleep(20)" &
    locker=$!
    until_file /tmp/locks-held 30 || never_came "the sidecar locks held from outside"
    start $d/a.jpg
    first=$GPID first_win=$WIN
    sleep 2
    start $d/a.jpg                   # the second window, on top
    sleep 2
    for x in $(seq 1100 4 1240); do xdotool mousemove $x 500; done
    sleep 1
    menu Animals; sleep 2            # the second window: the Animals keyword
    # The first window is raised before its key, as a window manager raises the window it
    # focuses. Xvfb has none, and eframe runs no frame for a covered window, so the key waited
    # unread. Since 0.76.0 the window takes --remote quit while covered, so the key was lost.
    xdotool windowraise $first_win
    WIN=$first_win; key alt+3; sleep 2   # the first window: three stars
    during=$(cat $d/a.jpg.xmp 2>/dev/null | wc -c)
    wait $locker
    sleep 3
    quit
    kill $first 2>/dev/null; wait $first 2>/dev/null
    stars=$(grep -c 'Rating="3"\|Rating>3<' $d/a.jpg.xmp 2>/dev/null)
    animals=$(grep -c '<rdf:li>Animals</rdf:li>' $d/a.jpg.xmp 2>/dev/null)
    if [ $v = new ]; then
        expect "nothing written while another holds the sidecar's lock" "$during" 0
        expect "the stars and the keyword both in the sidecar" "$stars $animals" "1 2"
    else note "old: $during bytes written meanwhile; stars ${stars:-0}, keyword ${animals:-0}"; fi
done

section "the keyword tree: removing an inner level takes the levels below it"
d=/tmp/keywords-remove
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
for v in new old; do
    as_version $v
    printf 'Animals\nPlaces|Norway|Oslo\n' >$XDG_CONFIG_HOME/glimt/keywords
    config info_panel=true
    start $d
    sleep 2
    for x in $(seq 1100 4 1240); do xdotool mousemove $x 500; done
    sleep 1
    # Right-click Places, which holds only Norway|Oslo, and Remove from the tree in its menu.
    rclick Places; sleep 1
    shot keywords-remove-menu-$v
    menu "Remove from the tree"; sleep 2
    shot keywords-remove-$v
    quit
    left=$(tr '\n' ' ' <$XDG_CONFIG_HOME/glimt/keywords | sed 's/ $//')
    if [ $v = new ]; then expect "removing Places takes Norway and Oslo with it" "$left" Animals
    else note "old, left in the tree: $left"; fi
done

section "the keyword tree under --lock-settings: removed for the session, the file left as it was"
d=/tmp/keywords-locked
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
for v in new old; do
    as_version $v
    printf 'Animals\nPlaces|Norway|Oslo\n' >$XDG_CONFIG_HOME/glimt/keywords
    config info_panel=true
    start --lock-settings $d
    sleep 2
    for x in $(seq 1100 4 1240); do xdotool mousemove $x 500; done
    sleep 1
    rclick Places; sleep 1
    menu "Remove from the tree"; sleep 2
    quit
    left=$(tr '\n' ' ' <$XDG_CONFIG_HOME/glimt/keywords | sed 's/ $//')
    if [ $v = new ]; then expect "the tree file as it was" "$left" "Animals Places|Norway|Oslo"
    else note "old, left in the tree: $left"; fi
done

section "a Lightroom catalog: its collection, keyword tree, stars and image keywords imported"
d=/tmp/lr
mkdir -p $d/photos/2024
convert -size 300x200 xc:red $d/photos/2024/a.jpg
convert -size 300x200 xc:blue $d/photos/2024/b.jpg
# The tables and columns Glimt reads, as Lightroom Classic has them.
sqlite3 $d/Catalog.lrcat <<SQL
CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, absolutePath);
CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, rootFolder, pathFromRoot);
CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, folder, baseName, extension);
CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, rootFile, rating);
CREATE TABLE AgLibraryCollection (id_local INTEGER PRIMARY KEY, creationId, name, parent);
CREATE TABLE AgLibraryCollectionImage (id_local INTEGER PRIMARY KEY, collection, image);
CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, name, parent);
CREATE TABLE AgLibraryKeywordImage (id_local INTEGER PRIMARY KEY, image, tag);
INSERT INTO AgLibraryRootFolder VALUES (1, '$d/photos/');
INSERT INTO AgLibraryFolder VALUES (2, 1, '2024/');
INSERT INTO AgLibraryFile VALUES (3, 2, 'a', 'jpg'), (4, 2, 'b', 'jpg');
INSERT INTO Adobe_images VALUES (5, 3, 4.0), (6, 4, 3);
INSERT INTO AgLibraryCollection VALUES (7, 'com.adobe.ag.library.group', 'Travel', NULL),
    (8, 'com.adobe.ag.library.collection', 'Norway', 7);
INSERT INTO AgLibraryCollectionImage VALUES (9, 8, 5), (10, 8, 6);
INSERT INTO AgLibraryKeyword VALUES (11, NULL, NULL), (12, 'Places', 11), (13, 'Oslo', 12);
INSERT INTO AgLibraryKeywordImage VALUES (14, 6, 13);
SQL
# There already: the collection with one of the images, and other stars on that image.
mkdir -p $XDG_DATA_HOME/glimt/collections $XDG_STATE_HOME/glimt
printf '#GQview collection\n"%s"\n' $d/photos/2024/a.jpg \
    >"$XDG_DATA_HOME/glimt/collections/Travel - Norway.gqv"
printf '0\t2\t%s\n' $d/photos/2024/a.jpg >$MARKS
config xmp_stars=true
start $d/photos/2024
sleep 2
answer $d/Catalog.lrcat
menu File "Import Lightroom Catalog…"; until_drawn "Next" 30
shot lightroom-dialog
menu Next; until_drawn "Import" 30
shot lightroom-plan
menu Import; until_at_rest   # keeping Glimt's stars, with the images' keywords
shot lightroom-done
quit
coll="$XDG_DATA_HOME/glimt/collections/Travel - Norway.gqv"
expect "the collection that was there gets the image it lacked, the other once" \
    "$(grep -c "^\"$d/photos/2024/[ab].jpg\"$" "$coll" 2>/dev/null)" 2
expect "the keyword under its parent" "$(grep -cx 'Places|Oslo' $XDG_CONFIG_HOME/glimt/keywords)" 1
stars=$(sort $MARKS | cut -f2 | tr '\n' ' ')
expect "Glimt's stars kept, the new ones taken" "$stars" "2 3 "
expect "the new stars in XMP too" "$(grep -c 'xmp:Rating="3"' $d/photos/2024/b.jpg.xmp)" 1
expect "the image's keyword in its sidecar, with its place in the tree" \
    "$(grep -c '<rdf:li>Oslo</rdf:li>\|<rdf:li>Places|Oslo</rdf:li>' $d/photos/2024/b.jpg.xmp)" 2

section "a plain list (.m3u) is never renamed or trashed from the menu"
# Rename and Move Collection to Trash have no key, and Preferences offers none for them (they are
# not in SHORTCUTS): the menu is the only way to them.
for v in new old; do
    as_version $v
    # In the home folder, where gio has a trash.
    d=$HOME/list-kept-$v
    mkdir -p $d
    convert -size 300x200 xc:red $d/a.jpg
    printf '#EXTM3U\na.jpg\n' >$d/show.m3u
    config
    start $d/show.m3u
    sleep 2
    # Neither is in the File menu for a plain list. Open File is there, so the menu is open.
    menu File
    opened=$(where "Open File…" | grep -c .)
    absent="$(where "Move Collection to Trash")$(where "Rename Collection…")"
    key Escape
    quit
    got="$(cat $d/show.m3u 2>/dev/null | tr '\n' ' ')"
    if [ $v = new ]; then expect "the File menu open" "$opened" 1
        expect_empty "neither item in the menu" "$absent"
        expect "the list as it was" "$got" "#EXTM3U a.jpg "
    else note "old: '$got'"; fi
done

section "an image of a collection moved to another folder: the collection follows it"
for v in new old; do
    as_version $v
    d=/tmp/collection-move-$v
    mkdir -p $d/to
    for f in a b; do convert -size 64x64 xc:red $d/$f.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n' $d $d >$d/show.gqv
    config
    start $d/show.gqv
    until_at_rest
    answer $d/to
    key ctrl+m; until_file $d/to/a.jpg; sleep 1    # a, shown, to the folder "to"
    quit
    got="$(grep -o '[a-z/-]*/[ab]\.jpg' $d/show.gqv | sed "s|$d/||" | tr '\n' ' ') $(ls $d/to)"
    if [ $v = new ]; then expect "the collection names a where it went" "$got" "to/a.jpg b.jpg  a.jpg"
    else note "old: $got"; fi
done

section "a move refused where the sidecar's name is another file's, and undone where the source stays"
for v in new old; do
    as_version $v
    d=/tmp/move-safe-$v
    mkdir -p $d/src $d/to $d/ro $d/to2
    convert -size 64x64 xc:red $d/src/a.jpg
    echo mine >$d/src/a.jpg.xmp
    echo orphan >$d/to/a.jpg.xmp
    # c.jpg has no sidecar; the orphan c.jpg.xmp in "to" would become its keywords.
    convert -size 64x64 xc:red $d/src/c.jpg
    echo orphan >$d/to/c.jpg.xmp
    config
    start $d/src/a.jpg; until_at_rest
    key ctrl+a
    answer $d/to
    key ctrl+m; until_file $d/to/a.jpg; sleep 1
    quit
    side="$(ls $d/src | tr '\n' ' ')$(cat $d/to/a.jpg.xmp) $(ls $d/to | tr '\n' ' ')"
    # A folder the file cannot be taken out of: linked to the other, then not unlinked.
    convert -size 64x64 xc:red $d/ro/b.jpg
    chmod 555 $d/ro
    start $d/ro/b.jpg; until_at_rest
    answer $d/to2
    key ctrl+m; sleep 2
    quit
    chmod 755 $d/ro
    kept="$(ls $d/ro) $(ls $d/to2 | wc -l)"
    if [ $v = new ]; then
        expect "the photos and the sidecar stay, the other files' sidecars as they were" "$side" "a.jpg a.jpg.xmp c.jpg orphan a.jpg.xmp c.jpg.xmp "
        expect "the file still in its read-only folder, no second name in the other" "$kept" "b.jpg 0"
    else note "old: $side; $kept"; fi
done

section "Lightroom's navn.xmp moved, trashed and put back with navn.cr2, not with navn.jpg"
for v in new old; do
    as_version $v
    d=/tmp/adobe-sidecar-$v
    mkdir -p $d/sub
    # A camera's RAW file has its JPEG preview inside; this one is only the preview.
    convert -size 64x64 xc:red jpg:$d/navn.cr2
    convert -size 64x64 xc:blue $d/navn.jpg
    echo "Lightroom's" >$d/navn.xmp
    config confirm_trash=false
    start $d/navn.cr2; until_at_rest
    answer $d/sub; key ctrl+m; until_file $d/sub/navn.cr2; sleep 1
    moved="$(ls $d/sub | tr '\n' ' ')"
    key ctrl+z; until_file $d/navn.cr2; sleep 1
    back="$(ls $d | tr '\n' ' ')"
    key Home; key ctrl+d; until_gone $d/navn.cr2; sleep 1
    trashed="$(ls $d | tr '\n' ' ')"
    key ctrl+z; until_file $d/navn.cr2; sleep 1
    quit
    restored="$(ls $d | tr '\n' ' ')"
    if [ $v = new ]; then
        expect "moved with the RAW file" "$moved" "navn.cr2 navn.xmp "
        expect "the move undone with it" "$back" "navn.cr2 navn.jpg navn.xmp sub "
        expect "to the trash with the RAW file, the JPEG left alone" "$trashed" "navn.jpg sub "
        expect "put back from the trash with it" "$restored" "navn.cr2 navn.jpg navn.xmp sub "
    else note "old: $moved; $back; $trashed; $restored"; fi
done

section "a collection renamed by another program while shown: not made again under its old name"
for v in new old; do
    as_version $v
    d=/tmp/coll-gone-$v
    mkdir -p $d
    for f in a b; do convert -size 64x64 xc:red $d/$f.jpg; done
    printf '#GQview collection\n"%s/a.jpg"\n"%s/b.jpg"\n' $d $d >$d/Trip.gqv
    config
    start $d/Trip.gqv
    until_at_rest
    mv $d/Trip.gqv $d/Holiday.gqv            # renamed elsewhere meanwhile
    arrived=$(keys_arrive)
    key Delete; sleep 1                      # the shown one out of the collection: a save
    quit
    got="$(cd $d && ls *.gqv | tr '\n' ' ')"
    if [ $v = new ]; then expect "only Holiday.gqv" "$got" "Holiday.gqv "
        expect "the keys reach the window (the control)" "$arrived" yes
    else note "old: $got"; fi
done

section "a collection renamed, then moved to the trash: its images stay"
d=/tmp/coll
mkdir -p $d $XDG_DATA_HOME/glimt/collections
convert -size 300x200 xc:red $d/a.jpg
c=$XDG_DATA_HOME/glimt/collections
printf '#GQview collection\n"%s"\n' $d/a.jpg >$c/Old.gqv
config
start $c/Old.gqv
until_at_rest
menu File "Rename Collection…"; until_drawn "OK (Enter)"
key ctrl+a; xdotool type New; key Return
renamed=$(ls $c | tr '\n' ' ')
menu File "Move Collection to Trash"; until_drawn "Move to Trash (Enter)"
asked=$(ls $c | tr '\n' ' ')               # it asks first, and Enter answers
key Return; sleep 2
shot collection-trashed
quit
expect "renamed in its folder" "$renamed" "New.gqv "
expect "kept while it asks" "$asked" "New.gqv "
expect "the collection in the trash" "$(ls $c | wc -l) $(ls $H/.local/share/Trash/files)" "0 New.gqv"
expect "its image stays" "$(ls $d)" "a.jpg"
section "Ctrl+Z: a file back from the trash, a renamed one back to its old name"
for v in new old; do
    as_version $v
    # In the home folder, where gio has a trash.
    d=$H/undo-$v
    rm -rf $d $H/.local/share/Trash && mkdir -p $d $XDG_STATE_HOME/glimt
    convert -size 300x200 xc:red $d/a.jpg
    convert -size 300x200 xc:blue $d/b.jpg
    # An old sidecar of the same name, of another a.jpg, trashed an hour ago; and a.jpg's stars.
    echo '<x:xmpmeta>old</x:xmpmeta>' >$d/a.jpg.xmp
    gio trash $d/a.jpg.xmp
    touch -d '1 hour ago' $H/.local/share/Trash/info/a.jpg.xmp.trashinfo
    printf '0\t4\t%s/a.jpg\n' $d >$MARKS
    config confirm_trash=false
    start $d/a.jpg
    until_at_rest
    key ctrl+d; sleep 2              # a.jpg to the trash
    trashed=$(ls $d | tr '\n' ' ')
    key ctrl+z; sleep 2
    back=$(ls $d | tr '\n' ' ')
    left=$(ls $H/.local/share/Trash/files 2>/dev/null | tr '\n' ' ')
    key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a; xdotool type c.jpg; key Return; sleep 2
    renamed=$(ls $d | tr '\n' ' ')
    key ctrl+z; sleep 2
    unrenamed=$(ls $d | tr '\n' ' ')
    key ctrl+z; sleep 1              # nothing left to undo: the old name stays
    shot undo-$v
    quit
    stars=$(grep -c "^0	4	$d/a.jpg\$" $MARKS 2>/dev/null)
    if [ $v = new ]; then
        expect "a.jpg in the trash (the control)" "$trashed" "b.jpg "
        expect "Ctrl+Z brings a.jpg back from the trash, not another file's old sidecar" "$back" "a.jpg b.jpg "
        expect "only that old sidecar left in the trash" "$left" "a.jpg.xmp "
        expect "a.jpg has its stars again" "$stars" "1"
        # b.jpg shown since a.jpg went: renamed, it is the one.
        expect "renamed (the control)" "$renamed" "a.jpg c.jpg "
        expect "Ctrl+Z gives the old name back, and once only" "$(ls $d | tr '\n' ' ')" "a.jpg b.jpg "
    else note "old: trashed $trashed, after Ctrl+Z $back, stars $stars; renamed $renamed, after $unrenamed"; fi
done

section "File → Set as Wallpaper asks the desktop portal, with the file's URI"
d="/tmp/wall paper"
mkdir -p "$d"
convert -size 300x200 xc:red "$d/a'b.jpg"
# A stand-in gdbus that keeps what it was asked.
printf '#!/bin/sh\nprintf "%%s\\n" "$@" >/tmp/gdbus-args\n' >/tmp/stub/gdbus
chmod +x /tmp/stub/gdbus
rm -f /tmp/gdbus-args
config
start "$d/a'b.jpg"
sleep 2
menu File "Set as Wallpaper"; sleep 2
quit
expect "the portal's method" "$(grep -c '^org.freedesktop.portal.Wallpaper.SetWallpaperURI$' /tmp/gdbus-args)" 1
expect "the file as a quoted URI" "$(grep '^"file' /tmp/gdbus-args)" "\"file:///tmp/wall%20paper/a'b.jpg\""
section "File → Open Recent opens a folder of before, also after a restart"
for k in 1 2; do mkdir -p /tmp/recent-$k && convert -size 300x200 xc:red /tmp/recent-$k/a$k.jpg; done
rm -f $XDG_STATE_HOME/glimt/recent
config
start /tmp/recent-1
sleep 2
remote open /tmp/recent-2 >/dev/null 2>&1; sleep 2
quit
expect "both kept, the newest first" "$(cat $XDG_STATE_HOME/glimt/recent | tr '\n' ' ')" "/tmp/recent-2 /tmp/recent-1 "
start /tmp/recent-2
sleep 2
menu File "Open Recent" /tmp/recent-1; sleep 2
shown=$(remote current | tr -d '\0')
shot open-recent
quit
expect "the folder from the menu" "$shown" "/tmp/recent-1/a1.jpg"
# Off in Preferences: the list kept so far goes, and none is written.
config keep_recent=false
start /tmp/recent-2
sleep 2
remote open /tmp/recent-1 >/dev/null 2>&1; sleep 2
quit
expect "no list with Keep a list of recent folders off" "$(ls $XDG_STATE_HOME/glimt/recent 2>&1 | grep -c 'No such')" 1
section "Checkerboard behind transparent images: two greys in turn, off by default"
d=/tmp/checker
mkdir -p $d/clear $d/red
convert -size 300x200 xc:none $d/clear/a.png
convert -size 300x200 xc:red $d/red/a.png
# Grey (two of them in squares of 8 points) or black at X,Y.
checked() {
    set -- $(pixel $1 $2 $3)
    if [ $1 -gt 90 ] && [ $1 -lt 165 ] && [ $1 = $2 ] && [ $2 = $3 ]; then echo "grey$1"
    elif [ $1 -lt 10 ] && [ $2 -lt 10 ] && [ $3 -lt 10 ]; then echo black
    else echo "$*"; fi
}
for v in new old; do
    as_version $v
    for c in on off; do
        [ $c = on ] && config checkerboard=true || config
        start $d/clear
        sleep 2
        shot checker-$c-$v
        quit
    done
done
as_version new
config checkerboard=true
start $d/red
sleep 2
shot checker-red
quit
a=$(checked checker-on-new 760 412)
b=$(checked checker-on-new 768 412)
expect "a grey square" "${a%%[0-9]*}" grey
differ "the next square another grey" "$a" "$b"
expect "black without the setting" "$(checked checker-off-new 760 412)" black
expect "an opaque image as before" "$(colour checker-red 760 412)" red
note "old: $(checked checker-on-old 760 412) with the setting, as it has none"
section "a lossy JPEG XL of 6000x4000, as a camera makes one: shown within its memory limit"
for v in new old; do
    as_version $v
    d=/tmp/jxl-$v
    mkdir -p $d
    ffmpeg -v error -f lavfi -i color=c=red:s=6000x4000 -frames:v 1 -c:v libjxl $d/big.jxl
    config
    start $d/big.jxl
    for i in $(seq 120); do grep -q "first image" /tmp/glimt.err && break; sleep 0.5; done
    shot jxl-24mp-$v
    shown=$(grep -q "first image" /tmp/glimt.err && echo yes)
    quit
    if [ $v = new ]; then expect "the 24 MP JPEG XL shown" "$shown" yes
    else note "old: shown '$shown'"; fi
done
section "Shift+C crops: a part dragged over the image, saved beside it with Enter; Esc saves none"
for v in new old; do
    as_version $v
    d=/tmp/crop-$v
    mkdir -p $d
    # Left half red, right half blue.
    convert -size 150x200 xc:red -size 150x200 xc:blue +append $d/a.png
    sum=$(md5sum <$d/a.png)
    config
    start $d
    sleep 2
    # The right half, inside the image (the view fills 1040 wide around x 760).
    key shift+c; sleep 0.5
    crop_part
    key Escape
    [ $v = new ] && after_esc=$(ls $d | tr '\n' ' ')
    key shift+c; sleep 0.5
    crop_part
    key Return
    until_file $d/a-cropped.png 5
    [ $v = new ] && { files=$(ls $d | tr '\n' ' '); same=$([ "$(md5sum <$d/a.png)" = "$sum" ] && echo yes); }
    quit
    [ $v = old ] && note "old: $(ls $d | tr '\n' ' ')"
done
d=/tmp/crop-new
expect "Esc saves nothing" "$after_esc" "a.png "
expect "Enter saves a copy beside it" "$files" "a-cropped.png a.png "
expect "the image itself unchanged" "$same" yes
[ -e $d/a-cropped.png ] && size=$(identify -format "%w %h" $d/a-cropped.png)
note "cropped: ${size:-none}"
# 400 x 400 points of a 300 x 200 image shown 1040 wide: about 115 pixels each way.
set -- ${size:-0 0}
expect "about 115 x 115 pixels" "$([ $1 -ge 105 ] && [ $1 -le 125 ] && [ $2 -ge 105 ] && [ $2 -le 125 ] && echo yes)" yes
expect "the right half: blue" "$([ -e $d/a-cropped.png ] && side $d/a-cropped.png 10,10)" blue

section "a crop whose image is deleted meanwhile saves nothing, not the next image's part"
for v in new old; do
    as_version $v
    d=/tmp/crop-gone-$v
    mkdir -p $d
    convert -size 300x200 xc:red $d/a.png
    convert -size 300x200 xc:blue $d/b.png
    config
    start $d/a.png
    sleep 2
    key shift+c; sleep 0.5
    crop_part
    shot crop-gone-chosen-$v
    # Another program deletes a.png; the folder is read again, b.png is shown in its place.
    rm $d/a.png
    until_current $d/b.png
    key Return; sleep 2
    files=$(ls $d | tr '\n' ' ')
    # The control: a crop of b.png chosen now is saved by Enter.
    key shift+c; sleep 0.5; crop_part; key Return; until_file $d/b-cropped.png 5
    quit
    if [ $v = new ]; then expect "nothing saved for b.png" "$files" "b.png "
        expect "a crop chosen on b.png saved (the control)" "$(ls $d | grep -c cropped)" 1
    else note "old: $files"; fi
done

section "Auto Rotate switched during a crop ends it: the part was chosen on another view"
for v in new old; do
    as_version $v
    d=/tmp/crop-rotate-$v
    mkdir -p $d
    convert -size 300x200 xc:red $d/a.png
    config
    start $d/a.png
    sleep 2
    key shift+c; sleep 0.5
    crop_part
    key alt+x; sleep 1
    key Return; sleep 2
    files=$(ls $d | tr '\n' ' ')
    # The control: a crop chosen after the change is saved by Enter.
    key shift+c; sleep 0.5; crop_part; key Return; until_file $d/a-cropped.png 5
    quit
    if [ $v = new ]; then expect "nothing saved after Auto Rotate changed" "$files" "a.png "
        expect "a crop chosen after it saved (the control)" "$(ls $d | grep -c cropped)" 1
    else note "old: $files"; fi
done

section "a playlist opened by its name in its own folder shows its images"
for v in new old; do
    as_version $v
    d=/tmp/list-relative-$v
    mkdir -p $d
    convert -size 64x64 xc:red $d/a.png
    printf 'a.png\n' >$d/show.m3u
    config
    cd $d; start show.m3u; cd - >/dev/null
    shown=$(until_current $d/a.png 5 && echo yes)
    quit
    if [ $v = new ]; then expect "the list's image shown" "$shown" yes
    else note "old: ${shown:-nothing shown}"; fi
done

section "Ctrl+Shift+S saves as: JPEG at half the size, the extension added, the image kept"
for v in new old; do
    as_version $v
    d=/tmp/save-as-$v
    mkdir -p $d/out
    convert -size 400x200 xc:red $d/a.png
    sum=$(md5sum <$d/a.png)
    # The stand-in file dialog: says what name it was offered, answers a name without extension.
    printf '#!/bin/sh\necho "$@" >/tmp/zenity-args\necho "%s"\n' $d/out/b >/tmp/stub/zenity
    chmod +x /tmp/stub/zenity
    rm -f /tmp/zenity-args
    config
    start $d
    sleep 2
    key ctrl+shift+s; until_drawn "Save…"
    menu "Percent" "As the original (PNG)" "JPEG" "Save…"
    until_file $d/out/b.jpg 10
    [ $v = new ] && { files=$(ls $d/out | tr '\n' ' '); size=$(identify -format "%m %w %h" $d/out/b.jpg 2>/dev/null)
        offered=$(grep -o 'a-200.jpg' /tmp/zenity-args); same=$([ "$(md5sum <$d/a.png)" = "$sum" ] && echo yes); }
    quit
    [ $v = old ] && note "old: $(ls $d/out | tr '\n' ' ')"
done
expect "offered a-200.jpg beside the image" "$offered" a-200.jpg
expect "saved as b.jpg" "$files" "b.jpg "
expect "a JPEG of 200 x 100" "$size" "JPEG 200 100"
expect "the image itself unchanged" "$same" yes

section "File → Copy for Sharing… with Remove All: no place, camera or keywords; pixels and orientation kept"
for v in new old; do
    as_version $v
    d=/tmp/sharing-$v
    mkdir -p $d/out
    convert -size 64x48 gradient:red-blue -quality 92 $d/a.jpg
    convert -size 64x48 gradient:green-blue $d/b.png
    exiftool -q -q -overwrite_original -Orientation#=6 -Make=SecretMake -SerialNumber=SN-424242 \
        -GPSLatitude=59.9 -GPSLatitudeRef=N -XMP-dc:Subject=secretword $d/a.jpg $d/b.png
    sums=$(md5sum $d/a.jpg $d/b.png)
    answer $d/out
    config
    start $d
    sleep 2
    remote select $d/a.jpg $d/b.png >/dev/null
    sleep 1
    menu File "Copy for Sharing…"; until_drawn "Remove All" 30
    shot sharing-$v
    menu "Remove All" "Copy…"
    # From 0.86 Remove All also ticks File name, so the copies are named image-1, image-2.
    until_file $d/out/image-2.png 10
    sleep 1
    quit
    if [ $v = new ]; then
        expect "both images copied, under neutral names" "$(ls $d/out | tr '\n' ' ')" \
            "image-1.jpg image-2.png "
        expect_empty "no original name in the copies" "$(grep -alE 'a\.jpg|b\.png' $d/out/*)"
        expect_empty "no place, make, serial number or keyword anywhere in the copies" \
            "$(grep -alE 'SecretMake|SN-424242|secretword' $d/out/*)"
        for f in a.jpg:image-1.jpg b.png:image-2.png; do
            copy=$d/out/${f#*:} f=${f%%:*}
            expect_empty "$f: exiftool finds no place, make, serial number or keyword" \
                "$(exiftool -s3 -GPSLatitude -Make -SerialNumber -Subject $copy)"
            expect "$f: the orientation kept" "$(exiftool -s3 -n -Orientation $copy)" 6
            expect "$f: the same pixels" \
                "$(compare -metric AE $d/$f $copy null: 2>&1 | cut -d' ' -f1)" 0
        done
        expect "the originals unchanged" "$(md5sum $d/a.jpg $d/b.png)" "$sums"
        expect "Remove All kept for the next time" \
            "$(grep -c '^group:' $XDG_STATE_HOME/glimt/sharing 2>/dev/null)" 9
    else note "old: $(ls $d/out | tr '\n' ' ')"; fi
done

section "File → Copy for Sharing… of real photos (samples.txt): no place, serial or keyword left; gain maps kept"
# The samples are a Pixel's Ultra HDR, an iPhone's HDR with Apple's gain map, a DJI drone's
# photo, a Lightroom export with its keyword tree, one with content credentials and one with
# digiKam's keyword list. Only NEW is run: the section checks what a copy holds, which tells
# nothing new about OLD.
note "old: not run, the copies of NEW only are checked"
d=/tmp/sharing-real
mkdir -p $d/in $d/all $d/place
for name in ultrahdr-pixel.jpg iphone-gain-map.jpg dji-drone.jpg lightroom-keywords.jpg c2pa.jpg \
    digikam-tags.jpg; do
    if [ -f /samples/$name ]; then cp /samples/$name $d/in/; else fail "$name not downloaded"; fi
done
# neutral NAME: the name that Remove All, which ticks File name, gives the copy of the sample
# NAME: image-N with its extension, N its place in the list, sorted by name.
neutral() { echo image-$(ls $d/in | grep -nxF "$1" | cut -d: -f1).${1##*.}; }
# copy_shared FOLDER GROUP…: copies every sample into FOLDER, with Remove All when no GROUP is
# named, and else with each GROUP's box ticked. The choice starts empty each time.
copy_shared() {
    local out=$1; shift
    rm -f $XDG_STATE_HOME/glimt/sharing
    answer $out
    config
    start $d/in
    sleep 2
    remote select $d/in/* >/dev/null
    sleep 1
    menu File "Copy for Sharing…"
    until_drawn "Remove All" 30
    if [ $# = 0 ]; then menu "Remove All"; else menu "$@"; fi
    shot sharing-real-$(basename $out)
    menu "Copy…"
    for name in $(ls $d/in); do
        if [ $# = 0 ]; then until_file $out/$(neutral $name) 30; else until_file $out/$name 30; fi
    done
    sleep 1
    quit
}
# The tags of FILE and of the images after its main one, one to a line, as [Group:Group] Tag,
# without the file's name and folder, which are not in the file.
all_tags() { exiftool -a -ee3 -G0:1 -s "$1" 2>/dev/null | grep -v '^\[File:'; }
# What Remove All and Place must leave out, as all_tags prints it.
place_tags='gps|latitude|longitude|altitude'
private_tags="$place_tags|serial|makernote|^\[(MakerNotes|JUMBF)|keywords|hierarchicalsubject|tagslist|\] *Subject "
# What a copy keeps of an iPhone's maker note on purpose: the two values its gain map is shown
# with, and nothing else of the note.
hdr_tags='^\[MakerNotes:Apple\] (HDRHeadroom|HDRGain) '
copy_shared $d/all
copy_shared $d/place Place
samples=$(ls $d/in | tr '\n' ' ')
expect "every sample copied with Remove All, under neutral names" "$(ls $d/all | tr '\n' ' ')" \
    "$(for name in $samples; do printf '%s ' $(neutral $name); done)"
expect "every sample copied with Place" "$(ls $d/place | tr '\n' ' ')" "$samples"
for name in $(ls $d/in); do
    in=$d/in/$name all=$d/all/$(neutral $name) place=$d/place/$name
    expect_empty "$name, Remove All: no place, serial number, maker note, credentials or keyword" \
        "$(all_tags $all | grep -iE "$private_tags" | grep -vE "$hdr_tags")"
    expect "$name, Remove All: the orientation kept" \
        "o=$(exiftool -s3 -n -Orientation $all)" "o=$(exiftool -s3 -n -Orientation $in)"
    expect "$name, Remove All: the colour profile kept" \
        "p=$(exiftool -s3 -ProfileDescription $all)" "p=$(exiftool -s3 -ProfileDescription $in)"
    expect_empty "$name, Place: no place of any kind, in no image of the file" \
        "$(all_tags $place | grep -iE "$place_tags")"
    expect "$name, Place: the camera's make kept" \
        "make=$(exiftool -s3 -Make $place)" "make=$(exiftool -s3 -Make $in)"
    # -quiet, as ImageMagick warns of the XMP of Lightroom's export after the number.
    for copy in $all $place; do
        expect "$name, $(basename $(dirname $copy)): the main image's pixels unchanged" \
            "$(compare -quiet -metric AE $in $copy null: 2>&1 | cut -d' ' -f1)" 0
    done
done
# The gain maps: the index of the images after the main one, and the gain map marked as such.
for kind in all place; do
    # copy NAME: the copy of the sample NAME made with this choice.
    copy() { if [ $kind = all ]; then echo $d/all/$(neutral $1); else echo $d/place/$1; fi; }
    expect "ultrahdr-pixel.jpg, $kind: two images in the MPF index" \
        "$(exiftool -s3 -NumberOfImages $(copy ultrahdr-pixel.jpg))" 2
    expect "ultrahdr-pixel.jpg, $kind: the gain map's hdrgm marking kept" \
        "$(exiftool -a -ee3 -G3 -s -XMP-hdrgm:GainMapMax $(copy ultrahdr-pixel.jpg) | grep -c Doc)" 1
    expect "iphone-gain-map.jpg, $kind: two images in the MPF index" \
        "$(exiftool -s3 -NumberOfImages $(copy iphone-gain-map.jpg))" 2
    expect "iphone-gain-map.jpg, $kind: the gain map's Apple marking kept" \
        "$(exiftool -a -ee3 -s3 -XMP-apdi:AuxiliaryImageType $(copy iphone-gain-map.jpg))" \
        urn:com:apple:photo:2020:aux:hdrgainmap
    # The gain map is shown as bright as the original only with the maker note's headroom.
    expect "iphone-gain-map.jpg, $kind: the maker note's HDR headroom kept" \
        "$(exiftool -s3 -MakerNotes:HDRHeadroom $(copy iphone-gain-map.jpg))" \
        "$(exiftool -s3 -MakerNotes:HDRHeadroom $d/in/iphone-gain-map.jpg)"
done
# Place alone keeps the keywords: digiKam's list, which Remove All takes out. digiKam 4 wrote
# it in a namespace that exiftool does not name XMP-digiKam, so it is read as XMP:TagsList.
tags_list() { exiftool -q -q -s3 -XMP:TagsList "$1"; }
expect "digikam-tags.jpg: the original holds digiKam's keyword list" \
    "$(tags_list $d/in/digikam-tags.jpg)" Adrien
expect "digikam-tags.jpg, Place: digiKam's keyword list kept" \
    "$(tags_list $d/place/digikam-tags.jpg)" Adrien
expect_empty "digikam-tags.jpg, Remove All: digiKam's keyword list left out" \
    "$(tags_list $d/all/$(neutral digikam-tags.jpg))"
expect "the originals unchanged" "$(cd $d/in && md5sum * | md5sum)" \
    "$(cd /samples && md5sum $(ls $d/in) | md5sum)"

section "/ puts the cursor in the search field, without typing itself there"
d=/tmp/slash
mkdir -p $d
convert -size 300x200 xc:red $d/apple_red.jpg
convert -size 300x200 xc:blue $d/sky_blue.jpg
for v in new old; do
    as_version $v
    config
    start $d/apple_red.jpg
    sleep 2
    key slash; xdotool type sky; sleep 2
    shot slash-$v
    quit
    # The first row of the list: the blue picture when the search found it.
    if [ $v = new ]; then expect "the search shows only sky_blue.jpg" "$(colour slash-new 57 337)" blue
    else note "old, first row: $(colour slash-old 57 337)"; fi
done
as_version new
# From full screen too: / brings the list back and the cursor into its search.
config
start $d/apple_red.jpg
sleep 2
key f; sleep 2
key slash; sleep 1; xdotool type sky; sleep 2
shot slash-full
quit
expect "from full screen, the search shows sky_blue.jpg" "$(colour slash-full 57 337)" blue

section "a folder named like an image, a pipe and a link to /dev/zero: listed as they are"
# Only the new version: the old one reads /dev/zero until memory runs out.
d=/tmp/kinds
mkdir -p $d/2019.jpg
convert -size 300x200 xc:red $d/a.jpg
ln -s /dev/zero $d/zero.jpg
mkfifo $d/pipe.jpg
config
start $d
sleep 4
shot kinds
arrived=$(keys_arrive)
alive=$(kill -0 $GPID 2>/dev/null && echo yes || echo no)
mb=$(awk '/RssAnon/ {print int($2 / 1024)}' /proc/$GPID/status 2>/dev/null)
quit
expect "the keys reach the window (the control)" "$arrived" yes
expect "Glimt still runs" "$alive" yes
if [ "${mb:-9999}" -lt 400 ]; then pass "memory stays small: $mb MB"; else fail "memory: ${mb:-?} MB"; fi

# Up to 0.72 the PDF replaced the image named, once every image was read. From 0.73 a name
# Glimt lists as an image is refused, so the image and its place in the list are kept.
section "printing to a PDF named as one of the images printed: refused, the image kept"
d=/tmp/printself
for v in new old; do
    as_version $v
    rm -rf $d && mkdir -p $d
    convert -size 300x200 xc:red $d/a.jpg
    convert -size 300x200 xc:blue $d/b.jpg
    config
    start $d/a.jpg
    until_at_rest
    answer $d/a.jpg; key ctrl+a; key ctrl+p; until_drawn "Save PDF… (Enter)"; key Return
    sleep 4
    # The control: the same keys print to a name that is no image.
    answer $d/out.pdf; key ctrl+a; key ctrl+p; until_drawn "Save PDF… (Enter)"; key Return
    until_ok "pdfinfo $d/out.pdf" 30
    quit
    kind=$(identify -format '%m' "$d/a.jpg[0]" 2>/dev/null)
    if [ $v = new ]; then expect "a.jpg is still the JPEG" "$kind" JPEG
        expect "out.pdf printed (the control)" "$(pdfinfo $d/out.pdf >/dev/null 2>&1 && echo yes)" yes
    else note "old: a.jpg is $kind"; fi
done

section "printing to a PDF when no image can be read: the file chosen is left as it was"
d=/tmp/print-none
for v in new old; do
    as_version $v
    rm -rf $d && mkdir -p $d
    echo "not a picture" >$d/a.jpg
    convert -size 64x64 xc:red $d/b.jpg
    echo "keep" >$d/out.pdf
    config
    start $d/a.jpg
    until_at_rest
    answer $d/out.pdf; key ctrl+p; until_drawn "Save PDF… (Enter)"; key Return; sleep 4
    # The control: b.jpg, which can be read, is printed by the same keys.
    key Right; answer $d/b.pdf; key ctrl+p; until_drawn "Save PDF… (Enter)"; key Return
    until_ok "pdfinfo $d/b.pdf" 30
    quit
    got=$(cat $d/out.pdf | head -c 4)
    if [ $v = new ]; then expect "out.pdf untouched" "$got" "keep"
        expect "b.jpg printed (the control)" "$(pdfinfo $d/b.pdf 2>/dev/null | awk '/^Pages:/ {print $2}')" 1
    else note "old: $got"; fi
done

section "browsing past images writes nothing: a keyword with a comma, a comment with a newline"
d=/tmp/browse
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
convert -size 300x200 xc:blue $d/b.jpg
convert -size 300x200 xc:lime $d/c.jpg
cat >$d/a.jpg.xmp <<XMP
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
 <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:subject><rdf:Bag><rdf:li>Smith, John</rdf:li></rdf:Bag></dc:subject>
  <dc:description><rdf:Alt><rdf:li xml:lang="x-default">Two lines
</rdf:li></rdf:Alt></dc:description>
 </rdf:Description></rdf:RDF></x:xmpmeta>
XMP
cp $d/a.jpg.xmp /tmp/browse-a.xmp
exiftool -q -overwrite_original "-XMP-dc:Subject=Smith, John" $d/b.jpg
for v in new old; do
    as_version $v
    cp /tmp/browse-a.xmp $d/a.jpg.xmp
    rm -f $d/b.jpg.xmp
    config info_panel=true
    start $d/a.jpg
    until_at_rest
    # The control that the browsing happened: b.jpg, the case of the comma in embedded XMP,
    # shown after the first Space, and c.jpg after the second. A lost key writes nothing too.
    key space; sleep 2; at_b=$(remote current 2>/dev/null | tr -d '\0')
    key space; sleep 2; at_c=$(remote current 2>/dev/null | tr -d '\0')
    quit
    got="$(cmp -s $d/a.jpg.xmp /tmp/browse-a.xmp && echo same || echo changed) $(ls $d/b.jpg.xmp 2>/dev/null | wc -l)"
    if [ $v = new ]; then
        expect "b.jpg and then c.jpg shown (the control)" "$at_b $at_c" "$d/b.jpg $d/c.jpg"
        expect "the sidecar kept, no new one" "$got" "same 0"
    else note "old: $got"; fi
done

section "an exif: search after a keyword was set finds it, without indexing all again"
d=/tmp/exifsearch
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
convert -size 300x200 xc:blue $d/b.jpg
printf 'Zebra\n' >$XDG_CONFIG_HOME/glimt/keywords
config info_panel=true
start $d/b.jpg
until_at_rest
search() { click 120 284; key ctrl+a; xdotool type "$1"; sleep 3; }
search exif:zebra
shot exif-search-0
before=$(colour exif-search-0 57 337)
key ctrl+a; key BackSpace; key Escape; sleep 1
menu Zebra; sleep 2   # the Zebra box, for b.jpg
search exif:zebra
shot exif-search-1
quit
expect "nothing before, b.jpg after" "$before $(colour exif-search-1 57 337)" "other blue"

section "Rename Many cut short by a crash: the old names put back at the next start"
d=/tmp/cutshort
rm -rf $XDG_STATE_HOME/glimt/jobs; mkdir -p $d
convert -size 300x200 xc:red jpg:$d/.glimt-rename-x-0
convert -size 300x200 xc:blue jpg:$d/.glimt-rename-x-1
# The plan of a swap of a.jpg and b.jpg, stopped with both under their temporary names.
plan_in_jobs $XDG_STATE_HOME/glimt/jobs/crashed 2 $d/a.jpg $d/.glimt-rename-x-0 \
    $d/b.jpg $d/.glimt-rename-x-1 $d/.glimt-rename-x-0 $d/b.jpg $d/.glimt-rename-x-1 $d/a.jpg
config
start $d
until_drawn "Put the old names back" 30
menu "Put the old names back"; until_at_rest
shot cut-short
quit
# a.jpg was the red one: more than half red, as JPEG rounds.
r=$(convert $d/a.jpg -format "%[fx:p{150,100}.r>0.5]" info: 2>/dev/null)
got="$(ls -A $d | tr '\n' ' ')$r $(ls -A $XDG_STATE_HOME/glimt/jobs 2>/dev/null | wc -l | tr -d ' ')"
expect "a.jpg (red) and b.jpg back, the plan gone, none left in jobs" "$got" "a.jpg b.jpg 1 0"

section "Rename Many cut short, finished at the next start: the marks follow the files"
d=/tmp/cutshort-finish
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
plan_in_jobs $XDG_STATE_HOME/glimt/jobs/crashed 0 $d/a.jpg $d/c.jpg    # a.jpg -> c.jpg, not started
printf '1\t0\t%s/a.jpg\n' $d >$MARKS
config
start $d
until_drawn "Finish the renaming" 30
shot cut-short-finish
menu "Finish the renaming"; until_at_rest
quit
got="$(ls -A $d | tr '\n' ' ')$(grep -c 'c\.jpg' $MARKS) $(grep -c 'a\.jpg' $MARKS)"
expect "c.jpg there, its mark on c.jpg, none on a.jpg" "$got" "c.jpg 1 0"

section "size and date columns with thumbnails: the list wide enough for the names"
d=/tmp/columns
mkdir -p $d
convert -size 300x200 xc:red $d/a_rather_long_name_of_a_red_picture.jpg
for v in new old; do
    as_version $v
    config file_details=true
    start $d/a_rather_long_name_of_a_red_picture.jpg
    sleep 2
    shot columns-$v
    quit
    # Thumbnail, name and both columns: the list ends past x=465, where the red image was. The
    # image itself is shown at x=1200, so not red at 465 is the list, not an empty window.
    if [ $v = new ]; then
        expect "the image shown beside the list" "$(colour columns-new 1200 400)" red
        differ "the list has room for the name" "$(colour columns-new 465 400)" red
    else note "old, at x=465: $(colour columns-old 465 400)"; fi
done

section "the folder path: a click on a folder in it opens that folder"
d=/tmp/path-buttons
mkdir -p $d/summer
convert -size 300x200 xc:red $d/a.jpg
convert -size 300x200 xc:blue $d/summer/b.jpg
for v in new old; do
    as_version $v
    config
    start $d/summer/b.jpg
    # 0.97.0 drew the path as one text field, with no button for each folder.
    click_text 1 path-buttons
    until_current $d/a.jpg
    got=$(remote current | tr -d '\0')
    if [ $v = new ]; then expect "the folder clicked in the path opened" "$got" "$d/a.jpg"
    else note "old: $got"; fi
    quit
done

section "the folder path: a click after the folders types a path, Enter opens it, Esc goes back"
d=/tmp/path-typed
mkdir -p $d/summer
convert -size 300x200 xc:red $d/a.jpg
convert -size 300x200 xc:blue $d/summer/b.jpg
for v in new old; do
    as_version $v
    config
    start $d/summer/b.jpg
    # Without the empty part to click (0.97.0), nothing is typed, as the keys would be shortcuts.
    if [ -n "$(where "Type a path")" ]; then
        click_text 1 "Type a path"; sleep 0.5
        key Escape
        back=$(until_drawn "Type a path" && echo back)
        # The field opens with the folder open now, not the one open when it was last left:
        # Enter, with nothing typed, opens path-typed again, not summer.
        click_text 1 path-typed
        until_current $d/a.jpg
        click_text 1 "Type a path"; sleep 0.5
        key Return; sleep 1
        until_current $d/a.jpg
        kept=$(remote current | tr -d '\0')
        click_text 1 "Type a path"; sleep 0.5
        key ctrl+a; xdotool type "$d/summer"; key Return
        until_current $d/summer/b.jpg
    else back=""; kept=""; fi
    got=$(remote current | tr -d '\0')
    if [ $v = new ]; then
        expect "Esc turned the field back into the folders" "$back" back
        expect "the field held the folder open" "$kept" "$d/a.jpg"
        expect "the path typed opened" "$got" "$d/summer/b.jpg"
    else note "old: '$back' '$kept' $got"; fi
    quit
done

section "thumbnails without columns: the list is never dragged narrower than a thumbnail"
d=/tmp/narrow
mkdir -p $d
# As wide as the window: red from one edge of the view to the other.
convert -size 6000x800 xc:red $d/wide.jpg
for v in new old; do
    as_version $v
    config file_details=false
    start $d/wide.jpg
    sleep 2
    # The list's edge, at 240 by default, dragged to the window's left side.
    # Frames drawn as the pointer comes, so egui sees it over the edge before the press.
    for x in 250 245 241 239; do xdotool mousemove $x 450; sleep 0.2; done
    xdotool mousedown 1 2>/dev/null
    for x in $(seq 235 -5 20); do xdotool mousemove $x 450; sleep 0.05; done
    sleep 0.3
    xdotool mouseup 1 2>/dev/null
    sleep 1
    shot narrow-$v
    quit
    # A thumbnail is about 100 wide: at x=150 the list is still there, not the red view. The
    # list's narrowest is about 190, so red at x=220 shows the drag made it narrower than 240.
    if [ $v = new ]; then
        expect "the list dragged narrower" "$(colour narrow-new 220 400)" red
        differ "the list keeps a thumbnail's width" "$(colour narrow-new 150 400)" red
    else note "old, at x=150: $(colour narrow-old 150 400)"; fi
done

section "the Pan view's calendar: a day with images shows its first one"
d=/tmp/calendar
mkdir -p $d
convert -size 300x200 xc:red $d/a.jpg
convert -size 300x200 xc:blue $d/b.jpg
exiftool -q -overwrite_original "-DateTimeOriginal=2025:07:01 10:00:00" $d/a.jpg
exiftool -q -overwrite_original "-DateTimeOriginal=2025:07:16 10:00:00" $d/b.jpg
config
start $d/a.jpg
until_at_rest
key ctrl+j; sleep 2
menu "EXIF date"; sleep 2
menu Calendar; sleep 2
shot calendar-new
quit
# July 2025 starts on a Tuesday: the 16th is the third Wednesday, with the blue picture.
expect "the calendar shows the day's first picture" "$(colour calendar-new 290 407)" blue

section "the image info template: one whose fields are all empty shows no box"
d=/tmp/osd
mkdir -p $d
convert -size 1600x1000 xc:red $d/a.jpg
for t in empty:%comment% name:%name%; do
    config "full_screen_info_template=${t#*:}"
    start $d
    sleep 2
    key f
    sleep 1
    shot osd-${t%%:*}
    quit
done
# Red as it is without the box, darker under it.
for v in empty name; do
    r=$(red osd-$v 25 22)
    if [ $v = empty ] && [ $r -gt 230 ]; then pass "an empty template: no box"
    elif [ $v = name ] && [ $r -lt 160 ]; then pass "a template with the name: the box"
    else fail "the $v template: red $r"; fi
done

section "printing 80 images of 3000x2000 to a PDF"
print_pictures
for v in new old; do
    as_version $v
    pdf=/tmp/print-$v.pdf
    # No thumbnails: their decoding would count as memory used by printing.
    config thumbnails=false
    start $src
    until_at_rest
    before=$(hwm)
    answer $pdf; key ctrl+a; key ctrl+p; until_drawn "Save PDF… (Enter)"; key Return
    last=-1
    for i in $(seq 300); do
        sleep 1
        s=$(stat -c %s $pdf 2>/dev/null || echo 0)
        [ "$s" -gt 0 ] && [ "$s" = "$last" ] && break
        last=$s
    done
    grow=$((($(hwm) - before) / 1024))
    quit
    pages=$(pdfinfo $pdf 2>/dev/null | awk '/^Pages/ {print $2}')
    if [ $v = new ]; then
        expect "a valid PDF of 80 pages" "$pages" "80"
        [ $grow -lt 300 ] && pass "memory grew $grow MB while printing" ||
            fail "memory grew $grow MB while printing (the PDF is $(du -m $pdf | cut -f1) MB)"
    else note "old: memory grew $grow MB"; fi
    # Some 900 MB each: /tmp is the container's disk where it is no tmpfs.
    rm -f $pdf
done

section "printing a contact sheet on landscape paper, with image and page text from templates"
d=/tmp/print-sheet
mkdir -p $d
for c in red lime blue yellow cyan; do convert -size 600x400 xc:$c $d/$c.jpg; done
as_version new
pdf=/tmp/print-sheet.pdf
config print_per_page=4 print_orientation=landscape "print_caption_template=%name% (%position%)" \
    "print_footer=Page %page% of %pages%" print_header=Summer
start $d
answer $pdf; key ctrl+a; key ctrl+p; until_drawn "Save PDF… (Enter)"; key Return
for i in $(seq 60); do [ -s $pdf ] && sleep 1 && break; sleep 1; done
quit
expect "two pages" "$(pdfinfo $pdf 2>/dev/null | awk '/^Pages/ {print $2}')" 2
expect "landscape paper" "$(pdfinfo $pdf 2>/dev/null | awk '/^Page size/ {print ($3 > $5) ? "landscape" : "portrait"}')" landscape
text=$(pdftotext $pdf - 2>/dev/null | tr '\n' ' ')
expect "page numbers, header and image text" \
    "$(echo "$text" | grep -c 'Page 2 of 2').$(echo "$text" | grep -c 'Summer').$(echo "$text" | grep -c 'yellow.jpg (5/5)')" "1.1.1"

section "Enter in the print dialog's page text ends the typing, not the dialog"
for v in new old; do
    as_version $v
    d=/tmp/print-enter-$v
    mkdir -p $d
    convert -size 300x200 xc:red $d/a.jpg
    pdf=/tmp/print-enter-$v.pdf
    config
    start $d
    answer $pdf; key ctrl+p; until_drawn "Save PDF… (Enter)"
    menu "Top of each page:"
    xdotool type Summer; key Return; sleep 3
    typed=$([ -s $pdf ] && echo printed || echo kept)
    # The dialog still prints: Enter again, with no field being typed in.
    key Return; sleep 3
    then=$([ -s $pdf ] && echo printed || echo kept)
    quit
    if [ $v = new ]; then
        expect "Enter in the page text: nothing printed" "$typed" kept
        expect "Enter again: printed" "$then" printed
    else note "old: $typed, then $then"; fi
done

section "closed while printing to a file: Glimt ends once the PDF is whole"
print_pictures
for v in new old; do
    as_version $v
    pdf=/tmp/print-closed-$v.pdf
    config thumbnails=false
    start $src
    until_at_rest
    answer $pdf; key ctrl+a; key ctrl+p; until_drawn "Save PDF… (Enter)"; key Return
    sleep 1
    timeout 30 $BIN --remote-all quit >/dev/null 2>&1
    for i in $(seq 300); do kill -0 $GPID 2>/dev/null || break; sleep 1; done
    kill $GPID 2>/dev/null
    pages=$(pdfinfo $pdf 2>/dev/null | awk '/^Pages/ {print $2}')
    left=$(ls -A /tmp | grep -c 'glimt-tmp')
    if [ $v = new ]; then
        expect "the PDF whole, 80 pages" "$pages" "80"
        expect "no temporary file left" "$left" 0
    else note "old: pages '$pages', temporary files $left"; fi
    rm -f /tmp/*.glimt-tmp /tmp/.glimt-tmp-* $pdf
done

section "screen profile: Adobe RGB, so sRGB red is shown less red"
d=/tmp/screen
mkdir -p $d
convert -size 600x400 xc:red $d/red.png
echo junk >/tmp/junk.icc
for profile in "" $adobe /tmp/junk.icc; do
    config "screen_profile=$profile"
    start $d
    sleep 1
    shot screen-$(basename "${profile:-none}" .icc)
    quit
done
expect "no screen profile: red as it is" "$(red screen-none 760 400)" "255"
r=$(red screen-AdobeRGB1998 760 400)
[ "$r" -lt 240 ] && pass "Adobe RGB screen: red shown as $r" || fail "Adobe RGB screen: red shown as $r"
expect "a file that is no profile: red as it is" "$(red screen-junk 760 400)" "255"

section "the desktop's screen profile: a stand-in gdbus answers for colord with Adobe RGB"
d=/tmp/desktop-profile
mkdir -p $d
convert -size 600x400 xc:red $d/red.png
cat >/tmp/stub/gdbus <<STUB
#!/bin/sh
case "\$*" in
*GetDevicesByKind*) echo "([objectpath '/org/freedesktop/ColorManager/devices/xrandr_1'],)" ;;
*"Device Profiles"*) echo "(<[objectpath '/org/freedesktop/ColorManager/profiles/icc_1']>,)" ;;
*Filename*) echo "(<'$adobe'>,)" ;;
*) exit 1 ;;
esac
STUB
chmod +x /tmp/stub/gdbus
for on in true false; do
    config "desktop_profile=$on"
    start $d
    sleep 2
    shot desktop-$on
    quit
done
r=$(red desktop-true 760 400)
[ "$r" -lt 240 ] && pass "the desktop's Adobe RGB: red shown as $r" ||
    fail "the desktop's Adobe RGB: red shown as $r"
expect "the desktop's profile left out: red as it is" "$(red desktop-false 760 400)" "255"

section "images without a profile, Adobe RGB from EXIF, and the image's own profile left out"
d=/tmp/input
mkdir -p $d
convert -size 600x400 'xc:rgb(60,160,60)' $d/plain.png
cp $d/plain.png $d/exif.png
exiftool -q -q -overwrite_original -ColorSpace=Uncalibrated -InteropIndex=R03 $d/exif.png
cp $d/plain.png $d/icc.png
exiftool -q -q -overwrite_original "-ICC_Profile<=$adobe" $d/icc.png
# show FILE SETTINGS…: the colour shown in the middle of the image.
show() {
    local file=$1
    shift
    config "$@"
    start $d/$file
    sleep 1
    shot input
    quit
    pixel input 760 400
}
plain=$(show plain.png)
expect "without a profile: as it is" "$plain" "60 160 60"
as_adobe=$(show plain.png input_profile=adobe)
differ "without a profile, taken as Adobe RGB" "$as_adobe" "$plain"
expect "EXIF says Adobe RGB (R03): shown as Adobe RGB" "$(show exif.png)" "$as_adobe"
expect "its own Adobe RGB profile: shown as Adobe RGB" "$(show icc.png)" "$as_adobe"
expect "its own profile left out: as sRGB" "$(show icc.png use_image_profile=false)" "$plain"

section "the window title: the template in Preferences, this window's own, and back"
d=/tmp/title
mkdir -p $d
convert -size 64x64 xc:red $d/a.png
config 'window_title=%app%: %name%'
start $d/a.png
from_setting=$(xdotool getwindowname $WIN)
menu Window "Set Window Title…"
xdotool type 'Left %name%'; key Return
from_menu=$(xdotool getwindowname $WIN)
remote title 'Right: %folder%'; sleep 1
from_remote=$(xdotool getwindowname $WIN)
remote title; sleep 1
back=$(xdotool getwindowname $WIN)
quit
expect "the template in Preferences" "$from_setting" "Glimt: a.png"
expect "Window → Set Window Title…" "$from_menu" "Left a.png"
expect "glimt --remote title" "$from_remote" "Right: $d"
expect "glimt --remote title without text: Preferences' again" "$back" "Glimt: a.png"

section "two windows named left: identify in both, one renamed right by its process ID, next to right only"
for v in new old; do
    as_version $v
    d=/tmp/shared-name-$v
    mkdir -p $d
    for f in a b c; do convert -size 64x64 xc:red $d/$f.png; done
    # With remote control off, the windows listen only because they have a name.
    config 'window_title=%id%' remote_control=false
    start --name left $d/a.png; first_win=$WIN
    start --name left $d/a.png; second=$GPID; second_win=$WIN
    titles="$(xdotool getwindowname $first_win) | $(xdotool getwindowname $second_win)"
    timeout 30 $BIN --name left --remote identify >/dev/null 2>&1; identified=$?
    # The second window shares the name, so its process ID tells it apart from the first.
    timeout 30 $BIN --name $second --remote name right >/dev/null 2>&1; renamed=$?
    sleep 1
    renamed_titles="$(xdotool getwindowname $first_win) | $(xdotool getwindowname $second_win)"
    timeout 30 $BIN --name right --remote next >/dev/null 2>&1; sleep 1
    left=$(timeout 30 $BIN --name left --remote current | tr '\0' ' ')
    right=$(timeout 30 $BIN --name right --remote current | tr '\0' ' ')
    # Its name taken away, the window no longer listens, by name or by process ID.
    timeout 30 $BIN --name right --remote name >/dev/null 2>&1; unnamed=$?
    sleep 1
    timeout 30 $BIN --name $second --remote current >/dev/null 2>&1; by_id=$?
    timeout 30 $BIN --name right --remote current >/dev/null 2>&1; by_name=$?
    quit
    if [ $v = new ]; then
        expect "each window's %id%" "$titles" "left | left ($second)"
        expect "--remote identify reaches both" "$identified" 0
        expect "--remote name right, sent by process ID" "$renamed $renamed_titles" "0 left | right"
        expect "next moved only the window named right" "$left|$right" "$d/a.png |$d/b.png "
        expect "the name taken away: no longer reached" "$unnamed $by_id $by_name" "0 1 1"
    else note "old: titles '$titles', identify $identified, name $renamed, '$left|$right'"; fi
done

section "a full disk during a Move, a Copy, a turned save and a sidecar write: every file kept, told"
# The root part mounts a tmpfs of 16 MB at /mnt/full for the line below. Each step fills it with a
# hidden file of zeros, all but the room it leaves free.
faults=yes
if ! grep -q " $full tmpfs " /proc/mounts; then
    fail "no tmpfs at $full: run.sh's containers need --privileged to mount it"
else
    for v in new old; do
        as_version $v
        mkdir -p $XDG_STATE_HOME/glimt
        # A Move and a Copy to the full disk: the photo, its sidecar and its stars stay.
        for op in move copy; do
            rm -f $full/.fill
            d=/tmp/full-$op-$v to=$full/$op-$v
            rm -rf $d $to; mkdir -p $d $to
            blue_photo 800x600 $d/a.jpg
            echo "sidecar of a" >$d/a.jpg.xmp
            star_line=$(printf '0\t4\t%s/a.jpg' $d)
            echo "$star_line" >$MARKS
            sums="$(cat $d/a.jpg $d/a.jpg.xmp | md5sum)"
            leave_free $(( $(stat -c %s $d/a.jpg) / 2 ))
            config
            start $d/a.jpg
            answer $to
            if [ $op = move ]; then key ctrl+m; else key ctrl+c; fi
            until_error_notice full-$op-$v; told=$?
            quit
            got="$([ "$(cat $d/a.jpg $d/a.jpg.xmp | md5sum)" = "$sums" ] && echo kept)"
            got="$got,$(ls -A $to | tr '\n' ' '),$(grep -cxF "$star_line" $MARKS)"
            got="$got,$([ $told = 0 ] && echo told)"
            if [ $v = new ]; then
                expect "$op to a full disk: photo and sidecar kept, nothing left there, the stars kept, told" \
                    "$got" "kept,,1,told"
            else note "old, $op: $got"; fi
            rm -rf $d $to
        done
        # A turned PNG saved whole, and a JPEG's orientation written into a new copy: neither fits.
        for f in a.png b.jpg; do
            rm -f $full/.fill
            d=$full/turn-$v
            rm -rf $d; mkdir -p $d
            blue_photo 600x400 $d/$f
            convert -size 64x64 xc:blue $d/z.png       # the next image, which saves the turn
            sum=$(md5sum <$d/$f)
            leave_free $(( $(stat -c %s $d/$f) / 2 ))
            config save_orientation=true
            start $d/$f
            key bracketright; key space
            until_error_notice full-turn-$f-$v; told=$?
            quit
            got="$([ "$(md5sum <$d/$f)" = "$sum" ] && echo kept),$(ls -A $d | tr '\n' ' '),$([ $told = 0 ] && echo told)"
            if [ $v = new ]; then
                expect "$f turned and saved on a full disk: kept as it was, no part left, told" \
                    "$got" "kept,$f z.png ,told"
            else note "old, $f turned: $got"; fi
            rm -rf $d
        done
        # A keyword set with the keyword tree: the sidecar written new does not fit.
        rm -f $full/.fill
        d=$full/sidecar-$v
        rm -rf $d; mkdir -p $d
        convert -size 300x200 xc:blue $d/a.jpg
        cat >$d/a.jpg.xmp <<XMP
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
 <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:subject><rdf:Bag><rdf:li>Old</rdf:li></rdf:Bag></dc:subject>
 </rdf:Description></rdf:RDF></x:xmpmeta>
XMP
        sum=$(md5sum <$d/a.jpg.xmp)
        printf 'Animals\n' >$XDG_CONFIG_HOME/glimt/keywords
        leave_free 0
        config info_panel=true
        start $d/a.jpg
        for x in $(seq 1100 4 1240); do xdotool mousemove $x 500; done
        sleep 1
        menu Animals
        until_error_notice full-sidecar-$v; told=$?
        quit
        got="$([ "$(md5sum <$d/a.jpg.xmp)" = "$sum" ] && echo kept),$(ls -A $d | tr '\n' ' '),$([ $told = 0 ] && echo told)"
        if [ $v = new ]; then
            expect "a keyword's sidecar written on a full disk: the sidecar kept, no part left, told" \
                "$got" "kept,a.jpg a.jpg.xmp ,told"
        else note "old, the sidecar: $got"; fi
        rm -rf $d
    done
    rm -f $full/.fill
fi

section "a share that removes a file but answers its unlink with an error: a Move and a Rename keep the photo"
# OPS-1. The root part mounts /mnt/lossy for the line below: its unlink of lost-* removes the file
# and answers EIO, and its stat still finds the name for 30 seconds, as a share whose reply was
# lost does while its cache holds the name. It has no RENAME_NOREPLACE, so a Rename there is a
# hard link and an unlink; a Move from it to the local disk is a copy and an unlink. Neither may
# then take back the name that is the only copy left.
faults=yes
if ! grep -q " $lossy fuse" /proc/mounts; then
    fail "no FUSE file system at $lossy: run.sh's containers need --privileged for /dev/fuse"
    tail -5 /tmp/lossyfs.log 2>/dev/null | sed 's/^/     /'
else
    for v in new old; do
        as_version $v
        back=/opt/lossy/$v to=/tmp/lossy-to-$v
        rm -rf $back $to; mkdir -p $back $to
        convert -size 300x200 xc:blue $back/lost-a.jpg
        convert -size 300x200 xc:lime $back/lost-b.jpg
        a=$(md5sum <$back/lost-a.jpg) b=$(md5sum <$back/lost-b.jpg)
        # copies SUM: how many files hold the photo, on the share's disk or the local one.
        copies() { find $back $to -type f -exec md5sum {} + | grep -c "${1%% *}"; }
        config
        start $lossy/$v/lost-a.jpg
        answer $to
        key ctrl+m
        until_error_notice lossy-move-$v; told_move=$?
        quit
        # A Move that simply went through also leaves one copy and a notice. So the share must
        # have answered EIO, and Glimt must have said that the photo may be under both names.
        both=$(grep -q "may be under both names" /tmp/glimt.err && echo "both names")
        start $lossy/$v/lost-b.jpg
        key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
        xdotool type --delay 30 kept-b.jpg; key Return
        until_error_notice lossy-rename-$v; told_rename=$?
        quit
        eio() { grep -qx "EIO /$v/$1" /tmp/lossyfs.log && echo EIO; }
        move="$(copies "$a") $([ $told_move = 0 ] && echo told) $(eio lost-a.jpg) $both"
        rename="$(copies "$b") $([ $told_rename = 0 ] && echo told) $(eio lost-b.jpg)"
        files="$(ls -A $back | tr '\n' ' ')| $(ls -A $to | tr '\n' ' ')"
        if [ $v = new ]; then
            expect "a Move from the share: the photo still on a disk, the failure told" "$move" \
                "1 told EIO both names"
            expect "a Rename on the share: the photo still on its disk, the failure told" "$rename" \
                "1 told EIO"
        else note "old: Move $move, Rename $rename (copies left, told); files $files"; fi
        [ $v = new ] && note "new: files $files"
    done
fi

section "a JPEG still being written, turned with Save Orientation on: the photo whole at its name"
# SAVE-1. A copier (a file manager, gphoto2) still appends to a.jpg when the user turns it and
# goes on. A save that renames its copy over the name while the copier writes on into the old
# file leaves the photo cut off at its name.
for v in new old; do
    as_version $v
    d=/tmp/growing-$v whole=/tmp/growing-whole-$v.jpg
    rm -rf $d; mkdir -p $d
    convert -size 2400x1600 gradient:navy-teal -attenuate 0.6 +noise Gaussian -quality 95 $whole
    convert -size 300x200 xc:blue $d/b.jpg
    # Half at once, then 512 bytes every 5 ms: about 15 seconds for the rest of 3 MB.
    python3 -c "
import sys, time
data = open(sys.argv[1], 'rb').read()
with open(sys.argv[2], 'wb') as f:
    half = len(data) // 2
    f.write(data[:half]); f.flush()
    for i in range(half, len(data), 512):
        time.sleep(0.005); f.write(data[i:i + 512]); f.flush()
" $whole $d/a.jpg &
    writer=$!
    until_file $d/a.jpg
    config save_orientation=true
    start $d/a.jpg
    key bracketright; key space      # turned, then the next image, which saves the turn
    writing=$(kill -0 $writer 2>/dev/null && echo writing)
    until_error_notice growing-$v 4; told=$?
    wait $writer
    sleep 1
    quit
    got="$writing $(identify -format '%#' $d/a.jpg 2>/dev/null) $(stat -c %s $d/a.jpg)"
    want="writing $(identify -format '%#' $whole) $(stat -c %s $whole)"
    # A turn that was never saved (the key missed, or the half not shown) also leaves the photo
    # whole, so the refusal must have been told.
    refused=$(grep -E "^Could not save the orientation: .*(looks incomplete|changed meanwhile)" \
        /tmp/glimt.err >/dev/null && echo refused)
    if [ $v = new ]; then
        expect "the photo whole at its name, its pixels as the copier wrote them" "$got" "$want"
        expect "the turn refused while the copier writes, and told" \
            "$refused $([ $told = 0 ] && echo told)" "refused told"
    else note "old: $([ "$got" = "$want" ] && echo whole || echo "cut off: $got, whole: $want")"; fi
    rm -rf $d $whole
done

section "real photos (samples.txt) just copied in, turned with Save Orientation on: none called incomplete"
# ALL-1. A turn checks the lengths that a JPEG gives of what follows its image (a gain map, a
# second image, a video) while the file is less than a minute old. Copied just now, every real
# photo must pass that check and be turned. Only NEW is run, as OLD has no such check.
note "old: not run, OLD does not check what follows the image"
as_version new
d=/tmp/turn-real
rm -rf $d; mkdir -p $d
names="c2pa.jpg digikam-tags.jpg dji-drone.jpg iphone-gain-map.jpg lightroom-keywords.jpg ultrahdr-pixel.jpg"
for name in $names; do
    if [ -f /samples/$name ]; then cp /samples/$name $d/; else fail "$name not downloaded"; fi
done
convert -size 100x100 xc:red $d/z.jpg
# Each photo's orientation, "-" when it has none.
orientations() { for name in $names; do printf '%s ' "$(exiftool -s3 -n -f -Orientation $d/$name)"; done; }
before=$(orientations)
config save_orientation=true
start $d/c2pa.jpg
for name in $names; do
    sleep 2; key bracketright; key space      # turned clockwise, then the next image
done
sleep 3
quit
after=$(orientations)
turned=0
for i in 1 2 3 4 5 6; do
    [ "$(echo $before | cut -d' ' -f$i)" != "$(echo $after | cut -d' ' -f$i)" ] && turned=$((turned + 1))
done
refused=$(grep -c "Could not save the orientation" /tmp/glimt.err)
expect "all six turned, none refused (orientations before: $before, after: $after)" \
    "$turned $refused" "6 0"
rm -rf $d

section "Glimt killed (kill -9) during a Move and a Rename Many: every photo and sidecar under a name, the renamed stars follow"
# A Move keeps no log (#342): after a kill its photos and sidecars are under a name in either
# folder, and its stars are best effort (docs/adr/0011). Rename Many puts its stars right.
faults=yes
for v in new old; do
    as_version $v
    mkdir -p $XDG_STATE_HOME/glimt
    # 200 photos of 1 MB, each with a sidecar and three stars, moved from the FUSE share at
    # /mnt/lossy to the disk under /tmp, so each is copied and then unlinked; killed after the
    # third. #289: the share reads them slowly while /tmp/lossy-slow names their folder (about
    # 2.5 s a photo), so the kill lands in the middle of the Move on any machine. Before, the
    # photos came from /dev/shm, and on a fast machine all 200 were moved before the kill.
    if ! grep -q ' /mnt/lossy fuse' /proc/mounts; then
        fail "no FUSE share at /mnt/lossy: run.sh's containers need --privileged for /dev/fuse"
        break
    fi
    d=/mnt/lossy/killed-$v to=/tmp/killed-to-$v
    rm -f /tmp/lossy-slow
    rm -rf $d $to; mkdir -p $d $to
    head -c 1000000 /dev/urandom >$d/001.jpg
    for i in $(seq -w 2 200); do ln $d/001.jpg $d/$i.jpg; done
    for i in $(seq -w 1 200); do echo "sidecar $i" >$d/$i.jpg.xmp; done
    for i in $(seq -w 1 200); do printf '0\t3\t%s/%s.jpg\n' $d $i; done >$MARKS
    config
    start $d
    until_listed $d/200.jpg
    key ctrl+a
    answer $to
    echo /killed-$v >/tmp/lossy-slow
    key ctrl+m
    for i in $(seq 1200); do [ "$(ls $to | grep -c 'jpg$')" -ge 3 ] && break; sleep 0.1; done
    kill -9 $GPID; wait $GPID 2>/dev/null
    rm -f /tmp/lossy-slow
    moved=$(ls $to | grep -c 'jpg$')
    start $to; until_at_rest; quit  # a new start, which may put things right
    got=$(python3 - $d $to <<'PY'
import os, sys
d, to = sys.argv[1:]
named = sidecars = 0
for i in range(1, 201):
    name = "%03d.jpg" % i
    named += any(os.path.isfile(f"{p}/{name}") for p in (d, to))
    sidecars += any(os.path.isfile(f"{p}/{name}.xmp") for p in (d, to))
print(named, sidecars)
PY
)
    hidden=$(ls -A $to | grep -c '^\.')
    logs_left=$(ls $XDG_STATE_HOME/glimt/jobs $XDG_STATE_HOME/glimt/moves 2>/dev/null | grep -cv -e '^$' -e ':$' -e '^files$')
    rm -rf $d $to
    if [ $v = new ]; then
        expect "killed during a Move: every photo and every sidecar under a name in either folder" \
            "$got" "200 200"
        expect "killed during a Move: the next start leaves no log behind" "$logs_left" 0
        # A Move that never started, or that ended before the kill, passes the line above too.
        expect "killed in the middle of the Move" \
            "$([ $moved -gt 0 ] && [ $moved -lt 200 ] && echo yes)" yes
        note "new: $moved moved when killed, $hidden hidden parts left"
    else note "old: named, sidecars: $got ($moved moved when killed, $hidden hidden left)"; fi
    # Rename Many of 10,000 photos, sorted descending to 00001…: each takes the name of another,
    # so all go through hidden names. Each photo ends with its own number, and has i % 5 + 1
    # stars. Killed once 50 are under hidden names.
    d=/tmp/killed-rename-$v
    rm -rf $d $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs; mkdir -p $d
    convert -size 32x32 xc:blue /tmp/killed-base.jpg
    python3 - $d $MARKS <<'PY'
import sys
d, marks = sys.argv[1:]
base = open("/tmp/killed-base.jpg", "rb").read()
with open(marks, "w") as m:
    for i in range(1, 10001):
        open(f"{d}/{i:05d}.jpg", "wb").write(base + b"%d" % i)
        m.write(f"0\t{i % 5 + 1}\t{d}/{i:05d}.jpg\n")
PY
    config sort_ascending=false
    start $d
    until_listed $d/10000.jpg
    key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 '#####'; sleep 0.4
    xdotool key Return
    python3 -c "
import os, signal, sys, time
d, pid = sys.argv[1], int(sys.argv[2])
end = time.time() + 60
while time.time() < end:
    if sum(n.startswith('.glimt-rename') for n in os.listdir(d)) >= 50:
        break
os.kill(pid, signal.SIGKILL)" $d $GPID
    wait $GPID 2>/dev/null
    cut=$(ls -A $d | grep -c '^\.glimt-rename')
    # The plan is a job log in jobs/, and nothing is in the old renames/.
    logged="$(find $XDG_STATE_HOME/glimt/jobs -type f 2>/dev/null | wc -l | tr -d ' ') $(find $XDG_STATE_HOME/glimt/renames -type f 2>/dev/null | wc -l | tr -d ' ')"
    start $d
    until_drawn "Finish the renaming" 30
    menu "Finish the renaming"
    until_ok "! ls -A $d | grep -q '^\.' && [ -z \"\$(find $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs -type f)\" ]" 60
    until_at_rest
    quit
    # Named: files NNNNN.jpg; renamed: NNNNN.jpg holds photo 10001 - NNNNN; starred: its stars on it.
    got=$(python3 - $d $MARKS <<'PY'
import os, sys
d, marks = sys.argv[1:]
base = len(open("/tmp/killed-base.jpg", "rb").read())
held = {}
for name in os.listdir(d):
    held[f"{d}/{name}"] = int(open(f"{d}/{name}", "rb").read()[base:] or 0)
named = sum(1 for p in held if p.endswith(".jpg") and not os.path.basename(p).startswith("."))
renamed = sum(1 for p, i in held.items() if os.path.basename(p) == f"{10001 - i:05d}.jpg")
hidden = sum(1 for p in held if os.path.basename(p).startswith("."))
starred = 0
for line in open(marks):
    fields = line.rstrip("\n").split("\t")
    if len(fields) == 3 and fields[2] in held:
        starred += fields[1] == str(held[fields[2]] % 5 + 1)
print(named, renamed, hidden, starred)
PY
)
    # The plans and their lists of files, not the folder that holds the lists.
    plans=$(find $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs -type f 2>/dev/null | wc -l | tr -d ' ')
    rm -rf $d
    if [ $v = new ]; then
        expect "killed during Rename Many, with photos under hidden names" "$([ $cut -gt 0 ] && echo yes)" yes
        expect "killed during Rename Many: its plan is a job log" "$logged" "1 0"
        expect "after the new start: each photo under its new name, none hidden, its stars on it, no plan" \
            "$got $plans" "10000 10000 0 10000 0"
    else note "old: named, renamed, hidden, starred, plans: $got $plans ($cut hidden when killed)"; fi
done

section "Glimt killed (kill -9) during the Undo of a Move: every photo and sidecar under a name"
# The Undo of a Move keeps no log (#342): after a kill its photos and sidecars are under a name
# in either folder, and its stars are best effort (docs/adr/0011). The killed Undo from the
# trash, Rename Folder and Move Folder to Trash are in the section of the stick taken out. The
# last release is run for comparison only: only NEW must pass.
# #315: the Undo reads the photos back from the FUSE share at /mnt/lossy while /tmp/lossy-slow
# names their folder, where each read of 128 KiB takes 0.3 s, so a photo of 1 MB takes about
# 2.5 s to come back and the kill lands in the middle of the Undo on any machine. Before, the
# photos came from a disk under /tmp, and every one of them was back before the kill.
faults=yes
for v in new old; do
    if ! grep -q ' /mnt/lossy fuse' /proc/mounts; then
        fail "no FUSE share at /mnt/lossy: run.sh's containers need --privileged for /dev/fuse"
        break
    fi
    as_version $v
    mkdir -p $XDG_STATE_HOME/glimt
    # 100 photos of 1 MB, each with a sidecar and three stars, moved from the tmpfs /dev/shm to
    # the share and then back by the Undo, each copied and then unlinked; the Undo is killed
    # once three are back. The photos start as hard links to one file, but come back as 100
    # copies, which must all fit in /dev/shm.
    d=/dev/shm/undo-killed-$v to=/mnt/lossy/undo-killed-to-$v
    rm -f /tmp/lossy-slow
    rm -rf $d $to $XDG_STATE_HOME/glimt/jobs; mkdir -p $d $to
    head -c 1000000 /dev/urandom >$d/001.jpg
    for i in $(seq -w 2 100); do ln $d/001.jpg $d/$i.jpg; done
    room=$(( $(df -B1 --output=avail /dev/shm | tail -1) > 100 * $(stat -c %s $d/001.jpg) + 2000000 ))
    [ $v = new ] && expect "killed during the Undo of a Move: every photo fits back in /dev/shm" "$room" 1
    for i in $(seq -w 1 100); do echo "sidecar $i" >$d/$i.jpg.xmp; done
    for i in $(seq -w 1 100); do printf '0\t3\t%s/%s.jpg\n' $d $i; done >$MARKS
    config
    start $d
    until_listed $d/100.jpg
    key ctrl+a
    answer $to
    key ctrl+m
    # The Move is over when its log is gone and the stars are at the new names.
    until_ok "[ \$(ls $to | grep -c 'jpg\$') = 100 ] && [ -z \"\$(find $XDG_STATE_HOME/glimt/jobs -type f 2>/dev/null)\" ] && [ \$(grep -c '$to/' $MARKS) = 100 ]" 120
    # The window has taken the Move's report, so its Undo is in place, and listed again.
    until_at_rest
    echo /undo-killed-to-$v >/tmp/lossy-slow
    key ctrl+z
    # Looked at every 0.1 s for up to two minutes. With each photo about 2.5 s on its way back,
    # three are back long before the hundredth.
    for i in $(seq 1200); do [ "$(ls $d | grep -c 'jpg$')" -ge 3 ] && break; sleep 0.1; done
    kill -9 $GPID; wait $GPID 2>/dev/null
    back=$(ls $d | grep -c 'jpg$')
    slow_reads=$(grep -c "^READ /undo-killed-to-$v/" /tmp/lossyfs.log)
    rm -f /tmp/lossy-slow
    start $d; until_at_rest; quit   # a new start
    got=$(python3 - $d $to <<'PY'
import os, sys
d, to = sys.argv[1:]
named = sidecars = 0
for i in range(1, 101):
    name = "%03d.jpg" % i
    named += any(os.path.isfile(f"{p}/{name}") for p in (d, to))
    sidecars += any(os.path.isfile(f"{p}/{name}.xmp") for p in (d, to))
print(named, sidecars)
PY
)
    logs_left=$(find $XDG_STATE_HOME/glimt/jobs -maxdepth 1 -type f 2>/dev/null | wc -l | tr -d ' ')
    rm -rf $d $to
    if [ $v = new ]; then
        expect "killed during the Undo of a Move: every photo and every sidecar under a name in either folder" \
            "$got" "100 100"
        expect "killed during the Undo of a Move: the next start leaves no log behind" "$logs_left" 0
        # An Undo that never started, or that ended before the kill, passes the lines above too.
        expect "killed in the middle of the Undo" \
            "$([ $back -gt 0 ] && [ $back -lt 100 ] && echo yes)" yes
        # The share was slow while the Undo read from it, so it was slowed, not merely quick.
        expect "killed during the Undo of a Move: the share slowed its reads" \
            "$([ "$slow_reads" -gt 0 ] && echo yes)" yes
        note "new: $back back when killed, $slow_reads slow reads"
    else note "old: named, sidecars: $got, logs $logs_left ($back back when killed)"; fi
done

section "Glimt killed (kill -9) during an Undo from the trash: every photo and sidecar in the folder or in the trash, no log left"
# An Undo from the trash keeps no log since 0.123 (docs/adr/0011): a kill between a photo's way
# out of the trash and its sidecar's may leave the sidecar in the trash, and the stars of the
# photos back are lost, but no photo or sidecar is. The Undo puts 20 photos on the FUSE share at
# /mnt/lossy back from the trash at the share's top, where a stand-in gio put them. While
# /tmp/lossy-slow-renames names their folder, the share answers each link or rename into it
# 0.3 s after it is done, and a watcher of the share's own folder kills Glimt as soon as the
# third photo is there: the kill lands after that photo's step and before its sidecar's.
faults=yes
for v in new old; do
    if ! grep -q ' /mnt/lossy fuse' /proc/mounts; then
        fail "no FUSE share at /mnt/lossy: run.sh's containers need --privileged for /dev/fuse"
        break
    fi
    as_version $v
    mkdir -p $XDG_STATE_HOME/glimt
    name=undo-trash-killed-$v
    d=/mnt/lossy/$name trash=/mnt/lossy/.Trash-$(id -u)
    rm -f /tmp/lossy-slow-renames
    rm -rf $d $trash $XDG_STATE_HOME/glimt/jobs
    mkdir -p $d && mkdir -m 700 $trash && mkdir $trash/files $trash/info
    # A stand-in gio that trashes as gio does on a share: into the trash at its top, each with
    # a .trashinfo that names it from there, written before it moves.
    cat >/tmp/stub/gio <<STUB
#!/bin/sh
[ "\$1" = trash ] || exit 1
shift 2
for f; do
    n=\$(basename "\$f")
    printf '[Trash Info]\nPath=%s\nDeletionDate=%s\n' "\${f#/mnt/lossy/}" "\$(date +%Y-%m-%dT%H:%M:%S)" \
        >$trash/info/\$n.trashinfo || exit 1
    mv "\$f" $trash/files/\$n || exit 1
done
STUB
    chmod +x /tmp/stub/gio
    # 20 photos, each with a sidecar and three stars.
    convert -size 32x32 xc:blue $d/01.jpg
    for i in $(seq -w 2 20); do cp $d/01.jpg $d/$i.jpg; done
    for i in $(seq -w 1 20); do echo "sidecar $i" >$d/$i.jpg.xmp; done
    for i in $(seq -w 1 20); do printf '0\t3\t%s/%s.jpg\n' $d $i; done >$MARKS
    config confirm_trash=false
    start $d
    until_listed $d/20.jpg
    key ctrl+a
    key Delete
    until_ok "[ -z \"\$(ls $d)\" ] && [ \$(ls $trash/files | wc -l) = 40 ]" 60
    # The window has taken the Move to Trash's report, so its Undo is in place.
    until_at_rest
    # Kills Glimt once three photos are in the share's own folder. Each step there is answered
    # 0.3 s after it is done, so the kill comes while the third photo's step waits for its
    # answer. The watcher gives up after 60 s without them, and then kills nothing.
    rm -f /tmp/undo-trash-watched
    python3 -c "
import ctypes, os, select, signal, struct, sys, time
d, pid = sys.argv[1].encode(), int(sys.argv[2])
libc = ctypes.CDLL(None, use_errno=True)
fd = libc.inotify_init()
libc.inotify_add_watch(fd, d, 0x80 | 0x100)  # IN_MOVED_TO | IN_CREATE
open('/tmp/undo-trash-watched', 'w').close()
back, end = 0, time.time() + 60
while back < 3:
    if not select.select([fd], [], [], max(0, end - time.time()))[0]:
        sys.exit(1)
    buf = os.read(fd, 65536)
    at = 0
    while at < len(buf):
        _, _, _, size = struct.unpack_from('iIII', buf, at)
        back += buf[at + 16:at + 16 + size].rstrip(b'\\0').endswith(b'.jpg')
        at += 16 + size
os.kill(pid, signal.SIGKILL)" /opt/lossy/$name $GPID &
    watcher=$!
    until_file /tmp/undo-trash-watched
    echo /$name >/tmp/lossy-slow-renames
    key ctrl+z
    wait $watcher
    killed=$?
    kill -9 $GPID 2>/dev/null; wait $GPID 2>/dev/null
    rm -f /tmp/lossy-slow-renames
    back=$(ls $d | grep -c 'jpg$')
    bare=0
    for p in $d/*.jpg; do [ -f "$p" ] && [ ! -f "$p.xmp" ] && bare=$((bare + 1)); done
    slowed=$(grep -c "^RENAME /$name/" /tmp/lossyfs.log)
    start $d; until_at_rest; quit   # a new start, which leaves the Undo as the kill left it
    # The photos, and the sidecars, each in the folder or in the trash.
    got=$(python3 - $d $trash <<'PY'
import os, sys
d, trash = sys.argv[1:]
in_trash = set(os.listdir(f"{trash}/files"))
photos = sidecars = 0
for i in range(1, 21):
    n = "%02d.jpg" % i
    photos += os.path.isfile(f"{d}/{n}") or n in in_trash
    sidecars += os.path.isfile(f"{d}/{n}.xmp") or n + ".xmp" in in_trash
print(photos, sidecars)
PY
)
    logs_left=$(find $XDG_STATE_HOME/glimt/jobs -maxdepth 1 -type f 2>/dev/null | wc -l | tr -d ' ')
    rm -rf $d $trash
    if [ $v = new ]; then
        # The kill came after a photo's step and before its sidecar's.
        expect "killed during an Undo from the trash: killed with a photo back before its sidecar" \
            "$([ $killed = 0 ] && [ $back -gt 0 ] && [ $back -lt 20 ] && [ $bare -gt 0 ] && echo yes)" yes
        expect "killed during an Undo from the trash: the share answered its steps late" \
            "$([ "$slowed" -gt 0 ] && echo yes)" yes
        expect "killed during an Undo from the trash: every photo and every sidecar in the folder or in the trash" \
            "$got" "20 20"
        expect "killed during an Undo from the trash: no log left" "$logs_left" 0
        note "new: $back back and $bare without a sidecar when killed"
    else note "old: photos, sidecars: $got ($back back, $bare bare when killed, logs $logs_left)"; fi
done

section "Glimt killed (kill -9) during a Move to Trash and a Delete: no sidecar at the name of a photo that went, nothing lost"
# F1-3. A delete forgot the marks of the files that went only in its last report, and a Move to
# Trash sent a chunk's sidecars to the trash in a second gio call after its photos. A kill left
# the stars, and the sidecars of the chunk in flight, at the names of photos that were gone, and
# a later photo of such a name showed them. The gio of the chunk in flight is killed too, as a
# logout or a power cut ends it. A Move to Trash keeps no log since 0.123 (docs/adr/0011): the
# stand-in gio waits after each sidecar, so the kill comes between a sidecar and its photo, and
# that sidecar may stay in the trash while its photo is still there, and the stars of the photos
# that went stay at their names, but no photo or sidecar is lost. The stand-in trashes as gio
# does, into the home trash with a .trashinfo written before each file moves. Delete for good
# has no program to slow it, so one sidecar lock is held from outside, as by another window,
# and the delete stops at the chunk that needs it, with the chunks before it gone. Its log
# holds only the sidecars it put aside since 0.125, so the stars of the photos that went may
# stay at their names too (docs/adr/0011), and are not counted. A photo copied, before the next
# start, to the name of one that went never gets its sidecar.
for v in new old; do
    for how in trash delete; do
        as_version $v
        mkdir -p $XDG_STATE_HOME/glimt
        # 1,000 photos, each with a sidecar and three stars. A stand-in gio trashes the files in
        # the order it is given, as gio does: into the home trash, each with its .trashinfo
        # (its path and the local time) written before it moves. It waits 20 ms after each
        # sidecar.
        d=/tmp/killed-$how-$v trash=$XDG_DATA_HOME/Trash
        rm -rf $d $trash; mkdir -p $d $trash/files $trash/info
        cat >/tmp/stub/gio <<STUB
#!/bin/sh
[ "\$1" = trash ] || exit 1
shift 2
for f; do
    n=\$(basename "\$f")
    printf '[Trash Info]\nPath=%s\nDeletionDate=%s\n' "\$f" "\$(date +%Y-%m-%dT%H:%M:%S)" \
        >$trash/info/\$n.trashinfo || exit 1
    mv "\$f" $trash/files/\$n || exit 1
    case "\$f" in *.xmp) sleep 0.02;; esac
done
STUB
        chmod +x /tmp/stub/gio
        convert -size 32x32 xc:blue $d/0001.jpg
        for i in $(seq -w 2 1000); do ln $d/0001.jpg $d/$i.jpg; done
        for i in $(seq -w 1 1000); do echo "sidecar $i" >$d/$i.jpg.xmp; done
        for i in $(seq -w 1 1000); do printf '0\t3\t%s/%s.jpg\n' $d $i; done >$MARKS
        ls $d | grep 'jpg$' >/tmp/killed-names
        config confirm_trash=false confirm_delete=false
        locker=
        if [ $how = delete ]; then
            # Sidecar lock 32 of 64 held from outside. The chunks go in the order of their
            # locks, so about half of the photos go before the delete waits for it.
            rm -f /tmp/locks-held
            python3 -c "
import fcntl, os, time
d = os.environ['XDG_RUNTIME_DIR'] + '/glimt/sidecar-locks'
os.makedirs(d, mode=0o700, exist_ok=True)
held = open(f'{d}/32', 'w')
fcntl.flock(held, fcntl.LOCK_EX)
open('/tmp/locks-held', 'w').close()
time.sleep(120)" &
            locker=$!
            until_file /tmp/locks-held
        fi
        start $d
        until_listed $d/1000.jpg
        key ctrl+a
        if [ $how = trash ]; then key Delete; else key shift+Delete; fi
        # Killed once 30 photos went, while the gio of a chunk runs, or for the delete once its
        # log holds a `done` record, so a photo went, and it waits for the held lock (a blocked
        # flock on its file in /proc/locks), up to 60 s.
        stalled=$(python3 -c "
import glob, os, signal, sys, time
d, pid, how, jobs, lock = sys.argv[1], int(sys.argv[2]), *sys.argv[3:]
gone = lambda: 1000 - sum(n.endswith('.jpg') for n in os.listdir(d))
def has_done():
    for log in glob.glob(jobs + '/*'):
        try:
            if b'\\0done\\0' in open(log, 'rb').read():
                return True
        except OSError:
            pass
    return False
def waits_at_lock():
    held = ':%d' % os.stat(lock).st_ino
    for line in open('/proc/locks'):
        f = line.split()
        if len(f) > 6 and f[1] == '->' and f[6].endswith(held):
            return True
    return False
end = time.time() + 60
if how == 'trash':
    while time.time() < end and gone() < 30:
        time.sleep(0.01)
else:
    while time.time() < end and not (has_done() and waits_at_lock()):
        time.sleep(0.1)
print('yes' if how == 'delete' and has_done() and waits_at_lock() else 'no')
os.kill(pid, signal.SIGKILL)" $d $GPID $how $XDG_STATE_HOME/glimt/jobs "$XDG_RUNTIME_DIR/glimt/sidecar-locks/32")
        wait $GPID 2>/dev/null
        pkill -9 -f /tmp/stub/gio
        [ -n "$locker" ] && { kill $locker; wait $locker 2>/dev/null; }
        # Counted once every stand-in gio has ended, and the mv it had started, which a kill of
        # the gio leaves running.
        until_ok "! pgrep -f '/tmp/stub/gio|$trash/files/'" 5
        gone=$((1000 - $(ls $d | grep -c 'jpg$')))
        # A later photo copied in, before the next start, at the name of the first that went.
        first=$(ls $d | grep 'jpg$' | comm -23 /tmp/killed-names - | head -1)
        [ -n "$first" ] && convert -size 64x64 xc:red $d/$first
        start $d; until_at_rest; quit   # a new start, which may put things right
        logs_left=$(ls $XDG_STATE_HOME/glimt/jobs $XDG_STATE_HOME/glimt/deletes 2>/dev/null | grep -cv -e '^$' -e ':$' -e '^files$' -e '^collections$' -e '^aside$' -e '^kept$')
        # Left: names of photos that went that still have a sidecar. Later: whether the
        # later photo has stars, and whether it has a sidecar. Bare: photos still there without
        # their stars or without their sidecar beside them (in the trash, or under a hidden name
        # of a delete for good). For the trash, instead: the photos and sidecars in neither the
        # folder nor the trash, and the names of photos that went with a sidecar.
        got=$(python3 - $d $MARKS "$first" $how $trash <<'PY'
import os, sys
d, marks, first, how, trash = sys.argv[1:]
if how == "trash":
    in_trash = set(os.listdir(f"{trash}/files"))
    lost = sidecar_left = 0
    for name in open("/tmp/killed-names").read().split():
        here = os.path.isfile(f"{d}/{name}") and name != first
        lost += not (here or name in in_trash)
        lost += not (os.path.isfile(f"{d}/{name}.xmp") or name + ".xmp" in in_trash)
        sidecar_left += not here and os.path.isfile(f"{d}/{name}.xmp")
    print(lost, sidecar_left)
    sys.exit()
stars = {}
for line in open(marks):
    fields = line.rstrip("\n").split("\t")
    if len(fields) == 3:
        stars[fields[2]] = fields[1]
left = bare = 0
for name in open("/tmp/killed-names").read().split():
    p = f"{d}/{name}"
    if name == first:
        continue
    if os.path.isfile(p):
        bare += stars.get(p) != "3" or not os.path.isfile(p + ".xmp")
    else:
        left += os.path.isfile(p + ".xmp")
if first:
    later = f"{int(f'{d}/{first}' in stars)} {int(os.path.isfile(f'{d}/{first}.xmp'))}"
else:
    later = "none"
print(left, later, bare)
PY
)
        rm -rf $d $trash
        if [ $v = new ] && [ $how = trash ]; then
            expect "killed during a trash: every photo and sidecar in the folder or the trash, no sidecar at a name whose photo went" \
                "$got" "0 0"
        elif [ $v = new ]; then
            # 0: no name whose photo went has a sidecar. 1 0: the later photo at such a name has
            # the stars of the one that went, which stay (docs/adr/0011), and no sidecar. 0: each
            # photo still there has its stars and its sidecar beside it.
            expect "killed during a $how: no sidecar at a name whose photo went, a later photo there with its stars and no sidecar, each photo there with both" \
                "$got" "0 1 0 0"
        fi
        if [ $v = new ]; then
            # A job that never started, or that ended before the kill, passes the lines above.
            expect "killed in the middle of the $how" \
                "$([ $gone -gt 0 ] && [ $gone -lt 1000 ] && echo yes)" yes
            [ $how = delete ] && expect "the delete waited at the held lock when killed" "$stalled" yes
            expect "killed during a $how: the next start leaves no log behind" "$logs_left" 0
            note "new: $gone gone when killed"
        else note "old: $how: left behind, later photo's, bare: $got ($gone gone when killed)"; fi
    done
done

section "The last release killed (kill -9) during a Delete for good: a start of this one keeps every photo and sidecar, none hidden, no log left; a Rename Folder goes through where no log can be written"
# Cleanup 3: a start reads the delete log of the last release. Run as "new" with the last
# release (run.sh's OLD, the tag before) killed and this release started, and as "old" with the
# last release for both, to compare. The Delete for good waits at a sidecar lock held from
# outside, as by another window, so the kill comes with the chunk that needs it noted in its
# log. Written for 0.123, it runs against 0.124 since 0.125; its Rename Folder half (a `via` log
# left by 0.123 while its marks waited) went then, as 0.124 removes that log right after both
# renames and so leaves none at that kill (maintainer's yes, 2026-12-20; the start's reading of a
# `via` log is held by unit tests). These checks cannot fail on the last release: it keeps every
# photo and removes the log too, so they are strict on the new run alone. The last check failed
# on 0.123, which refused a Rename Folder whose log it could not write where a file is at the
# folder of the logs; since 0.124 it cannot fail on the last release either.
for v in new old; do
    as_version new
    second=$BIN
    [ $v = old ] && second=/opt/glimt-old
    jobs=$XDG_STATE_HOME/glimt/jobs
    d=/tmp/upgrade-delete-$v
    rm -rf $jobs $d; mkdir -p $jobs $d
    # A Delete for good of 1,000 photos with sidecars, killed while it waits at a sidecar lock.
    convert -size 32x32 xc:blue $d/0001.jpg
    for i in $(seq -w 2 1000); do ln $d/0001.jpg $d/$i.jpg; done
    for i in $(seq -w 1 1000); do echo "sidecar $i" >$d/$i.jpg.xmp; done
    config confirm_delete=false
    rm -f /tmp/upgrade-lock-held
    python3 -c "
import fcntl, os, sys, time
os.makedirs(os.path.dirname(sys.argv[1]), mode=0o700, exist_ok=True)
held = open(sys.argv[1], 'w')
fcntl.flock(held, fcntl.LOCK_EX)
open('/tmp/upgrade-lock-held', 'w').close()
time.sleep(120)" "$XDG_RUNTIME_DIR/glimt/sidecar-locks/32" &
    upgrade_locker=$!
    until_file /tmp/upgrade-lock-held
    BIN=/opt/glimt-old
    start $d
    until_listed $d/1000.jpg
    key ctrl+a
    key shift+Delete
    # The kill comes once the delete's log holds a `done` record, so a photo went, and the
    # delete waits for the held lock (a blocked flock on its file in /proc/locks), up to 60 s.
    python3 -c "
import glob, os, sys, time
jobs, lock = sys.argv[1:]
held = ':%d' % os.stat(lock).st_ino
def has_done():
    for log in glob.glob(jobs + '/*'):
        try:
            if b'\\0done\\0' in open(log, 'rb').read():
                return True
        except OSError:
            pass
    return False
def waits_at_lock():
    for line in open('/proc/locks'):
        f = line.split()
        if len(f) > 6 and f[1] == '->' and f[6].endswith(held):
            return True
    return False
end = time.time() + 60
while time.time() < end and not (has_done() and waits_at_lock()):
    time.sleep(0.1)" $jobs "$XDG_RUNTIME_DIR/glimt/sidecar-locks/32"
    kill -9 $GPID 2>/dev/null; wait $GPID 2>/dev/null
    kill $upgrade_locker 2>/dev/null; wait $upgrade_locker 2>/dev/null
    deleted=$((1000 - $(ls $d | grep -c 'jpg$')))
    delete_logs=$(find $jobs -maxdepth 1 -type f | wc -l | tr -d ' ')
    # The start of this release (new), or of the last release again (old).
    BIN=$second
    start $d; until_at_rest; quit
    # Photos left, photos without their sidecar, hidden names, logs left.
    got="$(ls $d | grep -c 'jpg$') $(for p in $d/*.jpg; do [ -e "$p.xmp" ] || echo $p; done | wc -l | tr -d ' ') $(ls -A $d | grep -c '^\.glimt') $(find $jobs -maxdepth 1 -type f | wc -l | tr -d ' ')"
    # A Rename Folder where no log can be written: a file at the name of the folder of the logs.
    c=/tmp/upgrade-no-log-$v
    rm -rf $c $jobs; mkdir -p $c/sub; blue_photo 64x64 $c/sub/p.jpg
    touch $jobs
    start $c
    rclick sub; until_drawn "Rename Folder…"
    menu "Rename Folder…"; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 renamed; frame_drawn; xdotool key Return
    until_ok "[ -d $c/renamed ]" 10
    until_at_rest; quit
    no_log="$(ls $c | tr '\n' ' ')"
    rm -rf $c $jobs $d
    if [ $v = new ]; then
        expect "the last release killed in the middle of the Delete, its log left" \
            "$([ $deleted -gt 0 ] && [ $deleted -lt 1000 ] && echo yes) $delete_logs" "yes 1"
        expect "a start of this release: each photo left with its sidecar, none hidden, no log" \
            "$got" "$((1000 - deleted)) 0 0 0"
        expect "a Rename Folder where no log can be written: the folder renamed" "$no_log" "renamed "
    else
        note "old: photos left, without a sidecar, hidden, logs: $got ($deleted deleted, logs $delete_logs)"
        note "old: a Rename Folder where no log can be written: $no_log"
    fi
done

section "the last release killed (kill -9) during a Rename Many: a start of this one puts its plan right once"
# The job log of 0.93 took the place of the plans in renames/. A start writes every unlocked old
# plan anew as a job log and removes it, and the repair then finishes it as one of its own
# (docs/design/log-format.md, decision 3), so each photo gets its new name and its stars. Run as
# "new" with the old release killed and this one started, and as "old" with the old release's
# binary for both runs, to compare. A last release of 0.93 or later keeps its plan in jobs/,
# which a start of this one finishes the same way, so the plan is counted in either folder.
for v in new old; do
    as_version new
    second=$BIN
    [ $v = old ] && second=/opt/glimt-old
    mkdir -p $XDG_STATE_HOME/glimt
    rm -rf $XDG_STATE_HOME/glimt/jobs $XDG_STATE_HOME/glimt/renames
    # Rename Many of 2,000 photos, sorted descending to 0001…: each takes the name of another, so
    # all go through hidden names. Each photo ends with its own number, and has i % 5 + 1 stars.
    # Killed once 20 are under hidden names.
    d=/tmp/old-plan-$v
    rm -rf $d; mkdir -p $d
    convert -size 32x32 xc:blue /tmp/old-plan-base.jpg
    python3 - $d $MARKS <<'PY'
import sys
d, marks = sys.argv[1:]
base = open("/tmp/old-plan-base.jpg", "rb").read()
with open(marks, "w") as m:
    for i in range(1, 2001):
        open(f"{d}/{i:04d}.jpg", "wb").write(base + b"%d" % i)
        m.write(f"0\t{i % 5 + 1}\t{d}/{i:04d}.jpg\n")
PY
    config sort_ascending=false
    BIN=/opt/glimt-old start $d
    BIN=/opt/glimt-old until_listed $d/2000.jpg
    key ctrl+a; key ctrl+r; BIN=/opt/glimt-old until_drawn "OK (Enter)"
    key ctrl+a
    xdotool type --delay 30 '####'; sleep 0.4
    xdotool key Return
    python3 -c "
import os, signal, sys, time
d, pid = sys.argv[1], int(sys.argv[2])
end = time.time() + 60
while time.time() < end:
    if sum(n.startswith('.glimt-rename') for n in os.listdir(d)) >= 20:
        break
os.kill(pid, signal.SIGKILL)" $d $GPID
    wait $GPID 2>/dev/null
    cut=$(ls -A $d | grep -c '^\.glimt-rename')
    old_plans=$(find $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs -maxdepth 1 -type f \
        ! -name .lock 2>/dev/null | wc -l | tr -d ' ')
    BIN=$second start $d
    BIN=$second until_drawn "Finish the renaming" 30
    BIN=$second menu "Finish the renaming"
    until_ok "! ls -A $d | grep -q '^\.' && [ -z \"\$(find $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs -type f ! -name .lock)\" ]" 60
    BIN=$second until_at_rest
    BIN=$second quit
    # Named: files NNNN.jpg; renamed: NNNN.jpg holds photo 2001 - NNNN; starred: its stars on it.
    got=$(python3 - $d $MARKS <<'PY'
import os, sys
d, marks = sys.argv[1:]
base = len(open("/tmp/old-plan-base.jpg", "rb").read())
held = {}
for name in os.listdir(d):
    held[f"{d}/{name}"] = int(open(f"{d}/{name}", "rb").read()[base:] or 0)
named = sum(1 for p in held if p.endswith(".jpg") and not os.path.basename(p).startswith("."))
renamed = sum(1 for p, i in held.items() if os.path.basename(p) == f"{2001 - i:04d}.jpg")
hidden = sum(1 for p in held if os.path.basename(p).startswith("."))
starred = 0
for line in open(marks):
    fields = line.rstrip("\n").split("\t")
    if len(fields) == 3 and fields[2] in held:
        starred += fields[1] == str(held[fields[2]] % 5 + 1)
print(named, renamed, hidden, starred)
PY
)
    # The lists' lock file, renames/files/.lock, which the start takes, is no plan.
    plans=$(find $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs -type f ! -name .lock 2>/dev/null | wc -l | tr -d ' ')
    rm -rf $d
    if [ $v = new ]; then
        expect "the last release killed during Rename Many left its plan, photos under hidden names" \
            "$([ $cut -gt 0 ] && [ $old_plans -gt 0 ] && echo yes)" yes
        expect "a start of this release: each photo under its new name, none hidden, its stars on it, no plan" \
            "$got $plans" "2000 2000 0 2000 0"
    else note "old: named, renamed, hidden, starred, plans: $got $plans ($cut hidden when killed)"; fi
done

section "Glimt killed (kill -9) mid-job on a stick that is then taken out: each job log and the marks wait for it, and are put right once it is back"
# The job that a start puts right after a kill with its marks, Rename Many, on the stick at
# /mnt/stick. A Move to Trash, its Undo and Move Folder to Trash keep no log since 0.123, a
# Rename Folder only for a rename to another case of its name since 0.124, and a Delete only for
# the sidecars it put aside since 0.125, with no marks (docs/adr/0011), so they are not here.
# After the kill the stick is taken out, and its mount point stays as an empty folder, as an
# fstab mount of a share or stick does. A start then cannot tell whether the files
# went, so it keeps the log and every mark. Before 0.93 a start took the empty mount point for
# the folder and lost the marks of the files under it. Once the stick is back with the same
# device, the next start puts the job right and removes its log. The last release keeps no job
# log, so only NEW runs.
faults=yes
stick() {
    echo $1 >/tmp/stick-wanted
    until_ok "[ \"\$(mountpoint -q /mnt/stick && echo on || echo off)\" = $1 ]" 10
}
# The job logs in jobs/, not the folders beside them, and the marks with three stars.
job_logs() { find $XDG_STATE_HOME/glimt/jobs -maxdepth 1 -type f 2>/dev/null | wc -l | tr -d ' '; }
starred() { awk -F'\t' '$2 == 3' $MARKS | wc -l | tr -d ' '; }
# kill_and_take_out JOB COUNT: kills Glimt and the stand-in gio, takes the stick out, starts and
# quits Glimt elsewhere, checks that the log and the COUNT marks with stars are kept (unless
# COUNT is -), and puts the stick back. Sets LOGS_LEFT and STARRED_LEFT, what the start left.
kill_and_take_out() {
    kill -9 $GPID 2>/dev/null; wait $GPID 2>/dev/null
    pkill -9 -f /tmp/stub/gio
    local logs=$(job_logs)
    stick off
    expect "$1: the stick taken out, its mount point left empty" \
        "$(mountpoint -q /mnt/stick || ls -A /mnt/stick | wc -l | tr -d ' ')" 0
    start /tmp/stick-elsewhere; until_at_rest; quit
    LOGS_LEFT=$(job_logs) STARRED_LEFT=$(starred)
    [ "$2" = - ] || expect "$1 killed, started without the stick: the log kept, every mark kept" \
        "$logs $LOGS_LEFT $STARRED_LEFT" "1 1 $2"
    stick on
}
if ! mountpoint -q /mnt/stick; then
    fail "no stick at /mnt/stick: run.sh's containers need --privileged to mount it"
else
    mkdir -p /tmp/stick-elsewhere $XDG_STATE_HOME/glimt
    # Rename Many of 2,000 photos on the stick, sorted descending to 0001…: each takes the name
    # of another, so all go through hidden names. Each photo ends with its own number, and has
    # i % 5 + 1 stars. Killed once 20 are under hidden names.
    d=/mnt/stick/many
    rm -rf $d $XDG_STATE_HOME/glimt/jobs; mkdir -p $d
    convert -size 32x32 xc:blue /tmp/stick-base.jpg
    python3 - $d $MARKS <<'PY'
import sys
d, marks = sys.argv[1:]
base = open("/tmp/stick-base.jpg", "rb").read()
with open(marks, "w") as m:
    for i in range(1, 2001):
        open(f"{d}/{i:04d}.jpg", "wb").write(base + b"%d" % i)
        m.write(f"0\t{i % 5 + 1}\t{d}/{i:04d}.jpg\n")
PY
    config sort_ascending=false
    start $d
    key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
    xdotool type --delay 30 '####'; sleep 0.4
    xdotool key Return
    python3 -c "
import os, sys, time
d = sys.argv[1]
end = time.time() + 60
while time.time() < end:
    if sum(n.startswith('.glimt-rename') for n in os.listdir(d)) >= 20:
        break" $d
    cut=$(ls -A $d | grep -c '^\.glimt-rename')
    kill_and_take_out "Rename Many" 400
    # Its marks have stars of 1 to 5, three on 400 of them: all 2,000 are counted here.
    expect "Rename Many killed, started without the stick: every mark kept" \
        "$(awk -F'\t' 'NF == 3' $MARKS | wc -l | tr -d ' ')" 2000
    start $d
    until_drawn "Finish the renaming" 30
    menu "Finish the renaming"
    until_ok "! ls -A $d | grep -q '^\.' && [ \$(find $XDG_STATE_HOME/glimt/jobs -maxdepth 1 -type f | wc -l) = 0 ]" 60
    until_at_rest
    quit
    got=$(python3 - $d $MARKS <<'PY'
import os, sys
d, marks = sys.argv[1:]
base = len(open("/tmp/stick-base.jpg", "rb").read())
held = {f"{d}/{n}": int(open(f"{d}/{n}", "rb").read()[base:] or 0) for n in os.listdir(d)}
renamed = sum(1 for p, i in held.items() if os.path.basename(p) == f"{2001 - i:04d}.jpg")
starred = 0
for line in open(marks):
    fields = line.rstrip("\n").split("\t")
    if len(fields) == 3 and fields[2] in held:
        starred += fields[1] == str(held[fields[2]] % 5 + 1)
print(len(held), renamed, starred)
PY
)
    expect "Rename Many killed, the stick back: each photo under its new name with its stars, the plan gone" \
        "$got $(job_logs)" "2000 2000 2000 0"
    expect "killed in the middle of Rename Many" "$([ $cut -gt 0 ] && echo yes)" yes
    rm -rf $d /tmp/stick-elsewhere
fi

section "a keyword save that fails, then Ctrl+Q at once: the failure shown, the window stays open"
# EDGES-1. Closing waits for the sidecar write, and the write then fails: in a read-only folder,
# and on a read-only sidecar. Every sidecar lock is held from outside for a moment, as by another
# window, so the write is still waiting when Ctrl+Q comes.
for v in new old; do
    as_version $v
    for kind in folder sidecar; do
        d=/tmp/close-failed-$v-$kind
        rm -rf $d; mkdir -p $d
        convert -size 300x200 xc:blue $d/a.jpg
        if [ $kind = sidecar ]; then
            printf '<x:xmpmeta xmlns:x="adobe:ns:meta/"/>\n' >$d/a.jpg.xmp
            chmod 444 $d/a.jpg.xmp
        else chmod 555 $d; fi
        before=$(ls -A $d | tr '\n' ' ')$(cat $d/a.jpg.xmp 2>/dev/null)
        printf 'Animals\n' >$XDG_CONFIG_HOME/glimt/keywords
        config info_panel=true
        rm -f /tmp/locks-held
        python3 -c "
import fcntl, os, time
d = os.environ['XDG_RUNTIME_DIR'] + '/glimt/sidecar-locks'
os.makedirs(d, mode=0o700, exist_ok=True)
held = [open(f'{d}/{i}', 'w') for i in range(64)]
for f in held:
    fcntl.flock(f, fcntl.LOCK_EX)
open('/tmp/locks-held', 'w').close()
time.sleep(12)" &
        locker=$!
        until_file /tmp/locks-held
        start $d/a.jpg
        for x in $(seq 1100 4 1240); do xdotool mousemove $x 500; done
        sleep 1
        menu Animals; key ctrl+q
        # The window got the Ctrl+Q when it says that it closes when the work is done: no other
        # notice comes while the locks are held. Only then does a window still there wait.
        waits=
        until_notice close-asked-$v-$kind 3 && waits=$(kill -0 $GPID 2>/dev/null && echo waits)
        wait $locker
        sleep 3
        open=$(kill -0 $GPID 2>/dev/null && echo open || echo closed)
        # The close notice is still on screen, so the failure is found by its own text.
        told=1
        for i in $(seq 6); do
            grep -q "The keyword could not be saved" /tmp/glimt.err && { told=0; break; }
            sleep 0.5
        done
        shot close-failed-$v-$kind
        quit
        chmod 755 $d
        after=$(ls -A $d | tr '\n' ' ')$(cat $d/a.jpg.xmp 2>/dev/null)
        got="$waits $open $([ $told = 0 ] && echo told) $([ "$before" = "$after" ] && echo kept)"
        if [ $v = new ]; then
            expect "a read-only $kind, Ctrl+Q while the keyword waits: open, the failure shown, nothing changed" \
                "$got" "waits open told kept"
        else note "old, read-only $kind: $got"; fi
        rm -rf $d
    done
done

section "the trash failing partway, its disk full or gio failing: each photo there or in the trash, told, Undo puts back what went"
# FAULT-1. Trash is the everyday delete. A trash cut short leaves some photos in the trash and
# some in place: each must be in one of the two whole, with its sidecar, and Undo must bring
# back the ones that went with their stars.
faults=yes
if ! grep -q " $disk ext2 " /proc/mounts; then
    fail "no ext2 at $disk: run.sh's containers need --privileged for its loop device"
else
    for v in new old; do
        for fault in full gio; do
            as_version $v
            rm -f $disk/.fill
            if [ $fault = full ]; then
                # The photos on the small disk, whose own trash gio uses, as on a USB stick. It
                # moves each photo there after it wrote the photo's .trashinfo, a block of it.
                d=$disk/trash-$v trash=$disk/.Trash-$(id -u)
                rm -rf $trash /tmp/stub/gio; mkdir -p -m 700 $trash/files $trash/info
            else
                # gio that trashes the others and fails on the photo stuck-b.jpg, as on a file it
                # cannot move. Its sidecar goes, as with the real gio, so Glimt must take it back.
                d=$H/trash-$v
                cat >/tmp/stub/gio <<'STUB'
#!/bin/sh
[ "$1" = trash ] || exec /usr/bin/gio "$@"
shift; [ "$1" = -- ] && shift
status=0
for f; do
    case ${f##*/} in
        stuck-*.jpg) echo "gio: $f: Permission denied" >&2; echo "$f" >>/tmp/gio-refused; status=2 ;;
        *) /usr/bin/gio trash -- "$f" || status=2 ;;
    esac
done
exit $status
STUB
                chmod +x /tmp/stub/gio
                rm -f /tmp/gio-refused
                trash=$XDG_DATA_HOME/Trash
                rm -rf $trash
            fi
            rm -rf $d; mkdir -p $d $XDG_STATE_HOME/glimt
            names="a.jpg stuck-b.jpg c.jpg"
            for f in $names; do
                blue_photo 300x200 $d/$f
                echo "sidecar of $f" >$d/$f.xmp
                printf '0\t3\t%s/%s\n' $d $f
            done >$MARKS
            sums=$(cd $d && for f in $names; do md5sum $f $f.xmp; done)
            marks=$(sort $MARKS)
            config confirm_trash=false
            start $d
            # The disk full but for four blocks, one for each .trashinfo. Glimt trashes the three
            # photos first and then their sidecars, so all three photos fit and only a.jpg's
            # sidecar does. A photo whose sidecar cannot follow is taken back out of the trash,
            # so a.jpg goes with its sidecar and the others stay. With one block, no photo went
            # with its sidecar, and nothing was left partway.
            [ $fault = full ] && leave_free 16384 $disk
            key ctrl+a; key ctrl+d
            until_error_notice trash-$fault-$v 20; told=$?
            sleep 2
            # Where each photo and sidecar is: here, in the trash with its .trashinfo, or lost.
            places=$(for f in $names; do for g in $f $f.xmp; do
                if [ -e $d/$g ]; then echo "$g:here"
                elif [ -e $trash/files/$g ] && [ -e $trash/info/$g.trashinfo ]; then echo "$g:trash"
                else echo "$g:lost"; fi
            done; done | tr '\n' ' ')
            whole=$(cd $d && for f in $names; do for g in $f $f.xmp; do
                [ -e $g ] && md5sum $g || (cd $trash/files 2>/dev/null && md5sum $g 2>/dev/null)
            done; done)
            rm -f $disk/.fill
            key ctrl+z
            until_ok "[ \$(ls $d | wc -l) = 6 ]" 20
            sleep 2
            back=$(ls -A $d | tr '\n' ' ')
            quit
            # A photo whose .trashinfo was made but which did not go leaves an entry that names
            # no file, and a file without its .trashinfo cannot be put back by a file manager.
            strays=$(cd $trash/info 2>/dev/null && for i in *.trashinfo; do
                [ -e "$i" ] && [ ! -e "../files/${i%.trashinfo}" ] && echo "$i"; done | tr '\n' ' ')
            got="$(echo "$places" | grep -q lost && echo lost || echo "none lost")"
            got="$got,$(echo "$places" | grep -q ':here' && echo "$places" | grep -q ':trash' && echo partway)"
            got="$got,$([ "$whole" = "$sums" ] && echo whole),$([ $told = 0 ] && echo told)"
            undone="$back,$([ "$(sort $MARKS)" = "$marks" ] && echo "stars kept")"
            if [ $v = new ]; then
                if [ $fault = gio ]; then
                    expect "gio failed on stuck-b.jpg (the control)" "$(grep -c '/stuck-b\.jpg$' /tmp/gio-refused 2>/dev/null)" 1
                    expect "trash, gio: the sidecar of the photo gio refused is back beside it" \
                        "$(echo "$places" | grep -o 'stuck-b\.jpg\.xmp:[a-z]*')" stuck-b.jpg.xmp:here
                fi
                expect "trash, $fault: each photo and sidecar in place or in the trash, whole, told" \
                    "$got" "none lost,partway,whole,told"
                expect_empty "trash, $fault: no .trashinfo of a file not in the trash" "$strays"
                expect "trash, $fault: Ctrl+Z puts back what went, the stars kept" "$undone" \
                    "a.jpg a.jpg.xmp c.jpg c.jpg.xmp stuck-b.jpg stuck-b.jpg.xmp ,stars kept"
            else note "old, $fault: $places; $got; strays '$strays'; after Ctrl+Z: $undone"; fi
            rm -rf $d $trash
        done
    done
fi

section "Glimt's own files on a full disk: the marks file, a collection, Rename Many's plan; nothing lost, told"
# FAULT-2. The marks file holds every star of every photo and is written whole, and so is a
# collection. A write that fails must leave the file as it was and be told. Rename Many on a full
# state folder cannot write its plan: the photos must still each keep their own stars.
faults=yes
if ! grep -q " $full tmpfs " /proc/mounts; then
    fail "no tmpfs at $full: run.sh's containers need --privileged to mount it"
else
    for v in new old; do
        rm -f $full/.fill
        rm -rf $full/state-$v $full/data-$v
        as_version $v $full/state-$v $full/data-$v
        mkdir -p $XDG_STATE_HOME/glimt
        d=/tmp/own-full-$v
        rm -rf $d; mkdir -p $d
        blue_photo 300x200 $d/a.jpg
        # 10,000 photos with stars, a.jpg among them.
        python3 -c "
import sys
with open(sys.argv[1], 'w') as m:
    for i in range(10000):
        m.write(f'0\t2\t/tmp/elsewhere/{i:05d}.jpg\n')
    m.write('0\t1\t$d/a.jpg\n')" $MARKS
        sum=$(md5sum <$MARKS)
        config
        start $d/a.jpg
        leave_free 0
        key alt+3
        until_error_notice own-marks-$v; told=$?
        sleep 1
        kept=$([ "$(md5sum <$MARKS)" = "$sum" ] && echo kept)
        failed=$(grep -c "Could not save .*marks" /tmp/glimt.err)
        # The control: with room again, the next star is saved, and the other stars with it.
        rm -f $full/.fill
        key alt+4
        until_ok "grep -q '^0	4	$d/a.jpg\$' $MARKS"
        saved="$(grep -c "^0	4	$d/a.jpg\$" $MARKS) $(grep -c '^0	2	/tmp/elsewhere/' $MARKS)"
        quit
        if [ $v = new ]; then
            expect "the marks file on a full disk: as it was, the failure told" \
                "$kept $failed $([ $told = 0 ] && echo told)" "kept 1 told"
            expect "with room again, the star saved and the 10,000 others kept (the control)" \
                "$saved" "1 10000"
        else note "old, the marks file: '$kept' $failed told=$told; then $saved"; fi

        # A collection of 2,000 photos on the full disk, one taken out of it with Delete.
        c=$XDG_DATA_HOME/glimt/collections
        rm -f $full/.fill
        mkdir -p $d/c $c
        for i in $(seq -w 1 2000); do ln $d/a.jpg $d/c/$i.jpg; done
        { echo '#GQview collection'; for i in $(seq -w 1 2000); do echo "\"$d/c/$i.jpg\""; done; } >$c/Big.gqv
        sum=$(md5sum <$c/Big.gqv)
        start $c/Big.gqv
        leave_free 0
        key Delete
        until_error_notice own-collection-$v; told=$?
        sleep 1
        kept=$([ "$(md5sum <$c/Big.gqv)" = "$sum" ] && echo kept)
        failed=$(grep -c "Could not save the collection" /tmp/glimt.err)
        rm -f $full/.fill
        key Delete
        until_ok "[ \$(grep -c '^\"' $c/Big.gqv) -lt 2000 ]"
        left=$(grep -c '^"' $c/Big.gqv)
        quit
        if [ $v = new ]; then
            expect "a collection on a full disk: as it was, the failure told" \
                "$kept $failed $([ $told = 0 ] && echo told)" "kept 1 told"
            expect "with room again, Delete takes one out (the control)" \
                "$([ $left -ge 1998 ] && [ $left -lt 2000 ] && echo yes)" yes
        else note "old, the collection: '$kept' $failed told=$told; then $left left"; fi
        rm -rf $d/c $c

        # Rename Many of 20 photos with stars, named so that each takes another's name, while
        # the state folder, where its plan goes, is full.
        rm -f $full/.fill
        for i in $(seq -w 1 20); do
            convert -size 64x64 xc:blue -set comment "photo $i" $d/$i.jpg
            printf '0\t%d\t%s/%s.jpg\n' $((10#$i % 5 + 1)) $d $i
        done >$MARKS
        rm -f $d/a.jpg
        rm -rf $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs
        config sort_ascending=false
        start $d
        leave_free 0
        key ctrl+a; key ctrl+r; until_drawn "OK (Enter)"; key ctrl+a
        xdotool type --delay 30 '##'; sleep 0.4
        key Return
        until_error_notice own-rename-$v 20; told=$?
        sleep 3
        quit
        rm -f $full/.fill
        # Each photo by its comment: its name now, and the stars the marks file gives that name.
        got=$(python3 - $d $MARKS <<'PY'
import os, subprocess, sys
d, marks = sys.argv[1:]
stars = {}
for line in open(marks):
    f = line.rstrip("\n").split("\t")
    if len(f) == 3:
        stars[f[2]] = int(f[1])
names = sorted(n for n in os.listdir(d))
held, right = 0, 0
renamed = 0
for n in names:
    c = subprocess.run(["identify", "-format", "%c", f"{d}/{n}"], capture_output=True, text=True).stdout
    if not c.startswith("photo "):
        continue
    i = int(c.split()[1])
    held += 1
    renamed += n != f"{i:02d}.jpg"
    right += stars.get(f"{d}/{n}") == i % 5 + 1
print(held, right, "renamed" if renamed else "not-renamed", len(names))
PY
)
        # The plans and their lists of files, not the folder that holds the lists.
        plans=$(find $XDG_STATE_HOME/glimt/renames $XDG_STATE_HOME/glimt/jobs -type f 2>/dev/null | wc -l | tr -d ' ')
        failed=$(grep -c "without its plan\|Could not save" /tmp/glimt.err)
        if [ $v = new ]; then
            expect "Rename Many with a full state folder: every photo there, its own stars on it, no plan left" \
                "$(echo $got | cut -d' ' -f1,2,4) $plans" "20 20 20 0"
            expect "Rename Many with a full state folder: told" \
                "$([ $told = 0 ] && [ $failed -gt 0 ] && echo told)" told
            note "new: $got; told: $(grep -m1 "without its plan" /tmp/glimt.err | cut -c1-100)"
        else note "old, Rename Many: held, stars right, renamed, files: $got; plans $plans; told=$told"; fi
        rm -rf $d $XDG_STATE_HOME $XDG_DATA_HOME
    done
fi

section "a photo and its sidecar split by a full disk during a Move and a Copy: never one without the other"
# FAULT-3. The target has room for the photo and not for its sidecar (or the other way round).
# The photo must not be left at the target without its keywords and stars unless the user is
# told, and the source must keep both.
faults=yes
if ! grep -q " $full tmpfs " /proc/mounts; then
    fail "no tmpfs at $full: run.sh's containers need --privileged to mount it"
else
    for v in new old; do
        as_version $v
        mkdir -p $XDG_STATE_HOME/glimt
        for op in move copy; do
            rm -f $full/.fill
            d=/tmp/split-$op-$v to=$full/split-$op-$v
            rm -rf $d $to; mkdir -p $d $to
            blue_photo 800x600 $d/a.jpg
            echo "sidecar of a" >$d/a.jpg.xmp
            printf '0\t4\t%s/a.jpg\n' $d >$MARKS
            photo=$(md5sum <$d/a.jpg) side=$(md5sum <$d/a.jpg.xmp)
            # Room for the photo's pages and not one more. The control: the photo alone fits,
            # and its sidecar then does not.
            room=$(( ($(stat -c %s $d/a.jpg) + 4095) / 4096 * 4096 ))
            leave_free $room
            control=$(cp $d/a.jpg $to/control 2>/dev/null && ! cp $d/a.jpg.xmp $to/control.xmp 2>/dev/null && echo split)
            rm -f $to/control $to/control.xmp
            config
            start $d/a.jpg
            answer $to
            if [ $op = move ]; then key ctrl+m; else key ctrl+c; fi
            until_error_notice split-$op-$v 20; told=$?
            sleep 2
            # The control that Glimt put the photo at the target before its sidecar failed
            # there, and so took the photo back: else the check passes on a Move that never
            # reached the target.
            reached=$(grep -c "$to/a.jpg.xmp: .*$d/a.jpg stays where it was, with its sidecar" /tmp/glimt.err)
            quit
            rm -f $full/.fill
            # Each folder: P for the photo whole there, S for its sidecar whole there.
            at() { echo "$([ "$(md5sum <$1/a.jpg 2>/dev/null)" = "$photo" ] && echo P)$([ "$(md5sum <$1/a.jpg.xmp 2>/dev/null)" = "$side" ] && echo S)"; }
            from=$(at $d) there=$(at $to)
            stars=$(for p in $d $to; do [ -e $p/a.jpg ] && grep -c "^0	4	$p/a.jpg\$" $MARKS; done | awk '{ s += $1 } END { print s + 0 }')
            hidden=$(ls -A $to | grep -c '^\.')
            # Together: in each folder the photo with its sidecar or neither; somewhere at all;
            # the stars on a photo there; no hidden part left.
            together=$( { [ "$from" = PS ] || [ "$from" = "" ]; } && { [ "$there" = PS ] || [ "$there" = "" ]; } \
                && [ "$from$there" != "" ] && [ "${stars:-0}" -ge 1 ] && [ $hidden = 0 ] && echo together)
            if [ $v = new ]; then
                expect "$op split by a full disk: the photo alone fits (the control)" "$control" split
                expect "$op split by a full disk: Glimt put the photo there first (the control)" \
                    "$([ "$reached" -ge 1 ] && echo yes)" yes
                expect "$op split by a full disk: the photo with its sidecar and stars, told" \
                    "$together $([ $told = 0 ] && echo told)" "together told"
                note "new, $op: source '$from', target '$there', stars $stars, hidden $hidden"
                note "new, $op told: $(grep -m1 'failed' /tmp/glimt.err | cut -c1-100)"
            else note "old, $op: source '$from', target '$there', stars $stars, hidden $hidden, told=$told"; fi
            rm -rf $d $to
        done
    done
fi

section "a Move to another disk whose unlink of the source is refused: the photo kept, its stars on it, told"
# FAULT-4. A read-only card: the copy goes through, and the source cannot be removed. The photo
# that stays keeps its sidecar and stars, and a copy left at the target has its sidecar too.
faults=yes
if ! grep -q " $full tmpfs " /proc/mounts; then
    fail "no tmpfs at $full: run.sh's containers need --privileged to mount it"
else
    for v in new old; do
        as_version $v
        rm -f $full/.fill
        mkdir -p $XDG_STATE_HOME/glimt
        d=$full/refused-$v to=/tmp/refused-to-$v
        rm -rf $d $to; mkdir -p $d $to
        blue_photo 300x200 $d/a.jpg
        echo "sidecar of a" >$d/a.jpg.xmp
        printf '0\t4\t%s/a.jpg\n' $d >$MARKS
        photo=$(md5sum <$d/a.jpg) side=$(md5sum <$d/a.jpg.xmp)
        chmod 555 $d
        control=$(touch $d/x 2>/dev/null || echo refused)
        config
        start $d/a.jpg
        answer $to
        key ctrl+m
        until_error_notice refused-$v 20; told=$?
        sleep 2
        # The control that the photo was copied to the target and only its unlink at the
        # source refused, which is told by the target's name: a Move refused before the copy
        # names the source or another error.
        reached=$(grep -c "$to/a.jpg: Permission denied" /tmp/glimt.err)
        at() { echo "$([ "$(md5sum <$1/a.jpg 2>/dev/null)" = "$photo" ] && echo P)$([ "$(md5sum <$1/a.jpg.xmp 2>/dev/null)" = "$side" ] && echo S)"; }
        from=$(at $d) there=$(at $to)
        stars=$(grep -c "^0	4	$d/a.jpg\$" $MARKS)
        hidden=$(ls -A $to | grep -c '^\.')
        key ctrl+z; sleep 3
        undone="source '$(at $d)', target '$(at $to)'"
        quit
        chmod 755 $d
        if [ $v = new ]; then
            expect "the source's folder refuses a change (the control)" "$control" refused
            expect "a Move whose unlink is refused: the photo reached the target first (the control)" \
                "$([ "$reached" -ge 1 ] && echo yes)" yes
            expect "a Move whose unlink is refused: the photo and sidecar kept there, the stars on it, told" \
                "$from $stars $([ $told = 0 ] && echo told)" "PS 1 told"
            expect "a Move whose unlink is refused: the target has the photo with its sidecar or neither" \
                "$( { [ "$there" = PS ] || [ "$there" = "" ]; } && [ $hidden = 0 ] && echo yes)" yes
            note "new: target '$there'; after Ctrl+Z: $undone"
        else note "old: source '$from', target '$there', stars $stars, told=$told; after Ctrl+Z: $undone"; fi
        rm -rf $d $to
    done
fi

section "a read that fails (EIO) during a Copy, a Move, Copy for Sharing and Save As: the photo kept, no part left, told"
# FAULT-5. lossyfs fails each read of bad-* past its first 256 KiB while /tmp/lossy-eio is
# there. The photo is shown first, with the reads whole; then the operation's reads fail.
faults=yes
if ! grep -q " $lossy fuse" /proc/mounts; then
    fail "no FUSE file system at $lossy: run.sh's containers need --privileged for /dev/fuse"
    tail -5 /tmp/lossyfs.log 2>/dev/null | sed 's/^/     /'
else
    for v in new old; do
        as_version $v
        mkdir -p $XDG_STATE_HOME/glimt
        for op in copy move sharing save-as; do
            rm -f /tmp/lossy-eio
            back=/opt/lossy/eio-$op-$v src=$lossy/eio-$op-$v to=/tmp/eio-to-$op-$v
            rm -rf $back $to; mkdir -p $back $to
            blue_photo 1600x1200 $back/bad-a.jpg
            echo "sidecar of a" >$back/bad-a.jpg.xmp
            printf '0\t4\t%s/bad-a.jpg\n' $src >$MARKS
            sums=$(cd $back && md5sum bad-a.jpg bad-a.jpg.xmp)
            config
            start $src/bad-a.jpg
            # The reads fail from the operation's last step on, after its dialog read the tags.
            case $op in
                copy) answer $to; touch /tmp/lossy-eio; key ctrl+c ;;
                move) answer $to; touch /tmp/lossy-eio; key ctrl+m ;;
                sharing)
                    answer $to
                    remote select $src/bad-a.jpg >/dev/null; sleep 1
                    # Remove All is drawn once the dialog has read the tags.
                    menu File "Copy for Sharing…"; until_drawn "Remove All" 30
                    touch /tmp/lossy-eio; menu "Copy…" ;;
                save-as)
                    answer $to/b.jpg
                    key ctrl+shift+s; until_drawn "Save…"
                    touch /tmp/lossy-eio; menu "Save…" ;;
            esac
            until_error_notice eio-$op-$v 20; told=$?
            sleep 2
            rm -f /tmp/lossy-eio
            quit
            eio=$(grep -c "^EIO-READ /eio-$op-$v/bad-a.jpg\$" /tmp/lossyfs.log)
            got="$([ "$(cd $back && md5sum bad-a.jpg bad-a.jpg.xmp)" = "$sums" ] && echo kept)"
            got="$got,$(ls -A $to | tr '\n' ' '),$(grep -c "^0	4	$src/bad-a.jpg\$" $MARKS)"
            got="$got,$([ $told = 0 ] && echo told)"
            if [ $v = new ]; then
                expect "$op: a read of the photo failed (the control)" "$([ $eio -gt 0 ] && echo EIO)" EIO
                expect "$op with a read that fails: the photo and sidecar kept, nothing at the target, the stars kept, told" \
                    "$got" "kept,,1,told"
            else note "old, $op: $got (EIO answered $eio times)"; fi
            rm -rf $back $to
        done
    done
fi

section "a tree listed: the status bar counts the folders and images read so far"
# lossyfs holds every look at a path that a line of /tmp/lossy-stall starts. The tree has four
# folders, a with two images, b with only an empty folder w, c with three images and d with only
# an empty folder w, and it is listed with its subfolders. The walk reads the folders in name
# order and counts a folder when it opens it, so it is held looking at b/w with the top, a and b
# opened and a's two images found, and, once b/w is let go, at d/w with six folders and five
# images. Each hold is waited for in lossyfs's log and each count by its text on the screen, so
# no wait is timed. 0.102.0 said "Reading folder…" until the whole tree was read.
faults=yes
if ! grep -q " $lossy fuse" /proc/mounts; then
    fail "no FUSE file system at $lossy: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        back=/opt/lossy/counted-tree-$v d=$lossy/counted-tree-$v
        rm -rf $back; mkdir -p $back/a $back/b/w $back/c $back/d/w
        for k in 1 2; do convert -size 64x64 xc:red $back/a/$k.png; done
        for k in 3 4 5; do convert -size 64x64 xc:lime $back/c/$k.png; done
        config show_subfolders=true thumbnails=false
        printf '%s\n' /counted-tree-$v/b/w /counted-tree-$v/d/w >/tmp/lossy-stall
        start $d
        until_ok "grep -q '^STALL /counted-tree-$v/b/w' /tmp/lossyfs.log" 30
        until_ok "[ -n \"\$(where 'Reading folders… 3 folders, 2 images')\" ]" 10 &&
            got=first || got=
        echo /counted-tree-$v/d/w >/tmp/lossy-stall
        until_ok "grep -q '^STALL /counted-tree-$v/d/w' /tmp/lossyfs.log" 30
        until_ok "[ -n \"\$(where 'Reading folders… 6 folders, 5 images')\" ]" 10 &&
            got="$got second"
        held="$(grep -c "^STALL /counted-tree-$v/[bd]/w" /tmp/lossyfs.log)"
        rm -f /tmp/lossy-stall
        until_listed $d/c/5.png
        quit
        if [ $v = new ]; then
            expect "the share held the walk at b/w and at d/w" "$held" 2
            expect "the counts while b/w and then d/w were held" "$got" "first second"
        else note "old: '$got', held $held"; fi
        rm -rf $back
    done
fi

section "Include Subfolders on a share with a folder that cannot be read, whose time changes at each look: the tree is read once"
# #382. On cifs a folder without access answered a new modification time at each look. 0.119
# watched it, and each look read it again, which failed and had the whole tree read again, from
# the start, for ever. $share's lossyfs answers a new time at each look at locked (chmod 000, so
# the tester cannot read it) and logs it (TICK), logs each look at the open folder (LOOK), which
# the watcher makes every second, and logs each read of c (READDIR, as /tmp/lossy-slow names
# it), which only a walk of the whole tree makes. Ten looks of the watcher are ten seconds in
# which 0.119 read the tree again several times. On a share the sizes are not summed, so a walk
# for them reads no folder.
faults=yes
if ! grep -q " $share fuse.sshfs" /proc/mounts; then
    fail "no FUSE share at $share: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        back=/opt/lossy/ticking-$v d=$share/ticking-$v log=/tmp/sharefs.log
        rm -rf $back; mkdir -p $back/a $back/c $back/locked
        convert -size 64x64 xc:red $back/a/1.png; convert -size 64x64 xc:lime $back/c/2.png
        chown -R tester: $back 2>/dev/null; chmod 000 $back/locked
        echo /ticking-$v/locked >/tmp/lossy-tick
        echo /ticking-$v >/tmp/lossy-looked
        echo /ticking-$v/c >/tmp/lossy-slow
        config show_subfolders=true thumbnails=false
        looks_before=$(grep -c "^LOOK /ticking-$v\$" $log)
        start $d
        until_listed $d/c/2.png 30
        until_ok "[ \$(grep -c '^LOOK /ticking-$v\$' $log) -ge $((looks_before + 10)) ]" 60
        ticks=$(grep -c "^TICK /ticking-$v/locked\$" $log)
        reads=$(grep -c "^READDIR /ticking-$v/c " $log)
        quit
        rm -f /tmp/lossy-tick /tmp/lossy-looked /tmp/lossy-slow
        chmod 755 $back/locked; rm -rf $back
        if [ $v = new ]; then
            expect "the share answered a new time for the locked folder" "$([ $ticks -ge 1 ] && echo yes)" yes
            expect "the tree read once in ten seconds of the watcher" "$reads" 1
        else note "old: the tree read $reads times, $ticks new times of the locked folder"; fi
    done
fi

section "a tree on a share: changes in two folders read only those two, and none is read while a delete runs"
# #418. Changes in two subfolders read the deepest folder that held both, here the whole tree
# with quiet, in which nothing changes, and a long delete had that done again and again.
# $share's lossyfs logs each read of quiet and e (READDIR, as /tmp/lossy-slow names them) and
# each look of the watcher at the folders of /tmp/lossy-looked (LOOK).
# First the reading of a is held at a new folder a/hold (STALL) while c/d and e change, so that
# both changes wait for the same next read. 0.126 then read the whole tree. Then the delete of
# z/4.png is held after the file went (UNLINK), so that z has changed, and e changes too: the two
# folders for which 0.126 read the whole tree again. The new version reads neither before the
# delete is answered. 5.png, listed after that, shows that the change was kept and read.
# Fifteen looks at the open folder are at least fifteen seconds, longer than the rest after the
# short read before them.
faults=yes
changed_folders_looks() { grep -c "^LOOK $1\$" /tmp/sharefs.log; }
changed_folders_reads() { grep -c "^READDIR $1 " /tmp/sharefs.log; }
# changed_folders_seen TREE FOLDER...: waits until the watcher has looked at each folder since
# now, and then twice at the tree, after which it has told the window what changed.
changed_folders_seen() {
    local tree=$1 folder before
    shift
    for folder in "$@"; do
        before=$(changed_folders_looks $folder)
        until_ok "[ \$(changed_folders_looks $folder) -gt $before ]" 60 ||
            never_came "the watcher's look at $folder"
    done
    before=$(changed_folders_looks $tree)
    until_ok "[ \$(changed_folders_looks $tree) -ge $((before + 2)) ]" 60 ||
        never_came "the watcher's looks at $tree"
}
if ! grep -q " $share fuse.sshfs" /proc/mounts; then
    fail "no FUSE share at $share: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        t=/changed-$v back=/opt/lossy/changed-$v d=$share/changed-$v log=/tmp/sharefs.log
        rm -rf $back; mkdir -p $back/a $back/c/d $back/e $back/quiet $back/z
        for f in a/1 c/d/2 e/3 quiet/3 z/4; do convert -size 64x64 xc:red $back/$f.png; done
        chown -R tester: $back 2>/dev/null
        printf '%s\n' $t $t/a $t/c/d $t/e >/tmp/lossy-looked
        printf '%s\n' $t/quiet $t/e >/tmp/lossy-slow
        config show_subfolders=true thumbnails=false confirm_delete=false
        start $d
        until_listed $d/z/4.png 60 || never_came "the tree's list"
        read_first=$(changed_folders_reads $t/quiet)

        echo $t/a/hold >/tmp/lossy-stall
        mkdir $back/a/hold
        until_ok "grep -q '^STALL $t/a/hold' $log" 60 || never_came "the held read of a"
        convert -size 64x64 xc:lime $back/c/d/6.png
        convert -size 64x64 xc:lime $back/e/7.png
        changed_folders_seen $t $t/c/d $t/e
        rm -f /tmp/lossy-stall
        until_listed $d/c/d/6.png 120 || never_came "c/d/6.png in the list"
        until_listed $d/e/7.png 60 && two=listed || two=
        two="$two, quiet read $(( $(changed_folders_reads $t/quiet) - read_first )) times"

        until_listed $d/z/4.png 60
        quiet_before=$(changed_folders_reads $t/quiet) e_before=$(changed_folders_reads $t/e)
        echo $t/z/4.png >/tmp/lossy-hold-unlink
        key shift+Delete
        until_ok "grep -q '^UNLINK $t/z/4.png' $log" 30 || never_came "the held delete"
        convert -size 64x64 xc:lime $back/e/5.png
        changed_folders_seen $t $t/e
        looks=$(changed_folders_looks $t)
        until_ok "[ \$(changed_folders_looks $t) -ge $((looks + 15)) ]" 90 ||
            never_came "fifteen looks during the delete"
        during="e read $(( $(changed_folders_reads $t/e) - e_before )) times"
        during="$during, quiet $(( $(changed_folders_reads $t/quiet) - quiet_before )) times"
        rm -f /tmp/lossy-hold-unlink
        until_listed $d/e/5.png 120 && after=listed || after=
        after="$after, quiet read $(( $(changed_folders_reads $t/quiet) - quiet_before )) times"
        quit
        rm -f /tmp/lossy-looked /tmp/lossy-slow
        gone="$([ -e $back/z/4.png ] || echo gone)"
        rm -rf $back
        if [ $v = new ]; then
            expect "the tree was read through the share, quiet once" "$read_first" 1
            expect "two folders changed during a read: both read, the rest not" "$two" \
                "listed, quiet read 0 times"
            expect "while the delete ran" "$during" "e read 0 times, quiet 0 times"
            expect "after the delete" "$after" "listed, quiet read 0 times"
            expect "the deleted file" "$gone" gone
        else note "old: two folders: $two; during the delete: $during; after it: $after"; fi
    done
fi

section "a tree listed: a thin line pulses at the bottom of the file list, and is gone after"
# lossyfs holds the walk at b/w of a tree with a (two images) and b (only an empty folder w).
# While it is held, the status bar says 'Reading folders… 3 folders, 2 images', whose noted
# place gives the status bar's row. The line is the panel's bottom 2 px, right above the status
# bar: activity_line_rows counts the rows of a strip above that row that are mostly the Dark
# theme's blue accent (b - r > 0.1; the panel is grey). The list has two names, far above the
# strip, so no selected row reaches it, and the shot after the listing sees the same strip with
# no line. The test desktop has no settings portal, so a stand-in gdbus answers nothing and the
# animations count as on; a second start, with a gdbus that says GNOME's animations are off,
# shows no line. The line waits for the desktop's answer, so the section waits for the stand-in
# to be asked about the animations (/tmp/stub/asked-animations), the last thing the desktop's
# thread asks, and then for the line on the screen, or for a screen at rest without it. 0.103.0
# asks no such thing and drew no line.
activity_line_rows() {
    local y n=0
    for y in $(seq $(($2 - 30)) $(($2 - 9))); do
        [ "$(matching $1 140x1+20+$y 'b-r>0.1')" -gt 100 ] && n=$((n + 1))
    done
    echo $n
}
faults=yes
if ! grep -q " $lossy fuse" /proc/mounts; then
    fail "no FUSE file system at $lossy: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        for animations in true false; do
            as_version $v
            rm -f /tmp/stub/asked-animations
            printf '#!/bin/sh\ncase "$*" in\n*enable-animations*) touch /tmp/stub/asked-animations; echo "(<%s>,)" ;;\n*) exit 1 ;;\nesac\n' \
                $animations >/tmp/stub/gdbus
            chmod +x /tmp/stub/gdbus
            back=/opt/lossy/pulse-$animations-$v d=$lossy/pulse-$animations-$v
            rm -rf $back; mkdir -p $back/a $back/b/w
            for k in 1 2; do convert -size 64x64 xc:red $back/a/$k.png; done
            config show_subfolders=true thumbnails=false theme=Dark
            echo /pulse-$animations-$v/b/w >/tmp/lossy-stall
            start $d
            until_ok "grep -q '^STALL /pulse-$animations-$v/b/w' /tmp/lossyfs.log" 30
            until_ok "[ -n \"\$(where 'Reading folders… 3 folders, 2 images')\" ]" 10
            status_row="$(where 'Reading folders… 3 folders, 2 images')"
            # The answer is in once the stand-in was asked; the window takes it at its next frame.
            # With animations the line then shows within a few frames, and is looked for until
            # it does; without them nothing pulses, so the screen comes to rest without it.
            [ $v = new ] && until_ok "[ -e /tmp/stub/asked-animations ]" 30
            if [ $animations = false ] || [ $v = old ]; then settled pulse-$v-$animations
            else
                until_ok "shot pulse-$v-$animations && [ \"\$(activity_line_rows pulse-$v-$animations \${status_row#* })\" -ge 1 ]" 10
            fi
            rm -f /tmp/lossy-stall
            until_listed $d/a/2.png
            settled pulse-$v-$animations-after
            quit
            y=${status_row#* } during= after=
            if [ -n "$status_row" ]; then
                during=$(activity_line_rows pulse-$v-$animations $y)
                after=$(activity_line_rows pulse-$v-$animations-after $y)
            fi
            if [ $v = new ] && [ $animations = true ]; then
                if [ -n "$during" ] && [ "$during" -ge 1 ] && [ "$during" -le 3 ]; then
                    pass "a thin line while the tree is read ($during rows)"
                else fail "a thin line while the tree is read: '$during' rows at '$status_row'"; fi
                expect "no line once the tree is read" "$after" 0
            elif [ $v = new ]; then
                expect "no line while the tree is read, with animations off" "$during" 0
            else note "old, animations $animations: '$during' rows while read, '$after' after"; fi
            rm -rf $back
        done
    done
fi

section "a share that stops answering: the image after it is decoded, the info panel shows its own EXIF"
# STALL-1. lossyfs holds every look at and read of /stall-view-* while /tmp/lossy-stall names
# it. A link to an image there, shown, holds the one decode worker and the info panel's reader.
# Each is given up after ten seconds and another worker takes its place, so a local image shown
# after it is decoded and its own EXIF read. 0.81 waited for good, and its panel showed the EXIF
# of the image before the stalled one under every later name. That the stall held is shown by
# lossyfs's log and by c4, lime, not being on the screen two seconds after it was picked.
faults=yes
if ! grep -q " $lossy fuse" /proc/mounts; then
    fail "no FUSE file system at $lossy: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        d=/tmp/stall-view-$v back=/opt/lossy/stall-view-$v
        rm -rf $d $back; mkdir -p $d $back
        convert -size 1600x1200 xc:blue $d/a.jpg
        convert -size 1600x1200 xc:red $d/z.jpg
        exiftool -q -q -overwrite_original -GPSLatitude=59.9 -GPSLatitudeRef=N \
            -GPSLongitude=10.75 -GPSLongitudeRef=E $d/a.jpg
        exiftool -q -q -overwrite_original -GPSLatitude=40.5 -GPSLatitudeRef=N \
            -GPSLongitude=20.25 -GPSLongitudeRef=E $d/z.jpg
        for k in 1 2 3 4 5 6 7 8; do
            convert -size 400x300 xc:lime $back/c$k.png
            ln -s $lossy/stall-view-$v/c$k.png $d/c$k.png
        done
        # Without thumbnails, as the view shows the shown file's thumbnail while it is decoded,
        # and c4's, lime, made before the stall, would stand where its decode is held. The view
        # then keeps a.jpg, blue.
        config decode_threads=1 preload=1 info_panel=true thumbnails=false
        start $d/a.jpg
        gps() { remote info $1 | sed -n 's/^exif.gps\t//p'; }
        gps_a=$(gps $d/a.jpg) gps_z=$(gps $d/z.jpg)
        until_ok "[ -n \"\$(where '$gps_a')\" ]"; control=$?
        echo /stall-view-$v >/tmp/lossy-stall
        remote select $d/c4.png >/dev/null; sleep 2
        shot stall-view-held-$v
        held="$(grep -q "^STALL /stall-view-$v" /tmp/lossyfs.log && echo held)"
        held="$held $([ "$(colour stall-view-held-$v 500 400)" != green ] && echo "c4 not shown")"
        remote select $d/z.jpg >/dev/null
        until_ok "[ -n \"\$(where '$gps_z')\" ]" 30; own=$?
        sleep 1; shot stall-view-$v
        got="$([ $own = 0 ] && echo "z's EXIF") $(colour stall-view-$v 500 400)"
        got="$got ${gps_a:+$(where "$gps_a")}"
        rm -f /tmp/lossy-stall
        quit
        if [ $v = new ]; then
            expect "the control: GPS values read, a's shown in the panel" \
                "$control $([ -n "$gps_a" ] && [ -n "$gps_z" ] && echo both)" "0 both"
            expect "the share held c4, which was not shown meanwhile" "$held" "held c4 not shown"
            expect "after images that stall: z decoded, its own EXIF shown, none of a's" \
                "$got" "z's EXIF red "
        else note "old: $got"; fi
        rm -rf $d $back
    done
fi

section "a tree on a slow share opened again: only the folders that changed are read, also when Glimt closed midway"
# $share's lossyfs reads each folder of /again-* in half a second and logs it (READDIR, as
# /tmp/lossy-slow names them). With Remember file lists on, a tree of 60 folders is opened, and
# Glimt closes when 25 of them are read. The folders are left for a minute first, as what changed
# in the last minute is not kept. Opened again, it reads the others, and of the
# first only those that were on their way at the close, at most one for each of its eight readers.
# Then one folder gets an image, and the third time only that one is read. 1.8.1 reads all each
# time. F5 reads all of them, as it always did.
faults=yes
if ! grep -q " $share fuse.sshfs" /proc/mounts; then
    fail "no FUSE share at $share: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        back=/opt/lossy/again-$v
        rm -rf $back; mkdir -p $back
        convert -size 64x64 xc:red png:$back/red
        for k in $(seq -w 1 60); do mkdir $back/s$k; cp $back/red $back/s$k/a.png; done
        rm $back/red; chown -R tester: $back 2>/dev/null
    done
    made=$(date +%s)
    until_ok '[ $(($(date +%s) - made)) -gt 61 ]' 90
    for v in new old; do
        as_version $v
        t=/again-$v back=/opt/lossy/again-$v d=$share/again-$v log=/tmp/sharefs.log
        echo $t/s >/tmp/lossy-slow
        config include_subfolders=true remember_file_lists=true thumbnails=false
        # The folders read since line $1 of the log, each once.
        again_reads() { tail -n +$(($1 + 1)) $log | grep "^READDIR $t/s" | cut -d' ' -f2 | sort -u; }
        from=$(wc -l <$log)
        start $d
        until_ok "[ \$(again_reads $from | wc -l) -ge 25 ]" 60 || never_came "25 folders read"
        quit
        again_reads $from >/tmp/again-first
        from=$(wc -l <$log)
        start $d
        until_listed $d/s60/a.png 90 || never_came "the tree's list"
        until_at_rest
        twice=$(again_reads $from | comm -12 - /tmp/again-first | wc -l)
        all=($back/s*/a.png)
        missing=$(remote select "${all[@]/$back/$d}" 2>/dev/null | tr '\0' '\n' | grep -c .)
        got="$([ $twice -le 8 ] && echo few) read twice, $missing of ${#all[@]} images missing"
        quit
        note "$v: $(wc -l </tmp/again-first) folders read before the close, $twice of them again"
        convert -size 64x64 xc:lime $back/s30/b.png
        from=$(wc -l <$log)
        start $d
        until_listed $d/s30/b.png 90 || never_came "the new image"
        until_at_rest
        third=$(again_reads $from | tr '\n' ' ')
        from=$(wc -l <$log)
        remote run Refresh >/dev/null 2>&1
        until_ok "[ \$(again_reads $from | wc -l) -ge 60 ]" 90
        f5=$(again_reads $from | wc -l)
        quit
        rm -f /tmp/lossy-slow
        if [ $v = new ]; then
            expect "closed midway: what was read is not read again" "$got" "few read twice, 0 of 60 images missing"
            expect "opened a third time: only the folder that changed" "$third" "$t/s30 "
            expect "F5 reads every folder" "$f5" 60
        else note "old: $got; the third time $(echo $third | wc -w) folders, F5 $f5"; fi
        rm -rf $back
    done
fi

section "a slideshow of a tree on a slow share: the subfolders' images while the tree is read"
# #256. $share is a second lossyfs over /opt/lossy, mounted with the subtype sshfs, so that
# Glimt takes it for a share (mount_table::is_network takes fuse.sshfs for one) and its walk of a
# tree waits for the images that the window waits for. It reads each folder of /slow-tree-* in
# half a second and each read of a file there in 0.3 s, as a share far away does, so the tree of
# a folder with three images of its own and 6 in each of 80 subfolders takes more than ten
# seconds to read, and so does the next image. A slideshow with its subfolders, a second for
# each image, without Repeat, shows the subfolders' images while the tree is read, a slide about
# every second, in random order and in name order. The walk brings images faster than the
# slideshow shows them, so the round, which never waits for the walk, does not end before the
# tree is read. 0.95.0 took no part of the tree in either order, so it went round the images of
# the folder until the whole tree was read, or in name order ended on them.
faults=yes
if ! grep -q " $share fuse.sshfs" /proc/mounts; then
    fail "no FUSE share at $share: run.sh's containers need --privileged for /dev/fuse"
else
    for order in random name; do
        for v in new old; do
            as_version $v
            back=/opt/lossy/slow-tree-$order-$v d=$share/slow-tree-$order-$v
            rm -rf $back; mkdir -p $back
            for t in a b c; do convert -size 300x200 xc:red $back/top-$t.png; done
            convert -size 300x200 xc:lime png:$back/lime
            for k in $(seq -w 1 80); do
                mkdir $back/s$k
                for t in a b c d e f; do cp $back/lime $back/s$k/$t.png; done
            done
            rm $back/lime
            config slideshow_subfolders=true slideshow_random=$([ $order = random ] && echo true ||
                echo false) slideshow_repeat=false slideshow_delay=1 slideshow_fade=0 \
                thumbnails=false
            echo /slow-tree-$order-$v >/tmp/lossy-slow
            start --slideshow $d
            # The image shown, every 0.2 s for eight seconds, each change with its time in ms.
            changes=/tmp/slow-tree-changes-$order-$v shown=
            : >$changes
            for i in $(seq 40); do
                now=$(remote current 2>/dev/null | tr -d '\0')
                [ -n "$now" ] && [ "$now" != "$shown" ] && echo "$(date +%s%3N) $now" >>$changes
                shown=$now
                sleep 0.2
            done
            # The end of the sampling counts as a change for the gaps, so that a slideshow that
            # stands still after its fifth slide fails too, but it is no slide.
            echo "$(date +%s%3N) end" >>$changes
            # When the tree's walk read its last folder, s80 (on a share the sizes are not read
            # after it), when the first image of a subfolder was shown, and whether the image's
            # reads were slow too, in ms.
            log=/tmp/sharefs.log
            until_ok "grep -q '^READDIR /slow-tree-$order-$v/s80 ' $log" 90
            read_last=$(grep -m1 "^READDIR /slow-tree-$order-$v/s80 " $log |
                awk '{printf "%d", $3 * 1000}')
            slow_reads=$(grep -c "^READ /slow-tree-$order-$v/" $log)
            first_sub=$(grep -m1 "/s[0-9][0-9]/" $changes | cut -d' ' -f1)
            # The longest time between two slides after the first image of a subfolder, and
            # from the last one to the end of the sampling.
            gap=$(awk -v from="${first_sub:-0}" '$1 >= from { if (last) { g = $1 - last
                if (g > max) max = g } last = $1 } END { print max + 0 }' $changes)
            slides=$(awk -v from="${first_sub:-0}" '$1 >= from && $2 != "end"' $changes | wc -l)
            rm -f /tmp/lossy-slow
            quit
            got="$([ -n "$first_sub" ] && [ "$first_sub" -lt "${read_last:-0}" ] && echo before)"
            got="$got $([ "$slides" -ge 5 ] && [ "$gap" -le 2000 ] && echo steady)"
            got="$got $([ "$slow_reads" -gt 0 ] && echo slow-reads)"
            if [ $v = new ]; then
                expect "$order order: a subfolder's image before the tree was read, then a slide about every second" \
                    "$got" "before steady slow-reads"
            else note "old, $order order: $got (first subfolder image at ${first_sub:-none}, tree read at $read_last, $slides slides, longest gap $gap ms)"; fi
            rm -rf $back $changes
        done
    done
fi

section "a slideshow of a tree on a slow share: the end of a round never waits for the walk"
# The tree has two images of its own, a hundred and nineteen empty subfolders and one that the
# tester may not read, s010, on $share, slowed as in the section before, so its walk takes fifteen
# seconds with the four readers of sshfs (sixty with the one of 1.2.0) and brings no image. A
# slideshow with its subfolders, a second for each image, in name order with Repeat, goes round the
# two images while the walk runs: no gap between two slides is longer than two seconds, and the walk
# is still reading when the sampling ends. The folder that cannot be read changes nothing. 0.95.1's
# first fixes held the end of every round until the walk had read the tree, so the slideshow stood
# on the second image for the whole walk.
faults=yes
if ! grep -q " $share fuse.sshfs" /proc/mounts; then
    fail "no FUSE share at $share: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        back=/opt/lossy/round-end-$v d=$share/round-end-$v
        rm -rf $back; mkdir -p $back
        convert -size 300x200 xc:red $back/a.png
        convert -size 300x200 xc:blue $back/b.png
        for k in $(seq -w 1 120); do mkdir $back/s$k; done
        convert -size 300x200 xc:lime $back/s010/c.png
        chmod 000 $back/s010
        config slideshow_subfolders=true slideshow_random=false slideshow_repeat=true \
            slideshow_delay=1 slideshow_fade=0 thumbnails=false
        echo /round-end-$v >/tmp/lossy-slow
        start --slideshow $d
        # The image shown, every 0.2 s for six seconds by the clock, each change with its time in
        # ms. A count of samples took longer than the walk on a loaded computer, as each look
        # is a --remote call.
        changes=/tmp/round-end-changes-$v shown=
        : >$changes
        until_ms=$(($(date +%s%3N) + 6000))
        while [ "$(date +%s%3N)" -lt $until_ms ]; do
            now=$(remote current 2>/dev/null | tr -d '\0')
            [ -n "$now" ] && [ "$now" != "$shown" ] && echo "$(date +%s%3N) $now" >>$changes
            shown=$now
            sleep 0.2
        done
        echo "$(date +%s%3N) end" >>$changes
        sampled=$(date +%s%3N)
        log=/tmp/sharefs.log
        until_ok "grep -q '^READDIR /round-end-$v/s120 ' $log" 90
        read_last=$(grep -m1 "^READDIR /round-end-$v/s120 " $log | awk '{printf "%d", $3 * 1000}')
        rm -f /tmp/lossy-slow
        quit
        chmod 755 $back/s010
        gap=$(awk '{ if (last) { g = $1 - last; if (g > max) max = g } last = $1 }
            END { print max + 0 }' $changes)
        slides=$(grep -vc ' end$' $changes)
        got="$([ "$slides" -ge 4 ] && [ "$gap" -le 2000 ] && echo steady)"
        got="$got $([ "${read_last:-0}" -gt "$sampled" ] && echo walk-still-reading)"
        if [ $v = new ]; then
            expect "the end of a round while the walk runs: a slide about every second" \
                "$got" "steady walk-still-reading"
        else note "old: $got ($slides slides, longest gap $gap ms, tree read at $read_last, sampled to $sampled)"; fi
        rm -rf $back $changes
    done
fi

section "a slideshow of a tree on a slow share: R off during the walk goes on in name order at once, F5 keeps the round"
# The slow tree of the first of these sections, without Repeat. R off (--remote random off)
# after the third slide of a random slideshow has the next slides picked in name order at once,
# also while the tree is still read: each slide is the next image in the list after the one
# before it that was not shown. The first slide after R off may be the first of the list, when
# the slide shown was the last one listed, so it is left out. The walk brings images faster
# than the slideshow shows them, so the new ones come after the slide shown, and no check
# depends on the random order itself. F5 (run Refresh) after the third slide of a slideshow in
# name order reads the tree again, and the round stays: no image is shown twice, and the slides
# go on in name order. 0.95.1's first fixes left the rest in random order until the walk had
# read the tree.
faults=yes
if ! grep -q " $share fuse.sshfs" /proc/mounts; then
    fail "no FUSE share at $share: run.sh's containers need --privileged for /dev/fuse"
else
    for event in sorted refresh; do
        for v in new old; do
            as_version $v
            back=/opt/lossy/walk-$event-$v d=$share/walk-$event-$v
            rm -rf $back; mkdir -p $back
            for t in a b c; do convert -size 300x200 xc:red $back/top-$t.png; done
            convert -size 300x200 xc:lime png:$back/lime
            for k in $(seq -w 1 80); do
                mkdir $back/s$k
                for t in a b c d e f; do cp $back/lime $back/s$k/$t.png; done
            done
            rm $back/lime
            config slideshow_subfolders=true slideshow_repeat=false slideshow_delay=1 \
                slideshow_fade=0 thumbnails=false \
                slideshow_random=$([ $event = sorted ] && echo true || echo false)
            echo /walk-$event-$v >/tmp/lossy-slow
            start --slideshow $d
            # Each image shown, by its name in the tree, every 0.2 s for fourteen seconds, and
            # the event after the third one.
            changes=/tmp/walk-changes-$event-$v shown= n=0
            : >$changes
            for i in $(seq 70); do
                now=$(remote current 2>/dev/null | tr -d '\0')
                if [ -n "$now" ] && [ "$now" != "$shown" ]; then
                    echo "${now#$d/}" >>$changes
                    n=$((n + 1))
                    if [ $n -eq 3 ] && [ $event = sorted ]; then
                        remote random off >/dev/null 2>&1; echo EVENT >>$changes
                    elif [ $n -eq 3 ]; then
                        remote run Refresh >/dev/null 2>&1; echo EVENT >>$changes
                    fi
                fi
                shown=$now
                sleep 0.2
            done
            rm -f /tmp/lossy-slow
            quit
            # The slides after the event, how many came before the one before them in name
            # order, and how many images were shown twice. After R off, the first slide is left
            # out, which may be the first of the list.
            after=$(sed -n '/^EVENT$/,$p' $changes | tail -n +2)
            [ $event = sorted ] && after=$(printf '%s\n' "$after" | tail -n +2)
            slides=$(printf '%s\n' "$after" | grep -c .)
            descents=$(printf '%s\n' "$after" |
                LC_ALL=C awk 'NR > 1 && $0 < last { d++ } { last = $0 } END { print d + 0 }')
            twice=$(grep -v '^EVENT$' $changes | sort | uniq -d | wc -l)
            random=$(grep -c '^slideshow_random=true$' $XDG_CONFIG_HOME/glimt/config)
            if [ $event = sorted ]; then
                got="$([ "$slides" -ge 4 ] && echo slides) descents=$descents"
                got="$got random=$random twice=$twice"
                want="slides descents=0 random=0 twice=0"
            else
                got="$([ "$slides" -ge 5 ] && echo slides) descents=$descents twice=$twice"
                want="slides descents=0 twice=0"
            fi
            note "$v, $event during the walk, the slides: $(tr '\n' ' ' <$changes)"
            if [ $v = new ]; then
                expect "$event during the walk in name order" "$got" "$want"
            else note "old, $event during the walk: $got"; fi
            rm -rf $back $changes
        done
    done
fi

section "a slideshow of a tree on a share that serves one call at a time: the tree walked once, a slide every few seconds, Page Down at once"
# The maintainer's report of 0.95.1. $gvfs is a lossyfs over /opt/lossy mounted as GNOME Files
# mounts an smb:// share (fuse.gvfsd-fuse), which serves one call at a time with 40 ms before
# each, as gvfsd-smb does over Wi-Fi, and gives no entry's type with its names, as gvfsd-fuse
# does. A tree of 200 subfolders with two photos of 3000×2000 in each, red, lime, blue and
# yellow in turn, is opened with Include Subfolders, and once the walk's listing is taken (no
# folder listed, and the last image in the list), a slideshow of it runs,
# a second for each image, with the folder watcher on, as by default. One photo there takes
# some thirty calls, 1.2 seconds of the share alone. The slideshow is sampled for twenty
# seconds:
# - the tree was walked once, by its listing: the start of the slideshow did not read it again;
# - at least eight slides, no gap between two of them longer than five seconds, and the
#   window's title names the image shown;
# - with the slideshow stopped, and s100/1-blue.jpg shown, Page Down shows s100/2-yellow.jpg on
#   the screen within five seconds. A slide cannot stand in for it, and the image before it has
#   another colour.
# The limits of time are wide, as a loaded machine stretches every gap: the fix gives about 16
# slides with gaps of at most 2.4 s, and 0.95.1 about 6 to 10 with gaps of 3.7 to 7 s, but a
# run of 0.95.1 may pass the gaps. 0.95.1 fails on the walks: the start of the slideshow walked
# the tree again, beside the slideshow, and that walk also holds back the image selected for
# Page Down. A build of this one without the gate's waits for work nobody waits for gave the
# same slides, gaps and Page Down as with them here, so these numbers check the walk, not the
# gate. The walks, the gaps, the time to Page Down's image and the looks at the subfolders a
# second (of the watcher and the walk together) are printed for both versions.
faults=yes
if ! grep -q " $gvfs fuse.gvfsd-fuse" /proc/mounts; then
    fail "no FUSE share at $gvfs: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        back=/opt/lossy/gvfs-tree-$v d=$gvfs/gvfs-tree-$v log=/tmp/gvfsfs.log
        rm -rf $back; mkdir -p $back
        # Four colours in turn, so that no image has the colour of the one before or after it,
        # also round the end of the list (400 images).
        colours=(red lime blue yellow)
        for c in ${colours[@]}; do
            convert -size 3000x2000 xc:$c -attenuate 0.2 +noise Gaussian -quality 90 /tmp/gvfs-$c.jpg
        done
        for k in $(seq -w 1 200); do
            mkdir $back/s$k
            for t in 1 2; do
                c=${colours[$(( ((10#$k - 1) * 2 + t - 1) % 4 ))]}
                ln /tmp/gvfs-$c.jpg $back/s$k/$t-$c.jpg
            done
        done
        config slideshow_subfolders=true slideshow_delay=1 slideshow_fade=0
        start $d
        # The calls from here on, after the first listing of the folder alone.
        from_line=$(($(wc -l <$log) + 1))
        remote subfolders on >/dev/null
        # The walk has read the tree when it has read the last subfolder, and its listing is
        # taken once no folder is listed and the list holds the last image. A slideshow started
        # while the walk still runs starts it anew.
        until_ok "grep -q '^CALL readdir /gvfs-tree-$v/s200 ' $log" 180 &&
            until_listed $d/s200/2-yellow.jpg 60; walked=$?
        remote slideshow on >/dev/null; sleep 2
        # The image shown and the window's title, every 0.2 s for twenty seconds by the clock,
        # each change of the image with its time in ms. A title is checked only between two
        # looks that found the same image, so that a slide that comes between them is no fault.
        changes=/tmp/gvfs-changes-$v shown= wrong_titles=0 stopped=
        : >$changes
        sampled_from=$(date +%s%3N)
        until_ms=$((sampled_from + 20000))
        while [ "$(date +%s%3N)" -lt $until_ms ]; do
            now=$(remote current 2>/dev/null | tr -d '\0')
            title=$(xdotool getwindowname $WIN 2>/dev/null)
            again=$(remote current 2>/dev/null | tr -d '\0')
            [ -n "$now" ] && [ "$now" != "$shown" ] && echo "$(date +%s%3N) $now" >>$changes
            if [ -n "$now" ] && [ "$now" = "$again" ] && [[ "$title" != *"${now##*/}"* ]]; then
                wrong_titles=$((wrong_titles + 1))
            fi
            shown=$now
            sleep 0.2
        done
        echo "$(date +%s%3N) end" >>$changes
        sampled_to=$(date +%s%3N)
        # The looks at the subfolders while sampled, a second, of the watcher and the walk.
        looks=$(awk -v from=$sampled_from -v to=$sampled_to -v tree="/gvfs-tree-$v/s" \
            '$1 == "CALL" && $2 == "getattr" && index($3, tree) == 1 && $3 !~ /\.jpg$/ &&
             $4 * 1000 >= from && $4 * 1000 <= to { n++ } END { printf "%d", n * 1000 / (to - from) }' $log)
        gap=$(awk '{ if (last) { g = $1 - last; if (g > max) max = g } last = $1 }
            END { print max + 0 }' $changes)
        slides=$(grep -vc ' end$' $changes)
        # Each walk of the tree reads its top folder once.
        walks=$(tail -n +$from_line $log | grep -c "^CALL readdir /gvfs-tree-$v ")
        # Page Down, with the slideshow stopped, so that no slide can stand in for its image:
        # s100/1-blue.jpg is shown, and the key must show s100/2-yellow.jpg. The time from the
        # key to its colour on the screen, sampled in a shot of the middle of the image area,
        # where blue was before.
        remote slideshow off >/dev/null
        remote select $d/s100/1-blue.jpg >/dev/null 2>&1
        until_screen() {
            local until_ms=$(( $(date +%s%3N) + $2 ))
            while [ "$(date +%s%3N)" -lt $until_ms ]; do
                import -window root -crop 200x200+600+300 /t/out/gvfs-page-$v.png 2>/dev/null
                convert /t/out/gvfs-page-$v.png -resize 1x1! /t/out/gvfs-page-$v-mean.png
                [ "$(colour gvfs-page-$v-mean 0 0)" = $1 ] && return 0
                sleep 0.1
            done
            return 1
        }
        until_screen blue 15000 && sleep 3 &&
            [ "$(remote current 2>/dev/null | tr -d '\0')" = $d/s100/1-blue.jpg ] && stopped=stopped
        xdotool windowraise $WIN 2>/dev/null; xdotool windowfocus $WIN 2>/dev/null
        pressed=$(date +%s%3N) page_ms=
        xdotool key Page_Down 2>/dev/null
        until_screen yellow 15000 && page_ms=$(( $(date +%s%3N) - pressed ))
        paged=$(remote current 2>/dev/null | tr -d '\0')
        [ "$paged" = $d/s100/2-yellow.jpg ] || page_ms=
        quit
        # The processor at rest on a local tree of the same photos, which the share's rules
        # must not change.
        local_tree=/tmp/gvfs-local-$v
        rm -rf $local_tree; mkdir -p $local_tree; cp -al $back/. $local_tree/
        config slideshow_subfolders=true
        start $local_tree/s001/1-red.jpg
        sleep 3; at_rest=$(busy)
        quit
        rm -rf $local_tree
        note "$v: at rest on a local tree, $at_rest ticks of 1/100 s in 3 s"
        note "$v: the tree walked $walks times, $slides slides in 20 s, longest gap $gap ms, $wrong_titles wrong titles, Page Down's image after ${page_ms:-more than 15000} ms, $looks looks at the subfolders a second"
        got="$([ $walked = 0 ] && echo walked) walks=$walks"
        got="$got $([ "$slides" -ge 8 ] && [ "$gap" -le 5000 ] && echo steady)"
        got="$got titles=$wrong_titles ${stopped:-running} $([ -n "$page_ms" ] && [ "$page_ms" -le 5000 ] && echo paged)"
        if [ $v = new ]; then
            expect "a slideshow on a share that serves one call at a time: one walk, steady slides, the titles, Page Down" \
                "$got" "walked walks=1 steady titles=0 stopped paged"
        else note "old: $got"; fi
        rm -rf $back $changes /tmp/gvfs-*.jpg
    done
fi

section "a change in one subfolder of a tree on a share that serves one call at a time: that subfolder read again, not the tree"
# $gvfs as in the section before, with a tree of 30 subfolders, two small images in each. Once
# the walk has read it, a slideshow of it runs, and another program changes the subfolder s05
# behind the share's back, as a NAS's indexer does: a file made and taken away there. The folder
# watcher sees it, and after the window's rest from the last listing (four times as long as it
# took) s05 alone is read again: one more READDIR of s05 in the share's log, and none of the
# tree's top folder, which every walk of the tree reads. 0.95.1 walked the tree again, both
# at the start of the slideshow and for the change.
faults=yes
if ! grep -q " $gvfs fuse.gvfsd-fuse" /proc/mounts; then
    fail "no FUSE share at $gvfs: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        back=/opt/lossy/gvfs-change-$v d=$gvfs/gvfs-change-$v log=/tmp/gvfsfs.log
        rm -rf $back; mkdir -p $back
        for k in $(seq -w 1 30); do
            mkdir $back/s$k
            for c in red blue; do convert -size 300x200 xc:$c $back/s$k/$c.png; done
        done
        config slideshow_subfolders=true slideshow_delay=1 slideshow_fade=0
        start $d
        from_line=$(($(wc -l <$log) + 1))
        remote subfolders on >/dev/null
        # The walk is done once no folder is listed and the list holds the tree's last image.
        until_ok "grep -q '^CALL readdir /gvfs-change-$v/s30 ' $log" 120 &&
            until_listed $d/s30/red.png 60; walked=$?
        remote slideshow on >/dev/null; sleep 2
        touch $back/s05/.indexed; rm $back/s05/.indexed
        # The change is read once the watcher has come round to s05, a look at a subfolder a
        # second or less while the slideshow runs, and after the rest, about a minute here.
        until_ok "[ \$(tail -n +$from_line $log | grep -c '^CALL readdir /gvfs-change-$v/s05 ') -ge 2 ]" 300
        read_again=$?
        sleep 3
        walks=$(tail -n +$from_line $log | grep -c "^CALL readdir /gvfs-change-$v ")
        s05_reads=$(tail -n +$from_line $log | grep -c "^CALL readdir /gvfs-change-$v/s05 ")
        shown=$(remote current 2>/dev/null | tr -d '\0')
        quit
        got="$([ $walked = 0 ] && echo walked) $([ $read_again = 0 ] && echo read-again)"
        got="$got walks=$walks s05=$s05_reads $([ -n "$shown" ] && echo shown)"
        note "$v: the tree walked $walks times, s05 read $s05_reads times"
        if [ $v = new ]; then
            expect "a change in one subfolder during a slideshow on a share: only it read again" \
                "$got" "walked read-again walks=1 s05=2 shown"
        else note "old: $got"; fi
        rm -rf $back
    done
fi

section "a Move to a share that stops answering: given up after a minute, the photo free again"
# STALL-2. lossyfs holds every look at /stall-move-* while /tmp/lossy-stall names it. A Move
# there waits for the folder's real path and file system, and holds its photo meanwhile. After
# a minute the look is given up with a notice, and the photo can be moved elsewhere. 0.81 held
# it until Glimt ended, and refused every other operation on it. lossyfs's log shows that the
# look was held, so that a notice of another failure does not pass for the give-up.
faults=yes
if ! grep -q " $lossy fuse" /proc/mounts; then
    fail "no FUSE file system at $lossy: run.sh's containers need --privileged for /dev/fuse"
else
    for v in new old; do
        as_version $v
        d=/tmp/stall-move-$v back=/opt/lossy/stall-move-$v
        rm -rf $d $back; mkdir -p $d/sub $back/to
        blue_photo 400x300 $d/a.jpg
        config
        start $d/a.jpg
        echo /stall-move-$v >/tmp/lossy-stall
        answer $lossy/stall-move-$v/to; key ctrl+m
        until_error_notice stall-move-$v 75; told=$?
        answer $d/sub; key ctrl+m
        until_file $d/sub/a.jpg 10; moved=$?
        held=$(grep -q "^STALL /stall-move-$v" /tmp/lossyfs.log && echo held)
        rm -f /tmp/lossy-stall
        sleep 3
        got="$held $([ $told = 0 ] && echo told) $([ $moved = 0 ] && echo moved)"
        got="$got $(ls $back/to | wc -l)"
        quit
        if [ $v = new ]; then
            expect "a Move to the stalled share held, given up and told; the photo moved elsewhere, none to the share" \
                "$got" "held told moved 0"
        else note "old: $got"; fi
        rm -rf $d $back
    done
fi

section "Copy for Sharing, Crop and Save As onto a full disk: no name written over, no part left, told"
# FAULT-6. Each writes new files: on a disk that fills up, what fits is whole, what does not
# leaves nothing, a file of the same name stays as it was, and the failure is told.
faults=yes
if ! grep -q " $full tmpfs " /proc/mounts; then
    fail "no tmpfs at $full: run.sh's containers need --privileged to mount it"
else
    for v in new old; do
        as_version $v
        # Copy for Sharing of three photos: room for the first, c.jpg's name taken already.
        rm -f $full/.fill
        d=/tmp/share-full-$v out=$full/share-out-$v
        rm -rf $d $out; mkdir -p $d $out
        for f in a b c; do blue_photo 800x600 $d/$f.jpg; done
        convert -size 64x64 xc:navy $out/c.jpg
        sums=$(md5sum $d/*.jpg) other=$(md5sum <$out/c.jpg)
        answer $out
        config
        start $d
        remote select $d/a.jpg $d/b.jpg $d/c.jpg >/dev/null; sleep 1
        # Copy… is drawn, not yet to be pressed, until Remove All shows that the tags are read.
        menu File "Copy for Sharing…"; until_drawn "Remove All" 30
        leave_free $(( $(stat -c %s $d/a.jpg) + 65536 ))
        menu "Copy…"
        until_error_notice share-full-$v 20; told=$?
        sleep 2
        control=$(cp $d/b.jpg $out/control 2>/dev/null || echo full); rm -f $out/control
        quit
        rm -f $full/.fill
        got="$(ls -A $out | tr '\n' ' '),$(identify -format '%wx%h' $out/a.jpg 2>/dev/null)"
        got="$got,$([ "$(md5sum <$out/c.jpg)" = "$other" ] && echo "c.jpg kept")"
        got="$got,$([ "$(md5sum $d/*.jpg)" = "$sums" ] && echo "originals kept"),$([ $told = 0 ] && echo told)"
        if [ $v = new ]; then
            expect "Copy for Sharing: the disk too full for b.jpg (the control)" "$control" full
            expect "Copy for Sharing onto a full disk: a.jpg whole, no part of b.jpg, c.jpg not written over, told" \
                "$got" "a.jpg c.jpg ,800x600,c.jpg kept,originals kept,told"
        else note "old, Copy for Sharing: $got"; fi
        rm -rf $d $out

        # Crop of an image on the full disk: the crop beside it does not fit.
        d=$full/crop-$v
        rm -rf $d; mkdir -p $d
        convert -size 300x200 xc:blue $d/a.png
        sum=$(md5sum <$d/a.png)
        config
        start $d/a.png
        leave_free 0
        key shift+c; sleep 0.5; crop_part; key Return
        until_error_notice crop-full-$v 20; told=$?
        sleep 1
        got="$(ls -A $d | tr '\n' ' '),$([ "$(md5sum <$d/a.png)" = "$sum" ] && echo kept),$([ $told = 0 ] && echo told)"
        # The control: with room again, the same crop is saved.
        rm -f $full/.fill
        key shift+c; sleep 0.5; crop_part; key Return
        until_file $d/a-cropped.png 10
        control=$(ls $d | grep -c cropped)
        quit
        if [ $v = new ]; then
            expect "Crop onto a full disk: the image kept, no part left, told" "$got" "a.png ,kept,told"
            expect "with room again, the crop saved (the control)" "$control" 1
        else note "old, Crop: $got; then $control"; fi
        rm -rf $d

        # Save As onto the full disk.
        d=/tmp/save-as-full-$v out=$full/save-as-$v
        rm -rf $d $out; mkdir -p $d $out
        blue_photo 800x600 $d/a.jpg
        sum=$(md5sum <$d/a.jpg)
        answer $out/b.jpg
        config
        start $d/a.jpg
        leave_free 0
        key ctrl+shift+s; until_drawn "Save…"
        menu "Save…"
        until_error_notice save-as-full-$v 20; told=$?
        sleep 1
        got="$(ls -A $out | tr '\n' ' '),$([ "$(md5sum <$d/a.jpg)" = "$sum" ] && echo kept),$([ $told = 0 ] && echo told)"
        rm -f $full/.fill
        key ctrl+shift+s; until_drawn "Save…"
        menu "Save…"
        until_file $out/b.jpg 10
        control=$(ls $out | tr '\n' ' ')
        quit
        if [ $v = new ]; then
            expect "Save As onto a full disk: the image kept, no part left, told" "$got" ",kept,told"
            expect "with room again, the copy saved (the control)" "$control" "b.jpg "
        else note "old, Save As: $got; then $control"; fi
        rm -rf $d $out
    done
fi

section "Glimt killed (kill -9) during a turn's save, a sidecar write and a Lightroom import: each file whole"
# FAULT-7. Each writes a new copy beside the file and renames it over the name. Killed at any
# moment, the file at the name is the old one or the new one, whole; never a part.
# kill_once_rewritten GLOB: kills Glimt once one of every hundredth file of GLOB, from the 51st,
# is written again (another inode, time or size), so the kill lands with most still to be
# written, however fast the disk. Started before the keys that start the writes, it returns once
# it has seen the files as they are; the caller waits for $killer. A watch that read the files
# for a count of those written started after the keys, and on a /tmp in memory Glimt had
# written all 3,000 before its first look.
kill_once_rewritten() {
    rm -f /tmp/killer-ready
    python3 -c "
import glob, os, signal, sys, time
pattern, pid = sys.argv[1], int(sys.argv[2])
def seen(p):
    s = os.stat(p)
    return s.st_ino, s.st_mtime_ns, s.st_size
before = {p: seen(p) for p in sorted(glob.glob(pattern))[50::100]}
open('/tmp/killer-ready', 'w').close()
end = time.time() + 60
while time.time() < end and all(seen(p) == s for p, s in before.items()):
    pass
os.kill(pid, signal.SIGKILL)" "$1" $GPID &
    killer=$!
    for i in $(seq 100); do [ -e /tmp/killer-ready ] && break; sleep 0.05; done
}
for v in new old; do
    as_version $v
    mkdir -p $XDG_STATE_HOME/glimt
    # A PNG of 6000x4000 with noise, which takes a while to write, turned and saved: killed
    # once its temporary copy is there. The copy is written at once, so it is looked for
    # without a pause from before the keys on.
    d=/tmp/kill-turn-$v
    rm -rf $d; mkdir -p $d
    convert -size 3000x4000 xc:red -size 3000x4000 xc:blue +append -attenuate 0.3 +noise Gaussian $d/a.png
    convert -size 64x64 xc:blue $d/z.png
    sum=$(md5sum <$d/a.png)
    config save_orientation=true
    start $d/a.png
    until_listed $d/a.png
    python3 -c "
import os, signal, sys, time
d, pid = sys.argv[1], int(sys.argv[2])
end = time.time() + 60
while time.time() < end and not any(n.startswith('.glimt-tmp') for n in os.listdir(d)):
    pass
os.kill(pid, signal.SIGKILL)" $d $GPID &
    killer=$!
    key bracketright; key space
    wait $killer
    wait $GPID 2>/dev/null
    left=$(ls -A $d | grep -c '^\.glimt-tmp')
    start $d; until_at_rest; quit   # a new start, which may clean up
    after=$(ls -A $d | grep -c '^\.')
    shape=$(identify -format '%wx%h' $d/a.png 2>/dev/null)
    got=$( { [ "$(md5sum <$d/a.png)" = "$sum" ] || \
        [ "$shape $(side $d/a.png 2000,10) $(side $d/a.png 2000,5990)" = "4000x6000 red blue" ]; } && echo whole)
    if [ $v = new ]; then
        expect "killed while the turn was saved (the control: its temporary copy was there)" \
            "$([ $left -gt 0 ] && echo yes)" yes
        expect "killed during a turn's save: a.png whole, as it was or turned" "$got" whole
        note "new: a.png $shape; $left temporary files when killed, $after hidden after a new start"
    else note "old: a.png ${got:-not whole} $shape; $left temporary when killed, $after after a new start"; fi
    rm -rf $d

    # Stars to XMP for 3,000 photos, each sidecar holding a keyword: killed once some are written.
    d=/tmp/kill-sidecars-$v
    rm -rf $d; mkdir -p $d
    convert -size 32x32 xc:blue $d/0001.jpg
    for i in $(seq -w 2 3000); do ln $d/0001.jpg $d/$i.jpg; done
    for i in $(seq -w 1 3000); do
        printf '<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:subject><rdf:Bag><rdf:li>Old</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>\n' >$d/$i.jpg.xmp
        printf '0\t2\t%s/%s.jpg\n' $d $i
    done >$MARKS
    config xmp_stars=true
    start $d
    until_listed $d/3000.jpg
    key ctrl+a
    kill_once_rewritten "$d/*.xmp"
    key alt+3
    wait $killer
    wait $GPID 2>/dev/null
    rated_after=$(grep -l Rating $d/*.xmp | wc -l)
    hidden=$(ls -A $d | grep -c '^\.')
    got=$(python3 - $d $MARKS <<'PY'
import os, sys, xml.etree.ElementTree as ET
d, marks = sys.argv[1:]
whole = 0
for i in range(1, 3001):
    try:
        text = open(f"{d}/{i:04d}.jpg.xmp").read()
        ET.fromstring(text)
        whole += ">Old<" in text
    except (OSError, ET.ParseError):
        pass
starred = 0
for line in open(marks):
    f = line.rstrip("\n").split("\t")
    starred += len(f) == 3 and f[1] in ("2", "3") and os.path.exists(f[2])
print(whole, starred)
PY
)
    if [ $v = new ]; then
        expect "killed while the sidecars were written (the control)" \
            "$([ $rated_after -gt 0 ] && [ $rated_after -lt 3000 ] && echo yes)" yes
        expect "killed during a sidecar write: each sidecar whole with its keyword, each photo's stars" \
            "$got" "3000 3000"
        note "new: $rated_after of 3000 sidecars with the stars, $hidden hidden files left"
    else note "old: whole, starred $got; $rated_after with stars, $hidden hidden left"; fi
    rm -rf $d

    # A Lightroom import of 3,000 photos with a keyword each, into a collection that is there:
    # killed once some sidecars have the keyword.
    d=/tmp/kill-lr-$v
    rm -rf $d; mkdir -p $d/photos $XDG_DATA_HOME/glimt/collections
    convert -size 32x32 xc:blue $d/photos/0001.jpg
    for i in $(seq -w 2 3000); do ln $d/photos/0001.jpg $d/photos/$i.jpg; done
    for i in $(seq -w 1 3000); do
        printf '<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:subject><rdf:Bag><rdf:li>Old</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>\n' >$d/photos/$i.jpg.xmp
        printf '0\t2\t%s/photos/%s.jpg\n' $d $i
    done >$MARKS
    coll=$XDG_DATA_HOME/glimt/collections/Big.gqv
    printf '#GQview collection\n"%s"\n' /tmp/elsewhere/kept.jpg >$coll
    printf 'Mine\n' >$XDG_CONFIG_HOME/glimt/keywords
    python3 - $d <<'PY'
import subprocess, sys
d = sys.argv[1]
sql = ["""CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, absolutePath);
CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, rootFolder, pathFromRoot);
CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, folder, baseName, extension);
CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, rootFile, rating);
CREATE TABLE AgLibraryCollection (id_local INTEGER PRIMARY KEY, creationId, name, parent);
CREATE TABLE AgLibraryCollectionImage (id_local INTEGER PRIMARY KEY, collection, image);
CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, name, parent);
CREATE TABLE AgLibraryKeywordImage (id_local INTEGER PRIMARY KEY, image, tag);
BEGIN;""",
       f"INSERT INTO AgLibraryRootFolder VALUES (1, '{d}/');",
       "INSERT INTO AgLibraryFolder VALUES (2, 1, 'photos/');",
       "INSERT INTO AgLibraryCollection VALUES (3, 'com.adobe.ag.library.collection', 'Big', NULL);",
       "INSERT INTO AgLibraryKeyword VALUES (4, NULL, NULL), (5, 'Tag', 4);"]
for i in range(1, 3001):
    f, img = 10 * i, 10 * i + 1
    sql.append(f"INSERT INTO AgLibraryFile VALUES ({f}, 2, '{i:04d}', 'jpg');")
    sql.append(f"INSERT INTO Adobe_images VALUES ({img}, {f}, 4);")
    sql.append(f"INSERT INTO AgLibraryCollectionImage VALUES ({10 * i + 2}, 3, {img});")
    sql.append(f"INSERT INTO AgLibraryKeywordImage VALUES ({10 * i + 3}, {img}, 5);")
sql.append("COMMIT;")
subprocess.run(["sqlite3", f"{d}/Catalog.lrcat"], input="\n".join(sql), text=True, check=True)
PY
    config
    start $d/photos
    until_listed $d/photos/3000.jpg
    answer $d/Catalog.lrcat
    menu File "Import Lightroom Catalog…"; until_drawn "Next" 30
    menu Next; until_drawn "Import" 30
    kill_once_rewritten "$d/photos/*.xmp"
    menu Import
    wait $killer
    wait $GPID 2>/dev/null
    tagged=$(grep -l '>Tag<' $d/photos/*.xmp | wc -l)
    hidden=$(ls -A $d/photos $XDG_DATA_HOME/glimt/collections $XDG_STATE_HOME/glimt | grep -c '^\.glimt')
    got=$(python3 - $d/photos $MARKS $coll <<'PY'
import os, sys, xml.etree.ElementTree as ET
d, marks, coll = sys.argv[1:]
whole = 0
for i in range(1, 3001):
    try:
        text = open(f"{d}/{i:04d}.jpg.xmp").read()
        ET.fromstring(text)
        whole += ">Old<" in text
    except (OSError, ET.ParseError):
        pass
starred = sum(len(f) == 3 and f[1] == "2" and os.path.exists(f[2])
              for f in (l.rstrip("\n").split("\t") for l in open(marks)))
lines = open(coll).read().split("\n")
kept = lines[0] == "#GQview collection" and '"/tmp/elsewhere/kept.jpg"' in lines and all(
    l == "" or l.startswith("#") or (l.startswith('"/') and l.endswith('"')) for l in lines)
print(whole, starred, "collection whole" if kept else "collection broken")
PY
)
    got="$got $(grep -cx Mine $XDG_CONFIG_HOME/glimt/keywords)"
    if [ $v = new ]; then
        expect "killed while the import wrote the sidecars (the control)" \
            "$([ $tagged -gt 0 ] && [ $tagged -lt 3000 ] && echo yes)" yes
        expect "killed during a Lightroom import: each sidecar whole with its keyword, the stars, the collection and the keyword tree whole" \
            "$got" "3000 3000 collection whole 1"
        note "new: $tagged of 3000 sidecars with Lightroom's keyword, $hidden hidden files left"
    else note "old: $got; $tagged tagged, $hidden hidden left"; fi
    rm -rf $d
done

section "timings: the large folder and EXIF dates, with nothing else running"
if [ -n "$QUICK" ]; then
    echo "-- QUICK: large folder and EXIF timings left out"
else
    echo "-- large folder: 500,000 hard links (ten files: ext4 links one at most 65,000 times)"
    big=/tmp/big
    mkdir -p $big
    convert -size 1200x800 plasma: /tmp/big-0.jpg
    python3 -c "
import os, shutil
for s in range(10):
    src = f'/tmp/big-{s}.jpg'
    if s: shutil.copy('/tmp/big-0.jpg', src)
    for i in range(s, 500000, 10):
        os.link(src, f'$big/{i}.jpg')"
    # Each run of each version, and of the fixed reference (ref), in turn with the others.
    note "the reference: $(/opt/glimt-ref --version)"
    for run in 1 2; do for v in new old ref; do
        as_version $v
        config thumbnails=false
        start $big
        wait_first
        sleep 15
        note "$v run $run: $(first_image), RssAnon $(rss)"
        best big_ms_$v "$(first_image | grep -o '[0-9]*')"
        best big_mb_$v "$(rss | grep -o '[0-9]*')"
        quit
    done; done
    as_version new
    expect "first image within 1.5 times the last release's time" \
        "$(within $big_ms_new $big_ms_old 100)" yes
    expect "memory within 1.5 times the last release's" "$(within $big_mb_new $big_mb_old 20)" yes
    expect "first image within 1.5 times the reference's time" \
        "$(within $big_ms_new $big_ms_ref 100)" yes
    expect "memory within 1.5 times the reference's" "$(within $big_mb_new $big_mb_ref 20)" yes

    # A saved file list shows the first image at once while the folder is read again: the time
    # to the first image with the list that the run before saved, against the time without one,
    # in date order, where the listing looks at every file and the saved list holds the dates.
    # The best of two runs of each. The last release has no such setting, saves no list, and
    # takes as long both times. Waits for the "first image" line on stderr and for the list's
    # file, no text in the window.
    for v in new old; do
        as_version $v
        lists=$XDG_CACHE_HOME/glimt/lists
        config thumbnails=false sort=date remember_file_lists=true
        for run in 1 2; do
            rm -rf $XDG_CACHE_HOME/glimt
            start $big
            wait_first
            best list_without_$v "$(first_image | grep -o '[0-9]*')"
            # The list is saved once the folder is read whole; the last release saves none.
            [ $v = new ] && until_ok "[ -n \"\$(ls -A $lists 2>/dev/null)\" ]" 120
            quit
            start $big
            wait_first
            best list_with_$v "$(first_image | grep -o '[0-9]*')"
            quit
        done
        saved_lists="$(ls -A $lists 2>/dev/null | wc -l)"
        without=$(eval echo \$list_without_$v) with=$(eval echo \$list_with_$v)
        note "$v: first image in date order $without ms without a saved list, $with ms with it"
        if [ $v = new ]; then
            expect "a saved list shows the first image of 500,000 files in half the time or less" \
                "$saved_lists $([ $(( with * 2 )) -le $without ] && echo sooner)" "1 sooner"
        else note "old: $saved_lists saved lists"; fi
    done
    config thumbnails=false screen_profile=$adobe
    start $big
    wait_first
    sleep 15
    note "new with a screen profile: $(first_image), RssAnon $(rss)"
    quit

    # Work in the window's thread that grows with the list makes frames slow: the median of
    # the window thread's processor time per frame, printed at exit, with the whole list
    # selected and the Delete dialog drawn in every frame. Processor time, not time on the
    # clock: that varied by 20 ms and more from run to run with threads summing file sizes.
    # 0 ms here; a build that made a path of each selected file in every frame took 22 ms.
    # The controls that the median measured that state: the first image shown (frames are
    # counted only after it), the dialog naming all 500,000 files after the moves, and more
    # frames counted than the moves made. A key lost, or a refused Ctrl+A or Delete, otherwise
    # leaves cheap frames, or none at all, which print median 0.
    config thumbnails=false
    start $big
    wait_first
    shown=$(grep -c 'first image' /tmp/glimt.err)
    key ctrl+a                       # the whole list selected
    key ctrl+d                       # the Delete dialog drawn with it, in every frame
    for i in $(seq 100); do xdotool mousemove $((300 + 3 * i)) 400; sleep 0.05; done
    asked=$(where "Move 500,000 files to the trash?")
    key Escape
    quit
    median=$(grep -o 'frames: median [0-9]*' /tmp/glimt.err | grep -o '[0-9]*$')
    counted=$(grep -o '[0-9]* counted' /tmp/glimt.err | grep -o '^[0-9]*')
    note "new, 500,000 selected: $(grep -o 'frames: .*' /tmp/glimt.err)"
    expect "the first image shown, and the dialog names 500,000 files (the controls)" \
        "$shown $([ -n "$asked" ] && echo asked)" "1 asked"
    expect "more frames counted than the 100 moves" "$([ "${counted:-0}" -ge 100 ] && echo yes)" yes
    expect "frames within 10 ms with 500,000 files selected" \
        "$([ "${median:-9999}" -le 10 ] && echo yes)" yes

    echo "-- sorting 3,000 JPEGs of about 1 MB by EXIF date"
    e=/tmp/exif-dates
    mkdir -p $e
    convert -size 1400x1000 xc: +noise Random -quality 85 /tmp/noise-1mb.jpg
    for i in $(seq -w 1 3000); do cp /tmp/noise-1mb.jpg $e/$i.jpg; done
    exiftool -q -q -overwrite_original \
        '-DateTimeOriginal<${FileName;s/\.jpg//;$_=sprintf("2020:01:01 %02d:%02d:%02d",$_/3600,$_/60%60,$_%60)}' $e
    cat $e/* >/dev/null   # read once, so the first run is not timing the disk
    for run in 1 2; do for v in new old ref; do
        as_version $v
        config sort=exif_original thumbnails=false
        start $e
        wait_first
        note "$v run $run: $(first_image)"
        best exif_ms_$v "$(first_image | grep -o '[0-9]*')"
        quit
    done; done
    as_version new
    expect "sorted within 1.5 times the last release's time" "$(within $exif_ms_new $exif_ms_old 100)" yes
    expect "sorted within 1.5 times the reference's time" "$(within $exif_ms_new $exif_ms_ref 100)" yes
    rm -rf $e   # 3 GB
fi

section "the folder tree: 100,000 folders, opened at the folder shown, one opened by a click"
d=/tmp/tree
mkdir -p $d/many
(cd $d/many && seq -f 'f%06.0f' 100000 | xargs mkdir -p)
convert -size 64x64 xc:blue $d/many/f000002/b.png
for v in new old; do
    as_version $v
    for tree in false true; do
        config folder_tree=$tree
        start $d/many; sleep 6
        shot tree-$v-$tree
        # Drawn again and again, the pointer moving over it: told, not checked, as drawing the
        # frame in software under Xvfb costs more than the tree does in either version.
        (for i in $(seq 60); do xdotool mousemove 60 $((200 + i % 2 * 40)); sleep 0.05; done) &
        mover=$!
        ticks=$(busy); wait $mover
        eval "ticks_$tree=$ticks"
        if [ $tree = true ]; then
            note "$v: f000002 at $(remote where f000002 | tr -d '\0')"
            menu f000002; sleep 2
            shot tree-$v-clicked
            opened=$(remote current | tr -d '\0')
        fi
        quit
    done
    note "$v: ticks in 3 s with the pointer moving: $ticks_false without the tree, $ticks_true with 100,000 folders in it"
    if [ $v = new ]; then
        expect "the tree's folder opened by a click" "$opened" "$d/many/f000002/b.png"
    fi
done
rm -rf $d

section "as a Flatpak: the host's programs asked of flatpak-spawn, the fallbacks taken on the host"
# A stand-in flatpak-spawn runs the host command here, as the real one does on the host, its
# flags (--host, --env=…) dropped; Glimt takes itself for a Flatpak from FLATPAK_ID. So the
# one place that asks what the host has (host_has_program) and every fallback it decides run here.
cat >/tmp/stub/flatpak-spawn <<'STUB'
#!/bin/sh
while [ "${1#-}" != "$1" ]; do shift; done
exec "$@"
STUB
chmod +x /tmp/stub/flatpak-spawn
d=/tmp/flatpak
mkdir -p $d/kde
convert -size 64x64 xc:red $d/a.jpg
convert -size 64x64 xc:blue $d/kde/k.jpg
# No zenity on the host, kdialog there: the collection dialog (o) goes through kdialog, and its
# answer, a folder, is opened.
rm -f /tmp/stub/zenity
printf '#!/bin/sh\necho "%s"\n' $d/kde >/tmp/stub/kdialog; chmod +x /tmp/stub/kdialog
# The host's screen saver inhibitor: found and started for full screen (looked for in a thread
# since 0.42), and ended when full screen ends.
printf '#!/bin/sh\necho $$ >%s/inhibited\nexec cat\n' $d >/tmp/stub/gnome-session-inhibit
chmod +x /tmp/stub/gnome-session-inhibit
export FLATPAK_ID=io.github.thornbux.Glimt
config
start $d/a.jpg; sleep 2
key o; sleep 3
opened=$(remote current | tr -d '\0')
key f; sleep 2
ticks=$(busy)
key f; sleep 2
ended=$(kill -0 "$(cat $d/inhibited 2>/dev/null)" 2>/dev/null || echo yes)
quit
unset FLATPAK_ID
expect "no zenity on the host: kdialog's answer opened" "$opened" "$d/kde/k.jpg"
expect "the host's inhibitor started, and full screen at rest" "$([ -e $d/inhibited ] && [ $ticks -lt 60 ] && echo yes)" yes
expect "the inhibitor ended with full screen" "$ended" yes

echo "-- not tested here, by hand: the Flatpak (two windows with Ctrl+N, --remote next to the"
echo "   focused one, --remote-all next to both, --remote-all quit)"
if [ $FAILED -gt 0 ]; then echo "$FAILED checks failed"; exit 1; fi
echo "every check passed"
