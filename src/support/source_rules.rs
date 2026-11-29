//! Checks of the source itself, run as tests: the layout AGENTS.md describes under "Code
//! layout", so a file cannot drift from it unnoticed. They read each file as code only
//! (`code_lines`: comments and the insides of literals blanked), so a string or a comment is
//! never taken for an item, an import or a function. Only `retired_names_stay_gone` also reads
//! the comments, for the names of code in backticks there (`comment_lines`).

use std::collections::HashSet;
use std::path::Path;

/// What `config_writes` gives as the setting written when the settings are handed on whole, so
/// that any of them may be changed.
const ALL_SETTINGS: &str = "*";

/// The names that 0.74.0's naming review retired, because a reader new to the code could not tell
/// from them what they hold or do, and the names of plugins and decoder plugins, which 0.75.0
/// renamed tools and added formats. Beside each is the name that took its place, which is the one
/// to use. `retired_names_stay_gone` fails when one comes back in the code, or in backticks in a
/// comment, which always names code. These names are retired in every file: names of more than one
/// word, abbreviations and private images. An everyday word is in `RETIRED_IN_FILE` instead. A name
/// that is now another thing's right name (`status`, `shown`, `turn`) is not here, nor are the old
/// names of settings and actions, which are words of users' files rather than of the code.
const RETIRED_NAMES: &[&str] = &[
    // The window's parts (main.rs).
    "prefs",         // preferences
    "Prefs",         // Preferences
    "dups",          // find_duplicates
    "Dups",          // FindDuplicates
    "pan_window",    // pan_view
    "print_window",  // print_dialog
    "focus_by_keys", // is_focus_from_keys
    "last_view",     // last_image_area
    "image_id",      // image_area_id
    "notices_tx",    // notice_sender
    "notices_rx",    // notices
    "lightroom_rx",  // lightroom_catalog_answer
    "save_as_last",  // save_as_choices
    "own_program",   // new_window_program
    // The image area (viewer/view.rs).
    "full_ok",       // full_resolution_count
    "set_rotate",    // set_auto_rotate
    "one_at_a_time", // changes_one_pane_at_a_time
    "paint_other",   // paint_panes
    "compare_other", // compared_image
    "files_gen",     // version, list_version
    // The slideshow, Save As and pan view (viewer/).
    "at_start",      // start_after_listing
    "whole_shuffle", // keeps_its_order
    "days_stop",     // stop_reading_days
    "add_gone",      // add_removed
    "as_read",       // read_days
    "ymd",           // parse_date
    // The side panel and the status bar (ui/file_list.rs).
    "CELL_EXTRA",         // CELL_PADDING
    "CELL_EXTRA_NO_NAME", // CELL_PADDING_NO_NAME
    "grid_cols",          // grid_columns
    "area_grid_shown",    // is_area_grid_shown
    "area_grid_on",       // is_area_grid_on
    "pane_info",          // pane_images
    "selected_rx",        // selection_sum
    "selection_is",       // set_selection_size
    "scroll_to_cur",      // scroll_to_shown
    "scroll_to_current",  // scroll_to_shown
    "cur_size",           // shown_size
    "forget_place",       // forget_position_text
    // The info panel (ui/info_panel.rs).
    "exif_jobs",          // exif_requests
    "exif_rx",            // exif_answers
    "exif_window",        // is_exif_window_open
    "want_exif",          // request_and_take_exif
    "meta_of",            // metadata_edit_of
    "save_meta",          // save_metadata_edit
    "tag_files",          // set_keyword_on_files
    "exif_panel_setting", // info_panel_setting
    // The look and the window (ui/theme.rs, ui/window.rs).
    "look_rx",       // look_answer
    "screen_rx",     // screen_profile_answer
    "ask_screen",    // ask_screen_profile
    "Ender",         // InhibitorStop
    "inhibit_on",    // inhibit_asked
    "kiosk_quit",    // kiosk_may_quit
    "closes_asked",  // close_requests
    "close_saved",   // turn_tried_at_close
    "turn_saved",    // forget_turn_tried_at_close
    "menu_away",     // pointer_left_menu_at
    "POINTER_STILL", // HIDE_POINTER_AFTER
    "window_shown",  // is_window_visible
    // The dialogs, menus, actions and Preferences (ui/).
    "asked_for",       // asked
    "prompt_answered", // take_prompt_answer
    "answer_prompt",   // act_on_prompt_answer
    "delete_shown",    // delete_dialog_opened_at
    "file_dialog_rx",  // picked_path
    "confirm_folder",  // is_confirming_folder_trash
    "ENTER_AFTER",     // ENTER_IGNORED_FOR
    "delete_what",     // delete_dialog_subject
    "use_screen",      // choose_screen_profile
    "list_act",        // chosen
    "iconed",          // with_icon
    "OWN_KEYS",        // USER_KEYS
    "use_own_keys",    // use_user_keys
    "in_build",        // is_in_build
    "focus_search",    // search_takes_focus
    // What is open: the list, the folder, the search and collections (model/).
    "cur",               // shown
    "set_cur",           // set_shown
    "cur_row",           // shown_row
    "anchor_or_cur",     // anchor_or_shown
    "take_slots",        // take_loaded_images
    "keep_slot",         // keep_loaded_image
    "keep_slots",        // keep_loaded_images
    "forget_slot",       // forget_loaded_image
    "remember_details",  // remember_size_and_date
    "forget_details",    // forget_sizes_and_dates
    "forget_details_of", // forget_size_and_date_of
    "pan_thumb",         // note_pan_thumb
    "right_click",       // select_on_right_click
    "set_unchecked",     // set_unchecked_entries
    "selection_size",    // sum_selection_size
    "quiet_targets",     // targets_without_notice
    "place_of",          // position_text_of
    "only_held_back",    // only_hidden_selected
    "selected_and_held", // selected_with_hidden
    "list_parts",        // lists_tree_in_parts
    "relist",            // relist_when_done, read_folder_again
    "went_to",           // first_part_shown
    "take_files",        // take_listed_files
    "keep_found",        // keep_files_with_size
    "match_rx",          // match_size_rx
    "exif_stale",        // exif_to_read_again
    "holds_exif_reads",  // exif_search_waits_for_writes
    "exif_follow_list",  // index_new_names
    "edit_told",         // edit_open_collection
    // How files change on disk (files/).
    "deleted_sender",  // report_sender
    "deleted_tx",      // report_tx
    "receive_deleted", // receive_operation_report
    "take_renamed",    // take_rename_outcome
    "let_go_of_ended", // drop_ended_jobs
    "none_saving",     // are_free_to_change
    "work_left",       // is_writing
    "same_id",         // same_fingerprint
    "writes_keywords", // is_writing_sidecars
    "writes_of",       // jobs_writing_sidecar_of
    "paths_moved",     // follow_moved_paths
    "fs_type",         // file_system_type_or_test
    "fat_type",        // fat_file_system_type
    "mount_type",      // file_system_type
    "mount_type_in",   // file_system_type_in
    "fs_type_in_udev", // file_system_type_in_udev
    "new_beside",      // create_temp_beside
    "own_tag",         // instance_tag
    "own_dir",         // open_top_trash
    "trash_name",      // name_in_trash
    "Dog",             // WatchdogState
    "dog",             // watchdog
    "host_has",        // host_has_program
    "DEFAULT_DELAY",   // DEFAULT_SLIDESHOW_DELAY
    "MAX_DELAY",       // MAX_SLIDESHOW_DELAY
    // From a file to pixels and back (images/).
    "Hist",                    // HistogramCounts
    "jpeg_ends",               // is_whole_jpeg_file
    "whole_jpeg",              // is_whole_jpeg
    "quarter_turn",            // is_quarter_turn
    "read_opened",             // read_open_file
    "MAX_DECODE",              // MAX_DECODE_BYTES
    "MAX_ANIMATION",           // MAX_ANIMATION_BYTES
    "stem_and",                // stem_with_suffix
    "file_key",                // file_id
    "meta_key",                // file_id_from_metadata
    "key_of",                  // file_id_from_inode
    "replace_holding_sidecar", // replace_with_sidecar_locked
    "like_srgb",               // is_like_srgb
    "worth_marking",           // should_mark_failed
    // What is said about an image (metadata/).
    "parse_access", // parse_alt_text
    "write_access", // write_alt_text
    "set_access",   // set_alt_text
    "held_in",      // lock_sidecar_in
    "held_all",     // lock_sidecars
    "held_all_in",  // lock_sidecars_in
    "update_held",  // update_locked_sidecar
    "lock_slot",    // sidecar_lock_number
    "adobe_rgb",    // is_adobe_rgb
    "put_folder",   // follow_folder
    "put_known",    // follow_known
    // The features with a window of their own (features/).
    "in_block",            // block_matches
    "Fed",                 // WatchdogWriter
    "PAGE_TEXT",           // PAGE_TEXT_HEIGHT
    "layout_of",           // layout_from_settings
    "own_or_none",         // is_own_or_missing
    "dir_of_another",      // is_another_users_dir
    "remote_one",          // handle_remote
    "waiting_select",      // waiting_selects
    "answer_held_selects", // answer_waiting_selects
    // What the rest is built on (support/).
    "CPU_USE",        // CPU_USE_LEVEL
    "ONE_ARENA",      // HAS_ONE_MALLOC_ARENA
    "number_marks",   // number_separators
    "marks_of",       // number_separators_of
    "qualifiers_off", // without_qualifiers
    // Found missing in 0.74.0's first audit.
    "clean_in",          // remove_orphaned_thumbnails_in
    "deleted_rx",        // report_rx
    "jobs_shown",        // first_job_and_count
    "list_place",        // opened_folder_hash
    "other_lines",       // non_entry_lines
    "root_now",          // typed_root_folder
    "take_lightroom",    // takes_lightroom_stars
    "undo_left",         // ReportedUndo::Remainder
    "move_held",         // move_lock
    "has_access",        // has_alt_text
    "is_unlocked",       // open_if_unlocked
    "background_paths",  // held_back_files
    "renamed_in_place",  // note_names_changed
    "places_changed",    // forget_places
    "keep_full_only",    // keep_full_resolution_only
    "forget_decoded",    // forget_loaded_images
    "request_exif",      // request_and_take_exif
    "lightroom_catalog", // lightroom_catalog_answer
    // 0.75.0: plugins became tools, and decoder plugins added formats.
    "plugin",                        // tool
    "plugins",                       // tools
    "Plugin",                        // Tool
    "PLUGIN",                        // TOOL
    "RunningPlugins",                // RunningTools
    "plugins_menu",                  // tools_menu
    "plugins_running",               // tools_running
    "reads_and_runs_a_plugin",       // reads_and_runs_a_tool
    "decoder_plugins",               // added_formats
    "installed_decoders",            // installed_formats
    "survives_broken_decoder_files", // survives_broken_format_files
];

/// The everyday words that 0.74.0's naming review retired, each in every file where it was a name
/// in code at v0.73.0 and is none now: the file that defined it and the files that used it. The
/// list was made from v0.73.0's sources with `code_lines`, and the comment gives the name that
/// took the word's place in the file that defined it. Elsewhere such a word may be the right name
/// of something else, as `ratio` of an aspect ratio.
const RETIRED_IN_FILE: &[(&str, &str)] = &[
    ("cli.rs", "more"),                     // more_paths
    ("features/check.rs", "Check"),         // ImageCheck
    ("features/check.rs", "go"),            // show_file
    ("features/duplicates.rs", "SIDE"),     // SIGNATURE_SIDE
    ("features/duplicates.rs", "cancel"),   // is_cancelled
    ("features/duplicates.rs", "caught"),   // catch_panic
    ("features/duplicates.rs", "go"),       // show_file
    ("features/duplicates.rs", "held"),     // lock, lock_sidecar
    ("features/duplicates.rs", "parallel"), // on_all_cores
    ("features/duplicates.rs", "parts"),    // part_means
    ("features/duplicates.rs", "stopped"),  // is_stopped, tell_background_stopped
    ("features/print.rs", "CAPTION"),       // CAPTION_HEIGHT
    ("features/print.rs", "LIMIT"),         // PROGRAM_TIME_LIMIT
    ("features/print.rs", "MM"),            // POINTS_PER_MM
    ("features/print.rs", "PREVIEWED"),     // MAX_PREVIEWS
    ("features/print.rs", "limited"),       // short_output_of
    ("features/print.rs", "place"),         // position_text
    ("features/print.rs", "survive"),       // catch_panic_as_error
    ("features/remote.rs", "ANSWERING"),    // UNFINISHED_ANSWERS
    ("features/remote.rs", "Answering"),    // UnfinishedAnswer
    ("features/remote.rs", "ME"),           // INSTANCE_ID
    ("features/remote.rs", "UNANSWERED"),   // TIMED_OUT
    ("features/remote.rs", "claim"),        // bind_socket
    ("features/remote.rs", "deliver"),      // send_and_print_answer
    ("features/remote.rs", "go"),           // show_file
    ("features/remote.rs", "held"),         // lock, lock_sidecar
    ("features/remote.rs", "known"),        // is_known_command
    ("features/remote.rs", "live"),         // live_sockets
    ("features/remote.rs", "queued"),       // has_waiting_client
    ("features/remote.rs", "unanswered"),   // timed_out
    ("features/tools.rs", "Running"),       // RunningTools
    ("features/tools.rs", "takes"),         // handles_name
    ("files/backup.rs", "FileKey"),         // FileId
    ("files/config.rs", "LOCKED"),          // SETTINGS_LOCKED
    ("files/config.rs", "SAVED"),           // LAST_SAVED_TEXT
    ("files/config.rs", "pos"),             // position
    ("files/external.rs", "LIMIT"),         // PROGRAM_TIME_LIMIT
    ("files/external.rs", "failure"),       // failure_text
    ("files/external.rs", "heif"),          // decode_heif
    ("files/external.rs", "knows"),         // is_program_found
    ("files/external.rs", "limited"),       // short_output_of
    ("files/external.rs", "upright"),       // upright_size
    ("files/file_io.rs", "Work"),           // FileOperations, QueuedWrite
    ("files/file_io.rs", "caught"),         // catch_panic
    ("files/file_io.rs", "land"),           // save_copy_with_sidecar
    ("files/file_io.rs", "plain"),          // explain_rename_error
    ("files/file_io.rs", "serial"),         // start_ordered_worker
    ("files/file_io.rs", "writable"),       // check_writable
    ("files/file_ops.rs", "Deleted"),       // OperationReport
    ("files/file_ops.rs", "Hold"),          // SlideStep::Wait, HeldBackFiles
    ("files/file_ops.rs", "Renamed"),       // RenameOutcome
    ("files/file_ops.rs", "Thrown"),        // TrashMove
    ("files/file_ops.rs", "Work"),          // FileOperations, QueuedWrite
    ("files/file_ops.rs", "begin"),         // start_journal
    ("files/file_ops.rs", "caught"),        // catch_panic
    ("files/file_ops.rs", "details"),       // sizes_and_dates
    ("files/file_ops.rs", "did"),           // count_done
    ("files/file_ops.rs", "doing"),         // activity
    ("files/file_ops.rs", "hold"),          // hold_back_while_writing
    ("files/file_ops.rs", "ids"),           // fingerprints
    ("files/file_ops.rs", "interrupted"),   // cut_short_plans
    ("files/file_ops.rs", "land"),          // save_copy_with_sidecar
    ("files/file_ops.rs", "linked"),        // is_linked
    ("files/file_ops.rs", "listings"),      // whole_listings
    ("files/file_ops.rs", "orient"),        // turn
    ("files/file_ops.rs", "place"),         // position_text
    ("files/file_ops.rs", "refill"),        // refill_preload
    ("files/file_ops.rs", "serial"),        // start_ordered_worker
    ("files/file_ops.rs", "settle"),        // repair_cut_short, run_background_until
    ("files/file_ops.rs", "slots"),         // loaded_images
    ("files/file_ops.rs", "survive"),       // catch_panic_as_error
    ("files/file_ops.rs", "taken"),         // name_in_the_way
    ("files/file_ops.rs", "thrown"),        // trash_move
    ("files/file_ops.rs", "touches"),       // held_back_files
    ("files/file_ops.rs", "touching"),      // held_back_files
    ("files/journal.rs", "begin"),          // start_journal
    ("files/journal.rs", "free"),           // open_if_unlocked
    ("files/journal.rs", "interrupted"),    // cut_short_plans
    ("files/journal.rs", "linked"),         // is_linked
    ("files/journal.rs", "settle"),         // repair_cut_short, run_background_until
    ("files/portal.rs", "DEST"),            // PORTAL_BUS_NAME
    ("files/portal.rs", "PATH"),            // PORTAL_OBJECT_PATH
    ("files/portal.rs", "within"),          // with_time_limit
    ("files/trash.rs", "LIMIT"),            // PROGRAM_TIME_LIMIT
    ("files/trash.rs", "Thrown"),           // TrashMove
    ("files/trash.rs", "Trashed"),          // TrashEntry
    ("files/trash.rs", "thrown"),           // trash_move
    ("images/added_formats.rs", "Decoder"), // AddedFormat
    ("images/added_formats.rs", "LIMIT"),   // PROGRAM_TIME_LIMIT
    ("images/added_formats.rs", "decoder"), // format
    ("images/added_formats.rs", "takes"),   // handles_name
    ("images/colour.rs", "limited"),        // short_output_of
    ("images/colour.rs", "set_up"),         // set_up_colour
    ("images/decode.rs", "Small"),          // ShrunkImage
    ("images/decode.rs", "caught"),         // catch_panic
    ("images/decode.rs", "fits"),           // fits_decode_limit
    ("images/decode.rs", "heif"),           // decode_heif
    ("images/decode.rs", "open_file"),      // open_regular_with_metadata
    ("images/decode.rs", "survive"),        // catch_panic_as_error
    ("images/save.rs", "FileKey"),          // FileId
    ("images/save.rs", "Held"),             // SidecarLock
    ("images/save.rs", "Kind"),             // Encoding
    ("images/save.rs", "LIMIT"),            // PROGRAM_TIME_LIMIT
    ("images/save.rs", "held"),             // lock, lock_sidecar
    ("images/save.rs", "land"),             // save_copy_with_sidecar
    ("images/save.rs", "smaller"),          // shrink_to_long_side
    ("images/save.rs", "without"),          // without_thumbnails, without_property
    ("images/save.rs", "writable"),         // check_writable
    ("images/thumbs.rs", "FAILED"),         // FAILED_DIR
    ("images/thumbs.rs", "clean"),          // remove_orphaned_thumbnails
    ("images/thumbs.rs", "survive"),        // catch_panic_as_error
    ("main.rs", "Check"),                   // ImageCheck
    ("main.rs", "Choice"),                  // SaveAsChoices
    ("main.rs", "FromDesktop"),             // DesktopSettings
    ("main.rs", "Info"),                    // InfoPanel
    ("main.rs", "Notices"),                 // NoticeSender
    ("main.rs", "Pan"),                     // PanView
    ("main.rs", "Running"),                 // RunningTools
    ("main.rs", "View"),                    // ImageArea
    ("main.rs", "Work"),                    // FileOperations, QueuedWrite
    ("main.rs", "act"),                     // chosen
    ("main.rs", "desktop"),                 // desktop_settings, read_desktop_look
    ("main.rs", "rotation"),                // auto_rotate
    ("main.rs", "set_up"),                  // set_up_colour
    ("metadata/exif.rs", "caught"),         // catch_panic
    ("metadata/exif.rs", "mul"),            // compose_orientations
    ("metadata/exif.rs", "ratio"),          // rational
    ("metadata/lightroom.rs", "COLUMN"),    // COLUMN_END
    ("metadata/lightroom.rs", "LIMIT"),     // PROGRAM_TIME_LIMIT
    ("metadata/lightroom.rs", "NEEDS"),     // NEEDS_SQLITE3
    ("metadata/lightroom.rs", "ROW"),       // ROW_END
    ("metadata/lightroom.rs", "differ"),    // differing_stars
    ("metadata/lightroom.rs", "members"),   // collection_images
    ("metadata/lightroom.rs", "stopped"),   // is_stopped, tell_background_stopped
    ("metadata/lightroom.rs", "tagged"),    // image_keyword_ids
    ("metadata/marks.rs", "Seen"),          // FileStamp
    ("metadata/marks.rs", "known"),         // is_known_command
    ("metadata/marks.rs", "seen"),          // file_stamp
    ("metadata/marks.rs", "without"),       // without_thumbnails, without_property
    ("metadata/xmp.rs", "Access"),          // AltText
    ("metadata/xmp.rs", "Held"),            // SidecarLock
    ("metadata/xmp.rs", "Meta"),            // KeywordsAndComment
    ("metadata/xmp.rs", "SLOTS"),           // SIDECAR_LOCKS
    ("metadata/xmp.rs", "access"),          // alt_text
    ("metadata/xmp.rs", "held"),            // lock, lock_sidecar
    ("metadata/xmp.rs", "land"),            // save_copy_with_sidecar
    ("metadata/xmp.rs", "leaf"),            // keyword_of_path
    ("metadata/xmp.rs", "linked"),          // is_linked
    ("metadata/xmp.rs", "locks"),           // lock_dir
    ("metadata/xmp.rs", "same"),            // same_keyword
    ("metadata/xmp.rs", "without"),         // without_thumbnails, without_property
    ("metadata/xmp_packet.rs", "Access"),   // AltText
    ("metadata/xmp_packet.rs", "Meta"),     // KeywordsAndComment
    ("metadata/xmp_packet.rs", "access"),   // alt_text
    ("metadata/xmp_packet.rs", "leaf"),     // keyword_of_path
    ("metadata/xmp_packet.rs", "mul"),      // compose_orientations
    ("metadata/xmp_packet.rs", "same"),     // same_keyword
    ("metadata/xmp_packet.rs", "without"),  // without_thumbnails, without_property
    ("model/collections.rs", "LISTS"),      // LIST_EXTS
    ("model/collections.rs", "act"),        // chosen
    ("model/collections.rs", "lexical"),    // lexically_normal
    ("model/collections.rs", "settle"),     // repair_cut_short, run_background_until
    ("model/collections.rs", "valid"),      // valid_collection_name
    ("model/folder.rs", "Slot"),            // LoadedImage
    ("model/folder.rs", "after"),           // replacing
    ("model/folder.rs", "go"),              // show_file
    ("model/folder.rs", "listings"),        // whole_listings
    ("model/folder.rs", "orient"),          // turn
    ("model/folder.rs", "refill"),          // refill_preload
    ("model/folder.rs", "settle"),          // repair_cut_short, run_background_until
    ("model/folder.rs", "slots"),           // loaded_images
    ("model/folder.rs", "stopped"),         // is_stopped, tell_background_stopped
    ("model/folder.rs", "watch"),           // start_watching
    ("model/folder.rs", "watching"),        // watcher_generation
    ("model/list.rs", "Slot"),              // LoadedImage
    ("model/list.rs", "after"),             // replacing
    ("model/list.rs", "anim"),              // frames
    ("model/list.rs", "details"),           // sizes_and_dates
    ("model/list.rs", "hist"),              // histogram
    ("model/list.rs", "shows"),             // shows_file
    ("model/list.rs", "slots"),             // loaded_images
    ("model/list.rs", "transparent"),       // has_transparency
    ("model/listing.rs", "FileKey"),        // FileId
    ("model/search.rs", "caught"),          // catch_panic
    ("model/search.rs", "settle"),          // repair_cut_short, run_background_until
    ("model/search.rs", "stopped"),         // is_stopped, tell_background_stopped
    ("model/selection.rs", "go"),           // show_file
    ("model/selection.rs", "orient"),       // turn
    ("model/selection.rs", "place"),        // position_text
    ("model/selection.rs", "refill"),       // refill_preload
    ("model/selection.rs", "shows"),        // shows_file
    ("support/lang.rs", "CURRENT"),         // CURRENT_TRANSLATION
    ("support/lang.rs", "Table"),           // Translation
    ("support/source_rules.rs", "Place"),   // SlideshowPosition, Section
    ("support/source_rules.rs", "place"),   // position_text
    ("support/test_hooks.rs", "LABELS"),    // THIS_FRAME
    ("support/test_hooks.rs", "LAST"),      // LAST_FRAME
    ("support/test_hooks.rs", "note"),      // note_label
    ("support/test_support.rs", "settle"),  // repair_cut_short, run_background_until
    ("support/threads.rs", "Notices"),      // NoticeSender
    ("support/threads.rs", "caught"),       // catch_panic
    ("ui/accessibility.rs", "access"),      // alt_text
    ("ui/actions.rs", "Pan"),               // PanView
    ("ui/actions.rs", "launch"),            // open_shown_in
    ("ui/actions.rs", "settle"),            // repair_cut_short, run_background_until
    ("ui/actions.rs", "slots"),             // loaded_images
    ("ui/actions.rs", "stopped"),           // is_stopped, tell_background_stopped
    ("ui/actions.rs", "survive"),           // catch_panic_as_error
    ("ui/dialogs.rs", "Deleted"),           // OperationReport
    ("ui/dialogs.rs", "built_in"),          // is_built_in
    ("ui/dialogs.rs", "go"),                // show_file
    ("ui/dialogs.rs", "place"),             // position_text
    ("ui/dialogs.rs", "settle"),            // repair_cut_short, run_background_until
    ("ui/dialogs.rs", "stopped"),           // is_stopped, tell_background_stopped
    ("ui/dialogs.rs", "touches"),           // held_back_files
    ("ui/dialogs.rs", "unchanged"),         // is_unchanged
    ("ui/file_list.rs", "THUMBS"),          // THUMB_SIZES
    ("ui/file_list.rs", "ThumbView"),       // OnScreenFiles
    ("ui/file_list.rs", "anim"),            // frames
    ("ui/file_list.rs", "details"),         // sizes_and_dates
    ("ui/file_list.rs", "go"),              // show_file
    ("ui/file_list.rs", "made"),            // thumbnail_of
    ("ui/file_list.rs", "place"),           // position_text
    ("ui/file_list.rs", "scrolls"),         // scrolls_to_shown_image
    ("ui/file_list.rs", "slots"),           // loaded_images
    ("ui/info_panel.rs", "Access"),         // AltText
    ("ui/info_panel.rs", "Info"),           // InfoPanel
    ("ui/info_panel.rs", "Meta"),           // KeywordsAndComment
    ("ui/info_panel.rs", "MetaEdit"),       // MetadataEdit
    ("ui/info_panel.rs", "access"),         // alt_text
    ("ui/info_panel.rs", "caught"),         // catch_panic
    ("ui/info_panel.rs", "doing"),          // activity
    ("ui/info_panel.rs", "go"),             // show_file
    ("ui/info_panel.rs", "settle"),         // repair_cut_short, run_background_until
    ("ui/info_panel.rs", "slots"),          // loaded_images
    ("ui/info_panel.rs", "stopped"),        // is_stopped, tell_background_stopped
    ("ui/menus.rs", "Deleted"),             // OperationReport
    ("ui/menus.rs", "act"),                 // chosen
    ("ui/menus.rs", "hold"),                // hold_back_while_writing
    ("ui/menus.rs", "launch"),              // open_shown_in
    ("ui/menus.rs", "refill"),              // refill_preload
    ("ui/menus.rs", "takes"),               // handles_name
    ("ui/preferences.rs", "capturing"),     // key_being_chosen_for
    ("ui/preferences.rs", "clean"),         // remove_orphaned_thumbnails
    ("ui/preferences.rs", "unsaved"),       // has_unsaved
    ("ui/theme.rs", "Desktop"),             // DesktopLook
    ("ui/theme.rs", "FromDesktop"),         // DesktopSettings
    ("ui/theme.rs", "built_in"),            // is_built_in
    ("ui/theme.rs", "desktop"),             // desktop_settings, read_desktop_look
    ("ui/theme.rs", "limited"),             // short_output_of
    ("ui/window.rs", "closing"),            // close_requests
    ("ui/window.rs", "orient"),             // turn
    ("ui/window.rs", "pos"),                // position
    ("ui/window.rs", "settle"),             // repair_cut_short, run_background_until
    ("ui/workers.rs", "ThumbView"),         // OnScreenFiles
    ("ui/workers.rs", "desktop"),           // desktop_settings, read_desktop_look
    ("ui/workers.rs", "slots"),             // loaded_images
    ("ui/workers.rs", "stopped"),           // is_stopped, tell_background_stopped
    ("viewer/crop.rs", "Deleted"),          // OperationReport
    ("viewer/crop.rs", "settle"),           // repair_cut_short, run_background_until
    ("viewer/crop.rs", "slots"),            // loaded_images
    ("viewer/crop.rs", "survive"),          // catch_panic_as_error
    ("viewer/pan.rs", "Pan"),               // PanView
    ("viewer/pan.rs", "calendar"),          // shows_calendar
    ("viewer/pan.rs", "caught"),            // catch_panic
    ("viewer/pan.rs", "each"),              // map_files_in_parallel
    ("viewer/pan.rs", "go"),                // show_file
    ("viewer/pan.rs", "jump"),              // scroll_to_day
    ("viewer/pan.rs", "stopped"),           // is_stopped, tell_background_stopped
    ("viewer/pan.rs", "without"),           // without_thumbnails, without_property
    ("viewer/save_as.rs", "Choice"),        // SaveAsChoices
    ("viewer/save_as.rs", "Deleted"),       // OperationReport
    ("viewer/save_as.rs", "orient"),        // turn
    ("viewer/save_as.rs", "slots"),         // loaded_images
    ("viewer/save_as.rs", "survive"),       // catch_panic_as_error
    ("viewer/slideshow.rs", "Hold"),        // SlideStep::Wait, HeldBackFiles
    ("viewer/slideshow.rs", "Place"),       // SlideshowPosition, Section
    ("viewer/slideshow.rs", "Slide"),       // SlideStep
    ("viewer/slideshow.rs", "go"),          // show_file
    ("viewer/slideshow.rs", "refill"),      // refill_preload
    ("viewer/slideshow.rs", "settle"),      // repair_cut_short, run_background_until
    ("viewer/view.rs", "Slot"),             // LoadedImage
    ("viewer/view.rs", "View"),             // ImageArea
    ("viewer/view.rs", "act"),              // chosen
    ("viewer/view.rs", "go"),               // show_file
    ("viewer/view.rs", "launch"),           // open_shown_in
    ("viewer/view.rs", "made"),             // thumbnail_of
    ("viewer/view.rs", "orient"),           // turn
    ("viewer/view.rs", "overlay"),          // paint_full_screen_info
    ("viewer/view.rs", "place"),            // position_text
    ("viewer/view.rs", "refill"),           // refill_preload
    ("viewer/view.rs", "rotation"),         // auto_rotate
    ("viewer/view.rs", "sent"),             // last_request_number
    ("viewer/view.rs", "slots"),            // loaded_images
    ("viewer/view.rs", "survive"),          // catch_panic_as_error
    ("viewer/view.rs", "transparent"),      // has_transparency
    ("viewer/view.rs", "wheel"),            // wheel_notches
];

/// The raw changes on the disk and image encodes that `dropped_writes_in` finds dropped.
/// `create(` is any create, by its path or its receiver: `File::create`, and `DirBuilder`'s,
/// which makes a folder as `create_dir_all` does.
const RAW_WRITES: [&str; 13] = [
    "create(",
    "create_buffered(",
    "remove_file(",
    "remove_dir(",
    "remove_dir_all(",
    "create_dir(",
    "create_dir_all(",
    "set_permissions(",
    "hard_link(",
    "fs::symlink(",
    "encode_image(",
    "write_image(",
    "write_to(",
];
/// The writers of file_io and the crate whose results `dropped_writes_in` finds dropped,
/// besides the crate's functions that pass one of these on (`writers_through_wrappers`).
const FILE_IO_WRITERS: [&str; 18] = [
    // collections::edit and edit_open_collection, which write through replace_name.
    "edit(",
    "edit_open_collection(",
    "sync_folder_of(",
    "sync_folder(",
    "write_beside_without_folder_sync(",
    "write_beside_without_sync(",
    "sync_file_system_of(",
    "rename_never_over(",
    "put_file(",
    "edit_shared(",
    "replace_file(",
    "replace_existing(",
    "replace_name(",
    "replace_name_with(",
    "replace_what_was_read(",
    "write_beside(",
    "create_file(",
    // A removal of Glimt's own plan, log or state file, which the next start would act on
    // again if it stayed.
    "remove_own(",
];

/// The calls that clippy.toml refuses (`disallowed-methods`), each kept there: the rules of
/// AGENTS.md on touching the disk, starting programs, decoding, locks, drawing a button and
/// the text that egui shows rest on them, so a line taken out of clippy.toml fails
/// `the_lints_stay_on`.
const REFUSED_CALLS: &[&str] = &[
    "std::fs::read",
    "std::fs::read_to_string",
    "std::io::read_to_string",
    "std::io::Read::read_to_end",
    "std::io::BufRead::read_line",
    "std::io::BufRead::read_until",
    "std::io::BufRead::lines",
    "std::io::BufRead::split",
    "std::io::Read::bytes",
    "std::io::copy",
    "std::fs::write",
    "std::fs::File::create",
    "std::fs::File::create_new",
    "std::fs::File::create_buffered",
    "std::fs::File::open_buffered",
    "std::fs::exists",
    "std::fs::metadata",
    "std::fs::symlink_metadata",
    "std::path::Path::metadata",
    "std::path::Path::symlink_metadata",
    "std::path::Path::exists",
    "std::path::Path::try_exists",
    "std::path::Path::is_file",
    "std::path::Path::is_dir",
    "std::path::Path::is_symlink",
    "std::fs::OpenOptions::open",
    "std::fs::rename",
    "std::fs::copy",
    "std::fs::remove_file",
    "std::fs::remove_dir",
    "std::fs::remove_dir_all",
    "std::fs::hard_link",
    "std::os::unix::fs::symlink",
    "std::fs::soft_link",
    "std::fs::set_permissions",
    "std::fs::File::set_modified",
    "std::fs::File::set_times",
    "image::DynamicImage::save",
    "image::DynamicImage::save_with_format",
    "image::ImageBuffer::save",
    "image::ImageBuffer::save_with_format",
    "image::save_buffer",
    "image::save_buffer_with_format",
    "std::process::Command::new",
    "std::process::Command::output",
    "std::process::Command::status",
    "std::fs::File::open",
    "image::ImageReader::open",
    "image::image_dimensions",
    "image::DynamicImage::from_decoder",
    "image::load_from_memory",
    "image::load_from_memory_with_format",
    "jpeg_decoder::Decoder::decode",
    "image::open",
    "image::load",
    "image::ImageReader::decode",
    "image::ImageReader::no_limits",
    "image::Limits::no_limits",
    "image::ImageDecoder::read_image",
    "image::ImageDecoder::read_image_boxed",
    "image::AnimationDecoder::into_frames",
    "tiff::decoder::Decoder::read_image",
    "std::process::Child::wait",
    "std::process::Child::wait_with_output",
    "egui::Ui::button",
    "egui::Ui::small_button",
    "egui::Ui::selectable_label",
    "egui::Ui::selectable_value",
    "egui::Ui::radio",
    "egui::Ui::radio_value",
    "egui::Button::selectable",
    "egui::Button::new",
    "egui::Ui::checkbox",
    "egui::Checkbox::new",
    "egui::RadioButton::new",
    "egui::Ui::toggle_value",
    "egui::Button::image_and_text",
    "egui::Button::opt_image_and_text",
    "egui::Ui::link",
    "egui::Ui::hyperlink",
    "egui::Ui::hyperlink_to",
    "egui::Ui::menu_button",
    "egui::Ui::menu_image_button",
    "egui::Ui::menu_image_text_button",
    "egui::containers::menu::MenuButton::new",
    "egui::Link::new",
    "egui::Hyperlink::new",
    "egui::Hyperlink::from_label_and_url",
    "egui::Ui::label",
    "egui::Ui::weak",
    "egui::Ui::heading",
    "egui::Response::on_hover_text",
    "egui::Response::on_disabled_hover_text",
    "egui::ComboBox::selected_text",
    "egui::RichText::new",
    "egui::Painter::text",
    "egui::WidgetInfo::labeled",
    "egui::Window::new",
    "egui::CollapsingHeader::new",
    "egui::Ui::strong",
    "egui::TextEdit::hint_text",
    "egui::Slider::text",
    "egui::text::LayoutJob::append",
    "egui::Response::on_hover_text_at_pointer",
    "egui::ViewportCommand::Title",
    "egui::Ui::colored_label",
    "egui::Ui::small",
    "egui::Ui::monospace",
    "egui::Ui::code",
    "egui::Label::new",
    "egui::Ui::collapsing",
    "egui::ComboBox::from_label",
    "egui::ProgressBar::text",
    "egui::Slider::suffix",
    "egui::Slider::prefix",
    "egui::DragValue::suffix",
    "egui::DragValue::prefix",
    "egui::Painter::layout",
    "egui::Painter::layout_no_wrap",
    "egui::text::LayoutJob::simple",
    "egui::text::LayoutJob::simple_singleline",
    "egui::text::LayoutJob::single_section",
    "egui::ViewportBuilder::with_title",
    "egui::WidgetInfo::selected",
    "egui::Button::shortcut_text",
    "egui::Response::show_tooltip_text",
    "egui::Response::accessible_name",
    "egui::Ui::name_inputs",
    "egui::UiBuilder::accessibility_label",
    "egui::Area::accessible_name",
    "egui::Popup::accessible_name",
    "egui::Tooltip::accessible_name",
    "egui::WidgetInfo::slider",
    "egui::WidgetInfo::text_edit",
    "egui::WidgetInfo::text_selection_changed",
    "egui::Image::alt_text",
    "egui::Painter::debug_rect",
    "egui::Painter::debug_text",
    "egui::Painter::error",
    "egui::Context::debug_text",
    "egui::Context::check_for_id_clash",
    "egui::debug_text::print",
    "egui::Shape::text",
    "egui::epaint::text::FontsView::layout",
    "egui::epaint::text::FontsView::layout_no_wrap",
    "egui::epaint::text::FontsView::layout_delayed_color",
    "egui::text::LayoutJob::simple_format",
    "egui::WidgetText::concat",
    "egui::WidgetText::concat_with_valign",
    "egui::WidgetText::into_layout_job",
    "egui::WidgetText::into_galley",
    "egui::RichText::append_to",
    "egui::AtomKind::text",
    "egui::Atoms::new",
    "egui::Atoms::push_left",
    "egui::Atoms::push_right",
    "egui::Atoms::map_atoms",
    "egui::Atoms::map_kind",
    "egui::Atoms::map_texts",
    "egui::WidgetAtom::new",
    "egui::ContainerAtom::new",
    "egui::ComboBox::new",
    "egui::ComboBox::show_index",
    "egui::containers::menu::SubMenuButton::new",
    "egui::Button::left_text",
    "egui::Button::right_text",
    "egui::Slider::custom_formatter",
    "egui::DragValue::custom_formatter",
    "egui::RangeSlider::text",
    "egui::RangeSlider::prefix",
    "egui::RangeSlider::suffix",
    "egui::RangeSlider::custom_formatter",
    "egui::ValueFormat::prefix",
    "egui::ValueFormat::suffix",
    "egui::ValueFormat::custom_formatter",
    "egui::style::NumberFormatter::new",
    "egui::TextEdit::prefix",
    "egui::TextEdit::suffix",
    "egui::Suggestion::new",
    "egui::Suggestion::content",
    "egui::Suggestion::description",
    "egui::widgets::reset_button",
    "egui::widgets::reset_button_with",
    "std::io::Read::read_to_string",
    "png::Reader::next_frame",
    "std::os::unix::fs::MetadataExt::ino",
    "std::os::linux::fs::MetadataExt::st_ino",
    "std::os::unix::fs::DirEntryExt::ino",
    "glimt::files::file_io::file_lock",
    "std::sync::Mutex::lock",
    "std::sync::RwLock::read",
    "std::sync::RwLock::write",
    "std::sync::Mutex::try_lock",
    "std::sync::RwLock::try_read",
    "std::fs::File::lock",
    "std::fs::File::try_lock",
    "std::fs::File::lock_shared",
    "std::fs::File::try_lock_shared",
    "libc::flock",
    "libc::lockf",
    "libc::fcntl",
    "std::sync::RwLock::try_write",
    "std::thread::spawn",
    "std::thread::Builder::spawn",
    "std::string::String::leak",
];

/// The standard library's calls that look at or change the disk, and the system's that Glimt
/// makes through libc. Each is found anywhere in a line, also as a method (`path.read_dir()`).
/// Glimt's own functions that make one of them, such as `read_limited` or the writers of
/// file_io, are not listed: `the_window_thread_never_waits_for_the_disk` follows every call to
/// the functions it reaches. Listed too are the other waits the window must not make: for a
/// program (`run_limited`, `output_of`, `short_output_of`), for a decode (the three ways into
/// one, `from_decoder`, `scaled` and `from_memory`), which take as long without the disk, and
/// for another thread with no time limit, which may itself be waiting for the disk. The join of
/// a scope's thread is no such wait, because the scope's work is checked as the caller's own.
const DISK_CALLS: &[&str] = &[
    "run_limited(",
    "output_of(",
    "short_output_of(",
    // A program waited for under a `Watchdog`, which may take minutes (`lp`, `gio mount`).
    "wait_with_output(",
    ".wait()",
    // Another thread's end, its message, or what it signals.
    ".join()",
    "JoinHandle::join(",
    ".recv()",
    "Receiver::recv(",
    "wait_while(",
    "from_decoder(",
    "scaled(",
    "from_memory(",
    "fs::metadata(",
    ".metadata()",
    "symlink_metadata(",
    "canonicalize(",
    "read_dir(",
    "read_to_string(",
    "fs::read(",
    "File::open(",
    "File::create(",
    "OpenOptions",
    "DirBuilder",
    ".exists()",
    "try_exists(",
    ".is_file()",
    ".is_dir()",
    ".is_symlink()",
    "read_link(",
    "fs::write(",
    "fs::rename(",
    "fs::copy(",
    "remove_file(",
    "remove_dir",
    "create_dir",
    "set_permissions(",
    "hard_link(",
    "symlink(",
    "soft_link(",
    "xattr(",
    "libc::access(",
    "UnixListener::bind(",
    "UnixStream::connect(",
];

/// The calls that read text from outside Glimt's code: a file read whole, a program's output,
/// and a line from the socket. `outside_text_is_read_by_parsers_fed_broken_input` holds each
/// file that makes one to a `survives_broken_*` test of its parser.
const OUTSIDE_TEXT_READS: &[&str] = &[
    "read_text(",
    "read_limited(",
    "read_unlinked(",
    "output_of(",
    "short_output_of(",
    "read_until(",
    "read_line(",
    "read_line_limited(",
];

/// The calls that hand work to another thread, whose text `DISK_CALLS` are not looked for in.
const HANDED_TO_A_THREAD: &[&str] = &[
    "spawn(",
    "apps_for_type(",
    "write_later(",
    "write_later_in_user_folders(",
    "run_in_background(",
    "write_sidecars(",
    "write_in_sidecar_thread(",
    "spawn_worker_pool(",
];

/// The calls that look at or read the user's files, which a thread in the background makes on a
/// share only through the gate (`background_reads_on_a_share_go_through_the_gate`): a look at a
/// file or folder, a folder read, a file opened, and a decode. Glimt's own functions that make
/// one, such as `list_folder` or `read_limited`, are found through the functions they reach.
const BACKGROUND_READS: &[&str] = &[
    "fs::metadata(",
    ".metadata()",
    "symlink_metadata(",
    "canonicalize(",
    "read_dir(",
    "read_to_string(",
    "fs::read(",
    "File::open(",
    "OpenOptions",
    "from_decoder(",
    "scaled(",
    "from_memory(",
];

/// What passes a thread's looks and reads on a share through the gate (`listing::ReadsFirst`):
/// its waits for the images that the window waits for. Making a `ReadsFirst`, or taking one as
/// a parameter, waits for nothing, so the name of the type does not count. Before, it did, and a
/// read after the gate was made but before its first wait passed (#294).
const THE_GATE: &[&str] = &[
    "before_a_look(",
    "before_work_nobody_waits_for(",
    "wait_for_reads_that_go_first(",
];

/// The calls by which a text reaches the user, as they are written, that the crate's own code
/// does not show, by where the text reaches the user. `texts_for_the_user` adds to these every
/// function of the crate that tells the user what it is given, so every check that asks whether
/// a text reaches the user reads that one list (`names_given_to_the_user_raw`,
/// `every_text_shown_is_translated`). A call that starts with `.` is a method of any value, and
/// another call is matched where no longer name ends with it. Before, each check had a list of
/// its own, and the names check saw none of the ways a file job or a thread tells a failure
/// (audit 0.99.0).
const TEXT_FOR_THE_USER: &[(Reaches, &[&str])] = &[
    (
        Reaches::Terminal,
        &["println!(", "eprintln!(", "print!(", "eprint!("],
    ),
    (
        Reaches::Caller,
        &[
            "Err(",
            ".map_err(",
            ".ok_or(",
            ".ok_or_else(",
            "errors.push(",
            "failures.push(",
            "problems.push(",
            "refused.push(",
            "warnings.push(",
        ],
    ),
    (
        Reaches::Window,
        &[
            // A text translated for the user.
            "tr(",
            "tf!(",
            // A widget and its texts, also the ones Glimt draws its widgets with (menus.rs).
            ".label(",
            ".button(",
            ".small_button(",
            ".checkbox(",
            ".radio(",
            ".radio_value(",
            ".selectable_label(",
            ".selectable_value(",
            ".menu_button(",
            ".heading(",
            ".weak(",
            ".strong(",
            ".small(",
            ".hint_text(",
            ".selected_text(",
            ".text(",
            "link(",
            "submenu(",
            "button(",
            "selectable(",
            "choice(",
            "checkbox(",
            "radio(",
            "radio_choice(",
            "Window::new(",
            "Button::new(",
            "RichText::new(",
            "ProgressBar::new(",
            // The helpers of menus.rs that the window's texts are drawn with now, as
            // `clippy.toml` refuses egui's own calls above. `given_whole_to` finds them too, as
            // each gives its text whole to egui's call; they are named here so that the check
            // does not rest on that.
            "icon_button(",
            "button_enabled(",
            "small_button(",
            "caret(",
            ".show_label(",
            ".show_weak(",
            ".show_heading(",
            ".show_strong(",
            ".tip(",
            ".tip_at_pointer(",
            ".hint(",
            ".selected(",
            ".shown_text(",
            ".append_shown(",
            ".show_text(",
            "window(",
            "collapsing(",
            "rich(",
            "spoken(",
            ".show_styled(",
            ".layout_shown(",
            ".layout_shown_wrapped(",
            "single_line(",
            ".progress_text(",
            ".unit(",
            "titled(",
            // A notice and a failure, which `texts_for_the_user` finds in the code too.
            ".give(",
            ".give_error(",
            "Failure::from(",
            "Failure::because(",
            // A hover text.
            ".on_hover_text(",
            ".on_hover_text_at_pointer(",
            ".on_disabled_hover_text(",
            // What a screen reader says.
            "WidgetInfo::labeled(",
            "WidgetInfo::selected(",
            // A window's title, which the taskbar, the window list and a screen reader show,
            // when the window is made and when it is changed.
            ".with_title(",
            "ViewportCommand::Title(",
        ],
    ),
    (
        Reaches::InWindowText,
        &[
            // The ways a text read from a file or written by a program becomes a shown text, as
            // it is and untranslated. They take any `&str`, which no type can tell from a
            // name's lossy text, as each reader of a file or a program gives a `String` (audit
            // 0.102.0 r1, A-2).
            "ShownText::from_file_text(",
            "ShownText::from_file_text_on_one_line(",
            "ShownText::of_message(",
            "fill_template(",
        ],
    ),
];

/// The types that hold a text told to the user: a failure, what a thread tells the window, a
/// message of a notice and the notice itself. A function that takes one, or one of these
/// types' own that takes anything, tells the user what it is given (`texts_for_the_user`).
const TOLD_TYPES: [&str; 4] = ["Failure", "Told", "NoticeMessage", "Notice"];

/// The threads in the background that read without the gate
/// (`background_reads_on_a_share_go_through_the_gate`), as (file, function), each with the
/// reason it needs none: it reads Glimt's own files or the system's, not the user's on a share;
/// or someone waits for its answer, as for work with a busy pointer (a dialog the user opened, a
/// question, a --remote client, an operation); or it starts a program, which
/// `listing::program_started` lets go first; or it looks at no file on a share.
const NEEDS_NO_GATE: &[(&str, &str, &str)] = &[
    (
        "features/remote.rs",
        "remote_info",
        "--remote info, whose client waits for it",
    ),
    (
        "features/tools.rs",
        "new",
        "the tools' desktop files, Glimt's own",
    ),
    (
        "files/file_io.rs",
        "taken_in_background",
        "the fingerprints that a question's act waits for",
    ),
    (
        "files/file_ops.rs",
        "with_real_folder",
        "the look-up that an operation waits for",
    ),
    (
        "files/file_ops.rs",
        "rename_files_of",
        "the look-up that a rename waits for",
    ),
    (
        "images/colour.rs",
        "read_desktop_screen",
        "the screen's profile, the system's",
    ),
    (
        "main.rs",
        "on_exit",
        "the socket removed at the close, Glimt's own",
    ),
    (
        "metadata/lightroom.rs",
        "look_at_typed_folders",
        "the Lightroom dialog's look-ups",
    ),
    (
        "model/collections.rs",
        "listed",
        "the collections' folder, Glimt's own",
    ),
    (
        "ui/dialogs.rs",
        "ask_rename_many",
        "Rename Many's preview, which its dialog waits for",
    ),
    ("ui/help.rs", "logo", "the logo, Glimt's own"),
    (
        "ui/menus.rs",
        "open_with_menu",
        "it opens the files in the application that the user chose and waits to see",
    ),
    (
        "ui/theme.rs",
        "read_theme_files_again",
        "the theme files, Glimt's own",
    ),
];

/// What starts work that writes, which closing waits for: a job, work in the background, a
/// sidecar write of the user's keywords, alt text and stars, an operation that will leave an
/// Undo, or the count of writing itself.
const WRITING_WORK: &[&str] = &[
    "start_job(",
    "start_job_of(",
    "run_in_background(",
    "write_sidecars(",
    "undo_on_the_way(",
    "WRITING",
];

/// What a thread does not do while it holds a lock (AGENTS.md, "Background work"): catch a
/// panic, send a message, or wait for another thread or a program. Every other thread that
/// takes the lock, the window's too, would wait as long. `locks_held_across_waits` finds them.
const NOT_WHILE_LOCKED: &[&str] = &[
    "catch_panic(",
    ".send(",
    ".send_error(",
    ".join()",
    "JoinHandle::join(",
    ".recv()",
    "Receiver::recv(",
    "recv_timeout(",
    ".wait(",
    "wait_timeout(",
    "wait_while(",
    "wait_with_output(",
    "run_limited(",
    "output_of(",
    "short_output_of(",
    "sleep(",
];

/// The ways a text is searched for another in Rust, each as the call written and which of its
/// arguments, counted from 0, is the text searched for: every method of `str` and of slices
/// that looks for a pattern (also `split`, `starts_with`, `strip_prefix`, `replace`, `matches`
/// and their kin), `memchr::memmem`, the crate's own `ForwardSearch`, and a regular expression
/// made from a pattern (`Regex::new`). A window compared
/// (`windows(n).position(|w| w == name)`) is read apart, in `window_needles`, and a function of
/// the crate that passes its own parameter on to one of these is added to them
/// (`searches_for_xmp_properties`).
const TEXT_SEARCHES: [(&str, usize); 34] = [
    (".contains(", 0),
    (".find(", 0),
    (".rfind(", 0),
    (".match_indices(", 0),
    (".rmatch_indices(", 0),
    (".matches(", 0),
    (".rmatches(", 0),
    (".split_once(", 0),
    (".rsplit_once(", 0),
    (".split(", 0),
    (".rsplit(", 0),
    (".splitn(", 1),
    (".rsplitn(", 1),
    (".split_terminator(", 0),
    (".rsplit_terminator(", 0),
    (".split_inclusive(", 0),
    (".starts_with(", 0),
    (".ends_with(", 0),
    (".strip_prefix(", 0),
    (".strip_suffix(", 0),
    (".trim_start_matches(", 0),
    (".trim_end_matches(", 0),
    (".trim_matches(", 0),
    (".replace(", 0),
    (".replacen(", 0),
    ("memmem::find(", 1),
    ("memmem::rfind(", 1),
    ("memmem::find_iter(", 1),
    ("memmem::rfind_iter(", 1),
    ("Finder::new(", 0),
    ("FinderRev::new(", 0),
    ("ForwardSearch::new(", 1),
    ("Regex::new(", 0),
    ("RegexBuilder::new(", 0),
];

/// The calls that look at a name, as `drops_the_error_of_a_look` and `kept_looks_that_guess`
/// read them: `file_io::look_at` and `look_through` (whose `Look` holds the rule in its type,
/// but a `_ =>` arm or a `let Look::There(…) else` still folds a failed look into an answer),
/// and the raw looks, which clippy.toml refuses outside `file_io::look`.
const LOOKS_AT_A_NAME: [&str; 5] = [
    "look_at(",
    "look_through(",
    "metadata(",
    "try_exists(",
    "exists(",
];

/// The helpers that look at a name for another reason than to judge where a failed step left a
/// file (`steps_judged_by_looks`), each as its file and name, with that reason. Approved by the
/// maintainer (#308), who approved `trash::is_taken_in` too, which the rule does not find, as it
/// looks before the move. An entry excuses only the function of its file, so that another
/// function of the same name elsewhere is checked.
const LOOK_ON_ITS_OWN: [(&str, &str, &str); 3] = [
    (
        "files/trash.rs",
        "is_out_already",
        "a file an earlier Undo took out without an answer, looked at before any step of this one",
    ),
    (
        "files/file_ops.rs",
        "is_deleted",
        "a photo whose delete answered done or was judged done after all, looked at after that",
    ),
    (
        "images/save.rs",
        "log_set_aside",
        "a sidecar that Save As would set aside, looked at before any step, to log it or not",
    ),
];

/// The methods of the standard library's types that change their value (`&mut self`), by which
/// a guard finds a value changed through a method: a setting (`config_writes`) or a shared
/// static through its lock (`static_written`).
const CHANGING_METHODS: &[&str] = &[
    "append",
    "as_mut",
    "clear",
    "clone_from",
    "dedup",
    "drain",
    "entry",
    "extend",
    "extend_from_slice",
    "fill",
    "get_mut",
    "get_or_insert",
    "get_or_insert_with",
    "first_mut",
    "insert",
    "insert_str",
    "iter_mut",
    "last_mut",
    "pop",
    "pop_back",
    "pop_front",
    "push",
    "push_back",
    "push_front",
    "push_str",
    "remove",
    "replace",
    "replace_range",
    "resize",
    "retain",
    "retain_mut",
    "reverse",
    "rotate_left",
    "rotate_right",
    "sort",
    "sort_by",
    "sort_by_key",
    "sort_unstable",
    "sort_unstable_by",
    "sort_unstable_by_key",
    "split_off",
    "swap",
    "swap_remove",
    "take",
    "truncate",
];

/// The functions of the crate that may make one of the raw calls clippy.toml refuses, each as
/// (file, function, why it must make the raw call), with one row for each
/// `#[allow(clippy::disallowed_methods)]` in it outside the tests. The reason is the comment on
/// that allow. Each allow stands on the one statement, or arm of a `match`, that makes the raw
/// call, never on the whole function, so a raw call added beside it needs an allow of its own.
/// `raw_calls_are_allowed_only_where_listed` fails on an allow that no row stands for, also in
/// a function listed here, and on one that stands on a whole function. So a new raw call needs
/// a new row, and a new row is an exception that the maintainer approves (AGENTS.md *What an
/// agent decides, and what it asks*).
const ALLOWED_RAW_CALLS: &[(&str, &str, &str)] = &[
    ("features/print.rs", "send", "under the Watchdog above"),
    (
        "features/remote.rs",
        "bind_socket",
        "Glimt's own: a socket left by a Glimt gone",
    ),
    (
        "features/remote.rs",
        "move_socket",
        "Glimt's own: its socket, linked anew",
    ),
    (
        "features/remote.rs",
        "link_socket",
        "a link to Glimt's own socket, never over a file",
    ),
    (
        "features/remote.rs",
        "link_socket",
        "Glimt's own: a socket left by a Glimt gone",
    ),
    (
        "features/remote.rs",
        "link_socket",
        "a link to Glimt's own socket, never over a file",
    ),
    ("features/remote.rs", "close", "Glimt's own: its socket"),
    (
        "features/tools.rs",
        "run",
        "the user's own program, which may take long",
    ),
    (
        "files/external.rs",
        "counted_output_of",
        "under the Watchdog above",
    ),
    (
        "files/external.rs",
        "gio_mount",
        "gio killed just now, reaped here",
    ),
    (
        "files/external.rs",
        "gio_mount",
        "gio killed just now, reaped here",
    ),
    ("files/external.rs", "gio_mount", "under the Watchdog above"),
    (
        "files/external.rs",
        "wait_telling",
        "the user's own program, which may take long",
    ),
    (
        "files/external.rs",
        "open_url",
        "The browser may stay open, so it is waited for in its own thread.",
    ),
    (
        "files/external.rs",
        "command",
        "one of the two places a program is named to run",
    ),
    (
        "files/file_io.rs",
        "look",
        "the one raw look, which look_at and look_through wrap",
    ),
    (
        "files/file_io.rs",
        "look_at_entry",
        "the one look at a folder's entry, which answers a Look",
    ),
    (
        "files/file_io.rs",
        "entry_kind",
        "the one kind of a folder's entry, which answers a Look",
    ),
    (
        "files/file_io.rs",
        "look_at_open",
        "the one look at an open file, which answers a Look",
    ),
    (
        "files/file_io.rs",
        "rename_never_over",
        "a link, which never replaces a file",
    ),
    (
        "files/file_io.rs",
        "rename_never_over",
        "its last fallback, a rename after looking",
    ),
    (
        "files/file_io.rs",
        "unlink_linked",
        "the new name, taken back",
    ),
    (
        "files/file_io.rs",
        "unlink",
        "the old name, linked or copied at its new one",
    ),
    (
        "files/file_io.rs",
        "sync_folder_or_its_file_system",
        "a folder, opened only to sync it",
    ),
    (
        "files/file_io.rs",
        "remove_checked",
        "the one delete of a user's file, looked at right before",
    ),
    (
        "files/file_io.rs",
        "put_file_until_stopped",
        "a copy's hidden part, made new",
    ),
    (
        "files/file_io.rs",
        "put_file_until_stopped",
        "the copy's time, as mv keeps it",
    ),
    (
        "files/file_io.rs",
        "put_file_until_stopped",
        "the copy's hidden part",
    ),
    (
        "files/file_io.rs",
        "edit_shared",
        "the one place, with collections::edit and rename",
    ),
    ("files/file_io.rs", "remove_shared", "as edit_shared"),
    (
        "files/file_io.rs",
        "remove_own",
        "the one way Glimt's own files are removed",
    ),
    (
        "files/file_io.rs",
        "open_and_lock",
        "the one wait for a file's lock",
    ),
    (
        "files/file_io.rs",
        "open_if_unlocked",
        "the one try of a file's lock, without a wait",
    ),
    (
        "files/file_io.rs",
        "open_to_lock",
        "a file to lock, never truncated and never a link",
    ),
    (
        "files/file_io.rs",
        "open_folder_not_through_link",
        "a folder, never through a link",
    ),
    (
        "files/file_io.rs",
        "replace_name_with",
        "replaces on purpose, the name and never a link's target",
    ),
    (
        "files/file_io.rs",
        "replace",
        "replaces on purpose: the one writer of a file again",
    ),
    (
        "files/file_io.rs",
        "write_beside_without_sync_for",
        "Glimt's own: the temporary file, not finished",
    ),
    (
        "files/file_io.rs",
        "create_temp_beside",
        "Glimt's own: the temporary name, made new",
    ),
    (
        "files/file_io.rs",
        "create_temp_beside",
        "the one way a new file is made, under its temporary name",
    ),
    (
        "files/job_log.rs",
        "start",
        "Glimt's own: a new log to a name no file has",
    ),
    (
        "files/journal.rs",
        "keep_time",
        "a delete log's own file, which keeps its delete's time",
    ),
    (
        "files/journal.rs",
        "sidecars_back_from_hiding",
        "Glimt's own: put aside, of a photo deleted",
    ),
    (
        "files/portal.rs",
        "create_unnamed",
        "a file of no name, which only the portal reads",
    ),
    (
        "files/portal.rs",
        "create_unnamed",
        "Glimt's own: the PDF's name, made just now",
    ),
    (
        "files/trash.rs",
        "put_back",
        "the .trashinfo of a file put back",
    ),
    (
        "files/trash.rs",
        "trash_by_hand",
        "a .trashinfo made just now, of a file not moved",
    ),
    ("images/decode.rs", "read_head", "bounded by take"),
    ("images/decode.rs", "ico_size", "bounded by take"),
    (
        "images/decode.rs",
        "tiff_page",
        "the one place, after `fits_decode_limit`",
    ),
    (
        "images/decode.rs",
        "animated_frames",
        "the one place for into_frames, after too_large_animation",
    ),
    (
        "images/decode.rs",
        "animated_frames",
        "the one place for into_frames, after too_large_animation",
    ),
    (
        "images/decode.rs",
        "animated_frames",
        "the one place for into_frames, after too_large_animation",
    ),
    ("images/decode.rs", "read_head", "bounded by take"),
    (
        "images/decode.rs",
        "scaled",
        "the one place, after `fits_decode_limit`",
    ),
    (
        "images/decode.rs",
        "decode_within_limits",
        "the one place, after `fits_decode_limit`",
    ),
    (
        "images/decode.rs",
        "decode_glimts_own_image",
        "Glimt's own image, whose size is known",
    ),
    ("images/decode.rs", "read_open_file", "bounded by take"),
    ("images/decode.rs", "read_until_limited", "bounded by take"),
    ("images/decode.rs", "copy_limited", "bounded by take"),
    (
        "images/decode.rs",
        "open_regular_with_flags",
        "the one opening of a file to read it whole",
    ),
    (
        "images/save.rs",
        "remove_second_name",
        "a second name of the same file, opened as one",
    ),
    (
        "images/save.rs",
        "save_copy_with_sidecar",
        "the replaced file's sidecar, set aside",
    ),
    (
        "images/save.rs",
        "file_id_from_metadata",
        "the one place an inode tells files apart",
    ),
    (
        "images/save.rs",
        "identity_of_entry",
        "a folder entry's inode, which costs no look at the file",
    ),
    (
        "images/shared_copy.rs",
        "jpeg_without_scans",
        "bounded by take",
    ),
    ("images/svg.rs", "gunzip", "bounded by take"),
    ("images/svg.rs", "draw_for_parent", "bounded by take"),
    (
        "images/thumbs.rs",
        "write_thumbnail",
        "Glimt's own: the cache's file, replaced on purpose",
    ),
    (
        "images/thumbs.rs",
        "remove_orphaned_thumbnails_in",
        "Glimt's own: an old Glimt's folder in the cache",
    ),
    (
        "images/thumbs.rs",
        "remove_orphaned_thumbnails_in",
        "Glimt's own: a thumbnail whose image is gone",
    ),
    (
        "metadata/marks.rs",
        "file_stamp",
        "never tells two files apart, which is save::file_id's",
    ),
    (
        "metadata/marks.rs",
        "link_old_name",
        "Glimt's own: the marks file's old name, under its lock",
    ),
    (
        "model/collections.rs",
        "rename",
        "a collection's own lock, as edit",
    ),
    (
        "model/collections.rs",
        "edit",
        "edit_shared cannot refuse to make one that went",
    ),
    (
        "support/threads.rs",
        "spawn",
        "the one place that starts a thread, given its Busy",
    ),
    (
        "support/threads.rs",
        "lock_even_if_poisoned",
        "the one place that locks, recovering a poisoned lock",
    ),
    (
        "support/threads.rs",
        "read_even_if_poisoned",
        "the one place that reads, recovering a poisoned lock",
    ),
    (
        "support/threads.rs",
        "write_even_if_poisoned",
        "the one place that writes, recovering a poisoned lock",
    ),
    (
        "ui/actions.rs",
        "new_window",
        "Glimt itself, in the sandbox where it runs, not on the host",
    ),
    (
        "ui/actions.rs",
        "new_window",
        "the new window, reaped in a thread of its own",
    ),
    (
        "ui/dialogs.rs",
        "run_chooser",
        "waits for the user, in the chooser's own thread",
    ),
    (
        "ui/dialogs.rs",
        "run_chooser",
        "waits for the user, in the chooser's own thread",
    ),
    (
        "ui/menus.rs",
        "show_label",
        "The one place a label of text is drawn.",
    ),
    (
        "ui/menus.rs",
        "show_weak",
        "The one place a label of text is drawn.",
    ),
    (
        "ui/menus.rs",
        "show_heading",
        "The one place a label of text is drawn.",
    ),
    (
        "ui/menus.rs",
        "show_strong",
        "The one place a label of text is drawn.",
    ),
    (
        "ui/menus.rs",
        "show_styled",
        "The one place a label of a styled text is drawn.",
    ),
    (
        "ui/menus.rs",
        "tip",
        "The one place a tooltip of text is drawn.",
    ),
    (
        "ui/menus.rs",
        "tip_at_pointer",
        "The one place a tooltip at the pointer is drawn.",
    ),
    (
        "ui/menus.rs",
        "hint",
        "The one place a field's hint is set.",
    ),
    (
        "ui/menus.rs",
        "shown_text",
        "The one place a slider's text is set.",
    ),
    (
        "ui/menus.rs",
        "unit",
        "The one place a slider's unit is set.",
    ),
    (
        "ui/menus.rs",
        "unit",
        "The one place a dragged number's unit is set.",
    ),
    (
        "ui/menus.rs",
        "progress_text",
        "The one place a progress bar's text is set.",
    ),
    (
        "ui/menus.rs",
        "append_shown",
        "The one place a part of a laid out text is added.",
    ),
    (
        "ui/menus.rs",
        "selected",
        "The one place a combo box's text is set.",
    ),
    (
        "ui/menus.rs",
        "show_text",
        "The one place a text is painted by hand.",
    ),
    (
        "ui/menus.rs",
        "layout_shown",
        "The one place a text is laid out on one line.",
    ),
    (
        "ui/menus.rs",
        "layout_shown_wrapped",
        "The one place a text is laid out in lines.",
    ),
    (
        "ui/menus.rs",
        "theme_menu",
        "It has an icon before the text, noted below.",
    ),
    (
        "ui/menus.rs",
        "menu_view",
        "It has an icon before the text, noted below.",
    ),
    (
        "ui/menus.rs",
        "menu_view",
        "menu_button notes it by the action's label.",
    ),
    (
        "ui/menus.rs",
        "scroll_menu",
        "The one place a menu of the bar is drawn, noted below.",
    ),
    ("ui/menus.rs", "window", "The one place a window is made."),
    (
        "ui/menus.rs",
        "collapsing",
        "The one place a collapsing header is made.",
    ),
    ("ui/menus.rs", "rich", "The one place a rich text is made."),
    (
        "ui/menus.rs",
        "spoken",
        "The one place a widget's spoken text is made.",
    ),
    (
        "ui/menus.rs",
        "single_line",
        "The one place a text is made a layout of one line.",
    ),
    (
        "ui/menus.rs",
        "titled",
        "The one place a new window's title is set.",
    ),
    (
        "ui/menus.rs",
        "button",
        "The one place a plain button is drawn.",
    ),
    (
        "ui/menus.rs",
        "icon_button",
        "The one place a button with an icon is drawn.",
    ),
    (
        "ui/menus.rs",
        "button_enabled",
        "The one place a button that may be off is drawn.",
    ),
    (
        "ui/menus.rs",
        "small_button",
        "The one place a small button is drawn.",
    ),
    (
        "ui/menus.rs",
        "caret",
        "The one place a caret is drawn; it has no text to note.",
    ),
    (
        "ui/menus.rs",
        "caret",
        "The one place a caret's name and state are spoken.",
    ),
    (
        "ui/menus.rs",
        "selectable",
        "The one place a selectable row is drawn.",
    ),
    (
        "ui/menus.rs",
        "choice",
        "The one place a row tied to a value is drawn.",
    ),
    (
        "ui/menus.rs",
        "radio",
        "The one place a radio button is drawn by its text.",
    ),
    (
        "ui/menus.rs",
        "checkbox",
        "The one place that draws egui's own checkbox.",
    ),
    ("ui/menus.rs", "link", "The one place a link is drawn."),
    (
        "ui/menus.rs",
        "submenu",
        "The one place egui's own menu button is drawn.",
    ),
    (
        "ui/menus.rs",
        "menu_item",
        "menu_button notes it by the action's label.",
    ),
    (
        "ui/menus.rs",
        "menu_toggle",
        "menu_button notes it by the action's label.",
    ),
    (
        "ui/menus.rs",
        "menu_button",
        "The one place a shortcut's keys are drawn.",
    ),
    (
        "ui/menus.rs",
        "tool_button",
        "An icon alone, noted below by the action's label.",
    ),
    ("ui/window.rs", "inhibit", "killed just now, reaped here"),
    (
        "ui/window.rs",
        "update_window_title",
        "The one place the title is set, from a ShownText.",
    ),
    (
        "viewer/view.rs",
        "layout_menu",
        "It has an icon before the text, noted below.",
    ),
    (
        "viewer/view.rs",
        "layout_menu",
        "It has an icon before the text, noted here.",
    ),
];

/// Where a text given to a call of `TEXT_FOR_THE_USER` reaches the user, from the least shown
/// to the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reaches {
    /// It becomes an error, returned or kept with others, which a caller tells in the window or
    /// on the terminal. A function that puts what it is given into its error does not tell it
    /// itself, so it is no call of the list.
    Caller,
    /// It is printed on the terminal, which stays English.
    Terminal,
    /// The window shows it inside another text, such as a name in a `tf!` or a `format!`, so
    /// it is shown as it is, not translated.
    InWindowText,
    /// The window shows it as its own text, or a screen reader says it, so it is translated.
    Window,
}

/// A function of the crate as `texts_for_the_user` judges whether it tells the user what it is
/// given.
struct Teller {
    /// The calls it may be called by (`ways_called`).
    calls: Vec<String>,
    /// The names of its parameters that may hold a text.
    names: Vec<String>,
    /// Its code.
    body: String,
    /// What its types alone say about what it tells.
    told_by_types: ToldByTypes,
}

/// What the types of a function say about what it tells the user (`Teller`).
#[derive(Clone, Copy, PartialEq)]
enum ToldByTypes {
    /// Nothing: only what it passes its parameters on to says.
    Nothing,
    /// It is one of `TOLD_TYPES`' own and takes something, which it tells, as `Notice::give`.
    AllItTakes,
    /// It takes a value of `TOLD_TYPES`, which it tells. A text given whole to it is no text it
    /// shows, such as the folder that `LocksTold::tell` keeps a failure by.
    ToldValuesOnly,
}

/// Where a top-level item stands in a file's order, as AGENTS.md gives it under "Within a
/// file"; the variants are in that order.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Section {
    Imports,
    Constants,
    Types,
    AppBlock,
    Functions,
    Tests,
}

impl Section {
    fn name(self) -> &'static str {
        match self {
            Section::Imports => "use and mod",
            Section::Constants => "const and static",
            Section::Types => "types and their impls",
            Section::AppBlock => "the impl crate::App block",
            Section::Functions => "functions",
            Section::Tests => "the tests",
        }
    }
}

/// What a search looks for, as `searched_for` reads it.
#[derive(Clone, Copy, PartialEq)]
enum Searched {
    /// The name of an XMP property, such as "dc:subject" or "<xmp:Rating".
    Property,
    /// The parameter of its function at this place, counted without `self`.
    Parameter(usize),
    /// Anything else, or what the check cannot tell.
    Other,
}

/// What an allow of a raw call in a function turns the lint off for, as `raw_call_allows_in`
/// reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AllowCovers {
    /// One statement, or one arm of a `match`, and whatever block that statement holds.
    Statement,
    /// The whole function: an outer allow on the `fn`, or an inner `#![allow]` in its body.
    WholeFunction,
}

/// A function of the crate outside the tests, as `CallGraph` follows it.
struct Function {
    file: String,
    /// The type of the `impl` or `trait` block it is in, or `None` for a free function.
    owner: Option<String>,
    name: String,
    /// The lines of its file's `code_lines` that it spans, from its `fn` line to its last.
    lines: std::ops::RangeInclusive<usize>,
}

/// A call that a function makes in its own thread, as `CallGraph::calls_of` finds it.
struct Call {
    /// The function of the crate called, or `None` for a call of `DISK_CALLS`.
    callee: Option<usize>,
    /// The call as it is written: `name(`, or `name` for a function given as a value.
    text: String,
    /// Its line in the file, counted from 1.
    line: usize,
}

/// The crate's functions, and how a call in one of them names another. A call is followed by
/// what it says: `self.name(` and `self.field.name(` to the method of that type, `Type::name(`
/// and `module::name(` to that function, `name(` to the free function of that name, and
/// `value.name(` to the method of that name of the type written for `value`, or to every method
/// of that name when no type is written for it (`method_callees`). A name that the function
/// binds itself (a `let`, a parameter, a closure's argument) is its own.
struct CallGraph {
    functions: Vec<Function>,
    /// Each file's `code_lines`.
    lines: std::collections::HashMap<String, Vec<String>>,
    /// The type of each field of the crate's structs, by (struct, field).
    fields: std::collections::HashMap<(String, String), String>,
    /// The free functions by their names.
    free: std::collections::HashMap<String, Vec<usize>>,
    /// The methods and associated functions by their names.
    methods: std::collections::HashMap<String, Vec<usize>>,
}

impl CallGraph {
    fn new(sources: &[(String, String)]) -> Self {
        let mut graph = CallGraph {
            functions: Vec::new(),
            lines: Default::default(),
            fields: field_types(sources),
            free: Default::default(),
            methods: Default::default(),
        };
        for (file, text) in sources {
            let lines = code_lines(text);
            graph.functions.extend(functions_in(file, &lines));
            graph.lines.insert(file.clone(), lines);
        }
        for (i, f) in graph.functions.iter().enumerate() {
            let by_name = match f.owner {
                Some(_) => &mut graph.methods,
                None => &mut graph.free,
            };
            by_name.entry(f.name.clone()).or_default().push(i);
        }
        graph
    }

    /// Returns the calls that function `f` makes in its own thread, line by line, outside the
    /// work it hands to another thread.
    fn calls_of(&self, f: &Function) -> Vec<Call> {
        let lines = &self.lines[&f.file];
        let text = lines[f.lines.clone()].join("\n");
        // Its parameters are in the lines up to the one that opens its body.
        let opens = (f.lines.clone()).find(|&i| lines[i].ends_with('{'));
        let signature = lines[*f.lines.start()..=opens.unwrap_or(*f.lines.start())].join(" ");
        let mut calls = Vec::new();
        let mut handed_over = 0usize;
        // A scope's threads are joined at its end, and their work is checked as this
        // function's own, so a join inside the scope is no wait for another thread.
        let mut scopes = Vec::new();
        let mut in_a_scope = std::collections::HashSet::new();
        for i in f.lines.clone() {
            scopes.extend(scope_names(&lines[i]));
            for (at, _) in lines[i].match_indices("thread::scope(") {
                in_a_scope.extend(i..=call_text(lines, i, at).1);
            }
        }
        for i in f.lines.clone() {
            let code = code_of_this_thread(&lines[i], &mut handed_over, &scopes);
            let is_wait_in_scope = |c: &str| in_a_scope.contains(&i) && c.contains("join(");
            let disk = (DISK_CALLS.iter()).find(|c| code.contains(**c) && !is_wait_in_scope(c));
            calls.extend(disk.map(|c| Call {
                callee: None,
                text: (*c).to_owned(),
                line: i + 1,
            }));
            // A line that goes on with a method (`.collection()`) gets its receiver from the
            // lines before it (`self` and `.folder`), so that its type can be found.
            let code = match code.trim_start().starts_with('.') {
                true => format!("{}{}", receiver_before(lines, i), code.trim_start()),
                false => code.to_owned(),
            };
            for (callee, text) in self.callees(f, &text, &signature, &code) {
                let line = i + 1;
                let callee = Some(callee);
                calls.push(Call { callee, text, line });
            }
        }
        calls
    }

    /// Returns the functions of the crate that `code`, a part of a line of `f`, calls or gives
    /// as a value, each with the call as it is written. `text` is all of `f`, and `signature`
    /// its lines up to its body.
    fn callees(
        &self,
        f: &Function,
        text: &str,
        signature: &str,
        code: &str,
    ) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        for (at, path) in paths_in(code) {
            let (before, after) = (&code[..at], &code[at + path.len()..]);
            let name = path.rsplit("::").next().unwrap_or(&path);
            let is_call = after.starts_with('(');
            // A function given as a value is told from a local by a name of more than one word
            // or a path, because a local of one word is often named as a function is. It counts
            // wherever it stands (`let write = replace_file;`, `if a { f } else { g }`), but not
            // as a field (`x.name`, `name: value`), a macro or the name a `let` binds. Before, it
            // counted only between `(` or `,` and `)` or `,`.
            let is_field = before.ends_with('.')
                || (after.starts_with(':') && !after.starts_with("::"))
                || after.starts_with('!');
            let binds = before.ends_with("let ") || before.ends_with("let mut ");
            let is_value = !(is_call || is_field || binds || code.trim_start().starts_with("use "))
                && (name.contains('_') || path.contains("::"));
            let is_type = name.starts_with(char::is_uppercase);
            if !(is_call || is_value) || before.ends_with("fn ") || is_type {
                continue;
            }
            let callees = match path.rsplit_once("::") {
                _ if before.ends_with('.') && is_call => {
                    self.method_callees(f, text, signature, before, name)
                }
                _ if before.ends_with('.') => Vec::new(),
                Some((qualifier, _)) => self.qualified_callees(f, qualifier, name),
                None if binds_locally(text, signature, name) => Vec::new(),
                None => self.free_callees(f, name),
            };
            let written = if is_call {
                format!("{name}(")
            } else {
                name.to_owned()
            };
            found.extend(callees.into_iter().map(|c| (c, written.clone())));
        }
        found
    }

    /// Returns the methods `name` that `before` followed by `name(` calls in `f`, whose code is
    /// `text` and whose lines up to its body are `signature`. The receiver's type is found from
    /// `self`, or from the type that `f` writes for a parameter or a `let`, and then through the
    /// types of the fields (`self.a.b`, `other.a`). When it cannot be found, as for a loop's
    /// variable, a closure's argument or what a call returns, every method of that name is
    /// followed, because a rule that guesses must find too much rather than too little.
    fn method_callees(
        &self,
        f: &Function,
        text: &str,
        signature: &str,
        before: &str,
        name: &str,
    ) -> Vec<usize> {
        let receiver = &before[..before.len() - 1];
        // What a function of the crate gives back as `impl Trait` (an iterator) has no method of
        // the crate, so `self.x.places().next()` calls none.
        if self.gives_an_opaque_type(receiver) {
            return Vec::new();
        }
        // A receiver that ends in a call or an index (`self.folder.current().x(`) starts after
        // it here, so its first word is empty and its type is not found.
        let receiver_start =
            (receiver.rfind(|c: char| !(is_word_char(c) || c == '.'))).map_or(0, |at| at + 1);
        let methods = self.methods.get(name).map_or(&[][..], Vec::as_slice);
        let mut words = receiver[receiver_start..].split('.');
        let mut owner = match words.next() {
            Some("self") => f.owner.clone(),
            Some(word) => match written_type(text, signature, word) {
                Some(written) if written == "Self" => f.owner.clone(),
                written => written,
            },
            None => None,
        };
        for field in words {
            owner = owner.and_then(|o| self.fields.get(&(o, field.to_owned())).cloned());
        }
        // Only a function that takes `self` can be called on a value (`Config::parse(text)` is
        // not what `text.parse()` calls).
        let methods = (methods.iter().copied()).filter(|&m| self.takes_self(m));
        match owner {
            Some(owner) => methods
                .filter(|&m| self.functions[m].owner.as_deref() == Some(owner.as_str()))
                .collect(),
            None => methods.collect(),
        }
    }

    /// Returns whether `receiver` ends in a call of a function of the crate that gives back an
    /// `impl Trait`, for every function of the crate of that name. Returns false when the call
    /// is of no function of the crate, or one of them gives back another type.
    fn gives_an_opaque_type(&self, receiver: &str) -> bool {
        let Some(inside) = receiver.strip_suffix(')') else {
            return false;
        };
        let mut depth = 1;
        let open = inside.char_indices().rev().find(|&(_, c)| {
            depth += match c {
                ')' => 1,
                '(' => -1,
                _ => 0,
            };
            depth == 0
        });
        let called = &inside[..open.map_or(0, |(at, _)| at)];
        let name = &called[called.trim_end_matches(is_word_char).len()..];
        let all = (self.methods.get(name).into_iter().flatten())
            .chain(self.free.get(name).into_iter().flatten());
        let returns: Vec<String> = all
            .map(|&g| {
                let g = &self.functions[g];
                let lines = &self.lines[&g.file][g.lines.clone()];
                let opens = lines.iter().position(|l| l.ends_with('{')).unwrap_or(0);
                let signature = lines[..=opens].join(" ");
                let returned = signature.rsplit_once("->").map_or("", |(_, r)| r);
                returned.trim_start().to_owned()
            })
            .collect();
        !returns.is_empty() && returns.iter().all(|r| r.starts_with("impl "))
    }

    /// Returns whether function `g` takes `self` (`self`, `&self`, `&mut self`, `mut self`).
    fn takes_self(&self, g: usize) -> bool {
        let g = &self.functions[g];
        let lines = &self.lines[&g.file][g.lines.clone()];
        let opens = lines.iter().position(|l| l.ends_with('{')).unwrap_or(0);
        let signature = lines[..=opens].join(" ");
        // The parameters start after `fn name` and its generics, not at the first `(`, which
        // may be the one of `pub(crate)` or of a generic's `Fn(&Path)`.
        let after_name = (signature.match_indices(&format!("fn {}", g.name)))
            .map(|(at, found)| &signature[at + found.len()..])
            .find(|rest| rest.starts_with(['<', '(']))
            .unwrap_or("");
        let mut depth = 0usize;
        let mut previous = ' ';
        let open = after_name.char_indices().find(|&(_, c)| {
            match c {
                '<' => depth += 1,
                '>' if previous != '-' => depth = depth.saturating_sub(1),
                _ => {}
            }
            previous = c;
            c == '(' && depth == 0
        });
        let parameters = open.map_or("", |(at, _)| after_name[at + 1..].trim_start());
        let parameters = parameters.trim_start_matches('&');
        let parameters = parameters.strip_prefix("mut ").unwrap_or(parameters);
        parameters.starts_with("self") && !parameters[4..].starts_with(is_word_char)
    }

    /// Returns the functions that `qualifier::name` names in `f`: a method or associated
    /// function of a type (`Self`, `Folder`), or a free function of a module (`xmp`).
    fn qualified_callees(&self, f: &Function, qualifier: &str, name: &str) -> Vec<usize> {
        let qualifier = qualifier.rsplit("::").next().unwrap_or(qualifier);
        if qualifier.starts_with(char::is_uppercase) {
            let owner = match qualifier {
                "Self" => f.owner.as_deref(),
                _ => Some(qualifier),
            };
            let methods = self.methods.get(name).map_or(&[][..], Vec::as_slice);
            return (methods.iter().copied())
                .filter(|&m| self.functions[m].owner.as_deref() == owner)
                .collect();
        }
        let free = self.free.get(name).map_or(&[][..], Vec::as_slice);
        let module_of = |file: &str| {
            let stem = file.rsplit('/').next().unwrap_or(file);
            stem.trim_end_matches(".rs").to_owned()
        };
        (free.iter().copied())
            .filter(|&g| {
                ["super", "self", "crate"].contains(&qualifier)
                    || module_of(&self.functions[g].file) == qualifier
            })
            .collect()
    }

    /// Returns the free functions `name` that `name(` calls in `f`: the one in `f`'s file when
    /// there is one, as it hides one imported, and else those of every file.
    fn free_callees(&self, f: &Function, name: &str) -> Vec<usize> {
        let free = self.free.get(name).map_or(&[][..], Vec::as_slice);
        let in_file: Vec<usize> = (free.iter().copied())
            .filter(|&g| self.functions[g].file == f.file)
            .collect();
        match in_file.is_empty() {
            true => free.to_vec(),
            false => in_file,
        }
    }
}

/// Every source file and its text: the Rust files by their path below `src/`, also those in
/// folders (`files/config.rs`), and the translations in `po/` as `po/da.po`. A file added is
/// checked without being listed anywhere.
pub(crate) fn sources() -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut folders = vec![src.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path
                .strip_prefix(&src)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            if name.ends_with(".rs") {
                files.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let po = Path::new(env!("CARGO_MANIFEST_DIR")).join("po");
    for entry in std::fs::read_dir(po).unwrap() {
        let path = entry.unwrap().path();
        let name = format!("po/{}", path.file_name().unwrap().to_str().unwrap());
        if name.ends_with(".po") {
            files.push((name, std::fs::read_to_string(&path).unwrap()));
        }
    }
    files.sort();
    files
}

/// Returns the parts of `App`, each as (file, struct): every struct of the crate that one of
/// `App`'s fields holds, also inside an `Option`. They are read from `struct App`, so a new part
/// is checked without being listed. Their fields stay private (`parts_keep_their_fields`), and
/// their methods run in the window's thread as App's own do
/// (`the_window_thread_never_waits_for_the_disk`).
fn app_parts() -> Vec<(String, String)> {
    parts_of_app(&source("main.rs"), &rust_sources())
}

/// Returns the parts of the `App` in `main`, each as (file, struct), found in `sources`.
fn parts_of_app(main: &str, sources: &[(String, String)]) -> Vec<(String, String)> {
    let main = code_lines(main);
    let start = main.iter().position(|l| l == "struct App {").unwrap();
    let end = block_end(&main, start).unwrap();
    let held: Vec<(Option<String>, &str)> = (main[start + 1..end].iter())
        .filter(|l| indent(l) == 4)
        .filter_map(|l| Some(part_held_by(l.split_once(": ")?.1)))
        .collect();
    let mut parts = Vec::new();
    for (file, text) in sources {
        for line in code_lines(text) {
            let Some(name) = struct_name(&line) else {
                continue;
            };
            let is_held = |(in_file, part): &(Option<String>, &str)| {
                *part == name && in_file.as_ref().is_none_or(|in_file| in_file == file)
            };
            if held.iter().any(is_held) {
                parts.push((file.clone(), name.to_owned()));
            }
        }
    }
    parts
}

/// Returns the type that a field of type `field_type` holds, without the `Option`s around it
/// and without its generic arguments, as (its file when a `crate::` path names it, its name).
fn part_held_by(field_type: &str) -> (Option<String>, &str) {
    let mut held = field_type.trim_end_matches(',');
    while let Some(inner) = (held.strip_prefix("Option<")).and_then(|t| t.strip_suffix('>')) {
        held = inner;
    }
    let without_arguments = held.split('<').next().unwrap_or(held);
    let (module, name) = (without_arguments.rsplit_once("::")).unwrap_or(("", without_arguments));
    let file =
        (module.strip_prefix("crate::")).map(|path| format!("{}.rs", path.replace("::", "/")));
    (file, name)
}

/// Returns the name of the struct with named fields that the top-level `line` starts.
fn struct_name(line: &str) -> Option<&str> {
    let rest = (line.strip_prefix("pub(crate) struct "))
        .or_else(|| line.strip_prefix("pub struct "))
        .or_else(|| line.strip_prefix("struct "))?;
    let name = rest.split(['<', ' ']).next()?;
    rest.ends_with('{').then_some(name)
}

/// The names a `crate::` path can start with: every module, which is a file's name without its
/// folder and `.rs`, and every folder of modules.
fn module_names() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (path, _) in rust_sources() {
        let mut parts: Vec<&str> = path.trim_end_matches(".rs").split('/').collect();
        names.push(parts.pop().unwrap().to_owned());
        names.extend(parts.into_iter().map(str::to_owned));
    }
    names.sort();
    names.dedup();
    names
}

/// The names a `crate::` path can start with: main.rs's own modules, a file directly in `src/`
/// or a folder of modules. A module inside a folder is not one, as `crate::config` reaches it
/// only through an import in main.rs.
fn root_names() -> Vec<String> {
    let mut names: Vec<String> = (rust_sources().into_iter())
        .map(|(path, _)| {
            path.trim_end_matches(".rs")
                .split('/')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    names.dedup();
    names
}

/// The Rust files of `sources`.
pub(crate) fn rust_sources() -> Vec<(String, String)> {
    (sources().into_iter())
        .filter(|(name, _)| name.ends_with(".rs"))
        .collect()
}

/// The text of the source file `name`.
fn source(name: &str) -> String {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    std::fs::read_to_string(src.join(name)).unwrap()
}

/// `text`'s lines as code only: comments and the insides of string and char literals blanked,
/// and the blanks at the end of each line gone, so a line closing a block with a comment after
/// it is just `}`. Every code character keeps its line and column.
pub(crate) fn code_lines(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut code = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        match literal_end(&chars, i) {
            Some(end) => {
                let blank = |&c: &char| if c == '\n' { '\n' } else { ' ' };
                code.extend(chars[i..end].iter().map(blank));
                i = end;
            }
            None => {
                code.push(chars[i]);
                i += 1;
            }
        }
    }
    code.lines().map(|l| l.trim_end().to_owned()).collect()
}

/// `text`'s comments only, by line: the code and the literals blanked, so a word in a string is
/// never taken for one in a comment.
fn comment_lines(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut comments = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let end = literal_end(&chars, i).unwrap_or(i + 1);
        let is_comment = chars[i] == '/' && end > i + 1;
        let keep = |&c: &char| if is_comment || c == '\n' { c } else { ' ' };
        comments.extend(chars[i..end].iter().map(keep));
        i = end;
    }
    comments.lines().map(str::to_owned).collect()
}

/// `text`'s string and char literals only, by line: the code and the comments blanked, so a
/// '<' in a literal is told from one in a type or a comment.
fn literal_lines(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut literals = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let end = literal_end(&chars, i);
        let is_literal = end.is_some() && chars[i] != '/';
        let end = end.unwrap_or(i + 1);
        let keep = |&c: &char| if is_literal || c == '\n' { c } else { ' ' };
        literals.extend(chars[i..end].iter().map(keep));
        i = end;
    }
    literals.lines().map(str::to_owned).collect()
}

/// Where the comment or literal that starts at `i` ends (one past its last character); `None`
/// when code starts there.
fn literal_end(c: &[char], i: usize) -> Option<usize> {
    let at = |k: usize| c.get(k).copied();
    let word = |k: usize| at(k).is_some_and(|x| x == '_' || x.is_alphanumeric());
    // One past the first `end` from `from` on, or the end of the text.
    let past = |from: usize, end: &[char]| {
        (from..c.len())
            .find(|&k| c[k..].starts_with(end))
            .map_or(c.len(), |k| k + end.len())
    };
    // An r that starts a raw string (r"…", r#"…"#, br"…", cr"…") does not end a word. Before,
    // a C raw string was read as a plain one, and a quote inside it blanked the code after it.
    let before = i.wrapping_sub(1);
    let raw_r =
        !word(before) || (matches!(at(before), Some('b' | 'c')) && !word(i.wrapping_sub(2)));
    match (at(i)?, at(i + 1)) {
        ('/', Some('/')) => Some((i..c.len()).find(|&k| c[k] == '\n').unwrap_or(c.len())),
        ('/', Some('*')) => Some(past(i + 2, &['*', '/'])),
        ('"', _) => {
            let mut k = i + 1;
            while k < c.len() && c[k] != '"' {
                k += if c[k] == '\\' { 2 } else { 1 };
            }
            Some((k + 1).min(c.len()))
        }
        // A char literal ('x', '\n', '\'', '\u{…}'), not a lifetime ('a, 'static).
        ('\'', Some('\\')) => Some(past(i + 3, &['\''])),
        ('\'', _) if at(i + 2) == Some('\'') => Some(i + 3),
        ('r', _) if raw_r => {
            let hashes = c[i + 1..].iter().take_while(|&&h| h == '#').count();
            (at(i + 1 + hashes) == Some('"')).then(|| {
                let close: Vec<char> = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                past(i + 2 + hashes, &close)
            })
        }
        _ => None,
    }
}

/// The string literals of Rust `code` outside its comments: where each starts, and its text
/// with escapes and continued lines read. Byte strings and char literals are left out.
pub(crate) fn literals(code: &str) -> Vec<(usize, String)> {
    let b = code.as_bytes();
    let word = |i: usize| i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let rest = &code[i..];
        let raw_hashes = (b[i] == b'r')
            .then(|| rest[1..].find(|c| c != '#'))
            .flatten()
            .filter(|&n| rest[1 + n..].starts_with('"'));
        if rest.starts_with("//") {
            i += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            i += rest.find("*/").map_or(rest.len(), |n| n + 2);
        } else if b[i] == b'\'' {
            // A char literal ('"', '\''), or a lifetime ('a), which has no end.
            let end = match rest[1..].chars().next().unwrap_or(' ') {
                '\\' => rest.get(3..).and_then(|r| r.find('\'')).map(|n| n + 3),
                c => Some(1 + c.len_utf8()).filter(|&e| rest[e..].starts_with('\'')),
            };
            i += end.map_or(1, |e| e + 1);
        } else if let Some(hashes) = raw_hashes
            && (!word(i) || (b[i - 1] == b'b' && !word(i - 1)))
        {
            let close = format!("\"{}", "#".repeat(hashes));
            let body = 2 + hashes;
            let len = rest[body..].find(&close).unwrap_or(rest.len() - body);
            if !word(i) {
                out.push((i, rest[body..body + len].to_owned()));
            }
            i += body + len + close.len();
        } else if b[i] == b'"' {
            let (mut text, mut chars) = (String::new(), rest[1..].char_indices().peekable());
            let mut end = rest.len();
            while let Some((k, c)) = chars.next() {
                if c == '"' {
                    end = k + 2;
                    break;
                }
                if c != '\\' {
                    text.push(c);
                    continue;
                }
                match chars.next().map(|e| e.1) {
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some('\n') => while chars.next_if(|e| e.1.is_whitespace()).is_some() {},
                    Some('u') => {
                        let hex: String = (chars.by_ref().map(|e| e.1))
                            .take_while(|&c| c != '}')
                            .filter(char::is_ascii_hexdigit)
                            .collect();
                        text.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                    }
                    Some(c) => text.push(c),
                    None => {}
                }
            }
            if !(i > 0 && b[i - 1] == b'b' && !word(i - 1)) {
                out.push((i, text));
            }
            i += end;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// The literals read whole: escapes, continued lines, raw and byte strings, char literals
/// and lifetimes, comments.
#[test]
fn reads_literals() {
    let code = "tr(\"a \\\"b\\\" \\\n    c\\n\\u{e9}\"); // \"no\"\n/* \"no\" */ b\"no\" '\"' '\\'' \
                &'static str r#\"x \"y\" z\"# br\"no\" '\\u{feff}' \"\"";
    let texts: Vec<String> = literals(code).into_iter().map(|l| l.1).collect();
    assert_eq!(texts, ["a \"b\" c\né", "x \"y\" z", ""]);
}

/// A C raw string is blanked whole, so a quote inside it blanks no code after it.
/// Risk: a quote in a C raw string hides the code after it from every rule.
#[test]
fn reads_c_raw_strings() {
    let code = "let a = cr#\"a \" b\"#; f(x);\nlet b = c\"d\"; g(y);";
    assert_eq!(
        code_lines(code),
        [
            format!("let a = c{}; f(x);", " ".repeat(10)),
            format!("let b = c{}; g(y);", " ".repeat(3))
        ]
    );
}

/// The rules find a function at any indent, and a `Sense` that takes a click in every spelling.
#[test]
fn finds_functions_and_clicks() {
    assert_eq!(
        function_name("    pub(crate) fn turn<T>(x: T)"),
        Some("turn")
    );
    assert_eq!(function_name("        fn inner() {"), Some("inner"));
    assert_eq!(function_name("    let f = 1;"), None);
    for click in [
        "ui.interact(rect, id, egui::Sense::CLICK)",
        "ui.allocate_rect(r, Sense::click())",
        "ui.interact(r, id, egui::Sense::click_and_drag())",
        "ui.interact(r, id, egui::Sense::all())",
        "ui.interact(r, id, Sense::hover() | Sense::CLICK)",
    ] {
        assert!(takes_a_click(click), "{click}");
    }
    for none in [
        "ui.interact(r, id, egui::Sense::hover())",
        "Sense::DRAG",
        "let s: Sense = x;",
    ] {
        assert!(!takes_a_click(none), "{none}");
    }
}

/// `line` without what may stand before `fn`, `struct` and the like: a visibility, `unsafe`,
/// `async`, and `const` or `extern "C"` when a function follows (a const fn is a function, not
/// a constant).
fn without_qualifiers(line: &str) -> &str {
    let mut l = line;
    loop {
        let before = l;
        if let Some((_, rest)) = l.strip_prefix("pub(").and_then(|r| r.split_once(") ")) {
            l = rest;
        }
        for prefix in ["pub ", "unsafe ", "async "] {
            l = l.strip_prefix(prefix).unwrap_or(l);
        }
        for prefix in ["const ", "extern \"C\" "] {
            let function = |r: &&str| without_qualifiers(r).starts_with("fn ");
            if let Some(rest) = l.strip_prefix(prefix).filter(function) {
                l = rest;
            }
        }
        if l == before {
            return l;
        }
    }
}

/// Returns the name of the function that `line` starts, at any indent (a method, or a function
/// inside another), or `None` when it starts none. Every rule that asks which function a line
/// is in finds it here, so none of them misses an indented one.
fn function_name(line: &str) -> Option<&str> {
    let rest = without_qualifiers(line.trim_start()).strip_prefix("fn ")?;
    rest.split(['(', '<']).next()
}

/// The name of the constant or static that starts on `line` at the top level, such as
/// `SHORTCUTS`; `None` for any other line.
fn constant_name(line: &str) -> Option<&str> {
    let l = without_qualifiers(line);
    let rest = (l
        .strip_prefix("const ")
        .or_else(|| l.strip_prefix("static ")))?;
    (!line.starts_with(' ')).then(|| rest.split([':', ' ']).next())?
}

/// Whether `line` names Enter or Esc other than as the key of an `answers(…, Key)` call, or
/// renames `Key` or imports its variants so that a key could be named without it.
fn names_enter_or_esc(line: &str) -> bool {
    // A key renamed by a `use` or a type alias, or named by its text, hides `Key::Escape`.
    let trimmed = without_qualifiers(line.trim_start());
    let is_alias = trimmed.starts_with("type ") && line.ends_with("Key;");
    if ["Key as ", "Key::*", "Key::{", "Key::from_name(\""]
        .iter()
        .any(|t| line.contains(t))
        || is_alias
    {
        return true;
    }
    ["Key::Enter", "Key::Escape"].iter().any(|key| {
        line.match_indices(key).any(|(at, _)| {
            let before = &line[..at];
            let before = before.strip_suffix("egui::").unwrap_or(before);
            // The key is the second and last argument of the nearest `answers(` before it.
            let argument = before
                .rfind("answers(")
                .map(|a| &before[a + "answers(".len()..]);
            let answer = argument
                .is_some_and(|a| a.ends_with(", ") && a.matches(", ").count() == 1)
                && line[at + key.len()..].starts_with(')');
            !answer
        })
    })
}

/// Whether `line` names a `Sense` that takes a click, in any of egui's spellings
/// (`Sense::click()`, `Sense::CLICK`, `Sense::click_and_drag()`, `Sense::all()`, a union). Every
/// spelling counts except the few that take no click, so a new one is caught, not missed.
fn takes_a_click(line: &str) -> bool {
    const NO_CLICK: &[&str] = &[
        "hover",
        "HOVER",
        "drag",
        "DRAG",
        "focusable_noninteractive",
        "FOCUSABLE",
        "empty",
    ];
    line.match_indices("Sense::").any(|(at, sense)| {
        let rest = &line[at + sense.len()..];
        let name = rest
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .next();
        !NO_CLICK.contains(&name.unwrap_or(""))
    })
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The line of the `}` that closes the block whose first line is `i`: the next line at the same
/// indent that starts with `}`.
fn block_end(lines: &[String], i: usize) -> Option<usize> {
    let closes = |j: &usize| indent(&lines[*j]) == indent(&lines[i]);
    (i + 1..lines.len()).find(|j| closes(j) && lines[*j].trim_start().starts_with('}'))
}

/// The rules read all the code that is built. No `mod` takes its file from elsewhere with
/// `#[path = "…"]` and nothing is built from another file with `include!`, as the rules read only
/// the files below src/ by their own names (`sources`). Every `mod tests` is built only for the
/// tests (`#[cfg(test)]`), as the rules pass over it as tests (`tests_start`). Before, either
/// could hold code that no rule read.
/// Risk: code built from a file that the rules do not read passes every rule.
#[test]
fn the_rules_read_all_the_code_that_is_built() {
    let sources = rust_sources();
    let wrong: Vec<String> = (sources.iter())
        .flat_map(|(file, text)| {
            let lines = code_the_rules_miss(text).into_iter();
            lines.map(move |line| format!("{file}:{line}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "code the rules do not read (#[path], include!, or a mod tests without #[cfg(test)]):\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines of `text` that build code the rules do not read: a `#[path` attribute, an
/// `include!`, and a `mod tests {` whose attributes just above it lack `#[cfg(test)]`.
fn code_the_rules_miss(text: &str) -> Vec<usize> {
    let lines = code_lines(text);
    let is_built_for_tests = |i: usize| {
        let above = lines[..i].iter().rev().map(|l| l.trim());
        let mut attributes = above
            .filter(|l| !l.is_empty())
            .take_while(|l| l.starts_with("#["));
        attributes.any(|l| l == "#[cfg(test)]")
    };
    (0..lines.len())
        .filter(|&i| {
            let line = lines[i].trim();
            let is_tests = without_qualifiers(&lines[i]) == "mod tests {";
            line.starts_with("#[path")
                || line.contains("include!(")
                || (is_tests && !is_built_for_tests(i))
        })
        .map(|i| i + 1)
        .collect()
}

/// The check above finds a module from another path, an `include!`, and a `mod tests` that
/// is built always. It leaves `include_str!`, and a `mod tests` built for the tests, also with
/// another attribute between.
/// Risk: the check above misses a module from another path or a `mod tests` built always.
#[test]
fn finds_code_the_rules_miss() {
    let text = "#[path = \"x.rs\"]\nmod x;\ninclude!(\"y.rs\");\nconst A: &str = \
        include_str!(\"a\");\nmod tests {\n}\n#[cfg(test)]\n#[allow(dead_code)]\nmod tests {\n}\n";
    assert_eq!(code_the_rules_miss(text), [1, 3, 5]);
}

/// The line where the tests module starts in `lines`, or their end without one.
fn tests_start(lines: &[String]) -> usize {
    (lines.iter())
        .position(|l| without_qualifiers(l) == "mod tests {")
        .unwrap_or(lines.len())
}

/// The section of the top-level item that starts on `line` (a line of `code_lines`); `None` for a
/// line that starts none (an attribute, the rest of an item, a blank).
fn section_of(line: &str) -> Option<Section> {
    let l = without_qualifiers(line);
    let starts = |word: &str| {
        l.strip_prefix(word)
            .is_some_and(|rest| rest.starts_with([' ', '<', '!', '(', '"']))
    };
    let for_app = l.contains(" for App ") || l.contains(" for crate::App ");
    let types = ["struct", "enum", "type", "trait", "union", "impl"];
    let macro_call = l.split_once('!').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    });
    Some(if l == "mod tests {" {
        Section::Tests
    } else if starts("use") || starts("mod") || starts("macro_rules") || starts("extern crate") {
        Section::Imports
    } else if starts("const") || starts("static") {
        Section::Constants
    } else if l == "impl App {" || l == "impl crate::App {" || (starts("impl") && for_app) {
        Section::AppBlock
    } else if types.iter().any(|w| starts(w)) {
        Section::Types
    } else if starts("fn") || starts("extern") {
        Section::Functions
    } else if macro_call {
        // A macro that makes items, such as config!.
        Section::Types
    } else {
        return None;
    })
}

/// Each file's items in AGENTS.md's order: use and mod, const and static, types with their
/// impls, one `impl crate::App` block, functions, and the tests last.
#[test]
fn items_are_in_order() {
    let mut wrong = Vec::new();
    for (name, text) in rust_sources() {
        let lines = code_lines(&text);
        let (mut last, mut apps, mut i) = (Section::Imports, 0, 0);
        while i < lines.len() {
            let line = &lines[i];
            let Some(here) = section_of(line) else {
                i += 1;
                continue;
            };
            if line == "impl App {" || line == "impl crate::App {" {
                apps += 1;
                if apps == 2 {
                    wrong.push(format!("{name}:{}: a second impl crate::App block", i + 1));
                }
            }
            if here < last {
                let (what, after) = (here.name(), last.name());
                wrong.push(format!("{name}:{}: {what} after {after}", i + 1));
            }
            last = here;
            // Nothing inside the tests module is ranked; whatever comes after it is.
            i = match here {
                Section::Tests => block_end(&lines, i).unwrap_or(lines.len()) + 1,
                _ => i + 1,
            };
        }
    }
    assert!(wrong.is_empty(), "out of order:\n{}", wrong.join("\n"));
}

/// Every test's own folder or file in the temporary folder has a name no other test uses.
/// Tests run at once, and two that shared `glimt-test-esc-{pid}` removed each other's folder.
/// The names are compared with each `{…}` of a format as `{}`, so `glimt-test-link-{}` and
/// `glimt-test-link-{pid}` are one name. Those two were not, and a symbolic link of the trash's
/// test and a folder of `writes_through_links` were made at one path, so one of them failed
/// with EEXIST when they ran at once. Each name is read where the test code joins it to
/// `temp_dir()`, also through a variable, and through a helper whose parameter is part of the
/// name, where the word of each call is part of it too. Before, only the literals that started
/// with `glimt-test-` were read, and 68 names that started otherwise were not checked.
#[test]
fn tests_use_temporary_names_of_their_own() {
    let (names, mut wrong) = temporary_names(&rust_sources());
    let mut seen: std::collections::HashMap<&str, &str> = Default::default();
    for (name, location) in &names {
        if let Some(first) = seen.insert(name, location) {
            wrong.push(format!("{name}: {first} and {location}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "temporary names that are not a test's own (the same in two places, not Glimt's, or \
         not read from the code):\n{}",
        wrong.join("\n")
    );
}

/// The guard above reads a name in each spelling: a literal, a format, a variable and a
/// helper's parameter with the word of each call. It finds a name that is not Glimt's, a
/// temporary folder kept to be joined later, and a name that is made by other code.
#[test]
fn finds_every_temporary_name() {
    let read = |code: &str| {
        let text = format!("#[cfg(test)]\nmod tests {{\n{code}}}\n");
        temporary_names(&[("a.rs".into(), text)])
    };
    let (names, wrong) = read(
        "    fn one() {\n        let d = std::env::temp_dir().join(\"glimt-one\");\n    }\n\
         \x20   fn two() {\n        let name = format!(\"glimt-two-{}\", 1);\n\
         \x20       let d = std::env::temp_dir().join(name);\n    }\n\
         \x20   fn folder(word: &str) -> PathBuf {\n\
         \x20       std::env::temp_dir().join(format!(\"glimt-f-{word}-{}\", 1))\n    }\n\
         \x20   fn three() {\n        folder(\"x\");\n        folder(\"x\");\n    }\n",
    );
    let names: Vec<&str> = names.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "glimt-one",
            "glimt-two-{}",
            "glimt-f-{}-{}",
            "folder(x)",
            "folder(x)"
        ]
    );
    assert!(wrong.is_empty(), "{wrong:?}");
    let (_, wrong) = read(
        "    fn one() {\n        let d = std::env::temp_dir().join(\"b.jpg\");\n\
         \x20       let t = std::env::temp_dir();\n\
         \x20       let e = std::env::temp_dir().join(made());\n    }\n",
    );
    assert_eq!(wrong.len(), 3, "{wrong:?}");
    // What slipped past before (#303): a name in /dev/shm, a helper that joins its whole
    // parameter called with a name not Glimt's or with no literal, and the temporary folder
    // given to a function that joins a name to it.
    let (_, wrong) = read(
        "    fn one() {\n        let shm = std::path::Path::new(\"/dev/shm\");\n\
         \x20       let fine = dev(shm);\n        let d = shm.join(\"other\");\n    }\n\
         \x20   fn whole(name: &str) -> PathBuf {\n        std::env::temp_dir().join(name)\n    }\n\
         \x20   fn under(dir: &Path) -> PathBuf {\n        dir.join(\"x\")\n    }\n\
         \x20   fn two() {\n        whole(\"b.jpg\");\n        whole(made());\n        \
         whole(\"glimt-fine\");\n        under(&std::env::temp_dir());\n        \
         dev(&std::env::temp_dir());\n    }\n",
    );
    assert_eq!(wrong.len(), 4, "{wrong:?}");
}

/// Returns each name that the test code of `sources` makes in the temporary folder, with its
/// location as "file:line", and each location where such a name cannot be read or is not Glimt's.
/// The call of a helper whose parameter is part of a name gives the name "helper(word)", with
/// the first literal of the call as its word.
/// A helper that joins its whole parameter to the temporary folder gives the word of each call
/// as the name itself, which must then be Glimt's (`glimt-…`), and a call of it without a
/// literal is a name not read from the code (#303).
fn temporary_names(sources: &[(String, String)]) -> (Vec<(String, String)>, Vec<String>) {
    let (mut names, mut wrong, mut helpers) = (Vec::new(), Vec::new(), Vec::new());
    // The functions that join a name to one of their parameters.
    let mut joiners = Vec::new();
    for (_, text) in sources {
        let code = code_lines(text);
        for (i, name) in (0..code.len()).filter_map(|i| Some((i, function_name(&code[i])?))) {
            let last = block_end(&code, i).unwrap_or(i);
            let body = code[i..=last].join("\n");
            let signature = signature(&code, i);
            let inside = signature.split_once('(').map_or("", |(_, rest)| rest);
            let inside = inside.rsplit_once(')').map_or(inside, |(params, _)| params);
            let joins = (inside.split(',').filter_map(|p| p.split_once(':')))
                .map(|(p, _)| p.trim().trim_start_matches("mut ").trim())
                .any(|p| !p.is_empty() && body.contains(&format!("{p}.join(")));
            if joins {
                joiners.push(name.to_owned());
            }
        }
    }
    for (file, text) in sources {
        read_temporary_paths(file, text, &mut names, &mut wrong, &mut helpers, &joiners);
    }
    helpers.sort();
    helpers.dedup();
    for (file, text) in sources {
        let (lines, starts, literals) = (code_lines(text), line_starts(text), literals(text));
        for (i, line) in lines.iter().enumerate() {
            for (helper, whole) in &helpers {
                let call = format!("{helper}(");
                let is_call = |at: &usize| {
                    let before = &line[..*at];
                    !before.ends_with(is_word_char) && !before.ends_with("fn ")
                };
                for (at, _) in line.match_indices(&call).filter(|(at, _)| is_call(at)) {
                    let location = format!("{file}:{}", i + 1);
                    let inside = starts[i] + at + call.len();
                    let end = call_end(text, inside);
                    let word = (literals.iter()).find(|(p, _)| (inside..end).contains(p));
                    match word {
                        Some((_, word)) if *whole && !word.starts_with("glimt-") => {
                            wrong.push(format!("{location}: {word} is not a name of Glimt's own"))
                        }
                        Some((_, word)) => names.push((format!("{helper}({word})"), location)),
                        // The helper's own part of the name stays its own, unless the whole
                        // name is the parameter.
                        None if *whole && !line[..at].ends_with(['.', ':']) => {
                            wrong.push(format!("{location}: a name not read from the code"))
                        }
                        None => {}
                    }
                }
            }
        }
    }
    (names, wrong)
}

/// Adds the temporary names that the test code of `file`, whose source is `text`, joins to
/// `temp_dir()` to `names`, the places where a name cannot be read or is not Glimt's to
/// `wrong`, and the functions whose parameter is part of a name to `helpers`.
fn read_temporary_paths(
    file: &str,
    text: &str,
    names: &mut Vec<(String, String)>,
    wrong: &mut Vec<String>,
    helpers: &mut Vec<(String, bool)>,
    joiners: &[String],
) {
    let (lines, starts, literals) = (code_lines(text), line_starts(text), literals(text));
    let tests = tests_start(&lines);
    let whole_file = ["support/test_support.rs", "support/source_rules.rs"].contains(&file);
    let (mut function, mut item) = (0, 0);
    for (i, line) in lines.iter().enumerate() {
        if function_name(line).is_some() {
            function = i;
        }
        if line.starts_with(|c: char| c.is_alphabetic()) {
            item = i;
        }
        let is_test = whole_file
            || i >= tests
            || [function, item].iter().any(|&f| {
                let above = lines[..f].iter().rev();
                let attributes =
                    above.take_while(|l| l.trim().is_empty() || l.trim().starts_with("#["));
                attributes.into_iter().any(|l| l.trim() == "#[cfg(test)]")
            });
        let folders = match is_test {
            true => temporary_folders_on(&lines, text, function, i),
            false => Vec::new(),
        };
        for (at, root) in folders {
            let location = format!("{file}:{}", i + 1);
            let after = &line[at + root..];
            // Given to a function of the crate that joins a name to it, the name is made there,
            // where it is not read (#303). Given to anything else, it is only looked at.
            if after.starts_with([')', ',']) {
                let called = enclosing_call(&line[..at]);
                if joiners.contains(&called) {
                    wrong.push(format!(
                        "{location}: temp_dir() given to {called}, which joins to it"
                    ));
                }
                continue;
            }
            if !after.starts_with(".join(") {
                wrong.push(format!(
                    "{location}: temp_dir() kept, to be joined elsewhere"
                ));
                continue;
            }
            let from = starts[i] + at + root + ".join(".len();
            let argument = text[from..].trim_start();
            let word: String = argument.chars().take_while(|&c| is_word_char(c)).collect();
            let signature = signature(&lines, function);
            let name = match () {
                _ if argument.starts_with('"') || argument.starts_with("format!(") => (literals
                    .iter())
                .find(|(p, _)| *p >= from)
                .map(|(_, l)| l.clone()),
                _ if !argument[word.len()..].trim_start().starts_with(')') => None,
                _ if signature.contains(&format!("{word}:")) => Some(format!("glimt-{{{word}}}")),
                _ => bound_literal(&lines, &starts, &literals, function..i, &word),
            };
            let Some(name) = name else {
                wrong.push(format!("{location}: a name not read from the code"));
                continue;
            };
            if !name.starts_with("glimt-") {
                wrong.push(format!("{location}: {name} is not a name of Glimt's own"));
                continue;
            }
            let parameters = (name.split('{').skip(1))
                .filter_map(|rest| rest.split_once('}'))
                .filter(|(p, _)| !p.is_empty() && signature.contains(&format!("{p}:")));
            if parameters.count() > 0 {
                let helper = function_name(&lines[function]).unwrap_or_default();
                // The whole name is the parameter, as `glimt-` was put before it above.
                let whole = name == format!("glimt-{{{word}}}");
                helpers.push((helper.to_owned(), whole));
            }
            names.push((without_format_arguments(&name), location));
        }
    }
    names.retain(|(name, _)| name != "glimt-{}");
}

/// Returns the name of the call whose arguments `before` ends inside, the code before an
/// argument, or "" when it ends inside none.
fn enclosing_call(before: &str) -> String {
    let mut depth = 0i32;
    for (at, c) in before.char_indices().rev() {
        match c {
            ')' | ']' => depth += 1,
            '(' | '[' if depth > 0 => depth -= 1,
            '(' => {
                let called = &before[..at];
                let name = &called[called.trim_end_matches(is_word_char).len()..];
                return name.to_owned();
            }
            _ => {}
        }
    }
    String::new()
}

/// Returns where each temporary folder starts on line `i` of `lines`, a file's `code_lines`
/// whose raw text is `text`, each with its length: `temp_dir()`, and a name that the function
/// from line `function` bound to /dev/shm, which some tests use as another disk. A name
/// made in /dev/shm is read as one made in the temporary folder (#303).
fn temporary_folders_on(
    lines: &[String],
    text: &str,
    function: usize,
    i: usize,
) -> Vec<(usize, usize)> {
    let raw: Vec<&str> = text.lines().collect();
    let mut roots = vec!["temp_dir()".to_owned()];
    for (j, line) in lines.iter().enumerate().take(i).skip(function) {
        let binds_shm = raw.get(j).is_some_and(|l| l.contains("\"/dev/shm\""));
        if let Some(rest) = line.trim_start().strip_prefix("let ").filter(|_| binds_shm) {
            let name: String = rest.chars().take_while(|&c| is_word_char(c)).collect();
            roots.push(name);
        }
    }
    let line = &lines[i];
    let mut found = Vec::new();
    for root in roots.iter().filter(|r| !r.is_empty()) {
        for (at, _) in line.match_indices(root.as_str()) {
            let after = &line[at + root.len()..];
            let is_word = root.ends_with(is_word_char)
                && (line[..at].ends_with(is_word_char) || after.starts_with(is_word_char));
            // A name of /dev/shm counts where it is joined, not where it is only looked at.
            if !is_word && (root == "temp_dir()" || after.starts_with(".join(")) {
                found.push((at, root.len()));
            }
        }
    }
    found
}

/// Returns the literal that `let word = …;` gives in the lines `within`, the last such
/// statement before their end. Returns `None` when there is none, or it holds no literal.
fn bound_literal(
    lines: &[String],
    starts: &[usize],
    literals: &[(usize, String)],
    within: std::ops::Range<usize>,
    word: &str,
) -> Option<String> {
    let binds = |l: &String| {
        [" =", ":"]
            .iter()
            .any(|s| l.contains(&format!("let {word}{s}")))
    };
    let at = within.clone().rev().find(|&j| binds(&lines[j]))?;
    let end = (at..within.end + 1).find(|&j| lines[j].contains(';'))?;
    let end = starts[end] + lines[end].find(';').unwrap_or(0);
    (literals.iter())
        .find(|(p, _)| (starts[at]..end).contains(p))
        .map(|(_, literal)| literal.clone())
}

/// Returns the signature of the function that starts on line `first` of `lines`, up to the line
/// that opens its body.
fn signature(lines: &[String], first: usize) -> String {
    let end = (first..lines.len())
        .find(|&j| lines[j].ends_with('{') || lines[j].ends_with(';'))
        .unwrap_or(first);
    lines[first..=end.max(first)].join(" ")
}

/// Returns where each line of `text` starts, as a byte offset, as `code_lines` counts the lines.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    starts
}

/// Returns `literal` with each `{…}` of a format as `{}`.
fn without_format_arguments(literal: &str) -> String {
    let mut name = String::new();
    let mut rest = literal;
    while let Some((before, after)) = rest.split_once('{') {
        name += before;
        name += "{}";
        rest = after.split_once('}').map_or("", |(_, after)| after);
    }
    name + rest
}

/// $XDG_RUNTIME_DIR is read in one place, `remote::runtime_dir`, which gives the tests a runtime
/// folder of their own, and `listen` reads it only to say why there is none. Before, the tests
/// made their sockets in the user's own runtime folder, beside those of a Glimt that ran there.
/// The name is found as a literal anywhere in the code, so also through a constant.
#[test]
fn the_runtime_folder_is_found_in_one_place() {
    const HOMES: &[&str] = &["runtime_dir", "listen"];
    // Made of two, so that this rule's own literal is not found.
    let name = ["XDG_RUNTIME", "_DIR"].concat();
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let lines = code_lines(&text);
        let starts = line_starts(&text);
        let end = tests_start(&lines);
        for (at, literal) in literals(&text) {
            let line = starts.partition_point(|&start| start <= at) - 1;
            if literal != name || line >= end {
                continue;
            }
            let function = (lines[..=line].iter().rev()).find_map(|l| function_name(l));
            let at_home =
                file == "features/remote.rs" && function.is_some_and(|f| HOMES.contains(&f));
            if !at_home {
                wrong.push(format!("{file}:{}", line + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "$XDG_RUNTIME_DIR read outside remote::runtime_dir, where the tests do not have a \
         runtime folder of their own:\n{}",
        wrong.join("\n")
    );
}

/// Each setting that every window of the process shares (a static that the settings set and
/// other threads read, as one window is one process) is written only in a function that calls
/// `test_support::shared_setting_set`, so that a test which changes one without holding the
/// shared settings fails at the change. A function that `App::with_config` calls and that writes
/// a static calls it too, so a new such setting is found as well. Before, many tests' windows in
/// one process overwrote each other's settings, and the decode and thumbnail threads of one test
/// read another's (#130).
#[test]
fn shared_settings_are_changed_only_while_held() {
    const SHARED: &[&str] = &[
        "COLOR_MANAGEMENT",
        "VIEW_FILTER",
        "COLOUR",
        "LARGE_THUMBS",
        "MAX_ANIMATION_BYTES",
        "MEMORY_LIMIT_MB",
        "CPU_USE_LEVEL",
        "USER_KEYS",
        "CURRENT_TRANSLATION",
        "SETTINGS_LOCKED",
        "GIVEN_NAME",
        "LISTENING_AS",
    ];
    let sources = rust_sources();
    let main = code_lines(&source("main.rs"));
    let start = (main.iter()).position(|l| function_name(l) == Some("with_config"));
    let start = start.unwrap();
    let body = main[start..=block_end(&main, start).unwrap()].join("\n");
    // A call of a free function, by its name alone or by its module's path, and not a method
    // or a type's function of the same name (`Vec::new`).
    // shortcut: only the functions that `with_config` calls itself are read for a static of any
    // name, as deeper ones keep counters and caches (`FOLDERS_MADE`, the translations parsed)
    // that no rule can tell from a setting; worth a list of what is no setting if a shared
    // setting is ever found deeper.
    let called_at_start = |name: &str| {
        body.match_indices(&format!("{name}(")).any(|(at, _)| {
            let before = &body[..at];
            match before.strip_suffix("::") {
                Some(path) => (path.rsplit(|c: char| !is_word_char(c)).next())
                    .is_some_and(|module| module.starts_with(|c: char| c.is_lowercase())),
                None => !before.ends_with(|c: char| c == '.' || is_word_char(c)),
            }
        })
    };
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        if ["support/test_support.rs", "support/source_rules.rs"].contains(&file.as_str()) {
            continue;
        }
        let lines = code_lines(text);
        // Each statement whole, so a chain that rustfmt broke before `.store(` is read too.
        let statements = statements(text);
        for function in functions_in(file, &lines) {
            let name = &function.name;
            let writes = |is_shared: &dyn Fn(&str) -> bool| {
                (statements.iter())
                    .filter(|(i, _)| function.lines.contains(i))
                    .any(|(_, s)| static_written(s).is_some_and(is_shared))
            };
            let run_by_a_new_window = function.owner.is_none() && called_at_start(name);
            let checks = (function.lines.clone()).any(|i| lines[i].contains("shared_setting_set("));
            if !checks
                && (writes(&|s| SHARED.contains(&s)) || (run_by_a_new_window && writes(&|_| true)))
            {
                wrong.push(format!("{file}:{} ({name})", function.lines.start() + 1));
            }
        }
        // A test changes a shared setting only through its setter, which checks that the test
        // holds the shared settings (#303).
        for i in tests_start(&lines)..lines.len() {
            let carried = match lines[i].trim_start().starts_with('.') {
                true => format!("{}{}", lines[i - 1].trim(), lines[i].trim()),
                false => lines[i].clone(),
            };
            if static_written(&carried).is_some_and(|s| SHARED.contains(&s)) {
                wrong.push(format!("{file}:{} (a test)", i + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a setting that every window shares written without test_support::shared_setting_set:\n{}",
        wrong.join("\n")
    );
}

/// The checks above find a shared setting written in each way: stored, swapped, through its
/// lock, also by a method that changes it (`.take()`), and a static written by a function that
/// `App::with_config` calls. A store on a line of its own after rustfmt broke the chain is read
/// with the statement it ends (`statements`), as the joined line in the list shows.
#[test]
fn finds_a_shared_setting_written() {
    for line in [
        "    VIEW_FILTER.store(f, Ordering::Relaxed);",
        "    if LARGE_THUMBS.swap(large, Ordering::Relaxed) != large {",
        "    *write_even_if_poisoned(&CURRENT_TRANSLATION) = chosen;",
        "    let mut given = lock_even_if_poisoned(&GIVEN_NAME);",
        "    *crate::support::threads::lock_even_if_poisoned(&LISTENING_AS) = None;",
        "    lock_even_if_poisoned(&GIVEN_NAME).take();",
        "    lock_even_if_poisoned(&GIVEN_NAME).replace(name);",
        "    VIEW_FILTER.load(Ordering::Relaxed);VIEW_FILTER.store(f, Ordering::Relaxed);",
    ] {
        assert!(static_written(line).is_some(), "{line}");
    }
    for line in [
        "    let shown = VIEW_FILTER.load(Ordering::Relaxed);",
        "    lock_even_if_poisoned(&GIVEN_NAME).clone()",
        "    let c = read_even_if_poisoned(&COLOUR);",
    ] {
        assert_eq!(static_written(line), None, "{line}");
    }
}

/// Returns the static that the code line `line` writes: stores into, swaps or changes through
/// its lock, or takes the lock of to change. Returns `None` for a line that writes no static.
fn static_written(line: &str) -> Option<&str> {
    let is_static = |name: &&str| {
        name.len() > 1
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    };
    for change in [".store(", ".swap(", ".fetch_"] {
        for (at, _) in line.match_indices(change) {
            let before = &line[..at];
            let name = &before[before
                .rfind(|c: char| !is_word_char(c))
                .map_or(0, |i| i + 1)..];
            if is_static(&name) {
                return Some(name);
            }
        }
    }
    let locked = |lock: &str| {
        let at = line.find(lock)? + lock.len();
        let name = line[at..].split(')').next()?;
        is_static(&name).then_some(name)
    };
    // Changed through the lock: assigned, bound to change, or given to a method that changes
    // it (`lock_even_if_poisoned(&GIVEN_NAME).take()`, #303).
    let changed_through = |lock: &str| {
        let Some(at) = line.find(lock) else {
            return false;
        };
        let after = line[at..].split_once(')').map_or("", |(_, rest)| rest);
        let method: String = (after.strip_prefix('.').unwrap_or_default().chars())
            .take_while(|&c| is_word_char(c))
            .collect();
        CHANGING_METHODS.contains(&method.as_str())
    };
    let to_change = line.trim_start().starts_with('*')
        || line.contains("let mut ")
        || changed_through("lock_even_if_poisoned(&");
    (locked("write_even_if_poisoned(&"))
        .or_else(|| locked("lock_even_if_poisoned(&").filter(|_| to_change))
}

/// A test sits in the tests of the module whose code it tests. Once main.rs's tests module held
/// what such tests start from (`app_on`, `run_background_until`), and that drew every test that
/// needed a whole `App` into main.rs. Those helpers are in test_support.rs now, and only the tests
/// of main.rs's own code stay in main.rs.
#[test]
fn tests_sit_beside_their_code() {
    const OWN: &[&str] = &[
        "an_app_lists_its_folder_without_a_window",
        "tells_settings_problems_but_unknown_ones",
        "new_window_program",
    ];
    let code = code_lines(&source("main.rs"));
    let mut lines = code[tests_start(&code)..].iter().map(|l| l.trim());
    while let Some(line) = lines.next() {
        if line == "#[test]" {
            // Past other attributes, such as #[ignore], to the function.
            let name = (lines.by_ref())
                .find(|l| !l.is_empty() && !l.starts_with("#["))
                .unwrap();
            let name = name.trim_start_matches("fn ").split('(').next().unwrap();
            assert!(
                OWN.contains(&name),
                "{name} is in main.rs: put it in the tests of the module it tests, with \
                 crate::support::test_support::app_on for an App, or list it in OWN if it tests main.rs"
            );
        }
    }
}

/// App holds its parts, each a struct in the module whose code uses it, and not much else:
/// 170 fields side by side once made every module free to touch every other's state. A new
/// part's state goes in a struct in its module; a field more here fails this.
#[test]
fn app_stays_small() {
    const MOST: usize = 42;
    let lines = code_lines(&source("main.rs"));
    let start = lines.iter().position(|l| l == "struct App {").unwrap();
    let end = block_end(&lines, start).unwrap();
    let fields = (lines[start + 1..end].iter())
        .filter(|l| indent(l) == 4 && !l.trim_start().starts_with("#["))
        .count();
    assert!(
        fields <= MOST,
        "App has {fields} fields: put a new part's state in a struct in its module, as \
         slideshow::Slideshow is, rather than in App"
    );
}

/// A part of App keeps its fields to itself: only its module changes them, and other modules
/// call methods whose names say what happens (`self.slideshow.toggle_pause()`), so the
/// compiler, not a convention, keeps a part's rules in one place. A public field in one of the
/// structs of `app_parts` fails this, and so does a part's name given to two
/// structs, which would leave one of them unchecked.
#[test]
fn parts_keep_their_fields() {
    let mut wrong = Vec::new();
    let parts = app_parts();
    for (file, part) in &parts {
        let lines = code_lines(&source(file));
        if (parts.iter()).any(|(other, name)| name == part && other != file) {
            wrong.push(format!("{file}: a struct {part} in another file too"));
        }
        let start = (lines.iter())
            .position(|l| struct_name(l) == Some(part.as_str()))
            .unwrap();
        let end = block_end(&lines, start).unwrap();
        for (i, line) in lines.iter().enumerate().take(end).skip(start + 1) {
            if indent(line) == 4 && line.trim_start().starts_with("pub") {
                wrong.push(format!("{file}:{}: {part}'s field", i + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "make these private, and give the part a method that says what happens:\n{}",
        wrong.join("\n")
    );
}

/// The parts are found from App's fields: a struct held directly, by its path, or in
/// `Option`s, also with generic arguments. A tuple struct, a type of the standard library, a
/// struct inside a macro and one of the same name in another module than the path names are
/// not parts.
#[test]
fn finds_the_parts_of_app() {
    let main = "struct App {\n    /// A field.\n    gallery: crate::viewer::gallery::Gallery,\n    \
        check: Option<Option<Check>>,\n    pages: Pages<u8>,\n    \
        answer: Receiving<(Result<Import, String>, Working)>,\n    \
        #[cfg(feature = \"x\")]\n    busy: Arc<AtomicUsize>,\n}\n";
    let sources = [
        (
            "viewer/gallery.rs".to_owned(),
            "pub(crate) struct Gallery {\n    pub shown: usize,\n}\n".to_owned(),
        ),
        (
            "viewer/other.rs".to_owned(),
            "pub(crate) struct Gallery {\n    pub shown: usize,\n}\n".to_owned(),
        ),
        (
            "a.rs".to_owned(),
            "struct Check {\n}\npub struct Pages<T> {\n}\npub(crate) struct Receiving<T>(u8);\n\
             macro_rules! m {\n    pub struct Import {\n    }\n}\n"
                .to_owned(),
        ),
    ];
    let parts = parts_of_app(main, &sources);
    let parts: Vec<(&str, &str)> = (parts.iter())
        .map(|(file, part)| (file.as_str(), part.as_str()))
        .collect();
    assert_eq!(
        parts,
        [
            ("viewer/gallery.rs", "Gallery"),
            ("a.rs", "Check"),
            ("a.rs", "Pages")
        ]
    );
}

/// The retired names in `text`, the file `file`, each as "file:line: name". It reads the code, and
/// the words in backticks in the comments, as a word in backticks always names code. A comment
/// may still say an old word in plain prose.
fn retired_names_in(file: &str, text: &str) -> Vec<String> {
    let is_retired =
        |word: &str| RETIRED_NAMES.contains(&word) || RETIRED_IN_FILE.contains(&(file, word));
    let word_list = |part: &str| -> Vec<String> {
        (part.split(|c: char| c != '_' && !c.is_alphanumeric()))
            .filter(|word| is_retired(word))
            .map(str::to_owned)
            .collect()
    };
    let mut found = Vec::new();
    for (i, line) in code_lines(text).iter().enumerate() {
        found.extend(
            word_list(line)
                .into_iter()
                .map(|w| format!("{file}:{}: {w}", i + 1)),
        );
    }
    for (i, line) in comment_lines(text).iter().enumerate() {
        let in_backticks = line.split('`').skip(1).step_by(2);
        for word in in_backticks.flat_map(word_list) {
            found.push(format!("{file}:{}: `{word}` in a comment", i + 1));
        }
    }
    found
}

/// A name that 0.74.0's naming review retired stays out of the code and out of the comments'
/// names of code, so the next change does not bring it back by habit or by copying older code.
#[test]
fn retired_names_stay_gone() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        wrong.extend(retired_names_in(&file, &text));
    }
    assert!(
        wrong.is_empty(),
        "retired names (RETIRED_NAMES and RETIRED_IN_FILE say what took their place):\n{}",
        wrong.join("\n")
    );
}

/// The guard finds a retired name in code and in backticks in a comment, and an everyday word
/// only in the file where it was retired. Plain prose and texts may say the old word.
#[test]
fn retired_names_are_found_in_code_and_in_backticks() {
    let text = "// Under `claim`'s lock, and cur in prose.\nlet cur = ratio(\"cur\");\n";
    assert_eq!(
        retired_names_in("features/remote.rs", text),
        [
            "features/remote.rs:2: cur",
            "features/remote.rs:1: `claim` in a comment"
        ]
    );
    assert_eq!(
        retired_names_in("metadata/exif.rs", text),
        ["metadata/exif.rs:2: cur", "metadata/exif.rs:2: ratio"]
    );
    // A word is also retired in a file that only used it, as view.rs used list.rs's `slots`.
    assert_eq!(
        retired_names_in("viewer/view.rs", "let slots = 1;\n"),
        ["viewer/view.rs:1: slots"]
    );
    // The names of 0.75.0's tools and added formats: their old folders stay in strings.
    let text = "use crate::images::decoder_plugins;\nlet plugins = [\"plugins\"];\n";
    assert_eq!(
        retired_names_in("ui/menus.rs", text),
        ["ui/menus.rs:1: decoder_plugins", "ui/menus.rs:2: plugins"]
    );
}

/// A function a reader takes in whole: at most 120 lines outside the tests. The exceptions are
/// tables of one arm per action (`table_is_short`), whose arms stay a few lines each: a longer
/// arm is a method of its own, in the module of what it does.
#[test]
fn functions_stay_short() {
    const MOST: usize = 120;
    const TABLES: &[(&str, &str)] = &[
        ("ui/actions.rs", "english"),
        ("ui/actions.rs", "icon"),
        ("ui/actions.rs", "target"),
        ("ui/actions.rs", "run"),
    ];
    // AGENTS.md's paragraph on this test names each exception, such as `Action::english`.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let paragraph = (agents.split("\n\n"))
        .find(|p| p.contains("`source_rules::functions_stay_short`"))
        .unwrap();
    let unnamed: Vec<&str> = (TABLES.iter())
        .map(|(_, name)| *name)
        .filter(|name| !paragraph.contains(&format!("::{name}`")))
        .collect();
    assert!(
        unnamed.is_empty(),
        "AGENTS.md does not name these exceptions to functions_stay_short: {unnamed:?}"
    );
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let lines = code_lines(&text);
        let end = tests_start(&lines);
        for i in 0..end {
            let Some(rest) = without_qualifiers(lines[i].trim_start()).strip_prefix("fn ") else {
                continue;
            };
            let name = rest.split(['(', '<']).next().unwrap_or("");
            // A declaration without a body (in a trait, an extern block), or a function on one
            // line: nothing to measure.
            let head_end = (i..end).find(|&j| lines[j].ends_with(['{', ';', '}']));
            if head_end.is_none_or(|j| !lines[j].ends_with('{')) {
                continue;
            }
            let Some(last) = block_end(&lines, i) else {
                continue;
            };
            if !TABLES.contains(&(file.as_str(), name)) {
                if last - i + 1 > MOST {
                    let n = last - i + 1;
                    wrong.push(format!("{file}:{}: {name} has {n} lines", i + 1));
                }
                continue;
            }
            if let Err(e) = table_is_short(&lines, i, last) {
                wrong.push(format!("{file}:{}: {name} {e}", i + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "split these into functions of what each part does:\n{}",
        wrong.join("\n")
    );
}

/// A table, lines `first..=last` of a function: a few lines that set it up, then one `match`
/// that ends it, whose arms (pattern, guard and body, a pattern's `| …` lines aside) are short.
fn table_is_short(lines: &[String], first: usize, last: usize) -> Result<(), String> {
    const SETUP: usize = 20;
    const ARM: usize = 8;
    let solid = |range: std::ops::Range<usize>| range.filter(|&j| !lines[j].is_empty()).count();
    let body = indent(&lines[first]) + 4;
    // The last match at the body's indent, which must end the function.
    let table = (first + 1..last)
        .rev()
        .find(|&j| indent(&lines[j]) == body && lines[j].trim_start().starts_with("match "))
        .filter(|&m| {
            block_end(lines, m).is_some_and(|e| (e + 1..last).all(|j| lines[j].is_empty()))
        })
        .ok_or("does not end in its match")?;
    if solid(first..table) > SETUP {
        return Err("does much before its match".into());
    }
    // An arm starts at the arms' indent with anything but the rest of a pattern or a brace.
    let arm = indent(&lines[table]) + 4;
    let starts: Vec<usize> = (table + 1..last - 1)
        .filter(|&j| {
            indent(&lines[j]) == arm
                && !lines[j].trim_start().starts_with(['|', '{', '}', ')', ']'])
        })
        .chain([last - 1])
        .collect();
    for pair in starts.windows(2) {
        // A pattern's `| …` lines sit at the arms' indent; a `||` or closure in a body is deeper.
        let pattern = (pair[0]..pair[1])
            .filter(|&j| indent(&lines[j]) == arm && lines[j].trim_start().starts_with('|'));
        if solid(pair[0]..pair[1]) - pattern.count() > ARM {
            return Err(format!("has a long arm at line {}", pair[0] + 1));
        }
    }
    Ok(())
}

/// The first name of every `crate::` path in `lines`, with its line number: in `crate::{…}`,
/// also over several lines, the first name of each entry (nested braces belong to their
/// entry); `*` for a glob.
fn crate_paths(lines: &[String]) -> Vec<(usize, String)> {
    let code = lines.join("\n");
    let line_of = |at: usize| code[..at].matches('\n').count() + 1;
    let word = |c: char| c == '_' || c.is_alphanumeric();
    let mut paths = Vec::new();
    for (at, _) in code.match_indices("crate::") {
        // Not the end of another word, nor $crate in a macro.
        if code[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c == '$' || word(c))
        {
            continue;
        }
        let rest = &code[at + "crate::".len()..];
        let Some(inner) = rest.strip_prefix('{') else {
            let name: String = rest.chars().take_while(|&c| word(c) || c == '*').collect();
            paths.push((line_of(at), name));
            continue;
        };
        let (mut depth, mut name, mut taking) = (1, String::new(), true);
        // Where the name being read starts in `code`, for its line.
        let mut entry = at;
        let base = code.len() - inner.len();
        for (from, c) in inner.char_indices().map(|(k, c)| (base + k, c)) {
            match c {
                '{' => (depth, taking) = (depth + 1, false),
                '}' => depth -= 1,
                ',' if depth == 1 => {
                    paths.push((line_of(entry), std::mem::take(&mut name)));
                    taking = true;
                }
                c if depth == 1 && taking && (word(c) || c == '*') => {
                    if name.is_empty() {
                        entry = from;
                    }
                    name.push(c)
                }
                _ if !name.is_empty() => taking = false,
                _ => {}
            }
            if depth == 0 {
                paths.push((line_of(entry), name));
                break;
            }
        }
    }
    paths.retain(|(_, name)| !name.is_empty());
    paths
}

/// A name is imported from the module that defines it, `crate::files::config::Config`, not through
/// main.rs's own imports (`crate::Config`), which hide where it lives and break when main.rs
/// stops using it; and never `crate::*`.
#[test]
fn imports_name_where_defined() {
    let files = rust_sources();
    let modules = root_names();
    let main = code_lines(&source("main.rs"));
    let main_end = tests_start(&main);
    let words = [
        "struct ", "enum ", "fn ", "type ", "const ", "static ", "trait ", "mod ",
    ];
    // main.rs's lines at the top level, and in a top-level extern block (malloc_trim).
    let mut in_extern = false;
    let top: Vec<&str> = (main[..main_end].iter())
        .filter(|l| {
            let opens = without_qualifiers(l).starts_with("extern ") && l.ends_with('{');
            in_extern = (in_extern || opens) && l.as_str() != "}";
            indent(l) == 0 || in_extern
        })
        .map(|l| without_qualifiers(l.trim_start()))
        .collect();
    // An item main.rs defines there, a macro exported to the crate root, or main.rs's tests
    // module. A macro that is not exported, such as config!, is no name at the root. The code
    // without its comments is searched, so an attribute that is commented out does not count.
    let code: Vec<String> = (files.iter())
        .map(|(_, t)| code_lines(t).join("\n"))
        .collect();
    let defined = |name: &str| {
        let defines = |l: &&str| {
            words.iter().any(|w| {
                (l.strip_prefix(w).and_then(|r| r.strip_prefix(name)))
                    .is_some_and(|r| !r.starts_with(|c: char| c == '_' || c.is_alphanumeric()))
            })
        };
        let macro_rule = format!("#[macro_export]\nmacro_rules! {name} ");
        top.iter().any(defines) || code.iter().any(|c| c.contains(&macro_rule)) || name == "tests"
    };
    let mut wrong = Vec::new();
    for (file, text) in &files {
        for (line, name) in crate_paths(&code_lines(text)) {
            if !modules.contains(&name) && !defined(&name) {
                wrong.push(format!("{file}:{line}: crate::{name}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "import these from the module that defines them:\n{}",
        wrong.join("\n")
    );
}

/// In a file's own code `super::` is the crate root, main.rs: the same way round its imports
/// as `crate::Name`. It is for the tests and inline modules, where it is the file's module.
#[test]
fn super_only_inside_modules() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let lines = code_lines(&text);
        let mut i = 0;
        while i < lines.len() {
            let line = &lines[i];
            if without_qualifiers(line).starts_with("mod ") && line.ends_with('{') {
                i = block_end(&lines, i).unwrap_or(lines.len()) + 1;
                continue;
            }
            if line.contains("super::") {
                wrong.push(format!("{file}:{}", i + 1));
            }
            i += 1;
        }
    }
    assert!(
        wrong.is_empty(),
        "super:: outside the tests:\n{}",
        wrong.join("\n")
    );
}

/// main.rs imports from its modules as every other file does, `use crate::ui::actions::…`, not
/// `use actions::…`.
#[test]
fn main_names_its_modules_with_crate() {
    let modules = module_names();
    for (i, line) in code_lines(&source("main.rs")).iter().enumerate() {
        let first = (without_qualifiers(line).strip_prefix("use "))
            .and_then(|l| l.split("::").next())
            .filter(|m| modules.iter().any(|x| x == m));
        assert!(
            first.is_none(),
            "main.rs:{}: use crate::{}",
            i + 1,
            first.unwrap_or_default()
        );
    }
}

/// AGENTS.md's table under "Code layout" has a row for every source file, and no row for a
/// file that is gone: a module added or renamed is described where a reader looks first.
#[test]
fn agents_md_lists_every_module() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let rows: Vec<&str> = (agents.lines())
        .filter_map(|l| l.strip_prefix("| `src/")?.split('`').next())
        .collect();
    let files: Vec<String> = rust_sources().into_iter().map(|(n, _)| n).collect();
    let missing: Vec<&String> = (files.iter())
        .filter(|f| !rows.contains(&f.as_str()))
        .collect();
    let gone: Vec<&&str> = (rows.iter())
        .filter(|r| !files.iter().any(|f| f == *r))
        .collect();
    assert!(
        missing.is_empty() && gone.is_empty(),
        "AGENTS.md's code layout lacks {missing:?} and names {gone:?}, which are not in src/"
    );
}

/// Each plain name in backticks in a row of AGENTS.md's code layout is defined in that row's
/// file, is in one of its string literals (a program's name), or is a feature in Cargo.toml.
/// So a function moved to another module takes its name to that module's row too, even when
/// the old module still calls it. Paths, macros and options in backticks are left out.
#[test]
fn agents_md_names_what_each_module_has() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let cargo = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let feature = |n: &str| cargo.contains(&format!("\n{n} = ["));
    let plain = |t: &&str| {
        t.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let words = |t: &str| -> Vec<String> {
        (t.split(|c: char| !c.is_ascii_alphanumeric() && c != '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let kinds = [
        "fn", "struct", "enum", "type", "const", "static", "trait", "mod",
    ];
    let mut wrong = Vec::new();
    for row in agents.lines() {
        let Some((file, rest)) = row.strip_prefix("| `src/").and_then(|r| r.split_once('`')) else {
            continue;
        };
        let text = source(file);
        let code = words(&code_lines(&text).join("\n"));
        let mut known: std::collections::HashSet<String> = (code.windows(2))
            .filter(|w| kinds.contains(&w[0].as_str()) || w[0] == "macro_rules")
            .map(|w| w[1].clone())
            .collect();
        // The words inside string literals, outside comments: a program's name, say.
        for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
            known.extend(line.split('"').skip(1).step_by(2).flat_map(words));
        }
        let names = rest.split('`').skip(1).step_by(2).filter(plain);
        wrong.extend(
            names
                .filter(|n| !known.contains(*n) && !feature(n))
                .map(|n| format!("{file}: {n}")),
        );
    }
    assert!(
        wrong.is_empty(),
        "AGENTS.md's code layout names what is not defined in that file:\n{}",
        wrong.join("\n")
    );
}

/// AGENTS.md's *Frozen in 1.x* names each kind of line that src/frozen-1.0.txt pins, in
/// backticks, and each lock whose kind a `lock_kind` line pins. Its list once left out the
/// delete log, which the frozen file pinned, so a reader did not learn that it was frozen.
#[test]
fn agents_md_names_every_kind_of_frozen_line() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let frozen = std::fs::read_to_string(root.join("src/frozen-1.0.txt")).unwrap();
    let section = agents.split("\n## Frozen in 1.x\n").nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    let mut unnamed = HashSet::new();
    for line in frozen.lines().filter(|l| !l.starts_with('#')) {
        let kind = line.split(' ').next().unwrap();
        if !section.contains(&format!("`{kind}`")) {
            unnamed.insert(kind.to_owned());
        }
        let lock = line
            .strip_prefix("lock_kind ")
            .and_then(|l| l.rsplit_once(' '));
        if let Some((lock, _)) = lock.filter(|(lock, _)| !section.contains(lock)) {
            unnamed.insert(format!("lock_kind {lock}"));
        }
    }
    assert!(
        unnamed.is_empty(),
        "AGENTS.md's Frozen in 1.x does not name what src/frozen-1.0.txt pins: {unnamed:?}"
    );
}

/// A panic is caught only by `threads::catch_panic`, the one function whose doc says why. A worker
/// that caught panics its own way once forgot it, and a broken file ended the thread. Eight
/// commits added the catch one path at a time. A thread's `join()` whose error is swallowed
/// catches a panic too, and drops the thread's work without a word, so it passes the panic on
/// (`resume_unwind` or `.unwrap()`) or hands it to its caller (`?`). Only those spellings pass,
/// because a list of the ways to drop the error always missed one.
#[test]
fn panics_are_caught_in_one_place() {
    let wrong = panics_caught_outside_threads(&rust_sources());
    assert!(
        wrong.is_empty(),
        "a panic caught outside threads::catch_panic (use it, or resume_unwind a join's \
         error):\n{}",
        wrong.join("\n")
    );
}

/// Returns the places of `sources` that catch a panic (`panics_caught_in`), as "file:line",
/// in every file but support/threads.rs, the home of `catch_panic`. Before, every file whose
/// name ended in threads.rs was passed over.
fn panics_caught_outside_threads(sources: &[(String, String)]) -> Vec<String> {
    let others = sources
        .iter()
        .filter(|(file, _)| file != "support/threads.rs");
    others
        .flat_map(|(file, text)| {
            panics_caught_in(text)
                .into_iter()
                .map(move |line| format!("{file}:{line}"))
        })
        .collect()
}

/// Only support/threads.rs may catch a panic, not another file of that name.
/// Risk: another file named threads.rs catches panics, and a write's panic goes untold.
#[test]
fn only_the_threads_module_catches_panics() {
    let text = "fn a() {\n    std::panic::catch_unwind(f);\n}\n".to_owned();
    let sources = [
        ("support/threads.rs".to_owned(), text.clone()),
        ("images/threads.rs".to_owned(), text),
    ];
    assert_eq!(
        panics_caught_outside_threads(&sources),
        ["images/threads.rs:2"]
    );
}

/// Returns the lines of `text` outside the tests that catch a panic: `catch_unwind`, or a
/// thread's `join()` whose error is not passed on. A join passes it on only when `?`,
/// `.unwrap()` or `.expect(` follows it, also on the next line, or when the rest of its
/// statement calls `resume_unwind`. Every other spelling counts, because there are many ways to
/// drop an error (`.ok()`, `let Ok(…) = … else`, `match`, `.is_ok()`, `.into_iter()`). A join
/// called by its type's path (`JoinHandle::join(h)`) passes it on only through `resume_unwind`.
fn panics_caught_in(text: &str) -> Vec<usize> {
    const PASSED_ON: [&str; 3] = ["?", ".unwrap()", ".expect("];
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let mut found = Vec::new();
    for (i, line) in lines[..end].iter().enumerate() {
        let is_caught = line.split_once(".join()").is_some_and(|(_, after)| {
            let next = lines.get(i + 1).map_or("", |l| l.trim());
            let after = Some(after.trim()).filter(|a| !a.is_empty()).unwrap_or(next);
            let statement = statement_text(&lines[..end], i);
            let rest = statement.split_once(".join()").map_or("", |(_, rest)| rest);
            !(PASSED_ON.iter().any(|s| after.starts_with(s)) || rest.contains("resume_unwind"))
        });
        let is_caught_by_path = line.contains("JoinHandle::join(")
            && !statement_text(&lines[..end], i).contains("resume_unwind");
        if line.contains("catch_unwind") || is_caught || is_caught_by_path {
            found.push(i + 1);
        }
    }
    found
}

/// Returns the text of the statement that starts on line `first` of `lines`: that line, the
/// lines indented deeper after it, and the closing brace that ends them.
fn statement_text(lines: &[String], first: usize) -> String {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let start = indent(&lines[first]);
    let mut text = lines[first].clone();
    for line in &lines[first + 1..] {
        if !line.trim().is_empty() && indent(line) <= start {
            if line.trim_start().starts_with('}') {
                text.push_str(line);
            }
            break;
        }
        text.push_str(line);
    }
    text
}

/// The check above finds `catch_unwind` and every join that does not pass its error on, in
/// each way an error is dropped. It leaves a join that passes the panic on, one in the tests,
/// and a `join` of text.
#[test]
fn finds_a_panic_caught() {
    let text = "fn a() {\n    std::panic::catch_unwind(f);\n    \
        workers.flat_map(|w| w.join().unwrap_or_default());\n    let _ = feed.join();\n    \
        handle\n        .join()\n        .ok();\n    \
        p.join().unwrap_or_else(|e| std::panic::resume_unwind(e));\n    \
        let text = parts.join(\", \");\n    drop(h.join());\n    \
        workers.flat_map(|w| w.join().unwrap_or_else(|_| Vec::new()));\n    \
        if let Ok(part) = h.join() {\n        all.extend(part);\n    }\n    \
        match h.join() {\n        Ok(p) => p,\n        Err(_) => Vec::new(),\n    };\n    \
        match h.join() {\n        Ok(p) => p,\n        Err(e) => resume_unwind(e),\n    };\n    \
        let parts = match h.join() {\n        Ok(p) => p,\n        Err(_) => Vec::new(),\n    \
        };\n    let Ok(part) = h.join() else {\n        continue;\n    };\n    \
        } else if let Ok(part) = h.join() {\n    \
        workers.flat_map(|w| w.join().into_iter().flatten());\n    if h.join().is_ok() {\n    \
        let part = h.join()?;\n    let part = h.join().unwrap();\n    \
        let part = h\n        .join()\n        .unwrap();\n    \
        std::thread::JoinHandle::join(h).ok();\n    \
        JoinHandle::join(h).unwrap_or_else(|e| resume_unwind(e));\n\
        }\nmod tests {\n    fn t() {\n        h.join().ok();\n    }\n}\n";
    let found = panics_caught_in(text);
    assert_eq!(found, [2, 3, 4, 6, 10, 11, 12, 15, 23, 27, 30, 31, 32, 38]);
}

/// A decoded image is turned by its EXIF orientation only after it is shrunk to the size shown
/// (`decode::shrunk_upright`), or where the whole image is wanted. A thumbnail of a 50 MP 16-bit
/// TIFF with orientation 6 turned whole held two full buffers in each thumbnail thread.
/// `decode::load_icc` turns the whole image, so it is watched too: a new path that called it and
/// shrank after would turn the whole image as well.
#[test]
fn images_are_turned_after_they_shrink() {
    // The scaled JPEG is at its scaled size already, and the others are for a whole image (Save
    // As, a turned save, an exported frame, a RAW preview shown near its size).
    const HOMES: &[(&str, &[(&str, &str)])] = &[
        (
            "apply_orientation(",
            &[
                ("images/decode.rs", "shrunk_upright"),
                ("images/decode.rs", "scaled"),
                ("images/decode.rs", "load_icc"),
                ("images/raw.rs", "load_data"),
            ],
        ),
        (
            "load_icc(",
            &[
                ("images/decode.rs", "load_page"),
                ("images/save.rs", "turned_file"),
            ],
        ),
    ];
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "an image turned before it is shrunk (use decode::shrunk_upright):\n{}",
        wrong.join("\n")
    );
}

/// A process-wide copy of a setting is written only by its setter, so no place that changes the
/// setting can leave the copy behind. A setting saved but not in effect until a restart was
/// fixed three times for the user's own keys.
#[test]
fn copies_of_settings_have_one_writer() {
    const WRITERS: &[(&str, &[(&str, &str)])] = &[(
        "write_even_if_poisoned(&USER_KEYS)",
        &[("ui/actions.rs", "use_user_keys")],
    )];
    // The atomic copies, each written by `store`, `swap`, a `fetch_` or a `compare_exchange`.
    const ATOMICS: &[(&str, &[(&str, &str)])] = &[
        (
            "MAX_ANIMATION_BYTES.",
            &[("images/decode.rs", "set_animation_limit")],
        ),
        ("VIEW_FILTER.", &[("images/colour.rs", "use_view_filter")]),
        (
            "COLOR_MANAGEMENT.",
            &[("images/colour.rs", "use_color_management")],
        ),
    ];
    let writes = |methods: &[&str]| -> Vec<(String, &[(&str, &str)])> {
        (ATOMICS.iter())
            .flat_map(|(copy, home)| methods.iter().map(move |w| (format!("{copy}{w}"), *home)))
            .collect()
    };
    let (stores, others) = (
        writes(&["store("]),
        writes(&["swap(", "fetch_", "compare_exchange"]),
    );
    let mut homes: Vec<(&str, &[(&str, &str)])> = WRITERS.to_vec();
    homes.extend(stores.iter().map(|(write, home)| (write.as_str(), *home)));
    let mut wrong = outside_their_homes(&homes);
    // No code writes a copy by these methods, so only their places are checked.
    let other_homes: Vec<(&str, &[(&str, &str)])> = (others.iter())
        .map(|(write, home)| (write.as_str(), *home))
        .collect();
    wrong.extend(spellings_outside_their_homes(&other_homes));
    assert!(
        wrong.is_empty(),
        "a copy of a setting written by hand:\n{}",
        wrong.join("\n")
    );
    // A copy written by another method than `store` is found too.
    let planted = "fn a() {\n    VIEW_FILTER.swap(1, Relaxed);\n    \
        COLOR_MANAGEMENT.fetch_xor(true, Relaxed);\n    VIEW_FILTER.load(Relaxed);\n}\n";
    assert_eq!(
        outside_homes_in("ui/file_list.rs", planted, &other_homes),
        [
            "ui/file_list.rs:2 (VIEW_FILTER.swap()",
            "ui/file_list.rs:3 (COLOR_MANAGEMENT.fetch_)"
        ]
    );
}

/// The remote control setting decides only at start whether a window listens for `--remote`
/// without a name. After that, `remote::listening()` says whether it listens, as a named window
/// or a kiosk listens with the setting off. Before, a window marked itself as the one used last
/// only with the setting on, so plain `--remote` reached another window than the one in use.
#[test]
fn whether_a_window_listens_is_asked_in_one_place() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[(
        "remote_control",
        &[
            ("main.rs", "with_config"),
            ("files/config.rs", ""),
            ("ui/preferences.rs", "window_settings"),
            ("support/test_support.rs", "test_config"),
        ],
    )];
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "the remote control setting read where remote::listening() is meant:\n{}",
        wrong.join("\n")
    );
}

/// The slideshow never changes the order of the file list: no function of viewer/slideshow.rs
/// reaches, however deep, a function that puts the list in an order (`REORDERS`). The list is
/// always in the order its listing gives it, and the slideshow keeps its own state by the
/// images' names: the round, the history and the images it picks next. Before, the slideshow
/// put a random order, or the order it played, into the list itself, and merged every listing
/// into that order, through parts, whole lists, R, Home, End, the end of a round and the sort.
/// Four rounds of audits found images lost or shown twice in that merge.
#[test]
fn the_slideshow_never_reorders_the_list() {
    const REORDERS: &[(&str, &str)] = &[
        ("model/folder.rs", "replace_files"),
        ("model/folder.rs", "take_listing"),
        ("model/folder.rs", "take_listed_files"),
        ("model/list.rs", "replacing"),
        ("model/list.rs", "set_files"),
        ("model/list.rs", "rename"),
        ("model/list.rs", "take_order_of"),
        ("model/listing.rs", "sort_by_names"),
        ("model/listing.rs", "sorted"),
        ("model/listing.rs", "merged"),
        ("model/listing.rs", "in_step"),
    ];
    let sources = rust_sources();
    let graph = CallGraph::new(&sources);
    let calls: Vec<Vec<Call>> = graph.functions.iter().map(|f| graph.calls_of(f)).collect();
    let reorders =
        |f: &Function| (REORDERS.iter()).any(|(file, name)| f.file == *file && f.name == *name);
    // A function of the list renamed or gone would leave nothing to find (#287).
    let mut wrong: Vec<String> = (REORDERS.iter())
        .filter(|(file, name)| {
            !graph
                .functions
                .iter()
                .any(|f| f.file == *file && f.name == *name)
        })
        .map(|(file, name)| format!("{file}: no fn {name} in REORDERS"))
        .collect();
    for (start, f) in graph.functions.iter().enumerate() {
        if f.file != "viewer/slideshow.rs" {
            continue;
        }
        // The functions it reaches, each with the way there.
        let mut way: std::collections::HashMap<usize, String> = [(start, f.name.clone())].into();
        let mut next = vec![start];
        while let Some(g) = next.pop() {
            for call in &calls[g] {
                let Some(callee) = call.callee else {
                    continue;
                };
                if way.contains_key(&callee) {
                    continue;
                }
                let through = format!("{} → {}", way[&g], graph.functions[callee].name);
                if reorders(&graph.functions[callee]) {
                    wrong.push(through.clone());
                }
                way.insert(callee, through);
                next.push(callee);
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the slideshow reaches a function that orders the list:\n{}",
        wrong.join("\n")
    );
}

/// A round of the slideshow begins in one place, `Slideshow::begin_round`, which every way a
/// round begins calls: the start, the end of a round with Repeat, and Home while it runs. Its
/// round, the names shown in it, is cleared nowhere else.
#[test]
fn a_round_begins_in_one_place() {
    let wrong = outside_their_homes(&[("round.clear(", &[("viewer/slideshow.rs", "begin_round")])]);
    assert!(
        wrong.is_empty(),
        "a round begun outside Slideshow::begin_round:\n{}",
        wrong.join("\n")
    );
}

/// The slideshow's plan (the images planned, the pool and whether a pick found none) is made
/// in one place, `Slideshow::make_plan`, which makes it again whenever what it was made from
/// differs: the list's version, the search's, the image shown, the order and the round. Its
/// fields are emptied and what it was made from is written nowhere else, so no change can reach
/// the slideshow only through a caller that makes the plan again. Before, the plan was made
/// again at a few callers, and an image clicked during a slideshow or a search changed during
/// one left the old plan in place, so the slideshow went back to where it was or showed images
/// that the search hid.
#[test]
fn the_slideshows_plan_is_made_in_one_place() {
    let home: &[(&str, &str)] = &[("viewer/slideshow.rs", "make_plan")];
    let mut wrong = outside_their_homes(&[
        ("made_from =", home),
        ("pool.clear(", home),
        ("found_none = false", home),
        ("forget_order(", &[]),
    ]);
    // `make_plan` empties the images planned with `retain`, which `note_on_screen` also calls to
    // take an image shown out of the plan, so only a `clear` is watched, which no code makes.
    wrong.extend(spellings_outside_their_homes(&[("planned.clear(", home)]));
    assert!(
        wrong.is_empty(),
        "the slideshow's plan made outside Slideshow::make_plan:\n{}",
        wrong.join("\n")
    );
}

/// A scroll area is given its offset in one place, `file_list::scrolled_within`, which keeps
/// the offset within the content. egui takes an offset past the end for an overscroll that a
/// finger dragged, and springs it back over about a second, asking for every frame at once.
/// Before, the file list, the folder tree and Pan view each set the offset by themselves, and
/// a slideshow that showed one of the file list's last rows drew as fast as the window could
/// until the list stood still.
#[test]
fn scroll_offsets_stay_within_the_content() {
    let wrong =
        outside_their_homes(&[("scroll_offset(", &[("ui/file_list.rs", "scrolled_within")])]);
    assert!(
        wrong.is_empty(),
        "a scroll area given its offset outside file_list::scrolled_within:\n{}",
        wrong.join("\n")
    );
}

/// Every listing of a tree sends its images in parts as they are found: each function of
/// `Listing` that reads a tree (`listing::list_tree` or `walk_tree`) sends parts
/// (`Listing::send_part`), so
/// the list grows while the tree is read, whatever kind of listing it is. Before, the listing of
/// several folders read their trees whole, and a slideshow started on them with `--slideshow`
/// waited for every folder of them, minutes on a share, before its first slide.
#[test]
fn every_listing_of_a_tree_sends_parts() {
    let sources = rust_sources();
    let graph = CallGraph::new(&sources);
    let calls_a = |calls: &[Call], name: &str| {
        (calls.iter()).any(|call| call.callee.is_some_and(|c| graph.functions[c].name == name))
    };
    let (mut trees, mut wrong) = (0, Vec::new());
    for f in &graph.functions {
        if f.file != "model/folder.rs" || f.owner.as_deref() != Some("Listing") {
            continue;
        }
        let calls = graph.calls_of(f);
        if calls_a(&calls, "list_tree") || calls_a(&calls, "walk_tree") {
            trees += 1;
            if !calls_a(&calls, "send_part") {
                wrong.push(f.name.clone());
            }
        }
    }
    assert!(trees >= 2, "the listings of a tree are not found");
    assert!(
        wrong.is_empty(),
        "a listing of a tree that sends no parts: {}",
        wrong.join(", ")
    );
}

/// A notice is given only through `Notice::give`, which gives it a number of its own, so a
/// screen reader reads out a notice given again with the same text. Before, the screen reader's
/// code told a notice given again by its text's address, and the second of two notices given
/// within one frame often got the address of the first one back, so it was not read out.
#[test]
fn notices_are_given_through_their_setter() {
    let mut wrong = outside_their_homes(&[(".notice =", &[])]);
    for (file, text) in rust_sources() {
        let lines = notices_borrowed_in(&text).into_iter();
        wrong.extend(lines.map(|line| format!("{file}:{line} (&mut ….notice)")));
    }
    assert!(
        wrong.is_empty(),
        "give a notice with notice.give(…) or notice.give_error(…), or take it away with \
         notice.clear():\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines of `text` outside the tests that borrow a notice mutably (`&mut
/// app.notice`, `&mut self.notice`), by which `std::mem::take` or `replace` could change it
/// without `Notice::give`. Before, only `&mut self.notice` was found.
fn notices_borrowed_in(text: &str) -> Vec<usize> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let borrows = |line: &str| {
        (line.match_indices("&mut ")).any(|(at, borrow)| {
            let rest = &line[at + borrow.len()..];
            let path = &rest[..rest
                .find(|c: char| !is_word_char(c) && c != '.')
                .unwrap_or(rest.len())];
            path.ends_with(".notice")
        })
    };
    (lines[..end].iter().enumerate())
        .filter(|(_, line)| borrows(line))
        .map(|(i, _)| i + 1)
        .collect()
}

/// The check above finds a notice borrowed mutably by any path, and leaves another field
/// whose name only starts with it, a notice borrowed to read, and the tests.
/// Risk: a notice changed by any other path passes the check above.
#[test]
fn finds_a_notice_borrowed_mutably() {
    let text = "fn a() {\n    std::mem::take(&mut app.notice);\n    \
        f(&mut self.notice);\n    g(&mut self.notice_sender);\n    h(&self.notice);\n}\n\
        #[cfg(test)]\nmod tests {\n    fn t() {\n        f(&mut app.notice);\n    }\n}\n";
    assert_eq!(notices_borrowed_in(text), [2, 3]);
}

/// A text that tells of something that went wrong or was refused is given as an error
/// (`give_error`, `send_error`, `Told::Error` or `Told::FailedWrite`), never as an ordinary
/// notice (`give`, `send` or `Told::Notice`), which is drawn blue, is not kept until drawn and
/// counts as no failed write. Print's "Not saved over an image" and "No image could be read"
/// and the log of a Move that could not be saved were sent as ordinary notices. A function
/// that words a failure for a notice returns a `Failure` (view.rs), which only the setters of
/// errors take, so the compiler holds those. This check finds what the type cannot hold, a
/// failure that is still a plain text, by its words: in the call, in a `let` a few lines
/// above it, or in a function that returns it as a `String`.
#[test]
fn errors_are_not_given_as_ordinary_notices() {
    let sources: Vec<(String, String)> = (rust_sources().into_iter())
        .filter(|(file, _)| file != "support/source_rules.rs")
        .collect();
    let wording = functions_wording_errors(&sources);
    let wrong: Vec<String> = (sources.iter())
        .flat_map(|(file, text)| errors_as_ordinary_notices(file, text, &wording))
        .collect();
    assert!(
        wrong.is_empty(),
        "give a text of something that went wrong with give_error, send_error, Told::Error or \
         Told::FailedWrite:\n{}",
        wrong.join("\n")
    );
}

/// The check above finds an error's text in the call, in a `let` above it and in a function
/// that returns it, and passes over an error given as one.
#[test]
fn finds_an_error_given_as_an_ordinary_notice() {
    let text = "fn a() {\n    let text = tr(\"Not saved over it\");\n    \
        return Some(Told::Notice(text.into()));\n}\nfn b() {\n    \
        notice.give(tf!(\"Could not open {name}\", name));\n    \
        notice.give_error(tr(\"Could not open it\"));\n    tx.send(gone(p));\n}\n\
        fn gone(p: &Path) -> String {\n    tf!(\"{p} failed\", p)\n}\n";
    let sources = [("x.rs".to_owned(), text.to_owned())];
    let wording = functions_wording_errors(&sources);
    assert_eq!(wording, ["gone"]);
    let found = errors_as_ordinary_notices("x.rs", text, &wording);
    assert_eq!(found, ["x.rs:3", "x.rs:6", "x.rs:8"]);
}

/// Returns where `text`, the source of `file`, gives an ordinary notice a text of something
/// that went wrong (`error_texts`): in the call, through a name that a `let` gave it a few
/// lines above, or through a function of `wording`, which return such a text.
fn errors_as_ordinary_notices(file: &str, text: &str, wording: &[String]) -> Vec<String> {
    let text = text
        .split("#[cfg(test)]\nmod tests")
        .next()
        .unwrap_or_default();
    let mut out = Vec::new();
    for call in [".give(", ".send(", "Told::Notice("] {
        for (at, _) in text.match_indices(call) {
            let from = at + call.len();
            let argument = text[from..call_end(text, from)].trim_start();
            let name: String = (argument.chars())
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let recent: Vec<&str> = text[..at].lines().rev().take(12).collect();
            let named = recent.iter().any(|line| {
                let statement = line.trim_start();
                statement.starts_with(&format!("let {name} = ")) && !error_texts(line).is_empty()
            });
            let is_function = argument[name.len()..].starts_with('(') && wording.contains(&name);
            if !error_texts(argument).is_empty() || (!name.is_empty() && named) || is_function {
                out.push(format!("{file}:{}", text[..at].lines().count()));
            }
        }
    }
    out.sort();
    out
}

/// Returns the names of the functions in `sources` that return a `String` with a text of
/// something that went wrong (`error_texts`).
fn functions_wording_errors(sources: &[(String, String)]) -> Vec<String> {
    let mut names = Vec::new();
    for (_, text) in sources {
        for (at, _) in text.match_indices("fn ") {
            let rest = &text[at + 3..];
            let Some(open) = rest.find('{') else {
                continue;
            };
            let from = at + 3 + open + 1;
            let body = &text[from..call_end(text, from)];
            if rest[..open].trim_end().ends_with("-> String") && !error_texts(body).is_empty() {
                let name = rest.split(['(', '<']).next().unwrap_or_default();
                names.push(name.trim().to_owned());
            }
        }
    }
    names
}

/// Returns the texts of the `tr("…")` and `tf!("…")` in `code` that tell of something that went
/// wrong or was refused, by their `ERROR_WORDS`.
fn error_texts(code: &str) -> Vec<&str> {
    // The words by which a text tells of something that went wrong or was refused.
    const ERROR_WORDS: [&str; 6] = [
        "could not",
        "cannot",
        "failed",
        "not saved",
        "nothing printed",
        "refused",
    ];
    let mut out = Vec::new();
    for call in ["tr(", "tf!("] {
        for (at, _) in code.match_indices(call) {
            let named = code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            let Some(rest) = code[at + call.len()..].trim_start().strip_prefix('"') else {
                continue;
            };
            let mut escaped = false;
            let end = (rest.char_indices())
                .find(|&(_, c)| {
                    let ends = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    ends
                })
                .map_or(rest.len(), |(i, _)| i);
            let words = rest[..end].to_lowercase();
            if !named && ERROR_WORDS.iter().any(|w| words.contains(w)) {
                out.push(&rest[..end]);
            }
        }
    }
    out
}

/// Returns where the call or block whose inside starts at `from` in `text` ends, at its closing
/// bracket, passing over string literals. Returns the text's end when it does not close.
fn call_end(text: &str, from: usize) -> usize {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for (i, c) in text[from..].char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            _ if in_string => {}
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return from + i,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

/// A Close is sent only by `ask_to_close`, and the answers that tell of a failed write (the
/// save error, the notices channel and the turns saved) are taken only in `take_saves`, which
/// `guard_close` calls before it lets a close through. A close that
/// waited for keywords to be written closed the window in the pass that took their failure, so
/// the user never saw that the keywords were lost. A Close sent from another place, or a failed
/// write taken in another place, could skip that again.
///
/// A failure must also reach the window as a failed write, not as a plain notice, which a
/// close does not wait for. Work in `run_in_background` answers with a `Told`, so it says which
/// its answer is, and a function that hands work to a writer thread holds no `notice_sender`,
/// so the writer tells a failure through `save_failed`. A function that starts a job or other
/// writing work hands its `notice_sender` only to `threads::told_work`. A crop, Save As, an
/// Undo and Rename Collection sent their failures as plain notices, and so did Print to File
/// and Copy for Sharing, and a close that waited closed over them.
#[test]
fn a_close_takes_the_failed_writes_first() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[
        (
            "ViewportCommand::Close",
            &[("ui/window.rs", "ask_to_close")],
        ),
        ("take_save_error(", &[("ui/workers.rs", "take_saves")]),
        ("take_lock_warnings(", &[("ui/workers.rs", "take_saves")]),
        ("take_saved(", &[("ui/workers.rs", "take_saves")]),
        ("self.notices.", &[("ui/workers.rs", "take_saves")]),
    ];
    let mut wrong = outside_their_homes(HOMES);
    for (file, text) in rust_sources() {
        wrong.extend(notices_beside_writers(&file, &text));
    }
    assert!(
        wrong.is_empty(),
        "send a Close with ask_to_close, take a failed write in take_saves, and tell a writer \
         thread's failure with save_failed:\n{}",
        wrong.join("\n")
    );
    let file_ops = include_str!("../files/file_ops.rs");
    assert!(file_ops.contains("work: impl FnOnce() -> Option<Told> + Send + 'static,"));
}

/// The check above finds a function that hands work to a writer thread and holds a
/// `notice_sender` too, as Rename Collection did.
#[test]
fn finds_a_notice_sender_beside_a_writer() {
    let text = "impl A {\n    fn a(&self) {\n        let n = self.notice_sender.clone();\n        \
        write_later_in_user_folders(move || drop(n.send(e)));\n    }\n    fn b(&self) {\n        \
        write_later(move || save_failed(e));\n    }\n    fn c(&self) {\n        \
        let n = self.notice_sender.clone();\n    }\n}\n";
    assert_eq!(notices_beside_writers("x.rs", text), ["x.rs: a"]);
}

/// Returns the functions in `text`, the source of `file`, that hand work to a writer thread
/// (`write_later` or `write_later_in_user_folders`) or start writing work (`WRITING_WORK`), and
/// also hold a `notice_sender` that is not handed to `told_work`, by which that work could send
/// a failure as a plain notice.
fn notices_beside_writers(file: &str, text: &str) -> Vec<String> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let (mut function, mut writes, mut notices) = (String::new(), false, false);
    let mut wrong = Vec::new();
    // A last line that starts no function ends the last one, so it is checked too.
    let last = "fn end".to_owned();
    for line in lines[..end].iter().chain([&last]) {
        if let Some(name) = function_name(line) {
            if writes && notices {
                wrong.push(format!("{file}: {function}"));
            }
            (function, writes, notices) = (name.to_owned(), false, false);
        }
        writes |= mentions(line, "write_later(") || mentions(line, "write_later_in_user_folders(");
        // A function that starts a job or work that counts as writing hands its sender only to
        // `told_work`, so the work tells through a `Told`, which says whether it is a failure.
        writes |= WRITING_WORK.iter().any(|w| line.contains(w));
        // `threads::spawn_told` hands it on to `told_work`.
        let to_told_work = line.contains("told_work(") || line.contains("spawn_told(");
        notices |= line.contains("notice_sender") && !to_told_work;
    }
    wrong
}

/// A thread that writes, one that holds a job, the count of writing or an Undo on the way, runs
/// its work through `threads::told_work`, which catches a panic and tells it as a failed write,
/// and keeps the count of writing until it has told. Delete, Copy and Move, Rename Many, Copy for
/// Sharing and Print ran in threads of their own, and a panic in one ended it with nothing told:
/// no report, no Undo, and a close that waited for it went ahead. A writer's `Took::Gone` then
/// needs nothing more, as the thread told its end itself.
#[test]
fn writing_threads_tell_what_they_did() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        wrong.extend(untold_writing_threads(&file, &text));
    }
    assert!(
        wrong.is_empty(),
        "run a thread that writes through run_in_background or threads::told_work:\n{}",
        wrong.join("\n")
    );
}

/// The checks above find a thread that holds a job and tells nothing, and a function with a job
/// that holds a `notice_sender`, and leave a thread that reads alone.
#[test]
fn finds_a_writing_thread_that_tells_nothing() {
    // Through `app`, not `self`, so the file operations' contract does not take these for
    // operations of its own.
    let text = "impl A {\n    fn a(app: &App) {\n        let job = app.start_job(x);\n        \
        std::thread::spawn(move || drop(job));\n    }\n    fn b(app: &App) {\n        \
        let w = app.start_job_of(x);\n        \
        std::thread::spawn(told_work(app.notice_sender.clone(), c, w, work));\n    }\n    \
        fn c(app: &App) {\n        std::thread::spawn(move || read());\n    }\n    \
        fn d(app: &App) {\n        let n = app.notice_sender.clone();\n        \
        app.run_in_background(ctx, Vec::new(), move || drop(n.send(e)));\n    }\n    \
        fn e(app: &App) {\n        let tx = app.notice_sender.clone();\n        \
        app.write_sidecars(ctx, a, f, move |p, _| drop(tx.send(e)), r);\n    }\n}\n";
    assert_eq!(untold_writing_threads("x.rs", text), ["x.rs: a"]);
    assert_eq!(notices_beside_writers("x.rs", text), ["x.rs: d", "x.rs: e"]);
}

/// The check above finds a writing thread in each way one is started, and judges each thread
/// by its own call: a thread through `told_work` does not let another of its function pass.
/// Before, only `thread::spawn(` was looked at, and on its own line.
#[test]
fn finds_every_writing_thread_that_tells_nothing() {
    let text = "impl A {\n    fn a(app: &App) {\n        let job = app.start_job(x);\n        \
        std::thread::Builder::new()\n            .name(n)\n            .spawn(move || drop(job));\n    \
        }\n    fn b(app: &App) {\n        let job = app.start_job(x);\n        \
        spawn(move || drop(job));\n    }\n    fn c(app: &App) {\n        \
        let w = app.start_job_of(x);\n        \
        std::thread::spawn(told_work(app.notice_sender.clone(), c, w, work));\n        \
        std::thread::spawn(move || drop(other));\n    }\n    fn d(app: &App) {\n        \
        let w = app.start_job_of(x);\n        std::thread::spawn(\n            \
        told_work(app.notice_sender.clone(), c, w, work),\n        );\n    }\n}\n";
    assert_eq!(
        untold_writing_threads("x.rs", text),
        ["x.rs: a", "x.rs: b", "x.rs: c"]
    );
}

/// The check above finds a job moved into a thread of `threads::spawn`, which tells nothing of
/// a panic, and passes one started with `threads::spawn_told`, which runs through `told_work`.
#[test]
fn finds_a_writing_thread_started_through_threads_spawn() {
    let text = "impl A {\n    fn a(app: &App) {\n        let job = app.start_job(x);\n        \
        threads::spawn(Busy::Pointer(w, ctx), move || drop(job));\n    }\n    \
        fn b(app: &App) {\n        let w = app.start_job_of(x);\n        \
        threads::spawn_told(app.notice_sender.clone(), c, w, work);\n    }\n}\n";
    assert_eq!(untold_writing_threads("x.rs", text), ["x.rs: a"]);
}

/// Returns the functions in `text`, the source of `file`, that start writing work
/// (`WRITING_WORK`) and start a thread (`thread_start`) that does not run through `told_work`.
fn untold_writing_threads(file: &str, text: &str) -> Vec<String> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let (mut function, mut writes, mut untold) = (String::new(), false, false);
    let mut scopes = Vec::new();
    let mut wrong = Vec::new();
    // A last line that starts no function ends the last one, so it is checked too.
    let last = "fn end".to_owned();
    for (i, line) in lines[..end].iter().chain([&last]).enumerate() {
        if let Some(name) = function_name(line) {
            if writes && untold {
                wrong.push(format!("{file}: {function}"));
            }
            (function, writes, untold) = (name.to_owned(), false, false);
            scopes.clear();
        }
        scopes.extend(scope_names(line));
        writes |= WRITING_WORK.iter().any(|w| line.contains(w));
        // Each thread is judged by its own call, wherever its work is written.
        if let Some(at) = thread_start(line, &scopes) {
            untold |= !call_text(&lines[..end], i, at).0.contains("told_work(");
        }
    }
    wrong
}

/// A setting that has a setter (an App `set_…` method, or a View action's `toggle_setting`) is
/// changed only through that setter, in every file, so each place that changes it does what
/// the menu does besides. Preferences wrote the names under the thumbnails directly and skipped
/// the scroll to the shown image, and Keywords and Comment turned the info panel on the same way.
/// Each setting has one setter, and a setter writes no other's setting, as it would skip what
/// that one does.
#[test]
fn settings_change_through_their_setters() {
    let sources = rust_sources();
    // Each setting that has a setter, with the file and the name of every setter that writes it.
    let mut setters: std::collections::HashMap<String, Vec<(&str, String)>> = Default::default();
    for (file, text) in &sources {
        for (function, _, field) in config_writes(text) {
            // A on a stepped animation plays it on and leaves the setting, which a checkbox in
            // Preferences must not.
            let toggle = function == "toggle_setting" && field != "animate";
            if field == ALL_SETTINGS || !function.starts_with("set_") && !toggle {
                continue;
            }
            let theirs = setters.entry(field).or_default();
            let setter = (file.as_str(), function);
            if !theirs.contains(&setter) {
                theirs.push(setter);
            }
        }
    }
    for name in [
        "thumbnail_size",
        "grid_names",
        "thumbnails",
        "icon_grid",
        "include_subfolders",
        "info_panel",
    ] {
        assert!(setters.contains_key(name), "{name} has no setter found");
    }
    // One setter to a setting, so a new `set_…` that writes another's setting is seen too.
    let mut shared: Vec<String> = (setters.iter())
        .filter(|(_, s)| s.len() > 1)
        .map(|(field, s)| format!("{field}: {s:?}"))
        .collect();
    shared.sort();
    assert!(
        shared.is_empty(),
        "settings written by more than one setter:\n{}",
        shared.join("\n")
    );
    // Two places write a setting on purpose. A folder opened with its subfolders is listed with
    // them, where the setter would first list the folder before it again. Compare shows one
    // pane, where `set_layout` would turn Compare off.
    const MEANT: &[(&str, &str)] = &[
        ("ui/dialogs.rs", "receive_picked"),
        ("viewer/view.rs", "toggle_compare"),
    ];
    let mut wrong = Vec::new();
    // The settings file's own reader fills the fields it reads.
    for (file, text) in sources.iter().filter(|(f, _)| f != "files/config.rs") {
        for (function, line, field) in config_writes(text) {
            // The settings handed on whole can be changed in any way, past every setter.
            if field == ALL_SETTINGS {
                wrong.push(format!("{file}:{line} (all, in {function})"));
                continue;
            }
            let Some(theirs) = setters.get(&field) else {
                continue;
            };
            let own = theirs.contains(&(file.as_str(), function.clone()));
            if !own && !MEANT.contains(&(file.as_str(), function.as_str())) {
                wrong.push(format!("{file}:{line} ({field} in {function})"));
            }
        }
    }
    // The settings replaced all at once skip every setter.
    for (file, text) in sources.iter().filter(|(f, _)| f != "files/config.rs") {
        wrong.extend((whole_config_writes(text).iter()).map(|line| format!("{file}:{line} (all)")));
    }
    assert!(
        wrong.is_empty(),
        "set through their setters instead:\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines of `text` outside the tests that replace every setting at once:
/// `self.config` assigned, or given to `mem::replace`, `swap` or `take`.
fn whole_config_writes(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    // A call that rustfmt broke over lines is read whole (`statements`), as a `mem::replace`
    // with `&mut self.config` on a line of its own passed before (#165).
    for (i, line) in statements(text) {
        let line = &line;
        let assigned = (line.match_indices("self.config")).any(|(at, name)| {
            let after = line[at + name.len()..].trim_start();
            after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
        });
        let swapped = [
            "replace(&mut self.config",
            "swap(&mut self.config",
            "take(&mut self.config",
        ]
        .iter()
        .any(|t| line.contains(t));
        if assigned || swapped {
            found.push(i + 1);
        }
    }
    found
}

/// The check above finds the settings assigned or swapped all at once, and leaves one setting
/// written, a comparison and a binding.
#[test]
fn finds_every_setting_replaced_at_once() {
    let text = "fn a(&mut self) {\n    self.config = edited;\n    \
        *self.config = edited;\n    std::mem::swap(&mut self.config, &mut other);\n    \
        self.config.thumbnails = true;\n    if self.config == old {}\n    \
        let c = &mut self.config;\n    let old = std::mem::replace(\n        \
        &mut self.config,\n        edited,\n    );\n}\n";
    assert_eq!(whole_config_writes(text), [2, 3, 4, 8]);
}

/// Every setting of `config!` has a control in Preferences, so a user can find it there, or is
/// listed here with the place that changes it instead. A setting counts as having a control
/// when Preferences' drawing code gives it to a call, as a control is drawn (`gives_to_a_call`),
/// not when it is only read, in a condition or in the tests.
#[test]
fn every_setting_has_a_control_in_preferences() {
    const ELSEWHERE: &[(&str, &str)] = &[
        ("layout", "View → Layout"),
        ("slideshow_one_image_at_a_time", "View → Layout"),
        ("layout_names", "View → Layout"),
        ("fit_mode", "View → Zoom"),
        ("view_filter", "View → Filter"),
        ("sort_manager", "View → Sort Manager"),
        ("sort_move", "the sort manager's Copy and Move"),
        ("sort", "the status bar's sort menu"),
        ("sort_ascending", "the status bar's sort menu"),
        ("sort_case_sensitive", "the status bar's sort menu"),
        ("list_images", "the status bar's Types menu"),
        ("list_raw", "the status bar's Types menu"),
        ("show_hidden", "View → Show Hidden Files"),
        ("search_case_sensitive", "the search field's Case box"),
        ("projector_pointer", "Window → Projector"),
        ("lightroom_keywords", "the Import Lightroom Catalog dialog"),
        ("print_printer", "the print dialog"),
        ("print_paper", "the print dialog"),
        ("print_orientation", "the print dialog"),
        ("print_caption", "the print dialog"),
        ("print_caption_template", "the print dialog"),
        ("print_per_page", "the print dialog"),
        ("print_margin", "the print dialog"),
        ("print_scale", "the print dialog"),
        ("print_fill", "the print dialog"),
        ("print_header", "the print dialog"),
        ("print_footer", "the print dialog"),
        ("print_two_sided", "the print dialog"),
    ];
    let preferences = code_lines(&source("ui/preferences.rs")).join("\n");
    let drawing = preferences.split("#[cfg(test)]").next().unwrap_or_default();
    let has_control = |name: &str| gives_to_a_call(drawing, name);
    let text = crate::files::config::Config::default().to_text();
    let settings: Vec<&str> = (text.lines())
        .filter_map(|line| Some(line.split_once('=')?.0))
        .collect();
    let without: Vec<&&str> = (settings.iter())
        .filter(|name| !has_control(name) && !ELSEWHERE.iter().any(|(n, _)| n == *name))
        .collect();
    assert!(without.is_empty(), "no control in Preferences: {without:?}");
    let listed_wrongly: Vec<&str> = (ELSEWHERE.iter())
        .map(|(name, _)| *name)
        .filter(|name| !settings.contains(name) || has_control(name))
        .collect();
    assert!(
        listed_wrongly.is_empty(),
        "not to be listed: {listed_wrongly:?}"
    );
}

/// Whether `code` gives the field `name` to a call, as Preferences gives a setting to the
/// control that changes it: `.name` inside a call's brackets, or read into a local by `let`
/// that a call in the same block then takes. A field only read in a condition is not given.
fn gives_to_a_call(code: &str, name: &str) -> bool {
    let field = format!(".{name}");
    (code.match_indices(&field)).any(|(at, _)| {
        let after = &code[at + field.len()..];
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            return false;
        }
        if innermost_bracket(&code[..at]) == Some('(') {
            return true;
        }
        let line = &code[code[..at].rfind('\n').map_or(0, |i| i + 1)..at];
        let local = (line.trim_start().strip_prefix("let ")).and_then(|rest| {
            rest.trim_start_matches("mut ")
                .split([' ', ':', '='])
                .next()
        });
        local.is_some_and(|local| !local.is_empty() && a_call_takes(after, local))
    })
}

/// Returns the bracket that is still open at the end of `code`: '(' inside a call's
/// arguments, '{' in a block, or `None` outside every bracket.
fn innermost_bracket(code: &str) -> Option<char> {
    let mut open = Vec::new();
    for c in code.chars() {
        match c {
            '(' | '[' | '{' => open.push(c),
            ')' | ']' | '}' => {
                open.pop();
            }
            _ => {}
        }
    }
    open.pop()
}

/// Whether a call takes the word `local` in `code` before the block that `code` starts in ends.
fn a_call_takes(code: &str, local: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut open = Vec::new();
    for (at, c) in code.char_indices() {
        match c {
            '(' | '[' | '{' => open.push(c),
            ')' | ']' | '}' if open.pop().is_none() => return false,
            _ if open.last() == Some(&'(')
                && code[at..].starts_with(local)
                && !code[..at].ends_with(is_word)
                && !code[at + local.len()..].starts_with(is_word) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The Preferences rule counts a setting given to a control, also through a local, and not one
/// only read in a condition, as `.name` anywhere in the file once did.
#[test]
fn a_setting_counts_as_a_control_only_when_a_call_takes_it() {
    let code = "fn draw(&mut self) {\n    if self.config.only_read {\n        x();\n    }\n    \
         changed |= checkbox(ui, &mut c.given, t).changed();\n    \
         let on = self.config.through;\n    self.toggle_box(ui, on, Action::A, t);\n    \
         let unused = self.config.read_into;\n    if unused {\n        y();\n    }\n}\n";
    assert!(!gives_to_a_call(code, "only_read"));
    assert!(gives_to_a_call(code, "given"));
    assert!(gives_to_a_call(code, "through"));
    assert!(!gives_to_a_call(code, "read_into"));
    assert!(!gives_to_a_call(code, "giv"));
}

/// The setter test sees a setting written in each spelling that `config_writes` names: assigned,
/// added to, or taken as `&mut`, also through `&mut self.config` bound to any name, but not
/// compared or read. It reads a statement whole, also where rustfmt broke it over lines, and
/// follows the settings into a function or closure that takes them as `&mut Config`.
#[test]
fn a_setting_is_seen_written_in_each_spelling_it_knows() {
    let code = "fn set_a(&mut self) {\n    if on {\n        x();\n    }\n    self.config.a = 1;\n}\n\
         fn b(&mut self) {\n    let mut cfg = &mut self.config;\n    cfg.b += \"}\";\n    \
         cfg.d == 2;\n    let f = &mut cfg.f;\n    x.g = 3;\n    self.config.h -= 1;\n}\n";
    let found = config_writes(code);
    let found: Vec<_> = found
        .iter()
        .map(|(f, l, s)| (f.as_str(), *l, s.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("set_a", 5, "a"),
            ("b", 9, "b"),
            ("b", 11, "f"),
            ("b", 13, "h")
        ]
    );
    // The spellings that slipped through before: a tuple of places, a part of a setting, a
    // method that changes it, also on a chain that rustfmt broke over lines, and a pattern
    // bound to the settings. A read through a part or a method is no write.
    let code = "fn c(&mut self) {\n    (self.config.i, self.config.j) = (1, 2);\n    \
         self.config.k.0 = 3;\n    self.config.l[0] = 4;\n    self.config.m.push(5);\n    \
         self.config\n        .n\n        .0\n        .retain(|x| x > 0);\n    \
         self.config.o.clone_from(&p);\n    let Config { q, ref mut r, .. } = &mut self.config;\n    \
         let s = self.config.s.0.len();\n    if self.config.t.contains(&u) {}\n    \
         (a, b) = (self.config.v, 1);\n}\n";
    let found = config_writes(code);
    let found: Vec<_> = found
        .iter()
        .map(|(f, l, s)| (f.as_str(), *l, s.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("c", 2, "i"),
            ("c", 2, "j"),
            ("c", 3, "k"),
            ("c", 4, "l"),
            ("c", 5, "m"),
            ("c", 6, "n"),
            ("c", 10, "o"),
            ("c", 11, "q"),
            ("c", 11, "r"),
        ]
    );
    // The forms that rustfmt writes once a line is long, which slipped through before: a tuple
    // of places and a pattern broken over lines, and arguments broken inside their brackets.
    // A function or closure handed the settings writes them through its parameter, and
    // `Config::set` writes any setting. A closure's body is read as statements of its own.
    let code = "fn d(&mut self) {\n    (\n        self.config.w,\n        self.config.x,\n    ) = (a, b);\n    \
         let Config {\n        y,\n        ..\n    } = &mut self.config;\n    \
         call(\n        1,\n        &mut self.config.z,\n    );\n    \
         change(&mut self.config);\n    self.config.set(\"a\", \"b\");\n    \
         let c = &mut self.config;\n    change(1, c);\n    c.thumbnails.len();\n    \
         ui.horizontal(|ui| {\n        let e = &mut self.config;\n        e.aa = 1;\n    });\n    \
         self.config.bb.sort_unstable_by(f);\n    (c.cc).len();\n    \
         let g = |cf: &mut crate::files::config::Config| cf.ee = 2;\n}\n\
         fn fields(ui: &mut Ui, mut c: &mut Config, d: &Config) {\n    c.dd = 1;\n    d.ff = 1;\n}\n";
    let found = config_writes(code);
    let found: Vec<_> = found
        .iter()
        .map(|(f, l, s)| (f.as_str(), *l, s.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("d", 2, "w"),
            ("d", 2, "x"),
            ("d", 6, "y"),
            ("d", 10, "z"),
            ("d", 15, ALL_SETTINGS),
            ("d", 21, "aa"),
            ("d", 23, "bb"),
            ("d", 25, "ee"),
            ("fields", 28, "dd"),
        ]
    );
    // A parameter with a lifetime, the settings inside another type or given back, and a name
    // bound again from a name of the settings, which passed before (#165).
    let code = "fn e<'a>(c: &'a mut Config) {\n    c.gg = 1;\n}\n\
         fn f(c: Option<&mut Config>) {}\n\
         fn g(&mut self) -> &mut crate::files::config::Config {\n    &mut self.config\n}\n\
         fn h(&mut self) {\n    let c = &mut self.config;\n    let d = c;\n    d.hh = 2;\n    \
         let e = &mut *d;\n    e.ii = 3;\n}\n";
    let found = config_writes(code);
    let found: Vec<_> = found
        .iter()
        .map(|(f, l, s)| (f.as_str(), *l, s.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("e", 2, "gg"),
            ("f", 4, ALL_SETTINGS),
            ("g", 5, ALL_SETTINGS),
            ("h", 11, "hh"),
            ("h", 13, "ii"),
        ]
    );
}

/// Returns each place outside the tests in `text` where a setting is written, as the function,
/// the line's number and the setting. A setting is written when it is assigned (`=`, `+=` and
/// the like), also in a tuple of places, when one of its parts is (`.0 =`, `[i] =`), when a
/// method that changes it is called on it or on a part (`.push(`, `.retain(`, `.clone_from(`),
/// or when it is taken as `&mut`. It is found as `self.config.X`, through a name that the
/// function bound to `&mut self.config`, as a field of a pattern bound to it, and through a
/// parameter of type `&mut Config`, where a function or closure is handed the settings. A call
/// of `Config::set`, which can change any setting, is a write of `ALL_SETTINGS`. Each
/// statement is read whole, from its first line, also where rustfmt broke it over lines
/// (`statements`).
///
/// It does not see the settings handed whole to a closure whose parameter has no type written,
/// nor a setting written by a macro.
fn config_writes(text: &str) -> Vec<(String, usize, String)> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut function = String::new();
    let mut prefixes = Vec::new();
    let mut writes = Vec::new();
    for (i, line) in &statements(text) {
        // A top-level line starts a new item, so its bindings end there.
        if line.starts_with(|c: char| c.is_alphabetic()) {
            function.clear();
            prefixes = vec!["self.config.".to_owned()];
        }
        if let Some(name) = function_name(line) {
            function = name.to_owned();
            prefixes = vec!["self.config.".to_owned()];
        }
        let bound = line.trim().strip_prefix("let ");
        if let Some(rest) = bound.and_then(|r| r.strip_suffix("= &mut self.config;")) {
            let rest = rest.strip_prefix("mut ").unwrap_or(rest);
            match rest.split_once('{') {
                // A pattern, as `Config { thumbnails, .. }`, writes each field it binds.
                Some((_, fields)) => {
                    for field in fields.split([',', '}']) {
                        let field = field.trim().trim_start_matches("ref ");
                        let field = field.trim_start_matches("mut ");
                        let name: String = field.chars().take_while(|&c| ident(c)).collect();
                        if !name.is_empty() {
                            writes.push((function.clone(), i + 1, name));
                        }
                    }
                }
                None => {
                    let name: String = rest.chars().take_while(|&c| ident(c)).collect();
                    prefixes.push(format!("{name}."));
                }
            }
        }
        prefixes.extend(name_bound_again(line, &prefixes));
        // A parameter of a function or closure that is handed the settings is the settings
        // too, so what a function writes through it is seen in that function. One handed them
        // inside another type, or a function that gives them back, hands them on whole.
        prefixes.extend(config_parameters(line).map(|name| format!("{name}.")));
        if config_inside_another_type(line) {
            writes.push((function.clone(), i + 1, ALL_SETTINGS.to_owned()));
        }
        for prefix in &prefixes {
            for (at, _) in line.match_indices(prefix.as_str()) {
                if line[..at].ends_with(|c: char| ident(c) || c == '.') {
                    continue;
                }
                let rest = &line[at + prefix.len()..];
                let name: String = rest.chars().take_while(|&c| ident(c)).collect();
                let after = parts_passed_over(&rest[name.len()..]).trim_start();
                let method: String = (after.strip_prefix('.').unwrap_or_default().chars())
                    .take_while(|&c| ident(c))
                    .collect();
                let changes = CHANGING_METHODS.contains(&method.as_str())
                    && after[1 + method.len()..].starts_with('(');
                // `Config::set` changes the setting its key names, any of them.
                if name == "set" && after.starts_with('(') {
                    writes.push((function.clone(), i + 1, ALL_SETTINGS.to_owned()));
                    continue;
                }
                let written = is_assignment(after)
                    || changes
                    || line[..at].ends_with("&mut ")
                    || in_assigned_tuple(line, at);
                if !name.is_empty() && written {
                    writes.push((function.clone(), i + 1, name));
                }
            }
        }
    }
    writes
}

/// Returns the statements of `text` outside the tests, each with the index of its first line,
/// as the code of its lines joined. A line goes on the statement before it when it starts with
/// `.` (a chain of calls that rustfmt broke), when that statement left a bracket open (its
/// arguments, or a tuple of places, broken inside the brackets), and when it is a `let` that
/// has not yet come to its `=` (a pattern broken over lines). A statement ends at a line that
/// opens a block, so the code in a closure's body or an `if` is read as statements of its own.
fn statements(text: &str) -> Vec<(usize, String)> {
    let lines = code_lines(text);
    let mut joined: Vec<(usize, String)> = Vec::new();
    let mut open = 0i32;
    for (i, line) in lines[..tests_start(&lines)].iter().enumerate() {
        let goes_on = joined.last().is_some_and(|(_, last)| {
            let last = last.trim();
            let unfinished_let = last.starts_with("let ") && !last.contains('=');
            line.trim_start().starts_with('.')
                || (open > 0 && !last.ends_with('{'))
                || (unfinished_let && !last.ends_with(';'))
        });
        match joined.last_mut() {
            Some((_, last)) if goes_on => last.push_str(line.trim()),
            _ => {
                joined.push((i, line.clone()));
                open = 0;
            }
        }
        for c in line.chars() {
            match c {
                '(' | '[' => open += 1,
                ')' | ']' => open = (open - 1).max(0),
                _ => {}
            }
        }
    }
    joined
}

/// Returns the names of the parameters in `line` that take the settings as `&mut Config`, of a
/// function or of a closure.
fn config_parameters(line: &str) -> impl Iterator<Item = &str> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    (line.match_indices(": &")).filter_map(move |(at, typed)| {
        // A lifetime may stand between the `&` and the `mut` (`&'a mut Config`).
        let ty = &line[at + typed.len()..];
        let ty = match ty.strip_prefix('\'') {
            Some(lifetime) => lifetime.trim_start_matches(ident).trim_start(),
            None => ty,
        };
        let ty = ty.strip_prefix("mut ")?;
        let ty = ["crate::files::config::", "config::"]
            .iter()
            .find_map(|path| ty.strip_prefix(path))
            .unwrap_or(ty);
        let is_config = ty
            .strip_prefix("Config")
            .is_some_and(|after| !after.starts_with(ident));
        let name = line[..at].trim_end_matches(ident);
        let name = &line[name.len()..at];
        (is_config && !name.is_empty()).then_some(name)
    })
}

/// Returns the name that `line` binds again from a name of the settings (`let d = c;`,
/// `let d = &mut *c;`), as a prefix such as `d.`, when `prefixes` hold `c.`. Such a name is the
/// settings too (#165). Returns `None` when `line` binds no such name.
fn name_bound_again(line: &str, prefixes: &[String]) -> Option<String> {
    let rest = line.trim().strip_prefix("let ")?.strip_suffix(';')?;
    let rest = rest.strip_prefix("mut ").unwrap_or(rest);
    let (name, value) = rest.split_once(" = ")?;
    let value = value.trim_start_matches("&mut ").trim_start_matches('*');
    let is_settings = prefixes.iter().any(|p| p.strip_suffix('.') == Some(value));
    (is_settings && name.chars().all(is_word_char) && value != "self.config")
        .then(|| format!("{name}."))
}

/// Returns whether `line` writes a `&mut Config` inside another type (`Option<&mut Config>`,
/// `Vec<&'a mut Config>`) or gives one back (`-> &mut Config`). The settings are then handed on
/// whole, where no write through the name is seen (#165).
fn config_inside_another_type(line: &str) -> bool {
    (line.match_indices("mut ")).any(|(at, typed)| {
        let ty = &line[at + typed.len()..];
        let ty = ["crate::files::config::", "config::"]
            .iter()
            .find_map(|path| ty.strip_prefix(path))
            .unwrap_or(ty);
        let is_config = ty
            .strip_prefix("Config")
            .is_some_and(|after| !after.starts_with(is_word_char));
        let before = line[..at].trim_end();
        let before = match before.rfind('\'') {
            Some(lifetime) if before[lifetime + 1..].chars().all(is_word_char) => {
                &before[..lifetime]
            }
            _ => before,
        };
        let Some(before) = before.strip_suffix('&') else {
            return false;
        };
        is_config && !before.trim_end().ends_with(':')
    })
}

/// Passes over the fields and indexes at the start of `code` (`.0`, `.name`, `[i]`), which name
/// a part of the value before them. Returns the code after them, from a call or anything else.
fn parts_passed_over(mut code: &str) -> &str {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    loop {
        let trimmed = code.trim_start();
        if let Some(rest) = trimmed.strip_prefix('.') {
            let field = rest.len() - rest.trim_start_matches(ident).len();
            if field == 0 || rest[field..].starts_with('(') {
                return code;
            }
            code = &rest[field..];
        } else if let Some(close) = trimmed.strip_prefix('[').and_then(|r| r.find(']')) {
            code = &trimmed[close + 2..];
        } else {
            return code;
        }
    }
}

/// Whether `code` starts with an assignment (`=`, `+=` and the like), not with a comparison or
/// the arrow of a match's arm.
fn is_assignment(code: &str) -> bool {
    const ASSIGN: &[&str] = &[
        "=", "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>=",
    ];
    ASSIGN.iter().any(|op| code.starts_with(op))
        && !code.starts_with("==")
        && !code.starts_with("=>")
}

/// Whether the place at `at` in `line` is inside a tuple of places that the line assigns to, as
/// in `(self.config.a, self.config.b) = (1, 2);`.
fn in_assigned_tuple(line: &str, at: usize) -> bool {
    let start = line.len() - line.trim_start().len();
    if !line[start..].starts_with('(') {
        return false;
    }
    let mut depth = 0;
    for (i, c) in line[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            let close = start + i;
            return at < close && is_assignment(line[close + 1..].trim_start());
        }
    }
    false
}

/// Returns each place outside the tests where a text of `homes` is written in code outside the
/// functions it is allowed in, as "file:line (text)". A function named "" allows the whole
/// file, and the text's own definition is allowed anywhere. A home that is gone, and a text
/// with a home that no code mentions any more, are reported too (`texts_in_no_code`).
fn outside_their_homes(homes: &[(&str, &[(&str, &str)])]) -> Vec<String> {
    let sources = rust_sources();
    let mut wrong = spellings_outside_their_homes(homes);
    wrong.extend(texts_in_no_code(&sources, homes));
    wrong
}

/// Returns what `outside_their_homes` returns, except a text that no code mentions. It is for
/// the other spellings of a write whose usual spelling `outside_their_homes` watches, such as an
/// atomic's `swap(` beside its `store(`, which no code uses and a later change could.
fn spellings_outside_their_homes(homes: &[(&str, &[(&str, &str)])]) -> Vec<String> {
    let sources = rust_sources();
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        wrong.extend(outside_homes_in(file, text, homes));
    }
    wrong.extend(homes_not_found(&sources, homes));
    wrong
}

/// A home that is not there, by its file or its function, is found, so a rule whose home was
/// renamed fails rather than checks nothing.
#[test]
fn finds_a_home_that_is_gone() {
    let sources = [("a.rs".to_owned(), "fn kept() {}\n".to_owned())];
    let homes: &[(&str, &[(&str, &str)])] = &[(
        "x(",
        &[
            ("a.rs", "kept"),
            ("a.rs", ""),
            ("a.rs", "gone"),
            ("b.rs", ""),
        ],
    )];
    assert_eq!(
        homes_not_found(&sources, homes),
        ["a.rs: no fn gone", "b.rs: no fn "]
    );
}

/// A watched call that no code makes any more is found, so a rule whose call was renamed fails
/// rather than checks nothing. `set_xmp_orientation(` stayed watched after it became
/// `Packet::with_orientation`.
#[test]
fn finds_a_watched_text_that_is_gone() {
    let sources = [(
        "a.rs".to_owned(),
        "fn kept() {\n    x();\n}\n#[cfg(test)]\nmod tests {\n    fn t() { y(); }\n}\n".to_owned(),
    )];
    let homes: &[(&str, &[(&str, &str)])] = &[
        ("x(", &[("a.rs", "kept")]),
        // A watched call that was renamed, one called only in the tests, and a ban.
        ("renamed(", &[("a.rs", "kept")]),
        ("y(", &[("a.rs", "kept")]),
        ("banned(", &[]),
    ];
    assert_eq!(
        texts_in_no_code(&sources, homes),
        ["renamed(: in no code", "y(: in no code"]
    );
}

/// Returns each home of `homes` whose file or function is not in `sources`, as "file: no fn
/// name". A home renamed or gone would let a rule pass with nothing left to check (#287).
fn homes_not_found(sources: &[(String, String)], homes: &[(&str, &[(&str, &str)])]) -> Vec<String> {
    let all = homes.iter().flat_map(|(_, allowed)| allowed.iter());
    let is_there = |file: &str, function: &str| {
        (sources.iter()).any(|(name, text)| {
            name == file
                && (function.is_empty()
                    || code_lines(text)
                        .iter()
                        .any(|l| function_name(l) == Some(function)))
        })
    };
    (all.filter(|(file, function)| !is_there(file, function)))
        .map(|(file, function)| format!("{file}: no fn {function}"))
        .collect()
}

/// Returns each text of `homes` that has a home but that no code in `sources` outside the
/// tests mentions, as "text: in no code". A call renamed or gone would let a rule pass with
/// nothing left to check, as homes did before #287. A text with no home is a ban, which is
/// meant to match nothing.
fn texts_in_no_code(
    sources: &[(String, String)],
    homes: &[(&str, &[(&str, &str)])],
) -> Vec<String> {
    let code: Vec<Vec<String>> = (sources.iter())
        .map(|(_, text)| {
            let mut lines = code_lines(text);
            lines.truncate(tests_start(&lines));
            lines
        })
        .collect();
    (homes.iter())
        .filter(|(text, allowed)| {
            !allowed.is_empty() && !code.iter().flatten().any(|l| mentions(l, text))
        })
        .map(|(text, _)| format!("{text}: in no code"))
        .collect()
}

/// Returns the places in `text`, the source of `file`, that `outside_their_homes` reports.
fn outside_homes_in(file: &str, text: &str, homes: &[(&str, &[(&str, &str)])]) -> Vec<String> {
    let mut wrong = Vec::new();
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let mut function = String::new();
    for (i, line) in lines[..end].iter().enumerate() {
        // A top-level line starts a new item, so a static after a home is not in the home.
        if line.starts_with(|c: char| c.is_alphabetic()) {
            function.clear();
        }
        if let Some(name) = function_name(line) {
            function = name.to_owned();
        }
        for (call, allowed) in homes {
            let at_home =
                (allowed.iter()).any(|(f, s)| file == *f && (s.is_empty() || function == *s));
            let defined = line.contains(&format!("fn {call}"));
            if mentions(line, call) && !at_home && !defined {
                wrong.push(format!("{file}:{} ({call})", i + 1));
            }
        }
    }
    wrong
}

/// Returns whether `line` holds `text`. A call (`name(`) is also found as a function value,
/// wherever the whole name stands (`.map(name)`, `let write = name;`, `if a { name } else`),
/// and as renamed by a `use` (`use …::name as other;`), whose calls by the new name would not
/// hold `text`. A rename is found on any line, so also inside a `use` whose braces span several
/// lines. The name is not counted where it is defined (`fn name`), as a field (`x.name`,
/// `name: value`), as a module (`name::`, `mod name`), or in a `use` that keeps it, whose calls
/// are found by the name. Before, a
/// value was counted only before `)` or `,`, so `let write = replace_file;` passed.
fn mentions(line: &str, text: &str) -> bool {
    let Some(name) = text.strip_suffix('(').filter(|n| n.ends_with(is_word_char)) else {
        return line.contains(text);
    };
    let is_use = without_qualifiers(line.trim_start()).starts_with("use ");
    line.contains(text)
        || (line.match_indices(name)).any(|(at, _)| {
            let (before, after) = (&line[..at], &line[at + name.len()..]);
            // A module of the same name is followed by `::`, or declared by `mod`.
            let is_module =
                (after.starts_with("::") && !after.starts_with("::<")) || before.ends_with("mod ");
            let is_field = before.ends_with('.')
                || (after.starts_with(':') && !after.starts_with("::"))
                || after.starts_with('!');
            let is_value = !(is_use || is_field || is_module || before.ends_with("fn "));
            !before.ends_with(is_word_char)
                && !after.starts_with(is_word_char)
                && (after.starts_with(" as ") || is_value)
        })
}

/// Returns whether `c` can be part of a name.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A call is found also as a function value and as renamed by a `use`, also inside braces that
/// span several lines, but not in a `use` that keeps its name, nor in a longer name. Before, a
/// rename was found only on the line that starts with `use`. A value bound by `let` or chosen by
/// an `if` is found too, but not a field of the same name.
#[test]
fn finds_a_call_by_another_spelling() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[("replace_file(", &[("a.rs", "home")])];
    let text = "use crate::files::file_io::replace_file as write_own;\n\
        use crate::files::file_io::{replace_file, write_atomic};\nfn a() {\n    \
        paths.iter().map(file_io::replace_file);\n    try_all(replace_file, &paths);\n    \
        try_all(own_replace_file, &paths);\n    replace_files(p);\n}\n\
        use crate::files::file_io::{\n    write_atomic,\n    replace_file as write_own,\n};\n\
        fn b() {\n    let write = crate::files::file_io::replace_file;\n    \
        let w = if own { replace_file } else { replace_name };\n    x.replace_file = 1;\n    \
        S { replace_file: true };\n}\n";
    let wrong = outside_homes_in("a.rs", text, HOMES);
    let lines: Vec<&str> = (wrong.iter())
        .map(|w| w.split(' ').next().unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            "a.rs:1", "a.rs:4", "a.rs:5", "a.rs:11", "a.rs:14", "a.rs:15"
        ]
    );
}

/// A home ends at the next top-level item. Before, a static or const after a home function
/// counted as inside it, so a call there passed unseen.
#[test]
fn a_home_ends_at_the_next_top_level_item() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[("risky(", &[("a.rs", "home")])];
    let text = "fn home() {\n    risky();\n}\nstatic X: u8 = risky();\nconst Y: u8 = risky();\n\
        impl A {\n    fn home() {\n        risky();\n    }\n}\n";
    let wrong = outside_homes_in("a.rs", text, HOMES);
    assert_eq!(wrong, ["a.rs:4 (risky()", "a.rs:5 (risky()"]);
}

/// Which disk and which folder a job log noted (by its volume, its device and inode, or its
/// device alone where that is not a block device) is decided in two pure functions:
/// `job_decisions::disk_of` for the disk, the only one that reads the volume noted, and
/// `job_decisions::folder_of` for the folder, on top of it. What they compare with is looked up
/// in one place, `journal::disk_now`. No other function of the logs' files reads what a log
/// noted of a folder, or looks up a volume to compare, as the start once decided it in four
/// places, four ways, and a FAT card back under another device number never finished its log.
/// Later, a block device's number alone, which another card in the same reader gets, still
/// passed for the card noted (#179, #266, #270), and a volume read once for the log for the card
/// there now (#284).
#[test]
fn one_rule_tells_the_folder_a_log_noted() {
    let homes = homes_of_the_folder_rule();
    let files = [
        "files/journal.rs",
        "files/job_log.rs",
        "files/job_decisions.rs",
        "files/file_ops.rs",
    ];
    let wrong: Vec<String> = (rust_sources().iter())
        .filter(|(file, _)| files.contains(&file.as_str()))
        .flat_map(|(file, text)| outside_homes_in(file, text, &homes))
        .collect();
    assert!(
        wrong.is_empty(),
        "a log's folder compared outside job_decisions::disk_of and folder_of:\n{}",
        wrong.join("\n")
    );
}

/// The rule of `one_rule_tells_the_folder_a_log_noted` finds a volume or a block device looked
/// up by each name that file_io and libc give the look. Before, a look through
/// `file_io::device_of_volume_now`, `volumes_by_device`, `volume_of_device` or `libc::major`
/// passed unseen, and `medium_of_device` is held the same way.
#[test]
fn the_folder_rule_finds_every_look_at_a_volume() {
    let planted = "fn judge(folder: &Path, device: u64) -> bool {\n    \
        let all = crate::files::file_io::volumes_by_device();\n    \
        let now = file_io::device_of_volume_now(volume);\n    \
        let this = file_io::volume_of_device(device);\n    \
        libc::major(device) != 0\n    \
        let medium = file_io::medium_of_device(device);\n}\n";
    let wrong = outside_homes_in("files/file_ops.rs", planted, &homes_of_the_folder_rule());
    let lines: Vec<&str> = (wrong.iter())
        .map(|w| w.split(' ').next().unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            "files/file_ops.rs:2",
            "files/file_ops.rs:3",
            "files/file_ops.rs:4",
            "files/file_ops.rs:5",
            "files/file_ops.rs:6"
        ]
    );
}

/// Returns the names by which a log's folder is read or a volume is looked up, each with the
/// functions where it may stand (`one_rule_tells_the_folder_a_log_noted`).
fn homes_of_the_folder_rule() -> Vec<(&'static str, &'static [(&'static str, &'static str)])> {
    let rule: &[(&str, &str)] = &[
        ("files/job_decisions.rs", "disk_of"),
        ("files/job_decisions.rs", "folder_of"),
    ];
    let volume: &[(&str, &str)] = &[
        ("files/job_decisions.rs", "disk_of"),
        ("files/job_decisions.rs", "folders_noted"),
        ("files/journal.rs", "steps_left"),
    ];
    let built: &[(&str, &str)] = &[
        ("files/job_decisions.rs", "disk_of"),
        ("files/job_decisions.rs", "folder_of"),
        ("files/job_decisions.rs", "folders_noted"),
        ("files/journal.rs", "steps_left"),
    ];
    let looked_up: &[(&str, &str)] = &[
        ("files/journal.rs", "disk_now"),
        ("files/journal.rs", "folder_record"),
    ];
    vec![
        (".noted_device", built),
        (".noted_inode", built),
        (".noted_volume", volume),
        (".noted_medium", volume),
        (".noted_in_file_system", volume),
        (".noted_folder", volume),
        ("noted.0", rule),
        ("noted.1", rule),
        ("noted.2", rule),
        ("volume_of(", looked_up),
        ("medium_of(", looked_up),
        ("place_in_file_system(", looked_up),
        ("volume_of_folder(", looked_up),
        ("is_still_on_device(", looked_up),
        ("is_on_a_block_device(", looked_up),
        // The looks that these four make, each in its one place.
        ("volumes_by_device(", &[("files/journal.rs", "read")]),
        ("volume_of_device(", &[("files/journal.rs", "volume_of")]),
        ("medium_of_device(", &[("files/journal.rs", "medium_of")]),
        (
            "path_in_file_system(",
            &[("files/journal.rs", "place_in_file_system")],
        ),
        (
            "device_of_volume_now(",
            &[("files/journal.rs", "is_still_on_device")],
        ),
        ("major(", &[("files/journal.rs", "is_on_a_block_device")]),
    ]
}

/// Every job log and Rename Many plan, and every folder of the logs of Glimt 0.92 found without
/// one, is removed by `job_log::remove_job_log` alone, which takes a `job_log::Sure` that only a
/// sure answer makes.
/// Three audit rounds in a row found a start that removed a log after a look or a write that
/// could not tell, each through a removal of its own, and each was mended where it was found.
#[test]
fn job_logs_are_removed_in_one_place() {
    let wrong: Vec<String> = (rust_sources().iter())
        .flat_map(|(file, text)| log_removals_in(file, text))
        .collect();
    assert!(
        wrong.is_empty(),
        "job logs removed outside job_log::remove_job_log:\n{}",
        wrong.join("\n")
    );
}

/// Returns the places in `text`, the source of `file`, where a job log may be removed outside
/// `job_log::remove_job_log`, outside the tests. In the files of the logs, it is any removal of
/// Glimt's own files elsewhere, as "file:line (call)". In any other file, it is a function that
/// both names a folder of the logs and removes a file, as "file: function".
fn log_removals_in(file: &str, text: &str) -> Vec<String> {
    const OWN_REMOVALS: [&str; 3] = ["remove_own(", "remove_own_or_tell(", "remove_shared("];
    const RAW_REMOVALS: [&str; 3] = ["remove_file(", "remove_dir(", "remove_dir_all("];
    const LOG_PATHS: [&str; 2] = ["jobs_dir(", "undo_log_dir("];
    if ["files/journal.rs", "files/job_log.rs"].contains(&file) {
        let home: &[(&str, &str)] = &[("files/job_log.rs", "remove_job_log")];
        let homes: Vec<(&str, &[(&str, &str)])> = OWN_REMOVALS.map(|call| (call, home)).to_vec();
        return outside_homes_in(file, text, &homes);
    }
    let lines = code_lines(text);
    let mut wrong = Vec::new();
    let (mut function, mut names_a_log, mut removes) = (String::new(), false, false);
    // A top-level line after the last item ends the last function too.
    let end = String::from("end");
    for line in lines[..tests_start(&lines)].iter().chain([&end]) {
        let name = function_name(line);
        if name.is_some() || line.starts_with(|c: char| c.is_alphabetic()) {
            if names_a_log && removes {
                wrong.push(format!("{file}: {function}"));
            }
            if let Some(name) = name {
                function = name.to_owned();
            }
            (names_a_log, removes) = (false, false);
        }
        names_a_log |= LOG_PATHS.iter().any(|path| mentions(line, path));
        removes |= (OWN_REMOVALS.iter().chain(&RAW_REMOVALS)).any(|call| mentions(line, call));
    }
    wrong
}

/// The proof that a job log may be removed (`job_log::Sure`) leaves the log of a running job only
/// through `JobLog::end_of_job`, which gives none once a step could not tell what it did
/// (`JobLog::note_last_step_failed`). Only the files of the logs make or take a proof, where the
/// start's readers make it from their sure answers, and the job's end is taken only where a job
/// ends: when its writes are done (`remove_after_the_writes`), when Rename Many's plan is
/// dropped, and when a log that could not be started goes. Before, a Move kept its log after a
/// step that may have been done, but Rename Folder, Undo from the trash and the delete jobs each
/// removed theirs, and the marks of the files that went stayed at their old names.
#[test]
fn a_running_jobs_log_goes_only_through_the_end_of_its_job() {
    let wrong: Vec<String> = (rust_sources().iter())
        .flat_map(|(file, text)| proofs_taken_outside_the_end_of_a_job(file, text))
        .collect();
    assert!(
        wrong.is_empty(),
        "a job log's proof taken outside JobLog::end_of_job:\n{}",
        wrong.join("\n")
    );
}

/// Returns the places in `text`, the source of `file`, outside the tests, where a job log's
/// proof is made or taken outside its homes: a read of the field `sure` in job_log.rs outside
/// `end_of_job`, a call of `end_of_job` outside the ends of a job, and a proof made or used
/// outside the files of the logs.
fn proofs_taken_outside_the_end_of_a_job(file: &str, text: &str) -> Vec<String> {
    const LOGS: [(&str, &str); 2] = [("files/job_log.rs", ""), ("files/journal.rs", "")];
    let ends: &[(&str, &str)] = &[
        ("files/job_log.rs", "start"),
        ("files/job_log.rs", "remove_log"),
        ("files/journal.rs", "remove_after_the_writes"),
        ("files/journal.rs", "drop"),
        ("files/journal.rs", "refuse_writes"),
    ];
    let homes: Vec<(&str, &[(&str, &str)])> = vec![
        ("end_of_job(", ends),
        ("Sure::of(", &LOGS),
        ("remove_job_log(", &LOGS),
        ("read_surely(", &LOGS),
    ];
    let mut wrong = outside_homes_in(file, text, &homes);
    if file != "files/job_log.rs" {
        return wrong;
    }
    let lines = code_lines(text);
    let mut function = String::new();
    for (i, line) in lines[..tests_start(&lines)].iter().enumerate() {
        if let Some(name) = function_name(line) {
            function = name.to_owned();
        }
        let reads = (line.match_indices(".sure")).any(|(at, _)| {
            let after = &line[at + ".sure".len()..];
            !after.starts_with(is_word_char) && !after.starts_with(" = ")
        });
        if reads && function != "end_of_job" {
            wrong.push(format!("{file}:{} (sure)", i + 1));
        }
    }
    wrong
}

/// A read of a log's proof outside `end_of_job` is found, as are an end of a job taken
/// elsewhere and a proof made outside the files of the logs, while a proof set or cleared, and
/// a proof taken at its home, are not.
#[test]
fn finds_a_proof_taken_outside_the_end_of_a_job() {
    let job_log = "impl JobLog {\n    fn take_sure(&mut self) -> Option<Sure> {\n        \
        self.sure.take()\n    }\n    fn end_of_job(&mut self) -> Option<Sure> {\n        \
        self.sure.take()\n    }\n    fn keep(&mut self) {\n        self.sure = None;\n    \
        }\n}\n";
    assert_eq!(
        proofs_taken_outside_the_end_of_a_job("files/job_log.rs", job_log),
        ["files/job_log.rs:3 (sure)"]
    );
    let ops = "fn a(mut log: JobLog) {\n    let sure = log.end_of_job();\n}\n\
        fn b() {\n    let sure = Sure::of(&Ok::<(), ()>(()));\n}\n";
    assert_eq!(
        proofs_taken_outside_the_end_of_a_job("files/file_ops.rs", ops),
        [
            "files/file_ops.rs:2 (end_of_job()",
            "files/file_ops.rs:5 (Sure::of()"
        ]
    );
    let journal = "fn remove_after_the_writes(mut log: JobLog) {\n    log.end_of_job();\n}\n";
    assert!(proofs_taken_outside_the_end_of_a_job("files/journal.rs", journal).is_empty());
}

/// A change on the disk made by the code of the jobs, a step or a step put back, keeps its
/// error: its result is never folded into a `bool` with `.is_ok()`, `.is_err()` or `.ok()`. The
/// error is what tells a step that may have been done (`file_io::may_have_been_done`), which
/// keeps the job's log (`JobLog::note_last_step_failed`) and every name the step may still need.
/// Before, Undo from the trash put a file back into the trash with `.is_ok()`, and when that
/// rename lost its answer, the file's .trashinfo and the log went while the file may have been
/// in the trash.
#[test]
fn changes_on_the_disk_in_jobs_keep_their_errors() {
    // The files whose code runs the jobs that keep a log, and the steps those jobs take there.
    const JOB_FILES: [&str; 6] = [
        "files/file_ops.rs",
        "files/trash.rs",
        "images/save.rs",
        "files/journal.rs",
        "files/file_io.rs",
        "metadata/xmp.rs",
    ];
    let wrong: Vec<String> = (rust_sources().iter())
        .filter(|(file, _)| JOB_FILES.contains(&file.as_str()))
        .flat_map(|(file, text)| changes_folded_into_a_bool(file, text))
        .collect();
    assert!(
        wrong.is_empty(),
        "a change on the disk whose error is dropped, so a step that may have been done is \
         taken as not done:\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines of `text`, the source of `file`, outside the tests, where a change on the
/// disk has its result folded into a `bool`, also by a call on the next line.
fn changes_folded_into_a_bool(file: &str, text: &str) -> Vec<String> {
    const CHANGES: [&str; 7] = [
        "rename_never_over(",
        "put_file(",
        "put_file_back(",
        "put_file_until_stopped(",
        "remove_file(",
        "remove_dir(",
        "rename_step(",
    ];
    const FOLDS: [&str; 3] = [".is_ok()", ".is_err()", ".ok()"];
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let mut wrong = Vec::new();
    for (i, line) in lines[..end].iter().enumerate() {
        if !CHANGES.iter().any(|call| mentions_call(line, call)) {
            continue;
        }
        let next = lines.get(i + 1).map(|l| l.trim_start()).unwrap_or_default();
        let statement = match next.starts_with('.') {
            true => format!("{line}{next}"),
            false => line.clone(),
        };
        if FOLDS.iter().any(|fold| statement.contains(fold)) {
            wrong.push(format!("{file}:{}", i + 1));
        }
    }
    wrong
}

/// A rename folded into a `bool` is found, also with the fold on the next line, while a rename
/// whose error is kept is not.
#[test]
fn finds_a_change_folded_into_a_bool() {
    let text = "fn a() {\n    while rename_never_over(a, b).is_ok() {}\n    \
        let r = std::fs::remove_file(a)\n        .is_err();\n    \
        let Err(e) = rename_never_over(a, b) else { return };\n}\n";
    assert_eq!(
        changes_folded_into_a_bool("files/trash.rs", text),
        ["files/trash.rs:2", "files/trash.rs:3"]
    );
}

/// A function in the files of the logs that looks at the disk answers with `job_log::AtStart`, or
/// with anything else that can say "cannot tell", never with a plain `bool`, which folds a look
/// that failed into a sure answer. Before, `is_another_folder` answered `false` for a card whose
/// volume could not be found, and the start took another card's photo for the one that stayed.
#[test]
fn looks_at_the_disk_in_the_logs_can_say_cannot_tell() {
    let wrong: Vec<String> = (rust_sources().iter())
        .filter(|(file, _)| {
            [
                "files/journal.rs",
                "files/job_log.rs",
                "files/job_decisions.rs",
            ]
            .contains(&file.as_str())
        })
        .flat_map(|(file, text)| sure_answers_from_the_disk_in(file, text))
        .collect();
    assert!(
        wrong.is_empty(),
        "a look at the disk that answers a plain bool, which cannot say it cannot tell:\n{}",
        wrong.join("\n")
    );
}

/// Returns the functions in `text`, the source of `file`, outside the tests, that return a
/// plain `bool` and look at the disk, as "file: function".
fn sure_answers_from_the_disk_in(file: &str, text: &str) -> Vec<String> {
    const LOOKS: [&str; 12] = [
        "look_at(",
        "look_through(",
        "is_surely_there(",
        "is_surely_gone(",
        "is_surely_dir(",
        "is_surely_file(",
        "metadata(",
        "fingerprint(",
        "fingerprint_of_file_read(",
        "volume_of(",
        "device_now(",
        "read_dir(",
    ];
    let lines = code_lines(text);
    let mut wrong = Vec::new();
    let (mut function, mut answers_bool, mut looks) = (String::new(), false, false);
    let end = String::from("end");
    for line in lines[..tests_start(&lines)].iter().chain([&end]) {
        let name = function_name(line);
        if name.is_some() || line.starts_with(|c: char| c.is_alphabetic()) {
            if answers_bool && looks {
                wrong.push(format!("{file}: {function}"));
            }
            (answers_bool, looks) = (false, false);
            if let Some(name) = name {
                function = name.to_owned();
                answers_bool = line.trim_end().ends_with("-> bool {");
                continue;
            }
        }
        looks |= LOOKS.iter().any(|call| mentions(line, call));
    }
    wrong
}

/// A function that answers a `bool` and looks at the disk is found, while one that answers
/// `AtStart` or does not look is not.
#[test]
fn finds_a_look_at_the_disk_that_answers_a_bool() {
    let text = "fn a(p: &Path) -> bool {\n    is_surely_there(p)\n}\n\
        fn b(p: &Path) -> AtStart<bool> {\n    Ok(is_surely_there(p))\n}\n\
        fn c(x: u8) -> bool {\n    x == 0\n}\n\
        fn d(p: &Path) -> bool {\n    matches!(look_at(p), Look::Gone(_))\n}\n";
    assert_eq!(
        sure_answers_from_the_disk_in("files/journal.rs", text),
        ["files/journal.rs: a", "files/journal.rs: d"]
    );
}

/// A removal of Glimt's own files in the files of the logs is found outside `remove_job_log`,
/// and in another file a function that names a folder of the logs and removes a file is found,
/// while a function that does only one of the two is not.
#[test]
fn finds_a_log_removed_outside_its_home() {
    let journal =
        "fn a() {\n    remove_own_or_tell(p);\n}\nfn b() {\n    remove_job_log(p, s);\n}\n";
    let home = "pub(crate) fn remove_job_log(path: &Path, _: Sure) -> bool {\n    \
        remove_own_or_tell(path)\n}\n";
    let other = "fn a() {\n    let d = jobs_dir();\n    remove_own(&d.join(n));\n}\n\
        fn b() {\n    remove_own(p);\n}\nfn c() {\n    let d = jobs_dir();\n}\n\
        fn e() {\n    std::fs::remove_file(undo_log_dir().join(n));\n}\n";
    assert_eq!(
        log_removals_in("files/journal.rs", journal),
        ["files/journal.rs:2 (remove_own_or_tell()"]
    );
    assert!(log_removals_in("files/job_log.rs", home).is_empty());
    assert_eq!(
        log_removals_in("files/file_ops.rs", other),
        ["files/file_ops.rs: a", "files/file_ops.rs: e"]
    );
}

/// A file Glimt writes from an image (a turn saved, a crop, a copy, their sidecars) takes the
/// image's metadata only through `save::derived_metadata` and `save::derived_xmp`, which say what
/// such a file keeps. The EXIF thumbnail was cleared there, but the XMP's thumbnail and a PNG's
/// Photoshop resources were copied as they were, because each kind was decided apart. The readers
/// that give an image's XMP as it is are watched too, because a copy written from one would skip
/// what `derived_xmp` drops. The panel reads it in `xmp::embedded`. The EXIF block is read through
/// `exif::block_from_decoder`, which also sees a PNG's EXIF in a text chunk. Before, a turned or
/// copied PNG lost EXIF that only such a chunk held, because the save read the eXIf chunk alone. A
/// derived file takes its EXIF block from `exif::derived`, the panel's reader, and never from
/// `exif::block_from_decoder`, which reads only what the image crate opens. Before, a copy of a
/// HEIC, AVIF, JPEG XL or RAW photo lost the EXIF the panel showed. The orientation an image is
/// turned upright by is read through `exif::stored_orientation`, so the view and a turned or copied
/// file take the one the panel shows. The view once took the decoder's alone and showed a PNG with
/// its orientation in a text chunk unturned. The view's Adobe RGB check takes the same block as its
/// orientation, and the colour line reads it through `block_from_decoder` too, so a PNG with its
/// ColorSpace only in a text chunk is shown and named as Adobe RGB. A RAW's preview is a JPEG, read
/// on its own. A copy or an exported frame reads a page through `decode::load_page`, which gives
/// every page with its own ICC profile. Before, a later page of a TIFF was read without it. Every
/// image file Glimt writes is encoded by `save::encode`, which fits the pixels to the format.
/// Before, Export Frames wrote a float page as it was, which PNG refuses (`.write_to` is watched
/// for that).
#[test]
fn derived_files_take_metadata_in_one_place() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[
        ("set_upright(", &[("images/save.rs", "derived_metadata")]),
        (
            "exif::derived(",
            &[
                ("images/save.rs", "derived_metadata"),
                ("images/save.rs", "shared_metadata"),
            ],
        ),
        (
            "exif::block_from_decoder(",
            &[
                ("images/decode.rs", "load_unturned"),
                ("images/colour.rs", "colour_source"),
            ],
        ),
        (
            ".exif_metadata()",
            &[
                ("metadata/exif.rs", "block_from_decoder"),
                ("images/raw.rs", "exif"),
            ],
        ),
        (
            "xmp_metadata(",
            &[
                ("images/save.rs", "derived_metadata"),
                ("metadata/xmp.rs", "read_embedded"),
            ],
        ),
        ("Tag::Unknown(700)", &[("metadata/xmp.rs", "tiff_xmp")]),
        (
            "tiff_xmp(",
            &[
                ("images/save.rs", "derived_metadata"),
                ("metadata/xmp.rs", "read_embedded"),
            ],
        ),
        (
            ".orientation()",
            &[
                ("metadata/exif.rs", "stored_orientation"),
                ("images/raw.rs", "unturned"),
            ],
        ),
        (
            "page_of(",
            &[
                ("images/decode.rs", "decode"),
                ("images/decode.rs", "load_page"),
            ],
        ),
        (".write_to(", &[("images/save.rs", "lossy_webp")]),
        ("png_with_xmp(", &[("images/save.rs", "encode")]),
        // `Packet`'s method, watched by its call through a value, as `read_with_orientation(`
        // ends the same way.
        (".with_orientation(", &[("images/save.rs", "derived_xmp")]),
        ("set_exif_metadata(", &[("images/save.rs", "encode")]),
        (
            "own_sidecar(",
            &[
                ("metadata/xmp.rs", ""),
                ("images/save.rs", "save_copy_with_sidecar"),
                ("images/save.rs", "derive_sidecar"),
                ("images/save.rs", "shared_metadata"),
            ],
        ),
    ];
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "metadata copied to a derived file around save::derived_metadata or derived_xmp:\n{}",
        wrong.join("\n")
    );
}

/// An image written again and its sidecar change together, through `save::replace_with_sidecar`,
/// which changes the sidecar only once the image is found writable and is written whole beside
/// its name, and writes the sidecar's old text back when the rename after it fails. Before, a
/// turn saved changed the sidecar first, so a read-only image kept its pixels while its sidecar
/// said it was turned, and later a rename that failed (a file held open on a share) did the
/// same.
#[test]
fn an_image_and_its_sidecar_change_together() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[
        (
            "derive_sidecar(",
            &[("images/save.rs", "replace_with_sidecar")],
        ),
        (
            "replace_existing(",
            &[
                ("files/file_io.rs", ""),
                ("images/save.rs", "replace_with_sidecar_locked"),
            ],
        ),
    ];
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "an image or its sidecar written around save::replace_with_sidecar:\n{}",
        wrong.join("\n")
    );
}

/// The keywords, comment, alt text and stars in a sidecar of the user's are written only in the
/// work handed to `write_sidecars`, which holds the one rule for when such a write runs beside
/// other work on its file. The homes are the functions that hand that work over. Before, the
/// rule was kept by the operations and the turn, and a keyword written while Rename Many swapped
/// two names landed on the other photo.
#[test]
fn sidecars_are_written_through_write_sidecars() {
    const IN_WRITE_SIDECARS: &[(&str, &str)] = &[
        ("metadata/xmp.rs", ""),
        ("ui/info_panel.rs", "save_metadata_edit"),
        ("ui/info_panel.rs", "set_keyword_on_files"),
        ("ui/info_panel.rs", "add_keywords_to_selected"),
        ("ui/actions.rs", "mark_files"),
        ("metadata/lightroom.rs", "write_imported"),
    ];
    const HOMES: &[(&str, &[(&str, &str)])] = &[
        ("write_changed(", IN_WRITE_SIDECARS),
        ("write_alt_text(", IN_WRITE_SIDECARS),
        ("add_keywords(", IN_WRITE_SIDECARS),
        ("tag_file(", IN_WRITE_SIDECARS),
        ("add_tags(", IN_WRITE_SIDECARS),
        ("write_xmp(", IN_WRITE_SIDECARS),
        ("update_sidecar(", &[("metadata/marks.rs", "write_xmp")]),
        (
            "update_locked_sidecar(",
            &[
                ("metadata/xmp.rs", ""),
                ("images/save.rs", "derive_sidecar"),
            ],
        ),
        (
            "sidecar_writer(",
            &[("files/file_ops.rs", "write_in_sidecar_thread")],
        ),
    ];
    // A writer is found however its call is spelled: by its name after a `use`, renamed in a
    // `use` that spans several lines, and under a lock taken by hand. Before, `add_keywords(`
    // was found only as `xmp::add_keywords(`, and `update_locked_sidecar(` not at all.
    let around = "use crate::metadata::xmp::add_keywords;\nfn a(p: &Path) {\n    \
        add_keywords(p, &k);\n    let lock = xmp::lock_sidecar(p);\n    \
        xmp::update_locked_sidecar(&lock, p, true, |x| Some(x));\n}\n\
        use crate::metadata::xmp::{\n    add_keywords as tag,\n    read_sidecar,\n};\n";
    let found = outside_homes_in("ui/menus.rs", around, HOMES);
    assert_eq!(found.len(), 3, "{found:?}");
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "a sidecar of the user's written around write_sidecars:\n{}",
        wrong.join("\n")
    );
}

/// A language alternative (the comment, the alt text, the extended description) is written
/// only by `xmp::set_alt_text` and `xmp::comment_element`. Each takes the field's other
/// languages from the packet its shown text was read from, which is the image when the sidecar
/// lacks the field. Before, the comment took them from the sidecar alone, so the first sidecar
/// of a photo whose comment had several languages kept only the one shown. A new writer of such
/// a field goes through one of these, or chooses its packet as they do. `comment_element` is
/// handed its packet, so the writers that hand it on are called only by `write_keywords`, which
/// chooses the packet the comment was read from. Before, a caller that passed the sidecar for
/// both packets passed the rule (#165).
#[test]
fn language_fields_keep_the_languages_read() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[
        (
            "language_alternative(",
            &[
                ("metadata/xmp.rs", "set_alt_text"),
                ("metadata/xmp.rs", "comment_element"),
            ],
        ),
        (
            "comment_element(",
            &[
                ("metadata/xmp.rs", "set_keywords_and_comment"),
                ("metadata/xmp.rs", "set_comment"),
            ],
        ),
        (
            "set_keywords_and_comment(",
            &[
                ("metadata/xmp.rs", "write_keywords"),
                ("metadata/xmp.rs", "set_keywords"),
            ],
        ),
        ("set_keywords(", &[("metadata/xmp.rs", "write_keywords")]),
        ("set_comment(", &[("metadata/xmp.rs", "write_keywords")]),
    ];
    // A new keyword writer that passes the sidecar for both packets is found.
    let new_writer =
        "fn write_alone(x: &str) {\n    set_keywords_and_comment(x, x, &m, false);\n}\n";
    assert_eq!(
        outside_homes_in("metadata/xmp.rs", new_writer, HOMES).len(),
        1
    );
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "a language alternative written outside set_alt_text and comment_element:\n{}",
        wrong.join("\n")
    );
}

/// Only Glimt's own files are written with `file_io::replace_file` and the writers built on it
/// (`write_atomic`, `edit_shared`). They write through a link to the file it points to, as a
/// settings file kept in a repository is a link, and do not refuse a read-only file. A file of
/// the user's goes through `replace_name`, which replaces a link itself and refuses a read-only
/// file, or `replace_existing` for an image written again. Before, clippy's reasons sent every
/// write to `replace_file`, so a new writer of a user's file could follow a planted link or
/// write over a photo made read-only.
#[test]
fn only_glimts_own_files_are_written_through_links() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[
        (
            "replace_file(",
            &[
                ("files/file_io.rs", "edit_shared"),
                ("files/file_io.rs", "write_atomic"),
                ("features/remote.rs", "mark_focused"),
            ],
        ),
        ("write_atomic(", &[("main.rs", "on_exit")]),
        (
            "edit_shared(",
            &[
                ("features/copy_for_sharing.rs", "save_choice"),
                ("files/config.rs", "write_settings"),
                ("metadata/marks.rs", "write"),
                ("model/folder.rs", "edit_recent"),
                ("ui/file_list.rs", "change_sort_folders"),
                ("ui/info_panel.rs", "change_keyword_tree"),
            ],
        ),
    ];
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "replace_file used for a file that may be the user's (use file_io::replace_name):\n{}",
        wrong.join("\n")
    );
}

/// The view's colour settings (Preferences' profiles, colour management on or off and the view
/// filter) reach only what is shown. Everything Glimt writes or hands to other programs (the
/// shared thumbnail cache, a print, the clipboard, an exported frame) goes through
/// `colour::to_srgb`, which reads none of them. Before, the settings changed the colours of the
/// shared cache and of prints.
#[test]
fn view_colours_stay_in_the_view() {
    // The view decodes and animates what is shown, and the thumbnail workers turn a cached
    // sRGB thumbnail into the screen's colours to show it. colour.rs keeps the settings.
    const SHOWN: &[(&str, &str)] = &[
        ("images/colour.rs", ""),
        ("images/decode.rs", "decode"),
        ("images/decode.rs", "animation"),
        ("ui/workers.rs", "spawn_thumbnailers"),
    ];
    let homes = [
        "to_display(",
        // The lock's helper given the static, by any path (`read_even_if_poisoned(&COLOUR)`).
        "COLOUR)",
        "COLOR_MANAGEMENT.load(",
        "VIEW_FILTER.load(",
    ]
    .map(|text| (text, SHOWN));
    let wrong = outside_their_homes(&homes);
    assert!(
        wrong.is_empty(),
        "the view's colour settings used outside the view (use colour::to_srgb):\n{}",
        wrong.join("\n")
    );
}

/// A dialog or window reads its Enter or Esc only through `App::answers`, which leaves the key to
/// the widget with the keyboard focus. Read from the input as a whole, the key also answered
/// while egui gave it to that widget: Shift+Delete, Tab to "Cancel" and Enter deleted the file
/// for good. Every way of reading a key names it, so the rule is on the name, not on the read:
/// `Key::Enter` and `Key::Escape` appear only as the key of an `answers(…)` call, and in the
/// homes below. A text field's own Enter goes through `dialogs::entered`, and the shortcuts'
/// table is read in `read_keys` only while `App::focus_held` says no widget has the key. A
/// `use` that renames `Key` or brings in its variants would hide the name, so it counts too.
#[test]
fn keys_answer_through_one_place() {
    const HOMES: &[(&str, &str)] = &[
        // The one place that reads a dialog's key, and the one for a text field's Enter.
        ("ui/dialogs.rs", "answers"),
        ("ui/dialogs.rs", "entered"),
        // Whether a widget has the keys, which looks back at the last frame's focus only for
        // the Enter or Esc that took it away. It reads no key for an answer.
        ("ui/dialogs.rs", "focus_held"),
        // The shortcuts' table, and the keyboard map in Help, which only draws the keys.
        ("ui/actions.rs", "SHORTCUTS"),
        ("ui/help.rs", "ROWS"),
        // Esc in Preferences' search field clears the search first, and closes it after.
        ("ui/preferences.rs", "preferences_window"),
        // A key being chosen for an action: Esc gives up the choice.
        ("ui/preferences.rs", "key_settings"),
        ("ui/preferences.rs", "pressed_key"),
        // The projector's own window has no widget that takes the focus.
        ("viewer/view.rs", "projector_window"),
    ];
    // Any key is read only in these functions, whatever key it is. A key read anywhere else,
    // such as by a new view's own arrows, would be taken while a dialog is open or a text field
    // has the focus, or after the shortcut that has it.
    const PRESSED: &[(&str, &str)] = &[
        // The keys read before the shortcuts: Enter in the grid, a zoomed image's arrows, the
        // keys that extend the selection with Shift (`set_extends_selection`), and ↑ and ↓ for
        // the icon grid's rows (`set_row_step`).
        ("ui/actions.rs", "read_keys"),
        // Tab, which only shows where the focus went, and takes no key from anyone.
        ("ui/actions.rs", "focus_ring"),
        ("ui/dialogs.rs", "entered"),
        ("ui/preferences.rs", "preferences_window"),
        ("viewer/view.rs", "projector_window"),
    ];
    const KEY_READS: &[(&str, &[(&str, &str)])] = &[
        ("key_pressed(", PRESSED),
        ("consume_key(", &[("ui/actions.rs", "read_keys")]),
        // The shortcuts' table, read in one place.
        ("consume_shortcut(", &[("ui/actions.rs", "shortcut")]),
        // The events themselves: a dialog's answer, the focus that Enter or Esc took away, and
        // a key being chosen in Preferences.
        (
            "Event::Key {",
            &[
                ("ui/dialogs.rs", "answers"),
                ("ui/dialogs.rs", "focus_held"),
                ("ui/preferences.rs", "pressed_key"),
            ],
        ),
        ("key_down(", &[]),
        // The set of keys held down, a field of the input that a key is read from too.
        ("keys_down", &[]),
        ("key_released(", &[]),
        ("num_presses(", &[]),
    ];
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let lines = code_lines(&text);
        let end = tests_start(&lines);
        let mut item = String::new();
        for (i, line) in lines[..end].iter().enumerate() {
            // A top-level line starts a new item, which is no home unless it is named as one.
            if line.starts_with(|c: char| c.is_alphabetic()) {
                item.clear();
            }
            if let Some(name) = function_name(line).or_else(|| constant_name(line)) {
                item = name.to_owned();
            }
            let home = HOMES.iter().any(|(f, s)| file == *f && item == *s);
            if names_enter_or_esc(line) && !home {
                wrong.push(format!("{file}:{} in {item}", i + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "Enter or Esc read from the whole input (use App::answers or dialogs::entered):\n{}",
        wrong.join("\n")
    );
    // The rule sees the key however it is read, also away from the read and beside a field's
    // own Enter, and lets only the key of an answer through.
    for caught in [
        "let k = egui::Key::Enter;",
        "x.lost_focus() || i.key_pressed(Key::Enter)",
        "i.num_presses(egui::Key::Escape) > 0",
        "i.consume_shortcut(&KeyboardShortcut::new(NONE, Key::Escape))",
        "self.answers(ctx, egui::Key::Enter) || i.key_released(Key::Enter)",
        "use egui::Key as K;",
        "use egui::Key::*;",
        "type K = egui::Key;",
        "pub(crate) type K = Key;",
        "if i.key_pressed(egui::Key::from_name(\"      \").unwrap()) {",
    ] {
        assert!(names_enter_or_esc(caught), "missed: {caught}");
    }
    for answer in [
        "if self.answers(ctx, egui::Key::Escape) {",
        "&& self.answers(ui.ctx(), Key::Enter)",
        "let key = egui::Key::from_name(parts.pop()?)?;",
        "type Keys = Vec<Key>;",
    ] {
        assert!(!names_enter_or_esc(answer), "caught an answer: {answer}");
    }
    let wrong = outside_their_homes(KEY_READS);
    assert!(
        wrong.is_empty(),
        "a key read outside its homes (read it in App::read_keys, before the shortcut that \
         would take it, and only while no dialog is open and no widget has the focus):\n{}",
        wrong.join("\n")
    );
    let planted = "fn grid() {\n    if i.key_down(egui::Key::A) {}\n}\n";
    assert_eq!(
        outside_homes_in("ui/file_list.rs", planted, KEY_READS),
        ["ui/file_list.rs:2 (key_down()"]
    );
    let planted = "fn grid() {\n    if i.keys_down.contains(&egui::Key::A) {}\n}\n";
    assert_eq!(
        outside_homes_in("ui/file_list.rs", planted, KEY_READS),
        ["ui/file_list.rs:2 (keys_down)"]
    );
}

/// Every modal dialog is in `App::modal_open`, the one list of what is open. The shortcuts in
/// `read_keys` wait while it says a dialog is open, and Esc goes to the dialog first. A modal
/// left out of it would let a key under it run an action on the files while the dialog asks
/// about them. A modal is named with `Id::unique("…")`, and its name, with `_` for a space or a
/// dash, is the last name of a term of the list, such as "confirm-delete" for
/// `self.dialogs.confirm_delete.is_some()`. Before, a part of a name counted, so a new modal
/// named "confirm" passed on `confirm_delete`, and then any word did, so "folder" passed on
/// `self.folder.asks_login()`.
#[test]
fn every_modal_is_in_modal_open() {
    let dialogs = code_lines(&source("ui/dialogs.rs"));
    let start = (dialogs.iter())
        .position(|l| function_name(l) == Some("modal_open"))
        .unwrap();
    let list = dialogs[start..=block_end(&dialogs, start).unwrap()].join("\n");
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        wrong.extend(modals_outside_in(&file, &text, &list));
    }
    assert!(
        wrong.is_empty(),
        "a modal not in App::modal_open, or not named with egui::Id::unique(\"…\"):\n{}",
        wrong.join("\n")
    );
    let list = "self.dialogs.confirm_delete.is_some() || self.folder.asks_login()";
    let planted = "fn ask() {\n    egui::Modal::new(egui::Id::unique(\"confirm\")).show();\n    \
        egui::Modal::new(\n        egui::Id::unique(\"login\"),\n    );\n    \
        Modal::new(Id::unique(\"confirm-delete\"));\n    Modal::new(\n        \
        egui::Id::unique(\n            \"asks login\",\n        ),\n    );\n    \
        Modal::new(id);\n    Modal::new(Id::unique(\"folder\"));\n}\n";
    assert_eq!(
        modals_outside_in("a.rs", planted, list),
        [
            "a.rs:2 (confirm)",
            "a.rs:3 (login)",
            "a.rs:12 ()",
            "a.rs:13 (folder)"
        ]
    );
}

/// Returns each modal in `text`, the source of `file`, whose name is not the last name of a
/// `||` term of `list`, the code of `App::modal_open`, as "file:line (name)". A modal that is
/// not named with `Id::unique("…")` is returned with an empty name. The call is read with its
/// lines joined, so a call that rustfmt splits over several lines is still seen.
fn modals_outside_in(file: &str, text: &str, list: &str) -> Vec<String> {
    // Only the last name counts, such as `asks_login` in `self.folder.asks_login()`. A word
    // before it, such as `folder` or `dialogs`, names what holds the dialog, not a dialog.
    let names: Vec<&str> = (list.split("||"))
        .map(|term| {
            let term = term.trim_end_matches(|c: char| c == '}' || c.is_whitespace());
            let term = term
                .trim_end_matches(".is_some()")
                .trim_end_matches(".is_empty()");
            let term = term.trim_end_matches("()");
            term.rsplit('.').next().unwrap_or_default()
        })
        .collect();
    let lines = code_lines(text);
    let raw: Vec<&str> = text.lines().collect();
    let end = tests_start(&lines);
    let mut wrong = Vec::new();
    for (i, line) in lines[..end].iter().enumerate() {
        // The code line says it is a call, not a word in a string, and the raw line has the name.
        let Some(at) = (line.contains("Modal::new("))
            .then(|| raw[i].find("Modal::new("))
            .flatten()
        else {
            continue;
        };
        // The call with its next lines joined, each without its indent.
        let call: String = (raw[i][at + "Modal::new(".len()..].chars())
            .chain(
                raw[i + 1..(i + 4).min(raw.len())]
                    .iter()
                    .flat_map(|l| l.trim().chars()),
            )
            .collect();
        let name = (call.strip_prefix("egui::").unwrap_or(&call))
            .strip_prefix("Id::unique(\"")
            .and_then(|rest| rest.split_once('"'))
            .map(|(name, _)| name);
        let whole = name.is_some_and(|n| names.contains(&n.replace([' ', '-'], "_").as_str()));
        if !whole {
            wrong.push(format!("{file}:{} ({})", i + 1, name.unwrap_or("")));
        }
    }
    wrong
}

/// Every module lives in the folder of what it does, so `src/` itself holds only main.rs, cli.rs
/// and one file for each folder. A folder's file holds its `//!` doc and its `mod` lines and
/// nothing else. A `pub use` there would let other files import a name through the folder, which
/// hides the module that defines it.
#[test]
fn modules_live_in_their_folder() {
    const ROOT: &[&str] = &["main.rs", "cli.rs"];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut wrong = Vec::new();
    for (path, text) in rust_sources() {
        if ROOT.contains(&path.as_str()) {
            continue;
        }
        // A folder's file is the one beside a folder of its name, at any depth.
        if !src.join(path.trim_end_matches(".rs")).is_dir() {
            if !path.contains('/') {
                wrong.push(format!("{path}: put it in the folder of what it does"));
            }
            continue;
        }
        let lines = code_lines(&text);
        for (i, line) in lines.iter().enumerate() {
            let name = without_qualifiers(line)
                .strip_prefix("mod ")
                .and_then(|l| l.strip_suffix(';'));
            let is_mod = name.is_some_and(|n| n.chars().all(|c| c == '_' || c.is_alphanumeric()));
            let is_cfg = line.starts_with("#[cfg(") && line.ends_with(")]") && !line.contains("] ");
            if !line.is_empty() && !is_mod && !is_cfg {
                wrong.push(format!(
                    "{path}:{}: a folder's file holds only mod lines",
                    i + 1
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A test that feeds `test_support::broken` is named `survives_broken_*`. The weekly run with
/// five million broken inputs (`.github/workflows/parsers.yml`) picks its tests by that name,
/// and it would skip one named otherwise. Every spelling of the call counts, imported or by its
/// whole path.
#[test]
fn broken_inputs_are_fed_by_survives_broken_tests() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        if file.ends_with("test_support.rs") {
            continue;
        }
        let mut function = String::new();
        for (i, line) in code_lines(&text).iter().enumerate() {
            if let Some(name) = function_name(line) {
                function = name.to_owned();
            }
            let calls = line.match_indices("broken(").any(|(at, _)| {
                let before = line[..at].chars().next_back();
                !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            });
            if calls && !function.starts_with("survives_broken") {
                wrong.push(format!("{file}:{} in {function}", i + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "test_support::broken fed outside a survives_broken_* test:\n{}",
        wrong.join("\n")
    );
}

/// What Glimt reads from outside its own code is read by a parser that a `survives_broken_*`
/// test feeds broken input: a file read whole, a program's output and a line from the socket
/// (`OUTSIDE_TEXT_READS`). So each file that reads such text has a `survives_broken_*` test of
/// its own, or the read says which test feeds its parser elsewhere, by that test's name in a
/// comment on it or just above it. A `.trashinfo` on a stick and a command on the socket were
/// read with no such test.
#[test]
fn outside_text_is_read_by_parsers_fed_broken_input() {
    let sources = rust_sources();
    let fuzzing_tests: HashSet<String> = (sources.iter())
        .flat_map(|(_, text)| code_lines(text))
        .filter_map(|line| function_name(&line).map(str::to_owned))
        .filter(|name| name.starts_with("survives_broken_"))
        .collect();
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        let lines = reads_without_fuzzing_test(text, &fuzzing_tests);
        wrong.extend(lines.iter().map(|line| format!("{file}:{line}")));
    }
    assert!(
        wrong.is_empty(),
        "outside text read with no survives_broken_* test of its parser (add one, or name the \
         test that feeds the parser in a comment on the read):\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines of `text` outside the tests that read outside text (`OUTSIDE_TEXT_READS`)
/// when `text` has no `survives_broken_*` test, unless a comment on the read's statement or
/// just above it names one of `fuzzing_tests`.
fn reads_without_fuzzing_test(text: &str, fuzzing_tests: &HashSet<String>) -> Vec<usize> {
    let (code, comments) = (code_lines(text), comment_lines(text));
    let end = tests_start(&code);
    let has_its_own = (code[end..].iter())
        .any(|l| function_name(l).is_some_and(|n| n.starts_with("survives_broken_")));
    if has_its_own {
        return Vec::new();
    }
    let names_a_test = |comment: &str| {
        (comment.match_indices("survives_broken_")).any(|(at, _)| {
            let name: String = (comment[at..].chars())
                .take_while(|&c| c.is_alphanumeric() || c == '_')
                .collect();
            fuzzing_tests.contains(&name)
        })
    };
    let mut found = Vec::new();
    for i in 0..end {
        if !OUTSIDE_TEXT_READS
            .iter()
            .any(|r| mentions_call(&code[i], r))
        {
            continue;
        }
        // Up to the statement's first line, then up the comment lines just above it.
        let mut first = i;
        while first > 0
            && !code[first - 1].trim().is_empty()
            && !code[first - 1].ends_with([';', '{', '}'])
        {
            first -= 1;
        }
        while first > 0
            && code[first - 1].trim().is_empty()
            && !comments[first - 1].trim().is_empty()
        {
            first -= 1;
        }
        if !(first..=i).any(|j| names_a_test(&comments[j])) {
            found.push(i + 1);
        }
    }
    found
}

/// The check above finds a read in a file without a `survives_broken_*` test, also one whose
/// comment names a test that is not there. It passes a read whose comment, on its statement
/// or above it, names a test there, and every read of a file with a test of its own.
#[test]
fn finds_outside_text_read_without_its_fuzzing_test() {
    let tests = HashSet::from(["survives_broken_files".to_owned()]);
    let text = "fn a() {\n    let t = read_text(p);\n    // Fed by survives_broken_gone.\n    \
        let u = read_limited(p);\n    // Fed by survives_broken_files.\n    let v = x\n        \
        .and_then(|p| read_text(p));\n    let w = short_output_of(\"lpstat\"); // survives_broken_files\n}\n";
    assert_eq!(reads_without_fuzzing_test(text, &tests), [2, 4]);
    let with_its_own =
        format!("{text}#[cfg(test)]\nmod tests {{\n    fn survives_broken_a() {{}}\n}}\n");
    assert!(reads_without_fuzzing_test(&with_its_own, &tests).is_empty());
}

/// A comment fits the 100 columns rustfmt keeps code to, which rustfmt does not wrap: a longer
/// one is read sideways, or wrapped by an editor in the middle of a word. Also one at the end
/// of a line of code.
#[test]
fn comments_fit_the_width() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        for (i, (line, code)) in text.lines().zip(code_lines(&text)).enumerate() {
            // Where the code ends, the rest of the line is a comment, not a string going on.
            let rest: String = line.chars().skip(code.chars().count()).collect();
            if line.chars().count() > 100 && rest.trim_start().starts_with("//") {
                wrong.push(format!("{file}:{}", i + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "comments over 100 columns:\n{}",
        wrong.join("\n")
    );
}

/// The files that the `install` and `cp` commands of a script put in place, each as its source
/// and where it goes, in the form `normalized_install` gives them. Comments are left out, and a
/// line that ends in a backslash goes on in the next. A destination is a folder when the command
/// names one with `-t`, ends it with a slash, or copies more than one source into it, and the
/// source's file name is then added to it.
fn installed_files(script: &str) -> HashSet<(String, String)> {
    let mut found = HashSet::new();
    let mut command = String::new();
    for line in script.lines() {
        // A line of a YAML list is a command too.
        let line = line.trim().trim_start_matches("- ");
        if line.starts_with('#') {
            continue;
        }
        if let Some(part) = line.strip_suffix('\\') {
            command.push_str(part);
            command.push(' ');
            continue;
        }
        command.push_str(line);
        let words: Vec<String> = command
            .split_whitespace()
            .map(|word| word.trim_matches('"').to_owned())
            .collect();
        command.clear();
        let Some((program, arguments)) = words.split_first() else {
            continue;
        };
        if program != "install" && program != "cp" {
            continue;
        }
        let mut folder = None;
        let mut paths = Vec::new();
        let mut arguments = arguments.iter();
        while let Some(argument) = arguments.next() {
            if argument == "-t" {
                folder = arguments.next().cloned();
            } else if !argument.starts_with('-') {
                paths.push(argument.clone());
            }
        }
        let folder = match folder {
            Some(folder) => folder,
            None => match paths.pop() {
                Some(last) if paths.len() == 1 && !last.ends_with('/') => {
                    found.insert(normalized_install(&paths[0], &last));
                    continue;
                }
                Some(last) => last,
                None => continue,
            },
        };
        for source in &paths {
            found.insert(normalized_install(source, &in_folder(&folder, source)));
        }
    }
    found
}

/// Returns where a file goes when it is put in a folder: the folder with the file's name.
fn in_folder(folder: &str, source: &str) -> String {
    let name = source.rsplit('/').next().unwrap_or(source);
    format!("{}/{name}", folder.trim_end_matches('/'))
}

/// Puts an installed file's source and destination in the form every package shares, so that
/// the packages' lists can be compared. The binary is built to target/<the target>/release in
/// the release workflow. A destination loses the prefix of its package (`/usr/`, the
/// AppImage's `$app/usr/`, the Flatpak's `/app/`), and a license goes to the documentation's
/// folder, where the .deb and the AppImage put it.
fn normalized_install(source: &str, destination: &str) -> (String, String) {
    let source = source.replace("target/$TARGET/release/", "target/release/");
    let mut destination = destination.to_owned();
    for prefix in ["$app/usr/", "/app/", "/usr/", "usr/"] {
        if let Some(rest) = destination.strip_prefix(prefix) {
            destination = rest.to_owned();
            break;
        }
    }
    if destination.starts_with("share/licenses/") {
        destination = in_folder("share/doc/glimt", &destination);
    }
    (source, destination)
}

/// The commands are read as commands: a file named only in a comment, or as part of a longer
/// name, is not installed, and a file put elsewhere is installed there, not where it belongs.
#[test]
fn installed_files_are_read_from_the_commands() {
    let script = "# install -Dm644 LICENSE /usr/share/doc/glimt/LICENSE\n\
        install -Dm644 -t \"$app/usr/share/doc/glimt\" assets/fonts/LICENSE-Inter.txt \\\n\
            THIRD-PARTY-LICENSES.txt\n\
        cp assets/glimt.desktop assets/glimt.svg \"$app/\"\n\
        install -Dm755 \"target/$TARGET/release/glimt\" \"$app/usr/bin/glimt\"\n";
    let found = installed_files(script);
    let pair = |source: &str, destination: &str| (source.to_owned(), destination.to_owned());
    assert!(!found.iter().any(|(source, _)| source == "LICENSE"));
    assert!(found.contains(&pair(
        "assets/fonts/LICENSE-Inter.txt",
        "share/doc/glimt/LICENSE-Inter.txt"
    )));
    assert!(found.contains(&pair(
        "THIRD-PARTY-LICENSES.txt",
        "share/doc/glimt/THIRD-PARTY-LICENSES.txt"
    )));
    assert!(found.contains(&pair("target/release/glimt", "bin/glimt")));
    // The icon at the AppImage's top is not the one installed with the other icons.
    assert!(!found.contains(&pair(
        "assets/glimt.svg",
        "share/icons/hicolor/scalable/apps/glimt.svg"
    )));
    assert_eq!(
        normalized_install(
            "LICENSE",
            "/app/share/licenses/io.github.thornbux.Glimt/LICENSE"
        ),
        normalized_install("LICENSE", "usr/share/doc/glimt/LICENSE")
    );
}

/// The .deb and the .rpm install the same files in the same places, and the AppImage and the
/// Flatpak each of them that is not documentation, also in the same places. The tar.gz holds
/// those files at its top. Five lists kept in step by this test, not by memory.
#[test]
fn packages_install_the_same_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
    let cargo = read("Cargo.toml");
    let deb = cargo.split_once("[package.metadata.deb]").unwrap().1;
    let (deb, rpm) = deb.split_once("[package.metadata.generate-rpm]").unwrap();
    let in_place = |source: &str, destination: &str| {
        if destination.ends_with('/') {
            normalized_install(source, &in_folder(destination, source))
        } else {
            normalized_install(source, destination)
        }
    };
    let deb: HashSet<(String, String)> = deb
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_once("[\"")?.1.split('"').collect();
            // The .deb's license-file is LICENSE, which it installs as its copyright file in
            // the documentation's folder.
            if line.starts_with("license-file") {
                return Some(in_place(fields[0], "usr/share/doc/glimt/LICENSE"));
            }
            Some(in_place(fields[0], fields.get(2)?))
        })
        .collect();
    let quoted = |line: &str, key: &str| -> Option<String> {
        Some(line.split_once(key)?.1.split('"').next()?.to_owned())
    };
    let rpm: HashSet<(String, String)> = rpm
        .lines()
        .filter_map(|line| {
            let source = quoted(line, "source = \"")?;
            Some(in_place(&source, &quoted(line, "dest = \"")?))
        })
        .collect();
    let mut differ: Vec<_> = deb.symmetric_difference(&rpm).collect();
    differ.sort();
    assert!(
        differ.is_empty(),
        "Cargo.toml: the .deb's and the .rpm's assets differ:\n{differ:?}"
    );
    let release = read(".github/workflows/release.yml");
    let step = |name: &str| {
        let at = release.find(&format!("- name: {name}\n")).unwrap();
        release[at..]
            .split("\n      - name: ")
            .next()
            .unwrap()
            .to_owned()
    };
    let tar = installed_files(&step("tar.gz"));
    let others = [
        ("the AppImage", installed_files(&step("AppImage"))),
        (
            "the Flatpak",
            installed_files(&read("flatpak/io.github.thornbux.Glimt.yml")),
        ),
    ];
    let docs = ["README.md", "CHANGELOG.md", "examples/"];
    let mut wrong = Vec::new();
    for (source, destination) in &rpm {
        if docs.iter().any(|d| source.starts_with(d)) {
            continue;
        }
        let file = (source.clone(), destination.clone());
        for (package, installed) in &others {
            if !installed.contains(&file) {
                wrong.push(format!("{package}: {source} to {destination}"));
            }
        }
        if !tar.contains(&(source.clone(), in_folder("$dir", source))) {
            wrong.push(format!("the tar.gz: {source}"));
        }
    }
    wrong.sort();
    assert!(wrong.is_empty(), "not installed:\n{}", wrong.join("\n"));
}

/// Every optional feature is in `full`, which the packages are built with, and has a row in
/// README's table. CI builds with --all-features, so a feature left out of `full` would pass
/// every check and still be missing from every package.
#[test]
fn full_has_every_feature() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
    let cargo = read("Cargo.toml");
    let readme = read("README.md");
    let features = cargo.split_once("\n[features]\n").unwrap().1;
    let features = features.split("\n[").next().unwrap();
    let names = features
        .lines()
        .filter_map(|l| Some(l.split_once(" = ")?.0));
    let full = features.lines().find(|l| l.starts_with("full = ")).unwrap();
    let mut wrong = Vec::new();
    for name in names.filter(|n| !["full", "test-hooks"].contains(n)) {
        if !full.contains(&format!("\"{name}\"")) {
            wrong.push(format!("Cargo.toml: {name} is not in full"));
        }
        if !readme.contains(&format!("\n| `{name}` |")) {
            wrong.push(format!(
                "README.md: {name} has no row in the features table"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The file list is drawn in two places at once, the side panel and the grid in the image area,
/// each in its own form. The functions that draw it take that form from `file_list`'s
/// parameters, so a setting read there would draw the side panel as the grid, or the other way.
/// The settings are read only where the side panel picks its form and where they are set, so a
/// helper the drawing calls cannot read them either, whatever the settings are called through.
#[test]
fn the_list_is_drawn_in_the_form_its_caller_asks() {
    const HOMES: &[&str] = &["side_panel", "set_thumbnails"];
    let lines = code_lines(&source("ui/file_list.rs"));
    let end = tests_start(&lines);
    let mut function = String::new();
    let mut wrong = Vec::new();
    for (i, line) in lines[..end].iter().enumerate() {
        if let Some(name) = function_name(line) {
            function = name.to_owned();
        }
        let setting = [".thumbnails", ".icon_grid"].iter().any(|s| {
            (line.match_indices(s)).any(|(at, _)| {
                let after = line[at + s.len()..].chars().next();
                !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        });
        if setting && !HOMES.contains(&function.as_str()) {
            wrong.push(format!("ui/file_list.rs:{} in {function}", i + 1));
        }
    }
    assert!(
        wrong.is_empty(),
        "the list's form read from the settings, not from file_list's parameters:\n{}",
        wrong.join("\n")
    );
}

/// The file list is drawn only by the side panel and the grid in the image area. A new view of
/// the list needs what each of them has, which the grid of 0.65.0 missed through five audit
/// rounds, so a third caller of `App::file_list` fails here until it is added with them. The
/// functions that `file_list` draws a row or a cell with are watched too, because a new view
/// could call them directly. Only the Pan view does, for the cells of a day's images. A cell
/// takes the clicks of a view with an order of its own itself (`file_cell`), and the list's
/// click is private to its module, so a view elsewhere selects only through these.
#[test]
fn the_list_is_drawn_by_known_views() {
    const VIEWS: &[(&str, &[(&str, &str)])] = &[
        (
            "file_list(",
            &[
                ("ui/file_list.rs", "side_panel"),
                ("ui/file_list.rs", "area_grid"),
                // The clipboard's own `file_list`, which is arboard's and draws nothing.
                ("ui/actions.rs", "copy_files"),
            ],
        ),
        ("file_row(", &[("ui/file_list.rs", "file_list")]),
        (
            "file_cell(",
            &[
                ("ui/file_list.rs", "file_list"),
                ("viewer/pan.rs", "pan_timeline"),
            ],
        ),
        ("row_clicked(", &[("ui/file_list.rs", "file_list")]),
    ];
    let wrong = outside_their_homes(VIEWS);
    assert!(
        wrong.is_empty(),
        "a new view of the list: give it everything in AGENTS.md's \"A new way to show the \
         list\", then add it to the views here:\n{}",
        wrong.join("\n")
    );
    let planted = "fn pan() {\n    let opened = self.file_list(ctx, ui, &mut a, &mut b, f);\n}\n";
    assert_eq!(
        outside_homes_in("viewer/pan.rs", planted, VIEWS),
        ["viewer/pan.rs:2 (file_list()"]
    );
    let planted = "fn strip() {\n    let row = self.file_row(ui, i, h, m, t);\n    \
        self.row_clicked(ctx, &row, i);\n    self.file_cell(ui, i, r, m);\n}\n";
    assert_eq!(
        outside_homes_in("viewer/view.rs", planted, VIEWS),
        [
            "viewer/view.rs:2 (file_row()",
            "viewer/view.rs:3 (row_clicked()",
            "viewer/view.rs:4 (file_cell()"
        ]
    );
}

/// Every widget drawn by hand that takes a click tells a screen reader what it is: a row or
/// cell of the list through `speak_item`, the image through `speak_image`, and the others with
/// `widget_info`. egui's own widgets do this themselves, but a widget drawn by hand says
/// nothing, and Orca was silent in the grid in the image area. The widget's response is bound
/// with `let`, and a later line of the same function speaks about that name, so another
/// widget's `widget_info` close by does not count, and one far below does.
#[test]
fn every_clickable_widget_drawn_by_hand_speaks() {
    let names = |line: &str, name: &str| {
        (line.match_indices(name)).any(|(at, _)| {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            !line[..at].chars().next_back().is_some_and(word)
                && !line[at + name.len()..].chars().next().is_some_and(word)
        })
    };
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let lines = code_lines(&text);
        let end = tests_start(&lines);
        for (i, line) in lines[..end].iter().enumerate() {
            if !takes_a_click(line) {
                continue;
            }
            // The statement's first line, as rustfmt may break a long one, and the last name
            // its `let` binds: `response` in `let (rect, response) = …`. The line before it
            // ends another statement or block, or is blank (a comment, as code_lines blanks
            // comments), or is an attribute.
            let ends =
                |l: &str| l.trim().is_empty() || l.trim_end().ends_with([';', '{', '}', ']']);
            let start = ((0..=i).rev())
                .take_while(|&k| k == i || !ends(&lines[k]))
                .last()
                .unwrap_or(i);
            let bound = (lines[start].trim_start().strip_prefix("let "))
                .and_then(|l| l.split(['=', ':']).next())
                .and_then(|l| {
                    l.trim()
                        .trim_end_matches(')')
                        .rsplit([',', '(', ' '])
                        .next()
                })
                .filter(|name| !name.is_empty());
            let speaks = bound.is_some_and(|name| {
                (lines[i + 1..end].iter())
                    .take_while(|l| function_name(l).is_none())
                    .any(|l| (l.contains("speak_") || l.contains("widget_info")) && names(l, name))
            });
            if !speaks {
                wrong.push(format!("{file}:{}", i + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a widget that takes a click with nothing for a screen reader:\n{}",
        wrong.join("\n")
    );
}

/// Every release in CHANGELOG.md has its compare link at the foot, and [Unreleased] compares
/// from the newest release, so each heading is a link. 0.70.0's version commit left both out.
#[test]
fn every_release_in_the_changelog_has_its_link() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let log = std::fs::read_to_string(root.join("CHANGELOG.md")).unwrap();
    let versions: Vec<&str> = (log.lines())
        .filter_map(|l| l.strip_prefix("## [")?.split(']').next())
        .filter(|v| *v != "Unreleased")
        .collect();
    let missing: Vec<&&str> = (versions.iter())
        .filter(|v| !log.contains(&format!("\n[{v}]: https://github.com/thornbux/glimt/")))
        .collect();
    assert!(missing.is_empty(), "no link at the foot for {missing:?}");
    let newest = versions.first().unwrap();
    let unreleased =
        format!("[Unreleased]: https://github.com/thornbux/glimt/compare/v{newest}...HEAD");
    assert!(
        log.contains(&unreleased),
        "[Unreleased] does not compare from v{newest}"
    );
}

/// A rename that later steps count on is on disk with its folder before they run: the function
/// that renames syncs the folder (`file_io::sync_folder_of` or `sync_folder`), or hands the
/// rename to `write_beside`, which does. Files were synced but their folders never were, so
/// after a power cut a move to a USB stick could lose both the source and its copy, and an older
/// sidecar come back. The renames listed here stand alone: one rename is one step, so a power
/// cut leaves the old name or the new one, and nothing after it counts on the new one. A new
/// rename is synced or added here with its reason. Each rename of `rename_never_over` returns a
/// `#[must_use] file_io::Renamed`, which is synced (`renamed.sync_folder_of`), taken into a
/// batch whose folder is synced once (`pending.add`, `PendingSync`), or said to stand alone with
/// the reason in code (`stands_alone(StandsAlone::…)`). The type stops a rename's result left
/// unused as a statement, but `let _ =` or a pattern that drops it still compiles, and so does a
/// batch dropped without `into_syncs`, which this check finds in the function that fills it. So
/// this check stays, and lists the three ways that hand their `Renamed` to their callers and
/// the thumbnail's raw rename, which stands alone outside the type. A
/// move through `put_file` counts as a rename here, because its move on one disk is a rename
/// that it does not sync: its caller does, once for the folder of all its moves. A copy
/// (`put_file(…, Transfer::Copy)`) is not a rename. Copies go through `put_file`, which syncs
/// before a move to another disk removes the source, and never through `std::fs::copy`. Clippy
/// refuses that, so a new one needs an allow and its row in `ALLOWED_RAW_CALLS`.
#[test]
fn renames_that_later_steps_count_on_are_synced() {
    const STANDING_ALONE: &[(&str, &str)] = &[
        ("files/file_io.rs", "rename_never_over"), // the rename itself, synced by its callers
        ("files/file_io.rs", "put_file"),          // its move on one disk, synced by its callers
        ("files/journal.rs", "rename_step"),       // a step, synced by `sync_folders` after
        ("images/thumbs.rs", "write_thumbnail"),   // a thumbnail, made again when it is lost
    ];
    let mut wrong = Vec::new();
    let mut renaming = Vec::new();
    for (file, text) in rust_sources() {
        for (function, synced) in renames_in(&text) {
            let listed = STANDING_ALONE.contains(&(file.as_str(), function.as_str()));
            if !synced && !listed {
                wrong.push(format!("{file}: {function}"));
            }
            renaming.push((file.clone(), function));
        }
    }
    for (file, function) in STANDING_ALONE {
        if !renaming.iter().any(|(f, s)| f == file && s == function) {
            wrong.push(format!(
                "{file}: {function} (listed, but renames nothing now)"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "a rename without its folder synced (file_io::sync_folder_of):\n{}",
        wrong.join("\n")
    );
}

/// A name is never removed on the belief that another name still holds the file, when that
/// belief rests on a look a share may answer from its cache. A share that did a step but lost
/// its answer still shows the old name, and removing the other name then removes the only one
/// left. So a file is linked under a second name only by `rename_never_over`, whose
/// `unlink_linked` takes the new name back only when the unlink surely removed nothing
/// (`unlink_was_refused`). Clippy refuses `std::fs::hard_link`, and its allows in
/// `rename_never_over` and in `link_socket`, which links Glimt's own socket, are rows of
/// `ALLOWED_RAW_CALLS`. And a second name of a file is removed only after
/// `same_file_by_opening`, never after `same_file`, a look. `save::SameFile`, which only
/// `same_file_by_opening` makes, removes it (`remove_second_name`). This check stays for a raw
/// removal under an `#[allow]` after `same_file`, which the type cannot stop, because a function
/// that already holds an allowed `remove_file` needs no new allow to look with `same_file` first.
#[test]
fn no_name_is_removed_on_a_cached_look() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let found = removals_after_a_look(&text);
        wrong.extend(
            found
                .into_iter()
                .map(|f| format!("{file}: {f} (same_file)")),
        );
    }
    assert!(
        wrong.is_empty(),
        "a name removed after same_file rather than same_file_by_opening:\n{}",
        wrong.join("\n")
    );
}

/// Whether a step on a name was done after it failed (a rename, a link or an unlink whose answer
/// a share lost) is judged in one place: by its error in `file_io::may_have_been_done`, and by
/// the names in `done_after_all`. The steps of file_io (`rename_never_over`, `put_file` and the
/// functions built on them) return a `file_io::StepError`, whose number and kind only file_io
/// sees, so the compiler keeps the rest of Glimt from judging their errors its own way. What
/// the type cannot hold is held here. The error numbers that `may_have_been_done_on` judges by
/// (EIO, ETIMEDOUT, ENOENT and the rest, read from the function itself) are named nowhere
/// outside file_io and the tests, as an unlink by `std::fs::remove_file` gives a plain
/// `std::io::Error`. file_io names some of them for calls that are no step, such as a folder's
/// sync. And no function that has a step's failure in hand looks at a name itself
/// (`steps_judged_by_looks`), as only `StepError::where_the_file_is` and `done_after_all` judge
/// a step by both of its names. Before, Save As judged a set-aside's NotFound by its own looks
/// at the two names, and a sidecar that a share's cache hid counted as none, and
/// `journal::finish_step` took a step for done when its old name was gone.
#[test]
fn steps_are_judged_done_in_one_place() {
    const JUDGE: &str = "may_have_been_done_on";
    let numbers = error_numbers_named_in(&code_lines(&source("files/file_io.rs")), JUDGE);
    assert!(numbers.len() > 15, "{numbers:?}");
    let outside: Vec<(String, Vec<String>)> = (rust_sources().into_iter())
        .filter(|(f, _)| f != "files/file_io.rs")
        .map(|(f, text)| (f, code_lines(&text)))
        .collect();
    let on_its_own: Vec<(&str, &str)> = (LOOK_ON_ITS_OWN.iter())
        .map(|(file, name, _)| (*file, *name))
        .collect();
    let mut wrong = steps_judged_by_looks(&outside, &on_its_own);
    // Each helper excused is one that the rule would find, so the list excuses nothing else.
    let unexcused = steps_judged_by_looks(&outside, &[]);
    for (_, name) in &on_its_own {
        if !unexcused
            .iter()
            .any(|w| w.ends_with(&format!(" through {name})")))
        {
            wrong.push(format!("LOOK_ON_ITS_OWN: {name} excuses nothing"));
        }
    }
    for (file, code) in outside {
        let in_test_code = test_code_lines(&code);
        for (i, line) in code[..tests_start(&code)].iter().enumerate() {
            for number in numbers.iter().filter(|_| !in_test_code[i]) {
                if names_word(line, number) {
                    wrong.push(format!("{file}:{} ({number})", i + 1));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "an error of a step judged outside file_io::may_have_been_done:\n{}",
        wrong.join("\n")
    );
}

/// Returns the looks at a name (`is_surely_gone`, `is_surely_there`, `is_followed_to`, and a
/// `file_io::Look` asked which answer it gave) in the functions of `sources` (each a file's
/// name and its `code_lines`), outside the tests, that
/// have a step's failure in hand: they call a step, name a `StepError` or a `Restoring` (whose
/// `Failed` passes a step's error on), or take an `std::io::Error` or `std::io::Result`, which
/// may be a step's error passed on. A share that lost a step's answer may have lost the file
/// too, or its cache may still show the old name, so only sure looks at both names tell where
/// the file is, and `StepError::where_the_file_is` and `done_after_all` make them. A function
/// that needs a look for something else puts it in a function of its own. Whole functions are
/// read, not lines, so that a guard that rustfmt splits over lines, a look a line after the
/// failure, and a function handed the error are found as well. A step is found by its name
/// alone, however it is imported (`trash(` after a `use`, or `trash::trash(`).
fn steps_judged_by_looks(
    sources: &[(String, Vec<String>)],
    on_its_own: &[(&str, &str)],
) -> Vec<String> {
    // A `Look` asked which answer it is, as a `Look` read only for a value of the file
    // (`look_through(p).metadata()`, its size or device) judges no step.
    const LOOKS: [&str; 6] = [
        "is_surely_gone",
        "is_surely_there",
        "is_followed_to",
        "Look::Gone",
        "Look::There",
        "Look::CannotTell",
    ];
    let helpers = helpers_that_look(sources, &LOOKS, on_its_own);
    let mut wrong: Vec<String> = Vec::new();
    for (file, code) in sources {
        let in_test_code = test_code_lines(code);
        let end = tests_start(code);
        for start in (0..end).filter(|&i| !in_test_code[i] && function_name(&code[i]).is_some()) {
            let last = block_end(code, start).unwrap_or(start).min(end - 1);
            let Some(first_failure) = failure_in_hand_from(code, start, last) else {
                continue;
            };
            let name = function_name(&code[start]).unwrap_or_default();
            for i in (start..=last).filter(|&i| !in_test_code[i]) {
                if LOOKS.iter().any(|look| names_word(&code[i], look)) {
                    wrong.push(format!("{file}:{} ({name})", i + 1));
                }
                // A look moved into a helper is a look all the same (#308), once a failure is in
                // hand: a helper's look before the first step, as at the name a step will take,
                // judges no failure.
                let through = (helpers.iter())
                    .filter(|(f, line, _)| f == file && *line == i + 1 && i > first_failure);
                for (_, _, helper) in through {
                    wrong.push(format!("{file}:{} ({name} through {helper})", i + 1));
                }
            }
        }
    }
    wrong.sort();
    wrong.dedup();
    wrong
}

/// Returns the line of `code`, a file's `code_lines`, from which the function on its lines
/// `start..=last` has a step's failure in hand: its first line when it is handed one (an
/// `std::io::Error` or `std::io::Result`, a `StepError`, a `Restoring` or a `StepLeft`), and
/// else the first line of its body that calls a step or names one of those types. Returns
/// `None` when it has none. A step is found by its name alone, however it is imported.
fn failure_in_hand_from(code: &[String], start: usize, last: usize) -> Option<usize> {
    const STEPS: [&str; 7] = [
        "rename_never_over",
        "put_file",
        "put_file_until_stopped",
        "put_file_back",
        "rename_step",
        "finish_step",
        "trash",
    ];
    let body = &code[start..=last];
    let opens = (body.iter()).position(|l| l.ends_with('{')).unwrap_or(0);
    let signature = body[..=opens].join(" ");
    let parameters = signature
        .rfind(") ->")
        .map_or(&signature[..], |at| &signature[..at]);
    let carries_failure = |l: &String| {
        STEPS.iter().any(|s| calls_by_name(l, s))
            || ["StepError", "Restoring", "StepLeft"]
                .iter()
                .any(|t| names_word(l, t))
    };
    // A parameter that is a failure, not a function that is given one or gives one back
    // (`on_back: &mut dyn FnMut(Restoring)`).
    let markers = [
        "io::Error",
        "io::Result",
        "StepError",
        "Restoring",
        "StepLeft",
    ];
    let handed_an_error = markers.iter().any(|t| {
        (parameters.match_indices(t)).any(|(at, _)| {
            let parameter = parameters[..at].rsplit(',').next().unwrap_or("");
            !parameter.contains("Fn") && !parameter.contains("->")
        })
    });
    match handed_an_error {
        true => Some(start),
        false => (start + opens + 1..=last).find(|&i| carries_failure(&code[i])),
    }
}

/// Returns whether `line` calls the function `name`, however it is imported: by its name alone
/// (`trash(` after a `use`), or by any path (`trash::trash(`, `super::trash(`). A longer name
/// that ends the same (`move_to_trash(`) is not the call.
fn calls_by_name(line: &str, name: &str) -> bool {
    (line.match_indices(&format!("{name}(")))
        .any(|(at, _)| !line[..at].chars().next_back().is_some_and(is_word_char))
}

/// Returns the names of the functions of `sources` (each a file's name and its `code_lines`),
/// outside the tests, that look at a name with one of `looks`, themselves or through the
/// functions they call, however deep, but for those named in `on_its_own` (`LOOK_ON_ITS_OWN`,
/// by file and name), whose looks are for something else than where a failed step left a file
/// (`steps_judged_by_looks`). A function that has a step's failure in hand is not followed
/// into, as `steps_judged_by_looks` checks it itself. Each is returned as the file and line
/// (from 1) of its call, and the helper's name. Before, only a helper that made the look itself
/// was found, so a look two calls down passed (#308).
fn helpers_that_look(
    sources: &[(String, Vec<String>)],
    looks: &[&str],
    on_its_own: &[(&str, &str)],
) -> Vec<(String, usize, String)> {
    let text: Vec<(String, String)> = (sources.iter())
        .map(|(file, code)| (file.clone(), code.join("\n")))
        .collect();
    let graph = CallGraph::new(&text);
    let on_its_own = |f: &Function| on_its_own.contains(&(f.file.as_str(), f.name.as_str()));
    let checked_itself = |f: &Function| {
        let code = &graph.lines[&f.file];
        failure_in_hand_from(code, *f.lines.start(), *f.lines.end()).is_some()
    };
    let calls: Vec<Vec<Call>> = (graph.functions.iter())
        .map(|f| match on_its_own(f) {
            true => Vec::new(),
            false => graph.calls_of(f),
        })
        .collect();
    let followed: Vec<Vec<Call>> = (graph.functions.iter().zip(&calls))
        .map(|(f, calls)| match checked_itself(f) {
            true => Vec::new(),
            false => (calls.iter())
                .map(|c| Call {
                    callee: c.callee,
                    text: c.text.clone(),
                    line: c.line,
                })
                .collect(),
        })
        .collect();
    let own: Vec<bool> = (graph.functions.iter())
        .map(|f| {
            let body = graph.lines[&f.file][f.lines.clone()].join("\n");
            !on_its_own(f) && looks.iter().any(|l| names_word(&body, l))
        })
        .collect();
    let reaches = reaching(&followed, own);
    let mut found = Vec::new();
    for (f, calls) in graph.functions.iter().zip(&calls) {
        for call in calls {
            let Some(g) = call.callee.filter(|&g| reaches[g]) else {
                continue;
            };
            found.push((f.file.clone(), call.line, graph.functions[g].name.clone()));
        }
    }
    found
}

/// Returns the error numbers (EIO, ENOENT, …) that the function `name` of `code`, a file's
/// `code_lines`, names.
fn error_numbers_named_in(code: &[String], name: &str) -> Vec<String> {
    let start = (code.iter()).position(|l| function_name(l) == Some(name));
    let Some((start, end)) = start.and_then(|s| Some((s, block_end(code, s)?))) else {
        return Vec::new();
    };
    let mut numbers: Vec<String> = (code[start..=end].iter())
        .flat_map(|l| l.split(|c: char| !is_word_char(c)))
        .filter(|w| w.len() > 2 && w.starts_with('E'))
        .filter(|w| w.chars().all(|c| c.is_ascii_uppercase()))
        .map(str::to_owned)
        .collect();
    numbers.sort();
    numbers.dedup();
    numbers
}

/// Returns, for each line of `code`, a file's `code_lines`, whether it is in an item or a
/// statement under `#[cfg(test)]`, which only the tests build.
fn test_code_lines(code: &[String]) -> Vec<bool> {
    let mut in_test_code = vec![false; code.len()];
    let mut i = 0;
    while i < code.len() {
        if code[i].trim() != "#[cfg(test)]" {
            i += 1;
            continue;
        }
        // Brackets count too, so that a signature over several lines does not end at its first
        // parameter.
        let (mut depth, mut j) = (0usize, i);
        while j + 1 < code.len() {
            j += 1;
            let line = code[j].trim();
            let opened = line.matches(['{', '(', '[']).count();
            depth = (depth + opened).saturating_sub(line.matches(['}', ')', ']']).count());
            in_test_code[j] = true;
            if depth == 0 && line.ends_with([';', '}', ',']) {
                break;
            }
        }
        i = j + 1;
    }
    in_test_code
}

/// Returns whether `line` holds `word` as a whole word, not as a part of a longer name, as EIO
/// is a part of EREMOTEIO.
fn names_word(line: &str, word: &str) -> bool {
    (line.match_indices(word)).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + word.len()..].chars().next();
        !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
    })
}

/// The rule finds an error number that `may_have_been_done_on` names, also in a guard and in a
/// longer path, but not as a part of a longer number, in a comment, or under `#[cfg(test)]`,
/// also where that is a function whose signature spans several lines.
#[test]
fn an_error_number_is_found_where_a_step_is_judged() {
    let code = code_lines(
        "fn may_have_been_done_on() {\n    use libc::{EIO, ENOENT, EREMOTEIO};\n}\n\
         fn judge(e: E) {\n    // EIO\n    #[cfg(test)]\n    let x = Some(libc::EIO);\n    \
         match e.raw_os_error() {\n        Some(libc::ENOENT) => {}\n        \
         Some(libc::EREMOTEIOX) => {}\n    }\n}\n\
         #[cfg(test)]\nfn hook(\n    e: E,\n) -> E {\n    Some(libc::EIO)\n}\n\
         fn after() {\n    Some(libc::EIO)\n}\n",
    );
    let numbers = error_numbers_named_in(&code, "may_have_been_done_on");
    assert_eq!(numbers, ["EIO", "ENOENT", "EREMOTEIO"]);
    let in_test_code = test_code_lines(&code);
    let found: Vec<usize> = (0..code.len())
        .filter(|&i| !in_test_code[i] && i > 2)
        .filter(|&i| numbers.iter().any(|n| names_word(&code[i], n)))
        .collect();
    assert_eq!(found, [8, 19]);
}

/// The rule finds a look at a name in a function that has a step's failure in hand, in the
/// forms that passed the rules of v0.97.0's first three rounds: a guard that rustfmt split onto
/// a line of its own, a look on the line after a let-else on the step, a function handed the
/// error passed on as an `std::io::Result` or a `Restoring::Failed`, a look at the old name
/// alone, at the new name alone and at both, on the call's own line, and in a function given a
/// `StepError`; and, since 0.99, a look two calls down and a step imported by its bare name
/// (`trash(`). It leaves alone a look in a function that has no failure of a step in hand, one
/// that returns an `std::io::Result`, and the tests.
#[test]
fn finds_a_step_judged_by_a_look_at_its_names() {
    let text = "fn split_guard(a: &Path, b: &Path) -> bool {
    match rename_step(a, b) {
        Err(_)
            if crate::files::file_io::is_surely_gone(&the_old_name_of_the_file) =>
        {
            true
        }
        _ => false,
    }
}
fn let_else(last: &TrashEntry) {
    let Err(e) = rename_never_over(&last.from, &last.file) else {
        return;
    };
    if is_surely_gone(&last.from) {}
}
fn settled(r: std::io::Result<()>, a: &Path) -> bool {
    r.is_err() && is_surely_gone(a)
}
fn on_back(step: Restoring) -> bool {
    matches!(step, Restoring::Failed(a, _, _) if is_followed_to(a))
}
fn finish(a: &Path, b: &Path) -> bool {
    match put_file(a, b, Transfer::Move) {
        Err(_) if !is_surely_there(a) => true,
        Err(_) if is_surely_gone(a) && is_surely_there(b) => true,
        _ => false,
    }
}
fn back(side: &TrashEntry, e: &StepError) -> bool {
    e.may_have_been_done() && is_surely_gone(&side.from)
}
fn quick(a: &Path, b: &Path) -> bool {
    put_file_back(a, b, Transfer::Move).is_err_and(|_| is_surely_gone(a))
}
fn read(path: &Path) -> std::io::Result<bool> {
    std::fs::read(path).map(|_| is_surely_gone(path))
}
fn free(path: &Path) -> bool {
    std::fs::read(path).is_err() && is_surely_gone(path)
}
fn looked(a: &Path) -> bool {
    is_surely_gone(a)
}
fn through(a: &Path, b: &Path) -> bool {
    let before = looked(b);
    let failed = rename_step(a, b).is_err();
    before && failed && looked(a)
}
fn deeper(a: &Path) -> bool {
    looked(a)
}
fn two_down(a: &Path, b: &Path) -> bool {
    let failed = rename_step(a, b).is_err();
    failed && deeper(a)
}
fn trashed(a: &Path) -> bool {
    let failed = trash(&[a]);
    !failed.is_empty() && is_surely_gone(a)
}
fn looked_again(a: &Path, b: &Path) -> bool {
    let failed = rename_step(a, b).is_err();
    failed && matches!(file_io::look_at(a), file_io::Look::Gone(_))
}
#[cfg(test)]
mod tests {
    fn t() {
        assert!(rename_step(a, b).is_err() && is_surely_gone(a));
    }
}
";
    let sources = [("a.rs".to_owned(), code_lines(text))];
    assert_eq!(
        steps_judged_by_looks(&sources, &[]),
        [
            "a.rs:15 (let_else)",
            "a.rs:18 (settled)",
            "a.rs:21 (on_back)",
            "a.rs:25 (finish)",
            "a.rs:26 (finish)",
            "a.rs:31 (back)",
            "a.rs:34 (quick)",
            "a.rs:4 (split_guard)",
            "a.rs:48 (through through looked)",
            "a.rs:55 (two_down through deeper)",
            "a.rs:59 (trashed)",
            "a.rs:63 (looked_again)",
        ]
    );
    // An excuse holds for the helper of its file only.
    let excused = steps_judged_by_looks(&sources, &[("a.rs", "looked")]);
    assert!(
        !excused.iter().any(|w| w.contains(" through ")),
        "{excused:?}"
    );
    let elsewhere = steps_judged_by_looks(&sources, &[("b.rs", "looked")]);
    assert!(
        elsewhere.contains(&"a.rs:55 (two_down through deeper)".to_owned()),
        "{elsewhere:?}"
    );
}

/// A path through an opened folder (`file_io::path_through`, `/proc/self/fd/N/…`) is used only
/// in the modules that show every path through `file_io::shown_path`, which names it by the
/// folder's own path. The trash at the top of a disk is reached through such a path, and the
/// text of an unlink that may have been done named `/proc/self/fd/12/files/a.jpg`, which the
/// user cannot open, in the one message whose job is to say where the file is. Questions about
/// the file system such a path is on are answered by the folder's own path in
/// `file_io::mount_holding`, which `a_path_through_an_opened_folder_is_asked_and_shown_by_its_name`
/// holds.
#[test]
fn paths_through_a_descriptor_are_shown_by_their_names() {
    const SHOWN_BY_NAME: [&str; 2] = ["files/file_io.rs", "files/trash.rs"];
    let homes: Vec<(&str, &str)> = SHOWN_BY_NAME.iter().map(|f| (*f, "")).collect();
    let mut wrong = outside_their_homes(&[("path_through(", &homes)]);
    for (file, text) in rust_sources() {
        if SHOWN_BY_NAME.contains(&file.as_str()) {
            wrong.extend(paths_made_into_text(&file, &text));
        }
    }
    assert!(
        wrong.is_empty(),
        "a path through a descriptor used outside the modules that show paths by their names, \
         or a path shown there without file_io::shown_path:\n{}",
        wrong.join("\n")
    );
}

/// A file's or folder's name or path is made into text for the user only through
/// `format::escaped_name`, which writes its control characters and marks of direction as
/// escapes. `display` is the method that makes a path into text for the user, so it is used
/// nowhere. A path's text for another use, such as a line of Glimt's own file or a path sent
/// to a window, is its `to_string_lossy`, which never reaches text for the user
/// (`names_given_to_the_user_raw`). Before, a file named with line breaks added a sentence of
/// its own to the delete question, and U+202E showed a name reversed (#189). Until 0.99, a
/// name's `to_string_lossy` given to a label or a `tf!` passed.
/// Risk: a name from the disk reaches the user unescaped.
#[test]
fn names_are_shown_through_one_function() {
    let mut wrong = outside_their_homes(&[(".display(", &[]), ("::display", &[])]);
    wrong.extend(names_given_to_the_user_raw(&rust_sources()));
    assert!(
        wrong.is_empty(),
        "a name or path shown without format::escaped_name:\n{}",
        wrong.join("\n")
    );
}

/// Returns every call by which a text reaches the user, each with where it reaches the user:
/// those of `TEXT_FOR_THE_USER`, and the crate's own functions of `sources` that tell the user
/// what they are given (`tellers_in`). The tuple variants of an enum that holds one of
/// `TOLD_TYPES` are on it too (`Told::Notice`). A method is on it as `Type::name(`, and as
/// `.name(` when every method of the crate of that name tells, as a call by its name alone may
/// be any of them. An associated function is on it as `Type::name(`, and a free function as
/// `name(` when every free function of that name tells. So a new way of telling the user is
/// found without being added by hand.
pub(crate) fn texts_for_the_user(sources: &[(String, String)]) -> Vec<(String, Reaches)> {
    let mut fixed: std::collections::HashMap<String, Reaches> = (TEXT_FOR_THE_USER.iter())
        .flat_map(|(reaches, calls)| calls.iter().map(|c| (c.to_string(), *reaches)))
        .collect();
    for (_, text) in sources {
        let variants = told_variants(&code_lines(text));
        fixed.extend(variants.into_iter().map(|v| (v, Reaches::Window)));
    }
    let modules = modules_of(sources);
    let functions = tellers_in(sources);
    let mut levels: Vec<Option<Reaches>> = (functions.iter())
        .map(|f| (f.told_by_types != ToldByTypes::Nothing).then_some(Reaches::Window))
        .collect();
    // A function that tells only the values of `TOLD_TYPES` it takes shows no text given whole.
    let told_values_only: HashSet<&String> = (functions.iter())
        .filter(|f| f.told_by_types == ToldByTypes::ToldValuesOnly)
        .flat_map(|f| &f.calls)
        .collect();
    loop {
        let takers = calls_that_tell(&fixed, &functions, &levels);
        let at_least = |least: Reaches| -> HashSet<String> {
            (takers.iter())
                .filter(|(_, reaches)| **reaches >= least)
                .map(|(call, _)| call.clone())
                .collect()
        };
        let shown = at_least(Reaches::Window);
        let (in_text, printed) = (at_least(Reaches::InWindowText), at_least(Reaches::Terminal));
        // A translation's own text is a literal, and its other arguments are values put into it.
        let shown_as_given: HashSet<String> = (shown.iter())
            .filter(|call| !["tr(", "tf!("].contains(&call.as_str()))
            .filter(|call| !told_values_only.contains(call))
            .cloned()
            .collect();
        let mut changed = false;
        for (f, level) in functions.iter().zip(levels.iter_mut()) {
            let reaches = match () {
                _ if given_whole_to(f, &shown_as_given, &modules) => Some(Reaches::Window),
                _ if given_inside(f, &in_text, &modules) => Some(Reaches::InWindowText),
                _ if given_inside(f, &printed, &modules) => Some(Reaches::Terminal),
                _ => None,
            };
            if reaches > *level {
                (*level, changed) = (reaches, true);
            }
        }
        if !changed {
            let mut takers: Vec<(String, Reaches)> = takers.into_iter().collect();
            takers.sort_by(|a, b| a.0.cmp(&b.0));
            return takers;
        }
    }
}

/// Returns whether function `f` gives a parameter of its own whole to a call of `calls`, as an
/// argument of its own, as in `ui.label(text)` or `Told::Notice(text)`. `modules` are the
/// crate's modules (`modules_of`).
fn given_whole_to(f: &Teller, calls: &HashSet<String>, modules: &HashSet<String>) -> bool {
    let is_a_parameter = |argument: &str| {
        let mut argument = argument.trim().trim_start_matches(['&', '*']);
        argument = argument.strip_prefix("mut ").unwrap_or(argument);
        let ends = [
            ".into()",
            ".to_owned()",
            ".to_string()",
            ".clone()",
            ".as_str()",
            ".as_ref()",
        ];
        while let Some(shorter) = ends.iter().find_map(|end| argument.strip_suffix(end)) {
            argument = shorter;
        }
        f.names.iter().any(|n| n == argument)
    };
    let body = without_escaped_names(&f.body);
    (text_for_the_user_in(&body, calls, modules).into_iter()).any(|span| {
        (call_arguments(&body, span.start).into_iter()).any(|a| is_a_parameter(&body[a]))
    })
}

/// Returns whether function `f` gives a parameter of its own to a call of `calls` anywhere in
/// its arguments, such as a value of a `tf!` or a `format!`. A parameter given through
/// `escaped_name` or `shown_path` is given escaped, which is how a name is shown. `modules` are
/// the crate's modules (`modules_of`).
fn given_inside(f: &Teller, calls: &HashSet<String>, modules: &HashSet<String>) -> bool {
    let body = without_escaped_names(&f.body);
    (text_for_the_user_in(&body, calls, modules).into_iter()).any(|span| {
        (body[span].split(|c: char| !is_word_char(c))).any(|word| f.names.iter().any(|n| n == word))
    })
}

/// Returns `code` with the arguments of each `escaped_name` and `shown_path` blanked, as what
/// they are given is shown escaped.
fn without_escaped_names(code: &str) -> String {
    let mut code = code.to_owned();
    for call in ["escaped_name(", "shown_path("] {
        let starts: Vec<usize> = (code.match_indices(call))
            .filter(|(at, _)| !code[..*at].ends_with(is_word_char))
            .map(|(at, _)| at + call.len())
            .collect();
        for from in starts {
            let end = call_end(&code, from);
            let blank = " ".repeat(code[from..end].len());
            code.replace_range(from..end, &blank);
        }
    }
    code
}

/// Returns the names of the crate's modules, by the paths of the files of `sources`, and
/// `crate`, `super` and `self`, by which a call names a function of the crate.
fn modules_of(sources: &[(String, String)]) -> HashSet<String> {
    let mut modules: HashSet<String> = ["crate", "super", "self"].map(str::to_owned).into();
    for (file, _) in sources {
        let path = file.trim_end_matches(".rs");
        modules.extend(path.split('/').map(str::to_owned));
    }
    modules
}

/// Returns the functions of `sources`, each with what `texts_for_the_user` judges it by
/// (`Teller`). A function tells what it is given by its types alone when it takes one of
/// `TOLD_TYPES` (`save_failed`, `give_error`, `send_failed_write`, `tell_failed_write`,
/// `speak_notice`), or is one of those types' own and takes anything (`Notice::give`,
/// `Failure::because`). `texts_for_the_user` finds the others, which pass a parameter on to a
/// call that shows or prints it, however deep (`speak_item`).
fn tellers_in(sources: &[(String, String)]) -> Vec<Teller> {
    let is_told_type = |text: &str| {
        (text.split(|c: char| !is_word_char(c))).any(|word| TOLD_TYPES.contains(&word))
    };
    let mut functions = Vec::new();
    for (file, text) in sources {
        let code = code_lines(text);
        for f in functions_in(file, &code) {
            // The `ui` a widget is drawn in is no text, though it is passed to every widget.
            let names: Vec<String> = (parameters(&f, &code).into_iter())
                .filter(|name| name != "ui")
                .collect();
            let takes_told_type = (parameter_texts(&f, &code).iter()).any(|p| {
                p.split_once(':')
                    .is_some_and(|(_, kind)| is_told_type(kind))
            });
            let is_told_types_own = (f.owner.as_deref()).is_some_and(|o| TOLD_TYPES.contains(&o));
            let told_by_types = match () {
                _ if is_told_types_own && !names.is_empty() => ToldByTypes::AllItTakes,
                _ if takes_told_type => ToldByTypes::ToldValuesOnly,
                _ => ToldByTypes::Nothing,
            };
            functions.push(Teller {
                calls: ways_called(&f, &code),
                names,
                body: code[f.lines.clone()].join("\n"),
                told_by_types,
            });
        }
    }
    functions
}

/// Returns the ways function `f`, whose file's `code_lines` are `code`, is called: a method as
/// `.name(` and `Type::name(`, an associated function as `Type::name(` and a free function as
/// `name(`.
fn ways_called(f: &Function, code: &[String]) -> Vec<String> {
    let takes_self = parameter_texts(f, code).first().is_some_and(|p| {
        !p.contains(':') && p.split(|c: char| !is_word_char(c)).any(|w| w == "self")
    });
    match &f.owner {
        Some(owner) if takes_self => vec![format!(".{}(", f.name), format!("{owner}::{}(", f.name)],
        Some(owner) => vec![format!("{owner}::{}(", f.name)],
        None => vec![format!("{}(", f.name)],
    }
}

/// Returns the calls of `fixed` and those of `functions` whose `levels` say they tell, each
/// with where its text reaches the user. A call that several functions may be called by, such
/// as `.send(` or `find(`, tells only when every one of them does, and as far as the least.
fn calls_that_tell(
    fixed: &std::collections::HashMap<String, Reaches>,
    functions: &[Teller],
    levels: &[Option<Reaches>],
) -> std::collections::HashMap<String, Reaches> {
    let mut by_call: std::collections::HashMap<&str, Option<Reaches>> = Default::default();
    for (f, level) in functions.iter().zip(levels) {
        for call in &f.calls {
            let least = by_call.entry(call).or_insert(*level);
            *least = (*least).min(*level);
        }
    }
    let mut takers = fixed.clone();
    for (call, least) in by_call {
        if let Some(reaches) = least.filter(|r| fixed.get(call).is_none_or(|f| f < r)) {
            takers.insert(call.to_owned(), reaches);
        }
    }
    takers
}

/// Returns the tuple variants, as `Type::Variant(`, of each enum in `code`, a file's
/// `code_lines`, that holds one of `TOLD_TYPES` (`Told::Notice(`), as what it holds is told
/// to the user.
fn told_variants(code: &[String]) -> Vec<String> {
    let end = tests_start(code);
    let mut found = Vec::new();
    for (i, line) in code[..end].iter().enumerate() {
        let Some(name) = without_qualifiers(line).strip_prefix("enum ") else {
            continue;
        };
        let name = name.split([' ', '<', '{']).next().unwrap_or_default();
        let body: Vec<&String> = code[i + 1..end].iter().take_while(|l| *l != "}").collect();
        let holds_told_type = body
            .iter()
            .any(|l| (l.split(|c: char| !is_word_char(c))).any(|word| TOLD_TYPES.contains(&word)));
        if !holds_told_type || line.starts_with(' ') {
            continue;
        }
        for variant in &body {
            let Some((variant, _)) = variant.trim().split_once('(') else {
                continue;
            };
            if !variant.is_empty() && variant.chars().all(is_word_char) {
                found.push(format!("{name}::{variant}("));
            }
        }
    }
    found
}

/// Returns the spans of the arguments in `code` that are taken as text for the user by a call
/// of `takers` (`texts_for_the_user`), matched by the path it is called by
/// (`self.notice.give(` is a call of `.give(`, `crate::tr(` one of `tr(`). A function is named
/// by its name alone only through a path of the crate, one of `modules` (`modules_of`):
/// `fs::write(` is no call of `write(`.
fn text_for_the_user_in(
    code: &str,
    takers: &HashSet<String>,
    modules: &HashSet<String>,
) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    for (open, path) in calls_in(code) {
        // The path from each of its parts on: `.give` of `notice.give`, `errors.push` of
        // `self.errors.push`, `tr` of `lang::tr` and `Window::new` of `egui::Window::new`. A
        // method's name alone names no function.
        let mut starts = vec![0];
        for (k, c) in path.char_indices() {
            if c == '.' {
                starts.push(k);
                if path[k + 1..].contains('.') {
                    starts.push(k + 1);
                }
            } else if let Some(rest) = path[k..].strip_prefix("::") {
                let segment = path[..k].rsplit([':', '.']).next().unwrap_or_default();
                if rest.contains([':', '.']) || modules.contains(segment) {
                    starts.push(k + 2);
                }
            }
        }
        let is_taker = (starts.into_iter())
            .any(|k| k < path.len() && takers.contains(&format!("{}(", &path[k..])));
        if is_taker {
            spans.push(open + 1..call_end(code, open + 1));
        }
    }
    spans
}

/// Returns the spans of the arguments in `code` of the widgets it draws: a method of `ui`
/// (`ui.label(`), and any call that takes `ui` first, as a widget of the crate does.
fn widgets_of_ui_in(code: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    for (open, path) in calls_in(code) {
        let from = open + 1;
        let takes_ui_first = (code[from..].trim_start().strip_prefix("ui"))
            .is_some_and(|rest| rest.trim_start().starts_with(','));
        let is_ui_method = (path.rsplit_once('.'))
            .is_some_and(|(owner, _)| owner == "ui" || owner.ends_with(".ui"));
        if is_ui_method || takes_ui_first {
            spans.push(from..call_end(code, from));
        }
    }
    spans
}

/// Returns where each `(` of `code` opens, with the path written before it (`self.notice.give`,
/// `crate::tf!`, or nothing for a bracket of its own), leaving out a function's definition.
fn calls_in(code: &str) -> Vec<(usize, &str)> {
    let mut calls = Vec::new();
    for (open, _) in code.match_indices('(') {
        let before = &code[..open];
        let path_start = before
            .trim_end_matches(|c: char| is_word_char(c) || matches!(c, ':' | '.' | '!'))
            .len();
        if !before[..path_start].ends_with("fn ") {
            calls.push((open, before[path_start..].trim_start_matches(['!', ':'])));
        }
    }
    calls
}

/// Returns the places in `sources`, outside the tests and `format::escaped_name`, where the
/// lossy text of a path or a name is given to text for the user (`lossy_names_shown_in`). A
/// function that returns such a text is followed to its callers, however deep, as what they get
/// from it is lossy too. A call that several functions may be called by, such as `.name(`,
/// gives a lossy text only when each of them does.
fn names_given_to_the_user_raw(sources: &[(String, String)]) -> Vec<String> {
    let takers: HashSet<String> = (texts_for_the_user(sources).into_iter())
        .map(|(call, _)| call)
        .collect();
    let modules = modules_of(sources);
    // Each function by its file and its first line, with the ways it is called.
    let mut functions: Vec<(String, usize, Vec<String>)> = Vec::new();
    for (file, text) in sources {
        let code = code_lines(text);
        for f in functions_in(file, &code) {
            functions.push((file.clone(), *f.lines.start(), ways_called(&f, &code)));
        }
    }
    let mut gives_lossy = vec![false; functions.len()];
    loop {
        let mut by_call: std::collections::HashMap<&str, bool> = Default::default();
        for ((_, _, calls), gives) in functions.iter().zip(&gives_lossy) {
            for call in calls {
                *by_call.entry(call).or_insert(*gives) &= *gives;
            }
        }
        let helpers: HashSet<String> = (by_call.into_iter())
            .filter(|(_, gives)| *gives)
            .map(|(call, _)| call.to_owned())
            .collect();
        let (mut wrong, mut changed) = (Vec::new(), false);
        for (file, text) in sources {
            let (shown, returning) = lossy_names_shown_in(file, text, &takers, &helpers, &modules);
            wrong.extend(shown);
            for line in returning {
                let at = (functions.iter()).position(|(f, start, _)| f == file && *start == line);
                if let Some(at) = at.filter(|&at| !gives_lossy[at]) {
                    (gives_lossy[at], changed) = (true, true);
                }
            }
        }
        if !changed {
            return wrong;
        }
    }
}

/// Returns the places in `text`, of `file`, outside the tests and `format::escaped_name`, where
/// the lossy text of a path or a name (`to_string_lossy`, `to_str` or `into_string`, in each
/// spelling that `methods_named` finds, or a call of one of `helpers`, which return one) is
/// given to text for the user: to a call of `takers`, a method of `ui` or a function that takes
/// `ui` first (`text_for_the_user_in` in `modules`, `widgets_of_ui_in`). The text is followed
/// through every `let` of its function that binds it, also into a text made with it
/// (`format!`, by an argument or by its name in braces). A name given to `escaped_name` or
/// `shown_path` is shown escaped. A lossy text for another use, such as a lock file's name, a
/// key or a field to edit, reaches none of these, and one that is only tested (`.contains(…)`)
/// makes no text.
/// Returns also the first lines of the functions of `text` that return a text and give back
/// such a lossy one. The error of a `Result` is not what such a function returns, as it is told
/// where it is made (`Err(`).
fn lossy_names_shown_in(
    file: &str,
    text: &str,
    takers: &HashSet<String>,
    helpers: &HashSet<String>,
    modules: &HashSet<String>,
) -> (Vec<String>, Vec<usize>) {
    const LOSSY: [&str; 3] = ["to_string_lossy", "to_str", "into_string"];
    const TESTS: [&str; 6] = [
        ".contains(",
        ".starts_with(",
        ".ends_with(",
        ".is_empty(",
        "==",
        "!=",
    ];
    let (code, literals) = (code_lines(text), literal_lines(text));
    let end = tests_start(&code);
    let statements = statements(text);
    let (mut wrong, mut returning) = (Vec::new(), Vec::new());
    let mut lossy_names: Vec<String> = Vec::new();
    let (mut function, mut first_line, mut returns_text) = (String::new(), 0, false);
    for (k, (i, statement)) in statements.iter().enumerate() {
        if let Some(name) = function_name(&code[*i]) {
            (function, first_line) = (name.to_owned(), *i);
            lossy_names.clear();
            let returned = statement.rsplit_once("->").map_or("", |(_, r)| r);
            // A `Result`'s value, up to the comma before its error.
            let returned = match returned.split_once("Result<") {
                Some((_, inside)) => {
                    let mut depth = 0usize;
                    let end = (inside.char_indices()).find(|&(_, c)| match c {
                        '<' | '(' => {
                            depth += 1;
                            false
                        }
                        '>' | ')' | ',' if depth == 0 => true,
                        '>' | ')' => {
                            depth -= 1;
                            false
                        }
                        _ => false,
                    });
                    &inside[..end.map_or(inside.len(), |(at, _)| at)]
                }
                None => returned,
            };
            returns_text = (returned.split(|c: char| !is_word_char(c)))
                .any(|w| ["String", "str", "Cow"].contains(&w));
        }
        if function == "escaped_name" {
            continue;
        }
        // A name given to `escaped_name` or `shown_path` is shown escaped.
        let statement = &without_escaped_names(statement);
        // The literals of the statement's lines, where a name in braces is a text made with it.
        let next = statements.get(k + 1).map_or(end, |(j, _)| *j);
        let in_braces = literals[*i..next.max(*i + 1)].join(" ");
        let names_in_braces = (lossy_names.iter()).any(|n| {
            in_braces.contains(&format!("{{{n}}}")) || in_braces.contains(&format!("{{{n}:"))
        });
        // A lossy text that is only tested (`.contains(…)`, `==`) makes no text.
        let is_lossy = |part: &str| {
            (LOSSY.iter())
                .flat_map(|m| {
                    methods_named(part, m)
                        .into_iter()
                        .map(move |at| at + m.len())
                })
                .any(|after| {
                    let rest = part[after..].strip_prefix("()").unwrap_or(&part[after..]);
                    !TESTS.iter().any(|t| rest.trim_start().starts_with(t))
                })
                || (part.split(|c: char| !is_word_char(c)))
                    .any(|w| lossy_names.iter().any(|n| n == w))
                || !text_for_the_user_in(part, helpers, modules).is_empty()
        };
        let mut spans = text_for_the_user_in(statement, takers, modules);
        spans.extend(widgets_of_ui_in(statement));
        if spans.iter().any(|span| is_lossy(&statement[span.clone()]))
            || (!spans.is_empty() && names_in_braces)
        {
            wrong.push(format!("{file}:{} (lossy text shown)", i + 1));
        }
        // A statement that may be the function's value: one that `return`s, or an expression
        // that ends no statement and opens no block, such as its last line or a `match` arm.
        let trimmed = statement.trim();
        let gives_back = trimmed.starts_with("return ")
            || !(trimmed.starts_with("let ") || trimmed.ends_with([';', '{', '}']));
        if returns_text && gives_back && (is_lossy(statement) || names_in_braces) {
            returning.push(first_line);
        }
        // A `let` that binds a lossy text, or a text made with one, carries it on.
        let Some((pattern, value)) =
            (statement.trim_start().strip_prefix("let ")).and_then(|rest| rest.split_once('='))
        else {
            continue;
        };
        if is_lossy(value) || names_in_braces {
            let pattern = pattern.split(':').next().unwrap_or(pattern);
            let bound = (pattern.split(|c: char| !is_word_char(c)))
                .filter(|w| !w.is_empty() && *w != "mut");
            lossy_names.extend(bound.map(str::to_owned));
        }
    }
    (wrong, returning)
}

/// The check above finds a name's lossy text given to a widget, to a `tf!`, to a function that
/// takes `ui` first through a text made with it by name, to a failure and to a hover text. It
/// leaves one made into a lock file's name or given to a field to edit, and the one in
/// `escaped_name`. Before, only `display` was found, so each of these passed (audit 0.99.0).
/// Risk: a lossy name given to a widget, a `tf!` or a failure passes the check above.
#[test]
fn finds_a_lossy_name_shown() {
    let text = "fn label(ui: &mut Ui, p: &Path) {\n    \
        ui.label(p.file_name().unwrap_or_default().to_string_lossy());\n}\n\
        fn told(p: &Path) -> String {\n    tf!(\"{name} is gone\", name = p.to_string_lossy())\n}\n\
        fn bound(ui: &mut Ui, p: &Path) {\n    let name = p.file_name()?.to_string_lossy();\n    \
        let text = format!(\"{name}!\");\n    button_enabled(ui, true, &text);\n}\n\
        fn failure(p: &Path) -> Failure {\n    \
        Failure::from(format!(\"{}: gone\", p.to_string_lossy()))\n}\n\
        fn lock(p: &Path) -> Option<PathBuf> {\n    let name = p.file_name()?.to_string_lossy();\n    \
        Some(p.with_file_name(format!(\".{name}.lock\")))\n}\n\
        fn kept(p: &Path) {\n    self.ask(Prompt::Rename, p.to_string_lossy().into_owned());\n}\n\
        fn escaped_name(name: &OsStr) -> String {\n    tf!(\"{n}\", n = name.to_string_lossy())\n}\n\
        fn hover(r: Response, p: &Path) {\n    r.on_hover_text(p.to_str().unwrap_or_default());\n}\n\
        fn fat(name: &OsStr, fat: Option<&str>) -> String {\n    \
        let kind = fat.filter(|_| name.to_string_lossy().contains(\":\"))?;\n    \
        tf!(\"A {kind} file system\", kind)\n}\n";
    assert_eq!(
        names_given_to_the_user_raw(&[("a.rs".to_owned(), text.to_owned())]),
        [
            "a.rs:2 (lossy text shown)",
            "a.rs:5 (lossy text shown)",
            "a.rs:10 (lossy text shown)",
            "a.rs:13 (lossy text shown)",
            "a.rs:26 (lossy text shown)",
        ]
    );
}

/// The check above also finds a name's lossy text told in each way a file job or a thread
/// tells the user: kept with a job's errors, returned as an error or put in one, given to
/// `save_failed`, a `Told` or a `NoticeSender`, said by a screen reader, put in the window's
/// title or in a hover text of another kind, and given to a function of the crate that tells
/// what it is given, also one found only through another such function. It follows a lossy
/// text that a function returns to its caller, however deep, and leaves one that goes through
/// `escaped_name`. The list it reads tells a text
/// shown as its own from one shown inside another text, one printed and one put into an error.
/// Before, it looked for a fixed list of ten calls in one function at a time, and every one of
/// these passed (audit 0.99.0, R2-2).
/// Risk: a raw name reaches the user through an error, a thread's notice or speech unseen.
#[test]
fn finds_a_lossy_name_told_in_every_way() {
    let library = "pub struct Failure {\n    heading: String,\n}\n\
        pub enum Told {\n    Notice(String),\n    Error(Failure),\n}\n\
        pub fn save_failed(error: impl Into<Failure>) {}\n\
        impl NoticeSender {\n    pub fn send(&self, text: String) {\n        \
        self.tx.send(Told::Notice(text));\n    }\n}\n\
        fn speak_item(response: &Response, name: &str) {\n    \
        response.widget_info(|| WidgetInfo::labeled(Role::ListItem, true, name));\n}\n\
        fn say(words: &str) {\n    speak_item(&r, words);\n}\n\
        fn gone(name: &str) {\n    notice.give(tf!(\"{name} is gone\", name));\n}\n\
        fn warn(text: &str) {\n    eprintln!(\"{}\", text);\n}\n\
        fn parse(s: &str) -> Result<u8, String> {\n    Err(format!(\"{}\", s))\n}\n";
    let text = "fn a(p: &Path) {\n    errors.push(format!(\"{}: {e}\", p.to_string_lossy()));\n}\n\
        fn b(p: &Path) -> Result<(), String> {\n    Err(format!(\"{}\", p.to_string_lossy()))\n}\n\
        fn c(p: &Path) {\n    let r = run(p).map_err(|e| format!(\"{}: {e}\", p.to_string_lossy()));\n}\n\
        fn d(p: &Path) {\n    save_failed(p.to_string_lossy().into_owned());\n}\n\
        fn e(p: &Path) {\n    tx.send(Told::Notice(p.to_string_lossy().into_owned()));\n}\n\
        fn f(n: &NoticeSender, p: &Path) {\n    n.send(p.to_string_lossy().into_owned());\n}\n\
        fn g(r: &Response, p: &Path) {\n    speak_item(r, &p.to_string_lossy());\n}\n\
        fn h(p: &Path) {\n    ctx.send_viewport_cmd(ViewportCommand::Title(lossy_name(p)));\n}\n\
        fn lossy_name(p: &Path) -> String {\n    p.to_string_lossy().into_owned()\n}\n\
        fn deeper(p: &Path) -> String {\n    let name = lossy_name(p);\n    \
        format!(\"{name}.jpg\")\n}\n\
        fn k(r: Response, p: &Path) {\n    r.on_disabled_hover_text(deeper(p));\n}\n\
        fn m(p: &Path) {\n    say(&p.to_string_lossy());\n}\n\
        fn n(p: &Path) {\n    let key = lossy_name(p);\n    keys.insert(key);\n}\n\
        fn q(p: &Path) {\n    gone(&p.to_string_lossy());\n}\n\
        fn s(p: &Path) {\n    let name = p.to_string_lossy();\n    save_failed(escaped_name(&*name));\n}\n";
    let sources = [
        ("lib.rs".to_owned(), library.to_owned()),
        ("a.rs".to_owned(), text.to_owned()),
    ];
    let takers = texts_for_the_user(&sources);
    let reaches = |call: &str| (takers.iter()).find(|(c, _)| c == call).map(|(_, r)| *r);
    for call in [
        "save_failed(",
        "Told::Notice(",
        ".send(",
        "speak_item(",
        "say(",
    ] {
        assert_eq!(reaches(call), Some(Reaches::Window), "{call}");
    }
    // A function that prints what it is given prints it, and one that puts it into its error
    // leaves the telling to its caller.
    assert_eq!(reaches("warn("), Some(Reaches::Terminal));
    assert_eq!(reaches("parse("), None);
    assert_eq!(reaches("gone("), Some(Reaches::InWindowText));
    let found: Vec<String> = (names_given_to_the_user_raw(&sources).into_iter())
        .map(|found| found.replace(" (lossy text shown)", ""))
        .collect();
    assert_eq!(
        found,
        [
            "a.rs:2", "a.rs:5", "a.rs:8", "a.rs:11", "a.rs:14", "a.rs:17", "a.rs:20", "a.rs:23",
            "a.rs:33", "a.rs:36", "a.rs:43",
        ]
    );
}

/// The check above finds a name's lossy text given to the helpers of menus.rs that the window's
/// texts are drawn with, also one of the crate's own that passes its text on with `.as_ref()`,
/// and to the ways a file's or a program's text becomes a shown text. A name given through
/// `escaped_name` passes. Before, these helpers were not on the list, and a helper that passed
/// its text on with `.as_ref()` was not followed (audit 0.102.0 r1, A-3).
/// Risk: a raw name given to a helper of the window, or taken for a file's text, passes.
#[test]
fn finds_a_lossy_name_given_to_a_shown_text_helper() {
    let library = "fn say_it(text: impl AsRef<ShownText>) -> WidgetInfo {\n    \
        WidgetInfo::labeled(Role::Label, true, text.as_ref().as_str())\n}\n";
    let text = "fn a(r: Response, p: &Path) {\n    r.tip(p.to_string_lossy());\n}\n\
        fn b(p: &Path) -> ShownText {\n    \
        ShownText::from_file_text_on_one_line(&p.to_string_lossy())\n}\n\
        fn c(p: &Path) {\n    say_it(&p.to_string_lossy());\n}\n\
        fn d(p: &Path) {\n    let why = ShownText::of_message(&p.to_string_lossy());\n}\n\
        fn e(p: &Path) -> egui::Window<'static> {\n    window(escaped_name(p))\n}\n";
    let sources = [
        ("lib.rs".to_owned(), library.to_owned()),
        ("a.rs".to_owned(), text.to_owned()),
    ];
    let found: Vec<String> = (names_given_to_the_user_raw(&sources).into_iter())
        .map(|found| found.replace(" (lossy text shown)", ""))
        .collect();
    assert_eq!(found, ["a.rs:2", "a.rs:5", "a.rs:8", "a.rs:11"]);
}

/// Returns the places in `text`, of `file`, where a whole path is made into text outside
/// `shown_path` and the tests: through `display`, `to_string_lossy`, `to_str` or
/// `into_string`, called or named by a type's path (`.map(Path::display)`, `methods_named`),
/// through its bytes made into text (`from_utf8_lossy(p.as_os_str().as_bytes())`), or as
/// Debug in a format string, with or without flags (`{:?}`, `{p:#?}`, `{:5?}`, `{:x?}`). A
/// path has no Display, so `{}` takes one only through these, and an `OsStr` from
/// `as_os_str()` becomes text only through them too. The text of a last name alone
/// (`file_name()`, `file_stem()`, `extension()`) is not counted, as no path through a
/// descriptor shows in it. A chain of calls over several lines is read as one.
fn paths_made_into_text(file: &str, text: &str) -> Vec<String> {
    const TO_TEXT: [&str; 4] = ["display", "to_string_lossy", "to_str", "into_string"];
    const BYTES: [&str; 4] = [
        "as_os_str",
        "into_os_string",
        "as_encoded_bytes",
        "into_encoded_bytes",
    ];
    let code = code_lines(text);
    let comments = comment_lines(text);
    let end = tests_start(&code);
    let is_last_name = |receiver: &str| {
        let mut rest = receiver;
        while let Some(shorter) = (rest.strip_suffix('?'))
            .or_else(|| rest.strip_suffix(".unwrap_or_default()"))
            .or_else(|| rest.strip_suffix(".unwrap()"))
        {
            rest = shorter;
        }
        ["file_name()", "file_stem()", "extension()"]
            .iter()
            .any(|name| rest.ends_with(name))
    };
    let mut wrong = Vec::new();
    let mut function = String::new();
    for (i, (line, raw)) in code[..end].iter().zip(text.lines()).enumerate() {
        if line.starts_with(|c: char| c.is_alphabetic()) {
            function.clear();
        }
        if let Some(name) = function_name(line) {
            function = name.to_owned();
        }
        if function == "shown_path" {
            continue;
        }
        // The chain of calls that this line goes on with, from the line where it starts.
        let first = (0..=i)
            .rev()
            .find(|&j| !code[j].trim_start().starts_with('.'));
        let chain: String = code[first.unwrap_or(0)..=i]
            .iter()
            .map(|l| l.trim())
            .collect();
        let this_line = line.trim();
        let before_this_line = chain.len() - this_line.len();
        for call in TO_TEXT {
            for at in methods_named(this_line, call) {
                let receiver = chain[..before_this_line + at].trim_end_matches('.');
                if !is_last_name(receiver) {
                    wrong.push(format!("{file}:{} ({call})", i + 1));
                }
            }
        }
        for (at, utf8) in this_line.match_indices("from_utf8") {
            let bytes = &this_line[at + utf8.len()..];
            if BYTES.iter().any(|b| bytes.contains(b)) {
                wrong.push(format!("{file}:{} (from_utf8)", i + 1));
            }
        }
        // The text of the line's literals, with its code and its comments blanked.
        let comment = comments.get(i).map_or("", String::as_str);
        let blank = std::iter::repeat(' ');
        let literals: String = (raw.chars())
            .zip(line.chars().chain(blank.clone()))
            .zip(comment.chars().chain(blank))
            .map(|((r, c), m)| if c == ' ' && m == ' ' { r } else { ' ' })
            .collect();
        // Debug is asked for by a `?` at the end of a placeholder's spec, after its `:`.
        let is_debug = (literals.match_indices("?}")).any(|(at, _)| {
            let placeholder = &literals[literals[..at].rfind('{').map_or(at, |o| o + 1)..at];
            placeholder.contains(':') && !placeholder.contains('}')
        });
        if is_debug {
            wrong.push(format!("{file}:{} (:?}})", i + 1));
        }
    }
    wrong
}

/// The rule of `paths_through_a_descriptor_are_shown_by_their_names` finds a whole path made
/// into text in each spelling outside `shown_path`. It finds none inside `shown_path`, in the
/// tests, in a comment, or of a last name alone, also through a chain of calls over several
/// lines. Before, `.map(Path::display)`, a path's bytes made into text and Debug with flags
/// (`{:5?}`) passed (#165).
#[test]
fn finds_a_path_shown_without_its_name() {
    let text = "fn shown_path(path: &Path) -> String {\n    path.display().to_string()\n}\n\
        fn told(path: &Path) -> String {\n    format!(\"{}\", path.display())\n}\n\
        fn debug(path: &Path) -> String {\n    format!(\"{path:?}\")\n}\n\
        fn pretty(path: &Path) -> String {\n    format!(\"{:#?}\", path)\n}\n\
        fn lossy(path: &Path) -> String {\n    path.to_string_lossy().into()\n}\n\
        fn checked(path: &Path) -> Option<&str> {\n    path.to_str()\n}\n\
        fn bytes(path: &Path) -> String {\n    path.as_os_str().to_string_lossy().into()\n}\n\
        fn owned(path: PathBuf) -> String {\n    path.into_os_string().into_string().unwrap()\n}\n\
        fn name(path: &Path) -> String {\n    path.file_name()?.to_string_lossy().into()\n}\n\
        fn chained(path: &Path) -> String {\n    path.file_name()\n    .unwrap_or_default()\n\
        .to_string_lossy()\n    .into_owned()\n}\n\
        fn mapped(paths: &[PathBuf]) {\n    paths.iter().map(Path::display);\n}\n\
        fn utf8(path: &Path) -> String {\n    \
        String::from_utf8_lossy(path.as_os_str().as_bytes()).into()\n}\n\
        fn width(path: &Path) -> String {\n    format!(\"{:5?}\", path)\n}\n\
        fn hex(path: &Path) -> String {\n    format!(\"{path:x?} {}?\", 1)\n}\n\
        fn asked(n: usize) -> String {\n    format!(\"{{a?}} {n}\")\n}\n\
        // Debug ({:?}) of a path is no text for the user.\n\
        mod tests {\n    fn t() { p.display(); format!(\"{p:?}\"); }\n}\n";
    assert_eq!(
        paths_made_into_text("files/trash.rs", text),
        [
            "files/trash.rs:5 (display)",
            "files/trash.rs:8 (:?})",
            "files/trash.rs:11 (:?})",
            "files/trash.rs:14 (to_string_lossy)",
            "files/trash.rs:17 (to_str)",
            "files/trash.rs:20 (to_string_lossy)",
            "files/trash.rs:23 (into_string)",
            "files/trash.rs:35 (display)",
            "files/trash.rs:38 (from_utf8)",
            "files/trash.rs:41 (:?})",
            "files/trash.rs:44 (:?})",
        ]
    );
}

/// Returns the functions of `text` outside the tests that both look with `same_file` and
/// remove a name.
fn removals_after_a_look(text: &str) -> Vec<String> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let mut found = Vec::new();
    let mut function = String::new();
    let (mut looks, mut removes) = (false, false);
    for line in lines[..end].iter().map(String::as_str).chain(["fn end"]) {
        if let Some(name) = function_name(line) {
            if looks && removes {
                found.push(function);
            }
            function = name.to_owned();
            (looks, removes) = (false, false);
            continue;
        }
        looks |= mentions(line, "same_file(");
        removes |= line.contains("remove_file(");
    }
    found
}

/// The check above finds a name removed after `same_file`, and not one removed after
/// `same_file_by_opening`, nor a look that removes nothing.
#[test]
fn finds_a_name_removed_after_a_cached_look() {
    let text = "fn a() {\n    if same_file(x, y) {\n        std::fs::remove_file(x)\n    }\n}\n\
        fn b() {\n    if same_file_by_opening(x, y) {\n        std::fs::remove_file(x)\n    }\n}\n\
        fn c() {\n    same_file(x, y)\n}\n";
    assert_eq!(removals_after_a_look(text), ["a"]);
}

/// A delete, a move to the trash, a move, a rename or a replace of a user's file looks first
/// whether the file is still the one the user picked or Glimt read. The function that makes the
/// call checks it itself (`still_the_one_picked`, `is_still_the_file`, `same_fingerprint`,
/// `replace_existing`, or `same_file_by_opening` for a second name of one file), and files
/// picked before a wait (a question, a prompt, the file chooser) come as `file_io::PickedFiles`
/// for it. Before, a delete, a trash or a rename confirmed in a dialog acted on whatever had the
/// name when the dialog closed, which another window or a sync may have given to another photo.
/// A sidecar is found at the act (`sidecars_moving_with`, `sidecars_of`), not picked before it,
/// so an act on a sidecar (on a line that names one, `side`) needs no check of its own in a
/// function that finds them. A finder there excuses no act on the photo itself.
/// What is no user's file is out of the rule by what it is: Glimt's own files are removed through
/// `file_io::remove_own`, or by a raw removal or rename whose `#[allow]` or comment says
/// "Glimt's own:"; a copy changes no file. The ways themselves are out of it too: a function that
/// is one of the acts (`rename_files`), whose callers check, each of `WAYS_OF_CHANGING_FILES`
/// by its file and name, and the tests. Before, the files that define the ways were left out
/// whole, so a removal after a long copy in one of them (a move to another disk) was never seen.
#[test]
fn destructive_acts_check_the_file_is_still_the_one_picked() {
    /// The functions that are the ways a user's file is changed, each in its file, with why
    /// it needs no check of its own. Every other function of their files is checked.
    const WAYS_OF_CHANGING_FILES: [(&str, &str, &str); 8] = [
        // A move or a copy, `put_file_until_stopped` with no stop; a call that moves is an act.
        ("files/file_io.rs", "put_file", "its callers check"),
        // The old name of a file just linked at its new one, or copied there and looked at
        // (`still_the_file_copied`), and a new name it just made, taken back.
        (
            "files/file_io.rs",
            "unlink_linked",
            "it removes names it looked at or made",
        ),
        ("files/file_io.rs", "unlink", "the unlink of unlink_linked"),
        // `replace_name_with` with nothing to look at before. Its callers are acts: a sidecar
        // or a collection, read first, goes through `replace_what_was_read` instead.
        ("files/file_io.rs", "replace_name", "its callers check"),
        (
            "files/trash.rs",
            "trash_by_hand",
            "the way `trash` takes a file there",
        ),
        // Undo's way out of the trash, to names that `rename_never_over` never goes over.
        (
            "files/trash.rs",
            "put_back",
            "it takes back what the trash holds",
        ),
        // A step settled after a lost answer. Its callers give the old name as a `Checked`,
        // whose maker names why it may be changed, as for the failed step it finishes.
        (
            "files/journal.rs",
            "finish_step",
            "its callers give the Checked",
        ),
        // Rename Many's steps, as its plan names them, settled after a cut or a lost answer.
        ("files/journal.rs", "repair_step", "a step of a plan"),
    ];
    let sources = rust_sources();
    let tests = test_only_files(&sources);
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        if tests.contains(file) {
            continue;
        }
        for (function, checks) in destructive_acts_in(text) {
            let is_a_way = (WAYS_OF_CHANGING_FILES.iter())
                .any(|&(f, name, _)| (f, name) == (file.as_str(), function.as_str()));
            if !checks && !is_a_way {
                wrong.push(format!("{file}: {function}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a delete, trash, move, rename or replace that does not check the file is still the one \
         picked (file_io::PickedFiles, is_still_the_file):\n{}",
        wrong.join("\n")
    );
}

/// Returns the files of `sources` that are built only for the tests: a `mod` under
/// `#[cfg(test)]` in the file of its folder.
fn test_only_files(sources: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (file, text) in sources {
        let folder = file.strip_suffix(".rs").filter(|_| file != "main.rs");
        let lines: Vec<&str> = text.lines().collect();
        for pair in lines.windows(2) {
            let module = (without_qualifiers(pair[1]).strip_prefix("mod "))
                .and_then(|m| m.strip_suffix(';'));
            if let Some(module) = module.filter(|_| pair[0].trim() == "#[cfg(test)]") {
                found.push(match folder {
                    Some(folder) => format!("{folder}/{module}.rs"),
                    None => format!("{module}.rs"),
                });
            }
        }
    }
    found
}

/// Returns the functions of `text` outside the tests that delete, trash, move, rename or replace
/// a user's file, each with whether it checks that the file is still the one picked or read.
// shortcut: a function counts as checked when it checks anywhere, so a branch that acts without
// the check passes with the rest (rename_undoable checked only for an Undo before 0.81). The
// ways of file_io, the trash and Rename Many's step take the name they change as a
// `file_io::Checked`, which only the look at that very name makes or a maker that names its
// reason, so the type holds their branches. A raw removal or rename under an `#[allow]` is held
// only here; following each branch would need a parser, worth it if this class is found again.
fn destructive_acts_in(text: &str) -> Vec<(String, bool)> {
    // `replace_name` and a raw `fs::rename` replace a file as `replace_name_with` does, so a
    // caller that hands them a user's path is an act too. `trash::trash` is found by its name
    // alone, however it is imported (`calls_by_name`). `remove_second_name` removes a name
    // that `same_file_by_opening` proved a second name of a file (also through
    // `Renamed::by_removing_second_name`), and `remove_checked` deletes a file for good, so their
    // callers check.
    const ACTS: [&str; 14] = [
        "remove_file(",
        "remove_second_name(",
        "by_removing_second_name(",
        "remove_checked(",
        "remove_dir_all(",
        "put_file_until_stopped(",
        "rename_files(",
        "rename_files_planned_in(",
        "replace_name_with(",
        "replace_name(",
        "fs::rename(",
        "rename_never_over(",
        "rename_step(",
        "put_file_back(",
    ];
    const CHECKS: [&str; 6] = [
        "still_the_one_picked(",
        "is_still_the_file(",
        "same_fingerprint(",
        // The same compare, moved into file_io, which makes a `Checked` (move_back).
        "still_as_fingerprinted(",
        "replace_existing(",
        "same_file_by_opening(",
    ];
    const SIDECAR_FINDERS: [&str; 2] = ["sidecars_moving_with(", "sidecars_of("];
    let (lines, comments) = (code_lines(text), comment_lines(text));
    let end = tests_start(&lines);
    // A raw removal or rename whose `#[allow]` or comment says it is Glimt's own, on a line of
    // its own statement or on the comment and attribute lines just above it. The statement
    // starts after the line above that ends with `;`, `{`, `}` or `,`, or after a blank line.
    let is_own = |i: usize| {
        let mut start = i;
        while let Some(above) = start.checked_sub(1) {
            let code = lines[above].trim();
            let blank = code.is_empty() && comments[above].trim().is_empty();
            if blank || code.ends_with([';', '{', '}', ',']) {
                break;
            }
            start = above;
        }
        (start..=i).any(|j| comments[j].contains("Glimt's own:"))
    };
    let mut found = Vec::new();
    let mut function = String::new();
    // Whether the function acts, acts on more than sidecars, checks, and finds sidecars.
    let (mut acts, mut acts_on_files, mut checks, mut finds_sidecars) =
        (false, false, false, false);
    for (i, line) in lines[..end]
        .iter()
        .map(String::as_str)
        .chain(["fn end"])
        .enumerate()
    {
        if let Some(name) = function_name(line) {
            let is_a_way = ACTS.contains(&format!("{function}(").as_str());
            if acts && !is_a_way {
                found.push((function, checks || (finds_sidecars && !acts_on_files)));
            }
            function = name.to_owned();
            (acts, acts_on_files, checks, finds_sidecars) = (false, false, false, false);
            continue;
        }
        let raw = [
            "remove_file(",
            "remove_dir_all(",
            "rename_never_over(",
            "fs::rename(",
            "replace_name(",
        ]
        .iter()
        .any(|r| line.contains(r));
        let act = (ACTS.iter().any(|act| line.contains(act)) && !(raw && is_own(i)))
            || (line.contains("put_file(") && !copies_by_its_flag(line, "put_file("))
            || calls_by_name(line, "trash");
        acts |= act;
        acts_on_files |= act && !names_a_sidecar(line);
        checks |= CHECKS.iter().any(|check| line.contains(check));
        finds_sidecars |= SIDECAR_FINDERS.iter().any(|finder| line.contains(finder));
    }
    found
}

/// Returns whether each call of `call` on `line`, `put_file(` or `put_file_until_stopped(`,
/// passes `Transfer::Copy` as its third argument, and so copies rather than moves. A call whose
/// arguments do not end on the line counts as a move. Before, any `, true)` on the line made it
/// a copy, also one that closed a call inside an argument, as in `put_file(&a, &f(x, true),
/// false)`, when the third argument was a `bool`.
fn copies_by_its_flag(line: &str, call: &str) -> bool {
    let copies = |from: usize| {
        let (mut depth, mut start, mut arguments) = (0, from, Vec::new());
        for (i, c) in line[from..].char_indices().map(|(i, c)| (from + i, c)) {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => {
                    arguments.push(line[start..i].trim());
                    let third = arguments.get(2).copied().unwrap_or_default();
                    return third == "Transfer::Copy" || third.ends_with("::Transfer::Copy");
                }
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    arguments.push(line[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
        false
    };
    let mut calls = line
        .match_indices(call)
        .map(|(at, _)| at + call.len())
        .peekable();
    calls.peek().is_some() && calls.all(copies)
}

/// The copy flag is read from each call's own third argument.
/// Risk: a call's copy flag is read from another call, and a move is taken for a copy.
#[test]
fn finds_the_copy_flag_of_a_call() {
    assert!(copies_by_its_flag(
        "put_file(&a, &b, Transfer::Copy)?;",
        "put_file("
    ));
    assert!(copies_by_its_flag(
        "put_file(&a, &b, crate::files::file_io::Transfer::Copy)?;",
        "put_file("
    ));
    assert!(copies_by_its_flag(
        "put_file_until_stopped(a, b, Transfer::Copy, &stop)",
        "put_file_until_stopped("
    ));
    assert!(!copies_by_its_flag(
        "put_file(&a, &dest(x, Transfer::Copy), Transfer::Move)",
        "put_file("
    ));
    assert!(!copies_by_its_flag(
        "put_file(&a, &b, transfer)",
        "put_file("
    ));
    assert!(!copies_by_its_flag("put_file(&a, &b, true)", "put_file("));
    assert!(!copies_by_its_flag("put_file(&a,", "put_file("));
    assert!(!copies_by_its_flag("f(a, b, true)", "put_file("));
}

/// Returns whether `line` names a sidecar: a word that starts with `side` (`side`, `sides`,
/// `sidecars`), not one that only holds it (`beside`, `inside`).
fn names_a_sidecar(line: &str) -> bool {
    (line.match_indices("side")).any(|(at, _)| !line[..at].ends_with(is_word_char))
}

/// The check above finds a delete, a trash, a move, a rename and a file put back with no look
/// at the file, also beside a look for its sidecars, and an act on files whose name only holds
/// `side`. It passes one that looks first, a removal or rename of Glimt's own file (also one
/// whose statement takes several lines), a copy, a function that only looks, an act on the
/// sidecars it finds, and a function that is one of the acts itself. A rename just below a
/// removal of Glimt's own file is not excused by that removal's reason. A file replaced with
/// `replace_name` and a raw `fs::rename` are found too, which before passed unseen. A second
/// name removed (`remove_second_name`, `by_removing_second_name`) and a delete for good
/// (`remove_checked`) are found with no look in the function that calls them.
#[test]
fn finds_a_destructive_act_without_its_check() {
    let text = "fn a() {\n    std::fs::remove_file(x)\n}\n\
        fn b() {\n    picked.still_the_one_picked(x)?;\n    trash::trash(&[x])\n}\n\
        fn c() {\n    crate::files::trash::trash(&[x])\n}\n\
        fn d() {\n    is_still_the_file(x, f)\n}\n\
        fn e() {\n    #[allow(clippy::disallowed_methods)] // Glimt's own: a socket\n    \
        std::fs::remove_file(x)\n}\n\
        fn f() {\n    put_file(x, y, Transfer::Copy)\n}\n\
        fn g() {\n    put_file(x, y, Transfer::Move)\n}\n\
        fn h() {\n    let sides = xmp::sidecars_of(&[x]);\n    trash::trash(&[x])\n}\n\
        fn i() {\n    for (side, to) in xmp::sidecars_moving_with(x, y) {\n        \
        rename_never_over(&side, &to)?;\n    }\n}\n\
        fn j() {\n    file_io::rename_never_over(x, y)\n}\n\
        fn k() {\n    journal::rename_step(x, y)\n}\n\
        fn l() {\n    file_io::put_file_back(x, y, Transfer::Move)\n}\n\
        fn m() {\n    // Glimt's own: a plan made just now\n    rename_never_over(tmp, plan)\n}\n\
        fn n() {\n    let files_beside = xmp::sidecars_of(&[x]);\n    \
        trash::trash(&files_beside)\n}\n\
        fn o() {\n    // Glimt's own: a plan\n    let _ = std::fs::remove_file(plan);\n    \
        rename_never_over(x, y)\n}\n\
        fn p() {\n    #[allow(clippy::disallowed_methods)] // Glimt's own: an old folder\n    \
        if a\n        && std::fs::remove_dir_all(x).is_ok()\n    {\n    }\n}\n\
        fn rename_files_planned_in() {\n    journal::rename_step(x, y)\n}\n\
        fn q() {\n    file_io::replace_name(path, bytes)\n}\n\
        fn r() {\n    #[allow(clippy::disallowed_methods)] // a reason\n    \
        std::fs::rename(x, y)\n}\n\
        fn s() {\n    // Glimt's own: a thumbnail\n    std::fs::rename(tmp, thumb)\n}\n\
        fn t() {\n    // Glimt's own: a plan's list\n    file_io::replace_name(list, text)\n}\n\
        use crate::files::trash::trash;\nfn u() {\n    trash(&[x])\n}\n\
        fn v() {\n    move_to_trash(&[x])\n}\n\
        fn w() {\n    file_io::remove_second_name(same)\n}\n\
        fn x() {\n    file_io::remove_checked(checked)\n}\n\
        fn y() {\n    Renamed::by_removing_second_name(same)\n}\n";
    assert_eq!(
        destructive_acts_in(text),
        [
            ("a".into(), false),
            ("b".into(), true),
            ("c".into(), false),
            ("g".into(), false),
            ("h".into(), false),
            ("i".into(), true),
            ("j".into(), false),
            ("k".into(), false),
            ("l".into(), false),
            ("n".into(), false),
            ("o".into(), false),
            ("q".into(), false),
            ("r".into(), false),
            ("u".into(), false),
            ("w".into(), false),
            ("x".into(), false),
            ("y".into(), false),
        ]
    );
}

/// A file is given as a path alone, with no identity from the list, only where no list knows
/// it: a Lightroom catalog names its photos by path, and an Undo holds fingerprints of its own
/// or puts back the marks of files it put back.
/// Anywhere else, a `ListedFile` made so would let a sidecar write go to whatever file has the
/// name by then, as if it were the file the user picked. `ListedFile::new` takes a
/// `list::ListedIdentity`, which only the list makes, and `read_for_an_edit` a
/// `file_io::IdentityRead`, which only the read's look makes, so neither can be given no
/// identity, or a default. A call of `not_from_the_list` names its reason (`Unlisted`), but a
/// reason given in the wrong place still compiles, so its places are held here.
#[test]
fn a_path_alone_is_given_only_where_no_list_knows_the_file() {
    const HOMES: &[(&str, &[(&str, &str)])] = &[(
        "not_from_the_list(",
        &[
            ("metadata/lightroom.rs", "import_lightroom"),
            ("files/file_ops.rs", "undo"),
            ("metadata/marks.rs", "restore"),
            ("support/test_support.rs", ""),
        ],
    )];
    let wrong = outside_their_homes(HOMES);
    assert!(
        wrong.is_empty(),
        "a ListedFile made from a path alone (take it from the list, App::listed_file):\n{}",
        wrong.join("\n")
    );
}

/// The files built only for the tests are found by their `mod` lines, in a folder's file and in
/// main.rs.
#[test]
fn finds_the_files_built_only_for_tests() {
    let sources = [
        (
            "support.rs".into(),
            "#[cfg(test)]\npub(crate) mod rules;\npub mod x;\n".into(),
        ),
        ("main.rs".into(), "#[cfg(test)]\nmod checks;\n".into()),
    ];
    assert_eq!(test_only_files(&sources), ["support/rules.rs", "checks.rs"]);
}

/// A name counts as gone only when the system said that it is not there (NotFound).
/// `Path::exists`, `Path::is_file` and `is_dir`, and a look whose every error is taken as an
/// answer (`metadata(…).is_err()`, `.is_ok()`, `let Ok(m) = metadata(…) else`,
/// `.is_ok_and(|m| m.is_dir())`, `.ok().filter(|m| m.is_file())` or
/// `.map_or((false, false), |m| (m.is_file(), m.is_dir()))`, also of `is_symlink`, and any
/// other look that asks the kind without passing its error on with `?`), take a share
/// that dropped for a moment for a name that is gone, or for one that is no file or folder.
/// That way a sidecar was trashed while its photo stayed, a rename went over a file that it
/// could not look at, and a backup left out the folders it could not look at. So a name is
/// looked at only through `file_io::is_surely_gone`, `is_surely_there`, `is_surely_file`,
/// `is_surely_dir` and `is_link`, whose names or answers say which way a failed look counts.
#[test]
fn gone_means_not_found() {
    let (mut wrong, sources) = (Vec::new(), rust_sources());
    // The files built only for the tests, such as these rules, look at the repository's own.
    let tests = test_only_files(&sources);
    for (file, text) in sources.iter().filter(|(file, _)| !tests.contains(file)) {
        let found = looks_that_guess(text);
        wrong.extend(found.into_iter().map(|line| format!("{file}:{line}")));
    }
    assert!(
        wrong.is_empty(),
        "a name looked at with exists(), is_file(), is_dir() or metadata(…).is_err(), .is_ok(), \
         let Ok(…) = …, or asked its kind without `?`, which take any failed look for an answer; use \
         file_io::is_surely_gone, is_surely_there, is_surely_file, is_surely_dir or is_link:\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines (from 1) of `text` outside the tests that ask whether a name is there in a
/// way that takes every failed look for an answer. A call split over several lines is found too.
fn looks_that_guess(text: &str) -> Vec<usize> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let guesses = |i: usize| {
        let line = &lines[i];
        // A line that goes on with a method is read with the line before it.
        let carried = match (line.trim_start().starts_with('.'), i.checked_sub(1)) {
            (true, Some(above)) => lines[above].trim(),
            _ => "",
        };
        line.contains(".exists()")
            || [
                "Path::exists",
                "Path::is_file",
                "Path::is_dir",
                "Path::is_symlink",
            ]
            .iter()
            .any(|f| mentions(line, f))
            || drops_the_error_of_a_look(&statement_from(&lines, i))
            || asks_a_path_its_kind(line, carried)
    };
    let mut found: Vec<usize> = (0..end).filter(|&i| guesses(i)).collect();
    found.extend(kept_looks_that_guess(&lines[..end]));
    found.sort_unstable();
    found.dedup();
    found.into_iter().map(|i| i + 1).collect()
}

/// Returns the lines (from 0) of `lines` that ask a look kept in a name, on a later line, its
/// kind or a value of its own in the place of a failed look's, in a way that takes every failed
/// look for an answer, as `drops_the_error_of_a_look` reads it: `let m = metadata(p).ok();` and
/// then `m.is_some_and(|m| m.is_dir())` or `m.map_or(0, |m| m.len())`. A look whose error goes
/// on with `?`, or that a `match` or a let-else takes apart, is no guess. The name is followed
/// to the end of the block that binds it.
// shortcut: a kept look asked only whether it is there (`d.is_some()`) is not found, as
// file_list's sizes ask it whether the size is known, which no rule can tell from "the file is
// there"; worth a type for an answer that may be unknown if such a guess is found.
fn kept_looks_that_guess(lines: &[String]) -> Vec<usize> {
    const ASKS: [&str; 6] = [
        ".is_dir()",
        ".is_file()",
        ".is_symlink()",
        ".map_or(",
        ".unwrap_or(",
        ".unwrap_or_default()",
    ];
    let mut found = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = line.trim_start().strip_prefix("let ") else {
            continue;
        };
        let rest = rest.strip_prefix("mut ").unwrap_or(rest);
        let name: String = rest.chars().take_while(|&c| is_word_char(c)).collect();
        let statement = statement_from(lines, i);
        let looks = LOOKS_AT_A_NAME.iter().any(|look| {
            (statement.match_indices(look)).any(|(at, _)| {
                let before = &statement[..at];
                !before.ends_with(is_word_char) || before.ends_with("symlink_")
            })
        });
        let taken_apart = ["?", "match ", " else", "Err("]
            .iter()
            .any(|t| statement.contains(t));
        if name.is_empty() || !looks || taken_apart {
            continue;
        }
        let ends = (i + 1..lines.len())
            .find(|&j| !lines[j].trim().is_empty() && indent(&lines[j]) < indent(line));
        for j in i + 1..ends.unwrap_or(lines.len()) {
            let asked = (lines[j].match_indices(name.as_str())).any(|(at, _)| {
                let before = &lines[j][..at];
                let after = statement_from(lines, j)[at + name.len()..]
                    .trim_start()
                    .to_owned();
                // The look's place taken by the name, as `drops_the_error_of_a_look` reads it.
                !before.ends_with(|c: char| is_word_char(c) || c == '.')
                    && after.starts_with('.')
                    && ASKS.iter().any(|ask| after.contains(ask))
                    && drops_the_error_of_a_look(&format!("metadata(p){after}"))
            });
            if asked {
                found.push(j);
            }
        }
    }
    found
}

/// Returns line `at` of `lines` with the lines after it that go on with a method, and, when it
/// matches on something, the lines up to the end of its arms.
fn statement_from(lines: &[String], at: usize) -> String {
    let mut statement = lines[at].clone();
    let is_match = lines[at].contains("match ");
    for line in &lines[at + 1..] {
        let is_open = statement.matches('{').count() > statement.matches('}').count();
        if !(line.trim_start().starts_with('.') || (is_match && is_open)) {
            break;
        }
        statement = format!("{statement}\n{line}");
    }
    statement
}

/// Returns whether `statement` looks at a name (`metadata`, `symlink_metadata`, `try_exists`)
/// and turns the look into a yes or no that a failed look answers too: it asks the result
/// anything with an `is_` method, or matches its error as `Err(_)`, `Err(..)` or `_`, or takes
/// only `Ok` with `let Ok(…)`. A look that gives a number of its own when it fails
/// (`map_or(0, …)`, `unwrap_or((0, 0))`) is found too, as a size of 0 or a date of 1970 is no
/// answer either. A `try_exists` is a yes or no itself. A look whose error goes on
/// with `?` (or `.ok()?`) right after it, or is matched on NotFound, says which way a failed
/// look counts.
/// Before, only listed spellings were found, and `.ok().is_none()`, `if let Err(_) =` and
/// `try_exists().unwrap_or(false)` passed.
fn drops_the_error_of_a_look(statement: &str) -> bool {
    if statement.contains("NotFound") {
        return false;
    }
    // The methods called on the result (`.ok().is_none()`, `.map_or(…, |m| m.is_dir())`), or
    // the rest of a `matches!`, are asked a yes or no. The arms of a `match` are read for how
    // they take the error instead.
    let asks_the_result =
        |after: &str| after.trim_start().starts_with(['.', ',']) && after.contains(".is_");
    // A value given in the place of a failed look's: any default of `map_or`, a number, a
    // constant or a path in `unwrap_or` (`unwrap_or((0, 0))`, `unwrap_or(UNIX_EPOCH)`,
    // `unwrap_or(u64::MAX)`), and `unwrap_or_default`. An empty text in its place is shown as
    // unknown, and passes when the look's value is made into text before the default.
    let makes_text = ["format!(", "human_size(", ".to_string()"];
    let gives_a_value_of_its_own = |after: &str| {
        let is_a_value = |(at, found): (usize, &str)| {
            let value = after[at + found.len()..].trim_start_matches(['(', ' ']);
            let token = &value[..value.find([',', ')']).unwrap_or(value.len())];
            value.starts_with(|c: char| c.is_ascii_digit() || c.is_ascii_uppercase())
                || token.contains("::")
        };
        after.trim_start().starts_with('.')
            && (after.contains(".map_or(")
                || after.match_indices(".unwrap_or(").any(is_a_value)
                || (after.contains(".unwrap_or_default()")
                    && !makes_text.iter().any(|text| after.contains(text))))
    };
    let guesses_without_error = ["let Ok(", "Err(_", "Err(..)", "_ =>", "let Look::There("]
        .iter()
        .any(|c| statement.contains(c));
    // `exists(` is `std::fs::exists`, by its path or imported, a yes or no as `try_exists` is.
    // `file_io::look_at` and `look_through` answer a `Look`, whose `metadata()` is read as a
    // look of its own.
    LOOKS_AT_A_NAME.iter().any(|look| {
        (statement.match_indices(look)).any(|(at, found)| {
            let before = &statement[..at];
            if before.ends_with(is_word_char) && !before.ends_with("symlink_") {
                return false;
            }
            let mut depth = 1;
            let rest = &statement[at + found.len()..];
            let close = rest.char_indices().find(|&(_, c)| {
                depth += match c {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                depth == 0
            });
            let after = close.map_or("", |(c, _)| &rest[c + 1..]);
            let after = &after[..after.find(';').unwrap_or(after.len())];
            // `.ok()?` passes the failure on as `None`.
            let chained: String = after.chars().filter(|c| !c.is_whitespace()).collect();
            !(chained.starts_with('?')
                || chained.starts_with(".ok()?")
                || (look.starts_with("look_") && chained.starts_with(".metadata()")))
                && (look.ends_with("exists(")
                    || asks_the_result(after)
                    || gives_a_value_of_its_own(after)
                    || guesses_without_error)
        })
    })
}

/// Returns whether `line` asks a path whether it is a file, a folder or a link (`Path::is_file`,
/// `is_dir` or `is_symlink`), which answers no when the look fails. A metadata or a file type,
/// which has been read already, is asked the same way, and is told apart by how it is named: a
/// call of `metadata`, `symlink_metadata` or `file_type`, or a value named `m`, `meta` or
/// `kind`. `carried` is the line before when `line` goes on with a method, where its receiver is.
fn asks_a_path_its_kind(line: &str, carried: &str) -> bool {
    let is_read_already = |before: &str| {
        let before = before.trim_end_matches('?');
        let Some(inside) = before.strip_suffix(')') else {
            let name = &before[before.trim_end_matches(is_word_char).len()..];
            return ["m", "meta", "kind"].contains(&name);
        };
        // The name of the call whose `)` ends `before`.
        let mut depth = 1;
        let open = inside.char_indices().rev().find(|&(_, c)| {
            depth += match c {
                ')' => 1,
                '(' => -1,
                _ => 0,
            };
            depth == 0
        });
        let called = &inside[..open.map_or(0, |(at, _)| at)];
        let name = &called[called.trim_end_matches(is_word_char).len()..];
        ["metadata", "symlink_metadata", "file_type"].contains(&name)
    };
    [".is_file()", ".is_dir()", ".is_symlink()"]
        .iter()
        .any(|ask| {
            (line.match_indices(ask)).any(|(at, _)| {
                let before = line[..at].trim_start();
                !is_read_already(&format!("{carried}{before}"))
            })
        })
}

/// The check above finds `exists`, also as a function value, and a look at the metadata whose
/// errors count as gone or as there, also when split over two lines. It leaves the helpers, a
/// metadata read that passes its error on, and `try_exists`, whose `Ok(false)` is NotFound only.
/// A `let Ok(…) = metadata(…) else`, which takes every failed look for no file, is found too:
/// `create_temp_beside` made a new file so, without the mode of the file it replaced.
/// `std::fs::exists` turned into a yes or no is found as `try_exists` is, which before passed.
#[test]
fn finds_a_look_that_guesses() {
    let text = "fn a() {\n    if p.exists() {}\n    let gone = std::fs::symlink_metadata(p)\n        \
        .is_err();\n    let there = q.symlink_metadata().is_ok();\n    \
        files.filter(Path::exists);\n    let fine = is_surely_gone(p);\n    \
        let m = std::fs::metadata(p)?;\n    p.try_exists()?;\n    \
        let Ok(old) = std::fs::metadata(p) else {\n    if let Ok(m) = p.metadata() {}\n    \
        if !std::fs::exists(&p).unwrap_or(false) {}\n    let t = exists(p)?;\n    \
        let u = fs::exists(p).is_ok_and(|b| b);\n}\n";
    assert_eq!(looks_that_guess(text), [2, 3, 5, 6, 10, 11, 12, 14]);
}

/// The check above finds a look kept in a name and asked on a later line its kind, or given a
/// value of its own, in a way that takes a failed look for an answer. It passes the name kept
/// as an `Option` or passed on, a look whose error goes on with `?`, and the same name after
/// its block. Before, such a look passed (#165).
/// Risk: a failed look kept in a name and asked later is taken for "gone".
#[test]
fn finds_a_kept_look_that_guesses() {
    let text = "fn a() {\n    let m = std::fs::metadata(p).ok();\n    x();\n    \
        if m.is_some_and(|m| m.is_dir()) {}\n    let n = std::fs::symlink_metadata(q);\n    \
        let size = n\n        .map_or(0, |m| m.len());\n    let size = m.map(|m| m.len());\n    \
        let meta = std::fs::metadata(r)?;\n    let d = meta.is_dir();\n    {\n        \
        let t = std::fs::metadata(p);\n    }\n    let o = t.is_ok();\n}\n";
    assert_eq!(looks_that_guess(text), [4, 6]);
}

/// The check above finds a look whose failure is taken for "no link" or "neither a file nor a
/// folder", also when its default comes first (`map_or`) or it is filtered (`.ok().filter`),
/// and in any other spelling that does not pass the error on (`.ok().is_some_and`, `unwrap_or`,
/// `matches!`). It finds a size whose failed look gives 0, which was shown as a file of 0 bytes
/// and passed before, also through `unwrap_or_default`, a constant or a path (`u64::MAX`,
/// `UNIX_EPOCH`), which passed until 0.89.0. A size made into text first passes. It leaves a
/// size kept as an `Option`, and a look whose error goes to the caller. Before, only the
/// listed spellings were found, and `matches!(metadata(p), Ok(m) if …)` passed.
#[test]
fn finds_a_failed_look_taken_for_its_kind() {
    let text = "fn a() {\n    let l = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink());\n    \
        let (t, d) = std::fs::metadata(p).map_or((false, false), |m| (true, m.is_dir()));\n    \
        let size = std::fs::metadata(p).map_or(0, |m| m.len());\n    let l = is_link(p)?;\n    \
        let f = std::fs::metadata(p).ok().filter(|m| m.is_file());\n    \
        let n = std::fs::metadata(p).ok().map(|m| m.len());\n    \
        let d = std::fs::metadata(p).ok().is_some_and(|m| m.is_dir());\n    \
        let f = std::fs::metadata(p).ok().map(|m| m.is_file()).unwrap_or(false);\n    \
        let f = matches!(std::fs::metadata(p), Ok(m) if m.is_file());\n    \
        let d = std::fs::metadata(&p.join(q))?.is_dir();\n    \
        let t = std::fs::metadata(p).map(|m| m.mtime()).unwrap_or(0);\n    \
        let t = std::fs::metadata(p).ok().map(|m| m.mtime());\n    \
        let s = std::fs::metadata(p).map(|m| m.len()).unwrap_or_default();\n    \
        let s = std::fs::metadata(p).map_or(u64::MAX, |m| m.len());\n    \
        let t = std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);\n    \
        let t = std::fs::metadata(p).map_or(SystemTime::UNIX_EPOCH, |m| m.mtime());\n    \
        let t = std::fs::metadata(p).map(|m| m.mtime()).unwrap_or(std::time::ZERO);\n    \
        let s = std::fs::metadata(p).map(|m| human_size(m.len())).unwrap_or_default();\n}\n";
    assert_eq!(
        looks_that_guess(text),
        [2, 3, 4, 6, 8, 9, 10, 12, 14, 15, 16, 17, 18]
    );
}

/// The check above finds a path asked whether it is a file or a folder, also as a function value
/// and as the metadata's look spelled out. It leaves a metadata or file type read already.
#[test]
fn finds_a_path_asked_its_kind() {
    let text = "fn a() {\n    if dir.is_dir() {}\n    let f = d.join(name).is_file();\n    \
        p.parent().is_some_and(Path::is_dir);\n    \
        std::fs::metadata(p).is_ok_and(|m| m.is_file());\n    if m.is_dir() {}\n    \
        let f = meta.is_file() || kind.is_dir();\n    let d = std::fs::metadata(p)?.is_dir();\n    \
        e.file_type().is_ok_and(|t| t.is_file());\n    let f = lock.metadata()?.is_file();\n    \
        let x = is_surely_dir(p);\n}\n";
    assert_eq!(looks_that_guess(text), [2, 3, 4, 5, 9]);
}

/// The check above finds a look whose failure is taken for "gone" or "no link" in any spelling:
/// a path asked `is_symlink`, `.ok().is_none()`, `if let Err(_) =`, a `match` with `Err(_)`, and
/// `try_exists` turned into a yes or no. It passes a link asked of a metadata read already,
/// also on the next line, a `try_exists` passed on, and a match on NotFound. Before, each of
/// these found here passed.
#[test]
fn finds_a_failed_look_in_any_spelling() {
    let text = "fn a() {\n    if path.is_symlink() {}\n    \
        let gone = std::fs::symlink_metadata(p).ok().is_none();\n    \
        if let Err(_) = std::fs::metadata(p) {}\n    match std::fs::metadata(p) {\n        \
        Ok(_) => 1,\n        Err(_) => 2,\n    }\n    let t = p.try_exists().unwrap_or(false);\n    \
        let t = p.try_exists().is_ok_and(|b| b);\n    let l = std::fs::symlink_metadata(p)?\n        \
        .file_type()\n        .is_symlink();\n    let l = m.is_symlink();\n    \
        let t = p.try_exists()?;\n    match std::fs::symlink_metadata(p) {\n        \
        Ok(m) => m.is_dir(),\n        Err(e) => e.kind() == ErrorKind::NotFound,\n    }\n    \
        match look_at(p) {\n        Look::There(..) => 1,\n        _ => 2,\n    }\n    \
        let Look::There(m, _) = look_through(p) else {\n    \
        let s = look_through(p).metadata().ok()?.len();\n    \
        let d = look_through(p).metadata().is_ok_and(|m| m.is_dir());\n    \
        match look_at(p) {\n        Look::There(m, _) => m.is_dir(),\n        \
        Look::Gone(_) | Look::CannotTell(..) => false,\n    }\n}\n";
    assert_eq!(looks_that_guess(text), [2, 3, 4, 5, 9, 10, 20, 24, 26]);
}

/// Returns where `line` names the method `name`, in each spelling: called on a value
/// (`x.name(`), or named by the path of a type, called or as a value (`Type::name(`,
/// `.map(Type::name)`, `let f = std::fs::File::name;`), also by a qualified path
/// (`<File as Trait>::name`). A free function or a module's function of the same name
/// (`config::name()`), a field (`x.name`) and a longer name are not the method. The guards that
/// look for a method by its name find it through this one function, so that each sees every
/// spelling (#165).
fn methods_named(line: &str, name: &str) -> Vec<usize> {
    (line.match_indices(name))
        .map(|(at, _)| at)
        .filter(|&at| {
            let (before, after) = (&line[..at], &line[at + name.len()..]);
            // The segment before `::`, which names a type when it starts with a capital, or a
            // qualified path when it ends with `>`.
            let owner = before.strip_suffix("::");
            let is_qualified = owner.is_some_and(|o| o.ends_with('>'));
            let owner = owner.map(|b| &b[b.trim_end_matches(is_word_char).len()..]);
            let is_by_type =
                is_qualified || owner.is_some_and(|o| o.starts_with(char::is_uppercase));
            let is_method_call = before.trim_end().ends_with('.') && after.starts_with('(');
            !before.ends_with(is_word_char)
                && !after.starts_with(is_word_char)
                && (is_method_call || is_by_type)
        })
        .collect()
}

/// The finder above finds a method called on a value, also after a line break, and named by
/// the path of its type, called or as a value, also by a qualified path. It leaves a free
/// function or a module's function of the same name, a field and a longer name. Before, a
/// method was found only as called on a value, so `File::try_lock(&f)` passed unseen, one
/// bound by `let` (`let take = File::try_lock;`) passed until 0.87, and
/// `<File as Trait>::lock(&f)` until 0.99.
/// Risk: a check built on it misses a spelling of the method it looks for.
#[test]
fn finds_a_method_in_every_spelling() {
    let found = [
        "f.try_lock()?;",
        "        .try_lock()?;",
        "std::fs::File::try_lock(&f)?;",
        "files.iter().map(File::try_lock);",
        "let take = std::fs::File::try_lock;",
        "<File as FileExt>::try_lock(&f)?;",
    ];
    for line in found {
        assert!(!methods_named(line, "try_lock").is_empty(), "{line}");
    }
    let left = [
        "crate::files::config::try_lock();",
        "try_lock(p);",
        "let held = f.try_lock;",
        "f.try_lock_shared()?;",
    ];
    for line in left {
        assert!(methods_named(line, "try_lock").is_empty(), "{line}");
    }
}

/// The functions of the C library are called through the `libc` crate, never declared by hand
/// in an `extern "C"` block. A declaration written by hand is a guess at the system's types,
/// and `time_t`, `struct tm` and `struct timespec` differ on 32-bit systems. A function pointer
/// that C calls (`extern "C" fn`, a signal handler) is not a declaration, and stays.
#[test]
fn foreign_functions_come_from_libc() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let found = foreign_declarations(&text);
        wrong.extend(found.into_iter().map(|line| format!("{file}:{line}")));
    }
    assert!(
        wrong.is_empty(),
        "a C function declared by hand; call it through libc:\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines (from 1) of `text` outside the tests that open an `extern` block.
fn foreign_declarations(text: &str) -> Vec<usize> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let opens_block = |line: &String| {
        let words: Vec<&str> = line.split_whitespace().collect();
        words.windows(2).any(|w| w == ["extern", "{"])
    };
    (0..end)
        .filter(|&i| opens_block(&lines[i]))
        .map(|i| i + 1)
        .collect()
}

/// The check above finds an `extern "C"` block, and leaves a function that C calls.
#[test]
fn finds_a_foreign_declaration() {
    let text = "unsafe extern \"C\" {\n    fn kill(pid: i32, signal: i32) -> i32;\n}\n\
        extern \"C\" fn on_signal(_signal: i32) {}\n";
    assert_eq!(foreign_declarations(text), [1]);
}

/// The flags of the C library's calls come from libc too, because their values differ between
/// processors. `O_NONBLOCK` written as 0o4000 is another flag on mips, sparc, alpha and parisc,
/// where a pipe named x.jpg would then block the thread that opens it for good.
#[test]
fn c_flags_come_from_libc() {
    let sources = rust_sources();
    let takers = flag_takers(&sources);
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        let found = flags_written_by_hand(text, &takers);
        wrong.extend(found.into_iter().map(|line| format!("{file}:{line}")));
    }
    assert!(
        wrong.is_empty(),
        "a flag of the C library written by hand; take it from libc:\n{}",
        wrong.join("\n")
    );
}

/// Returns the calls that take the C library's flags, each as `name(` with the place of its
/// flags among its arguments, counted from 0 and without `self`, and whether it takes `self`:
/// `custom_flags`, the libc calls that take flags, and every function of `sources` that hands
/// its own parameter on to the flags of one of them, however deep (such as
/// `decode::open_regular_with_flags`).
fn flag_takers(sources: &[(String, String)]) -> Vec<(String, usize, bool)> {
    let mut takers: Vec<(String, usize, bool)> = [
        ("custom_flags(", 0, true),
        ("libc::open(", 1, false),
        ("libc::openat(", 2, false),
        ("libc::fcntl(", 2, false),
    ]
    .map(|(call, at, takes_self)| (call.to_owned(), at, takes_self))
    .to_vec();
    let graph = CallGraph::new(sources);
    loop {
        let known = takers.len();
        for (g, f) in graph.functions.iter().enumerate() {
            let code = &graph.lines[&f.file];
            let call = format!("{}(", f.name);
            let body = code[f.lines.clone()].join("\n");
            let flags = flag_arguments(&body, &takers);
            for (at, parameter) in parameters(f, code).iter().enumerate() {
                let hands_on = (flags.iter())
                    .any(|a| a.split(|c: char| !is_word_char(c)).any(|w| w == parameter));
                let taker = (call.clone(), at, graph.takes_self(g));
                if hands_on && !takers.contains(&taker) {
                    takers.push(taker);
                }
            }
        }
        if takers.len() == known {
            return takers;
        }
    }
}

/// Returns the flags given, as written, to each call of `takers` in `code`. A method called by
/// its type's path (`OpenOptionsExt::custom_flags(&mut o, flags)`) is given its value first,
/// so its flags come one later. A call of a longer name, and a function's own definition, are
/// left out.
fn flag_arguments(code: &str, takers: &[(String, usize, bool)]) -> Vec<String> {
    let mut arguments = Vec::new();
    for (taker, flags_at, takes_self) in takers {
        for (at, _) in code.match_indices(taker.as_str()) {
            let before = &code[..at];
            if before.ends_with(is_word_char) || before.ends_with("fn ") {
                continue;
            }
            let by_path = before.strip_suffix("::").is_some_and(|owner| {
                let last = &owner[owner.trim_end_matches(is_word_char).len()..];
                owner.ends_with('>') || last.starts_with(char::is_uppercase)
            });
            let flags_at = flags_at + usize::from(by_path && *takes_self);
            let spans = call_arguments(code, at + taker.len());
            arguments.extend(
                spans
                    .get(flags_at)
                    .map(|span| code[span.clone()].to_owned()),
            );
        }
    }
    arguments
}

/// Returns the lines (from 1) of `text` outside the tests that write a flag of the C library by
/// hand. That is a constant named as the open flags are (`O_…`), or a number given to a call of
/// `takers` (`flag_takers`), written in the call, bound by a `let` before it, or named by a
/// `const` or `static` of the file. A flag taken from libc, passed on as a parameter, or 0 for
/// none, is no number written by hand. A file's mode (`.mode(0o600)`) is the same on every
/// processor, and is no flag. A call broken over lines is read whole, from its first line
/// (`statements`).
fn flags_written_by_hand(text: &str, takers: &[(String, usize, bool)]) -> Vec<usize> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let defines_flag = |line: &String| {
        let words: Vec<&str> = line.split_whitespace().collect();
        (words.windows(2)).any(|w| w[0] == "const" && w[1].starts_with("O_"))
    };
    // A 0 is no flag at all, on every processor.
    let is_number = |word: &str| word.starts_with(|c: char| c.is_ascii_digit()) && word != "0";
    // The value that `line` binds to `word`, by a `let`, or by a `const` or `static` when
    // `constant` is true.
    let binds = |line: &String, word: &str, constant: bool| {
        let line = without_qualifiers(line.trim_start());
        let rest = match constant {
            true => (line.strip_prefix("const ")).or_else(|| line.strip_prefix("static "))?,
            false => line.strip_prefix("let ")?,
        };
        let rest = rest.strip_prefix("mut ").unwrap_or(rest);
        let (name, value) = rest.split_once('=')?;
        let name = name.split(':').next()?.trim();
        (name == word).then(|| value.trim().to_owned())
    };
    // The value that the last `let` before line `i`, or a constant anywhere, binds to `word`.
    let bound_before = |i: usize, word: &str| {
        (lines[..i].iter().rev())
            .find_map(|l| binds(l, word, false))
            .or_else(|| lines[..end].iter().find_map(|l| binds(l, word, true)))
    };
    let defined = (0..end).filter(|&i| defines_flag(&lines[i]));
    let mut found: Vec<usize> = defined.map(|i| i + 1).collect();
    for (i, statement) in statements(text) {
        let numbers = flag_arguments(&statement, takers).iter().any(|argument| {
            // A name by its path (`libc::O_NONBLOCK`) stays one word, as it names no constant
            // of the file.
            (argument.split(|c: char| !(is_word_char(c) || c == ':'))).any(|word| {
                is_number(word) || bound_before(i, word).is_some_and(|value| is_number(&value))
            })
        });
        if numbers && !found.contains(&(i + 1)) {
            found.push(i + 1);
        }
    }
    found.sort_unstable();
    found
}

/// The check above finds a flag defined by hand, and a number given to `custom_flags` or to a
/// function that hands its parameter on to it, also through a `let` and over lines. It leaves
/// a flag taken from libc, a parameter passed on, and a file's mode. Before, only a `const O_…`
/// was found, so `.custom_flags(0o4000)` passed (#213), and until 0.99 a number named by a
/// `const` of another name, and `custom_flags` called by its trait's path.
#[test]
fn finds_a_flag_written_by_hand() {
    let text = "fn open() {\n    const O_NONBLOCK: i32 = 0o4000;\n    let f = libc::O_NONBLOCK;\n}\n\
        fn with_flags(path: &Path, flags: i32) {\n    o.custom_flags(libc::O_NONBLOCK | flags);\n}\n\
        fn a() {\n    o.custom_flags(0o4000);\n    with_flags(p, 0x800);\n    \
        let nonblocking = 2048;\n    with_flags(p, libc::O_NOFOLLOW | nonblocking);\n    \
        with_flags(p, libc::O_NOFOLLOW);\n    o.mode(0o600);\n    with_flags(p, 0);\n    \
        with_flags(\n        p,\n        \
        4,\n    );\n}\n\
        const NONBLOCK: i32 = 0o4000;\n\
        fn b() {\n    o.custom_flags(NONBLOCK);\n    OpenOptionsExt::custom_flags(&mut o, 0o4000);\n    \
        OpenOptionsExt::custom_flags(&mut o, libc::O_NONBLOCK);\n}\n";
    let sources = [("a.rs".to_owned(), text.to_owned())];
    let takers = flag_takers(&sources);
    assert!(
        takers.contains(&("with_flags(".to_owned(), 1, false)),
        "{takers:?}"
    );
    assert!(
        !(takers.iter()).any(|(call, at, _)| (call.as_str(), *at) == ("with_flags(", 0)),
        "{takers:?}"
    );
    assert_eq!(
        flags_written_by_hand(text, &takers),
        [2, 9, 10, 12, 16, 23, 24]
    );
}

/// Returns the functions of `text` outside the tests that rename a file, also by a move through
/// `put_file`, each with whether it syncs the folder, itself or through `write_beside`.
// shortcut: a function counts as synced when it syncs anywhere, so a branch that renames
// without a sync passes with the rest. put_file's move on one disk was such a branch, and is
// now its callers' to sync; following each branch would need a parser, worth it if this class
// is found again.
fn renames_in(text: &str) -> Vec<(String, bool)> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let mut found = Vec::new();
    let mut function = String::new();
    // Whether the function renames, syncs, takes a rename into a batch, and ends a batch.
    let (mut renames, mut synced, mut batches, mut ends_batch) = (false, false, false, false);
    for line in lines[..end].iter().map(String::as_str).chain(["fn end"]) {
        if let Some(name) = function_name(line) {
            if renames {
                found.push((function, synced && (!batches || ends_batch)));
            }
            function = name.to_owned();
            (renames, synced, batches, ends_batch) = (false, false, false, false);
            continue;
        }
        let calls = ["rename_never_over(", "fs::rename(", "rename_noreplace("];
        renames |= calls.iter().any(|call| line.contains(call));
        let moves = ["put_file(", "put_file_until_stopped("];
        renames |=
            (moves.iter()).any(|call| line.contains(call) && !copies_by_its_flag(line, call));
        // `renamed.sync_folder_of(` is found by its name too, and a `Renamed` taken into a
        // batch (`pending.add(`) or said to stand alone (`stands_alone(`) is synced or needs no
        // sync, for the reason its call names. A batch counts as synced only in a function that
        // also ends it (`into_syncs(`), as Rust lets a `PendingSync` be dropped unsynced.
        let syncs = [
            "sync_folder_of(",
            "sync_folder(",
            "sync_file_system_of(",
            "write_beside(",
            "pending.add(",
            "stands_alone(",
        ];
        synced |= syncs.iter().any(|call| line.contains(call));
        batches |= line.contains("pending.add");
        ends_batch |= line.contains("into_syncs(");
    }
    found
}

/// The check above finds a rename by any of the three calls, and a move through `put_file`,
/// and sees it synced by each way, also a `Renamed` taken into a batch or said to stand alone.
/// A write without its folder synced is not, nor is a copy, nor a batch made and never given
/// the rename, nor a batch given the rename and never ended with `into_syncs`.
#[test]
fn finds_a_rename_without_its_folder_synced() {
    let text = "fn a() {\n    rename_never_over(x, y)?;\n}\nfn b() {\n    std::fs::rename(x, y)?;\n\
        sync_folder_of(y)?;\n}\nfn c() {\n    write_beside(t, p, w, |t| std::fs::rename(t, p))\n}\n\
        fn d() {\n    rename_noreplace(x, y)\n}\nfn e() {\n    put_file(x, y, Transfer::Copy)\n}\n\
        fn f() {\n    write_beside_without_folder_sync(t, p, w, |t| std::fs::rename(t, p))\n}\n\
        fn g() {\n    std::fs::rename(x, y)?;\n    sync_folder(z)?;\n}\n\
        fn h() {\n    put_file(x, y, transfer)\n}\n\
        fn i() {\n    put_file_until_stopped(x, y, Transfer::Copy, &stop)\n}\n\
        fn j() {\n    pending.add(rename_never_over(x, y)?);\n    \
        pending.into_syncs().sync_folder(z)?;\n}\n\
        fn k() {\n    rename_never_over(x, y)?.stands_alone(StandsAlone::Copy);\n}\n\
        fn l() {\n    let p = PendingSync::new();\n    rename_never_over(x, y)?;\n}\n\
        fn m() {\n    pending.add(rename_never_over(x, y)?);\n}\n";
    let found = renames_in(text);
    let names: Vec<(&str, bool)> = found.iter().map(|(f, s)| (f.as_str(), *s)).collect();
    assert_eq!(
        names,
        [
            ("a", false),
            ("b", true),
            ("c", true),
            ("d", false),
            ("f", false),
            ("g", true),
            ("h", false),
            ("j", true),
            ("k", true),
            ("l", false),
            ("m", false)
        ]
    );
}

/// The lints in Cargo.toml's `[lints]` that hold Glimt's rules on unsafe code, on errors and on
/// the raw calls of clippy.toml. Each must stay at deny: one taken out or lowered to warn lets an
/// undocumented unsafe block, a panic on an error or a raw call back in without a word from
/// `cargo clippy`. `disallowed_methods` at warn would be an error only through `-D warnings`,
/// and an `#[allow(warnings)]`, which no check reads, would turn it off: rustc lets the
/// `warnings` group decide only for a lint at warn. Every line of `[lints]` is deny or forbid,
/// so no lint group lowered at a higher priority wins over them. No module, `impl`, `trait` or
/// `mod` turns one off for all its code either: an exception is an allow on the narrowest
/// statement or function, with its reason. No build setting of the repository (a
/// `.cargo/config`, a workflow, a script of the tools) lowers them with a flag. Every call of
/// `REFUSED_CALLS` stays in clippy.toml, `Mutex::lock` among them, so a lock goes through
/// `threads::lock_even_if_poisoned`. And every build unwinds a panic, as `catch_panic` can
/// catch nothing in a build that aborts, and `cargo test` unwinds whatever the profile says.
#[test]
fn the_lints_stay_on() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let mut wrong = Vec::new();
    for (section, lint) in [
        ("[lints.rust]", "unsafe_code"),
        ("[lints.clippy]", "undocumented_unsafe_blocks"),
        ("[lints.clippy]", "unwrap_used"),
        ("[lints.clippy]", "expect_used"),
        ("[lints.clippy]", "disallowed_methods"),
    ] {
        let level = cargo.split_once(section).and_then(|(_, rest)| {
            let line = (rest.lines().skip(1))
                .take_while(|l| !l.starts_with('['))
                .find(|l| l.split('=').next().map(str::trim) == Some(lint))?;
            Some(line.split_once('=')?.1.trim().trim_matches('"').to_owned())
        });
        if !matches!(level.as_deref(), Some("deny" | "forbid")) {
            wrong.push(format!(
                "Cargo.toml: {section} {lint} is {level:?}, not deny"
            ));
        }
    }
    for line in lints_lowered_in_cargo_toml(&cargo) {
        wrong.push(format!(
            "Cargo.toml:{line}: a lint or lint group below deny"
        ));
    }
    let mut builds = Vec::new();
    for part in [
        "Cargo.toml",
        ".cargo",
        ".github/workflows",
        "tools",
        "flatpak",
    ] {
        read_build_settings(&root.join(part), &mut builds);
    }
    for (file, text) in builds {
        let file = Path::new(&file)
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy();
        for line in build_flags_that_turn_off_lints_or_unwinding(&text) {
            wrong.push(format!(
                "{file}:{line}: a flag that lowers a held lint, or a panic that aborts"
            ));
        }
    }
    for (file, text) in rust_sources() {
        for line in lints_turned_off_widely(&text) {
            wrong.push(format!(
                "{file}:{line}: a lint turned off for a whole module or block, or a lint group \
                 that holds one turned off"
            ));
        }
    }
    let clippy = std::fs::read_to_string(root.join("clippy.toml")).unwrap();
    for call in REFUSED_CALLS {
        if !is_refused(&clippy, call) {
            wrong.push(format!("clippy.toml: {call} is no longer refused"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Adds the text of each file under `path` (or of `path` itself) to `into`, with its name. The
/// crates' checksums in `cargo-sources.json` are left out, as no build reads a setting there.
/// A path that is not there adds nothing.
fn read_build_settings(path: &Path, into: &mut Vec<(String, String)>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).unwrap().flatten() {
            read_build_settings(&entry.path(), into);
        }
    } else if path.file_name().is_some_and(|n| n != "cargo-sources.json")
        && let Ok(text) = std::fs::read_to_string(path)
    {
        into.push((path.to_string_lossy().into_owned(), text));
    }
}

/// Returns whether turning off the lint `name` turns off one that `the_lints_stay_on` holds:
/// the lint itself, or a group that has it (`style` has `disallowed_methods`, `restriction` has
/// the others, and `all` has `style`). Clippy still takes the old names of three of them:
/// `disallowed_method` of `disallowed_methods`, `option_unwrap_used` and `result_unwrap_used` of
/// `unwrap_used`, and `option_expect_used` and `result_expect_used` of `expect_used`.
fn holds_a_kept_lint(name: &str) -> bool {
    const KEPT: [&str; 14] = [
        "unsafe_code",
        "clippy",
        "clippy::all",
        "clippy::style",
        "clippy::restriction",
        "clippy::undocumented_unsafe_blocks",
        "clippy::unwrap_used",
        "clippy::expect_used",
        "clippy::disallowed_methods",
        "clippy::disallowed_method",
        "clippy::option_unwrap_used",
        "clippy::result_unwrap_used",
        "clippy::option_expect_used",
        "clippy::result_expect_used",
    ];
    KEPT.contains(&name.replace('-', "_").as_str())
}

/// Returns the lines of Cargo.toml's text `cargo` that set a lint or a lint group to anything
/// but deny or forbid, in a `[lints…]` table or through a dotted `lints.` key. A group allowed
/// at a higher priority than the lints at deny turns them off, so every level counts.
fn lints_lowered_in_cargo_toml(cargo: &str) -> Vec<usize> {
    let mut is_lints = false;
    let mut found = Vec::new();
    for (i, line) in cargo.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            let table = line.trim_matches(|c| c == '[' || c == ']').trim();
            is_lints = table.starts_with("lints") || table.starts_with("workspace.lints");
            continue;
        }
        if !is_lints && !line.starts_with("lints.") {
            continue;
        }
        let mut levels = line.split('"').skip(1).step_by(2);
        if levels.any(|level| !matches!(level, "deny" | "forbid")) {
            found.push(i + 1);
        }
    }
    found
}

/// Returns the lines of `text`, a build setting (Cargo.toml, a `.cargo/config`, a workflow or a
/// script), that lower a lint `holds_a_kept_lint` names with a flag of rustc or clippy (`-A`,
/// `-W`, `--allow`, `--warn`, `--force-warn`, or any `--cap-lints`), or that set a panic to
/// anything but unwind (`panic = "abort"`, `-C panic=abort`, `CARGO_PROFILE_RELEASE_PANIC`).
fn build_flags_that_turn_off_lints_or_unwinding(text: &str) -> Vec<usize> {
    const LOWERING: [&str; 5] = ["-A", "-W", "--allow", "--warn", "--force-warn"];
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let is_flag = |c: char| c.is_alphanumeric() || "_:-=.".contains(c);
        let words: Vec<&str> = line
            .split(|c| !is_flag(c))
            .filter(|w| !w.is_empty())
            .collect();
        let lowers = words.iter().enumerate().any(|(n, word)| {
            let lint = match LOWERING.contains(word) {
                true => words.get(n + 1).copied(),
                false => (LOWERING.iter()).find_map(|flag| {
                    let rest = word.strip_prefix(flag)?;
                    let rest = rest.strip_prefix('=').unwrap_or(rest);
                    (flag.len() == 2 || word.contains('=')).then_some(rest)
                }),
            };
            word.starts_with("--cap-lints") || lint.is_some_and(holds_a_kept_lint)
        });
        let lower = line.to_lowercase();
        let aborts = lower.match_indices("panic").any(|(at, _)| {
            let quotes = |c: char| c == ' ' || c == '"' || c == '\'';
            let rest = lower[at + "panic".len()..].trim_start_matches(quotes);
            let Some(value) = rest.strip_prefix(['=', ':']) else {
                return false;
            };
            !value.trim_start_matches(quotes).starts_with("unwind")
        });
        if lowers || aborts {
            found.push(i + 1);
        }
    }
    found
}

/// The check above finds each flag or setting that lowers a held lint (also by an old name) or
/// aborts on a panic, and leaves a flag that lowers another lint, `ls -A`, and a panic that
/// unwinds.
#[test]
fn finds_build_flags_that_turn_off_lints_or_unwinding() {
    let text = "RUSTFLAGS: -A linker-messages\n\
        RUSTFLAGS: -A clippy::unwrap_used\n\
        rustflags = [\"-Aclippy::restriction\"]\n\
        cargo clippy -- --cap-lints warn\n\
        ls -A $d\n\
        [profile.release]\npanic = \"abort\"\n\
        CARGO_PROFILE_RELEASE_PANIC: abort\n\
        rustflags = [\"-C\", \"panic=abort\"]\n\
        panic = \"unwind\"\n\
        cargo --config 'profile.release.panic=\"abort\"' build\n\
        cargo clippy -- -W clippy::style -D warnings\n\
        cargo clippy -- --allow=unsafe_code\n\
        cargo clippy -- -A clippy::disallowed_method\n";
    assert_eq!(
        build_flags_that_turn_off_lints_or_unwinding(text),
        [2, 3, 4, 7, 8, 9, 11, 12, 13, 14]
    );
}

/// The check above finds a lint or a group below deny, at any priority, in a table of its own
/// and through a dotted key, and leaves the lints at deny or forbid.
#[test]
fn finds_lints_lowered_in_cargo_toml() {
    let cargo = "lints.clippy.unwrap_used = \"warn\"\n\
        [lints.rust]\nunsafe_code = \"forbid\" # a comment\n\
        [lints.clippy]\nunwrap_used = \"deny\"\n\
        restriction = { level = \"allow\", priority = 1 }\n\
        style = \"warn\"\n\
        [lints.clippy.all]\nlevel = \"allow\"\npriority = 2\n\
        [profile.quick]\ninherits = \"release\"\n";
    assert_eq!(lints_lowered_in_cargo_toml(cargo), [1, 6, 7, 9]);
}

/// Returns whether clippy.toml's text `clippy` refuses the call `call`, on a line that is not
/// commented out with `#`.
fn is_refused(clippy: &str, call: &str) -> bool {
    let entry = format!("path = \"{call}\"");
    (clippy.lines()).any(|l| !l.trim_start().starts_with('#') && l.contains(&entry))
}

/// The check above takes a call as refused only on a line that is not commented out.
#[test]
fn a_call_commented_out_of_clippy_toml_is_not_refused() {
    let clippy = "disallowed-methods = [\n    { path = \"std::fs::write\", reason = \"…\" },\n\
        #    { path = \"std::fs::rename\", reason = \"…\" },\n]\n";
    assert!(is_refused(clippy, "std::fs::write"));
    assert!(!is_refused(clippy, "std::fs::rename"));
}

/// Returns the lines of `text` that turn off one of the lints of `the_lints_stay_on` for a
/// whole module (`#![allow(…)]`, unless only for the tests), or for a whole `impl`, `trait` or
/// `mod`, or that turn off a lint group that holds one of them anywhere. An attribute is read
/// whole, also when rustfmt has split it over several lines, and with its blanks taken out, as
/// `raw_call_allows_in` reads it, so `clippy:: style` is read as `clippy::style`. A `cfg_attr`
/// counts as being only for the tests when its condition is just `test`.
fn lints_turned_off_widely(text: &str) -> Vec<usize> {
    const GROUPS: [&str; 4] = [
        "clippy",
        "clippy::all",
        "clippy::style",
        "clippy::restriction",
    ];
    let lines = code_lines(text);
    let mut found = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim_start();
        if !line.starts_with('#') {
            continue;
        }
        let (attribute, last) = whole_attribute(&lines, i);
        let compact: String = attribute.split_whitespace().collect();
        let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let words: Vec<&str> = (compact.split(|c| !is_name(c)))
            .filter(|w| !w.is_empty())
            .collect();
        let lowers = words
            .iter()
            .any(|w| matches!(*w, "allow" | "expect" | "warn"));
        if !lowers || !words.iter().any(|w| holds_a_kept_lint(w)) {
            continue;
        }
        // The item the attribute stands on, after any other attributes.
        let item = (lines[last + 1..].iter())
            .map(|l| without_qualifiers(l.trim_start()))
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("");
        let is_for_a_block = ["impl", "trait ", "mod "]
            .iter()
            .any(|k| item.starts_with(k));
        let is_wide = line.starts_with("#![") || is_for_a_block;
        let is_group = words.iter().any(|w| GROUPS.contains(w));
        if !is_only_for_tests(&attribute) && (is_wide || is_group) {
            found.push(i + 1);
        }
    }
    found
}

/// Returns the attribute that starts on line `first` of `lines`, a file's `code_lines`, whole up
/// to the `]` that closes it, also when rustfmt has split it over several lines, with the line
/// where it ends.
fn whole_attribute(lines: &[String], first: usize) -> (String, usize) {
    let mut attribute = String::new();
    let mut depth = 0;
    let mut last = first;
    for (n, part) in lines[first..].iter().enumerate() {
        attribute.push_str(part);
        attribute.push(' ');
        depth += part.matches('[').count() as i64 - part.matches(']').count() as i64;
        last = first + n;
        if depth <= 0 {
            break;
        }
    }
    (attribute, last)
}

/// Returns whether `attribute` holds only in the tests' build: a `cfg_attr` whose condition is
/// just `test`. A condition such as `any(test, unix)` holds outside the tests too.
fn is_only_for_tests(attribute: &str) -> bool {
    (attribute.split_once("cfg_attr("))
        .and_then(|(_, rest)| rest.split_once(','))
        .is_some_and(|(condition, _)| condition.trim() == "test")
}

/// The check above finds a lint turned off for a module, for an `impl` (also behind another
/// attribute), for a `trait` and for a `mod`, one in an attribute split over several lines, one
/// behind a `cfg_attr` that holds outside the tests too, and a lint group that holds one of them
/// turned off even for a function, also with a blank in its name. It finds a lint turned off by
/// an old name that clippy still takes. It leaves one turned off for a statement or a function,
/// and the tests' own `cfg_attr(test, …)`. Before, `clippy:: style` (#341 R2-2) and
/// `result_unwrap_used` (#341 R2-1) passed.
#[test]
fn finds_a_lint_turned_off_widely() {
    let text = "#![allow(clippy::disallowed_methods)]\n\
        #![cfg_attr(test, allow(clippy::unwrap_used))]\n\
        #[allow(clippy::disallowed_methods)]\nimpl crate::App {\n}\n\
        #[allow(clippy::unwrap_used)]\n#[cfg(unix)]\nunsafe impl Send for A {\n}\n\
        #[allow(clippy::expect_used)]\nmod inner {\n}\n\
        #[allow(clippy::disallowed_methods)] // a reason\nfn f() {\n    \
        #[allow(clippy::unwrap_used)] // a reason\n    let x = y.unwrap();\n}\n\
        #![allow(\n    clippy::too_many_lines,\n    clippy::expect_used\n)]\n\
        #![cfg_attr(any(test, unix), allow(clippy::unwrap_used))]\n\
        #[allow(clippy::unwrap_used)]\npub trait T {\n}\n\
        #[allow(clippy::style)] // a reason\nfn g() {\n}\n\
        #![allow(clippy::restriction)]\n\
        #![deny(clippy::all)]\n\
        #[allow(clippy:: style)] // a reason\nfn h() {\n}\n\
        #![allow(clippy::result_unwrap_used)]\n";
    assert_eq!(
        lints_turned_off_widely(text),
        [1, 3, 6, 10, 18, 22, 23, 26, 29, 31, 34]
    );
}

/// Every `#[allow(…)]` or `#[expect(…)]` outside the tests says why it is there, in a comment on
/// its own line or in a comment alone on the next line. A reader then knows what the exception
/// is for, and when it may go. A comment before the attribute, or one after the code on the
/// next line, is about other code as often as not, so neither counts.
#[test]
fn every_allow_gives_its_reason() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let lines = allows_without_reason(&text);
        wrong.extend(lines.iter().map(|line| format!("{file}:{line}")));
    }
    assert!(
        wrong.is_empty(),
        "an #[allow(…)] without its reason (say why in a comment on its line):\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines of `text` outside the tests with an attribute that allows or expects a
/// lint and no comment that gives its reason: one on that line, or a plain comment (not a doc
/// comment) alone on the next.
fn allows_without_reason(text: &str) -> Vec<usize> {
    let (code, comments) = (code_lines(text), comment_lines(text));
    let comment = |j: usize| comments.get(j).map_or("", |c| c.trim());
    let is_plain = |c: &str| !c.is_empty() && !c.starts_with("///") && !c.starts_with("//!");
    let is_reason_alone =
        |j: usize| code.get(j).is_some_and(|c| c.trim().is_empty()) && is_plain(comment(j));
    (0..tests_start(&code))
        .filter(|&i| {
            let line = code[i].trim_start();
            line.starts_with('#')
                && (line.contains("allow(") || line.contains("expect("))
                && comment(i).is_empty()
                && !is_reason_alone(i + 1)
        })
        .map(|i| i + 1)
        .collect()
}

/// The check above finds an allow or expect with no reason, also behind `cfg_attr`, under a doc
/// comment, under a comment before it and over code with a comment after it. It passes one with
/// its reason on its line or alone on the next.
#[test]
fn finds_an_allow_without_its_reason() {
    let text = "#[allow(dead_code)]\nfn a() {}\n/// Does b.\n\
        #[cfg_attr(test, allow(unused))]\nfn b() {}\n#[allow(unused)] // a reason\nfn c() {}\n\
        #[allow(unused)]\n// a reason\nfn d() {}\n// a comment about e\n#[allow(unused)]\n\
        fn e() {}\n#[expect(unused)]\nfn f() {}\n#[allow(unused)]\nfn g() {} // about g\n\
        #[expect(unused)] // a reason\nfn h() {}\n\
        #[cfg(test)]\nmod tests {\n    #[allow(unused)]\n    fn t() {}\n}\n";
    assert_eq!(allows_without_reason(text), [1, 4, 12, 14, 16]);
}

/// Every `#[allow(clippy::disallowed_methods)]` outside the tests stands in a function that
/// `ALLOWED_RAW_CALLS` lists, with one row for each allow and the reason it must make the raw
/// call. clippy.toml refuses the raw calls, so an allow is the only way past the one function
/// for each change on the disk, program started, decode, lock and text drawn. A new allow is
/// then a new row, which is an exception the maintainer approves, and a way around a rule that
/// needs one counts as closed (AGENTS.md *Fix the root, once*). A row that no allow stands for
/// any more, as its function is gone or holds fewer, fails too, so the table keeps no place
/// open that no code needs.
#[test]
fn raw_calls_are_allowed_only_where_listed() {
    let wrong = raw_call_allows_not_listed(&rust_sources(), ALLOWED_RAW_CALLS);
    assert!(
        wrong.is_empty(),
        "an #[allow(clippy::disallowed_methods)] that ALLOWED_RAW_CALLS does not list, or a row \
         that no allow stands for (a new row is an exception: ask the maintainer):\n{}",
        wrong.join("\n")
    );
}

/// Returns what `raw_calls_are_allowed_only_where_listed` reports for `sources` and the table
/// `listed`: each row without its function or its reason, each allow on a whole function, each
/// allow in no function, and each function whose allows are not as many as its rows. The files
/// built only for the tests, such as these rules, are passed over, as their allows are the
/// tests' own.
fn raw_call_allows_not_listed(
    sources: &[(String, String)],
    listed: &[(&str, &str, &str)],
) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut found = std::collections::BTreeMap::<(String, String), Vec<usize>>::new();
    let tests = test_only_files(sources);
    for (file, text) in sources.iter().filter(|(file, _)| !tests.contains(file)) {
        for (line, function, covers) in raw_call_allows_in(text) {
            if covers == AllowCovers::WholeFunction && !function.is_empty() {
                wrong.push(format!(
                    "{file}:{line}: an #[allow(clippy::disallowed_methods)] on the whole fn \
                     {function}: put it on the statement that makes the raw call"
                ));
            }
            found
                .entry((file.clone(), function))
                .or_default()
                .push(line);
        }
    }
    let mut rows = std::collections::BTreeMap::<(String, String), usize>::new();
    for (file, function, reason) in listed {
        if function.is_empty() || reason.trim().is_empty() {
            wrong.push(format!(
                "ALLOWED_RAW_CALLS: the row of {file} {function:?} needs its function and its \
                 reason"
            ));
        }
        *rows
            .entry((file.to_string(), function.to_string()))
            .or_default() += 1;
    }
    let functions: std::collections::BTreeSet<_> = found.keys().chain(rows.keys()).collect();
    for key in functions {
        let (file, function) = key;
        let lines = found.get(key).map_or(&[][..], Vec::as_slice);
        let row_count = rows.get(key).copied().unwrap_or(0);
        if function.is_empty() {
            wrong.extend(lines.iter().map(|line| {
                format!("{file}:{line}: an #[allow(clippy::disallowed_methods)] in no function")
            }));
        } else if lines.len() != row_count {
            wrong.push(format!(
                "{file}: fn {function} holds {} #[allow(clippy::disallowed_methods)] at lines \
                 {lines:?}, and ALLOWED_RAW_CALLS has {row_count} rows for it",
                lines.len()
            ));
        }
    }
    wrong
}

/// Returns each attribute of `text` outside the tests that turns off clippy's
/// `disallowed_methods` with `allow` or `expect`, or lowers it with `warn`, under which an
/// `allow(warnings)` turns it off, as (its line, counted from 1, its function,
/// what it covers). Its function is the one it stands on, or else the innermost one whose body
/// holds it, or "" when it is in none. It covers the whole function when it stands on the
/// function or is an inner `#![…]`, which covers the body it is in. One on a statement covers
/// that statement with every block it holds, such as a `match`, a closure or a bare `{ … }`:
/// that much is left to review. It is found in every spelling: an inner `#![…]`, beside other
/// lints, inside a `cfg_attr` whose condition is not just `test`, split over several lines as
/// rustfmt writes it, with blanks in its path, and under the lint's old name
/// `clippy::disallowed_method`, which clippy still takes. One under `#[cfg(test)]`, also when that
/// attribute comes after it, belongs to the tests. A lint group that holds `disallowed_methods`
/// is not looked for here, as `lints_turned_off_widely` refuses it everywhere, and the
/// `warnings` group does not reach the lint, which Cargo.toml sets to deny.
fn raw_call_allows_in(text: &str) -> Vec<(usize, String, AllowCovers)> {
    let lines = code_lines(text);
    let in_test_code = test_code_lines(&lines);
    let mut found = Vec::new();
    for (i, line) in lines[..tests_start(&lines)].iter().enumerate() {
        if !line.trim_start().starts_with('#') || in_test_code[i] {
            continue;
        }
        let (attribute, last) = whole_attribute(&lines, i);
        let compact: String = attribute.split_whitespace().collect();
        let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let words: Vec<&str> = (compact.split(|c| !is_name(c)))
            .filter(|w| !w.is_empty())
            .collect();
        let turns_off = words
            .iter()
            .any(|w| matches!(*w, "allow" | "expect" | "warn"));
        let names_the_lint = words.iter().any(|w| {
            matches!(
                *w,
                "clippy::disallowed_methods" | "clippy::disallowed_method"
            )
        });
        if !turns_off || !names_the_lint || is_only_for_tests(&attribute) {
            continue;
        }
        // The other attributes after it, up to the item they all stand on.
        let (mut next, mut is_for_tests) = (last + 1, false);
        while let Some(line) = lines.get(next).map(|l| l.trim()) {
            if line.is_empty() {
                next += 1;
            } else if line.starts_with('#') {
                let (other, end) = whole_attribute(&lines, next);
                is_for_tests |= other.split_whitespace().collect::<String>() == "#[cfg(test)]";
                next = end + 1;
            } else {
                break;
            }
        }
        if is_for_tests {
            continue;
        }
        // An inner `#![…]` covers what it is in, never the item after it.
        let is_inner = compact.starts_with("#!");
        let item = lines.get(next).map_or("", |l| l.trim());
        let stands_on = function_name(item).filter(|_| !item.ends_with(';') && !is_inner);
        let covers = match stands_on.is_some() || is_inner {
            true => AllowCovers::WholeFunction,
            false => AllowCovers::Statement,
        };
        let function = (stands_on.map(str::to_owned))
            .or_else(|| enclosing_function(&lines, i))
            .unwrap_or_default();
        found.push((i + 1, function, covers));
    }
    found
}

/// Returns the name of the innermost function of `lines`, a file's `code_lines`, whose body
/// holds the line `at`, or `None` when no function holds it.
fn enclosing_function(lines: &[String], at: usize) -> Option<String> {
    (0..at).rev().find_map(|j| {
        let line = &lines[j];
        let name = function_name(line).filter(|_| !line.ends_with(';'))?;
        let braces = |brace: char| line.matches(brace).count();
        let is_one_line = line.ends_with('}') && braces('{') == braces('}');
        let last = match is_one_line {
            true => j,
            false => block_end(lines, j).unwrap_or(j),
        };
        (last >= at).then(|| name.to_owned())
    })
}

/// The check above finds an allow of a raw call in each spelling, with the function it stands
/// on or sits in and whether it covers the whole function, and one in no function, also a
/// `warn` of the lint and an allow under its old name. It passes over the tests' own: under
/// `#[cfg(test)]`, before it, behind `cfg_attr(test, …)` and in `mod tests`. Another lint is not
/// its concern.
/// Risk: an allow in a spelling the check does not read lets a raw call in unlisted, and one
/// taken for a statement's that covers its whole function lets a raw call in beside it.
#[test]
fn finds_a_raw_call_allowed_in_every_spelling() {
    let text = "fn listed() {
    #[allow(clippy::disallowed_methods)] // a reason
    let f = std::fs::File::open(p);
}
fn combined() {
    #[allow(dead_code, clippy::disallowed_methods)] // a reason
    let f = std::fs::File::open(p);
}
#[expect(clippy::disallowed_methods)] // a reason
fn expected() {}
fn inner() {
    #![allow(clippy::disallowed_methods)]
}
#[cfg_attr(unix, allow(clippy::disallowed_methods))] // a reason
fn on_unix() {
}
fn split() {
    #[allow(
        clippy::too_many_lines,
        clippy :: disallowed_methods
    )]
    let f = x();
}
#![allow(clippy::disallowed_methods)]
#[allow(clippy::disallowed_methods)]
impl A {
    fn method() {}
}
fn twice() {
    #[allow(clippy::disallowed_methods)] // a reason
    a();
    #[allow(clippy::disallowed_methods)] // a reason
    b();
}
#[cfg_attr(test, allow(clippy::disallowed_methods))] // the tests' own
fn for_tests() {
}
#[cfg(test)]
fn test_helper() {
    #[allow(clippy::disallowed_methods)] // a reason
    a();
}
#[allow(clippy::disallowed_methods)] // a reason
#[cfg(test)]
fn test_helper_too() {}
#[deny(clippy::disallowed_methods)]
fn denied() {}
#[allow(clippy::disallowed_types)] // a reason
fn other_lint() {}
fn lowered() {
    #[warn(clippy::disallowed_methods)] // a reason
    let f = x();
}
fn old_name() {
    #[allow(renamed_and_removed_lints, clippy::disallowed_method)] // a reason
    let f = x();
}
#[cfg(test)]
mod tests {
    #[allow(clippy::disallowed_methods)] // a reason
    fn t() {}
}
";
    let allows = raw_call_allows_in(text);
    let found: Vec<(usize, &str, AllowCovers)> = (allows.iter())
        .map(|(line, function, covers)| (*line, function.as_str(), *covers))
        .collect();
    let (statement, whole) = (AllowCovers::Statement, AllowCovers::WholeFunction);
    assert_eq!(
        found,
        [
            (2, "listed", statement),
            (6, "combined", statement),
            (9, "expected", whole),
            (12, "inner", whole),
            (14, "on_unix", whole),
            (18, "split", statement),
            (24, "", whole),
            (25, "", statement),
            (30, "twice", statement),
            (32, "twice", statement),
            (51, "lowered", statement),
            (55, "old_name", statement),
        ]
    );
}

/// The check above passes a function with as many rows as allows, and finds a new allow in a
/// function the table does not list, a second allow in one it lists once, an allow on a whole
/// function, also one the table lists, an allow in no function (also an inner one at the top
/// of a file before a function), a row whose function or file is gone, and a row without its
/// function or reason.
/// Risk: a raw call allowed anew, or a row left behind, passes without the maintainer's yes,
/// as does a raw call added beside an allow moved up onto its whole function.
#[test]
fn finds_a_raw_call_allowed_outside_the_table() {
    let text = "fn listed() {
    #[allow(clippy::disallowed_methods)] // a reason
    a();
}
fn twice() {
    #[allow(clippy::disallowed_methods)] // a reason
    a();
    #[allow(clippy::disallowed_methods)] // a reason
    b();
}
fn new_one() {
    #[allow(clippy::disallowed_methods)] // a reason
    a();
}
#[allow(clippy::disallowed_methods)] // a reason
fn whole() {
    a();
}
fn whole_inside() {
    #![allow(clippy::disallowed_methods)]
    a();
}
#![allow(clippy::disallowed_methods)]
fn after_a_module_allow() {}
";
    let sources = [("a.rs".to_owned(), text.to_owned())];
    let whole = [
        "a.rs:15: an #[allow(clippy::disallowed_methods)] on the whole fn whole: put it on the \
         statement that makes the raw call",
        "a.rs:20: an #[allow(clippy::disallowed_methods)] on the whole fn whole_inside: put it \
         on the statement that makes the raw call",
    ];
    let listed = [
        ("a.rs", "whole", "a reason"),
        ("a.rs", "whole_inside", "a reason"),
        ("a.rs", "listed", "a reason"),
        ("a.rs", "twice", "a reason"),
        ("a.rs", "gone", "a reason"),
        ("a.rs", "", "a reason"),
        ("b.rs", "listed", " "),
    ];
    assert_eq!(
        raw_call_allows_not_listed(&sources, &listed),
        [
            whole[0],
            whole[1],
            "ALLOWED_RAW_CALLS: the row of a.rs \"\" needs its function and its reason",
            "ALLOWED_RAW_CALLS: the row of b.rs \"listed\" needs its function and its reason",
            "a.rs:23: an #[allow(clippy::disallowed_methods)] in no function",
            "a.rs: fn gone holds 0 #[allow(clippy::disallowed_methods)] at lines [], and \
             ALLOWED_RAW_CALLS has 1 rows for it",
            "a.rs: fn new_one holds 1 #[allow(clippy::disallowed_methods)] at lines [12], and \
             ALLOWED_RAW_CALLS has 0 rows for it",
            "a.rs: fn twice holds 2 #[allow(clippy::disallowed_methods)] at lines [6, 8], and \
             ALLOWED_RAW_CALLS has 1 rows for it",
            "b.rs: fn listed holds 0 #[allow(clippy::disallowed_methods)] at lines [], and \
             ALLOWED_RAW_CALLS has 1 rows for it",
        ]
    );
    let all_listed = [
        ("a.rs", "whole", "a reason"),
        ("a.rs", "whole_inside", "a reason"),
        ("a.rs", "listed", "a reason"),
        ("a.rs", "twice", "a reason"),
        ("a.rs", "twice", "another reason"),
        ("a.rs", "new_one", "a reason"),
    ];
    assert_eq!(
        raw_call_allows_not_listed(&sources, &all_listed),
        [
            whole[0],
            whole[1],
            "a.rs:23: an #[allow(clippy::disallowed_methods)] in no function",
        ]
    );
}

/// Returns the lines of the statements of `text` outside the tests that drop the result of one
/// of file_io's writers, with `let _ =` (or `let _: T =`), `_ =`, `.ok();`,
/// `.unwrap_or_default();`, `.unwrap_or(());`, `drop(…)`, `let _name =` where `_name` is not
/// used again in its function, `if let Ok(…) =` with no `else`, or a statement that ends in a
/// method taking nothing that could tell the error (`last_method_drops_its_receiver`). A raw
/// change on the disk of the standard library's, or an image encoded (`RAW_WRITES`), dropped
/// so is found too, unless a comment in the statement or in the comment lines just above it
/// says why its failure is not told, with "Not told:". An encoder's failure dropped left a
/// printed page blank without a word.
fn dropped_writes_in(text: &str, wrappers: &[(String, bool)]) -> Vec<usize> {
    const KEYWORDS: [&str; 7] = ["if", "while", "match", "return", "let", "else", "for"];
    let lines = code_lines(text);
    let comments = comment_lines(text);
    let end = tests_start(&lines);
    let mut found = Vec::new();
    let (mut first_line, mut statement) = (0, String::new());
    // How deep the braces go, the depths of the blocks of an `if let Ok(…) =` around a writer
    // with their first lines, and the line of such a block just closed, which an `else` must
    // follow.
    let (mut depth, mut if_ok_blocks, mut needs_else) = (0usize, Vec::new(), None);
    for (i, line) in lines[..end].iter().enumerate() {
        for c in line.chars().chain([' ']) {
            if !matches!(c, ';' | '{' | '}') {
                if statement.trim().is_empty() {
                    first_line = i + 1;
                }
                statement.push(c);
                continue;
            }
            let words = without_attributes(statement.trim());
            if let Some(line) = needs_else.take()
                && !words.starts_with("else")
            {
                found.push(line);
            }
            let is_writer = |writer: &&str| words.contains(writer);
            let is_wrapper = |(wrapper, _): &(String, bool)| mentions_call(words, wrapper);
            match c {
                '{' => {
                    depth += 1;
                    if words.starts_with("if let Ok(")
                        && (FILE_IO_WRITERS.iter().any(is_writer)
                            || wrappers.iter().any(is_wrapper))
                    {
                        if_ok_blocks.push((depth, first_line));
                    }
                }
                '}' => {
                    if if_ok_blocks.last().is_some_and(|(at, _)| *at == depth) {
                        needs_else = if_ok_blocks.pop().map(|(_, line)| line);
                    }
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            }
            let starts_with_keyword = KEYWORDS.contains(&words.split(' ').next().unwrap_or(""));
            let dropped_outright = words.starts_with("let _ =")
                || words.starts_with("let _:")
                || words.starts_with("_ =")
                || (c == ';'
                    && (words.ends_with(".unwrap_or_default()")
                        || words.ends_with(".unwrap_or(())")))
                || (c == ';' && !starts_with_keyword && last_method_drops_its_receiver(words));
            let dropped = dropped_outright || is_unused_binding(words, &lines[..end], i);
            // The statement's lines, and the lines of comment alone just above it.
            let says_why = || {
                let above = (0..first_line.saturating_sub(1))
                    .rev()
                    .take_while(|&j| lines[j].trim().is_empty() && !comments[j].trim().is_empty())
                    .last()
                    .unwrap_or(first_line.saturating_sub(1));
                (above..=i).any(|j| comments.get(j).is_some_and(|c| c.contains("Not told:")))
            };
            // A wrapper of the crate's is held as a raw write is: a comment may say why its
            // failure is not told, as for a thumbnail of the shared cache.
            // A result that holds a value, such as a lock file, may be bound to a name only to
            // be held, so only a drop outright counts for it.
            let holds_nothing = |w: &(String, bool)| !w.1 && is_wrapper(w);
            let holds_a_value = |w: &(String, bool)| w.1 && is_wrapper(w);
            let drops_a_raw_write = (dropped
                && (RAW_WRITES.iter().any(is_writer) || wrappers.iter().any(holds_nothing)))
                || (dropped_outright && wrappers.iter().any(holds_a_value))
                || RAW_WRITES.iter().any(|w| is_dropped(words, w))
                || wrappers.iter().any(|(w, _)| is_dropped(words, w));
            if (dropped && FILE_IO_WRITERS.iter().any(is_writer))
                || FILE_IO_WRITERS.iter().any(|w| is_dropped(words, w))
                || (drops_a_raw_write && !says_why())
            {
                found.push(first_line);
            }
            statement.clear();
        }
    }
    found
}

/// Returns the calls (`name(`) of the crate's functions outside the tests whose `Result` carries
/// the error of a write, each with whether the result holds a value. A function that returns
/// nothing but the outcome (`Result<()`, `Result<(), E>`) counts when it makes a write of
/// `FILE_IO_WRITERS` or `RAW_WRITES`, or calls another such function. A function whose result
/// holds a value counts when it passes such a call's result on (`passes_on_the_result_of`), so
/// that `save_copy_with_sidecar` is held too, but `open_and_lock`, whose `create(true)` only
/// says how the file is opened, is not. Before, only a function that returned nothing counted,
/// so `let _ = save_copy_with_sidecar(…)` passed.
fn writers_through_wrappers(sources: &[(String, String)]) -> Vec<(String, bool)> {
    let mut functions = Vec::new();
    for (file, text) in sources {
        let lines = code_lines(text);
        for f in functions_in(file, &lines) {
            let body: Vec<&str> = lines[f.lines.clone()].iter().map(|l| l.as_str()).collect();
            let signature_end = body.iter().position(|l| l.contains('{')).unwrap_or(0);
            let signature = body[..=signature_end].join(" ");
            if !signature.contains("Result<") {
                continue;
            }
            let holds_a_value =
                !(signature.contains("Result<()") || signature.contains("Result<(),"));
            let body = body[signature_end + 1..].join("\n");
            functions.push((format!("{}(", f.name), body, holds_a_value));
        }
    }
    let mut writers: Vec<(String, bool)> = Vec::new();
    loop {
        let known = writers.len();
        for (call, body, holds_a_value) in &functions {
            let makes_a_write = (RAW_WRITES.iter().chain(&FILE_IO_WRITERS)).any(|w| {
                if *holds_a_value {
                    passes_on_the_result_of(body, w)
                } else {
                    body.contains(w)
                }
            });
            let calls_a_writer = writers.iter().any(|(w, value)| {
                if *holds_a_value || *value {
                    passes_on_the_result_of(body, w)
                } else {
                    mentions_call(body, w)
                }
            });
            if (makes_a_write || calls_a_writer) && !writers.iter().any(|(w, _)| w == call) {
                writers.push((call.clone(), *holds_a_value));
            }
        }
        if writers.len() == known {
            return writers;
        }
    }
}

/// Returns whether `body` passes on the result of a call of `call` (`name(`): the call, with
/// any methods chained after it (`.map_err(…)`), is followed by `?`, or ends the body, a
/// block or a `return`.
fn passes_on_the_result_of(body: &str, call: &str) -> bool {
    // Returns where the parenthesis closes that is open at `from`.
    let after_parentheses = |from: usize| {
        let mut depth = 1;
        let close = body[from..].char_indices().find(|&(_, c)| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth == 0
        });
        close.map(|(at, _)| from + at + 1)
    };
    let starts_a_name = call.starts_with(is_word_char);
    body.match_indices(call).any(|(at, _)| {
        if starts_a_name && body[..at].ends_with(is_word_char) {
            return false;
        }
        let Some(mut end) = after_parentheses(at + call.len()) else {
            return false;
        };
        while let Some(rest) = body[end..].trim_start().strip_prefix('.') {
            let method_start = body.len() - rest.len();
            let name_length = rest.find(|c: char| !is_word_char(c)).unwrap_or(rest.len());
            if !rest[name_length..].starts_with('(') {
                break;
            }
            match after_parentheses(method_start + name_length + 1) {
                Some(next) => end = next,
                None => return false,
            }
        }
        let rest = body[end..].trim_start();
        let statement_start = body[..at].rfind([';', '{', '}']).map_or(0, |s| s + 1);
        let is_returned = body[statement_start..at].trim_start().starts_with("return");
        rest.starts_with('?')
            || rest.is_empty()
            || rest.starts_with('}')
            || (rest.starts_with(';') && is_returned)
    })
}

/// Returns `statement` without the attributes in front of it (`#[allow(…)]`, `#[cfg(…)]`), so
/// that a statement under one is read as the statement it is.
fn without_attributes(statement: &str) -> &str {
    let mut rest = statement;
    while let Some(inside) = rest.strip_prefix("#[") {
        let mut depth = 1;
        let end = inside.find(|c| {
            depth += match c {
                '[' => 1,
                ']' => -1,
                _ => 0,
            };
            depth == 0
        });
        let Some(end) = end else {
            return rest;
        };
        rest = inside[end + 1..].trim_start();
    }
    rest
}

/// Returns whether `statement`, on line `at` of `lines`, binds a name that starts with `_`
/// (`let _name = …`) that its function uses nowhere else. Before, a use anywhere in the file
/// counted, so a `_done` of another function let the write's result go.
fn is_unused_binding(statement: &str, lines: &[String], at: usize) -> bool {
    let Some(rest) = statement.strip_prefix("let _") else {
        return false;
    };
    let starts = |j: &usize| function_name(&lines[*j]).is_some();
    let first = (0..=at).rev().find(starts).unwrap_or(0);
    let next = (at + 1..lines.len()).find(starts).unwrap_or(lines.len());
    let text = &lines[first..next].join("\n");
    let name_length = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
    let Some(name) = name_length.filter(|&n| n > 0).map(|n| &statement[4..5 + n]) else {
        return false;
    };
    let is_word_at = |at: usize| {
        let around = [
            text[..at].chars().next_back(),
            text[at + name.len()..].chars().next(),
        ];
        !around
            .into_iter()
            .flatten()
            .any(|c| c.is_alphanumeric() || c == '_')
    };
    text.match_indices(name)
        .filter(|(at, _)| is_word_at(*at))
        .count()
        < 2
}

/// Returns whether `statement` assigns with `=`, not counting `==`, `!=`, `<=`, `>=` and `=>`.
fn assigns(statement: &str) -> bool {
    let chars: Vec<char> = statement.chars().collect();
    (0..chars.len()).any(|i| {
        let (before, after) = (i.checked_sub(1).map(|b| chars[b]), chars.get(i + 1));
        chars[i] == '='
            && !matches!(before, Some('=' | '!' | '<' | '>'))
            && !matches!(after, Some('=' | '>'))
    })
}

/// Returns whether `statement`, a statement of its own that assigns nothing, ends in a method
/// that takes nothing that could tell an error: no argument (`.err()`, `.ok()`, `.is_ok()`),
/// `drop`, `()`, or a closure whose argument is `_` (`.unwrap_or_else(|_| ())`). Whatever its
/// receiver gave, an error among it, then goes nowhere. `.unwrap()` panics on it instead.
/// Before, only `.ok()`, `.unwrap_or_default()` and `.unwrap_or(())` were found, so `.err();`
/// and `.for_each(drop);` passed.
fn last_method_drops_its_receiver(statement: &str) -> bool {
    if assigns(statement) || statement.trim_end().ends_with(".unwrap()") {
        return false;
    }
    let Some(inside) = statement.trim_end().strip_suffix(')') else {
        return false;
    };
    let mut depth = 1;
    let open = inside.char_indices().rev().find(|&(_, c)| {
        depth += match c {
            ')' => 1,
            '(' => -1,
            _ => 0,
        };
        depth == 0
    });
    let Some((open, _)) = open else {
        return false;
    };
    let receiver = inside[..open].trim_end_matches(is_word_char);
    let arguments = inside[open + 1..].trim();
    receiver.ends_with('.')
        && (["", "drop", "()"].contains(&arguments)
            || arguments.starts_with("|_")
            || arguments.starts_with("|()|"))
}

/// Returns whether `statement` drops the result of `writer` with `drop(…)`, also through a path
/// (`drop(file_io::put_file(…))`).
fn is_dropped(statement: &str, writer: &str) -> bool {
    statement.match_indices(writer).any(|(at, _)| {
        let path_chars = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        statement[..at]
            .trim_end_matches(path_chars)
            .ends_with("drop(")
    })
}

/// A write that fails is told, never dropped: the result of each of file_io's writers is
/// handled, or passed on with `?`. A copy, a sidecar or one of Glimt's own files that was not
/// written would otherwise look saved. `write_atomic` and `write_later` tell their failures
/// themselves.
#[test]
fn write_results_are_not_dropped() {
    let (mut wrong, sources) = (Vec::new(), rust_sources());
    let wrappers = writers_through_wrappers(&sources);
    for (file, text) in &sources {
        wrong.extend(
            dropped_writes_in(text, &wrappers)
                .iter()
                .map(|line| format!("{file}:{line}")),
        );
    }
    assert!(
        wrong.is_empty(),
        "the result of a write dropped (handle it, or pass it on with ?):\n{}",
        wrong.join("\n")
    );
}

/// The check above finds a dropped write in each of its forms, also over several lines, in a
/// match arm and under an attribute, and leaves a write that is handled alone, and a bound name
/// that is used.
#[test]
fn finds_a_dropped_write() {
    let text = "fn a() {\n    let _ = replace_file(p, b);\n    _ = create_file(p, b);\n    \
        put_file(a, b,\n        Transfer::Copy).ok();\n    let _ =\n        crate::files::file_io::\
        rename_never_over(a, b);\n    if let Err(e) = replace_name(p, b) {\n        say(e);\n    \
        }\n    replace_file(p, b)?;\n    let made = create_file(p, b).ok();\n    \
        let _ = tx.send(1);\n    drop(file_io::put_file(a, b, Transfer::Copy));\n    \
        let _copied = put_file(a, b, Transfer::Copy);\n    let _kept = put_file(a, b, Transfer::Copy);\n    \
        say(_kept);\n    let _held = file_lock(p);\n    match x {\n        \
        A => drop(sync_folder(p)),\n        B => drop(thumbnail(p)),\n    }\n    \
        if let Ok(_) = replace_name(p, b) {\n        noted();\n    }\n    \
        put_file(a, b, Transfer::Copy).unwrap_or_default();\n    \
        let _: std::io::Result<()> = create_file(p, b);\n    \
        if let Ok(()) = replace_file(p, b) {\n        noted();\n    } else {\n        \
        say();\n    }\n    let n = text.len().unwrap_or_default();\n}\n";
    assert_eq!(
        dropped_writes_in(text, &[]),
        [2, 3, 4, 6, 14, 15, 20, 23, 26, 27]
    );
    // A removal of Glimt's own file, whose failure must be told too.
    let removals = "fn a() {\n    let _ = remove_own(plan);\n    remove_own_or_tell(plan);\n}\n";
    assert_eq!(dropped_writes_in(removals, &[]), [2]);
    // A raw change on the disk, dropped in each form, unless a comment says why it is not told.
    let raw = "fn a() {\n    let _ = std::fs::remove_file(p);\n    \
        drop(std::fs::create_dir_all(d));\n    std::fs::set_permissions(p, m).ok();\n    \
        // Not told: the write into it that follows tells.\n    \
        drop(std::fs::create_dir_all(d));\n    \
        let _ = std::fs::remove_dir_all(d); // Not told: a folder of its own\n    \
        std::fs::remove_file(p)?;\n    \
        let _ = JpegEncoder::new(&mut jpeg).encode_image(&flat);\n    \
        #[allow(clippy::disallowed_methods)] // a reason for the allow\n    \
        let _ = std::fs::remove_file(plan);\n    #[cfg(unix)]\n    \
        let _ = replace_file(p, b);\n    #[allow(clippy::disallowed_methods)]\n    \
        // Not told: a folder of its own\n    let _ = std::fs::remove_dir_all(d);\n}\n";
    assert_eq!(dropped_writes_in(raw, &[]), [2, 3, 4, 9, 10, 12]);
    // A folder made with a DirBuilder, by its path or through a name, over several lines.
    let builder = "fn a() {\n    let _ = std::fs::DirBuilder::new()\n        .recursive(true)\n        \
        .create(d);\n    let b = DirBuilder::new();\n    b.create(d).ok();\n}\n";
    assert_eq!(dropped_writes_in(builder, &[]), [2, 6]);
    // A statement that ends in a method that takes no error, and a `_name` used only in another
    // function, which before passed. A closure that names the error passes.
    let more = "fn a() {\n    \
        paths.iter().map(|p| file_io::replace_name(p, b)).for_each(drop);\n    \
        file_io::replace_file(p, b).unwrap_or_else(|_| ());\n    \
        file_io::replace_file(p, b).err();\n    \
        replace_file(p, b).unwrap_or_else(|e| save_failed(e));\n    \
        let _done = replace_file(p, b);\n    if a == b {\n        tell(replace_file(p, b));\n    \
        }\n}\nfn b() {\n    say(_done);\n}\n";
    assert_eq!(dropped_writes_in(more, &[]), [2, 3, 4, 6]);
}

/// The check above finds a dropped write through a function of the crate that passes a writer's
/// result on, also through two of them, and leaves a function that writes nothing or returns
/// no result. Before, `drop(write_thumbnail(…))` and `let _ = trash::trash(&paths)` passed.
#[test]
fn finds_a_write_dropped_through_a_wrapper() {
    let library = "pub fn trash(p: &[PathBuf]) -> Result<(), String> {\n    \
        put_file(a, b, Transfer::Move).map_err(|e| e.to_string())\n}\nfn thumb(p: &Path)\n    \
        -> std::io::Result<()> {\n    write_beside_without_folder_sync(p, b)\n}\n\
        fn outer() -> std::io::Result<()> {\n    thumb(p)\n}\n\
        fn count() -> Result<usize, ()> {\n    Ok(1)\n}\n\
        fn opened() -> Result<File> {\n    o.create(true).open(p)\n}\nfn quiet() {\n    let _ = 1;\n}\n\
        fn locked() -> Result<File> {\n    let f = open(p, o.create(true))?;\n    Ok(f)\n}\n\
        fn saved() -> io::Result<Option<String>> {\n    \
        replace_name(p, b).map_err(|e| e.to_string())?;\n    Ok(None)\n}\n\
        fn copied() -> io::Result<u64> {\n    if a {\n        return put_file(a, b, Transfer::Copy);\n    \
        }\n    Ok(0)\n}\n";
    let wrappers = writers_through_wrappers(&[("lib.rs".to_string(), library.to_string())]);
    let names: Vec<(&str, bool)> = wrappers.iter().map(|(w, v)| (w.as_str(), *v)).collect();
    assert_eq!(
        names,
        [
            ("trash(", false),
            ("thumb(", false),
            ("outer(", false),
            ("opened(", true),
            ("saved(", true),
            ("copied(", true)
        ]
    );
    // A result that holds a value is found dropped outright, but a name bound to hold it, such
    // as a lock, is left alone.
    let text = "fn a() {\n    let _ = trash::trash(&paths);\n    drop(thumb(p));\n    \
        outer().ok();\n    let _ = count();\n    let _ = move_to_trash_bin(p);\n    \
        trash(&paths)?;\n    let _held = opened();\n    \
        drop(thumb(p)); // Not told: a cache that others fill too\n    \
        let _ = save::saved();\n    copied().ok();\n    drop(saved());\n    \
        let _lock = locked();\n    let _ = locked();\n    let _copy = copied();\n}\n";
    assert_eq!(dropped_writes_in(text, &wrappers), [2, 3, 4, 10, 11, 12]);
}

/// A background thread's answer is held in a `threads::Receiving`, never in a bare
/// `Option<Receiver>`, because `Receiving` tells once when the thread is gone, and a bare one
/// waits for an answer that never comes.
#[test]
fn answers_are_received_through_receiving() {
    let mut wrong = Vec::new();
    let sources: Vec<(String, String)> = (rust_sources().into_iter())
        .filter(|(file, _)| !file.ends_with("support/threads.rs"))
        .collect();
    for (file, text) in &sources {
        wrong.extend(
            bare_receivers_in(text)
                .iter()
                .map(|line| format!("{file}:{line}")),
        );
    }
    wrong.extend(receivers_held_in_options(&sources));
    assert!(
        wrong.is_empty(),
        "a bare Option<Receiver> (hold it in a threads::Receiving):\n{}",
        wrong.join("\n")
    );
}

/// Returns the places in `sources` outside the tests, as "file:line", where an `Option` holds a
/// struct with a bare `Receiver` field: the struct comes and goes as an answer held in an
/// `Option` would, and its receiver is a bare one held in an `Option` all the same.
fn receivers_held_in_options(sources: &[(String, String)]) -> Vec<String> {
    let mut holding = Vec::new();
    for (_, text) in sources {
        let lines = code_lines(text);
        let lines = &lines[..tests_start(&lines)];
        for (i, line) in lines.iter().enumerate() {
            let (Some(name), Some(end)) = (struct_name(line), block_end(lines, i)) else {
                continue;
            };
            let is_receiver = |l: &String| {
                let bare = l.replace("std::sync::", "").replace("mpsc::", "");
                bare.split_once(": ")
                    .is_some_and(|(_, t)| t.starts_with("Receiver<"))
            };
            if lines[i + 1..end].iter().any(is_receiver) {
                holding.push(name.to_owned());
            }
        }
    }
    let mut found = Vec::new();
    for (file, text) in sources {
        let lines = code_lines(text);
        for (i, line) in lines[..tests_start(&lines)].iter().enumerate() {
            let held = line.split_once(": ").map(|(_, t)| part_held_by(t).1);
            let in_option = line.contains(": Option<");
            if in_option && held.is_some_and(|h| holding.iter().any(|n| n == h)) {
                found.push(format!("{file}:{}", i + 1));
            }
        }
    }
    found
}

/// The check above finds a struct with a bare `Receiver` held in an `Option`, also in two, and
/// leaves one held for good and a struct whose answer is in a `Receiving`.
#[test]
fn finds_a_receiver_inside_a_struct_held_in_an_option() {
    let text = "struct Check {\n    found: mpsc::Receiver<u8>,\n}\nstruct Kept {\n    \
        answer: Receiving<u8>,\n}\nstruct App {\n    check: Option<Option<Check>>,\n    \
        print: Option<crate::features::print::Check>,\n    held: Check,\n    \
        kept: Option<Kept>,\n}\n";
    let sources = [("a.rs".to_owned(), text.to_owned())];
    assert_eq!(receivers_held_in_options(&sources), ["a.rs:8", "a.rs:9"]);
}

/// Returns the lines of `text` outside the tests that hold a `Receiver` in an `Option`, also
/// in a tuple or a `Box` there (`Option<(Receiver<…>, …)>`), or name a `Receiver` with a type
/// alias or a `use … as`, which an `Option` could then hold unseen.
fn bare_receivers_in(text: &str) -> Vec<usize> {
    let lines = code_lines(text);
    let mut found = Vec::new();
    for (i, line) in lines[..tests_start(&lines)].iter().enumerate() {
        let bare = line.replace("std::sync::", "").replace("mpsc::", "");
        let item = without_qualifiers(bare.trim_start());
        let is_alias = (item.starts_with("type ") && bare.contains("Receiver<"))
            || (item.starts_with("use ") && bare.contains("Receiver as "));
        // The receiver inside an `Option`, also in a tuple or a `Box` there.
        let in_option = (bare.match_indices("Option<")).any(|(at, option)| {
            let mut inside = &bare[at + option.len()..];
            while let Some(rest) = inside
                .strip_prefix("Box<")
                .or_else(|| inside.strip_prefix('('))
            {
                inside = rest;
            }
            inside.starts_with("Receiver<")
        });
        if in_option || is_alias {
            found.push(i + 1);
        }
    }
    found
}

/// The check above finds a `Receiver` in an `Option` however it is named, and a type alias of
/// one. It leaves a `Receiver` held for good and a `Receiving`.
#[test]
fn finds_a_bare_receiver() {
    let text = "struct A {\n    a: Option<Receiver<u8>>,\n    \
        b: Option<std::sync::mpsc::Receiver<u8>>,\n    c: Option<(mpsc::Receiver<u8>, u8)>,\n    \
        d: mpsc::Receiver<u8>,\n    e: Receiving<u8>,\n}\npub type Answer = Receiver<u8>;\n\
        use std::sync::mpsc::Receiver as Rx;\nstruct B {\n    f: Option<Box<Receiver<u8>>>,\n}\n";
    assert_eq!(bare_receivers_in(text), [2, 3, 4, 8, 9, 11]);
}

/// A thread that shows the busy pointer sends the window what it must still handle through an
/// `AnswerSender`, whose answers keep a busy pointer of their own until the window has handled
/// them. Before, such a thread let its pointer go right after it sent its answer. In that
/// moment the window saw no work running: a close dropped a Copy that still waited for its
/// folder's real path, and a test that waited for the work went on before it. A notice
/// (`NoticeSender`) is only shown, and the sidecar writer's thread holds the pointer itself, so
/// those are sent as they are. The threads listed here send parts of a list as they go, which
/// the window shows as they come, and nothing waits for the last part. A line here that no
/// longer matches fails too.
#[test]
fn answers_keep_the_busy_pointer() {
    const SEND_AS_THEY_GO: &[(&str, &str, &str)] = &[
        (
            "viewer/pan.rs",
            "start_reading_days",
            "the days read so far, drawn as they come",
        ),
        (
            "features/check.rs",
            "start_check",
            "each broken file, listed as it is found",
        ),
    ];
    let sources = rust_sources();
    let keeping = senders_that_keep_the_pointer(&sources);
    let mut found = Vec::new();
    // threads.rs holds the `AnswerSender` itself.
    for (file, text) in sources.iter().filter(|(f, _)| f != "support/threads.rs") {
        for (function, line) in answers_without_pointer(text, &keeping) {
            found.push((file.clone(), function, line));
        }
    }
    let is_listed = |file: &str, function: &str| {
        (SEND_AS_THEY_GO.iter()).any(|s| (s.0, s.1) == (file, function))
    };
    let wrong: Vec<String> = (found.iter())
        .filter(|(file, function, _)| !is_listed(file, function))
        .map(|(file, function, line)| format!("{file}:{line} {function}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "a thread sends the window an answer, and its busy pointer goes before the window has \
         handled it (send it through an AnswerSender):\n{}",
        wrong.join("\n")
    );
    let unused: Vec<_> = (SEND_AS_THEY_GO.iter())
        .filter(|s| !(found.iter()).any(|f| (f.0.as_str(), f.1.as_str()) == (s.0, s.1)))
        .collect();
    assert!(
        unused.is_empty(),
        "named here but no longer there: {unused:?}"
    );
}

/// A thread started outside the tests shows the busy pointer while it runs (a `Working`, or an
/// `AnswerSender` for its answer), or says why it shows none, in a comment just above it that
/// starts with "No busy pointer:", or names the state that shows it ("Its busy pointer:").
/// `--remote … --wait` and the tests count on the busy count: work the user started and waits for,
/// without a pointer, let `--wait` answer before it was done. A look-up nobody waits for, a program
/// that may stay open for hours, a listener and a worker that last as long as the window say so
/// instead. A scoped thread (`s.spawn`) ends before its scope does, so the pointer of the thread
/// that runs the scope holds for it.
#[test]
fn threads_show_the_busy_pointer_or_say_why_not() {
    let mut wrong = Vec::new();
    for (file, text) in rust_sources() {
        let lines = threads_without_pointer(&text);
        wrong.extend(lines.iter().map(|line| format!("{file}:{line}")));
    }
    assert!(
        wrong.is_empty(),
        "a thread without the busy pointer (hold a Working, answer through an AnswerSender, or \
         say why not in a comment above it: \"No busy pointer:\" or \"Its busy pointer:\"):\n{}",
        wrong.join("\n")
    );
}

/// Returns the lines of `text` outside the tests that start a thread (`thread_start`) that is
/// given no busy pointer of its own, unless the comment lines just above the statement say
/// "No busy pointer:" or "Its busy pointer:", or its `Busy` says so (`Busy::NoPointer` or
/// `Busy::ShownBy`, with the reason). A `Busy` whose reason is no string literal with words in
/// it (`gives_a_blank_reason`) is found whatever the comment says. A thread has a pointer of its
/// own when its call
/// makes one (a `Working`, an `AnswerSender` or an `answer_channel`), or names what its
/// function bound to one before it (`pointer_holders`), so that a pointer moved into one thread
/// does not count for the next.
fn threads_without_pointer(text: &str) -> Vec<usize> {
    let (code, comments) = (code_lines(text), comment_lines(text));
    let raw: Vec<&str> = text.lines().collect();
    let end = tests_start(&code);
    let mut found = Vec::new();
    let (mut holders, mut scopes): (Vec<String>, Vec<String>) = Default::default();
    for (i, line) in code[..end].iter().enumerate() {
        if function_name(line).is_some() {
            (holders, scopes) = Default::default();
        }
        scopes.extend(scope_names(line));
        let bound = pointer_holders(line, &holders);
        holders.extend(bound);
        let Some(at) = thread_start(line, &scopes) else {
            continue;
        };
        let (call, last) = call_text(&code[..end], i, at);
        if gives_a_blank_reason(&code, &raw, (i, at), last) {
            found.push(i + 1);
            continue;
        }
        // `threads::spawn` takes the reason as its `Busy`, in place of the comment.
        let says_why = call.contains("Busy::ShownBy(") || call.contains("Busy::NoPointer(");
        if says_why || names_a_pointer(&call, &holders) {
            continue;
        }
        if !comment_above(&code, &comments, i).contains("busy pointer:") {
            found.push(i + 1);
        }
    }
    found
}

/// Returns whether the call that starts at line `first`, column `at`, and ends on line `last`
/// gives a `Busy::NoPointer` or `Busy::ShownBy` a reason that is no string literal with words in
/// it: an empty or blank literal, or a name in its place. `code` holds the lines as code only
/// (`code_lines`), `raw` as written. This stands in for a type: a reason checked when Glimt is
/// built would need a const block at every call, and a call without one would still compile.
fn gives_a_blank_reason(
    code: &[String],
    raw: &[&str],
    (first, at): (usize, usize),
    last: usize,
) -> bool {
    const KINDS: [&str; 2] = ["Busy::NoPointer(", "Busy::ShownBy("];
    (first..=last).any(|j| {
        let from = if j == first { at } else { 0 };
        let line = code[j].get(from..).unwrap_or("");
        let mut starts = KINDS
            .iter()
            .flat_map(|kind| (line.match_indices(kind)).map(move |(p, _)| from + p + kind.len()));
        starts.any(|after| {
            // A literal is blanked in `code`, one space for each character, so the column is
            // counted in characters to find the same place in `raw`.
            let column = code[j][..after].chars().count();
            let at_raw = (raw[j].char_indices().nth(column)).map_or(raw[j].len(), |(b, _)| b);
            let rest = std::iter::once(&raw[j][at_raw..]).chain(raw[j + 1..=last].iter().copied());
            let rest = rest.collect::<Vec<_>>().join("\n");
            match rest.trim_start().strip_prefix('"') {
                Some(literal) => literal.split('"').next().unwrap_or("").trim().is_empty(),
                None => true,
            }
        })
    })
}

/// Returns whether `text` makes a busy pointer (a `Working`, an `AnswerSender` or an
/// `answer_channel`) or names one of `holders` as a word.
fn names_a_pointer(text: &str, holders: &[String]) -> bool {
    const POINTERS: [&str; 3] = ["Working", "AnswerSender", "answer_channel("];
    let names = |name: &String| {
        (text.match_indices(name.as_str())).any(|(at, _)| {
            !text[..at].ends_with(is_word_char)
                && !text[at + name.len()..].starts_with(is_word_char)
        })
    };
    POINTERS.iter().any(|p| text.contains(p)) || holders.iter().any(names)
}

/// Returns the names that `line` binds to a busy pointer or to what holds one: those of a `let`
/// whose value makes one or names one of `holders` (each name of a tuple by its own part), and
/// a parameter whose type is one.
fn pointer_holders(line: &str, holders: &[String]) -> Vec<String> {
    if line.trim_start().starts_with("let ") {
        return (let_bindings(line).into_iter())
            .filter(|(_, value)| names_a_pointer(value, holders))
            .map(|(name, _)| name)
            .filter(|name| !name.is_empty() && name.chars().all(is_word_char))
            .collect();
    }
    (line.split([',', '(']))
        .filter_map(|part| part.split_once(": "))
        .filter(|(_, written)| names_a_pointer(written, &[]))
        .map(|(name, _)| name.trim().trim_start_matches("mut ").to_owned())
        .filter(|name| !name.is_empty() && name.chars().all(is_word_char))
        .collect()
}

/// Returns where `line` starts a thread that may outlive its function, in each way one is
/// started: `threads::spawn(`, `thread::spawn(`, `spawn(` imported alone, and a
/// `thread::Builder`'s `.spawn(` with its work, also on a line of its own. A scope's thread,
/// started on one of the receivers in `scopes`, ends before its scope does, and a program's
/// `.spawn()` has nothing in its parentheses, so both are left out. Returns `None` for a line
/// that starts no thread.
fn thread_start(line: &str, scopes: &[String]) -> Option<usize> {
    let call = "spawn(";
    (line.match_indices(call).map(|(at, _)| at)).find(|&at| {
        let before = &line[..at];
        let has_work = !line[at + call.len()..].starts_with(')');
        match before.ends_with('.') {
            true => has_work && !is_scoped(before, scopes),
            false => {
                before.ends_with("thread::")
                    || before.ends_with("threads::")
                    || !(before.ends_with(is_word_char)
                        || before.ends_with(':')
                        || before.ends_with("fn "))
            }
        }
    })
}

/// The check above finds a thread started without a pointer, also when another function made
/// one, and passes one with a `Working` made before it or given to its function, one that
/// answers through an `AnswerSender`, one whose comment above says why it needs none (also
/// behind an attribute), and a scoped thread.
#[test]
fn finds_a_thread_without_the_busy_pointer() {
    let text = "fn a(&self) {\n    let p = Working::new(&self.busy);\n    \
        std::thread::spawn(move || drop(p));\n}\nfn b() {\n    std::thread::spawn(f);\n}\n\
        fn c(p: Working) {\n    std::thread::spawn(move || drop(p));\n}\n\
        fn d(&self) {\n    let (tx, rx) = answer_channel(&self.busy);\n    \
        std::thread::spawn(move || tx.send(1));\n}\nfn e() {\n    // No busy pointer: a listener.\n    \
        std::thread::spawn(f);\n    // A reaper.\n    std::thread::spawn(g);\n}\n\
        fn f() {\n    // No busy pointer: a reaper, which\n    // reaps.\n    \
        #[allow(clippy::disallowed_methods)] // a reason\n    \
        std::thread::spawn(move || child.wait());\n    std::thread::scope(|s| s.spawn(g));\n}\n";
    assert_eq!(threads_without_pointer(text), [6, 19]);
}

/// The check above finds a thread in each way one is started: through a `thread::Builder`,
/// also with its `.spawn(` on a line of its own, and by `spawn(` imported alone. It finds a
/// second thread of a function whose pointer the first took, and passes one that makes its own
/// pointer inside its work, one given a pointer through a tuple's binding or a clone of a
/// sender, a program's `.spawn()` and a scope's thread. Before, only `thread::spawn(` was
/// looked at, and one pointer in a function let every later thread there pass.
#[test]
fn finds_every_thread_without_the_busy_pointer() {
    let text = "fn a() {\n    std::thread::Builder::new().name(n).spawn(f);\n}\n\
        fn b() {\n    std::thread::Builder::new()\n        .name(n)\n        .spawn(move || f());\n}\n\
        fn c() {\n    spawn(f);\n}\n\
        fn d(&self) {\n    let p = Working::new(&self.busy);\n    \
        std::thread::spawn(move || drop(p));\n    std::thread::spawn(g);\n}\n\
        fn e(&self) {\n    std::thread::spawn(move || {\n        \
        let _p = Working::new(&busy);\n    });\n}\n\
        fn f(&self) {\n    let (pointer, ctx) = (Working::new(&self.busy), c.clone());\n    \
        let (sender, answers) = answer_channel(&self.busy);\n    let tx = sender.clone();\n    \
        std::thread::spawn(told_work(n, &ctx, pointer, work));\n    \
        std::thread::spawn(move || tx.send(1));\n    std::thread::spawn(move || ctx.x());\n}\n\
        fn g() {\n    let child = command.spawn()?;\n    \
        std::thread::scope(|scope| {\n        scope.spawn(f);\n    });\n}\n";
    assert_eq!(threads_without_pointer(text), [2, 7, 10, 15, 28]);
}

/// The check above reads a thread started through `threads::spawn`: it passes one whose `Busy`
/// holds a pointer or gives the reason, and finds one whose `Busy` was bound before, so that
/// its call says nothing of what it does. It finds a reason that is empty, blank (also on a
/// line of its own) or a name in place of a literal. The `debug_assert!` in `spawn` stops an
/// empty one only in a debug build, never in the checks, which build without debug assertions.
/// Before
/// `threads::spawn`, a `::` before `spawn(` hid the thread from the check.
#[test]
fn finds_a_thread_started_through_threads_spawn() {
    let text = "fn a(&self) {\n    let p = Working::new(&self.busy);\n    \
        threads::spawn(Busy::Pointer(p, ctx), f);\n}\nfn b() {\n    \
        threads::spawn(Busy::NoPointer(\"a listener\"), f);\n    \
        threads::spawn(Busy::ShownBy(\"`is_listing`\"), f);\n}\nfn c() {\n    \
        let busy = Busy::NoPointer(\"a listener\");\n    threads::spawn(busy, f);\n}\n\
        fn d() {\n    // No busy pointer: a listener.\n    \
        threads::spawn(Busy::NoPointer(\"\"), f);\n    threads::spawn(Busy::ShownBy(\n        \
        \"  \",\n    ), f);\n    threads::spawn(Busy::NoPointer(WHY), f);\n    \
        threads::spawn(Busy::NoPointer(\n        \"a listener on its own line\",\n    ), f);\n}\n";
    assert_eq!(threads_without_pointer(text), [11, 15, 16, 19]);
}

/// Every thread in the background that nobody waits for (its comment says "No busy pointer:")
/// and every worker pool makes its looks at and reads of the user's files on a share only
/// through the gate (`listing::ReadsFirst`), so that a share that serves one call at a time
/// serves the image that the window waits for first. Such a thread that reaches one of
/// `BACKGROUND_READS`, itself or through the crate's functions however deep, passes one of
/// `THE_GATE` too, itself or through a function it calls. Before, only the walk of a tree
/// waited, and the folder watcher, the thumbnails, the images read ahead and the other readers
/// held a slideshow's next image on gvfs for many seconds. The threads that need no gate are
/// listed with the reason. A thread that someone waits for (it holds a `Working` or answers
/// through an `AnswerSender`, so its comment says "Its busy pointer:") is not read at all: its
/// reads are the ones the window waits for (#294).
#[test]
fn background_reads_on_a_share_go_through_the_gate() {
    let found = ungated_background_readers(&rust_sources());
    let is_excepted = |(file, function): &(String, String)| {
        (NEEDS_NO_GATE.iter()).any(|e| (e.0, e.1) == (file, function))
    };
    let wrong: Vec<String> = (found.iter())
        .filter(|f| !is_excepted(f))
        .map(|(file, function)| format!("{file}: {function}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "a thread in the background reads the user's files without the gate (listing::ReadsFirst, \
         AGENTS.md):\n{}",
        wrong.join("\n")
    );
    let unused: Vec<_> = (NEEDS_NO_GATE.iter())
        .filter(|e| {
            !found
                .iter()
                .any(|f| (f.0.as_str(), f.1.as_str()) == (e.0, e.1))
        })
        .collect();
    assert!(
        unused.is_empty(),
        "named here but no longer there: {unused:?}"
    );
}

/// The check above finds a thread nobody waits for that reads through a function, a worker
/// pool whose work reads, and a thread that reads before it passes the gate. It passes one that
/// goes through the gate first, itself or in a function it calls, a thread with a busy pointer,
/// one that reads nothing, and one that reads only the mount table before the gate, through the
/// one function that reads it (file_io's `read_mount_table`). It finds a path through a folder
/// opened, a read of the mount table through another function, and a helper's read on a line
/// whose comment names the table. Those two passed while a line that named the table was
/// excused (#319). Before, a gate anywhere in the work passed it (#294). It also finds a read
/// after the gate is made but before its first wait, and a helper that takes the
/// gate but never waits at it, which passed while making or taking a `ReadsFirst` counted, and
/// a helper that reads before it waits at the gate, which passed while a wait anywhere in a
/// helper made it the gate (audit 0.99.0, R2-3).
#[test]
fn finds_a_background_reader_without_the_gate() {
    let text = "fn look(p: &Path) {\n    std::fs::metadata(p);\n}\n\
        fn gated(p: &Path) {\n    gate.before_a_look(p);\n    look(p);\n}\n\
        fn a() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || look(p));\n}\n\
        fn b() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || gated(p));\n}\n\
        fn c() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || {\n        \
        gate.before_work_nobody_waits_for(p);\n        look(p);\n    });\n}\n\
        fn d() {\n    // Its busy pointer: the listing.\n    std::thread::spawn(move || look(p));\n}\n\
        fn e() {\n    // No busy pointer: a reaper.\n    std::thread::spawn(move || drop(p));\n}\n\
        fn f() {\n    spawn_worker_pool(\n        1,\n        move |p| {\n            \
        let m = p.metadata();\n        },\n    );\n}\n\
        fn g() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || {\n        \
        look(p);\n        gate.before_a_look(p);\n    });\n}\n\
        fn read_all(p: &str) -> Vec<u8> {\n    std::fs::read(p)\n}\n\
        fn h() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || {\n        \
        read_mount_table();\n        gate.before_a_look(p);\n        look(p);\n    });\n}\n\
        fn k() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || {\n        \
        read_all(\"/proc/self/fd/7/a.jpg\");\n        gate.before_a_look(p);\n    });\n}\n\
        fn sizes(gate: &mut ReadsFirst, p: &Path) {\n    look(p);\n}\n\
        fn m() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || {\n        \
        let mut gate = ReadsFirst::for_files_anywhere(&awaited);\n        look(p);\n        \
        gate.before_a_look(p);\n    });\n}\n\
        fn n() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || sizes(&mut gate, p));\n}\n\
        fn late(gate: &mut ReadsFirst, ps: &[PathBuf]) {\n    for p in ps {\n        \
        look(p);\n        gate.before_a_look(p);\n    }\n}\n\
        fn o() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || late(&mut gate, ps));\n}\n\
        fn quiet(p: &Path) {\n    look(p); // not \"/proc/self/mountinfo\"\n}\n\
        fn q() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || {\n        \
        quiet(p);\n        gate.before_a_look(p);\n    });\n}\n\
        fn table() -> Vec<u8> {\n    read_all(\"/proc/self/mountinfo\")\n}\n\
        fn r() {\n    // No busy pointer: a look-up.\n    std::thread::spawn(move || {\n        \
        table();\n        gate.before_a_look(p);\n    });\n}\n";
    let table = "fn read_mount_table() -> Vec<u8> {\n    \
        std::fs::read(\"/proc/self/mountinfo\")\n}\n";
    let sources = [
        ("x.rs".to_owned(), text.to_owned()),
        ("files/file_io.rs".to_owned(), table.to_owned()),
    ];
    let found: Vec<String> = (ungated_background_readers(&sources).into_iter())
        .map(|(_, function)| function)
        .collect();
    assert_eq!(found, ["a", "f", "g", "k", "m", "n", "o", "q", "r"]);
}

/// The check above reads a thread started through `threads::spawn`: it finds one whose `Busy`
/// says nobody waits for it, or that was bound before the call, and passes one whose `Busy`
/// holds the pointer or names what shows it.
#[test]
fn finds_a_background_reader_started_through_threads_spawn() {
    let text = "fn look(p: &Path) {\n    std::fs::metadata(p);\n}\n\
        fn a() {\n    threads::spawn(Busy::NoPointer(\"a look-up\"), move || look(p));\n}\n\
        fn b() {\n    threads::spawn(Busy::Pointer(w, ctx), move || look(p));\n}\n\
        fn c() {\n    threads::spawn(Busy::ShownBy(\"`is_listing`\"), move || look(p));\n}\n\
        fn d() {\n    let busy = Busy::NoPointer(\"a look-up\");\n    \
        threads::spawn(busy, move || look(p));\n}\n";
    let sources = [("x.rs".to_owned(), text.to_owned())];
    let found: Vec<String> = (ungated_background_readers(&sources).into_iter())
        .map(|(_, function)| function)
        .collect();
    assert_eq!(found, ["a", "d"]);
}

/// Work that goes through the gate for work nobody waits for
/// (`ReadsFirst::before_work_nobody_waits_for`) is judged wanted by a real check, such as
/// whether the receiver of its answer is still there (`Receiving::is_waited_for`), so that work
/// nobody waits for any more leaves the turn to the rest. A call outside the tests that passes
/// a constant `|| true` says why its work is always wanted, in a comment just above it that
/// starts with "Always wanted:". Before, the sums of a selection or search replaced since passed
/// `|| true`, and each looked at every file on a share through the turn, for nobody.
#[test]
fn work_through_the_gate_is_judged_wanted() {
    let sources = rust_sources();
    let callees = functions_taking_is_wanted(&sources);
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        wrong.extend(
            (work_not_judged_wanted(text, &callees).iter()).map(|line| format!("{file}:{line}")),
        );
    }
    assert!(
        wrong.is_empty(),
        "work through the gate passes a constant `|| true` as whether it is wanted (pass a real \
         check, or say why in a comment above it: \"Always wanted:\"):\n{}",
        wrong.join("\n")
    );
}

/// Returns the names of the functions of `sources` that take whether their work is wanted:
/// those with a parameter named `is_wanted` (the gate itself), and every helper that passes a
/// parameter of its own, of any name, on to one of them, however deep, such as `size_through`.
/// A `|| true` given to a helper reaches the gate as surely as one given to it. Before, a name
/// `is_wanted` anywhere in a signature counted, and a helper whose parameter had another name
/// did not (#294).
fn functions_taking_is_wanted(sources: &[(String, String)]) -> Vec<String> {
    let functions: Vec<(Function, Vec<String>, String)> = (sources.iter())
        .flat_map(|(file, text)| {
            let code = code_lines(text);
            (functions_in(file, &code).into_iter())
                .map(|f| {
                    let parameters = parameters(&f, &code);
                    let body = code[f.lines.clone()].join("\n");
                    (f, parameters, body)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    // Each taker with the place of the check among its arguments, counted without `self`.
    let mut takers: Vec<(String, usize)> = (functions.iter())
        .filter_map(|(f, parameters, _)| {
            let at = parameters.iter().position(|p| p == "is_wanted")?;
            Some((f.name.clone(), at))
        })
        .collect();
    loop {
        let known = takers.len();
        for (f, parameters, body) in &functions {
            let mut passed = Vec::new();
            for (name, check_at) in &takers {
                for (at, call) in body.match_indices(&format!("{name}(")) {
                    let before = &body[..at];
                    if before.ends_with(is_word_char) || before.ends_with("fn ") {
                        continue;
                    }
                    let arguments = call_arguments(body, at + call.len());
                    let Some(check) = arguments.get(*check_at) else {
                        continue;
                    };
                    let words: Vec<&str> = body[check.clone()]
                        .split(|c: char| !is_word_char(c))
                        .collect();
                    passed.extend(parameters.iter().position(|p| words.contains(&p.as_str())));
                }
            }
            for check_at in passed {
                if !takers.contains(&(f.name.clone(), check_at)) {
                    takers.push((f.name.clone(), check_at));
                }
            }
        }
        if takers.len() == known {
            let mut names: Vec<String> = takers.into_iter().map(|(name, _)| name).collect();
            names.dedup();
            return names;
        }
    }
}

/// Returns the lines of `text` outside the tests where a call of one of `callees` (the
/// functions that take an `is_wanted`, among them `before_work_nobody_waits_for`) passes a
/// constant `true` as whether its work is wanted, without a comment just above it that says
/// "Always wanted:".
fn work_not_judged_wanted(text: &str, callees: &[String]) -> Vec<usize> {
    let (code, comments) = (code_lines(text), comment_lines(text));
    let end = tests_start(&code);
    let mut found = Vec::new();
    for (i, line) in code[..end].iter().enumerate() {
        let calls: Vec<usize> = (callees.iter())
            .flat_map(|name| {
                let call = format!("{name}(");
                (line.match_indices(&call).map(|(at, _)| at)).collect::<Vec<_>>()
            })
            .collect();
        for at in calls {
            let before = &line[..at];
            if before.ends_with("fn ")
                || before.ends_with(|c: char| c.is_alphanumeric() || c == '_')
            {
                continue;
            }
            let text: String = (call_text(&code[..end], i, at).0)
                .split_whitespace()
                .collect();
            // A `|| true` given through a name bound to it before the call counts too (#294).
            let bound_to_true = (code[..i].iter().rev()).take_while(|l| function_name(l).is_none());
            let names_true: Vec<String> = bound_to_true
                .filter_map(|l| {
                    let rest = l.trim().strip_prefix("let ")?;
                    let (name, value) = rest.split_once('=')?;
                    let value: String = value.split_whitespace().collect();
                    let value = value.trim_start_matches("move").trim_end_matches(';');
                    ["||true", "||{true}"]
                        .contains(&value)
                        .then(|| name.trim().to_owned())
                })
                .collect();
            let words: Vec<&str> = text.split(|c: char| !is_word_char(c)).collect();
            let is_constant = ["||true", "||{true}"].iter().any(|c| text.contains(c))
                || names_true.iter().any(|n| words.contains(&n.as_str()));
            if is_constant && !comment_above(&code, &comments, i).contains("Always wanted:") {
                found.push(i + 1);
            }
        }
    }
    found
}

/// The check above finds `|| true` given on the call's line, on a line of its own and in
/// braces, also to a helper that passes it on to the gate, and passes a real check, the
/// function's own definition, a call of a longer name that ends the same, and a call whose
/// comment says why it is always wanted.
#[test]
fn finds_work_through_the_gate_not_judged_wanted() {
    let text = "fn before_work_nobody_waits_for(p: &Path, is_wanted: impl Fn() -> bool) {}\n\
        fn a() {\n    let _turn = gate.before_work_nobody_waits_for(p, || true);\n}\n\
        fn b() {\n    let _turn = gate.before_work_nobody_waits_for(\n        p,\n        \
        move || { true },\n    );\n}\n\
        fn c() {\n    let _turn = gate.before_work_nobody_waits_for(p, &is_wanted);\n}\n\
        fn d() {\n    // Always wanted: the user waits for all of it.\n    \
        let _turn = gate.before_work_nobody_waits_for(p, || true);\n}\n\
        fn size_through(\n    gate: &mut ReadsFirst,\n    is_wanted: &dyn Fn() -> bool,\n) {}\n\
        fn e() {\n    size_through(&mut gate, &|| true);\n}\n\
        fn f() {\n    other_size_through(&mut gate, &|| true);\n}\n\
        fn total(gate: &mut ReadsFirst, wanted: &dyn Fn() -> bool) {\n    \
        size_through(gate, wanted);\n}\n\
        fn g() {\n    total(&mut gate, &|| true);\n}\n\
        fn h() {\n    let always = || true;\n    gate.before_work_nobody_waits_for(p, always);\n}\n\
        fn is_wanted() -> bool {\n    true\n}\n\
        fn k(path: &Path) {\n    gate.before_work_nobody_waits_for(path, &wanted);\n}\n";
    let callees = functions_taking_is_wanted(&[("x.rs".into(), text.into())]);
    assert_eq!(
        callees,
        ["before_work_nobody_waits_for", "size_through", "total"]
    );
    assert_eq!(work_not_judged_wanted(text, &callees), [3, 6, 23, 32, 36]);
}

/// Returns whether the thread that line `i` of `code` starts at `at` is one that nobody waits
/// for: its comment above says "No busy pointer:", or it says nothing of a pointer at all.
/// A thread is waited for only when its `Busy` holds the pointer or names what shows it
/// (`Busy::Pointer`, `Busy::ShownBy`), or its comment above says "Its busy pointer:". So a
/// `Busy` bound before the call, which the call does not show, counts as nobody's.
fn is_waited_for_by_nobody(code: &[String], comments: &[String], i: usize, at: usize) -> bool {
    let comment = comment_above(code, comments, i);
    if comment.contains("No busy pointer:") {
        return true;
    }
    let call = call_text(code, i, at).0;
    let is_waited_for = call.contains("Busy::Pointer(") || call.contains("Busy::ShownBy(");
    !is_waited_for && !comment.contains("Its busy pointer:")
}

/// Returns, as (file, function), the functions of `sources` outside the tests that start a
/// thread that nobody waits for (`is_waited_for_by_nobody`), or a worker pool, whose work reaches
/// one of `BACKGROUND_READS` and none of `THE_GATE`
/// (`background_reads_on_a_share_go_through_the_gate`).
fn ungated_background_readers(sources: &[(String, String)]) -> Vec<(String, String)> {
    let graph = CallGraph::new(sources);
    let calls: Vec<Vec<Call>> = (graph.functions.iter())
        .map(|f| graph.calls_of(f))
        .collect();
    let own_lines = |f: &Function| graph.lines[&f.file][f.lines.clone()].join("\n");
    // A read of the mount table, the system's own file, is no read of the user's files on a
    // share, so the one function that reads it reads nothing of theirs, and its calls carry no
    // reads on. It is known by its file and name, not by a line that names the table, which
    // another call on that line or a comment could share (#319). A path through a folder opened
    // (`/proc/self/fd/N/…`) is the user's, and counts.
    let reads_the_mount_table = |f: &Function| {
        (f.file.as_str(), f.name.as_str()) == ("files/file_io.rs", "read_mount_table")
    };
    let reads: Vec<bool> = (graph.functions.iter().zip(&calls))
        .map(|(f, calls)| {
            let text = own_lines(f);
            let handed = HANDED_TO_A_THREAD.iter().any(|h| text.contains(h));
            let reads_itself = (calls.iter())
                .any(|c| c.callee.is_none() && BACKGROUND_READS.contains(&c.text.as_str()))
                || (!handed && BACKGROUND_READS.iter().any(|r| text.contains(r)));
            reads_itself && !reads_the_mount_table(f)
        })
        .collect();
    let users_calls: Vec<Vec<Call>> = (graph.functions.iter().zip(&calls))
        .map(|(f, calls)| {
            (calls.iter())
                .filter(|_| !reads_the_mount_table(f))
                .map(|c| Call {
                    callee: c.callee,
                    text: c.text.clone(),
                    line: c.line,
                })
                .collect()
        })
        .collect();
    let reads = reaching(&users_calls, reads);
    let gates = gates_before_reads(&graph, &calls, &users_calls, &reads);
    let mut found = Vec::new();
    for (file, text) in sources {
        let (code, comments) = (code_lines(text), comment_lines(text));
        let end = tests_start(&code);
        let mut scopes = Vec::new();
        for (i, line) in code[..end].iter().enumerate() {
            scopes.extend(scope_names(line));
            let at = match thread_start(line, &scopes) {
                Some(at) if is_waited_for_by_nobody(&code, &comments, i, at) => at,
                _ => match line.find("spawn_worker_pool(") {
                    Some(at) if !line.contains("fn spawn_worker_pool") => at,
                    _ => continue,
                },
            };
            let Some(f) =
                (graph.functions.iter()).position(|f| f.file == *file && f.lines.contains(&i))
            else {
                continue;
            };
            let function = &graph.functions[f];
            let (_, last) = call_text(&code[..end], i, at);
            let whole = own_lines(function);
            let opens = (function.lines.clone()).find(|&k| code[k].ends_with('{'));
            let signature = code[*function.lines.start()..=opens.unwrap_or(i)].join(" ");
            // Each line of the work, from the thread's start, is read for what it does: whether
            // it reads and whether it passes the gate, itself or through what it calls. A read
            // on a line before the first that passes the gate goes around it, also when the gate
            // comes later. A line that does both passes, as its call orders them. Before, a gate
            // anywhere in the work passed it (#294).
            let (mut first_read, mut first_gate) = (None, None);
            for (k, line) in code.iter().enumerate().take(last + 1).skip(i) {
                let part = if k == i { &line[at..] } else { &line[..] };
                let callees: Vec<usize> = (graph.callees(function, &whole, &signature, part))
                    .into_iter()
                    .map(|(callee, _)| callee)
                    .collect();
                let gates_here =
                    THE_GATE.iter().any(|g| part.contains(g)) || callees.iter().any(|&g| gates[g]);
                let reads_here = BACKGROUND_READS.iter().any(|r| part.contains(r))
                    || callees.iter().any(|&g| reads[g]);
                if gates_here {
                    first_gate = first_gate.or(Some(k));
                } else if reads_here {
                    first_read = first_read.or(Some(k));
                }
            }
            let around_the_gate = match (first_read, first_gate) {
                (Some(read), Some(gate)) => read < gate,
                (Some(_), None) => true,
                _ => false,
            };
            if around_the_gate {
                found.push((file.clone(), function.name.clone()));
            }
        }
    }
    found.dedup();
    found
}

/// Returns, for each function of `graph`, whether it passes the gate before it reads: whether
/// it waits at the gate (`THE_GATE`), itself or through a function that passes it so, on a line
/// before its first read of the user's files. `calls` are the calls of each function,
/// `users_calls` those that carry reads of the user's files on, and `reads` whether each
/// function reads them, however deep. A line that does both passes, as its call orders them.
/// Before, a wait anywhere in a helper made it pass, also one after its read, so the helper's
/// first look went around the gate (audit 0.99.0, R2-3).
fn gates_before_reads(
    graph: &CallGraph,
    calls: &[Vec<Call>],
    users_calls: &[Vec<Call>],
    reads: &[bool],
) -> Vec<bool> {
    let on_line = |calls: &[Call], k: usize, marks: &[bool]| {
        (calls.iter()).any(|c| c.line == k + 1 && c.callee.is_some_and(|g| marks[g]))
    };
    let mut gates = vec![false; graph.functions.len()];
    loop {
        let mut changed = false;
        for (f, function) in graph.functions.iter().enumerate() {
            let lines = &graph.lines[&function.file];
            let text = lines[function.lines.clone()].join("\n");
            let handed = HANDED_TO_A_THREAD.iter().any(|h| text.contains(h));
            let (mut first_read, mut first_gate) = (None, None);
            for k in function.lines.clone() {
                let reads_itself = (users_calls[f].iter()).any(|c| {
                    c.line == k + 1 && c.callee.is_none() && BACKGROUND_READS.contains(&&*c.text)
                }) || (!handed
                    && BACKGROUND_READS.iter().any(|r| lines[k].contains(r)));
                if THE_GATE.iter().any(|g| lines[k].contains(g)) || on_line(&calls[f], k, &gates) {
                    first_gate = first_gate.or(Some(k));
                } else if reads_itself || on_line(&users_calls[f], k, reads) {
                    first_read = first_read.or(Some(k));
                }
            }
            if !gates[f] && first_gate.is_some_and(|g| first_read.is_none_or(|r| g < r)) {
                gates[f] = true;
                changed = true;
            }
        }
        if !changed {
            return gates;
        }
    }
}

/// Returns, for each function of `calls` (the calls of each function, by its index), whether it
/// is one that `own` marks or calls one that reaches such a function, however deep.
fn reaching(calls: &[Vec<Call>], mut own: Vec<bool>) -> Vec<bool> {
    loop {
        let mut changed = false;
        for (i, calls) in calls.iter().enumerate() {
            if !own[i] && calls.iter().any(|c| c.callee.is_some_and(|g| own[g])) {
                own[i] = true;
                changed = true;
            }
        }
        if !changed {
            return own;
        }
    }
}

/// Returns the crate's functions that reach the method or associated function `owner::name`,
/// however deep, also through the work that they hand to another thread, as a job's log is
/// mostly started in the job's own thread. Each is named as `Owner::name`, or as `name` when it
/// is a free function, and the function itself is among them.
pub(crate) fn functions_reaching(owner: &str, name: &str) -> HashSet<String> {
    let graph = CallGraph::new(&rust_sources());
    let calls: Vec<Vec<Call>> = (graph.functions.iter())
        .map(|f| {
            let lines = &graph.lines[&f.file];
            let text = lines[f.lines.clone()].join("\n");
            let opens = (f.lines.clone()).find(|&i| lines[i].ends_with('{'));
            let signature = lines[*f.lines.start()..=opens.unwrap_or(*f.lines.start())].join(" ");
            (f.lines.clone())
                .flat_map(|i| graph.callees(f, &text, &signature, &lines[i]))
                .map(|(callee, text)| Call {
                    callee: Some(callee),
                    text,
                    line: 0,
                })
                .collect()
        })
        .collect();
    let own: Vec<bool> = (graph.functions.iter())
        .map(|f| f.owner.as_deref() == Some(owner) && f.name == name)
        .collect();
    (reaching(&calls, own).into_iter().zip(&graph.functions))
        .filter(|(reaches, _)| *reaches)
        .map(|(_, f)| match &f.owner {
            Some(owner) => format!("{owner}::{}", f.name),
            None => f.name.clone(),
        })
        .collect()
}

/// Returns the calls, as written (`name(`), that the function `owner::name` of `sources` makes
/// in its own thread whose callee reaches, however deep, a function that `marks` marks. `marks`
/// is given each function's owner ("" for a free function), its name and its code. The
/// functions in `passed_over`, by file, owner and name, are not followed into, so that a
/// function of the same name in another file is followed. A guard that must see a call through
/// every helper finds it through this one function. Returns "no fn owner::name" when there is
/// no such function, so a guard of one renamed fails.
pub(crate) fn calls_reaching(
    sources: &[(String, String)],
    owner: &str,
    name: &str,
    marks: impl Fn(&str, &str, &str) -> bool,
    passed_over: &HashSet<(String, String, String)>,
) -> Vec<String> {
    let graph = CallGraph::new(sources);
    let key = |f: &Function| {
        let owner = f.owner.clone().unwrap_or_default();
        (f.file.clone(), owner, f.name.clone())
    };
    let calls: Vec<Vec<Call>> = (graph.functions.iter())
        .map(|f| match passed_over.contains(&key(f)) {
            true => Vec::new(),
            false => graph.calls_of(f),
        })
        .collect();
    let own: Vec<bool> = (graph.functions.iter())
        .map(|f| {
            let code = graph.lines[&f.file][f.lines.clone()].join("\n");
            let owner = f.owner.as_deref().unwrap_or("");
            marks(owner, &f.name, &code) && !passed_over.contains(&key(f))
        })
        .collect();
    let reaches = reaching(&calls, own);
    let start =
        (graph.functions.iter()).position(|f| f.owner.as_deref() == Some(owner) && f.name == name);
    let Some(start) = start else {
        return vec![format!("no fn {owner}::{name}")];
    };
    (calls[start].iter())
        .filter(|c| c.callee.is_some_and(|g| reaches[g]))
        .map(|c| c.text.clone())
        .collect()
}

/// Returns the functions of `sources` that the function `owner::name` reaches in its own thread,
/// however deep, itself among them, each as its file, its owner ("" for a free function) and
/// its name.
pub(crate) fn functions_reached_from(
    sources: &[(String, String)],
    owner: &str,
    name: &str,
) -> HashSet<(String, String, String)> {
    let graph = CallGraph::new(sources);
    let start =
        (graph.functions.iter()).position(|f| f.owner.as_deref() == Some(owner) && f.name == name);
    let (mut seen, mut next): (HashSet<usize>, Vec<usize>) = (HashSet::new(), Vec::new());
    next.extend(start);
    while let Some(f) = next.pop() {
        if seen.insert(f) {
            next.extend(
                graph
                    .calls_of(&graph.functions[f])
                    .iter()
                    .filter_map(|c| c.callee),
            );
        }
    }
    (seen.into_iter())
        .map(|f| &graph.functions[f])
        .map(|f| {
            let owner = f.owner.clone().unwrap_or_default();
            (f.file.clone(), owner, f.name.clone())
        })
        .collect()
}

/// Returns the comments just above the statement whose line `i` of `code` is, up to the
/// statement's first line and then up the comments and attributes above it, with those of the
/// statement's own lines.
fn comment_above(code: &[String], comments: &[String], i: usize) -> String {
    let mut first = i;
    while first > 0
        && !code[first - 1].trim().is_empty()
        && !code[first - 1].ends_with([';', '{', '}', ','])
    {
        first -= 1;
    }
    while first > 0
        && (code[first - 1].trim().is_empty() && !comments[first - 1].trim().is_empty()
            || code[first - 1].trim_start().starts_with("#["))
    {
        first -= 1;
    }
    comments[first..=i].join(" ")
}

/// Returns the names, in `sources` outside the tests, of the fields, arguments and functions
/// that hold or give a sender whose message keeps the busy pointer, or needs none: an
/// `AnswerSender`, a `NoticeSender`, and the sidecar writer's `Sender<QueuedWrite>`.
fn senders_that_keep_the_pointer(sources: &[(String, String)]) -> HashSet<String> {
    const TYPES: [&str; 3] = ["AnswerSender<", "NoticeSender", "Sender<QueuedWrite>"];
    let mut names = HashSet::new();
    for (_, text) in sources {
        let lines = code_lines(text);
        let lines = &lines[..tests_start(&lines)];
        for (i, line) in lines.iter().enumerate() {
            // A function whose signature, up to its body, gives one back.
            if let Some(name) = function_name(line) {
                let signature: String = (lines[i..].iter())
                    .take_while(|l| !l.ends_with('{') && !l.ends_with(';'))
                    .chain(
                        lines[i..]
                            .iter()
                            .find(|l| l.ends_with('{') || l.ends_with(';')),
                    )
                    .map(String::as_str)
                    .collect();
                let gives = signature.split_once("->").map_or("", |(_, r)| r);
                if TYPES.iter().any(|t| without_paths(gives).contains(t)) {
                    names.insert(name.to_owned());
                }
                continue;
            }
            // A field or an argument of that type.
            for (at, _) in line.match_indices(": ") {
                if TYPES
                    .iter()
                    .any(|t| without_paths(&line[at + 2..]).starts_with(t))
                {
                    let before = &line[..at];
                    let name = before
                        .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("");
                    names.insert(name.to_owned());
                }
            }
        }
    }
    names
}

/// Returns `text` without the paths before its names, as `NoticeSender` for
/// `crate::support::threads::NoticeSender`.
fn without_paths(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (k, part) in text.split("::").enumerate() {
        if k > 0 {
            let name_starts = out.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_');
            out.truncate(name_starts.len());
        }
        out.push_str(part);
    }
    out
}

/// Returns the sends in `text` outside the tests, in a function that makes the busy pointer or
/// is given one (an argument of type `Working`), whose sender is not one of `keeping`, each as
/// (function, line). A sender is found by the `let` in the function that binds it, also in a
/// tuple, or else by its own name.
fn answers_without_pointer(text: &str, keeping: &HashSet<String>) -> Vec<(String, usize)> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let mut found = Vec::new();
    let mut function = String::new();
    let mut has_pointer = false;
    // The names bound in the function, each with the expression it is bound to.
    let mut bound: Vec<(String, String)> = Vec::new();
    let mut sends: Vec<(String, usize)> = Vec::new();
    let mut statement: Option<String> = None;
    let words = |text: &str| -> Vec<String> {
        (text.split(|c: char| !c.is_alphanumeric() && c != '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    for (i, line) in lines[..end]
        .iter()
        .map(String::as_str)
        .chain(["fn end"])
        .enumerate()
    {
        if let Some(name) = function_name(line) {
            if has_pointer {
                for (sender, at) in sends.drain(..) {
                    let binding = bound.iter().rev().find(|(n, _)| *n == sender);
                    let expression = binding.map_or(sender.clone(), |(_, e)| e.clone());
                    if !words(&expression).iter().any(|w| keeping.contains(w)) {
                        found.push((function.clone(), at));
                    }
                }
            }
            // A pointer that the caller made and passed in counts as one made here.
            let rest = &lines[i.min(end)..end];
            let signature: String = (rest.iter())
                .take_while(|l| !l.ends_with(['{', ';']))
                .chain(rest.iter().find(|l| l.ends_with(['{', ';'])))
                .map(String::as_str)
                .collect();
            let arguments = without_paths(signature.split("->").next().unwrap_or(""));
            has_pointer = words(&arguments).iter().any(|w| w == "Working");
            function = name.to_owned();
            (bound, sends, statement) = (Vec::new(), Vec::new(), None);
            continue;
        }
        has_pointer |= ["Working::new(&self.busy)", "Working::new(&app.busy)"]
            .iter()
            .any(|p| line.contains(p));
        let send_calls = [".send(", ".send_error("];
        for (at, _) in send_calls.iter().flat_map(|call| line.match_indices(call)) {
            let before = line[..at].trim_end_matches("()");
            let sender = before
                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            sends.push((sender.to_owned(), i + 1));
        }
        if statement.is_none() && line.trim_start().starts_with("let ") {
            statement = Some(String::new());
        }
        if let Some(text) = &mut statement {
            text.push_str(line.trim());
            text.push(' ');
            let depth = |open: char, close: char| {
                text.matches(open).count() as isize - text.matches(close).count() as isize
            };
            if text.trim_end().ends_with(';') && depth('(', ')') == 0 && depth('{', '}') == 0 {
                bound.extend(let_bindings(text));
                statement = None;
            }
        }
    }
    found
}

/// Returns the names that the `let` statement `text` binds, each with the expression bound to
/// it. In `let (a, b) = (x, y);` each name gets its own part, and otherwise each gets the whole
/// expression.
fn let_bindings(text: &str) -> Vec<(String, String)> {
    let Some((names, expression)) = text.trim().trim_start_matches("let ").split_once(" = ") else {
        return Vec::new();
    };
    let expression = expression.trim().trim_end_matches(';').trim();
    let top_level_parts = |inner: &str| -> Vec<String> {
        let (mut parts, mut depth, mut part) = (Vec::new(), 0, String::new());
        for c in inner.chars() {
            match c {
                '(' | '[' | '{' | '<' => depth += 1,
                ')' | ']' | '}' | '>' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(std::mem::take(&mut part));
                    continue;
                }
                _ => {}
            }
            part.push(c);
        }
        parts.push(part);
        parts
            .into_iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect()
    };
    let names: Vec<String> =
        top_level_parts(names.trim().trim_start_matches('(').trim_end_matches(')'))
            .iter()
            .map(|n| {
                n.trim_start_matches("mut ")
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_owned()
            })
            .collect();
    let parts = match expression
        .strip_prefix('(')
        .and_then(|e| e.strip_suffix(')'))
    {
        Some(inner) => top_level_parts(inner),
        None => Vec::new(),
    };
    if names.len() > 1 && parts.len() == names.len() {
        names.into_iter().zip(parts).collect()
    } else {
        (names.into_iter())
            .map(|n| (n, expression.to_owned()))
            .collect()
    }
}

/// The check above finds an answer sent on a plain channel by a thread with the busy pointer,
/// also through a tuple's binding, and in a helper that its caller passed the pointer to. It
/// passes an `AnswerSender` and a notice, however they are bound, and a function without the
/// busy pointer.
#[test]
fn finds_an_answer_sent_without_its_pointer() {
    let text = "struct S {\n    report_tx: AnswerSender<u8>,\n}\n\
        fn a(&self) {\n    let (tx, rx) = mpsc::channel();\n    \
        let pointer = Working::new(&self.busy);\n    spawn(move || drop(tx.send(1)));\n}\n\
        fn b(&self) {\n    let (tx, ctx) = (self.notice_sender.clone(), c.clone());\n    \
        let (found, ctx) = (mpsc::channel().0, c.clone());\n    \
        let pointer = Working::new(&self.busy);\n    tx.send(s);\n    found.send(s);\n}\n\
        fn c(&self) {\n    let report_tx = self.report_tx.clone();\n    \
        let (t, r) = answer_channel(&self.busy);\n    \
        let p = Working::new(&self.busy);\n    report_tx.send(r);\n    t.send(1);\n}\n\
        fn d() {\n    let (tx, rx) = mpsc::channel();\n    tx.send(1);\n}\n\
        fn answer_channel<T>(\n    busy: &Arc<AtomicUsize>,\n) -> (AnswerSender<T>, R) {\n}\n\
        struct T {\n    notice_sender: crate::support::threads::NoticeSender,\n}\n\
        fn e(&self) {\n    let p = Working::new(&self.busy);\n    spawn_reader(p, tx);\n}\n\
        fn spawn_reader(\n    p: crate::support::threads::Working,\n    \
        tx: mpsc::Sender<u8>,\n) {\n    spawn(move || drop((tx.send(1), p)));\n}\n";
    let keeping = senders_that_keep_the_pointer(&[("x.rs".into(), text.into())]);
    let found = answers_without_pointer(text, &keeping);
    let found: Vec<(&str, usize)> = found.iter().map(|(f, l)| (f.as_str(), *l)).collect();
    assert_eq!(found, [("a", 7), ("b", 14), ("spawn_reader", 42)]);
}

/// Each name in backticks in AGENTS.md and docs/RELEASING.md that looks like code (a path with
/// `::`, or a word with `_`) is a word in the source, the tools, the workflows or Cargo.toml.
/// So a function, test or constant renamed or removed takes its name out of the rules too.
#[test]
fn the_rules_name_what_exists() {
    // Names that the rules give as examples, or that belong to another program.
    const NOT_IN_THE_CODE: [&str; 4] = [
        "selected_paths",   // the naming rule's example
        "read_sidecar",     // the naming rule's example
        "has_sidecar",      // the naming rule's example
        "FLATPAK_USER_DIR", // flatpak's own variable, in RELEASING.md
    ];
    fn read_tree(path: &Path, into: &mut String) {
        if path.is_dir() {
            for entry in std::fs::read_dir(path).unwrap().flatten() {
                read_tree(&entry.path(), into);
            }
        } else if let Ok(text) = std::fs::read_to_string(path) {
            into.push_str(&text);
            into.push('\n');
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut code = String::new();
    for part in ["src", "tools", ".github", "Cargo.toml", "clippy.toml"] {
        read_tree(&root.join(part), &mut code);
    }
    let words: std::collections::HashSet<&str> =
        (code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')).collect();
    let mut wrong = Vec::new();
    for doc in ["AGENTS.md", "docs/RELEASING.md"] {
        let text = std::fs::read_to_string(root.join(doc)).unwrap();
        for quoted in text.split('`').skip(1).step_by(2) {
            let name = quoted.trim_end_matches("()");
            let is_path = name.split("::").all(|part| {
                part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            let last = name.rsplit("::").next().unwrap_or(name);
            let looks_like_code = name.contains("::") || last.contains('_');
            if is_path
                && looks_like_code
                && !words.contains(last)
                && !NOT_IN_THE_CODE.contains(&last)
            {
                wrong.push(format!("{doc}: {name}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the rules name what is not in the code:\n{}",
        wrong.join("\n")
    );
}

/// The window's thread never waits for the disk: not for a user's file or folder, and not for
/// Glimt's own files either, because a home folder can be on a share too. On a share that
/// stopped answering (a NAS asleep, Wi-Fi gone) such a call waits for ever, and the window
/// hangs and cannot be closed. The window's thread is the code of `App`'s functions: the
/// `impl crate::App` blocks of every module, and main.rs's `impl App` and
/// `impl eframe::App for App`, because an `App` is never sent to another thread. The functions
/// of App's parts (`app_parts`) run there too, as App calls them. A call of `DISK_CALLS` there
/// is found, and so is a call of any other function of the crate that reaches one, however
/// many calls deep (`CallGraph`). The text of a call that hands work to another thread
/// (`spawn`, `write_later`, `run_in_background`, `write_sidecars`) is left out, in the window's
/// code and in the functions followed alike, because that work runs there. A call that must
/// stay is listed here with its function and the reason, and a line here that no longer
/// matches a call fails too.
#[test]
fn the_window_thread_never_waits_for_the_disk() {
    const WAITS_ON_PURPOSE: &[(&str, &str, &str, &str)] = &[
        (
            "files/file_ops.rs",
            "written_anew",
            "canonicalize(",
            "only files just written with a moved file's name; its shortcut comment",
        ),
        (
            "files/file_ops.rs",
            "written_anew",
            "fingerprint(",
            "only files just written with a moved file's name; its shortcut comment",
        ),
    ];
    let found = disk_calls_in_window_thread(&rust_sources(), &app_parts());
    let is_on_purpose = |file: &str, function: &str, call: &str| {
        (WAITS_ON_PURPOSE.iter()).any(|w| (w.0, w.1, w.2) == (file, function, call))
    };
    let wrong: Vec<String> = (found.iter())
        .filter(|(file, function, call, ..)| !is_on_purpose(file, function, call))
        .map(|(file, function, call, line, through)| {
            format!("{file}:{line} {function}: {call} ({through})")
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "the window's thread waits for the disk (move it to a thread, as AGENTS.md says):\n{}",
        wrong.join("\n")
    );
    let unused: Vec<_> = (WAITS_ON_PURPOSE.iter())
        .filter(|w| {
            let is_w = |f: &(String, String, String, usize, String)| {
                (f.0.as_str(), f.1.as_str(), f.2.as_str()) == (w.0, w.1, w.2)
            };
            !found.iter().any(is_w)
        })
        .collect();
    assert!(
        unused.is_empty(),
        "named here but no longer there: {unused:?}"
    );
}

/// The window's thread never waits for a lock that the writer thread holds while it waits for
/// the disk, because a share that stopped answering would hang the window all the same. So no
/// statement of the marks that locks `KNOWN_STAMPS` (`known_stamps()`) waits for the disk, and
/// the window's own code, the methods of `Marks` outside the work they hand to the writer, does
/// not lock it at all.
#[test]
fn the_marks_lock_is_never_held_across_the_disk() {
    let file = "metadata/marks.rs";
    let graph = CallGraph::new(&rust_sources());
    let calls: Vec<Vec<Call>> = (graph.functions.iter())
        .map(|f| graph.calls_of(f))
        .collect();
    let ways = ways_to_the_disk(&calls);
    let to_the_disk: Vec<String> = (graph.functions.iter().zip(&ways))
        .filter(|(_, way)| way.is_some())
        .flat_map(|(f, _)| match f.owner {
            // A method is called on a value or through its type, never by its name alone.
            Some(_) => vec![format!(".{}(", f.name), format!("::{}(", f.name)],
            None => vec![format!("{}(", f.name)],
        })
        .chain(DISK_CALLS.iter().map(|c| (*c).to_owned()))
        .collect();
    let lines = &graph.lines[file];
    let mut wrong = Vec::new();
    for (i, line) in lines[..tests_start(lines)].iter().enumerate() {
        let statement = statement_text(lines, i);
        let waits = (to_the_disk.iter()).find(|c| mentions_call(&statement, c));
        if let Some(call) = waits.filter(|_| line.contains("known_stamps()")) {
            wrong.push(format!("{file}:{} locks and then waits for {call}", i + 1));
        }
    }
    for f in (graph.functions.iter()).filter(|f| f.owner.as_deref() == Some("Marks")) {
        let mut handed_over = 0;
        let scopes: Vec<String> = (f.lines.clone())
            .flat_map(|i| scope_names(&lines[i]))
            .collect();
        for i in f.lines.clone() {
            let code = code_of_this_thread(&lines[i], &mut handed_over, &scopes);
            if code.contains("known_stamps()") {
                wrong.push(format!(
                    "{file}:{} the window locks it in {}",
                    i + 1,
                    f.name
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the marks' lock is held across the disk:\n{}",
        wrong.join("\n")
    );
}

/// A lock is never held across a `catch_panic`, a channel's send or a wait (`NOT_WHILE_LOCKED`),
/// as AGENTS.md says, in any file: a guard taken with `lock_even_if_poisoned`, or given by a
/// function of the crate that returns one, such as the marks' `known_stamps`. Before, only the
/// marks' lock was checked, and only against the disk.
#[test]
fn locks_are_never_held_across_a_wait() {
    let sources = rust_sources();
    let lockers = lock_calls(&sources);
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        let found = locks_held_across_waits(text, &lockers);
        wrong.extend(
            found
                .iter()
                .map(|(line, call)| format!("{file}:{line} {call}")),
        );
    }
    assert!(
        wrong.is_empty(),
        "a lock is held across a catch_panic, a send or a wait (let it go first):\n{}",
        wrong.join("\n")
    );
}

/// The check above finds a lock held across a send, a wait and a `catch_panic`: by a guard
/// bound with `let`, up to the end of its block or its `drop`, by a temporary to the end of its
/// statement and through the block of a `match` it starts, and through a function that returns
/// a guard. It passes a guard dropped before, a `Condvar`'s wait that is given the guard, a wait
/// on the locked receiver itself, the condition of a plain `if`, a guard whose block ended, work
/// handed to another thread, and the tests.
#[test]
fn finds_a_lock_held_across_a_wait() {
    let text = "fn guard() -> MutexGuard<'static, u8> {\n    lock_even_if_poisoned(&M)\n}\n\
        fn a() {\n    let guard = lock_even_if_poisoned(&state);\n    tx.send(guard.clone());\n}\n\
        fn b() {\n    let mut g = lock_even_if_poisoned(&s);\n    drop(g);\n    tx.send(1);\n}\n\
        fn c() {\n    tx.send(lock_even_if_poisoned(&s).clone());\n}\n\
        fn d() {\n    match lock_even_if_poisoned(&s).get(k) {\n        \
        Some(x) => catch_panic(|| x),\n        None => 0,\n    };\n}\n\
        fn e() {\n    let mut g = crate::support::threads::lock_even_if_poisoned(&s);\n    \
        while g.is_none() {\n        g = CV.wait(g).unwrap_or_else(|e| e.into_inner());\n    \
        }\n}\nfn f() {\n    if *lock_even_if_poisoned(&s) != 1 {\n        tx.send(1);\n    }\n}\n\
        fn g() {\n    let g = guard();\n    handle.join();\n}\n\
        fn h() {\n    {\n        let g = lock_even_if_poisoned(&s);\n        g.push(1);\n    }\n    \
        rx.recv();\n}\nfn i() {\n    let g = lock_even_if_poisoned(&s);\n    \
        std::thread::spawn(move || tx.send(1));\n}\n\
        fn j() {\n    let Ok(job) = lock_even_if_poisoned(&jobs).recv() else {\n        \
        return;\n    };\n    let rx = lock_even_if_poisoned(&shared);\n    \
        let next = rx.recv_timeout(t);\n}\n\
        #[cfg(test)]\nmod tests {\n    fn t() {\n        \
        let g = lock_even_if_poisoned(&s);\n        rx.recv();\n    }\n}\n";
    let lockers = lock_calls(&[("x.rs".into(), text.into())]);
    assert_eq!(lockers, ["lock_even_if_poisoned(", "guard("]);
    let found = locks_held_across_waits(text, &lockers);
    let found: Vec<(usize, &str)> = found.iter().map(|(l, c)| (*l, c.as_str())).collect();
    assert_eq!(
        found,
        [
            (6, ".send("),
            (14, ".send("),
            (18, "catch_panic("),
            (35, ".join()")
        ]
    );
}

/// Returns the calls that take a lock: `lock_even_if_poisoned(`, and each function of
/// `sources` that returns the guard it took, such as `known_stamps(`.
fn lock_calls(sources: &[(String, String)]) -> Vec<String> {
    let mut lockers = vec!["lock_even_if_poisoned(".to_owned()];
    for (file, text) in sources {
        let lines = code_lines(text);
        for f in functions_in(file, &lines) {
            let lines = &lines[f.lines.clone()];
            let head: String = (lines.iter())
                .take_while(|l| !l.ends_with('{'))
                .chain(lines.iter().find(|l| l.ends_with('{')))
                .map(String::as_str)
                .collect();
            let returns = head.split_once("->").map_or("", |(_, r)| r);
            if returns.contains("MutexGuard") && f.name != "lock_even_if_poisoned" {
                lockers.push(format!("{}(", f.name));
            }
        }
    }
    lockers
}

/// Returns the lines of `text` outside the tests that hold a lock taken with one of `lockers`
/// across a call of `NOT_WHILE_LOCKED`, each with that call. A guard bound by `let` is held up
/// to the end of its block, or to a `drop` of it at the same depth. A temporary guard is held to
/// the end of its statement, and through the block of a `match`, `if let` or `while let` that
/// it starts, but not past the condition of a plain `if` or `while`. A `Condvar`'s wait that is
/// given the guard lets the lock go while it waits, and the work handed to another thread runs
/// without the lock. A call made on the locked value itself, such as a pool's workers taking
/// turns at one receiver (`lock_even_if_poisoned(&jobs).recv()`), is what the lock is for: every
/// thread that takes the lock waits for that same call.
fn locks_held_across_waits(text: &str, lockers: &[String]) -> Vec<(usize, String)> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let mut found = Vec::new();
    for (i, line) in lines[..end].iter().enumerate() {
        let locks = lockers.iter().any(|l| mentions_call(line, l));
        if !locks || function_name(line).is_some() {
            continue;
        }
        let guard = bound_guard(line, lockers);
        let trimmed = line.trim_start();
        let is_condition = (trimmed.starts_with("if ") && !trimmed.starts_with("if let "))
            || (trimmed.starts_with("while ") && !trimmed.starts_with("while let "));
        let after = |j: &usize| !lines[*j].trim().is_empty() && indent(&lines[*j]) <= indent(line);
        let last = match &guard {
            Some(name) => {
                let drops = format!("drop({name})");
                let ends = |j: &usize| {
                    indent(&lines[*j]) < indent(line)
                        || (indent(&lines[*j]) == indent(line) && lines[*j].contains(&drops))
                };
                (i + 1..end).find(ends).unwrap_or(end)
            }
            None if is_condition => i,
            // The statement goes on over the lines indented deeper, and its block ends with a
            // closing brace at its own depth.
            None => match (i + 1..end).find(after) {
                Some(j) if lines[j].trim_start().starts_with('}') => j,
                Some(j) => j - 1,
                None => end - 1,
            },
        };
        let mut handed_over = 0;
        for (j, held) in lines.iter().enumerate().take(last.min(end - 1) + 1).skip(i) {
            let code = code_of_this_thread(held, &mut handed_over, &[]);
            let gives_the_guard = |at: usize, call: &str| {
                let argument = code[at + call.len()..].trim_start();
                guard.as_ref().is_some_and(|g| {
                    argument.starts_with(g.as_str())
                        && !argument[g.len()..].starts_with(is_word_char)
                })
            };
            let is_on_the_lock = |at: usize| {
                let before = code[..at].strip_suffix('.').unwrap_or(&code[..at]);
                let is_the_guard = guard.as_ref().is_some_and(|g| {
                    (before.strip_suffix(g.as_str())).is_some_and(|b| !b.ends_with(is_word_char))
                });
                let ends_in_a_lock = lockers.iter().any(|l| {
                    (before.rfind(l.as_str())).is_some_and(|k| {
                        call_text(&[before.to_owned()], 0, k).0.len() == before.len() - k
                    })
                });
                is_the_guard || ends_in_a_lock
            };
            let waits = NOT_WHILE_LOCKED.iter().find(|call| {
                (code.match_indices(**call)).any(|(at, _)| {
                    let is_condvar_wait = call.contains("wait") && call.ends_with('(');
                    !((is_condvar_wait && gives_the_guard(at, call)) || is_on_the_lock(at))
                })
            });
            if let Some(call) = waits {
                found.push((j + 1, (*call).to_owned()));
            }
        }
    }
    found
}

/// Returns the name that `line` binds a guard to, when it is a `let` of nothing but a call of
/// one of `lockers`, such as `let mut held = lock_even_if_poisoned(&m);`. Returns `None` for
/// another line.
fn bound_guard(line: &str, lockers: &[String]) -> Option<String> {
    let rest = line.trim_start().strip_prefix("let ")?;
    let (name, expression) = rest.split_once(" = ")?;
    let name = name.trim_start_matches("mut ").trim();
    let expression = expression.trim_end_matches(';');
    let is_the_call = |locker: &String| {
        (expression.find(locker.as_str())).is_some_and(|at| {
            let path = &expression[..at];
            let (call, _) = call_text(&[expression.to_owned()], 0, at);
            path.chars().all(|c| is_word_char(c) || c == ':') && at + call.len() == expression.len()
        })
    };
    let is_name = !name.is_empty() && name.chars().all(is_word_char);
    (is_name && lockers.iter().any(is_the_call)).then(|| name.to_owned())
}

/// Returns whether `text` calls `call` (`name(`, or a call of `DISK_CALLS`), not merely a
/// function whose name ends in it.
fn mentions_call(text: &str, call: &str) -> bool {
    let starts_a_name = call.starts_with(is_word_char);
    (text.match_indices(call)).any(|(at, _)| !starts_a_name || !text[..at].ends_with(is_word_char))
}

/// Returns the calls in `sources` that wait for the disk in the window's thread, each as (file,
/// function, call, line, the calls it goes through to the disk): in the functions of `App` and
/// of its `parts` (each as (file, struct)), the calls of `DISK_CALLS` and of the crate's
/// functions that reach one. A call of another function of the window's thread is not counted
/// where it is made, because that function's own calls are.
fn disk_calls_in_window_thread(
    sources: &[(String, String)],
    parts: &[(String, String)],
) -> Vec<(String, String, String, usize, String)> {
    let graph = CallGraph::new(sources);
    let is_window = |f: &Function| {
        f.owner.as_deref().is_some_and(|owner| {
            owner == "App" || (parts.iter()).any(|(file, part)| *file == f.file && part == owner)
        })
    };
    // A call of a function of the window's thread leads to the disk only through that
    // function's own calls, which are found where it makes them. So it is left out, also from
    // the ways through other functions to the disk.
    let calls: Vec<Vec<Call>> = (graph.functions.iter())
        .map(|f| {
            let mut calls = graph.calls_of(f);
            calls.retain(|c| (c.callee).is_none_or(|g| !is_window(&graph.functions[g])));
            calls
        })
        .collect();
    let ways = ways_to_the_disk(&calls);
    let mut found = Vec::new();
    for (f, calls_of_f) in graph.functions.iter().zip(&calls) {
        if !is_window(f) {
            continue;
        }
        for call in calls_of_f {
            let waits = (call.callee).is_none_or(|g| ways[g].is_some());
            if !waits {
                continue;
            }
            // The way on, from the function called to a call of `DISK_CALLS`.
            let mut through = Vec::new();
            let mut next = call.callee;
            while let Some(g) = next.filter(|_| through.len() < 20) {
                let on = &calls[g][ways[g].unwrap_or(0)];
                through.push(format!("{} {}", graph.functions[g].file, on.text));
                next = on.callee;
            }
            let (file, function, text) = (f.file.clone(), f.name.clone(), call.text.clone());
            found.push((file, function, text, call.line, through.join(" → ")));
        }
    }
    found.dedup();
    found
}

/// Returns, for each function of `calls` (the calls of each function, by its index), which of
/// its calls reaches a call of `DISK_CALLS`, being one or through the functions it calls, or
/// `None` when none does.
fn ways_to_the_disk(calls: &[Vec<Call>]) -> Vec<Option<usize>> {
    let mut ways: Vec<Option<usize>> = (calls.iter())
        .map(|c| c.iter().position(|call| call.callee.is_none()))
        .collect();
    loop {
        let mut changed = false;
        for (i, calls) in calls.iter().enumerate() {
            if ways[i].is_none() {
                ways[i] = (calls.iter()).position(|c| c.callee.is_some_and(|g| ways[g].is_some()));
                changed |= ways[i].is_some();
            }
        }
        if !changed {
            return ways;
        }
    }
}

/// A sort whose key or comparison looks at the disk or the system, itself or through the
/// crate's functions however deep, works out each key once, with `sort_by_cached_key`.
/// `sort_by_key` and `sort_by` work it out again at each comparison, a few thousand times for
/// a chunk of a hundred files. Before, the files that gio left in a failed trash were sorted
/// so, and each comparison of a file on a share read the mount table again (audit 0.99.0,
/// R2-6).
/// Risk: a sort of a chunk of files on a share looks at the disk thousands of times.
#[test]
fn sort_keys_that_reach_the_disk_are_worked_out_once() {
    let wrong = sorts_that_reach_the_disk(&rust_sources());
    assert!(
        wrong.is_empty(),
        "sort with sort_by_cached_key by a key that looks at the disk, once for each item:\n{}",
        wrong.join("\n")
    );
}

/// The check above finds a sort by a key that reaches the disk through a method, however deep,
/// and a comparison that looks at the disk itself, and leaves a sort by a cached key and one by
/// a key in memory.
/// Risk: a sort that reads the mount table at each comparison passes unseen.
#[test]
fn finds_a_sort_whose_key_reaches_the_disk() {
    let text = "struct Step;\nimpl Step {\n    fn may_have_been_done(&self) -> bool {\n        \
        mounts()\n    }\n}\n\
        fn mounts() -> bool {\n    std::fs::metadata(p).is_ok()\n}\n\
        fn a(left: &mut Vec<Step>) {\n    left.sort_by_key(|step| step.may_have_been_done());\n}\n\
        fn b(paths: &mut Vec<PathBuf>) {\n    paths.sort_by(|x, y| {\n        \
        x.metadata().ok().cmp(&y.metadata().ok())\n    });\n}\n\
        fn c(left: &mut Vec<Step>) {\n    \
        left.sort_by_cached_key(|step| step.may_have_been_done());\n}\n\
        fn d(names: &mut Vec<String>) {\n    names.sort_by_key(|n| n.len());\n}\n";
    let sources = [("x.rs".to_owned(), text.to_owned())];
    assert_eq!(sorts_that_reach_the_disk(&sources), ["x.rs:11", "x.rs:14"]);
}

/// Returns the places in `sources`, as `file:line`, where a slice is sorted by a key or a
/// comparison worked out at each comparison (`sort_by_key`, `sort_by` and their unstable forms)
/// that makes one of `DISK_CALLS`, itself or through the crate's functions however deep.
fn sorts_that_reach_the_disk(sources: &[(String, String)]) -> Vec<String> {
    const SORTS: [&str; 4] = [
        "sort_by_key(",
        "sort_unstable_by_key(",
        "sort_by(",
        "sort_unstable_by(",
    ];
    let graph = CallGraph::new(sources);
    let calls: Vec<Vec<Call>> = (graph.functions.iter())
        .map(|f| graph.calls_of(f))
        .collect();
    let ways = ways_to_the_disk(&calls);
    let mut found = Vec::new();
    for function in &graph.functions {
        let lines = &graph.lines[&function.file];
        let whole = lines[function.lines.clone()].join("\n");
        let first = *function.lines.start();
        let opens = (function.lines.clone()).find(|&k| lines[k].ends_with('{'));
        let signature = lines[first..=opens.unwrap_or(first)].join(" ");
        for k in function.lines.clone() {
            for sort in SORTS {
                for (at, _) in lines[k].match_indices(sort) {
                    let (key, _) = call_text(lines, k, at);
                    let reaches = DISK_CALLS.iter().any(|c| key.contains(c))
                        || (graph
                            .callees(function, &whole, &signature, &key)
                            .into_iter())
                        .any(|(callee, _)| ways[callee].is_some());
                    if reaches {
                        found.push(format!("{}:{}", function.file, k + 1));
                    }
                }
            }
        }
    }
    found
}

/// Returns the functions of `file`, whose `code_lines` are `lines`, outside its tests: the free
/// ones and the methods of its `impl` and `trait` blocks. A function inside another is part of
/// that one.
fn functions_in(file: &str, lines: &[String]) -> Vec<Function> {
    let end = tests_start(lines);
    let (mut functions, mut owner, mut i) = (Vec::new(), None, 0);
    while i < end {
        let line = &lines[i];
        // The owner is taken from the line that starts the item, also when a `where` clause
        // puts its `{` on a line of its own, as rustfmt writes an `impl` with bounds.
        let starts_a_block = line.ends_with('{') && line != "{";
        let owner_here = block_owner(without_qualifiers(line));
        if indent(line) == 0 && (starts_a_block || owner_here.is_some()) {
            owner = owner_here;
        }
        let name = function_name(line).filter(|_| indent(line) <= 4 && !line.ends_with(';'));
        let Some(name) = name else {
            i += 1;
            continue;
        };
        let braces = |brace: char| line.matches(brace).count();
        let is_one_line = line.ends_with('}') && braces('{') == braces('}');
        let last = match is_one_line {
            true => i,
            false => block_end(lines, i).unwrap_or(i),
        };
        functions.push(Function {
            file: file.to_owned(),
            owner: owner.clone().filter(|_| indent(line) == 4),
            name: name.to_owned(),
            lines: i..=last,
        });
        i = last + 1;
    }
    functions
}

/// Returns the type whose `impl` or `trait` block the top-level `item` starts, such as `Folder`
/// for `impl Default for Folder {` and `App` for `impl crate::App {`, or `None` for another item.
fn block_owner(item: &str) -> Option<String> {
    if let Some(name) = item.strip_prefix("trait ") {
        return name.split([' ', '<', ':', '{']).next().map(str::to_owned);
    }
    let rest = item.strip_prefix("impl")?;
    // The generic parameters of `impl<T>` come before the type.
    let rest = match rest.strip_prefix('<') {
        Some(generic) => generic.split_once("> ")?.1,
        None => rest,
    };
    let rest = rest.trim().trim_end_matches('{').trim();
    let rest = rest.rsplit(" for ").next()?.split(" where").next()?;
    let name = rest.split('<').next()?.rsplit("::").next()?.trim();
    Some(name.to_owned())
}

/// The functions found keep the type of their `impl` block also when its head goes on over
/// several lines, as rustfmt writes one with a `where` clause. Before, the `{` on a line of
/// its own gave no owner, so a part of `App` written so had its methods taken for free
/// functions, whose disk calls the window's rule did not look at.
#[test]
fn finds_the_owner_of_an_impl_with_a_where_clause() {
    let text = "impl<T> Part<T>\nwhere\n    T: X,\n{\n    fn a(&self) {}\n}\n\
        fn b<T>()\nwhere\n    T: X,\n{\n}\nimpl Other {\n    fn c(&self) {}\n}\n";
    let found: Vec<(String, Option<String>)> = (functions_in("x.rs", &code_lines(text)).iter())
        .map(|f| (f.name.clone(), f.owner.clone()))
        .collect();
    let owner = |o: &str| Some(o.to_owned());
    assert_eq!(
        found,
        [
            ("a".into(), owner("Part")),
            ("b".into(), None),
            ("c".into(), owner("Other")),
        ]
    );
}

/// Returns the type of each field of the crate's structs with named fields, by (struct, field),
/// as `part_held_by` reads it: without the `Option` around it and its generic arguments.
fn field_types(
    sources: &[(String, String)],
) -> std::collections::HashMap<(String, String), String> {
    let mut types = std::collections::HashMap::new();
    for (_, text) in sources {
        let lines = code_lines(text);
        let mut held_by: Option<String> = None;
        for line in &lines[..tests_start(&lines)] {
            if let Some(name) = struct_name(line) {
                held_by = Some(name.to_owned());
                continue;
            }
            if line.starts_with('}') {
                held_by = None;
            }
            let field = without_qualifiers(line.trim_start());
            if let Some(owner) = &held_by
                && indent(line) == 4
                && let Some((name, field_type)) = field.split_once(": ")
            {
                let held = part_held_by(field_type).1.to_owned();
                types.insert((owner.clone(), name.to_owned()), held);
            }
        }
    }
    types
}

/// Returns the paths in `code` that may name a function (`name`, `module::name`,
/// `Type::name`), each with where it starts.
fn paths_in(code: &str) -> Vec<(usize, String)> {
    let mut paths = Vec::new();
    let mut chars = code.char_indices().peekable();
    let mut previous = ' ';
    while let Some((at, c)) = chars.next() {
        if !(c.is_alphabetic() || c == '_') || is_word_char(previous) {
            previous = c;
            continue;
        }
        let mut path = String::from(c);
        while let Some(&(_, next)) = chars.peek() {
            if !(is_word_char(next) || next == ':') {
                break;
            }
            path.push(next);
            chars.next();
        }
        previous = path.chars().last().unwrap_or(c);
        paths.push((at, path.trim_end_matches(':').to_owned()));
    }
    paths
}

/// Returns whether the function whose code is `text`, and whose lines up to its body are
/// `signature`, binds `name` itself: as a parameter, a `let` or a closure's argument. A call of
/// that name is then a call of the local, not of a function.
fn binds_locally(text: &str, signature: &str, name: &str) -> bool {
    let bound = |code: &str, binds: &dyn Fn(&str, &str) -> bool| {
        code.match_indices(name).any(|(at, _)| {
            let (before, after) = (&code[..at], &code[at + name.len()..]);
            let is_word = !before.ends_with(is_word_char) && !after.starts_with(is_word_char);
            is_word && binds(before, after)
        })
    };
    let is_parameter =
        |before: &str, after: &str| after.starts_with(": ") && !before.ends_with(':');
    let is_local = |before: &str, after: &str| {
        before.ends_with("let ")
            || before.ends_with("let mut ")
            || before.ends_with('|')
            || after.starts_with('|')
    };
    bound(signature, &is_parameter) || bound(text, &is_local)
}

/// Returns the receiver that the lines of `lines` before line `at` end in, when line `at` goes
/// on with a method: the names and fields at the end of the line before (`self`, `.folder`),
/// and of the lines before that while they go on with a field too. Returns what ends in a call
/// or an index as nothing, as its type is not found.
fn receiver_before(lines: &[String], at: usize) -> String {
    let mut receiver = String::new();
    for line in lines[..at].iter().rev() {
        let line = line.trim();
        let start = (line.rfind(|c: char| !(is_word_char(c) || c == '.'))).map_or(0, |i| i + 1);
        receiver.insert_str(0, &line[start..]);
        if start > 0 || !line.starts_with('.') {
            break;
        }
    }
    receiver
}

/// Returns the type that a function writes for its own `word`: a parameter in its
/// `signature` (`ui: &mut egui::Ui`) or a `let` in its `text` (`let tool: Tool`). The type is
/// given without its references, path and generics, and an `Arc`, `Rc` or `Box` gives the type
/// it holds, whose methods it passes on. Returns `None` when no type is written for `word`.
fn written_type(text: &str, signature: &str, word: &str) -> Option<String> {
    if word.is_empty() || !word.chars().all(is_word_char) {
        return None;
    }
    let pattern = format!("{word}: ");
    let after_parameter = (signature.match_indices(&pattern))
        .filter(|(at, _)| !signature[..*at].ends_with(is_word_char))
        .map(|(at, _)| &signature[at + pattern.len()..]);
    let after_let = (text.match_indices(&pattern))
        .filter(|(at, _)| {
            let before = &text[..*at];
            before.ends_with("let ") || before.ends_with("let mut ")
        })
        .map(|(at, _)| &text[at + pattern.len()..]);
    after_parameter.chain(after_let).find_map(|mut written| {
        loop {
            written = written.trim_start_matches(['&', ' ']);
            written = written.strip_prefix("mut ").unwrap_or(written);
            let end =
                (written.find(|c: char| !(is_word_char(c) || c == ':'))).unwrap_or(written.len());
            let name = written[..end].rsplit("::").next().unwrap_or("");
            match written[end..].strip_prefix('<') {
                Some(held) if ["Arc", "Rc", "Box"].contains(&name) => written = held,
                _ => {
                    break name
                        .starts_with(char::is_uppercase)
                        .then(|| name.to_owned());
                }
            }
        }
    })
}

/// Returns the part of `line` that runs in the thread the line runs in: all of it but the calls
/// that hand work to another thread, also the rest of such a call that an earlier line opened.
/// What follows such a call on its line (`spawn(f).join()`) runs in this thread again, and so
/// does the work of a scope's thread, started on one of the receivers in `scopes`, as this
/// thread waits for it. `handed_over` counts how deep the parentheses of such a call still go
/// at the end of the line.
fn code_of_this_thread(line: &str, handed_over: &mut usize, scopes: &[String]) -> String {
    let handed_at = |rest: &str| {
        (HANDED_TO_A_THREAD.iter())
            .flat_map(|c| rest.match_indices(c).map(|(at, _)| at))
            .filter(|&at| !is_scoped(&rest[..at], scopes))
            .min()
    };
    let (mut own, mut rest) = (String::new(), line);
    loop {
        if *handed_over == 0 {
            match handed_at(rest) {
                None => {
                    own.push_str(rest);
                    return own;
                }
                Some(at) => {
                    own.push_str(&rest[..at]);
                    rest = &rest[at..];
                }
            }
        }
        // The handed call runs up to the `)` that closes its parentheses.
        let mut closed = None;
        for (at, c) in rest.char_indices() {
            match c {
                '(' => *handed_over += 1,
                ')' => *handed_over = handed_over.saturating_sub(1),
                _ => continue,
            }
            if *handed_over == 0 {
                closed = Some(at + 1);
                break;
            }
        }
        match closed {
            Some(end) => rest = &rest[end..],
            None => return own,
        }
    }
}

/// Returns whether a call whose text before it is `before` is made on one of the receivers in
/// `scopes` (`s.spawn(`): a scope's thread, which ends before its scope does.
fn is_scoped(before: &str, scopes: &[String]) -> bool {
    let Some(receiver) = before.strip_suffix('.') else {
        return false;
    };
    let start = (receiver.rfind(|c: char| !is_word_char(c))).map_or(0, |i| i + 1);
    scopes.iter().any(|s| *s == receiver[start..])
}

/// Returns the names that `line` gives the scopes of threads it opens: `s` for
/// `std::thread::scope(|s| …)`.
fn scope_names(line: &str) -> Vec<String> {
    (line.match_indices("thread::scope(|"))
        .filter_map(|(at, found)| line[at + found.len()..].split('|').next())
        .map(|name| name.trim().to_owned())
        .collect()
}

/// Returns the text of the call that starts at column `at` of line `first` of `lines`, up to
/// the `)` that closes it, and the line where that is: the last line when none closes it.
fn call_text(lines: &[String], first: usize, at: usize) -> (String, usize) {
    let (mut text, mut depth) = (String::new(), 0usize);
    for (i, line) in lines.iter().enumerate().skip(first) {
        let from = if i == first { at } else { 0 };
        for c in line[from..].chars() {
            text.push(c);
            match c {
                '(' => depth += 1,
                ')' if depth <= 1 => return (text, i),
                ')' => depth -= 1,
                _ => {}
            }
        }
        text.push('\n');
    }
    (text, lines.len().saturating_sub(1))
}

/// The check above finds a look at the disk or a change on it in the functions of `App` and of
/// its parts, also through the crate's functions that reach one however deep, and also through
/// a function given as a value. It finds them before a thread is started on the same line, and
/// after the thread's call ends. It passes the work handed to a thread, also inside a function
/// followed; a function of the window's thread, whose own calls are found instead; a local or a
/// parameter of the same name as a function; a method of another type than the one written for
/// its receiver (a parameter's, a `let`'s, held in an `Arc`, also on the lines before); a
/// function without `self` called as a method; a free function; a comment and a string. A
/// method called on a value whose type is not written (a loop's variable, a closure's argument,
/// what a call returns) is followed to every method of that name.
#[test]
fn finds_a_disk_call_in_the_window_thread() {
    let a = "impl crate::App {\n    fn a(&self) {\n        std::fs::metadata(p);\n    }\n    \
        fn b(&self) {\n        std::thread::spawn(move || {\n            p.exists();\n        \
        });\n        let d = helper(&p);\n    }\n    fn c(&self) {\n        \
        write_later(move || drop(helper(&p)));\n        // p.is_dir()\n        \
        let s = \".is_file()\";\n        let x = q.is_dir(); std::thread::spawn(f);\n    \
        }\n    fn f(&mut self, look: L) {\n        self.part.d();\n        b::deep(&p);\n        \
        Other::look(p);\n        let helper = |p| p;\n        helper(p);\n        look(p);\n        \
        q.map(in_thread);\n        refuse(&p, look_deeper);\n    }\n    \
        fn g(&self, ui: &mut egui::Ui) {\n        ui.label(p);\n        modified(p);\n    }\n    \
        fn h(&self) {\n        self.part.get().label();\n        \
        for x in items {\n            x.label();\n        }\n        \
        items.map(|t| t.label());\n    }\n    \
        fn i(&self, other: &Other, part: Arc<Part>) {\n        other.label();\n        other.each(f);\n        \
        part.label();\n        let tool: Thing = make();\n        tool.label();\n        part\n            .label();\n        \
        text.look(p);\n    }\n}\nfn helper(p: &Path) -> bool {\n    \
        look_deeper(p)\n}\nfn look_deeper(p: &Path) -> bool {\n    p.is_dir()\n}\nfn in_thread() {\n    \
        std::thread::spawn(move || p.exists());\n}\nfn refuse(p: &Path, look: L) -> bool {\n    \
        look(p)\n}\nfn modified(p: &Path) {\n    p.metadata();\n}\nfn look(p: &Path) {\n    \
        p.is_dir();\n}\nstruct App {\n    part: Part,\n}\nimpl Part {\n    fn d(&self) {\n        \
        p.metadata();\n    }\n}\nimpl Default for Part {\n    fn default() -> Self {\n        \
        p.is_symlink();\n    }\n}\nimpl Other {\n    fn look(p: &Path) {\n        \
        p.is_dir();\n    }\n    pub(crate) fn label(&self) {\n        p.is_dir();\n    }\n    \
        fn each<F: Fn(&Path) -> bool>(&self, f: F) {\n        p.is_dir();\n    }\n}\n";
    // A chain three calls deep, through the functions of two other modules, to the disk. The
    // way is told by where each call on it is made.
    let b = "pub fn deep(p: &Path) {\n    middle(p);\n}\nfn middle(p: &Path) {\n    \
        crate::c::inner(p);\n}\n";
    let c = "pub fn inner(p: &Path) {\n    std::fs::read_dir(p);\n}\n";
    let sources = [
        ("a.rs".into(), a.into()),
        ("b.rs".into(), b.into()),
        ("c.rs".into(), c.into()),
    ];
    let found = disk_calls_in_window_thread(&sources, &[("a.rs".into(), "Part".into())]);
    let deep = found.iter().find(|f| f.2 == "deep(").map(|f| f.4.as_str());
    assert_eq!(deep, Some("b.rs middle( → b.rs inner( → c.rs read_dir("));
    let found: Vec<(&str, &str, &str, usize)> = (found.iter())
        .map(|(file, f, c, l, _)| (file.as_str(), f.as_str(), c.as_str(), *l))
        .collect();
    assert_eq!(
        found,
        [
            ("a.rs", "a", "fs::metadata(", 3),
            ("a.rs", "b", "helper(", 9),
            ("a.rs", "c", ".is_dir()", 15),
            ("a.rs", "f", "deep(", 19),
            ("a.rs", "f", "look(", 20),
            ("a.rs", "f", "look_deeper", 25),
            ("a.rs", "g", "modified(", 29),
            ("a.rs", "h", "label(", 32),
            ("a.rs", "h", "label(", 34),
            ("a.rs", "h", "label(", 36),
            ("a.rs", "i", "label(", 39),
            ("a.rs", "i", "each(", 40),
            ("a.rs", "d", ".metadata()", 72),
            ("a.rs", "default", ".is_symlink()", 77),
        ]
    );
}

/// `the_window_thread_never_waits_for_the_disk` finds a function given as a value wherever it
/// stands: bound by a `let`, or chosen by an `if`. It passes a field and a local of that name.
/// Before, a value was found only between `(` or `,` and `)` or `,`, so
/// `let look = file_io::is_surely_there; look(&p)` passed.
#[test]
fn finds_a_disk_call_through_a_function_value_bound_by_let() {
    let a = "impl crate::App {\n    fn a(&self) {\n        let look = crate::b::look_at;\n    }\n    \
        fn b(&self) {\n        let f = if x { look_at } else { other };\n    }\n    \
        fn c(&self) {\n        self.look_at = 1;\n        S { look_at: 2 };\n    }\n    \
        fn d(&self, look_at: u8) {\n        let n = look_at;\n    }\n}\n\
        fn look_at(p: &Path) {\n    p.is_dir();\n}\n";
    let b = "pub fn look_at(p: &Path) {\n    p.is_dir();\n}\n";
    let sources = [("a.rs".into(), a.into()), ("b.rs".into(), b.into())];
    let found = disk_calls_in_window_thread(&sources, &[]);
    let found: Vec<(&str, &str, usize)> = (found.iter())
        .map(|(_, f, c, l, _)| (f.as_str(), c.as_str(), *l))
        .collect();
    assert_eq!(found, [("a", "look_at", 3), ("b", "look_at", 6)]);
}

/// `the_window_thread_never_waits_for_the_disk` also finds a wait for a program that a
/// `Watchdog` limits, which takes minutes, through a function that reaches no other call it
/// looks for. Before, only `run_limited`, `output_of` and `short_output_of` were found.
#[test]
fn finds_a_wait_for_a_program_in_the_window_thread() {
    let a = "impl crate::App {\n    fn a(&self) {\n        send_to_printer(p);\n    }\n    \
        fn b(&self) {\n        mount(p);\n    }\n}\nfn send_to_printer(p: &Path) {\n    \
        child.wait_with_output();\n}\nfn mount(p: &Path) {\n    child.wait();\n}\n";
    let found = disk_calls_in_window_thread(&[("a.rs".into(), a.into())], &[]);
    let found: Vec<(&str, &str)> = (found.iter())
        .map(|(_, f, c, ..)| (f.as_str(), c.as_str()))
        .collect();
    assert_eq!(found, [("a", "send_to_printer("), ("b", "mount(")]);
}

/// `the_window_thread_never_waits_for_the_disk` also finds a wait without a time limit for
/// another thread, which may itself wait for the disk: for its end, for its message and for a
/// `Condvar`'s condition, also after the thread's call on the line that starts it. It passes
/// such a wait inside the work handed to the thread, and the join of a scope's thread, whose
/// work it checks as the caller's own. Before, only waits for the disk, a program and a decode
/// were found, so the window could hand its look at the disk to a thread and wait for it, and
/// the work of a scope's thread was not checked at all.
#[test]
fn finds_a_wait_for_another_thread_in_the_window_thread() {
    let a = "impl crate::App {\n    fn a(&self) {\n        \
        let m = std::thread::spawn(move || std::fs::metadata(&p)).join();\n    }\n    \
        fn b(&self) {\n        std::thread::spawn(move || tx.send(1));\n        \
        let m = rx.recv();\n    }\n    fn c(&self) {\n        \
        ready.wait_while(guard, |g| g.is_none());\n    }\n    fn d(&self) {\n        \
        std::thread::spawn(move || tx.send(rx.recv()));\n    }\n    \
        fn e(&self) {\n        std::thread::JoinHandle::join(handle);\n    }\n    \
        fn f(&self) {\n        std::thread::scope(|s| {\n            \
        let h = s.spawn(|| std::fs::metadata(&p));\n            h.join();\n        });\n    \
        }\n}\n";
    let found = disk_calls_in_window_thread(&[("a.rs".into(), a.into())], &[]);
    let found: Vec<(&str, &str, usize)> = (found.iter())
        .map(|(_, f, c, l, _)| (f.as_str(), c.as_str(), *l))
        .collect();
    assert_eq!(
        found,
        [
            ("a", ".join()", 3),
            ("b", ".recv()", 7),
            ("c", "wait_while(", 10),
            ("e", "JoinHandle::join(", 16),
            ("f", "fs::metadata(", 20),
        ]
    );
}

/// An XMP property is found only as a top-level property of a Description
/// (`xmp_packet::top_level_properties`), never by a search of the packet for its name. Such a
/// search also finds the property inside another one, such as the keywords, the rating or the
/// orientation of another document in xmpMM:Pantry. The readers took those for the photo's own,
/// and the editors took them out or changed them.
#[test]
fn xmp_properties_are_found_at_the_top_level() {
    // This file names such searches in its own tests.
    let sources: Vec<(String, String)> = (rust_sources().into_iter())
        .filter(|(file, _)| file != "support/source_rules.rs")
        .collect();
    let wrong = searches_for_xmp_properties(&sources);
    assert!(
        wrong.is_empty(),
        "find an XMP property with xmp_packet::top_level_properties, not by a search for its \
         name:\n{}",
        wrong.join("\n")
    );
}

/// The check above finds a search for a property by its name in each way it can be written: a
/// method of `str` or of a slice, a window compared, `memchr::memmem`, a crate's own search
/// such as `find_bytes` or `ForwardSearch`, with the name as a literal, a `let`, a constant or
/// `format!`, and also when a function passes its own parameter on as what is searched for and
/// a caller gives it the name. The two searches before 0.82.0, `set_xmp_orientation`'s and
/// `xmp_without_property`'s, are found as they were written then. A search for a Description,
/// a list item or a comment's end passes, and so does a comparison with a name that the walk
/// found.
#[test]
fn finds_a_search_for_an_xmp_property() {
    let exif = "pub fn set_xmp_orientation(xmp: &mut [u8], value: u8) {\n    \
        let key = b\"tiff:Orientation\";\n    let mut from = 0;\n    \
        while let Some(at) = xmp[from..].windows(key.len()).position(|w| w == key) {\n        \
        from = at;\n    }\n}\n";
    let save = "pub(crate) fn xmp_without_property(xmp: &[u8], name: &[u8]) -> Vec<u8> {\n    \
        let end_tag = [&b\"</\"[..], name, b\">\"].concat();\n    \
        let [mut names, mut gts] = [\n        ForwardSearch::new(xmp, name),\n        \
        ForwardSearch::new(xmp, b\">\"),\n    ];\n    \
        let mut opens = ForwardSearch::new(xmp, b\"<!--\");\n    Vec::new()\n}\n";
    let xmp = "pub(crate) fn without_property(xmp: &str, tag: &str) -> String {\n    \
        let out = crate::images::save::xmp_without_property(xmp.as_bytes(), tag.as_bytes());\n    \
        String::from_utf8(out).unwrap_or_else(|_| xmp.to_owned())\n}\n\
        fn set_keywords(xmp: &str) -> String {\n    without_property(xmp, \"dc:subject\")\n}\n";
    let other = "const DESCRIPTION: &[u8] = b\"<rdf:Description\";\n\
        const RATING: &str = \"xmp:Rating=\";\n\
        fn find_bytes(hay: &[u8], what: &[u8]) -> Option<usize> {\n    \
        hay.windows(what.len()).position(|w| w == what)\n}\n\
        fn a(x: &str, tag: &str, found: &[u8]) {\n    x.contains(\"<dc:subject\");\n    \
        x.find(&format!(\"<{tag}\"));\n    x.find(\"<rdf:Description\");\n    \
        find_bytes(x.as_bytes(), b\"-->\");\n    \
        ForwardSearch::new(x.as_bytes(), DESCRIPTION);\n    \
        x.find(|c: char| c == ':');\n    \
        find_bytes(x.as_bytes(), b\"<dc:subject\");\n    \
        memchr::memmem::find(x.as_bytes(), b\"lr:hierarchicalSubject\");\n    \
        x.find(RATING);\n    \
        let named = found == b\"tiff:Orientation\";\n    \
        x.match_indices(\"xmp:Rating\");\n}\n";
    let sources = [
        ("exif.rs", exif),
        ("save.rs", save),
        ("xmp.rs", xmp),
        ("a.rs", other),
    ];
    let sources = sources.map(|(file, text)| (file.to_owned(), text.to_owned()));
    assert_eq!(
        searches_for_xmp_properties(&sources),
        [
            "a.rs:13 through a.rs:4",
            "a.rs:14",
            "a.rs:15",
            "a.rs:17",
            "a.rs:7",
            "a.rs:8",
            "exif.rs:4",
            "xmp.rs:6 through xmp.rs:2 through save.rs:4",
        ]
    );
}

/// Each method of `str` and of slices that looks for a pattern is a search, one spelling at a
/// time, with the name searched for in its place among the arguments. A search for an RDF
/// name with the same method passes. Before, `split`, `starts_with`, `strip_prefix`,
/// `replace`, `matches` and their kin got past the check.
#[test]
fn finds_a_search_for_an_xmp_property_in_every_spelling() {
    let spellings = [
        "contains(N)",
        "find(N)",
        "rfind(N)",
        "match_indices(N)",
        "rmatch_indices(N)",
        "matches(N)",
        "rmatches(N)",
        "split_once(N)",
        "rsplit_once(N)",
        "split(N)",
        "rsplit(N)",
        "splitn(2, N)",
        "rsplitn(2, N)",
        "split_terminator(N)",
        "rsplit_terminator(N)",
        "split_inclusive(N)",
        "starts_with(N)",
        "ends_with(N)",
        "strip_prefix(N)",
        "strip_suffix(N)",
        "trim_start_matches(N)",
        "trim_end_matches(N)",
        "trim_matches(N)",
        "replace(N, \"\")",
        "replacen(N, \"\", 1)",
    ];
    for spelling in spellings {
        let search = |name: &str| {
            let call = spelling.replace('N', &format!("\"{name}\""));
            let text = format!("fn a(x: &str) {{\n    x.{call};\n}}\n");
            searches_for_xmp_properties(&[("a.rs".into(), text)])
        };
        assert_eq!(search("<dc:subject"), ["a.rs:2"], "{spelling}");
        assert!(search("<rdf:li").is_empty(), "{spelling}");
        // A URN, such as the name of an ISO gain map's segment, is no property's name.
        assert!(
            search("urn:iso:std:iso:ts:21496:-1").is_empty(),
            "{spelling}"
        );
    }
    // v0.81.1's search for the items of a motion photo, an editor, a hand-written walk and a
    // name bound by a loop.
    let a = "fn jpeg_trailer_is_cut(xmp: &str) {\n    \
        let items = xmp.split(\"<Container:Item\").skip(2);\n}\n\
        fn edit(xmp: &str) -> String {\n    xmp.replace(\"xmp:Rating=\\\"3\\\"\", \"\")\n}\n\
        fn walk(xmp: &str, i: usize) -> bool {\n    let rest = &xmp[i..];\n    \
        rest.starts_with(\"<dc:subject\")\n}\n\
        fn turn(xmp: &[u8]) {\n    for key in [b\"<rdf:li\", b\"tiff:Orientation\"] {\n        \
        memchr::memmem::find(xmp, key);\n    }\n}\n";
    assert_eq!(
        searches_for_xmp_properties(&[("a.rs".into(), a.into())]),
        ["a.rs:13", "a.rs:2", "a.rs:5", "a.rs:9"]
    );
}

/// The check above finds a property's name searched for through a closure's argument, through
/// the array of a `for` loop that rustfmt broke over lines, and compared with `==` to a part of
/// the packet in a walk by index. It passes an RDF name searched for in each of these ways.
/// Before, each of these passed (#165).
/// Risk: an XMP property searched for in the whole packet, in another spelling, passes.
#[test]
fn finds_a_property_searched_for_in_any_spelling() {
    let a = "fn closure(xmp: &str) -> bool {\n    \
        [\"<dc:subject\", \"<rdf:li\"].iter().any(|n| xmp.contains(n))\n}\n\
        fn named(xmp: &str) -> bool {\n    NAMES.iter().any(|&n| xmp.contains(n))\n}\n\
        const NAMES: [&str; 1] = [\"xmp:Rating\"];\n\
        fn broken(xmp: &str) {\n    for name in [\n        \"<rdf:li\",\n        \
        \"tiff:Orientation\",\n    ] {\n        xmp.find(name);\n    }\n}\n\
        fn walk(xmp: &[u8], i: usize) -> bool {\n    &xmp[i..i + 11] == b\"<dc:subject\"\n}\n\
        fn turned(xmp: &[u8], i: usize) -> bool {\n    b\"xmp:Rating\" == &xmp[i..]\n}\n\
        fn other(xmp: &[u8], i: usize) -> bool {\n    &xmp[i..i + 7] == b\"<rdf:li\"\n}\n\
        fn rdf(xmp: &str) -> bool {\n    [\"<rdf:li\"].iter().any(|n| xmp.contains(n))\n}\n";
    assert_eq!(
        searches_for_xmp_properties(&[("a.rs".into(), a.into())]),
        ["a.rs:13", "a.rs:17", "a.rs:2", "a.rs:20", "a.rs:5"]
    );
}

/// The check above follows a name to a `const` or `static` of any file, also by its path, and
/// finds a search by a path (`str::find`) and a regular expression made from a property's name.
/// A constant of the function's own file hides one of the same name in another, and a path may
/// name the constant of any file.
#[test]
fn finds_a_property_in_a_static_another_module_or_a_regex() {
    // A namespace searched for, as Ultra HDR's gain map once was found, and RDF's, which passes.
    let namespace = "const GAIN: &str = \"http://ns.adobe.com/hdr-gain-map/1.0/\";\n\
        fn g(x: &str) -> bool {\n    x.contains(GAIN)\n        \
        || x.contains(\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\")\n}\n";
    let sources = [("g.rs".to_owned(), namespace.to_owned())];
    assert_eq!(searches_for_xmp_properties(&sources), ["g.rs:3"]);
    let names = "pub(crate) const RATING: &str = \"xmp:Rating\";\n\
        pub static LABEL: &str = \"xmp:Label\";\nconst LIST: &str = \"<rdf:li\";\n";
    let a = "use crate::names::RATING;\nconst LIST: &str = \"dc:subject\";\n\
        fn a(x: &str) {\n    x.find(RATING);\n    x.find(crate::names::LABEL);\n    \
        str::find(x, \"xmp:Rating\");\n    regex::Regex::new(\"<xmp:Rating>(\\\\d)\");\n    \
        x.find(LIST);\n}\n";
    let b = "static RATING: &str = \"xmp:Rating\";\n\
        fn b(x: &str) {\n    x.find(RATING);\n    x.find(names::LIST);\n}\n";
    let c = "const LIST: &str = \"<rdf:li\";\nfn c(x: &str) {\n    x.find(LIST);\n}\n";
    let sources = [("names.rs", names), ("a.rs", a), ("b.rs", b), ("c.rs", c)];
    let sources = sources.map(|(file, text)| (file.to_owned(), text.to_owned()));
    assert_eq!(
        searches_for_xmp_properties(&sources),
        [
            "a.rs:4", "a.rs:5", "a.rs:6", "a.rs:7", "a.rs:8", "b.rs:3", "b.rs:4"
        ]
    );
}

/// Returns the places outside the tests of `sources` where a packet is searched for an XMP
/// property by its name, as "file:line", in order. A search for a name of the RDF or XML
/// namespace, such as a Description or a list item, is no search for a property. A function
/// whose search looks for its own parameter is a search too, so a caller that gives it a
/// property's name is found, at the place of the search that the name reaches.
fn searches_for_xmp_properties(sources: &[(String, String)]) -> Vec<String> {
    let mut searches = text_searches();
    let constants = constants_in(sources);
    let mut wrong = std::collections::BTreeSet::new();
    loop {
        let known = searches.len();
        for (file, text) in sources {
            let (raw, code) = (text.lines().collect::<Vec<_>>(), code_lines(text));
            for f in functions_in(file, &code) {
                let found = searches_in(&f, &raw, &code, &searches);
                for (needle, line, through) in found {
                    let where_found = match through {
                        Some(search) => format!("{file}:{line} through {search}"),
                        None => format!("{file}:{line}"),
                    };
                    match searched_for(&needle, &f, &raw, &code, &constants, 0) {
                        Searched::Property => _ = wrong.insert(where_found),
                        Searched::Parameter(at) => {
                            let call = format!("{}(", f.name);
                            if !searches.iter().any(|(c, a, _)| *c == call && *a == at) {
                                searches.push((call, at, Some(where_found)));
                            }
                        }
                        Searched::Other => {}
                    }
                }
            }
        }
        if searches.len() == known {
            return wrong.into_iter().collect();
        }
    }
}

/// Returns the calls of `TEXT_SEARCHES`, each also as a path (`str::find(text, name)`), whose
/// text searched for comes one argument later, as `searches_in` takes them.
fn text_searches() -> Vec<(String, usize, Option<String>)> {
    let mut searches = Vec::new();
    for &(call, at) in &TEXT_SEARCHES {
        searches.push((call.to_owned(), at, None));
        if let Some(method) = call.strip_prefix('.') {
            searches.push((format!("::{method}"), at + 1, None));
        }
    }
    searches
}

/// Returns the searches in function `f` of a file whose lines are `raw` and whose `code_lines`
/// are `code`, each as what it looks for (as written), its line counted from 1, and the place of
/// the search it reaches when it calls a function of the crate that searches for its parameter.
/// `searches` are the calls that search, as in `TEXT_SEARCHES`, each with that place.
fn searches_in(
    f: &Function,
    raw: &[&str],
    code: &[String],
    searches: &[(String, usize, Option<String>)],
) -> Vec<(String, usize, Option<String>)> {
    let (raw_text, code_text) = function_texts(f, raw, code);
    let line_of = |at: usize| f.lines.start() + 1 + code_text[..at].matches('\n').count();
    let mut found = Vec::new();
    for (call, argument, through) in searches {
        for (at, _) in code_text.match_indices(call.as_str()) {
            let before = code_text[..at].chars().next_back().unwrap_or(' ');
            let is_whole_name = call.starts_with(['.', ':']) || !is_word_char(before);
            if !is_whole_name || code_text[..at].ends_with("fn ") {
                continue;
            }
            let arguments = call_arguments(&code_text, at + call.len());
            if let Some(span) = arguments.get(*argument) {
                let needle = raw_text[span.clone()].iter().collect();
                found.push((needle, line_of(at), through.clone()));
            }
        }
    }
    for (at, needle) in window_needles(&code_text, &raw_text)
        .into_iter()
        .chain(slice_needles(&code_text, &raw_text))
    {
        found.push((needle, line_of(at), None));
    }
    found
}

/// Returns the text of function `f` twice, as characters: as written in `raw`, and as code only
/// from `code`, with a character of the one at each place of the other.
fn function_texts(f: &Function, raw: &[&str], code: &[String]) -> (Vec<char>, String) {
    let (mut raw_text, mut code_text) = (Vec::new(), String::new());
    for i in f.lines.clone() {
        let written: Vec<char> = raw.get(i).unwrap_or(&"").chars().collect();
        // The code line lost its blanks at the end, and a literal's letter of several bytes is
        // one blank in it, so it is laid out again by the characters of the line.
        let mut code_line: Vec<char> = code[i].chars().collect();
        code_line.resize(written.len(), ' ');
        raw_text.extend(written);
        raw_text.push('\n');
        code_text.extend(
            code_line
                .into_iter()
                .map(|c| if c.is_ascii() { c } else { ' ' }),
        );
        code_text.push('\n');
    }
    (raw_text, code_text)
}

/// Returns where each argument of the call whose arguments start at `from` in `code` is, up to
/// the ')' that closes the call. An argument may be blank in `code`, as a literal is blanked
/// there. Returns nothing when the call does not close.
fn call_arguments(code: &str, from: usize) -> Vec<std::ops::Range<usize>> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, from);
    for (i, c) in code[from..].char_indices() {
        let at = from + i;
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            ')' => {
                out.push(start..at);
                return out;
            }
            ',' if depth == 0 => {
                out.push(start..at);
                start = at + 1;
            }
            _ => {}
        }
    }
    Vec::new()
}

/// Returns each window compared in `code`, the code of a function whose text as written is
/// `raw` (`function_texts`), with where it is and what the window is compared with, as written:
/// the `name` of `windows(n).position(|w| w == name)` or `.any(|w| name == w)`.
fn window_needles(code: &str, raw: &[char]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (at, call) in code.match_indices(".windows(") {
        let Some(size) = call_arguments(code, at + call.len()).pop() else {
            continue;
        };
        let rest = &code[size.end + 1..];
        let Some(open) = rest
            .find('(')
            .filter(|&i| rest[..i].trim_start().starts_with('.'))
        else {
            continue;
        };
        let from = size.end + 1 + open + 1;
        let Some(closure) = call_arguments(code, from).pop() else {
            continue;
        };
        let body = &code[closure.clone()];
        // The closure's argument is between its two bars, and the comparison after them.
        let Some(argument) = body.trim_start().strip_prefix('|') else {
            continue;
        };
        let opened = body.len() - argument.len();
        let Some(bar) = argument.find('|').map(|i| opened + i) else {
            continue;
        };
        let Some(equals) = body[bar..].find("==").map(|i| bar + i) else {
            continue;
        };
        let variable = body[opened..bar].trim();
        let sides = [closure.start + bar + 1..closure.start + equals, {
            closure.start + equals + 2..closure.end
        }];
        let text = |r: &std::ops::Range<usize>| raw[r.clone()].iter().collect::<String>();
        let other = sides
            .iter()
            .map(text)
            .find(|side| side.trim().trim_start_matches(['*', '&']) != variable);
        out.extend(other.map(|needle| (at, needle.trim().to_owned())));
    }
    out
}

/// Returns each part of a text compared with `==` in `code`, the code of a function whose text
/// as written is `raw` (`function_texts`), with where it is and what the part is compared with,
/// as written: the `name` of `&xmp[i..i + n] == name` or `name == xmp[i..]`, as in a walk by
/// index. A part is an index by a range (`[a..b]`, `[a..]`).
fn slice_needles(code: &str, raw: &[char]) -> Vec<(usize, String)> {
    let is_range = |part: &str| {
        part.ends_with(']') && part.rsplit('[').next().is_some_and(|r| r.contains(".."))
    };
    // The end of the other side, at the first `)`, `;`, `{`, `,`, `&&`, `||` or line's end
    // outside its brackets.
    let side_end = |from: usize| {
        let mut depth = 0i32;
        for (i, c) in code[from..].char_indices() {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' if depth > 0 => depth -= 1,
                ')' | ';' | '{' | ',' | '\n' => return from + i,
                '&' | '|' if depth == 0 && code[from + i + 1..].starts_with(c) => return from + i,
                _ => {}
            }
        }
        code.len()
    };
    let side_start = |to: usize| {
        let mut depth = 0i32;
        for (i, c) in code[..to].char_indices().rev() {
            match c {
                ')' | ']' => depth += 1,
                '(' | '[' if depth > 0 => depth -= 1,
                '(' | ';' | '{' | ',' | '\n' | '=' | '!' => return i + 1,
                '&' | '|' if depth == 0 && code[..i].ends_with(c) => return i + 1,
                _ => {}
            }
        }
        0
    };
    let text = |r: std::ops::Range<usize>| raw[r].iter().collect::<String>().trim().to_owned();
    let mut out = Vec::new();
    for (at, _) in code.match_indices("==") {
        let (left, right) = (side_start(at)..at, at + 2..side_end(at + 2));
        let (left_code, right_code) = (code[left.clone()].trim(), code[right.clone()].trim());
        if is_range(left_code) {
            out.push((at, text(right)));
        } else if is_range(right_code) {
            out.push((at, text(left)));
        }
    }
    out
}

/// Returns what `needle`, the text searched for as written in function `f`, is: a property's
/// name, one of `f`'s parameters, or something else. A name bound by a `let` or a `for` loop in
/// `f` or a constant of its file (`raw` and `code`) is read as what it is bound to, and
/// `format!`, an array of parts and an array looped through by their parts, `depth` levels deep
/// at most.
fn searched_for(
    needle: &str,
    f: &Function,
    raw: &[&str],
    code: &[String],
    constants: &[(String, String, String)],
    depth: u8,
) -> Searched {
    let mut needle = needle.trim().trim_start_matches(['&', '*']).trim();
    for suffix in [
        ".as_bytes()",
        ".as_str()",
        ".as_slice()",
        ".as_ref()",
        "[..]",
        ".to_vec()",
        ".iter()",
        ".into_iter()",
    ] {
        needle = needle.strip_suffix(suffix).unwrap_or(needle);
    }
    if depth > 4 || needle.starts_with('|') || needle.starts_with("move |") {
        return Searched::Other;
    }
    let parts: Vec<Searched> = if let Some(template) = needle.strip_prefix("format!(") {
        let template = quoted_text(template).unwrap_or_default();
        let placeholders = template
            .split('{')
            .skip(1)
            .filter_map(|p| p.split('}').next());
        let named = placeholders.map(|p| searched_for(p, f, raw, code, constants, depth + 1));
        let starts_a_tag = template.starts_with("<{") || template.starts_with("</{");
        std::iter::once(match starts_a_tag || names_a_property(&template) {
            true => Searched::Property,
            false => Searched::Other,
        })
        .chain(named)
        .collect()
    } else if let Some(text) = quoted_text(needle).filter(|_| needle.ends_with('"')) {
        vec![match names_a_property(&text) {
            true => Searched::Property,
            false => Searched::Other,
        }]
    } else if let Some(inside) = needle
        .strip_suffix(".concat()")
        .and_then(|n| n.strip_prefix('['))
    {
        let inside = inside.trim_end_matches(']');
        (inside
            .split(',')
            .map(|p| searched_for(p, f, raw, code, constants, depth + 1)))
        .collect()
    } else if let Some(inside) = needle.strip_prefix('[').and_then(|n| n.strip_suffix(']')) {
        // An array that a loop goes through, as in `for name in ["tiff:Orientation"]`.
        (inside
            .split(',')
            .map(|p| searched_for(p, f, raw, code, constants, depth + 1)))
        .collect()
    } else if !needle.is_empty() && needle.chars().all(is_word_char) {
        vec![bound_value(needle, f, raw, code, constants, depth)]
    } else if let Some((_, name)) =
        (needle.rsplit_once("::")).filter(|_| needle.chars().all(|c| is_word_char(c) || c == ':'))
    {
        // A constant named by its path, such as `xmp::RATING`, may be of any file.
        (constants.iter())
            .filter(|c| c.1 == name)
            .map(|c| searched_for(&c.2, f, raw, code, constants, depth + 1))
            .collect()
    } else {
        Vec::new()
    };
    let property = parts.contains(&Searched::Property);
    let parameter = parts
        .into_iter()
        .find(|p| matches!(p, Searched::Parameter(_)));
    match (property, parameter) {
        (true, _) => Searched::Property,
        (false, Some(parameter)) => parameter,
        (false, None) => Searched::Other,
    }
}

/// Returns what the name `word` is in function `f` of a file whose lines are `raw` and whose
/// `code_lines` are `code`: one of its parameters, or what a `let` or a `for` loop in it or a
/// `const` or `static` of the crate (`constants`) binds it to (`searched_for`).
fn bound_value(
    word: &str,
    f: &Function,
    raw: &[&str],
    code: &[String],
    constants: &[(String, String, String)],
    depth: u8,
) -> Searched {
    if let Some(at) = parameters(f, code).iter().position(|p| p == word) {
        return Searched::Parameter(at);
    }
    let in_function: Vec<&str> = (f.lines.clone())
        .filter_map(|i| raw.get(i).copied())
        .collect();
    // A `for` line that rustfmt broke before its `{`, as it does a long array, is read with
    // the lines up to the `{`.
    let whole_for = |k: usize| {
        let mut joined = in_function[k].trim().to_owned();
        for next in &in_function[k + 1..] {
            if joined.ends_with('{') {
                break;
            }
            joined = format!("{joined} {}", next.trim());
        }
        joined
    };
    // A name bound by a `for` loop is each item of what the loop goes through, so an array
    // of names is read item by item.
    let looped = |l: &str| {
        let (name, rest) = l.trim_start().strip_prefix("for ")?.split_once(" in ")?;
        let items = rest.trim_end().strip_suffix('{')?.trim();
        Some((
            name.trim().trim_start_matches("mut ").to_owned(),
            items.to_owned(),
        ))
    };
    let bound = ((0..in_function.len()).filter_map(|k| {
        match in_function[k].trim_start().starts_with("let ") {
            true => Some(let_bindings(in_function[k])),
            false => looped(&whole_for(k)).map(|binding| vec![binding]),
        }
    }))
    .flatten()
    .find(|(name, _)| name == word)
    .map(|(_, value)| value)
    .or_else(|| in_function.iter().find_map(|l| closure_items(l, word)));
    if let Some(value) = bound {
        return searched_for(&value, f, raw, code, constants, depth + 1);
    }
    // A constant of the function's own file hides those of other files, and of those, imported
    // by a `use`, each one that has the name may be the one meant.
    let named: Vec<&(String, String, String)> = constants.iter().filter(|c| c.1 == word).collect();
    let own: Vec<&(String, String, String)> =
        named.iter().copied().filter(|c| c.0 == f.file).collect();
    let meant = if own.is_empty() { named } else { own };
    let is_property = |c: &&(String, String, String)| {
        searched_for(&c.2, f, raw, code, constants, depth + 1) == Searched::Property
    };
    match meant.iter().any(is_property) {
        true => Searched::Property,
        false => Searched::Other,
    }
}

/// Returns what the items come from that a closure on `line` takes as its argument `word`, as
/// written, as in `NAMES.iter().any(|name| xmp.contains(name))` or
/// `["dc:subject", "xmp:Rating"].iter().any(|&n| …)`: an array, or the path of a constant.
/// Returns `None` when `line` has no such closure, or what it goes through is something else.
fn closure_items(line: &str, word: &str) -> Option<String> {
    let opens = ["|", "|&", "|&&"]
        .iter()
        .find_map(|bar| line.find(&format!("{bar}{word}|")))?;
    let before = line[..opens].trim_end();
    let before = before.strip_suffix("move").unwrap_or(before).trim_end();
    // The method that takes the closure, such as `.any(`, and what it is called on.
    let called = before.strip_suffix('(')?;
    let method = called.trim_end_matches(is_word_char);
    let mut items = method.strip_suffix('.')?;
    while let Some(shorter) = [".iter()", ".into_iter()", ".copied()", ".cloned()"]
        .iter()
        .find_map(|s| items.strip_suffix(s))
    {
        items = shorter;
    }
    if items.ends_with(']') {
        let mut depth = 0i32;
        let open = items.char_indices().rev().find(|&(_, c)| {
            depth += match c {
                ']' => 1,
                '[' => -1,
                _ => 0,
            };
            depth == 0
        })?;
        return Some(items[open.0..].to_owned());
    }
    let path = items.trim_end_matches(|c: char| is_word_char(c) || c == ':');
    let path = &items[path.len()..];
    (!path.is_empty()).then(|| path.to_owned())
}

/// Returns the `const` and `static` items of `sources` written on one line, each as its file,
/// its name and its value as written.
fn constants_in(sources: &[(String, String)]) -> Vec<(String, String, String)> {
    let mut constants = Vec::new();
    for (file, text) in sources {
        for line in text.lines() {
            let item = without_qualifiers(line.trim_start());
            let Some(rest) = (item.strip_prefix("const ")).or(item.strip_prefix("static ")) else {
                continue;
            };
            let rest = rest.strip_prefix("mut ").unwrap_or(rest);
            let (Some((name, _)), Some((_, value))) =
                (rest.split_once(':'), rest.split_once(" = "))
            else {
                continue;
            };
            let value = value.trim_end().trim_end_matches(';').to_owned();
            constants.push((file.clone(), name.trim().to_owned(), value));
        }
    }
    constants
}

/// Returns the names of the parameters of function `f`, whose file's `code_lines` are `code`,
/// in order and without `self`.
fn parameters(f: &Function, code: &[String]) -> Vec<String> {
    (parameter_texts(f, code).iter())
        .filter_map(|p| {
            let name = p.trim().trim_start_matches('&').trim_start_matches("mut ");
            let name = name.split(':').next()?.trim();
            (!name.is_empty() && name != "self").then(|| name.to_owned())
        })
        .collect()
}

/// Returns the parameters of function `f`, whose file's `code_lines` are `code`, each as it is
/// written with its type, in order and with `self`.
fn parameter_texts(f: &Function, code: &[String]) -> Vec<String> {
    let lines = &code[f.lines.clone()];
    let opens = lines.iter().position(|l| l.ends_with('{')).unwrap_or(0);
    let signature = lines[..=opens].join(" ");
    let Some(at) = signature.find(&format!("fn {}", f.name)) else {
        return Vec::new();
    };
    // The parameters start at the first '(' after the generics, and are parted by the commas
    // outside every bracket, also the angle brackets of a type (`HashMap<K, V>`).
    let (mut depth, mut previous) = (0usize, ' ');
    let (mut texts, mut parameter, mut started) = (Vec::new(), String::new(), false);
    for c in signature[at + 3 + f.name.len()..].chars() {
        let is_arrow = c == '>' && previous == '-';
        previous = c;
        match c {
            '(' if depth == 0 && !started => {
                started = true;
                continue;
            }
            '<' | '(' | '[' => depth += 1,
            '>' if is_arrow => {}
            ')' if depth == 0 => break,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 && started => {
                texts.push(std::mem::take(&mut parameter));
                continue;
            }
            _ => {}
        }
        if started {
            parameter.push(c);
        }
    }
    texts.push(parameter);
    texts
}

/// Returns the text between the first quote of `text` and the next quote after it, as written,
/// or `None` when `text` has no quote.
fn quoted_text(text: &str) -> Option<String> {
    let (_, rest) = text.split_once('"')?;
    Some(rest.split('"').next().unwrap_or(rest).to_owned())
}

/// Returns whether `text` starts with the name of an XMP property, after a "<" or "</" when it
/// has one: a prefix, a ':' and a name that starts with a letter. The names of the RDF and XML
/// namespaces (rdf:li, xml:lang, xmlns:dc) are no property's. Nor is a name with a second ':'
/// in it, such as a URN ("urn:iso:std:…"), as an XML name has one ':' at most. A namespace's
/// URI counts too, but for those of RDF and XML at w3.org: a search for it finds it in a
/// comment or in xmpMM:Pantry as well, where it says nothing of the photo's own properties.
/// A URI that ends in a NUL is a JPEG segment's name ("http://ns.adobe.com/xap/1.0/\0"), which
/// is looked for at a segment's start, not in a packet.
fn names_a_property(text: &str) -> bool {
    let is_uri = text.starts_with("http://") || text.starts_with("https://");
    let is_segment_name = text.ends_with("\\0") || text.ends_with('\0');
    if is_uri && !is_segment_name && !text.contains("w3.org") {
        return true;
    }
    let text = text
        .strip_prefix("</")
        .or(text.strip_prefix('<'))
        .unwrap_or(text);
    let Some((prefix, local)) = text.split_once(':') else {
        return false;
    };
    let is_prefix = !prefix.is_empty() && prefix.chars().all(|c| is_word_char(c) || c == '-');
    let is_name_char = |c: char| is_word_char(c) || matches!(c, '-' | '.' | ':');
    let local_name = local.split(|c: char| !is_name_char(c)).next().unwrap_or("");
    is_prefix
        && local.starts_with(|c: char| c.is_ascii_alphabetic())
        && !local_name.contains(':')
        && !["rdf", "xml", "xmlns"].contains(&prefix)
}

/// Every walk over an XMP packet passes over its comments, CDATA sections and processing
/// instructions through `xmp_packet::not_element_length`. A walk that does not finds a
/// Description, a property or a namespace declaration inside one, which XML does not see. A
/// namespace declared in a comment once made the star writer write xmp:Rating with its prefix
/// bound to nothing.
#[test]
fn packet_walks_pass_over_markup_that_is_no_element() {
    let sources: Vec<(String, String)> = (rust_sources().into_iter())
        .filter(|(file, _)| file != "support/source_rules.rs")
        .collect();
    let wrong = walks_without_markup_skip(&sources);
    assert!(
        wrong.is_empty(),
        "pass over comments, CDATA and processing instructions with \
         xmp_packet::not_element_length, or say in the doc comment how the text given has \
         none (`not_element_length`):\n{}",
        wrong.join("\n")
    );
}

/// The check above finds a walk from one '<' to the next, and a search for namespace
/// declarations, that neither calls `not_element_length` nor names it in its doc comment. It
/// finds `namespace_declarations` as it was written before this check, and a '<' searched for
/// or compared in each way it can be written, but not a '<' in a type or a comment.
#[test]
fn finds_a_walk_that_does_not_pass_over_markup() {
    let a = "/// The namespaces.\nfn namespace_declarations(xmp: &str) -> Vec<(&str, &str)> {\n    \
        for (at, _) in xmp.match_indices(\"xmlns:\") {\n        out.push(at);\n    }\n}\n\
        fn walk(x: &[u8]) {\n    let at = x.iter().position(|&c| c == b'<');\n}\n\
        fn text(x: &str) {\n    x.find('<');\n}\n\
        fn skips(x: &[u8]) {\n    x.iter().position(|&c| c == b'<');\n    \
        not_element_length(x);\n}\n\
        /// Text outside markup (`not_element_length`).\nfn given(x: &str) {\n    \
        x.match_indices(\"xmlns:\");\n}\n\
        fn tag(name: &[u8]) -> bool {\n    name.starts_with(b\"xmlns:\")\n}\n\
        fn byte(x: &[u8]) {\n    memchr::memchr(b'<', x);\n}\n\
        fn parts(x: &str) {\n    x.split('<');\n}\n\
        fn string(x: &str) {\n    x.find(\"<\");\n}\n\
        fn closure(x: &str) {\n    x.find(|c| c == '<');\n}\n\
        fn turned(x: &[u8], i: usize) -> bool {\n    b'<' == x[i]\n}\n\
        fn escaped(x: &[u8]) {\n    x.iter().position(|&c| c == b'\\x3c');\n}\n\
        fn path(x: &str) {\n    str::find(x, \"xmlns:\");\n}\n\
        fn types(x: Vec<u8>) -> Option<Vec<u8>> {\n    // A '<' in a comment.\n    Some(x)\n}\n";
    let found = walks_without_markup_skip(&[("a.rs".into(), a.into())]);
    assert_eq!(
        found,
        [
            "a.rs:2 namespace_declarations",
            "a.rs:7 walk",
            "a.rs:10 text",
            "a.rs:24 byte",
            "a.rs:27 parts",
            "a.rs:30 string",
            "a.rs:33 closure",
            "a.rs:36 turned",
            "a.rs:39 escaped",
            "a.rs:42 path",
        ]
    );
    // A file that does not name XMP is not read: an SVG's walk is not a packet's.
    let svg = "fn entities(x: &[u8]) {\n    x.iter().position(|&c| c == b'<');\n}\n";
    assert!(walks_without_markup_skip(&[("svg.rs".into(), svg.into())]).is_empty());
}

/// Returns the functions outside the tests of `sources` that walk a packet from one '<' to the
/// next or search it for namespace declarations, without `not_element_length` in their body or
/// in the doc comment above them, as "file:line name". Only the files that name XMP are read. A
/// function walks when it has a '<' as a literal in any spelling (`'<'`, `b'<'`, `"<"` or an
/// escape of it), whatever compares or searches with it, or when it searches a text anywhere
/// for a literal that starts with "xmlns" (`TEXT_SEARCHES`). A test of a name's start, such as
/// `starts_with`, searches no packet.
fn walks_without_markup_skip(sources: &[(String, String)]) -> Vec<String> {
    const LESS_THAN: [&str; 6] = ["'<'", "\"<\"", "\\x3c", "\\x3C", "\\u{3c}", "\\u{3C}"];
    let is_anchored = |call: &str| {
        ["starts_with", "ends_with", "strip_", "trim_"]
            .iter()
            .any(|a| call.contains(a))
    };
    let searches: Vec<(String, usize, Option<String>)> = (text_searches().into_iter())
        .filter(|(call, _, _)| !is_anchored(call))
        .collect();
    let names_the_skip = |l: &&str| l.contains("not_element_length");
    let mut wrong = Vec::new();
    for (file, text) in sources {
        if !text.to_lowercase().contains("xmp") {
            continue;
        }
        let (raw, code) = (text.lines().collect::<Vec<_>>(), code_lines(text));
        let literals = literal_lines(text);
        for f in functions_in(file, &code) {
            let has_less_than = (f.lines.clone())
                .filter_map(|i| literals.get(i))
                .any(|l| LESS_THAN.iter().any(|lt| l.contains(lt)));
            let searches_namespaces = || {
                (searches_in(&f, &raw, &code, &searches).iter())
                    .any(|(needle, ..)| quoted_text(needle).is_some_and(|t| t.starts_with("xmlns")))
            };
            if !has_less_than && !searches_namespaces() {
                continue;
            }
            let body: Vec<&str> = (f.lines.clone())
                .filter_map(|i| raw.get(i).copied())
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect();
            let is_doc = |l: &&&str| {
                let l = l.trim_start();
                l.starts_with("///") || l.starts_with("#[")
            };
            let mut doc = raw[..*f.lines.start()].iter().rev().take_while(is_doc);
            if !(body.iter().any(names_the_skip) || doc.any(names_the_skip)) {
                wrong.push(format!("{file}:{} {}", f.lines.start() + 1, f.name));
            }
        }
    }
    wrong
}

/// A pool's workers judge each job by its file, never by its place in the list, because a
/// listing moves the files while the jobs wait: each part of a tree read with Include Subfolders
/// is a new list. The decoders and then the thumbnail workers judged by place, and on a slow
/// share the parts came faster than the jobs were served, so the jobs were skipped and asked for
/// again until the tree was read. In a function that starts a pool, no line about its jobs or
/// what its workers share (a channel, an `Arc` or `Mutex`, a closure), with the crate's type
/// aliases and the fields of its structs written out, names a `usize`. A number
/// that is no place in the list has a type of its own (`decode::PageNumber`), which is not
/// written out.
#[test]
fn worker_pools_judge_jobs_by_their_files() {
    let sources = rust_sources();
    let aliases = types_written_out(&sources);
    let mut wrong = Vec::new();
    for (file, text) in &sources {
        wrong.extend(pools_judged_by_place(file, text, &aliases));
    }
    assert!(
        wrong.is_empty(),
        "send a pool's workers files, not places in the list:\n{}",
        wrong.join("\n")
    );
}

/// The check above finds a place in a job, in a channel and in what the workers share through a
/// type alias, and in a field of a job's struct. It passes a count
/// of workers and a number with a type of its own. Before, a struct's fields were not read.
#[test]
fn finds_a_pool_judged_by_place() {
    let text = "type Shown = Arc<Mutex<Vec<usize>>>;\n\
        fn a(shown: &Shown) {\n    spawn_worker_pool(n, rx, |_| {}, \
        move |(i, path): (usize, PathBuf)| go(i));\n}\n\
        fn b(shown: &Shown) {\n    spawn_worker_pool(n, rx, |_| {}, go);\n}\n\
        fn c() -> mpsc::Sender<(usize, PathBuf)> {\n    \
        spawn_worker_pool(n, rx, |_| {}, go);\n}\n\
        fn d(\n    workers: usize,\n    shown: &Arc<Mutex<Vec<PathBuf>>>,\n) {\n    \
        spawn_worker_pool(n, rx, |_| {}, move |path: PathBuf| go(path));\n}\n\
        fn e(shown: &Shown) {\n    go(shown);\n}\n\
        struct Job {\n    place: usize,\n    path: PathBuf,\n}\n\
        struct Paged {\n    page: PageNumber,\n}\nstruct PageNumber(usize);\n\
        fn f() {\n    spawn_worker_pool(n, rx, |_| {}, move |job: Job| go(job.place));\n}\n\
        fn g() {\n    spawn_worker_pool(n, rx, |_| {}, move |job: Paged| go(job.page));\n}\n";
    let sources = [("x.rs".to_owned(), text.to_owned())];
    let aliases = types_written_out(&sources);
    assert_eq!(
        pools_judged_by_place("x.rs", text, &aliases),
        ["x.rs: a", "x.rs: b", "x.rs: c", "x.rs: f"]
    );
}

/// Returns the crate's type aliases and its structs with named fields in `sources`, each name
/// with what it stands for: the type of an alias, and the fields of a struct. A tuple struct
/// (`PageNumber(usize)`) is a type of its own, so it is not written out.
fn types_written_out(sources: &[(String, String)]) -> Vec<(String, String)> {
    let mut aliases = Vec::new();
    for (_, text) in sources {
        let lines = code_lines(text);
        for (i, line) in lines.iter().enumerate() {
            if let Some(name) = struct_name(without_qualifiers(line.trim_start())) {
                let last = block_end(&lines, i).unwrap_or(i);
                aliases.push((name.to_owned(), lines[i + 1..=last].join(" ")));
                continue;
            }
            let Some(rest) = without_qualifiers(line.trim_start()).strip_prefix("type ") else {
                continue;
            };
            if let Some((name, stands_for)) = rest.split_once('=') {
                let name = name.split('<').next().unwrap_or(name).trim();
                aliases.push((name.to_owned(), stands_for.to_owned()));
            }
        }
    }
    aliases
}

/// Returns the functions in `text`, the source of `file`, that start a worker pool with a place
/// in the list (a `usize`) in a line about its jobs: a channel, an `Arc` or `Mutex`, or a
/// closure, with the type aliases in `aliases` written out.
fn pools_judged_by_place(file: &str, text: &str, aliases: &[(String, String)]) -> Vec<String> {
    let lines = code_lines(text);
    let end = tests_start(&lines);
    let has_word = |line: &str, word: &str| {
        (line.match_indices(word)).any(|(at, _)| {
            !line[..at].ends_with(is_word_char)
                && !line[at + word.len()..].starts_with(is_word_char)
        })
    };
    let (mut function, mut starts_pool, mut by_place) = (String::new(), false, false);
    let mut wrong = Vec::new();
    // A last line that starts no function ends the last one, so it is checked too.
    let last = "fn end".to_owned();
    for line in lines[..end].iter().chain([&last]) {
        if let Some(name) = function_name(line) {
            if starts_pool && by_place {
                wrong.push(format!("{file}: {function}"));
            }
            (function, starts_pool, by_place) = (name.to_owned(), false, false);
        }
        starts_pool |= line.contains("spawn_worker_pool(");
        let mut written_out = line.clone();
        for (name, stands_for) in aliases {
            if has_word(line, name) {
                written_out.push(' ');
                written_out.push_str(stands_for);
            }
        }
        let about_jobs = ["mpsc", "Arc<", "Mutex<", "|"]
            .iter()
            .any(|w| written_out.contains(w));
        by_place |= about_jobs && has_word(&written_out, "usize");
    }
    wrong
}
