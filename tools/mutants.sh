#!/bin/bash
# Mutation testing with cargo-mutants, in Docker through tools/check.sh (its image, volumes and
# turns among the checks), for the code that decides what happens to the user's files:
#
#   tools/mutants.sh [FILE…]   the mutants of each file, by default job_decisions.rs,
#                              transfer_plan.rs, delete_plan.rs, rename_plan.rs, the steps of
#                              file_io.rs and journal.rs
#
# cargo-mutants changes one thing in the code at a time (a condition turned round, a function
# that returns a default) and runs the tests. A mutant the tests do not catch is code no test
# holds: it gets a test, or a reason it needs none. The output of each file is in
# target/mutants/FILE/mutants.out (missed.txt lists the mutants that survived), and the time
# each file took is printed at the end.
#
# Each file is run twice. First with the tests of the modules that call into it, which catch
# most mutants in a fraction of the time, then with the whole suite for the mutants that
# survived the first run, so a mutant that survives both survives every test. A run goes on
# where the last left off (--iterate): a mutant caught before is not run again. Remove the
# file's folder in target/mutants to run all its mutants again.
#
# The tests of support::source_rules are left out. They read the source, not what it does, and
# the comment that cargo-mutants writes beside its change makes a line too long for
# comments_fit_the_width, which would count every mutant as caught.
#
# Two mutants are built at once (--jobs 2), and the run takes one of check.sh's turns. Their tests
# run one at a time, each from a clean start (`runner` below). The copies are built in the build
# volume, in a folder of this checkout's own under /target/mutants, which check.sh's sweep keeps.
# Only this checkout's folder is cleared.
set -u
cd "$(dirname "$0")/.." || exit 2
version=27.1.0
[ $# -gt 0 ] || set -- src/files/job_decisions.rs src/files/transfer_plan.rs \
    src/files/delete_plan.rs src/files/rename_plan.rs src/files/file_io.rs src/files/journal.rs

# The steps of file_io and the judgements of their failures, the one part of its 650 mutants
# that decides about the user's files.
file_io_steps='(replace|in) (rename_never_over|rename_noreplace|same_file_by_opening|'\
'SameFile<.*>::remove_second_name|put_aside|PutAside::hidden|unlink|unlink_linked|'\
'unlink_was_refused|may_have_been_done|may_have_been_done_on|type_of_the_steps_mount|'\
'step_error_inside|done_after_all|where_a_step_left_the_file|sync_folder_of|sync_folder|'\
'sync_file_system_of|is_put_on_disk_by_one_sync|sync_of_the_whole_commits|'\
'sync_folder_or_its_file_system|copy_never_over|move_never_over|put_file_back|remove_checked|'\
'copy_never_over_until_stopped|move_never_over_until_stopped|copy_whole|create_copy_at|'\
'copy_into|holds_all_written|remove_copy_made|still_the_file_copied|is_still_the_file_copied|'\
'is_the_file_picked|copy_until_stopped|replace|taken_back|CopyWritten::whole_at|'\
'StepError::[a-z_]+|BeforeRename::[a-z_]+|Renamed::[a-z_]+|PendingSync::[a-z_]+|'\
'FolderSyncs::[a-z_]+|CopyMade::[a-z_]+|CopyTakenBack::[a-z_]+|copy_under_a_hidden_name|'\
'name_the_copy)( |$)'
# The functions of journal.rs that decide what a start, a repair or an Undo does with the logs and
# the user's files, the part of its 400 mutants that decides; the writers of records, the tellers
# and the stand-ins that a test gives for the volumes, the medium and the boot are left out.
journal_deciders='(replace|in) (repair_cut_short|finished_plan|repaired|names_left|leave_names|'\
'is_followed|files_of|done_by_names|renames_done_in|renames_done_found|read_at_start|'\
'move_job_cut_short|folder_job_done|back_from_the_trash|records_without_steps|'\
'put_right_a_delete|steps_left|is_named_anew|sidecars_back_from_hiding|give_back_from_hiding|'\
'may_be_hidden|rename_records|another_file_at|'\
'unplanned_sidecars_follow_their_photos|unplanned_sidecar_follows|repair_step|finish_step|undo|'\
'finish|do_steps|rename_step|names_held|jobs_cut_short_holding_their_names|can_be_looked_at|'\
'name_seen|look_at_folder|key_now|halves|marks_when_begun|entries_followed|parse_known_line|'\
'DeleteLog::keep_[a-z_]+|DeleteLog::remove_once_forgotten|MoveLog::remove_[a-z_]+|'\
'Journal::count_[a-z_]+|Journal::into_renames_done)( |$)'
# Runs a test binary that cargo-mutants built (cargo's runner), one at a time, after taking away
# what an earlier run left in the folders that every run shares: the trash at the top of
# /dev/shm, the home trash and the tests' temporary folders. A run cut short by its time limit,
# or a mutant's test that failed halfway, leaves files there that fail the next runs' tests,
# whatever their mutants, so that those would count as caught. The tests get the temporary
# folder that check.sh's tests have.
runner='#!/bin/sh
exec 9>"${0%/*}/tests.lock"
flock 9
rm -rf /dev/shm/.Trash-* /dev/shm/glimt-test-* /tmp/glimt-test-* "$HOME/.local/share/Trash"
TMPDIR=/tmp exec "$@"'

# Runs the mutants of the file $1, in the container. The first run takes the tests of the
# modules that call into the file, the second the whole suite.
mutate() {
    local file=$1 near=() only=() out started
    case $file in
    src/files/job_decisions.rs) near=(files::job_decisions files::journal files::file_ops) ;;
    src/files/transfer_plan.rs) near=(files::transfer_plan files::transfer_steps files::file_ops) ;;
    src/files/transfer_steps.rs) near=(files::transfer_steps files::file_ops files::journal) ;;
    src/files/delete_plan.rs) near=(files::delete_plan files::file_ops files::journal) ;;
    src/files/rename_plan.rs) near=(files::rename_plan files::journal files::file_ops) ;;
    src/files/file_io.rs) near=(files::) only=(--re "$file_io_steps") ;;
    src/files/journal.rs) near=(files::journal) only=(--re "$journal_deciders") ;;
    esac
    out=target/mutants/$(basename "$file" .rs)
    mkdir -p "$out"
    local run=(cargo mutants --profile quick --all-features --jobs 2 --iterate -f "$file"
        "${only[@]}" -o "$out")
    started=$SECONDS
    if [ ${#near[@]} -gt 0 ]; then
        echo "== $file: the tests of ${near[*]}"
        "${run[@]}" -- -- --skip source_rules "${near[@]}"
    fi
    echo "== $file: the whole suite, for the mutants that survived"
    "${run[@]}" -- -- --skip source_rules
    local status=$?
    times="$times$file: $(((SECONDS - started) / 60)) minutes, exit $status"$'\n'
    [ -s "$out/mutants.out/missed.txt" ] && cat "$out/mutants.out/missed.txt"
    return $status
}

files=$(printf ' %q' "$@")
exec tools/check.sh "
set -u
$(declare -p version file_io_steps journal_deciders runner)
$(declare -f mutate)
export TMPDIR=/target/mutants/\$(basename \"\$CARGO_TARGET_DIR\")
unset CARGO_TARGET_DIR
rm -rf \"\$TMPDIR\" && mkdir -p \"\$TMPDIR\" || exit 2
tool=/target/mutants/cargo-mutants-\$version
[ -x \"\$tool/bin/cargo-mutants\" ] ||
    cargo install -q --locked --root \"\$tool\" --version \"\$version\" cargo-mutants || exit 2
export PATH=\"\$tool/bin:\$PATH\"
printf '%s\\n' \"\$runner\" > \"\$TMPDIR/run-tests\" && chmod +x \"\$TMPDIR/run-tests\" || exit 2
host=\$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export \"CARGO_TARGET_\${host}_RUNNER=\$TMPDIR/run-tests\"
times= r=0
for file in$files; do mutate \"\$file\" || r=1; done
rm -rf \"\$TMPDIR\"
printf '%s' \"\$times\"
exit \$r"
