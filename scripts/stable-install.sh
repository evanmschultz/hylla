#!/bin/bash
# Installs a new stable Hylla on this Mac: asks the running app to save and quit and waits for it
# to go (when the ask cannot be made, it waits for the person to quit the app), backs up
# its data, swaps in the new app and command-line program, and reopens Hylla in the background.
# After a passed swap it removes the old app and program. Then it checks, read-only, the live
# databases the new app opened (LIVE CHECK below). Only when every check passes does it remove the
# older backups it made, and then this install's own backup, by itself and with no question. So
# after an install whose live check passed, the backups folder holds no backup of ours but the
# held ones. When a check fails, every backup stays. When the failed check proved damage in a
# database, this install's backup is held: no later install removes it, and the terminal says so.
# A query on a live file that sqlite3 answers with an error, rather than an answer, counts as
# proven damage. Every install that ends 0 with a held folder of ours in the backups folder says
# on the terminal how many there are, their size, and the command that removes them.
# A program-only install, and an install whose clean-up stops, keep this install's backup.
#
#   scripts/stable-install.sh <new Hylla.app> <new hylla program> <log file, or ""> <release receipt> <expected team>
#   scripts/stable-install.sh --recover
#   scripts/stable-install.sh --clean-only [--offer-unmarked]
#
# --recover takes no other word. It finishes an install that stopped part way. When the swap did
# not finish, it puts the old app and program back. When the swap finished and the new app was not
# seen running, it only tries the reopen again: it restores nothing. It removes no backup.
# --clean-only is for a person. It does no install step at all (no quit, no backup, no swap): it
# only runs the clean-up below, and removes only on a typed yes. --offer-unmarked is valid only
# with --clean-only: it also offers older folders that carry no marker, as their own list under
# their own typed yes. With no folder of ours at all, --clean-only says so and removes nothing;
# --offer-unmarked then offers nothing either, since an unmarked folder is offered only when it is
# older than a kept backup.
#
# THE LOG. The third word names an install's log file. An empty word ("") puts the log at
# $HOME/Library/Logs/Hylla/stable-install/<install id>.log, where macOS apps keep their logs: outside
# the repository and the build volume, and kept through a restart. The install makes that folder
# with mode 700 when it is missing. Once an install holds the lock, and has found no unfinished
# install and its inputs in place, it removes, from that one folder only, the regular files named
# <install id>.log last written (their modification time) more than LOG_KEEP_DAYS days ago, and
# names each in its log. A run that stops before then removes no log. It never removes another
# file, a sub-folder, a link or what a link names, or anything outside that folder. Only the log
# folder itself is checked: when it is a link, or not a folder, the install stops with 2 before any
# step. The folders above it are not checked, so a link among them is followed. One line on the
# terminal (standard error, as every line for a person) says where the log is.
#
# HYLLA_STABLE_BACKUPS_DIR names the backups folder. Unset or empty means $HOME/HyllaBackups. When
# set it must be an absolute path to an existing real folder that is not a link; anything else is
# refused before any step.
#
# Exit codes: 0 done; 2 nothing done (bad input, backups folder, log folder or install id, or the
# process list cannot be read before the ask); 3 the app did not quit, came back, or was opened
# again before the swap; nothing swapped, old app opened again, but not at a give-up while the
# app's old process may still run; 4 backup failed, or a check of it could not be trusted, old app
# reopened; 5 the new parts could not be staged, nothing swapped, old app reopened; at each stop
# after the
# ask and before the swap that would end 2, 3, 4, 5 or 7, a reopen of the old app that fails ends
# with 8 instead, nothing swapped; 6 the swap failed and the
# old parts were put back, or an earlier install is unfinished (run --recover), or --recover could
# not finish, or the release is in place and its stage folders are not as recorded or could not
# be removed (look by hand); 7 another install or clean-up holds the lock (in an install: seen
# before the wait, or after the quit, when this run changes nothing and reopens the old app; 8 if
# that reopen fails); 8 the app was not seen running after the release was put in place (run
# --recover) or could not be reopened, or, with --clean-only, a removal failed part way; 9
# --clean-only: a check refused and nothing was removed; 64 usage. In an install the live check,
# the clean-up and the removal of its own backup never change the exit code: the install counts as
# done, and the log says so when the clean-up stopped with 8 or 9. An install writes the lines of
# its clean-up to the log only; --clean-only prints them. A live check that failed or did not run,
# a clean-up that stopped, and a backup of its own it could not remove, go to the log and to the
# terminal.
#
# CRASH KEEPER: an app swap pauses the per-user watcher before the quit. Only
# the watcher runs at login. A failed live check leaves it off and keeps the
# backup. Check the log and the running app before --recover: recovery verifies
# presence, not database integrity. A keeper setup error after publication is
# a warning, never a rollback or a reason to skip cleanup. A CLI-only install does not change the watcher.
#
# SAFETY RULES THIS SCRIPT KEEPS:
#   - It signals no process but one of its own: the live check arms an alarm in each sqlite3
#     child it starts, which stops that child when the checks' time runs out. The notice and
#     backup supervisors stop only their own unreaped children by exact pid. The app quits
#     itself when this script asks it to, or the person quits it; the session daemon is never
#     touched. No process's arguments are read. An unknown process state reads as "still
#     running".
#   - The app is the process Launch Services lists for its bundle (`lsappinfo`, read only). When
#     that read fails, or names a pid that is not a process of the app's file, the app is a process
#     of the app's file whose parent is launchd or is not found. When the read works and lists
#     nothing, no process is the app. A process's file is the program name `ps -o comm` reports,
#     which is its argv[0]. Other processes of that file (the `hylla` command through the link the app
#     installs, and the board servers it starts) are not the app.
#   - The quit is seen only when the app is not found as above AND each pid the app had when it was
#     asked to quit no longer runs the app's file (`ps -p`, read only): Launch Services may drop
#     the app while its process still closes its databases. A `ps -p` read that fails in any way
#     but "no such process" reads as "still running".
#   - The wait for a quit the app accepted ends after WAIT_LIMIT_S (ten minutes); a hand quit,
#     after HAND_QUIT_LIMIT_S.
#   - Nothing is swapped before every database is backed up and its copy passes an integrity
#     check and, when it has the text index `nodes_fts`, that index's own check.
#   - On any stop after the ask and before the swap (a give-up, an unknown state that does not
#     clear, an app seen again, any failed step) it changes nothing and opens the old app again
#     with `open -g`, which changes nothing for an app that runs, and its log says so. One
#     exception: a give-up while the app is not listed but its old pid may still run the app's
#     file opens nothing, so that no second app starts on the databases that process may still
#     close; the log says so. After a
#     short wait the log says whether the old app runs. When `open` fails, the install ends 8.
#   - The backup never copies a per-launch secret or a dead handle: the control token and the
#     sockets are left out. It does copy `remote-link.json` (the key the paired phones use),
#     because a restore without it would unpair every phone; the backup folder is readable by
#     the person alone.
#   - Each part an install replaces (the app, the program, or both) is held in its stage folder,
#     .hylla-update-<install id>/old beside the app and .hylla-cli-update-<install id>/old beside
#     the program, until the new app is seen running. The receipt of the release before it is held
#     the same way, in .hylla-update-<install id>/old in the state folder. Only then are they
#     removed. A swap that fails part way puts them back. When the swap finished and the app was
#     not seen running, they stay held, the log names each held path, --recover restores nothing,
#     and only a person can put them back, by hand: the old receipt with them.
#   - The app must be seen not running after the backup and again after the new parts are staged,
#     just before the swap. An app seen then stops the install with 3, nothing swapped.
#   - No backup is removed before the swap passed and the app is seen running. An install that
#     started a new app removes nothing before the live databases pass their checks. A program-only
#     install starts no new app and checks no live database: it keeps its own checked backup and
#     removes only older folders. An older folder goes only after this install's backup, read again
#     from disk, passes every check. This install's backup goes last, and only after a passed live
#     check. So at every moment either a checked backup exists or the live databases have passed
#     their checks.
#   - A backup whose install's live check proved damage in a database is held: a file beside its
#     marker says so and names the failed check. No install removes a held folder. Only
#     --clean-only offers it, in a list of its own under its own typed yes, and its line says it
#     is held and why.
#   - The live check only reads. It opens each live database read-only, never immutable or
#     nolock. It never checkpoints, vacuums or sets the journal mode, never
#     connects to the app's socket, and sends no signal but the alarm it arms in its own sqlite3
#     child. In WAL mode a reader never holds back a writer. A database in another journal mode is
#     read all the same: there each query holds a shared lock while it runs, and a writer's commit
#     waits for it. Each query is one statement in its own sqlite3, so the lock is never held
#     across queries.
#
# LIVE CHECK. It runs after a passed swap that started a new app. A program-only install starts no
# new app, so no new code has opened the data: it checks nothing, keeps this install's backup and
# says so, and removes only the older folders. The check:
#   - Waits, at most LIVE_SETTLE_LIMIT_S, for the new app to finish opening its databases. The app
#     opens and migrates all four before it binds a new control socket in the data folder
#     (app/src-tauri/src/lib.rs: hylla::init_state, then update_now::install). So the check waits
#     for a socket there that is not the one seen just before the swap. A new or changed refusal
#     file there (APP_REFUSAL_NAMES) means the launch was refused.
#   - Needs one running app process, started after the swap, that runs the new app's program and
#     holds each of the four live files open (lsof, by device and inode). The process list and the
#     clock count whole seconds, so the install opens the new app only once the clock reads two
#     seconds past the moment just before the swap (three seconds of waiting at most).
#   - Then checks each database, with one time limit for all queries (LIVE_CHECK_LIMIT_S): the file
#     and its -wal and -shm files are regular files, not links; its journal mode can be read (a
#     mode that is not wal is a note in the log, not a fail); its schema
#     version (PRAGMA user_version) is not lower than the backup copy's; PRAGMA integrity_check
#     says ok; PRAGMA foreign_key_check reports nothing; and every table of the copy is there with
#     no fewer rows. The tables come from the copy itself. LIVE_SHRINK_ANY names the tables that
#     shrink by design; LIVE_SHRINK_ON_MIGRATION names those a migration step deletes from, which
#     may shrink only when the schema version rose. A table of the copy that is gone from the live
#     file passes only when the schema version rose and one of the two lists names it, or when
#     the settings migration through version 82 drops one of its three empty command tables.
#   - Needs the same app process running, and no new or changed refusal file, after the checks
#     and again just before this install's backup is removed.
# A check that fails, cannot run or times out removes nothing more: not this install's backup,
# and no older folder not yet removed. One line in the log and on the terminal names the database
# (or "app"), the check and the kept backup folder. The check proved damage in a database when
# journal, schema, integrity, foreign keys or rows read a whole answer from the live file that
# fails or is not what a database gives (an empty journal mode, a schema version that is not a
# number, counts that are not one per table, a count that cannot be read), or when a query on the live file (in any of
# these checks, or the first one, open) made sqlite3 run to its end and exit with an error while
# the file still opens for reading. Two fails of a whole answer prove nothing, and so hold
# nothing: foreign key rows the backup copy reports too, row for row (an old orphan row; only a
# row the copy does not report proves damage); and a table with
# fewer rows than the copy that the shrink lists do not let shrink (a person may delete a card
# between the backup and the check). A table of the copy that is gone from the live file proves
# damage unless the shrink lists or the settings migration above let it go. The same answer from the backup copy proves nothing. A
# damaged file often makes sqlite3 answer so ("database disk image is malformed") rather than with
# a whole answer, and the backup may then be the only good copy. Which exits count is said at
# live_query; sqlite's error text is never read to decide. On proven damage the install writes the
# held file (HELD_NAME) into its backup, with that line, so no later install removes it, and a
# BACKUP HELD line on the terminal names the folder, why, and the command that removes it. When
# the held file cannot be written, the terminal says so, and the install holds the backup by a
# hard link of its marker at the held name, or else by a new name for the folder (HELD_PREFIX
# before its own) that no run reads as its own, so only a person removes it; the BACKUP HELD line
# names the folder where it now is. Only when neither can be made does a BACKUP NOT HELD line say
# that the next passed install may remove it. A result that could not
# judge holds nothing: an app-level check, a live file that is a link or not a regular file, a
# query stopped by the time limit or by another signal, sqlite3 that cannot run, a failed query on
# the backup copy (it says nothing about the live file), and "cannot judge". A second line then
# says BACKUP NOT HELD, and the next passed install removes that backup as an older folder.
#
# ONE BACKUP. Each install makes one random install id and one folder, stable-<stamp>: the checked
# database copies and the other files of the data folder. Before any copy it writes a marker into
# the folder: format, kind, stamp, install id, a partner name and the database copies it makes.
# The partner line is the fixed name prev-<stamp>. It keeps the marker format one format; an
# install makes no folder of that name. A held file (HELD_NAME) beside the marker means the
# install's live check proved damage; it names the failed check, and a folder counts as held by the
# file's name alone, or by its temporary name (HELD_NAME.tmp), so a run killed between the write
# and the rename still leaves the folder held. A separate completion file is renamed into place
# only when every database copy passed its checks. A folder with a valid marker is this script's
# own; with a completion file of the same install id it is complete. Complete covers the databases
# only: the other files copied beside them (`remote-link.json` among them) are not checked again.
# The marker kind old-app (with the sizes of the app's program and of the command-line program)
# is read too. A prev-<stamp> folder that carries it is a copy of an old app, no way back; the
# clean-up removes it when it is not newer than the kept backup.
#
# The clean-up keeps one backup while it runs: in an install this install's, which the install
# removes after it (LIVE CHECK above); in --clean-only the newest complete one, which stays. It
# first looks for removable markers in install mode. Without any, it lists names and reasons
# only. Otherwise (and always in --clean-only) it checks the backup again (a real folder with
# nothing on another device; our own, complete, of the kept install id; its marker lists exactly the databases an install copies; every database copy passes
# its integrity check, holds a table and, when it has the text index `nodes_fts`, passes that
# index's own check), lists everything in the backups folder with its size, and removes:
#   - older backups of its own, complete or not (a valid marker and no completion file: an install
#     began it and did not finish it; each such line says incomplete);
#   - old-app folders of its own that are not newer than the kept backup.
# An install removes these by itself. --clean-only removes them only when the person types exactly
# "yes" on a terminal. Just before removing, it checks the backups folder, the kept backup and
# every listed object again and removes nothing if anything differs. Folders without a marker are
# never removed by an install: they are offered only with --clean-only --offer-unmarked, under
# their own yes. A held folder of ours is never removed by an install: its line says "held: its
# install's live check failed" and why. --clean-only offers the held folders in a list of their own,
# each with why it is held, under their own typed yes: the yes for the other folders of ours never
# removes a held one, and the yes for the held ones never removes another.
# Nothing else is ever removed, by an install or by --clean-only: not the kept backup (but this
# install's own, after the clean-up, as LIVE CHECK says), not a link,
# not a folder with a bad or partial marker, not a folder newer than the kept backup (an
# unfinished one may be an install still at work), not a folder that holds an entry on another
# device, not anything else in the backups folder.
#
# KNOWN LIMITS: other `hylla` programs (the session daemon, `hylla serve`) keep running the old
# code through the swap. So do the programs started through the bundle's own file (the `hylla`
# link the app installs, and an agent's board server started through it): the swap goes ahead
# under them, the log counts them once the app has quit, and nothing signals them. A write they
# make after a database's copy is not in the backup. A `storage.db_path` setting that moves a
# database out of the data folder is not followed.
#   - When Launch Services cannot be read and a board server's starter has died, that server has
#     launchd as its parent and reads as the app. The install then waits until WAIT_LIMIT_S, gives
#     up with 3 and opens the old app again.
#   - A pid the app had at the ask that a new process of the app's file takes before the quit is
#     seen reads as the app still running, until the give-up.
#   - The marker is a provenance convention inside a folder we trust; it does not protect against
#     deliberate forgery by the same user.
#   - A same-user process that ignores the lock can still swap a folder between the last check and
#     its removal.
#   - "Unchanged since the list" means: the same entries, each with the same type, size, inode and
#     times of change. It does not compare the bytes of the files.
#   - The text index check covers `nodes_fts` only. A copy without it (another board format, or
#     not a board) is not checked: the install's log says so for each copy, and the clean-up says
#     so on the line under the kept backup. The vector index is not checked. The check trusts the
#     sqlite3 first on PATH to compare the index with its rows; this script does not prove that
#     of it (its tests do, for the sqlite3 they run with).
#   - With candidates, an install checks its backup three times: at creation, before listing
#     sizes and before the first removal. Each time hashes every copy that has a text index twice. The
#     cost on a large board is not measured. Nor is the cost of the live check, which reads every
#     page of each live database and counts every table. While it reads, the write-ahead log cannot
#     start again from its beginning, so it grows by what the programs write meanwhile.
#   - Once this install's backup is gone, nothing holds the data from before the install. The
#     session daemon and `hylla serve` still run the old code and write into the migrated files;
#     nothing here checks what they write. A migration that runs later (on first use, or in the
#     daemon) is not seen: the check passes on what the new app did at its start.
#   - The script cannot learn the schema version the new build expects without new product code:
#     the versions are Rust constants, one of them a chain of steps, and work.db's depends on its
#     format. So it checks only "not lower than the copy".
#   - The checks catch a broken file, broken links between rows, a lower version and lost rows.
#     They do not catch wrong values or rows swapped one for one. The live text index and vector
#     index are not checked.
#   - A database the app does not hold open (one a `storage.db_path` moved, or one a build stops
#     holding) keeps the backup on every install, as does a table name outside [A-Za-z0-9_].
#   - The process list and the clock count whole seconds. An app the person opens in the wait
#     before the new app is opened, or a clock that does not move, reads as started before the
#     swap, and the backup is kept.
#   - The shrink lists name a table, not a database and a table: a listed name may shrink in every
#     database that holds a table of that name.
#   - The app binds its control socket only when settings.db declares terminal-session bounds
#     (update_io in app/src-tauri/src/lib.rs). Without them it binds none, so the install waits
#     LIVE_SETTLE_LIMIT_S and keeps its backup.
#   - The lock is a folder. A run that is killed leaves it behind, and the next run refuses and
#     names the one command that clears it. The script never clears a lock it did not make.
#   - A run that is killed while it removes a folder can leave a rest of it without its marker.
#     That rest reads as unmarked, or as invalid when its completion file is still there. No
#     install removes it. --clean-only --offer-unmarked offers an unmarked rest; an invalid one
#     goes only by hand. The kept backup is not touched by this.
#   - When the clean-up of an install stops (8 or 9 in its log), the older folders and this
#     install's backup stay until the next passed install. When a live check fails, the older
#     folders not yet removed stay until the next passed install. When it proved damage, this
#     install's backup is held: it stays until a person removes it with --clean-only. Held folders
#     add up, one of the size of the data for each install whose live check proves damage. A
#     failure that could not judge leaves its backup unheld, so the next passed install removes it.
#     A query on a live file that sqlite3 ends with an error holds the backup whatever the error
#     was. So a live file that is busy past the five-second busy timeout ("database is locked")
#     holds it too, as does a sqlite3 first on PATH that is not sqlite and exits with an error, and
#     a failure of the line tagging around sqlite3 (pipefail reports its status). Such a hold may be
#     wrong, on the safe side: a person removes it with --clean-only. A held file that could not be
#     written holds its backup by a link or a new name (LIVE CHECK above). A backup for which none
#     of the three could be written (a folder that takes no new name in a backups folder that takes
#     none either) is not held, so the next passed install removes it as an older folder.
#     The backups of --recover, and of any install that does not end 0 after its backup folder
#     was made, stay until the next passed install: no clean-up runs then.
#   - A run killed while it removes this install's backup leaves a rest of it. The completion file
#     goes first and the marker last, so the rest reads as an incomplete folder of ours, which the
#     next passed install removes after its own checks. Killed between the marker and the empty
#     folder, it leaves an empty folder without a marker, which reads as unmarked.
#   - A process of the app's file that Launch Services has not listed yet (an app in the first
#     moments of its start) is not the app while Launch Services can be read.
#   - An app opened between the last look before the swap and the move of its bundle is not seen.
#     Its old process then counts as the new app running, and the held old parts are removed. That
#     window is a few commands long. The live check does not take that process for the new app: it
#     does not run the new app's program, so every backup stays.
set -uo pipefail

INSTALL_SCRIPTS="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 2
. "$INSTALL_SCRIPTS/stable-release-receipt.sh" || exit 2

# Decode the caller's receipt as data, never as shell assignments. Print only validated words.
receipt_parts() {
  # This flat wire format uses literal ASCII keys and strings. Check tokens before
  # decoding: generic object decoders collapse duplicate names and can coerce numbers.
  /usr/bin/perl -e '
    use strict; use warnings;
    my $mode = shift; my $n=read(STDIN,my $s,4097); defined($n) && $n<=4096 or die "receipt too large\n";
    my @src = $mode eq "installed" ? qw(hylla_source_commit mac_source_commit) : qw(source_commit);
    my @hash = qw(hylla_sha256 mac_program_sha256 mac_bundle_sha256);
    my %type=(format=>qr/1/,ios_build_number=>qr/"[0-9]+"/, (map { $_=>qr/"[0-9a-f]{40}"/ } @src), (map { $_=>qr/"[0-9a-f]{64}"/ } @hash));
    my %v; my $ws=qr/[ \t\r\n]*/;
    $s =~ /\A$ws\{$ws/gc or die "invalid receipt object\n";
    while (1) {
      $s =~ /\G"([a-z0-9_]+)"$ws:$ws/gc or die "invalid receipt key\n";
      my $k=$1; exists $type{$k} && !exists $v{$k} or die "unknown or duplicate receipt key\n";
      $s =~ /\G($type{$k})$ws/gc or die "invalid receipt value\n";
      ($v{$k}=$1) =~ s/"//g;
      last if $s =~ /\G\}$ws\z/gc;
      $s =~ /\G,$ws/gc or die "invalid receipt delimiter\n";
    }
    keys(%v)==keys(%type) or die "missing receipt field\n";
    print join(" ", @v{@src}, ($mode eq "installed" ? () : $v{ios_build_number}), @v{@hash}), "\n";
  ' "${2:-incoming}" < "$1"
}

verify_team() { /bin/bash "$INSTALL_SCRIPTS/sign-stable.sh" --check "$@"; }

verify_incoming() {
  local received actual source ios cli_sha mac_sha bundle_sha
  verify_team "$release_team" "$3" "$2" || return 1
  received=$(receipt_parts "$1") || return 1
  read -r source ios cli_sha mac_sha bundle_sha <<< "$received"
  actual=$(release_receipt "$source" "$2" "$3" "$ios" | receipt_parts /dev/stdin) || return 1
  test "$received" = "$actual" || { printf '%s\n' 'release artifacts do not match receipt' >&2; return 1; }
}

APP=/Applications/Hylla.app
APP_BIN="$APP/Contents/MacOS/Hylla"
CLI="$HOME/.cargo/bin/hylla"
DATA="$HOME/Library/Application Support/io.hylla.app"
# How long to wait for a quit the app accepted, and for a hand quit when the ask could not be
# made, before giving up with nothing changed and opening the old app again.
WAIT_LIMIT_S=600
HAND_QUIT_LIMIT_S=14400
# How long the ask may last while the app waits for the person to save; the app stays open then.
ASK_LIMIT_S=14400
# The four databases the app keeps (crates/hylla-config/src/data_dir.rs). All must be there: a
# backup of fewer is not a backup.
DBS="hylla.db settings.db audit.db work.db"
BACKUP_CP=/bin/cp
NOTICE=/usr/bin/osascript
# The live check (LIVE CHECK above). Seconds to wait for the new app to finish opening its
# databases, and for all the queries of the check together.
LIVE_SETTLE_LIMIT_S=600
LIVE_CHECK_LIMIT_S=1800
# What the new app writes in the data folder: its control socket, bound once its databases are
# open (SOCKET_FILE in app/src-tauri/src/update_now.rs), and the files a refused launch writes
# (the *_REFUSAL_FILE names in app/src-tauri/src/lib.rs).
APP_SOCKET_NAME=app-control.sock
APP_REFUSAL_NAMES="startup-refusal.txt desktop-settings-refusal.txt instance-refusal.txt log-refusal.txt"
# Tables whose rows the running programs delete by design, so they may hold fewer rows than the
# copy: the embedding queue and its pass guard (drained), enrichment leases (released), embeddings
# and their coverage (made again when nodes change), the addressed-versions cache, the ingest
# checkpoints, due summaries and snapshots (pruned by ingest), and the audit's run and call rows
# (its retention clean-up). The tests check that a CREATE TABLE in the crates makes each.
LIVE_SHRINK_ANY="board_embed_queue board_embed_pass enrichment_claims node_embeddings work_embedding_coverage work_addressed_versions ingest_checkpoints summary_replacements_due snapshots snapshot_versions runs tool_calls contributions workflow_audits model_calls model_call_bodies"
# Tables a migration step deletes rows from (crates/hylla-settings/src/migrate.rs). They may hold
# fewer rows only when the live schema version is higher than the copy's.
LIVE_SHRINK_ON_MIGRATION="settings agent_routes unit_kind_rules unit_language_rules lsp_servers"

# THE LOG above: the folder under HOME for the logs an empty log word asks for, and how many days
# an old log of that folder is kept.
LOG_SUBDIR=Library/Logs/Hylla/stable-install
LOG_KEEP_DAYS=30

MARKER_NAME=.hylla-install-marker
COMPLETE_NAME=.hylla-install-complete
# Beside the marker of a backup whose install's live check proved damage in a database (LIVE
# CHECK above): that backup may hold the only copy of the data from before the damage, so no
# install removes it.
HELD_NAME=.hylla-install-held
HELD_FORMAT=hylla-stable-install-held-1
# The name a held backup takes, before its own, when not even a link can be made in it.
HELD_PREFIX=held-
# The command a person runs to remove a held folder, as the terminal names it.
CLEAN_CMD='scripts/stable-install.sh --clean-only'
LOCK_NAME=.hylla-stable-install.lock
MARKER_FORMAT=hylla-stable-install-marker-1
COMPLETE_FORMAT=hylla-stable-install-complete-1
# A marker is a few hundred bytes; a larger file is not one.
MARKER_MAX_BYTES=1024
STAMP_RE='^[0-9]{8}T[0-9]{6}Z$'
FOLDER_RE='^(stable|prev)-([0-9]{8}T[0-9]{6}Z)$'
ID_RE='^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$'
COPIES_RE='^[A-Za-z0-9_][A-Za-z0-9._-]*(,[A-Za-z0-9_][A-Za-z0-9._-]*)*$'
BYTES_RE='^[1-9][0-9]{0,17}$'
LINE_RE='^([a-z_]+)=(.*)$'

LOG=
WHY=
OWN_B_ID=''
# Said in an install's clean-up when the live check passed before it.
INSTALL_REASON=''
LIVE_SOCKET_BEFORE='' LIVE_REFUSAL_BEFORE='' LIVE_PUBLISH_S=''
LOCK_PATH=
LOCK_MINE=0
# The pids of the app when it was asked to quit, read by old_app_pid_runs.
APP_PIDS=''
# Set by kv_read through printf -v.
KV_format='' KV_kind='' KV_stamp='' KV_install_id='' KV_partner='' KV_copies='' KV_SEEN=''
KV_app_bin_bytes='' KV_cli_bytes=''

say() { printf '%s %s\n' "$(date -u +%H:%M:%SZ)" "$*" >> "$LOG"; }

# Says a line of the clean-up: to the log in an install, where no person reads the output and a
# closed output must not stop the run; to the person otherwise.
tell() {
  if test -n "$LOG"; then say "$*"; else printf '%s\n' "$*"; fi
}

# Use the newest recorded quit-to-reopen interval, not total time (which includes
# live checks), and skip program-only installs. No history means no estimate.
last_closed_minutes() {
  /usr/bin/perl -MFcntl=O_RDONLY,O_NOFOLLOW -e '
    chdir shift or exit;
    my ($latest, $seconds) = (0, 0);
    for my $name (glob "*.log") {
      next unless $name =~ /\A[0-9a-fA-F-]{36}\.log\z/ && -f $name && ! -l $name;
      next unless (stat _)[9] > $latest;
      sysopen(my $f, $name, O_RDONLY|O_NOFOLLOW) or next;
      seek($f, -2048, 2) or seek($f, 0, 0);
      while (<$f>) {
        next unless / STAGE SECONDS: .* closed=([1-9][0-9]{0,8}) total=/;
        ($latest, $seconds) = ((stat $f)[9], $1);
      }
    }
    print int(($seconds + 59)/60) if $seconds;
  ' "$LOG_DIR" 2>/dev/null
}

# The installer only closes the pipe. The background reader owns the alert
# until waitpid, so even a dismissed alert cannot result in a reused pid being
# signalled. Neither the reader nor its child may hold the install lock.
start_notice() {
  local minutes message='Hylla is updating. It opens again by itself. Please do not open it.'
  minutes=$(last_closed_minutes)
  if test -n "$minutes"; then
    message+=" The last update took $minutes minute"
    test "$minutes" = 1 || message+=s
    message+=' to reopen Hylla.'
  fi
  exec 8> >(
    exec 9<&-
    /usr/bin/perl -MPOSIX=WNOHANG -e '
    my $pid = fork(); defined $pid or exit 1;
    if (!$pid) { open STDIN, "<", "/dev/null" or exit 1; exec @ARGV or exit 1; }
    while (1) {
      if (waitpid($pid, WNOHANG)) { exit($? ? 1 : 0); }
      my $in = ""; vec($in,0,1) = 1;
      if (select($in,undef,undef,0.25) > 0) {
        kill "TERM", $pid; waitpid($pid,0); exit;
      }
    }
  ' "$NOTICE" -e 'on run argv' -e 'display alert (item 1 of argv)' -e 'end run' "$message" >/dev/null 2>&1 ||
      say 'NOTE: could not show the update notice'
  )
}

stop_notice() {
  local message='The update stopped. Hylla could not be confirmed open.'
  if test "$INSTALL_STAGE" = reopen; then
    message='The update is installed, but Hylla could not be opened.'
    if test "${reopen_rc:-}" = 6; then message='The update is installed. Please check the install log.'; fi
  elif test "$OLD_OPEN" = 1; then
    message='The update did not go through; Hylla is open again as it was.'
  fi
  if test -n "$UNKNOWN_AT"; then message+=" At $UNKNOWN_AT the installer could not tell whether the app is open."; fi
  say "STOPPED: $INSTALL_STAGE${SEEN_AT:+; seen at $SEEN_AT}${UNKNOWN_AT:+; state unknown at $UNKNOWN_AT}"
  finish_notice "$message${SEEN_AT:+ Seen at $SEEN_AT.}"
}

finish_notice() {
  trap lock_release EXIT
  exec 8>&-
  "$NOTICE" -e 'on run argv' -e 'display alert (item 1 of argv) giving up after 60' -e 'end run' "$1" </dev/null >/dev/null 2>&1 9<&- &
}

# The running processes as "pid elapsed-time program" lines. LC_ALL=C keeps the time's form. The
# program is what `ps -o comm` reports: the process's argv[0].
app_proc_lines() { LC_ALL=C ps -axo pid=,etime=,comm=; }

# The running processes as "pid parent-pid" lines. The app's file also runs as programs that are
# not the app and do not end when it quits: the `hylla` command through its link, and an agent's
# board server and gate that command starts. Each of those is a child of the program that started
# it; the app, opened through Launch Services, is a child of launchd (pid 1). A process whose parent
# is not found in this list counts as the app. No process's
# arguments are read: they may hold secrets.
app_proc_parents() { LC_ALL=C ps -axo pid=,ppid=; }

# Launch Services, read only: this script runs only its `find` and `info`.
lsappinfo_read() { /usr/bin/lsappinfo "$@" 2>/dev/null; }

# Prints the pid of each process Launch Services lists for the app's bundle, one a line, or
# nothing when it lists none. Fails when the answer cannot be trusted: it does not list
# loginwindow (no session to read), or a line is not of the form it gives.
app_ls_pids() {
  local found asn info pid
  found="$(lsappinfo_read find bundleid=com.apple.loginwindow)" &&
    [[ $found =~ ^ASN:0x[0-9a-f]+-0x[0-9a-f]+ ]] || return 1
  found="$(lsappinfo_read -nonames find "bundlepath=$APP")" || return 1
  for asn in $found; do
    [[ $asn =~ ^ASN:0x[0-9a-f]+-0x[0-9a-f]+:$ ]] || return 1
    info="$(lsappinfo_read -nonames info -only pid "$asn")" || return 1
    [[ $info =~ (^|[[:space:]])pid\ =\ ([0-9]+)([[:space:]]|$) ]] || return 1
    pid=${BASH_REMATCH[2]}
    [[ ${info#*pid = } != *'pid = '* ]] || return 1
    printf '%s\n' "$pid"
  done
}

# Prints "pid elapsed-time" for each running process of the app's file that is the app. The app is
# each process Launch Services lists for the bundle, when that read works and each pid it names
# runs the app's file. Otherwise a process of the app's file is left out only when its parent is
# known and is not launchd; one whose parent is not found counts as the app. Fails when either
# process list cannot be read.
app_lines() {
  local procs parents='' listed pid et prog p pp other out='' line
  procs="$(app_proc_lines)" && test -n "$procs" || return 1
  if listed="$(app_ls_pids)"; then
    for p in $listed; do
      line=''
      while read -r pid et prog; do
        if test "$pid" = "$p" && test "$prog" = "$APP_BIN"; then line="$pid $et"; break; fi
      done <<< "$procs"
      test -n "$line" || { out=untrusted; break; }
      out+="$line$NL"
    done
    if test "$out" != untrusted; then printf '%s' "$out"; return 0; fi
  fi
  while read -r pid et prog; do
    test "$prog" = "$APP_BIN" || continue
    if test -z "$parents"; then parents="$(app_proc_parents)" && test -n "$parents" || return 1; fi
    other=0
    while read -r p pp; do
      test "$p" = "$pid" || continue
      if [[ $pp =~ ^[0-9]+$ ]] && test "$pp" != 1; then other=1; fi
      break
    done <<< "$parents"
    test "$other" = 1 || printf '%s %s\n' "$pid" "$et"
  done <<< "$procs"
}

# Writes in the log how many processes still run the app's file once the app has quit. It never
# signals them: they keep the old code until they start again, as every `hylla serve` does.
old_bundle_count() {
  local procs pid et prog n=0
  procs="$(app_proc_lines)" || return 0
  while read -r pid et prog; do
    if test "$prog" = "$APP_BIN"; then n=$((n + 1)); fi
  done <<< "$procs"
  test "$n" = 0 || say "$n programs still run from the old bundle; they keep the old code until they start again"
}

# Prints "pid program" for the one process with this pid, read with `ps -p` (no signal, no
# arguments). When no process has the pid, `ps -p` ends 1 and prints nothing.
app_pid_line() { LC_ALL=C ps -p "$1" -o pid=,comm= 2>&1; }

# True while a pid the app had when it was asked to quit (APP_PIDS) still runs the app's file, or
# when that cannot be read: an unknown state must never read as "quit". Launch Services may drop
# the app a moment before its process ends, while it still closes its databases.
old_app_pid_runs() {
  local p out rc pid prog
  for p in $APP_PIDS; do
    rc=0
    out="$(app_pid_line "$p")" || rc=$?
    if test "$rc" != 0; then
      test -z "$out" || return 0
      continue
    fi
    read -r pid prog <<< "$out"
    test "$pid" = "$p" || return 0
    test "$prog" != "$APP_BIN" || return 0
  done
  return 1
}

# True when the app is running; 2 when a process list cannot be read: an unknown state must never
# read as "quit".
app_state() {
  local out
  out="$(app_lines)" || return 2
  test -n "$out"
}
# Unknown prevents moving a possibly running bundle, but is not proof of a successful reopen.
app_runs() { app_state; test "$?" != 1; }
# The quit is seen only when the app is not listed and the pid it had at the ask no longer runs.
app_or_its_pid_runs() {
  app_state
  APP_STATUS=$?
  test "$APP_STATUS" != 1 || old_app_pid_runs
}
app_observed() { app_state; }

# The request is advisory: only observation of the installed app's exit permits a swap.
# Never write the launch token or an untrusted reply to the log.
ask_app() {
  set +x
  local token=''
  local sock="$DATA/app-control.sock" key="$DATA/app-control.token"
  test ! -L "$sock" && test -S "$sock" && test ! -L "$key" && test -f "$key" || return 1
  { IFS= read -r token < "$key"; } 2>/dev/null || :
  [[ $token =~ ^[0-9a-f]{64}$ ]] || return 1
  say 'Asking the app to save and quit for the update'
  # The foreground reader owns the socket. Its exit closes the connection before
  # the shell enters the hand-quit fallback, even when the peer never closes.
  builtin printf '{"action":"update_now","token":"%s","requester":"orch install","notice_ms":10000}\n' "$token" |
    (cd -- "$DATA" && exec /usr/bin/perl -MIO::Socket::UNIX -MTime::HiRes=alarm,clock_gettime,CLOCK_MONOTONIC -e '
      local $SIG{ALRM} = sub { exit 1 };
      my $end = clock_gettime(CLOCK_MONOTONIC) + shift;
      sub arm { my $left = $end - clock_gettime(CLOCK_MONOTONIC); exit 1 if $left <= 0; alarm($left < 30 ? $left : 30); }
      arm();
      my $s = IO::Socket::UNIX->new(Type => SOCK_STREAM, Peer => "app-control.sock") or exit 1;
      my $request = <STDIN>; defined $request && print {$s} $request or exit 1;
      while (defined(my $line = <$s>)) {
        exit 1 unless $line =~ /\n\z/;
        if ($line =~ /\A\{"waiting":/) { arm(); next; }
        exit($line =~ /\A\{"ok":true,"pid":/ ? 0 : 1);
      }
      exit 1;
    ' "$ASK_LIMIT_S") 2>/dev/null
}

present() { test -e "$1" || test -L "$1"; }

# log_place <log word>: sets LOG_DIR, and LOG (absolute, because the clean-up later works from
# inside the backups folder). An empty word means LOG_DIR/<install id>.log, so INSTALL_ID must be
# set. Refuses, with WHY, a log folder that is a link or not a folder, because log_sweep removes
# files in it.
log_place() {
  case "${HOME:-}" in
    /*) ;;
    *) WHY="HOME is not an absolute path"; return 1 ;;
  esac
  LOG_DIR="$HOME/$LOG_SUBDIR"
  if test -z "$1" && ! present "$LOG_DIR"; then
    mkdir -p -- "${LOG_DIR%/*}" && { mkdir -m 700 -- "$LOG_DIR" 2>/dev/null || present "$LOG_DIR"; } ||
      { WHY="cannot make the log folder $LOG_DIR"; return 1; }
  fi
  if test -L "$LOG_DIR"; then WHY="the log folder $LOG_DIR is a link"; return 1; fi
  if present "$LOG_DIR" && ! test -d "$LOG_DIR"; then WHY="the log folder $LOG_DIR is not a folder"; return 1; fi
  case "$1" in
    '') LOG="$LOG_DIR/$INSTALL_ID.log" ;;
    /*) LOG="$1" ;;
    *) LOG="$PWD/$1" ;;
  esac
}

# Removes from LOG_DIR the regular files named <install id>.log last written (their modification
# time) more than LOG_KEEP_DAYS days ago, and says each in the log. Perl lstats LOG_DIR, opens it,
# and goes on only when the open folder is the one lstat saw (same device and inode); then it works
# inside the open folder by relative names, so a folder swapped for a link after that check is not
# followed. lstat never follows a link, and a folder or a link is no regular file, so neither goes.
# The folders above LOG_DIR are not checked.
log_sweep() {
  local gone rc=0 n
  test -d "$LOG_DIR" && ! test -L "$LOG_DIR" || return 0
  gone=$(/usr/bin/perl -e '
    use strict; use warnings;
    my ($dir, $days) = @ARGV;
    my @l = lstat($dir) or exit 3;
    -d _ or exit 3;
    opendir(my $d, $dir) or exit 3;
    my @h = stat($d) or exit 3;
    $h[0] == $l[0] && $h[1] == $l[1] or exit 3;
    chdir($d) or exit 3;
    my $cut = time - $days * 86400; my $rc = 0;
    for my $n (readdir $d) {
      next unless $n =~ /\A[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}\.log\z/;
      my @st = lstat($n) or next;
      -f _ && $st[9] < $cut or next;
      if (unlink $n) { print "$n\n" } else { $rc = 1 }
    }
    exit $rc;
  ' "$LOG_DIR" "$LOG_KEEP_DAYS") || rc=$?
  while IFS= read -r n; do test -n "$n" && say "Removed an old log: $n"; done <<< "$gone"
  test "$rc" = 0 || say "Could not remove every old log in $LOG_DIR (perl exit $rc)"
  return "$rc"
}

# Sets BACKUPS (as given) and BACKUPS_REAL (resolved). Only an install makes the default folder
# when it is missing; a set variable must already name a real folder.
backups_dir_resolve() {
  local given="${HYLLA_STABLE_BACKUPS_DIR:-}"
  if test -n "$given"; then
    case "$given" in
      /*) ;;
      *) WHY="HYLLA_STABLE_BACKUPS_DIR is not an absolute path: $given"; return 1 ;;
    esac
    BACKUPS="$given"
  else
    case "${HOME:-}" in
      /*) ;;
      *) WHY="HOME is not an absolute path"; return 1 ;;
    esac
    BACKUPS="$HOME/HyllaBackups"
    if test "$1" = install && ! present "$BACKUPS"; then
      mkdir -p -- "$BACKUPS" || { WHY="cannot make the backups folder $BACKUPS"; return 1; }
    fi
  fi
  # A trailing slash would make the link test below follow a link.
  case "$BACKUPS" in
    */ | *//* | */./* | */../* | */. | */..)
      WHY="the backups folder path has a trailing slash or a . or .. part: $BACKUPS"; return 1 ;;
  esac
  if test -L "$BACKUPS"; then
    WHY="the backups folder $BACKUPS is a link, which this script does not follow; this run changed nothing"
    return 1
  fi
  if ! test -d "$BACKUPS"; then
    WHY="the backups folder is missing or not a folder: $BACKUPS"; return 1
  fi
  BACKUPS_REAL="$(cd -P -- "$BACKUPS" && pwd -P)" || { WHY="cannot resolve $BACKUPS"; return 1; }
  BACKUPS_DEV="$(stat -f %d -- "$BACKUPS_REAL")" || { WHY="cannot read the device of $BACKUPS_REAL"; return 1; }
}

# One install or clean-up at a time. The trap removes only a lock this run made.
lock_take() {
  LOCK_PATH="$BACKUPS_REAL/$LOCK_NAME"
  # Both live paths belong to the same installation. Its state directory lives
  # beside the CLI, not in a selectable backup destination. Never remove it.
  STATE="${CLI%/*}/.hylla-stable-install"
  if ! mkdir -m 700 -- "$STATE" 2>/dev/null; then
    test -d "$STATE" && ! test -L "$STATE" && test -O "$STATE" && test "$(stat -f %Lp -- "$STATE")" = 700 || { WHY='untrusted installation state directory'; return 1; }
  fi
  if present "$LOCK_PATH"; then lock_held_why; return 1; fi
  exec 9< "$STATE" || { WHY='cannot open installation state directory'; return 1; }
  if ! /usr/bin/perl -MFcntl=:flock -e 'open my $d,"<&=9" or exit 1; my @fd=stat($d); my @p=lstat($ARGV[0]); -d _ && @fd && $fd[0]==$p[0] && $fd[1]==$p[1] && flock($d,LOCK_EX|LOCK_NB) or exit 1' "$STATE"; then
    exec 9<&-; WHY='backup directory is locked or its ownership cannot be verified'; return 1
  fi
  if present "$LOCK_PATH"; then exec 9<&-; lock_held_why; return 1; fi
  LOCK_MINE=1; trap lock_release EXIT; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM
}

# Sets WHY for a lock that is there and is not this run's.
lock_held_why() {
  WHY="another install or clean-up holds the lock $LOCK_PATH; this run did not make it and will not clear it. If no install or clean-up runs, clear it with: rmdir $(printf '%q' "$LOCK_PATH")"
}

# launchd owns only this watcher, never the GUI or the terminal daemon.
keeper_ctl() { /bin/launchctl "$@"; }
keeper_plist() {
  cat <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>Label</key><string>app.hylla.keeper</string>
  <key>ProgramArguments</key><array>
    <string>/Applications/Hylla.app/Contents/MacOS/hylla-sessions</string>
    <string>--app-keeper</string>
  </array>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>60</integer>
</dict></plist>
PLIST
}

keeper_owned() {
  if test -f "$1" && test ! -L "$1" && test -O "$1" &&
     test "$(/usr/bin/plutil -extract Label raw -o - "$1" 2>/dev/null)" = app.hylla.keeper &&
     test "$(/usr/bin/plutil -extract ProgramArguments.0 raw -o - "$1" 2>/dev/null)" = /Applications/Hylla.app/Contents/MacOS/hylla-sessions; then
    return 0
  fi
  keeper_say "Refusing a foreign or unreadable keeper plist: $1"
  return 1
}

keeper_say() {
  if test -n "$LOG"; then say "$@"; fi
  printf '%s\n' "$*" >&2 || :
}

# A durable interlock survives a killed installer and a login. The watcher
# also takes the state lock around open, closing the check-to-open race.
keeper_pause() {
  local target="gui/$UID/app.hylla.keeper" rc n plist="$HOME/Library/LaunchAgents/app.hylla.keeper.plist"
  test ! -L "$HOME/Library" && test ! -L "$HOME/Library/LaunchAgents" || return 1
  if present "$plist"; then keeper_owned "$plist" || return 1; fi
  if ! present "$STATE/keeper-paused"; then mkdir -m 700 "$STATE/keeper-paused" || return 1; fi
  keeper_warning 'cannot confirm watcher is unloaded'
  test -d "$STATE/keeper-paused" && test ! -L "$STATE/keeper-paused" || return 1
  keeper_say 'Crash keeper paused. If interrupted, check the app and run --recover.'
  # Like the nightly timer, wait for removal: bootout can return before it finishes.
  for ((n=0; n<=50; n++)); do
    if keeper_ctl print "$target" >/dev/null 2>&1; then
      if test "$n" = 0; then
        present "$plist" || { keeper_warning 'the job is loaded but its plist is missing'; return 1; }
        keeper_owned "$plist" || return 1
        keeper_ctl bootout "$target" || { keeper_warning 'could not unload the watcher'; return 1; }
        keeper_warning 'watcher still loaded after bootout'
      else sleep 0.1; fi
    else
      rc=$?
      # Only service-not-found. A missing domain or any other error is not absence.
      test "$rc" = 113 || return 1
      keeper_warning 'install stopped while the watcher was paused'
      return 0
    fi
  done
  return 1
}

# print-disabled is not a stable machine format. Require a complete, known
# list before treating absence as the default. Never invoke launchctl enable.
keeper_login_item() {
  keeper_ctl print-disabled "$1" | /usr/bin/perl -0777 -e '
    my $list = <STDIN> // "";
    my @blocks = $list =~ /^[\t ]*disabled services[\t ]*=[\t ]*\{([^{}]*)\}[\t ]*$/mg;
    @blocks == 1 or exit 1;
    $list = $blocks[0];
    my $found;
    while ($list =~ s/\A\s*"([^"\n]+)"\s*=>\s*(disabled|enabled|true|false)\b//) {
      next unless $1 eq "app.hylla.keeper";
      exit 1 if defined $found;
      $found = $2;
    }
    exit 1 if $list =~ /\S/;
    print ($found // "default");
  '
}

# A publication marker says which swap committed, not which modes its binary
# supports. Read the signed bundle on every resume, including a rollback.
keeper_start() {
  local dir="$HOME/Library/LaunchAgents" plist tmp domain="gui/$UID" choice info="$APP/Contents/Info.plist"
  plist="$dir/app.hylla.keeper.plist"
  KEEPER_WHY="cannot verify $plist"
  test ! -L "$HOME/Library" && test ! -L "$dir" || return 1
  if present "$plist"; then keeper_owned "$plist" || return 1; fi
  KEEPER_WHY="cannot read $info"
  /usr/bin/plutil -lint "$info" >/dev/null || return 1
  if test "$(/usr/bin/plutil -extract HyllaAppKeeper raw -o - "$info" 2>/dev/null)" != true; then
    KEEPER_WHY="cannot remove $plist"
    if present "$plist"; then rm -- "$plist" || return 1; fi
    keeper_unpause || return 1
    keeper_say 'Installed app has no watcher mode; crash keeper removed.'
    return 0
  fi
  KEEPER_WHY='cannot tell whether Login Items allows it'
  choice=$(keeper_login_item "$domain") || return 1
  KEEPER_WHY="cannot write $plist"
  mkdir -p -- "$dir" && test -O "$dir" || return 1
  tmp=$(mktemp "$dir/.keeper.XXXXXXXX") || return 1
  if ! keeper_plist > "$tmp" || ! mv -f -- "$tmp" "$plist"; then rm -f -- "$tmp"; return 1; fi
  if test "$choice" = disabled || test "$choice" = true; then
    keeper_unpause || return 1
    keeper_say 'Crash keeper is off in Login Items; leaving it off'
    return 0
  fi
  KEEPER_WHY='launchd did not load the watcher'
  keeper_ctl bootstrap "$domain" "$plist" || return 1
  keeper_ctl print "$domain/app.hylla.keeper" >/dev/null 2>&1 || return 1
  keeper_unpause || return 1
  keeper_say 'Crash keeper is on'
}

keeper_unpause() {
  KEEPER_WHY="cannot clear $STATE/keeper-paused"
  rmdir "$STATE/keeper-paused/new-app" 2>/dev/null || ! present "$STATE/keeper-paused/new-app" || return 1
  rmdir "$STATE/keeper-paused" || return 1
  KEEPER_WARNING=''
}

# During the first upgrade the previous bundle has no watcher mode. A restart
# before the new publication must not run the old daemon binary as a keeper.
keeper_restore() {
  if present "$STATE/keeper-paused/new-app" || present "$HOME/Library/LaunchAgents/app.hylla.keeper.plist"; then
    keeper_resume
  else
    keeper_unpause || return 1
    keeper_say 'The old installation had no crash keeper'
  fi
}

KEEPER_WARNING=''
keeper_warning() {
  KEEPER_WARNING="Crash keeper OFF: $1. Check Login Items, then run scripts/stable-install.sh --recover"
}

keeper_resume() {
  local KEEPER_WHY=''
  keeper_start || keeper_warning "$KEEPER_WHY"
}

lock_release() {
  if test "$LOCK_MINE" = 1; then
    # Every post-pause exit, including signals and early recovery returns,
    # reaches this trap. Only successful unpause clears the pending warning.
    if test -n "$KEEPER_WARNING"; then keeper_say "$KEEPER_WARNING"; fi
    LOCK_MINE=0
    exec 9<&-
  fi
}

# marker_write <folder> backup <stamp> <install id> <partner name> <copies>
# marker_write <folder> old-app <stamp> <install id> <partner name> <app program bytes> <program bytes>
# The partner name is fixed by the kind and the stamp (prev-<stamp> for a backup). An install
# writes backup markers only and makes no partner folder. Nothing in this script writes the
# old-app form; the tests write it to make the old-app folders the clean-up must still remove.
marker_write() {
  local d="$1"
  if present "$d/$MARKER_NAME" || present "$d/$MARKER_NAME.tmp"; then return 1; fi
  {
    printf 'format=%s\nkind=%s\nstamp=%s\ninstall_id=%s\npartner=%s\n' \
      "$MARKER_FORMAT" "$2" "$3" "$4" "$5"
    if test "$2" = backup; then
      printf 'copies=%s\n' "${6:-}"
    else
      printf 'app_bin_bytes=%s\ncli_bytes=%s\n' "${6:-}" "${7:-}"
    fi
  } > "$d/$MARKER_NAME.tmp" && mv -f -- "$d/$MARKER_NAME.tmp" "$d/$MARKER_NAME"
}

# publish_complete <folder> <install id>: one rename inside the folder, so the file is whole or
# absent.
publish_complete() {
  local d="$1"
  printf 'format=%s\ninstall_id=%s\n' "$COMPLETE_FORMAT" "$2" > "$d/$COMPLETE_NAME.tmp" &&
    mv -f -- "$d/$COMPLETE_NAME.tmp" "$d/$COMPLETE_NAME"
}

# small_plain_file <path> <what>: a regular file, not a link, 1..MARKER_MAX_BYTES bytes, holding
# only printable ASCII and newlines.
small_plain_file() {
  local p="$1" size bad
  if test -L "$p"; then WHY="$2 is a link"; return 1; fi
  if ! test -f "$p"; then WHY="$2 is missing or not a regular file"; return 1; fi
  size="$(stat -f %z -- "$p")" || { WHY="$2 cannot be read"; return 1; }
  if ! test "$size" -ge 1 || ! test "$size" -le "$MARKER_MAX_BYTES"; then
    WHY="$2 is empty or larger than $MARKER_MAX_BYTES bytes"; return 1
  fi
  bad="$(LC_ALL=C tr -d '\n -~' < "$p" | wc -c)" || { WHY="$2 cannot be read"; return 1; }
  bad="${bad//[!0-9]/}"
  if test "$bad" != 0; then WHY="$2 holds bytes other than printable ASCII"; return 1; fi
}

# kv_read <path> <what> <allowed key>...: strict key=value lines, each key at most once, nothing
# else. Sets KV_<key> and KV_SEEN (" key key "). Never sources or evaluates the file.
kv_read() {
  local p="$1" what="$2" line key val k
  shift 2
  for k in "$@"; do printf -v "KV_$k" '%s' ''; done
  KV_SEEN=" "
  small_plain_file "$p" "$what" || return 1
  line=
  while IFS= read -r line; do
    if ! [[ $line =~ $LINE_RE ]]; then WHY="$what: a line is not key=value"; return 1; fi
    key="${BASH_REMATCH[1]}"
    val="${BASH_REMATCH[2]}"
    case " $* " in
      *" $key "*) ;;
      *) WHY="$what: unknown key $key"; return 1 ;;
    esac
    case "$KV_SEEN" in
      *" $key "*) WHY="$what: key $key appears twice"; return 1 ;;
    esac
    KV_SEEN="$KV_SEEN$key "
    printf -v "KV_$key" '%s' "$val"
    line=
  done < <(head -c "$MARKER_MAX_BYTES" -- "$p")
  if test -n "$line"; then WHY="$what: the last line has no newline"; return 1; fi
}

# marker_read <folder>: sets MK_KIND MK_STAMP MK_ID MK_COPIES, or WHY and fails. The partner name
# and an old-app marker's two sizes are checked for their form and not kept.
marker_read() {
  local k need want have partner c seen
  kv_read "$1/$MARKER_NAME" marker format kind stamp install_id partner copies app_bin_bytes \
    cli_bytes || return 1
  case "$KV_kind" in
    backup) need=" format kind stamp install_id partner copies " ;;
    old-app) need=" format kind stamp install_id partner app_bin_bytes cli_bytes " ;;
    *) WHY="marker: kind is neither backup nor old-app"; return 1 ;;
  esac
  for k in format kind stamp install_id partner copies app_bin_bytes cli_bytes; do
    case "$need" in *" $k "*) want=1 ;; *) want=0 ;; esac
    case "$KV_SEEN" in *" $k "*) have=1 ;; *) have=0 ;; esac
    if test "$want" != "$have"; then
      WHY="marker: key $k is missing, or not allowed for kind $KV_kind"; return 1
    fi
  done
  if test "$KV_format" != "$MARKER_FORMAT"; then WHY="marker: unknown format"; return 1; fi
  if ! [[ $KV_stamp =~ $STAMP_RE ]]; then WHY="marker: bad stamp"; return 1; fi
  if ! [[ $KV_install_id =~ $ID_RE ]]; then WHY="marker: bad install id"; return 1; fi
  if test "$KV_kind" = backup; then partner="prev-$KV_stamp"; else partner="stable-$KV_stamp"; fi
  if test "$KV_partner" != "$partner"; then WHY="marker: partner is not $partner"; return 1; fi
  if test -n "$KV_copies"; then
    if ! [[ $KV_copies =~ $COPIES_RE ]]; then WHY="marker: bad copy name"; return 1; fi
    case "$KV_copies" in *..*) WHY="marker: a copy name holds .."; return 1 ;; esac
    seen=" "
    # Names are restricted to [A-Za-z0-9._-] above, so splitting on the commas is safe.
    # shellcheck disable=SC2086
    for c in ${KV_copies//,/ }; do
      case "$seen" in *" $c "*) WHY="marker: copy $c named twice"; return 1 ;; esac
      seen="$seen$c "
    done
  fi
  if test "$KV_kind" = old-app; then
    if ! [[ $KV_app_bin_bytes =~ $BYTES_RE ]] || ! [[ $KV_cli_bytes =~ $BYTES_RE ]]; then
      WHY="marker: a recorded size is not a number above 0"; return 1
    fi
  fi
  MK_KIND="$KV_kind" MK_STAMP="$KV_stamp" MK_ID="$KV_install_id" MK_COPIES="$KV_copies"
}

# held_write <backups folder id> <failed check line>: writes the held file into this install's
# backup, beside its marker. It works by relative name from inside the backups folder this install
# checked, into the folder this install made, and follows no link: a name already there, even a
# link, stops it, and noclobber refuses to open one made meanwhile.
held_write() {
  local name="stable-$STAMP" line
  line="$(printf '%s' "$2" | LC_ALL=C tr -cd ' -~' | head -c 900)"
  (
    [[ $STAMP =~ $STAMP_RE ]] && test -n "$OWN_B_ID" && test -n "$1" || exit 1
    cd -- "$BACKUPS_REAL" && test "$(stat_id .)" = "$1" || exit 1
    real_dir "./$name" && test "$(stat_id "./$name")" = "$OWN_B_ID" || exit 1
    test -f "./$name/$MARKER_NAME" && ! test -L "./$name/$MARKER_NAME" || exit 1
    if present "./$name/$HELD_NAME" || present "./$name/$HELD_NAME.tmp"; then exit 1; fi
    set -C
    printf 'format=%s\ncheck=%s\n' "$HELD_FORMAT" "$line" > "./$name/$HELD_NAME.tmp" &&
      mv -f -- "./$name/$HELD_NAME.tmp" "./$name/$HELD_NAME"
  )
}

# held_fallback <backups folder id>: when the held file cannot be written (a full disk, a folder
# that takes no new file), it holds this install's backup by a step that writes no bytes, with the
# same checks as held_write. First a hard link of the marker at the held name: the folder then
# counts as held by that name. Else a new name for the folder in the backups folder, HELD_PREFIX
# before its own, which no run reads as its own, so it goes only by hand. Sets HF_HOW to held (a
# held name is already there), link or renamed.
held_fallback() {
  local name="stable-$STAMP" how
  how="$(
    [[ $STAMP =~ $STAMP_RE ]] && test -n "$OWN_B_ID" && test -n "$1" || exit 1
    cd -- "$BACKUPS_REAL" && test "$(stat_id .)" = "$1" || exit 1
    real_dir "./$name" && test "$(stat_id "./$name")" = "$OWN_B_ID" || exit 1
    test -f "./$name/$MARKER_NAME" && ! test -L "./$name/$MARKER_NAME" || exit 1
    if present "./$name/$HELD_NAME" || present "./$name/$HELD_NAME.tmp"; then echo held; exit 0; fi
    if ln -- "./$name/$MARKER_NAME" "./$name/$HELD_NAME" 2>/dev/null; then echo link; exit 0; fi
    # mv into a folder already there would move the backup inside it.
    if present "./$HELD_PREFIX$name"; then exit 1; fi
    mv -n -- "./$name" "./$HELD_PREFIX$name" 2>/dev/null && ! present "./$name" &&
      test "$(stat_id "./$HELD_PREFIX$name")" = "$OWN_B_ID" || exit 1
    echo renamed
  )" || return 1
  HF_HOW="$how"
}

# held_reason <folder>: sets HR to the failed check its held file names, or to why it cannot be
# read. Only the file's name makes a folder held; its text is only shown. A folder with only the
# temporary name (a run killed before the rename) shows that file's text.
held_reason() {
  local f="$1/$HELD_NAME"
  WHY=''
  if ! present "$f" && present "$f.tmp"; then f="$f.tmp"; fi
  if kv_read "$f" "held file" format check && test "$KV_format" = "$HELD_FORMAT" &&
    test -n "$KV_check"; then
    HR="$KV_check"
  else
    HR="its reason cannot be read${WHY:+ ($WHY)}"
  fi
}

# complete_read <folder> <install id>
complete_read() {
  kv_read "$1/$COMPLETE_NAME" "completion file" format install_id || return 1
  case "$KV_SEEN" in
    " format install_id " | " install_id format ") ;;
    *) WHY="completion file: a key is missing"; return 1 ;;
  esac
  if test "$KV_format" != "$COMPLETE_FORMAT"; then WHY="completion file: unknown format"; return 1; fi
  if test "$KV_install_id" != "$2"; then
    WHY="completion file: install id differs from the marker"; return 1
  fi
}

# classify_entry <name in the backups folder>: sets C_STATE to own, unmarked, invalid or notmine,
# and C_KIND C_STAMP C_ID C_COPIES C_COMPLETE C_HELD and WHY.
# Follows no link.
classify_entry() {
  local name="$1" path="$BACKUPS_REAL/$1" prefix stamp kind f
  C_STATE=notmine C_KIND='' C_STAMP='' C_ID='' C_COPIES='' C_COMPLETE=0 C_HELD=0 WHY=''
  if test -L "$path"; then WHY="a link, not followed"; return 0; fi
  if ! [[ $name =~ $FOLDER_RE ]]; then return 0; fi
  prefix="${BASH_REMATCH[1]}"
  stamp="${BASH_REMATCH[2]}"
  if ! test -d "$path"; then WHY="not a folder"; return 0; fi
  C_STAMP="$stamp"
  if ! present "$path/$MARKER_NAME"; then
    for f in "$MARKER_NAME.tmp" "$COMPLETE_NAME" "$COMPLETE_NAME.tmp"; do
      if present "$path/$f"; then C_STATE=invalid; WHY="no marker, but $f is there"; return 0; fi
    done
    C_STATE=unmarked
    return 0
  fi
  if ! marker_read "$path"; then C_STATE=invalid; return 0; fi
  if test "$prefix" = stable; then kind=backup; else kind=old-app; fi
  if test "$MK_KIND" != "$kind"; then C_STATE=invalid; WHY="marker kind does not match the name"; return 0; fi
  if test "$MK_STAMP" != "$stamp"; then C_STATE=invalid; WHY="marker stamp does not match the name"; return 0; fi
  C_STATE=own C_KIND="$MK_KIND" C_ID="$MK_ID" C_COPIES="$MK_COPIES"
  # The temporary name counts too: a run killed between the write and the rename keeps the hold.
  if present "$path/$HELD_NAME" || present "$path/$HELD_NAME.tmp"; then C_HELD=1; fi
  if ! present "$path/$COMPLETE_NAME"; then WHY="no completion file"; return 0; fi
  if ! complete_read "$path" "$C_ID"; then C_STATE=invalid; return 0; fi
  C_COMPLETE=1
}

# stamp_num <stamp>: sets SN to the stamp as one number, so stamps order by time.
stamp_num() {
  local d="${1//[TZ]/}"
  SN=$((10#$d))
}

# idx_of <name>: sets IDX to the scanned entry with that name.
idx_of() {
  IDX=0
  while test "$IDX" -lt "$E_N"; do
    if test "${E_NAME[IDX]}" = "$1"; then return 0; fi
    IDX=$((IDX + 1))
  done
  return 1
}

# Reads every entry directly in the backups folder once.
scan_backups() {
  local p name had_dot=0 had_null=0
  E_N=0
  E_NAME=()
  E_STATE=()
  E_KIND=()
  E_STAMP=()
  E_ID=()
  E_COMPLETE=()
  E_WHY=()
  E_HELD=()
  if shopt -q dotglob; then had_dot=1; fi
  if shopt -q nullglob; then had_null=1; fi
  shopt -s dotglob nullglob
  for p in "$BACKUPS_REAL"/*; do
    name="${p##*/}"
    if test "$name" = "$LOCK_NAME"; then continue; fi
    classify_entry "$name"
    E_NAME[E_N]="$name" E_STATE[E_N]="$C_STATE" E_KIND[E_N]="$C_KIND" E_STAMP[E_N]="$C_STAMP"
    E_ID[E_N]="$C_ID" E_COMPLETE[E_N]="$C_COMPLETE" E_WHY[E_N]="$WHY" E_HELD[E_N]="$C_HELD"
    E_N=$((E_N + 1))
  done
  if test "$had_dot" = 0; then shopt -u dotglob; fi
  if test "$had_null" = 0; then shopt -u nullglob; fi
}

# Any folder that carries a marker, valid or not: an own folder, or one that may be ours.
any_folder_of_ours() {
  local i=0
  while test "$i" -lt "$E_N"; do
    case "${E_STATE[i]}" in own | invalid) return 0 ;; esac
    i=$((i + 1))
  done
  return 1
}

# pick_kept_backup install <stamp> <install id> | pick_kept_backup clean: sets KEPT_B KEPT_STAMP
# KEPT_ID. An install keeps its own backup; a clean-up keeps the newest complete backup.
pick_kept_backup() {
  local i best=-1
  KEPT_B='' KEPT_STAMP='' KEPT_ID=''
  if test "$1" = install; then
    if idx_of "stable-$2" && test "${E_STATE[IDX]}" = own && test "${E_COMPLETE[IDX]}" = 1 &&
      test "${E_KIND[IDX]}" = backup && test "${E_ID[IDX]}" = "$3"; then
      KEPT_B="stable-$2" KEPT_STAMP="$2" KEPT_ID="$3"
      return 0
    fi
    WHY="this install's backup stable-$2 is not a complete backup of this install"
    return 1
  fi
  i=0
  while test "$i" -lt "$E_N"; do
    if test "${E_STATE[i]}" = own && test "${E_COMPLETE[i]}" = 1 && test "${E_KIND[i]}" = backup; then
      stamp_num "${E_STAMP[i]}"
      if test "$SN" -gt "$best"; then
        best=$SN
        KEPT_B="${E_NAME[i]}" KEPT_STAMP="${E_STAMP[i]}" KEPT_ID="${E_ID[i]}"
      fi
    fi
    i=$((i + 1))
  done
  if test -z "$KEPT_B"; then WHY="no complete backup in the backups folder, so none can be kept"; return 1; fi
}

# real_dir <path>: a folder that is not a link.
real_dir() { ! test -L "$1" && test -d "$1"; }

# kept_file <path> <what>: a regular file that is not a link and is not empty. It is read by its
# metadata only.
kept_file() {
  local size
  if test -L "$1" || ! test -f "$1"; then WHY="$2 is missing, a link, or not a regular file"; return 1; fi
  size="$(stat -f %z -- "$1")" || { WHY="$2 cannot be read"; return 1; }
  if ! [[ $size =~ $BYTES_RE ]]; then WHY="$2 is empty"; return 1; fi
}

# kept_on_this_volume <name>: the folder is a real folder, and neither it nor anything inside it
# sits on another device than the backups folder. It reads metadata only.
kept_on_this_volume() {
  local path="$BACKUPS_REAL/$1"
  if ! real_dir "$path"; then WHY="$1 is missing or a link"; return 1; fi
  if ! walk_stat "$path"; then WHY="$1 cannot be walked"; return 1; fi
  if test "$W_FOREIGN" != 0; then WHY="$1 holds a mount or sits on another volume"; return 1; fi
}

# copies_are_the_set <comma list>: the list names every database an install copies (DBS), each
# once, and nothing else. The set is this script's own, so a marker cannot shorten it.
copies_are_the_set() {
  local want got
  # shellcheck disable=SC2086
  want="$(printf '%s\n' $DBS | LC_ALL=C sort)" || return 1
  # shellcheck disable=SC2086
  got="$(printf '%s\n' ${1//,/ } | LC_ALL=C sort)" || return 1
  test -n "$want" && test "$want" = "$got"
}

# A long read must not hide a relaunch. The supervisor sends a tick each
# second on fd 7, separate from the command's output. Closing the tick reader
# cancels only its own unreaped child. Record the observation outside command
# substitutions so the installer itself can take the normal abort path.
backup_read() {
  if test -z "${watch_file:-}"; then "$@"; return $?; fi
  local tick
  {
    while IFS= read -r tick; do
      if test "$tick" = check; then
        if app_or_its_pid_runs; then
          (set -C; printf '%s %s\n' "$APP_STATUS" "$(date -u +%H:%M:%SZ)" > "$watch_file")
          return 1
        fi
      else
        return "$tick"
      fi
    done < <(/usr/bin/perl -MPOSIX=WNOHANG -e '
      my $pid = fork(); defined $pid or exit 1;
      if (!$pid) { open STDOUT, ">&7" or exit 1; exec @ARGV or exit 1; }
      $SIG{PIPE} = "IGNORE"; $| = 1;
      my $next = time + 1;
      while (1) {
        my $done = waitpid($pid, WNOHANG);
        if ($done) { print ($? ? "1\n" : "0\n"); exit; }
        if (time >= $next) {
          unless (print "check\n") { kill "TERM", $pid; waitpid($pid,0); exit; }
          $next = time + 1;
        }
        select undef,undef,undef,0.02;
      }
    ' "$@")
  } 7>&1
  return 1
}

# Other programs still write after quit. Take nonblocking shared POSIX locks across
# the whole database (rollback writers and WAL teardown) and shared-memory file
# (WAL writers and checkpoints). If busy, use SQLite's read transaction instead.
# The parent keeps both locks while cp runs in children. Never copy the WAL index.
backup_database() {
  local src=$1 dst=$2 rc mode side
  live_open_ok "$src" || return 1
  for side in '' -wal -shm -journal; do ! present "$dst$side" || return 1; done
  /usr/bin/perl -MFcntl=:DEFAULT - "$src" "$dst" "$BACKUP_CP" <<'PERL'
use strict; use warnings;
use Time::HiRes qw(stat);
my ($src, $dst, $cp) = @ARGV;
sub lock_reader {
    my ($path) = @_;
    sysopen(my $fh, $path, O_RDONLY | O_NOFOLLOW) or exit 75;
    # Darwin struct flock: start, length (zero through EOF), pid, type, whence.
    my $lock = pack('qqiss', 0, 0, 0, F_RDLCK, 0);
    fcntl($fh, F_SETLK, $lock) or exit 75;
    return $fh;
}
sub copy_file {
    my ($from, $to) = @_;
    return if system($cp, '-c', $from, $to) == 0;
    if (-e $to) { unlink($to) or die "cannot clear partial clone: $!"; }
    system($cp, $from, $to) == 0 or die "cannot copy $from";
}
my $db = lock_reader($src);
exit 75 if -e "$src-journal";
my $shm = -e "$src-shm" ? lock_reader("$src-shm") : undef;
# WAL format survives a clean close. No frames means the main file alone
# suffices. A first WAL writer can still open shared memory during cp; if
# that happens discard the potentially mixed copy and let SQLite read it.
exit 75 if !$shm && -s "$src-wal";
my ($size, $mtime) = (stat($db))[7, 9];
copy_file($src, $dst);
my ($after_size, $after_mtime) = (stat($db))[7, 9];
if (!$shm && (-e "$src-shm" || -s "$src-wal" || !defined($mtime) || !defined($after_mtime)
              || $size != $after_size || $mtime != $after_mtime)) {
    unlink($dst) or die "cannot discard raced copy: $!";
    exit 75;
}
copy_file("$src-wal", "$dst-wal") if $shm && -s "$src-wal";
PERL
  rc=$?
  if test "$rc" = 75; then
    if test -n "$LOG"; then say "backup: ${src##*/}: using read-only VACUUM INTO (unsafe to clone)"; fi
    backup_read sqlite3 -init /dev/null -batch -readonly "$src" "VACUUM INTO '${dst//\'/\'\'}'" </dev/null || return 1
  elif test "$rc" != 0; then return 1; fi
  # Never open a missing copy (SQLite would create an empty database), link,
  # or second name of a live file for writing.
  live_open_ok "$dst" && test -s "$dst" && test "$(stat -f %l -- "$dst")" = 1 || return 1
  if present "$dst-wal"; then test "$(stat -f %l -- "$dst-wal")" = 1 || return 1; fi
  ! present "$dst-shm" && ! present "$dst-journal" || return 1
  # Fold committed frames into the private copy. A read-only open in WAL mode
  # could leave sidecars, which the text-index check rightly refuses.
  mode=$(sqlite3 -init /dev/null -batch -bail "$dst" 'PRAGMA journal_mode=DELETE;' </dev/null) || return 1
  test "$mode" = delete && ! present "$dst-wal" && ! present "$dst-journal" || return 1
  # macOS SQLite can leave its rebuilt, now unused WAL index behind.
  rm -f -- "$dst-shm"
}

# text_index_check <database copy>: the text index's own check, on a copy this script made and
# never on a live file. A board in the old format keeps its text index in `nodes_fts`, which
# reads its text from `nodes` by row number; FTS5's integrity check compares the two, and fails
# when a copy gave rows new numbers. The check is written as an INSERT, so it needs a writable
# open: only on a standalone copy. A copy with a -wal, -shm or -journal file
# beside it, or one that is a link or has a second name (a hard link), is not opened that way at
# all. The check must leave the copy as it was: the same
# bytes, and no such file beside it. The person's sqlite3 start-up file is not read.
# Sets TI to `checked`, or to `none` for a copy with no `nodes_fts` (another format, or not a
# board): that copy is not checked, and the caller says so. Returns 0 for those two; 1 when the
# index and its rows disagree (a failed backup); 2 when the check itself could not be trusted
# (it could not run, or it changed something). 1 and 2 set WHY. It does not cover the vector index.
text_index_check() {
  local db="$1" has before after out rc f links
  TI=''
  # Only an FTS5 table of that name is the index: the check would insert a row into a plain one.
  has="$(sqlite3 -init /dev/null -batch -readonly "$db" "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'nodes_fts' AND sql LIKE 'CREATE VIRTUAL TABLE%USING fts5%';" 2>/dev/null </dev/null)" ||
    { WHY="its tables cannot be listed"; return 2; }
  if test "$has" = 0; then TI=none; return 0; fi
  if test "$has" != 1; then WHY="its tables cannot be listed"; return 2; fi
  # The writable open must reach this one file and no other: not a link to a file elsewhere, and
  # not a file that has a second name (a hard link), which could be a live database.
  if test -L "$db" || ! test -f "$db"; then WHY="it is a link or not a regular file, so it is not opened for writing"; return 2; fi
  links="$(stat -f %l -- "$db")" || { WHY="it cannot be read"; return 2; }
  if test "$links" != 1; then WHY="it has $links names (hard links), so it is not opened for writing"; return 2; fi
  for f in "$db-wal" "$db-shm" "$db-journal"; do
    if present "$f"; then WHY="${f##*/} sits beside the copy, so it is not opened for writing"; return 2; fi
  done
  before="$(backup_read shasum -a 256 < "$db")" || { WHY="it cannot be read"; return 2; }
  out="$(backup_read sqlite3 -init /dev/null -batch "$db" "INSERT INTO nodes_fts(nodes_fts, rank) VALUES ('integrity-check', 1);" 2>&1 </dev/null)"
  rc=$?
  if test -n "${watch_file:-}" && present "$watch_file"; then WHY="app seen during index check"; return 2; fi
  for f in "$db-wal" "$db-shm" "$db-journal"; do
    if present "$f"; then WHY="${f##*/} sits beside the copy after the check"; return 2; fi
  done
  after="$(backup_read shasum -a 256 < "$db")" || { WHY="it cannot be read after the check"; return 2; }
  if test "$before" != "$after"; then WHY="the check changed the copy's bytes"; return 2; fi
  if test "$rc" = 0 && test -z "$out"; then TI=checked; return 0; fi
  case "$out" in
    *"database disk image is malformed"*) WHY="its text index does not agree with its rows"; return 1 ;;
  esac
  WHY="the check could not run (${out:-exit $rc})"
  return 2
}

# Reads the kept backup fresh from disk. First, before any database is opened: the folder is a
# real folder with nothing on another device (the scan that picked it has read its marker and
# completion file by then). Then: it is our own, complete, a backup, of the kept install id; its
# marker lists exactly the databases an install copies, and each of those (taken from this
# script's list, not the marker's) is a regular file that passes a read-only integrity check, is
# not empty, holds at least one table, and passes its text index's own check when it has one
# (text_index_check). The other files in the folder are not checked.
kept_backup_validate() {
  local b="$BACKUPS_REAL/$KEPT_B" copies c out
  KEPT_TI_CHECKED='' KEPT_TI_NONE=''
  kept_on_this_volume "$KEPT_B" || return 1
  classify_entry "$KEPT_B"
  if test "$C_STATE" != own || test "$C_COMPLETE" != 1 || test "$C_KIND" != backup; then
    WHY="$KEPT_B is not a complete backup of ours${WHY:+ ($WHY)}"; return 1
  fi
  if test "$C_ID" != "$KEPT_ID"; then WHY="$KEPT_B is not the backup of the kept install"; return 1; fi
  copies="$C_COPIES"
  if test -z "$copies"; then WHY="$KEPT_B lists no database copies"; return 1; fi
  if ! copies_are_the_set "$copies"; then
    WHY="$KEPT_B lists the copies $copies, not exactly the databases an install copies ($DBS)"; return 1
  fi
  for c in $DBS; do
    kept_file "$b/$c" "$KEPT_B: copy $c" || return 1
    out="$(sqlite3 -readonly "$b/$c" 'PRAGMA integrity_check;' 2>/dev/null </dev/null)"
    if test "$out" != ok; then WHY="$KEPT_B: copy $c fails its integrity check"; return 1; fi
    # An empty file, and a database with no table, both pass the integrity check.
    out="$(sqlite3 -readonly "$b/$c" "SELECT count(*) FROM sqlite_master WHERE type = 'table';" 2>/dev/null </dev/null)"
    if ! [[ $out =~ $BYTES_RE ]]; then WHY="$KEPT_B: copy $c holds no table"; return 1; fi
    text_index_check "$b/$c"
    case $? in
      0)
        if test "$TI" = checked; then KEPT_TI_CHECKED="${KEPT_TI_CHECKED:+$KEPT_TI_CHECKED }$c"
        else KEPT_TI_NONE="${KEPT_TI_NONE:+$KEPT_TI_NONE }$c"; fi ;;
      1) WHY="$KEPT_B: copy $c: $WHY"; return 1 ;;
      *) WHY="$KEPT_B: copy $c: the text index check is broken, which proves nothing about the copy: $WHY"; return 1 ;;
    esac
  done
}

# marker_hash <folder> [marker]: one hash of the marker and the completion file, for "unchanged".
# With `marker`, of the marker alone: an incomplete folder has no completion file.
marker_hash() {
  local h
  if test "${2:-}" = marker; then
    h="$(shasum -a 256 < "$1/$MARKER_NAME")" || return 1
  else
    h="$({ cat -- "$1/$MARKER_NAME" && cat -- "$1/$COMPLETE_NAME"; } | shasum -a 256)" || return 1
  fi
  printf '%s\n' "${h%% *}"
}

# Sets KI: the kept backup's device and inode, its marker hash, and the walk's evidence of every
# entry inside (walk_stat), so a change inside the kept backup after the list is seen as a change
# inside a candidate is. A backup that holds an entry on another device has no identity.
kept_identity() {
  local b="$BACKUPS_REAL/$KEPT_B" bi bh
  bi="$(stat -f '%d %i' -- "$b")" && bh="$(marker_hash "$b")" && walk_stat "$b" || return 1
  test "$W_FOREIGN" = 0 || return 1
  KI="$bi $bh $W_COUNT $W_BYTES $W_FOREIGN $W_FP"
}

# walk_stat <path>: a walk that follows no link and stays on one volume. Sets W_COUNT (entries),
# W_BYTES, W_FOREIGN (lines on another device than the backups folder: a nested mount, or the
# path itself mounted) and W_FP: one hash over every entry's device, inode, type and mode, size,
# time of last change of its bytes and of its metadata (both with their fraction of a second),
# and path, sorted. Two walks with one W_FP saw the same entries with the same sizes, inodes and
# times; the bytes of the files are not read. A name that holds a newline would break the lines
# apart, so a folder that holds one cannot be walked and is left alone.
walk_stat() {
  local out sums
  W_COUNT='' W_BYTES='' W_FOREIGN='' W_FP=''
  out="$(find -P -x "$1" -name $'*\n*' -print 2>/dev/null)" || return 1
  test -z "$out" || return 1
  out="$(find -P -x "$1" -exec stat -f '%d %i %p %z %Fm %Fc %N' {} + 2>/dev/null)" || return 1
  test -n "$out" || return 1
  sums="$(printf '%s\n' "$out" | awk -v d="$BACKUPS_DEV" '
    { n++; b += $4; if (($1 "") != (d "")) x++ }
    END { printf "%.0f %.0f %.0f\n", n, b, x }')" || return 1
  read -r W_COUNT W_BYTES W_FOREIGN <<< "$sums"
  W_FP="$(printf '%s\n' "$out" | LC_ALL=C sort | shasum -a 256)" || return 1
  W_FP="${W_FP%% *}"
  test "${W_COUNT:-0}" -ge 1 && test "${#W_FP}" = 64
}

human_bytes() {
  awk -v b="$1" 'BEGIN { split("bytes KiB MiB GiB TiB", u, " "); i = 1
    while (b >= 1024 && i < 5) { b /= 1024; i++ }
    if (i == 1) printf "%d bytes\n", b; else printf "%.1f %s\n", b, u[i] }'
}

# offer_candidate <entry index> <class 1|2|3> [incomplete 0|1] [what] [held 0|1]: records the entry
# for removal from the walk just made, or says why it is left alone. Class 1 is a folder of ours by
# its marker; `what` says which (older, or old app copy), and an incomplete one (no completion
# file) says so. Class 2 is an unmarked folder. Class 3 is a held folder of ours, offered under its
# own yes, and its line says why it is held. Sets OFFER_CLS.
offer_candidate() {
  local i="$1" path="$BACKUPS_REAL/${E_NAME[$1]}" id hash label inc="${3:-0}" note=''
  if test "${5:-0}" = 1; then held_reason "$path"; note="held: its install's live check failed: $HR"; fi
  if test "$2" = 2; then label="unmarked; origin unproven"
  elif test "$inc" = 1; then label="mine, ${4:-older}, incomplete"
  else label="mine, ${4:-older}"; fi
  label="$label${note:+ ($note)}"
  if test "$W_FOREIGN" != 0; then OFFER_CLS="$label; holds a mount, left alone"; return 0; fi
  if ! id="$(stat -f '%d %i' -- "$path")"; then OFFER_CLS="$label; cannot be read, left alone"; return 0; fi
  if test "$2" = 2; then
    hash=none
  elif test "$inc" = 1; then
    if ! hash="$(marker_hash "$path" marker)"; then OFFER_CLS="$label; cannot be read, left alone"; return 0; fi
  elif ! hash="$(marker_hash "$path")"; then
    OFFER_CLS="$label; cannot be read, left alone"; return 0
  fi
  L_NAME[L_N]="${E_NAME[i]}" L_CLASS[L_N]="$2" L_DEVINO[L_N]="$id" L_HASH[L_N]="$hash" L_INC[L_N]="$inc"
  L_FP[L_N]="$W_COUNT $W_BYTES $W_FP" L_SIZE[L_N]="$(human_bytes "$W_BYTES")" L_OK[L_N]=0 L_NOTE[L_N]="$note"
  L_N=$((L_N + 1))
  if test "$2" = 1; then OFFER_CLS="$label: offered"; else OFFER_CLS="$label: offered under its own yes"; fi
}

# In the marker-only install pass, return 1 at the first possible removal. The caller
# then validates the kept backup and rebuilds the full list before any removal.
# build_list <offer unmarked 0|1> <install|clean> [markers]: the one list. D_LINE holds a line for every
# entry; L_* holds the candidates with their recorded identity. An install leaves a held folder;
# --clean-only offers it as class 3.
build_list() {
  local offer="$1" mode="$2" i name path size cls walked kept inc state what
  L_N=0 D_N=0
  L_NAME=()
  L_CLASS=()
  L_DEVINO=()
  L_HASH=()
  L_FP=()
  L_SIZE=()
  L_OK=()
  L_INC=()
  L_NOTE=()
  D_LINE=()
  stamp_num "$KEPT_STAMP"
  kept=$SN
  i=0
  while test "$i" -lt "$E_N"; do
    name="${E_NAME[i]}"
    path="$BACKUPS_REAL/$name"
    walked=0
    if test "${3:-}" = markers; then
      size="not sized"
    elif test -L "$path"; then
      size="a link, not followed"
    elif walk_stat "$path"; then
      walked=1
      size="$(human_bytes "$W_BYTES")"
    else
      size="cannot be read"
    fi
    if test "$name" = "$KEPT_B"; then
      cls="$KEPT_LABEL"
    else
      case "${E_STATE[i]}" in
        own)
          # Ours by its marker. Without a completion file an install began it and did not finish it.
          if test "${E_COMPLETE[i]}" = 1; then inc=0 state=mine; else inc=1 state=incomplete; fi
          # An older folder serves nothing beside the kept backup. Nor does an old-app folder of
          # the kept backup's own stamp: an install puts the old app back from its stage folders.
          # A newer folder stays: an unfinished one may be an install still at work.
          stamp_num "${E_STAMP[i]}"
          if test "$SN" -lt "$kept"; then what=older
          elif test "$SN" -eq "$kept" && test "${E_KIND[i]}" = old-app; then what="old app copy"
          else what=''; fi
          if test -z "$what"; then
            cls="$state, not older than the kept backup, left alone"
          elif test "${E_HELD[i]}" = 1 && test "$mode" = install; then
            held_reason "$path"
            cls="mine, $what (held: its install's live check failed: $HR), left alone"
          elif test "${3:-}" = markers; then
            return 1
          elif test "$walked" != 1; then
            if test "$inc" = 1; then cls="mine, $what, incomplete; cannot be read, left alone"
            else cls="mine, $what; cannot be read, left alone"; fi
          elif test "${E_HELD[i]}" = 1; then
            offer_candidate "$i" 3 "$inc" "$what" 1
            cls="$OFFER_CLS"
          else
            offer_candidate "$i" 1 "$inc" "$what"
            cls="$OFFER_CLS"
          fi ;;
        unmarked)
          stamp_num "${E_STAMP[i]}"
          if test "$SN" -ge "$kept"; then
            cls="unmarked, not older than the kept backup, left alone"
          elif test "$offer" != 1; then
            cls="unmarked; origin unproven; left alone (only --clean-only --offer-unmarked offers it)"
          elif test "$walked" != 1; then
            cls="unmarked; origin unproven; cannot be read, left alone"
          else
            offer_candidate "$i" 2
            cls="$OFFER_CLS"
          fi ;;
        invalid) cls="marker invalid, left alone: ${E_WHY[i]}" ;;
        *) cls="not mine, left alone" ;;
      esac
    fi
    D_LINE[D_N]="  $(printf '%q' "$name")  [$size]  $cls"
    D_N=$((D_N + 1))
    i=$((i + 1))
  done
}

# The production check: only a terminal can carry a person's yes.
stdin_is_terminal() { test -t 0; }

# confirm <prompt>: true only when exactly "yes" is typed on a terminal. Anything else, end of
# input, or no terminal at all is a no.
confirm() {
  local answer
  if ! stdin_is_terminal; then tell "No terminal to ask on: not approved, these stay."; return 1; fi
  printf '%s ' "$1"
  if ! IFS= read -r answer; then
    printf '\n'
    tell "End of input: not approved, these stay."
    return 1
  fi
  if test "$answer" = yes; then return 0; fi
  tell "The answer was not \"yes\": not approved, these stay."
  return 1
}

# candidate_unchanged <index>: the recorded object is still exactly what was listed.
candidate_unchanged() {
  local i="$1" name="${L_NAME[$1]}" path now
  path="$BACKUPS_REAL/$name"
  if test -L "$path" || ! test -d "$path"; then WHY="$name is no longer a real folder"; return 1; fi
  now="$(stat -f '%d %i' -- "$path")" || { WHY="$name cannot be read"; return 1; }
  if test "$now" != "${L_DEVINO[i]}"; then WHY="$name was swapped for another folder"; return 1; fi
  classify_entry "$name"
  # A held folder goes only under the yes for held folders, and a folder held since the list only
  # under that yes too.
  if test "${L_CLASS[i]}" = 3 && test "$C_HELD" != 1; then WHY="$name is no longer held"; return 1; fi
  if test "${L_CLASS[i]}" != 3 && test "$C_HELD" = 1; then WHY="$name is held since the list"; return 1; fi
  if test "${L_CLASS[i]}" != 2 && test "${L_INC[i]}" = 1; then
    if test "$C_STATE" != own || test "$C_COMPLETE" != 0; then
      WHY="$name is no longer an incomplete folder of ours"; return 1
    fi
    now="$(marker_hash "$path" marker)" || { WHY="$name: its marker cannot be read"; return 1; }
    if test "$now" != "${L_HASH[i]}"; then WHY="$name: its marker changed"; return 1; fi
  elif test "${L_CLASS[i]}" != 2; then
    if test "$C_STATE" != own || test "$C_COMPLETE" != 1; then
      WHY="$name: its marker is no longer valid and complete${WHY:+ ($WHY)}"; return 1
    fi
    now="$(marker_hash "$path")" || { WHY="$name: its marker cannot be read"; return 1; }
    if test "$now" != "${L_HASH[i]}"; then WHY="$name: its marker changed"; return 1; fi
  elif test "$C_STATE" != unmarked; then
    WHY="$name is no longer unmarked"; return 1
  fi
  if ! walk_stat "$path"; then WHY="$name can no longer be read"; return 1; fi
  if test "$W_FOREIGN" != 0; then WHY="$name now holds a mount"; return 1; fi
  if test "$W_COUNT $W_BYTES $W_FP" != "${L_FP[i]}"; then
    WHY="$name changed inside (an entry was added, removed, resized, replaced or changed since the list)"
    return 1
  fi
}

# Before the first removal: the backups folder, the kept backup and every listed candidate must
# be exactly as listed.
revalidate_all() {
  local i now
  if test -L "$BACKUPS_REAL" || ! test -d "$BACKUPS_REAL"; then
    WHY="the backups folder is no longer a real folder"; return 1
  fi
  now="$(stat -f '%d %i' -- "$BACKUPS_REAL")" || { WHY="the backups folder cannot be read"; return 1; }
  if test "$now" != "$BACKUPS_ID"; then WHY="the backups folder was replaced"; return 1; fi
  now="$(cd -P -- "$BACKUPS_REAL" && pwd -P)" || { WHY="the backups folder cannot be entered"; return 1; }
  if test "$now" != "$BACKUPS_REAL"; then WHY="the backups folder now resolves elsewhere"; return 1; fi
  if ! kept_backup_validate; then WHY="the kept backup: $WHY"; return 1; fi
  if ! kept_identity || test "$KI" != "$KEPT_IDENTITY"; then
    WHY="the kept backup changed since the list"; return 1
  fi
  i=0
  while test "$i" -lt "$L_N"; do
    candidate_unchanged "$i" || return 1
    i=$((i + 1))
  done
}

# Removes the approved candidates by relative name from inside the checked backups folder, never
# crossing a volume. Stops at the first failure and says exactly what was and was not removed.
# "Nothing removed." is said only when no removal was started: a removal that failed may have
# removed part of its folder.
remove_approved() {
  local i name now removed="" failed="" rest="" started=0
  if ! cd -- "$BACKUPS_REAL"; then tell "NOTHING REMOVED: cannot enter the backups folder"; return 9; fi
  now="$(stat -f '%d %i' .)"
  if test "$now" != "$BACKUPS_ID"; then
    tell "NOTHING REMOVED: the backups folder changed just before removal"; return 9
  fi
  i=0
  while test "$i" -lt "$L_N"; do
    if test "${L_OK[i]}" = 1; then
      name="${L_NAME[i]}"
      if test -n "$failed"; then
        rest="$rest $name"
      else
        now="$(stat -f '%d %i' -- "./$name" 2>/dev/null)"
        if test -L "./$name" || ! test -d "./$name" || test "$now" != "${L_DEVINO[i]}"; then
          failed="$name (it changed just before removal; not touched)"
        else
          started=1
          if rm -rf -x -- "./$name" && ! present "./$name"; then
            removed="$removed $name"
          else
            failed="$name (its removal failed; it may be partly removed)"
          fi
        fi
      fi
    fi
    i=$((i + 1))
  done
  if test -n "$failed"; then
    tell "REMOVAL STOPPED at: $failed"
    tell "Removed whole:${removed:- none}"
    tell "Not attempted:${rest:- none}"
    if test "$started" = 0; then tell "Nothing removed."; fi
    return 8
  fi
  tell "Removed:$removed"
}

# clean_up install <unused> <stamp> <install id> | clean_up clean <offer unmarked 0|1>
# An install runs it only after the live check passed, or with no live check after a program-only
# swap. It removes the folders of ours on the list by itself, but never a held one, and never
# offers an unmarked one; it leaves its own backup, which the install removes
# after it. A clean-up removes a list only on a typed yes, and with no folder of ours at all it
# says so and removes nothing.
# Returns 0 when it finished (removed what was approved, nothing approved, nothing to remove, or
# no folder of ours), 9 when a check refused and nothing was removed, 8 when a removal failed part
# way.
clean_up() {
  local mode="$1" offer="$2" i n1=0 n2=0 n3=0 approved=0
  if test "$mode" = install; then offer=0; fi
  BACKUPS_ID="$(stat -f '%d %i' -- "$BACKUPS_REAL")" ||
    { tell "NOTHING REMOVED: cannot read the backups folder"; return 9; }
  BACKUPS_DEV="${BACKUPS_ID%% *}"
  scan_backups
  if ! pick_kept_backup "$mode" "${3:-}" "${4:-}"; then
    if test "$mode" = clean && ! any_folder_of_ours; then
      tell "No backup of ours here: nothing kept, nothing removed."
      return 0
    fi
    tell "NOTHING REMOVED: $WHY"
    return 9
  fi
  if test "$mode" = install; then
    KEPT_LABEL="this install's backup"
    if build_list 0 install markers; then
      tell "Backups folder: $BACKUPS_REAL"
      for ((i=0; i<D_N; i++)); do tell "${D_LINE[i]}"; done
      tell "Nothing to remove. Skipped rechecking this install's backup: no older folder to remove."
      return 0
    fi
  fi
  if ! kept_backup_validate; then tell "NOTHING REMOVED: the kept backup failed its check: $WHY"; return 9; fi
  if ! kept_identity; then tell "NOTHING REMOVED: the kept backup cannot be read, or holds a mount"; return 9; fi
  KEPT_IDENTITY="$KI"
  if test "$mode" = install; then KEPT_LABEL="kept while the older folders go: this install's backup"
  else KEPT_LABEL="kept: the one way back"; fi
  build_list "$offer" "$mode"
  tell "Backups folder: $BACKUPS_REAL"
  if test "$mode" = install; then
    tell "This install's backup, checked: $KEPT_B"
  else
    tell "Kept, the one way back: $KEPT_B"
  fi
  tell "  text index checked in: ${KEPT_TI_CHECKED:-no copy}; no text index (nodes_fts) to check in: ${KEPT_TI_NONE:-no copy}"
  i=0
  while test "$i" -lt "$D_N"; do tell "${D_LINE[i]}"; i=$((i + 1)); done
  i=0
  while test "$i" -lt "$L_N"; do
    case "${L_CLASS[i]}" in 1) n1=$((n1 + 1)) ;; 2) n2=$((n2 + 1)) ;; *) n3=$((n3 + 1)) ;; esac
    i=$((i + 1))
  done
  if test "$n1" = 0 && test "$n2" = 0 && test "$n3" = 0; then tell "Nothing to remove."; return 0; fi
  if test "$n1" != 0; then
    tell ""
    tell "Backups folder: $BACKUPS_REAL"
    tell "Folders this script made, by their markers, that the kept backup replaces:"
    i=0
    while test "$i" -lt "$L_N"; do
      if test "${L_CLASS[i]}" = 1 && test "${L_INC[i]}" = 1; then
        tell "  ${L_NAME[i]}  [${L_SIZE[i]}]  incomplete: an install did not finish it; it may still hold an old app or database copies"
      elif test "${L_CLASS[i]}" = 1; then
        tell "  ${L_NAME[i]}  [${L_SIZE[i]}]"
      fi
      i=$((i + 1))
    done
    if test "$mode" = install; then
      tell "This install removes these $n1 folders: ${INSTALL_REASON:+$INSTALL_REASON and }its own backup passed every check."
      approved=1
    elif confirm "Type yes to remove these $n1 folders:"; then
      approved=1
    fi
    if test "$approved" = 1; then
      i=0
      while test "$i" -lt "$L_N"; do
        if test "${L_CLASS[i]}" = 1; then L_OK[i]=1; fi
        i=$((i + 1))
      done
    fi
  fi
  # Held folders only in --clean-only (an install never offers one), under their own yes.
  if test "$n3" != 0; then
    tell ""
    tell "Backups folder: $BACKUPS_REAL"
    tell "Held folders of ours: the live check of the install that made each one proved damage, so each may hold the only good copy of the data from before it:"
    i=0
    while test "$i" -lt "$L_N"; do
      if test "${L_CLASS[i]}" = 3 && test "${L_INC[i]}" = 1; then
        tell "  ${L_NAME[i]}  [${L_SIZE[i]}]  incomplete; ${L_NOTE[i]}"
      elif test "${L_CLASS[i]}" = 3; then
        tell "  ${L_NAME[i]}  [${L_SIZE[i]}]  ${L_NOTE[i]}"
      fi
      i=$((i + 1))
    done
    if test "$mode" = clean && confirm "Type yes to remove these $n3 held folders:"; then
      approved=1
      i=0
      while test "$i" -lt "$L_N"; do
        if test "${L_CLASS[i]}" = 3; then L_OK[i]=1; fi
        i=$((i + 1))
      done
    fi
  fi
  if test "$n2" != 0; then
    tell ""
    tell "Backups folder: $BACKUPS_REAL"
    tell "This script cannot prove it made these folders: they carry no marker."
    i=0
    while test "$i" -lt "$L_N"; do
      if test "${L_CLASS[i]}" = 2; then tell "  ${L_NAME[i]}  [${L_SIZE[i]}]"; fi
      i=$((i + 1))
    done
    if confirm "Type yes to remove these $n2 unmarked folders:"; then
      approved=1
      i=0
      while test "$i" -lt "$L_N"; do
        if test "${L_CLASS[i]}" = 2; then L_OK[i]=1; fi
        i=$((i + 1))
      done
    fi
  fi
  if test "$approved" = 0; then tell "Nothing removed."; return 0; fi
  if ! revalidate_all; then tell "NOTHING REMOVED: $WHY"; return 9; fi
  remove_approved
}

# --clean-only: no install step at all.
clean_only_main() {
  if ! backups_dir_resolve clean; then echo "REFUSED: $WHY" >&2; return 2; fi
  if ! lock_take; then echo "REFUSED: $WHY" >&2; return 7; fi
  clean_up clean "$1"
}

# Only paths known not to define persistent formats allow a mixed-revision install.
# Unknown commits, missing objects and new source areas require a paired install.
compatible_sources() {
  local a=$1 b=$2
  git -C "$INSTALL_SCRIPTS" cat-file -e "$a^{commit}" && git -C "$INSTALL_SCRIPTS" cat-file -e "$b^{commit}" || return 1
  git -C "$INSTALL_SCRIPTS/.." diff --quiet --no-ext-diff --ignore-submodules=none "$a" "$b" -- . ':(exclude)docs/**' ':(exclude)AGENTS.md' ':(exclude)CLAUDE.md' ':(exclude)app/src/**/*.css'
}

# A private, fixed-name journal points only to directories derived from this install's UUID.
# An old component exists in its staging directory iff its atomic move completed.
transaction_paths() {
  TX_APP="${APP%/*}/.hylla-update-$INSTALL_ID"
  TX_CLI="${CLI%/*}/.hylla-cli-update-$INSTALL_ID"
  TX_RECORD="$STATE/.hylla-update-$INSTALL_ID"
  JOURNAL="$STATE/.install-pending"
}

restore_component() {
  local dir=$1 live=$2
  test ! -L "$dir" && test -d "$dir" || return 1
  if present "$dir/old"; then
    if present "$live"; then
      ! present "$dir/rejected" && mv -- "$live" "$dir/rejected" || return 1
    fi
    mv -- "$dir/old" "$live" || return 1
  fi
}

recover_transaction() {
  local record id mode had extra
  test -f "$JOURNAL" && ! test -L "$JOURNAL" || return 1
  record=$(<"$JOURNAL") || return 1
  read -r id mode had extra <<< "$record"
  [[ $id =~ $ID_RE && $mode =~ ^(both|cli|app)$ && $had =~ ^[01]$ ]] || return 1
  [[ $extra =~ ^[0-9]+:[0-9]+\ [0-9]+:[0-9]+\ [0-9]+:[0-9]+$ ]] && test "$record" = "$id $mode $had $extra" || return 1
  INSTALL_ID=$id; transaction_paths
  verify_stage_dirs "$extra" || return 1
  if test "$mode" != cli; then
    app_runs && return 1
    restore_component "$TX_APP" "$APP" || return 1
  fi
  if test "$mode" != app; then restore_component "$TX_CLI" "$CLI" || return 1; fi
  restore_component "$TX_RECORD" "$STATE/installed-release.json" || return 1
  if test "$had" = 0 && ! present "$TX_RECORD/new" && present "$STATE/installed-release.json"; then
    mv -- "$STATE/installed-release.json" "$TX_RECORD/rejected" || return 1
  fi
  # A rollback must revoke the new bundle's watcher mode before publishing
  # the old reopen record, even on a second attempt at recovery.
  if test "$mode" != cli && present "$STATE/keeper-paused/new-app"; then
    test ! -L "$STATE/keeper-paused" && rmdir "$STATE/keeper-paused/new-app" || return 1
  fi
  mv -- "$JOURNAL" "$STATE/.install-reopen"
}

stage_id() { test -d "$1" && ! test -L "$1" && stat -f '%d:%i' -- "$1"; }
verify_stage_dirs() {
  local ids=$1 policy=${2:-required} dir
  local -a expected; read -r -a expected <<< "$ids"
  local i=0
  for dir in "$TX_APP" "$TX_CLI" "$TX_RECORD"; do
    if present "$dir"; then test "$(stage_id "$dir")" = "${expected[i]}" || return 1
    else test "$policy" = remaining || return 1; fi
    i=$((i+1))
  done
}

discard_transaction_dirs() {
  # Private directories were created exclusively before the pending record was published.
  rm -rf -- "$TX_RECORD" "$TX_APP" "$TX_CLI"
}

publish_component() {
  local dir=$1 live=$2
  if present "$live"; then mv -- "$live" "$dir/old" || return 1; fi
  mv -- "${3:-$dir/new}" "$live"
}

# Finishes a published install, or a rollback: the app must be seen running before the stage
# folders are removed. After a published install they hold the old app and program; after a
# rollback, the rejected new parts. When the app is not seen, they stay as they are.
finish_reopen() {
  local pending="$STATE/.install-reopen" record id mode had state
  test -f "$pending" && ! test -L "$pending" || return 6
  local ids
  record=$(<"$pending"); read -r id mode had ids <<< "$record"
  [[ $id =~ $ID_RE && $mode =~ ^(app|cli|both)$ && $had =~ ^[01]$ ]] && test "$record" = "$id $mode $had $ids" || return 6
  [[ $ids =~ ^[0-9]+:[0-9]+\ [0-9]+:[0-9]+\ [0-9]+:[0-9]+$ ]] || return 6
  INSTALL_ID=$id; transaction_paths
  verify_stage_dirs "$ids" remaining || return 6
  app_state; state=$?
  if test "$state" = 1 && test "$mode" != cli; then open -g "$APP" && sleep 5 || return 8; fi
  app_observed || return 8
  verify_stage_dirs "$ids" remaining && discard_transaction_dirs || return 6
  rm -- "$pending" || return 6
}

recover_entry() {
  backups_dir_resolve install || return 2
  lock_take || { printf '%s\n' "$WHY" >&2; return 7; }
  if present "$STATE/keeper-paused"; then keeper_warning 'recovery did not finish'; fi
  JOURNAL="$STATE/.install-pending"
  if present "$JOURNAL"; then
    ! present "$STATE/.install-reopen" && recover_transaction || return 6
  fi
  if present "$STATE/.install-reopen"; then finish_reopen || return $?; fi
  if present "$STATE/keeper-paused"; then
    if ! app_observed; then keeper_warning 'confirm Hylla is running'
    elif keeper_pause; then keeper_restore || keeper_warning 'could not reset the watcher'; fi
  fi
  return 0
}

# ---- The live check (LIVE CHECK in the header) ----

NL=$'\n'
# The last line of every live query, so a cut or empty answer is never read as a whole one.
LIVE_END='live-check-end'
# The tables of a backup copy whose rows are counted: every table but SQLite's own and those that
# hold the rows of a virtual table (a text or vector index), read from the copy itself.
LIVE_TABLES_SQL="SELECT t.name FROM sqlite_master t WHERE t.type = 'table' AND t.name NOT LIKE 'sqlite\_%' ESCAPE '\' AND coalesce(t.sql, '') NOT LIKE 'CREATE VIRTUAL%' AND NOT EXISTS (SELECT 1 FROM sqlite_master v WHERE v.type = 'table' AND v.sql LIKE 'CREATE VIRTUAL%' AND t.name LIKE replace(v.name, '_', '\_') || '\_%' ESCAPE '\') ORDER BY 1;"

# A line a person must see after an install: to the log and to the terminal.
live_tell() {
  say "$*"
  printf '%s\n' "$*" >&2
}

clock_s() { date +%s; }

stat_id() { stat -f '%d:%i' -- "$1"; }

# The new app's control socket as it is now: its device and inode, or a word when it is no socket.
socket_mark() {
  local f="$DATA/$APP_SOCKET_NAME"
  if test -S "$f" && ! test -L "$f"; then stat_id "$f" || printf 'unreadable\n'
  elif present "$f"; then printf 'other\n'
  else printf 'absent\n'; fi
}

# refusal_mark <name>: a refusal file as it is now: absent, or its device, inode, size and times.
refusal_mark() {
  local f="$DATA/$1"
  if present "$f"; then stat -f '%d:%i:%z:%Fm:%Fc' -- "$f" || printf 'unreadable\n'
  else printf 'absent\n'; fi
}

# Every refusal file as it is now, one "name=mark" line each.
refusal_marks() {
  local n
  for n in $APP_REFUSAL_NAMES; do printf '%s=%s\n' "$n" "$(refusal_mark "$n")"; done
}

# Prints the name of the first refusal file that is not as it was just before the swap.
refusal_changed() {
  local n
  for n in $APP_REFUSAL_NAMES; do
    case "$NL$LIVE_REFUSAL_BEFORE$NL" in
      *"$NL$n=$(refusal_mark "$n")$NL"*) ;;
      *) printf '%s\n' "$n"; return 0 ;;
    esac
  done
  return 1
}

# Waits, at most LIVE_SETTLE_LIMIT_S, until the new app has opened and migrated its databases: it
# binds a new control socket only after that, and writes the refusal file when its launch fails.
# The socket is only looked at, never connected to.
live_settle() {
  local waited=0 r
  LF_CHECK=start
  while :; do
    if r="$(refusal_changed)"; then
      LF_WHY="the new app wrote $DATA/$r: its launch was refused"; return 1
    fi
    case "$(socket_mark)" in
      absent | other | unreadable | "$LIVE_SOCKET_BEFORE") ;;
      *) return 0 ;;
    esac
    if test "$waited" -ge "$LIVE_SETTLE_LIMIT_S"; then
      LF_WHY="timed out after ${LIVE_SETTLE_LIMIT_S}s: the new app did not finish opening its databases"; return 1
    fi
    sleep 2
    waited=$((waited + 2))
  done
}

# etime_s <elapsed time from ps>: sets ES to it in seconds. Its form is [[days-]hours:]minutes:seconds.
etime_s() {
  [[ $1 =~ ^(([0-9]+)-)?(([0-9]+):)?([0-9]+):([0-9]+)$ ]] || return 1
  ES=$((10#${BASH_REMATCH[2]:-0} * 86400 + 10#${BASH_REMATCH[4]:-0} * 3600 + 10#${BASH_REMATCH[5]} * 60 + 10#${BASH_REMATCH[6]}))
}

# Sets LIVE_PID to the one running app process, and fails unless it started after the swap. The
# clock and the elapsed time count whole seconds, so a process counts as started after the swap
# only from two seconds past the moment read just before it.
live_app_new() {
  local out now pid et n=0
  LF_CHECK=process LF_WHY='' LIVE_PID=''
  out="$(app_lines)" || { LF_WHY="the process list cannot be read"; return 1; }
  now="$(clock_s)"
  if ! [[ $now =~ ^[0-9]+$ ]] || ! [[ ${LIVE_PUBLISH_S:-} =~ ^[0-9]+$ ]]; then LF_WHY="the clock cannot be read"; return 1; fi
  while read -r pid et; do
    test -n "$pid" || continue
    n=$((n + 1))
    if ! [[ $pid =~ ^[0-9]+$ ]] || ! etime_s "$et"; then LF_WHY="the app's process line cannot be read"; return 1; fi
    LIVE_PID=$pid
  done <<< "$out"
  if test "$n" != 1; then LF_WHY="cannot judge: $n app processes run, not one"; return 1; fi
  if test $((now - ES)) -lt $((LIVE_PUBLISH_S + 2)); then
    LF_WHY="cannot judge: the running app (pid $LIVE_PID) started before the swap, so it may be the old app"; return 1
  fi
}

# live_app_same <pid>: the app process that opened the databases still runs, is still the one,
# and has written no refusal file since the swap.
live_app_same() {
  local r
  if r="$(refusal_changed)"; then
    LF_DB=app LF_CHECK=refusal LF_DAMAGE='' LF_WHY="the app wrote $DATA/$r after it opened the databases"
    return 1
  fi
  if ! live_app_new || test "$LIVE_PID" != "$1"; then
    LF_DB=app LF_CHECK=process LF_DAMAGE=''
    LF_WHY="the app that opened the databases (pid $1) is no longer the one running${LF_WHY:+ ($LF_WHY)}"
    return 1
  fi
}

# live_files_held <pid>: sets LIVE_HELD to " device:inode ..." for every file the process holds
# open, from lsof's field lines (p, then f, D and i per file). lsof only reads; it sends no signal.
live_files_held() {
  local out line d='' i=''
  LIVE_HELD=' '
  out="$(lsof -n -P -a -p "$1" -FDi 2>/dev/null)" && test -n "$out" || return 1
  while IFS= read -r line; do
    case "$line" in
      f*)
        if test -n "$d" && test -n "$i"; then LIVE_HELD="$LIVE_HELD$d:$i "; fi
        d='' i='' ;;
      D0x*) if [[ ${line#D0x} =~ ^[0-9a-fA-F]{1,15}$ ]]; then d=$((16#${line#D0x})); fi ;;
      i*) if [[ ${line#i} =~ ^[0-9]+$ ]]; then i="${line#i}"; fi ;;
    esac
  done <<< "$out"
  if test -n "$d" && test -n "$i"; then LIVE_HELD="$LIVE_HELD$d:$i "; fi
}

# Sets LIVE_SQLITE to the sqlite3 first on PATH, as one absolute path that can run.
live_sqlite_resolve() {
  local p
  p="$(command -v sqlite3)" || return 1
  case "$p" in /*) ;; *) return 1 ;; esac
  test -f "$p" && test -x "$p" || return 1
  LIVE_SQLITE="$p"
}

# live_sql <database> <sql>: sqlite3 on one file, read-only, stopped by an alarm when the checks'
# time (LIVE_DEADLINE) runs out. Sets LS_OUT and LS_ERR apart (each line is tagged on its way out)
# and LS_RC: 142 when the time ran out, 127 when sqlite3 could not run. A read-only connection
# never checkpoints, truncates or removes the write-ahead log, and in WAL mode a reader never
# blocks a writer: it only marks what it reads in the -shm file, as every reader does. Never
# immutable or nolock: they skip the log and the locks and can read a torn file. The busy timeout
# covers a writer that holds the log's index for a moment.
live_sql() {
  local left all line
  LS_OUT='' LS_ERR='' LS_RC=0
  left=$((LIVE_DEADLINE - SECONDS))
  if test "$left" -le 0; then LS_RC=142; return 0; fi
  all="$( { { /usr/bin/perl -e 'alarm shift; exec @ARGV or exit 127' "$left" "$LIVE_SQLITE" -init /dev/null -batch -bail -readonly -cmd '.timeout 5000' "$1" "$2" </dev/null |
    /usr/bin/sed 's/^/o/'; } 2>&1 1>&3 | /usr/bin/sed 's/^/e/'; } 3>&1 )"
  LS_RC=$?
  if test -z "$all"; then return 0; fi
  while IFS= read -r line; do
    case "$line" in
      o*) LS_OUT="$LS_OUT${line#o}$NL" ;;
      *) LS_ERR="$LS_ERR${line#e}$NL" ;;
    esac
  done <<< "$all"
  LS_OUT="${LS_OUT%"$NL"}"
}

# live_query <database> <sql>: one bounded read-only query. Sets LQ to its answer without the end
# line. Only exit 0, no error text and the end line last count as an answer. Sets LF_WHY, and
# LQ_ERRORED=1 only when sqlite3 ran to its end and exited with an error: an exit status from 1 to
# 125 (sqlite3 exits 1 on an error under -bail). 142 is the alarm's SIGALRM or no time left, 127
# is sqlite3 that could not be started, and any other status above 128 is a kill by another
# signal: none of them is an answer of sqlite3.
live_query() {
  LQ_ERRORED=''
  live_sql "$1" "$2 SELECT '$LIVE_END';"
  case "$LS_RC" in
    0) ;;
    142) LF_WHY="the query timed out (all checks together may take ${LIVE_CHECK_LIMIT_S}s)"; return 1 ;;
    127) LF_WHY="sqlite3 could not run"; return 1 ;;
    [1-9] | [1-9][0-9] | 1[01][0-9] | 12[0-5])
      LQ_ERRORED=1 LF_WHY="sqlite3 answered with an error (exit $LS_RC)${LS_ERR:+: ${LS_ERR%%"$NL"*}}"; return 1 ;;
    *) LF_WHY="the query failed (exit $LS_RC)${LS_ERR:+: ${LS_ERR%%"$NL"*}}"; return 1 ;;
  esac
  if test -n "$LS_ERR"; then LF_WHY="sqlite3 wrote an error: ${LS_ERR%%"$NL"*}"; return 1; fi
  case "$LS_OUT" in
    "$LIVE_END") LQ='' ;;
    *"$NL$LIVE_END") LQ="${LS_OUT%"$NL$LIVE_END"}" ;;
    *) LF_WHY="the query gave no whole answer"; return 1 ;;
  esac
}

# live_query_live <live file> <sql>: live_query on a live database file. A query that sqlite3 ended
# with an error (LQ_ERRORED), on a file that still opens for reading, proves damage: LF_DAMAGE=1.
live_query_live() {
  live_query "$1" "$2" && return 0
  if test "$LQ_ERRORED" = 1 && { : < "$1"; } 2>/dev/null; then LF_DAMAGE=1; fi
  return 1
}

# live_open_ok <file>: a regular file, not a link, and so are its -wal and -shm files when there.
live_open_ok() {
  local s
  if test -L "$1" || ! test -f "$1"; then LF_WHY="it is missing, a link, or not a regular file"; return 1; fi
  for s in wal shm; do
    if test -L "$1-$s" || { present "$1-$s" && ! test -f "$1-$s"; }; then
      LF_WHY="its -$s file is a link or not a regular file"; return 1
    fi
  done
}

# live_may_shrink <table> <copy's schema version>: the table may hold fewer rows than the copy.
live_may_shrink() {
  case " $LIVE_SHRINK_ANY " in *" $1 "*) return 0 ;; esac
  case " $LIVE_SHRINK_ON_MIGRATION " in *" $1 "*) test "$LV" -gt "$2" && return 0 ;; esac
  return 1
}

# live_rows <live file> <copy> <copy's schema version> <database name>: every table of the copy is in the live
# file with no fewer rows, but for the tables live_may_shrink names. Each side's counts come from
# one statement, so from one snapshot. Every table of the copy is judged: a gone table proves
# damage unless a migration lets it go; a table with fewer rows fails the check and proves
# nothing, since a person may delete rows between the backup and the check.
live_rows() {
  local live="$1" copy="$2" cv="$3" tables have t sql='' n=0 i line cn ln
  local -a names copy_n live_n
  live_query "$copy" "$LIVE_TABLES_SQL" || { LF_WHY="the backup copy's tables cannot be listed: $LF_WHY"; return 1; }
  tables=$LQ
  if test -z "$tables"; then LF_WHY="the backup copy lists no table"; return 1; fi
  live_query_live "$live" "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY 1;" || return 1
  have="$NL$LQ$NL"
  while IFS= read -r t; do
    if ! [[ $t =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]]; then
      LF_WHY="the table name $(printf '%q' "$t") cannot be counted safely"; return 1
    fi
    case "$have" in
      *"$NL$t$NL"*) ;;
      *)
        # Settings migration 82 drops these unused tables. Keep the backup if one held data.
        case "$4:$t" in
          settings.db:command_continuations | settings.db:command_outbox | settings.db:command_reattach_operations)
            if test "$cv" -lt 82 && test "$LV" -ge 82; then
              live_query "$copy" "SELECT EXISTS(SELECT 1 FROM \"$t\");" || { LF_WHY="the backup copy's rows cannot be read: $LF_WHY"; return 1; }
              test "$LQ" != 0 || continue
            fi ;;
        esac
        if test "$LV" -gt "$cv" && live_may_shrink "$t" "$cv"; then continue; fi
        LF_DAMAGE=1 LF_WHY="table $t is gone"; return 1 ;;
    esac
    names[n]=$t
    n=$((n + 1))
    sql="$sql${sql:+ UNION ALL }SELECT '$t', count(*) FROM \"$t\""
  done <<< "$tables"
  if test "$n" = 0; then return 0; fi
  live_query "$copy" "$sql;" || { LF_WHY="the backup copy's rows cannot be counted: $LF_WHY"; return 1; }
  i=0
  while IFS= read -r line; do copy_n[i]=$line; i=$((i + 1)); done <<< "$LQ"
  test "$i" = "$n" || { LF_WHY="the backup copy's counts are not one per table"; return 1; }
  live_query_live "$live" "$sql;" || return 1
  i=0
  while IFS= read -r line; do live_n[i]=$line; i=$((i + 1)); done <<< "$LQ"
  test "$i" = "$n" || { LF_DAMAGE=1 LF_WHY="the counts are not one per table"; return 1; }
  i=0
  while test "$i" -lt "$n"; do
    t="${names[i]}" cn="${copy_n[i]}" ln="${live_n[i]}"
    if ! [[ $ln =~ ^$t\|[0-9]+$ ]]; then LF_DAMAGE=1 LF_WHY="the count of table $t cannot be read"; return 1; fi
    if ! [[ $cn =~ ^$t\|[0-9]+$ ]]; then
      LF_WHY="the backup copy's count of table $t cannot be read"; return 1
    fi
    cn="${cn##*|}" ln="${ln##*|}"
    if test "$ln" -lt "$cn" && ! live_may_shrink "$t" "$cv"; then
      LF_WHY="table $t has $ln rows, the backup copy has $cn"; return 1
    fi
    i=$((i + 1))
  done
}

# live_check_db <name> <live file> <backup copy>: the checks on one live database, in order. Sets
# LV to its schema version, and LF_CHECK and LF_WHY at the first failure. LF_DAMAGE=1 only where a
# check read a whole answer from the live file that proves damage, or sqlite3 answered a query on
# the live file with an error (live_query_live). A whole answer from the live file that is not what
# a database gives proves damage too: a schema version that is not a number, counts that are not
# one per table, a count that cannot be read, an empty journal mode, and a table gone that the
# migration rules do not let go (live_rows). A journal mode that reads but is not wal is a setting,
# not damage: one line in the log notes it and the checks go on. These fail the check and leave
# it empty: foreign key rows that the backup copy reports
# too, row for row, or whose copy's rows cannot be listed; and a table with fewer rows than the
# copy that the shrink lists do not let shrink, since a person may delete rows (live_rows). Only a
# foreign key row the copy does not report proves damage. The same fault in an answer from the backup copy, a query stopped by the time limit or a
# signal, sqlite3 that could not run, a failed query on the backup copy, or no whole answer, leaves
# it empty too: none of them says anything about the live file.
live_check_db() {
  local live="$2" copy="$3" cv why n lk ck line new
  LF_CHECK=open LV=''
  live_open_ok "$live" || return 1
  # Reading the journal mode changes nothing.
  live_query_live "$live" 'PRAGMA journal_mode;' || return 1
  LF_CHECK=journal
  if test -z "$LQ"; then LF_DAMAGE=1 LF_WHY="the journal mode cannot be read"; return 1; fi
  test "$LQ" = wal || say "LIVE CHECK NOTE: $1: journal: the journal mode is $LQ, not wal; judged all the same"
  LF_CHECK=schema
  live_query_live "$live" 'PRAGMA user_version;' || return 1
  LV=$LQ
  if ! [[ $LV =~ ^[0-9]{1,18}$ ]]; then LF_DAMAGE=1 LF_WHY="the schema version is not a number"; return 1; fi
  live_query "$copy" 'PRAGMA user_version;' || { LF_WHY="the backup copy: $LF_WHY"; return 1; }
  cv=$LQ
  if ! [[ $cv =~ ^[0-9]{1,18}$ ]]; then LF_WHY="the backup copy's schema version is not a number"; return 1; fi
  if test "$LV" -lt "$cv"; then LF_DAMAGE=1 LF_WHY="schema version $LV is lower than the backup's $cv"; return 1; fi
  LF_CHECK=integrity
  live_query_live "$live" 'PRAGMA integrity_check;' || return 1
  if test "$LQ" != ok; then LF_DAMAGE=1 LF_WHY="it reports: ${LQ%%"$NL"*}"; return 1; fi
  LF_CHECK="foreign keys"
  live_query_live "$live" 'PRAGMA foreign_key_check;' || return 1
  if test -n "$LQ"; then
    lk=$LQ
    n=$(printf '%s\n' "$lk" | wc -l)
    why="${n//[!0-9]/} rows break a foreign key"
    live_query "$copy" 'PRAGMA foreign_key_check;' || { LF_WHY="$why; the backup copy's cannot be listed: $LF_WHY"; return 1; }
    ck="$NL$LQ$NL" new=0
    while IFS= read -r line; do
      case "$ck" in *"$NL$line$NL"*) ;; *) new=$((new + 1)) ;; esac
    done <<< "$lk"
    if test "$new" = 0; then LF_WHY="$why; the backup copy has the same rows"; return 1; fi
    LF_DAMAGE=1 LF_WHY="$why; $new of them are not in the backup copy"
    return 1
  fi
  LF_CHECK=rows
  live_rows "$live" "$copy" "$cv" "$1"
}

# The whole live check after a passed swap: the new app has finished opening the databases, it
# started after the swap, runs the new program and holds each live file, every database passes
# live_check_db against this install's copy, and the same app still runs. Sets LF_DB, LF_CHECK,
# LF_WHY and LF_DAMAGE at the first failure, and LIVE_PASSED and LIVE_APP_PID on a pass.
live_checks_all() {
  local n f id
  LF_DB=app LF_CHECK='' LF_WHY='' LF_DAMAGE='' LIVE_PASSED='' LIVE_APP_PID=''
  live_settle || return 1
  live_app_new || return 1
  LIVE_APP_PID=$LIVE_PID
  LF_CHECK=held
  if ! live_files_held "$LIVE_APP_PID"; then LF_WHY="cannot judge: lsof cannot list the files of the app (pid $LIVE_APP_PID)"; return 1; fi
  LF_CHECK=program
  id="$(stat_id "$APP_BIN")" || { LF_WHY="cannot judge: $APP_BIN cannot be read"; return 1; }
  case "$LIVE_HELD" in
    *" $id "*) ;;
    *) LF_WHY="cannot judge: the app (pid $LIVE_APP_PID) does not run the new program $APP_BIN"; return 1 ;;
  esac
  LF_CHECK=sqlite3
  if ! live_sqlite_resolve; then LF_WHY="no sqlite3 that can run is on PATH"; return 1; fi
  LIVE_DEADLINE=$((SECONDS + LIVE_CHECK_LIMIT_S))
  for n in $DBS; do
    f="$DATA/$n"
    LF_DB=$n LF_CHECK=open
    live_open_ok "$f" || return 1
    LF_CHECK=held
    id="$(stat_id "$f")" || { LF_WHY="it cannot be read"; return 1; }
    case "$LIVE_HELD" in
      *" $id "*) ;;
      *) LF_WHY="cannot judge: the new app (pid $LIVE_APP_PID) does not hold this file open"; return 1 ;;
    esac
    live_check_db "$n" "$f" "$B/$n" || return 1
    LIVE_PASSED="${LIVE_PASSED:+$LIVE_PASSED, }$n v$LV"
  done
  live_app_same "$LIVE_APP_PID"
}

# Removes this install's own backup, after the live databases passed their checks and the older
# folders are gone. Just before, it proves the folder is still the one this install made. The
# completion file goes first and the marker last: a run killed or failing part way leaves an
# incomplete folder of ours, which the next passed install removes. Returns 9 when a check refused
# and nothing was removed, 8 when the removal failed and the folder may be partly removed.
own_backup_remove() {
  local name="stable-$STAMP" now
  if ! [[ $STAMP =~ $STAMP_RE ]] || ! [[ $INSTALL_ID =~ $ID_RE ]] || test -z "$BACKUPS_REAL" || test -z "$OWN_B_ID"; then
    WHY="the stamp, the install id or the backups folder is not known"; return 9
  fi
  classify_entry "$name"
  if test "$C_STATE" != own || test "$C_COMPLETE" != 1 || test "$C_KIND" != backup || test "$C_ID" != "$INSTALL_ID"; then
    WHY="$name is no longer this install's complete backup${WHY:+ ($WHY)}"; return 9
  fi
  kept_on_this_volume "$name" || return 9
  cd -- "$BACKUPS_REAL" || { WHY="cannot enter the backups folder"; return 9; }
  now="$(stat -f '%d %i' .)" && test "$now" = "$BACKUPS_ID" || { WHY="the backups folder changed"; return 9; }
  now="$(stat_id "./$name")" && test "$now" = "$OWN_B_ID" || { WHY="$name is not the folder this install made"; return 9; }
  rm -- "./$name/$COMPLETE_NAME" || { WHY="its completion file cannot be removed"; return 9; }
  find -P -x "./$name" -mindepth 1 -maxdepth 1 ! -name "$MARKER_NAME" -exec rm -rf -x -- {} + || return 8
  rm -- "./$name/$MARKER_NAME" && rmdir -- "./$name" && ! present "./$name" || return 8
}

# The process list and the clock count whole seconds, so an app opened before the clock reads two
# seconds past the moment just before the swap cannot be told from one opened before the swap.
# The new app is opened only after that, three seconds of waiting at most. The wait comes after
# the swap, never before it: an app opened during the wait runs the new program.
live_wait_past_swap() {
  local n=0 now
  while test "$n" -lt 3; do
    now="$(clock_s)" && [[ $now =~ ^[0-9]+$ ]] || return 0
    test "$now" -lt $((LIVE_PUBLISH_S + 2)) || return 0
    sleep 1
    n=$((n + 1))
  done
}

# live_damage_proven: the failed check proved damage in a database. A database check proves it
# when it read a whole answer that fails, or when sqlite3 answered a query on the live file with an
# error, in any check from the first query (open) on. An app-level check, a live file that is a link
# or not a regular file, a query stopped by the time limit or a signal, sqlite3 that cannot run, a
# failed query on the backup copy, and a "cannot judge" result prove nothing about the data.
live_damage_proven() {
  test "${LF_DAMAGE:-}" = 1 || return 1
  case " $DBS " in *" $LF_DB "*) ;; *) return 1 ;; esac
  case "$LF_CHECK" in open | journal | schema | integrity | "foreign keys" | rows) return 0 ;; esac
  return 1
}

# live_failed <backups folder id>: the live check failed. Says so, and keeps this install's
# backup. Only proven damage (live_damage_proven: a whole answer that fails, or sqlite3 answering a
# query on the live file with an error) holds it, so that no later install removes it; a result
# that could not judge leaves it for the next passed install to remove. When the held file cannot
# be written, held_fallback holds it by a link or a new name; only when both fail does the terminal
# say that the next passed install may remove it.
live_failed() {
  live_tell "LIVE CHECK FAILED: $LF_DB: $LF_CHECK: $LF_WHY. The backup is kept: $B"
  if ! live_damage_proven; then
    live_tell "BACKUP NOT HELD: the check could not judge the data, so the next passed install removes this backup: $B"
  elif held_write "$1" "$LF_DB: $LF_CHECK: $LF_WHY"; then
    live_tell "BACKUP HELD: $B ($LF_DB: $LF_CHECK: $LF_WHY). Only you remove it: $CLEAN_CMD"
  else
    live_tell "HELD FILE NOT WRITTEN: $B/$HELD_NAME could not be written"
    if ! held_fallback "$1"; then
      live_tell "BACKUP NOT HELD: nothing could mark $B as held, so the next passed install may remove it. Copy it elsewhere before the next install"
    elif test "$HF_HOW" = renamed; then
      live_tell "BACKUP HELD: renamed to $BACKUPS/$HELD_PREFIX${B##*/} ($LF_DB: $LF_CHECK: $LF_WHY), a name no install removes. Only you remove it, by hand"
    elif test "$HF_HOW" = link; then
      live_tell "BACKUP HELD: $B ($LF_DB: $LF_CHECK: $LF_WHY). Its held name is a link to its marker, so the clean-up cannot read why. Only you remove it: $CLEAN_CMD"
    else
      live_tell "BACKUP HELD: $B ($LF_DB: $LF_CHECK: $LF_WHY). Only you remove it: $CLEAN_CMD"
    fi
  fi
}

# held_summary: when the backups folder holds a held folder of ours, one line in the log and on the
# terminal says how many, their size together, and the command that removes them. A person sees
# the held folders add up at every install, not only in the one that made each.
held_summary() {
  local i=0 n=0 bytes=0 unread=0 extra=''
  scan_backups
  while test "$i" -lt "$E_N"; do
    if test "${E_STATE[i]}" = own && test "${E_HELD[i]}" = 1; then
      n=$((n + 1))
      if walk_stat "$BACKUPS_REAL/${E_NAME[i]}"; then bytes=$((bytes + W_BYTES)); else unread=$((unread + 1)); fi
    fi
    i=$((i + 1))
  done
  test "$n" = 0 && return 0
  if test "$unread" != 0; then extra=" (the size of $unread cannot be read)"; fi
  live_tell "HELD BACKUPS: $n in $BACKUPS_REAL, $(human_bytes "$bytes") together$extra. Only you remove them: $CLEAN_CMD"
}

# install_clean_up: the clean-up of the older folders an install runs. Sets CLEAN_RC.
install_clean_up() {
  cleanup_start=$SECONDS
  CLEAN_RC=0
  clean_up install 0 "$STAMP" "$INSTALL_ID" || CLEAN_RC=$?
  if test "$CLEAN_RC" != 0; then
    live_tell "CLEAN-UP STOPPED (code $CLEAN_RC): the install is done and its backup $B is kept. Older folders remain in $BACKUPS_REAL; the lines above say why"
  fi
}

# A cheap estimate for planning future installs, never proof of equal bytes. Include
# the WAL because a commit need not change the main file. Ignore the shared index.
backup_metadata() {
  local path="$1"
  live_open_ok "$path" || return 1
  if present "$path-wal"; then
    stat -f '%d %i %z %Fm %Fc' -- "$path" "$path-wal" 2>/dev/null
  else
    stat -f '%d %i %z %Fm %Fc' -- "$path" 2>/dev/null
  fi
}

install_main() {
  local release_team=${5:?expected signing team} plan=both cli_change=1 mac_change=1
  local incoming src ios cli_hash mac_hash bundle_hash old_cli_src old_mac_src installed old_receipt='' prior verified
  local watch_file='' integrity
  local db marks=() index=0 same=0 state now
  for db in $DBS; do
    marks[index]=$(backup_metadata "$DATA/$db") || marks[index]=''
    index=$((index + 1))
  done
  incoming=$(receipt_parts "$4") && verify_incoming "$4" "$2" "$1" || { echo 'Invalid incoming release' >&2; exit 2; }
  read -r src ios cli_hash mac_hash bundle_hash <<< "$incoming"
  NEW_APP="$1"
  NEW_CLI="$2"
  if ! backups_dir_resolve install; then echo "ABORT: $WHY; nothing done" >&2; exit 2; fi
  # The install id names the default log, so it is made before the log.
  INSTALL_ID="$(uuidgen 2>/dev/null)"
  if ! [[ $INSTALL_ID =~ $ID_RE ]]; then echo "ABORT: cannot make an install id; nothing done" >&2; exit 2; fi
  if ! log_place "$3"; then echo "ABORT: $WHY; nothing done" >&2; exit 2; fi

  # Every later failure is reported through the log, so a log that cannot be written stops here.
  touch "$LOG" || { echo "cannot write the log file $LOG" >&2; exit 2; }
  printf 'The log of this install: %s\n' "$LOG" >&2
  # Retain exclusive ownership from recovery checks and planning through reopen.
  if ! lock_take; then
    say "ABORT: $WHY; nothing done"
    echo "$WHY" >&2
    exit 7
  fi
  local backup_id
  backup_id=$(stage_id "$BACKUPS_REAL") || exit 2
  JOURNAL="$STATE/.install-pending"
  if present "$JOURNAL" || present "$STATE/.install-reopen"; then
    say 'Unfinished install: use --recover (no release inputs needed)'; exit 6
  fi
  test -d "$NEW_APP" || { say "ABORT: new app missing"; exit 2; }
  test -f "$NEW_CLI" && test -x "$NEW_CLI" || { say "ABORT: new program missing"; exit 2; }
  test -d "$DATA" || { say "ABORT: data folder missing"; exit 2; }
  for n in $DBS; do
    test -f "$DATA/$n" || { say "ABORT: database missing: $n; nothing done"; exit 2; }
  done
  # Under the lock and after the checks above, so a run they stop removes no old log, and no two
  # runs sweep at once. A sweep that removes less than it should changes no step of the install.
  log_sweep || :
  installed="$STATE/installed-release.json"
  old_cli_src=$src; old_mac_src=$src
  if present "$installed"; then
    test -f "$installed" && ! test -L "$installed" || exit 2
    old_receipt=$(<"$installed") || exit 2
    prior=$(receipt_parts "$installed" installed) || exit 2
    local ch mh bh
    read -r old_cli_src old_mac_src ch mh bh <<< "$prior"
    verified=$(release_receipt "$src" "$CLI" "$APP" "$ios" | receipt_parts /dev/stdin) || exit 2
    test "$verified" = "$src $ios $ch $mh $bh" || { say 'ABORT: installed bytes differ from receipt'; exit 2; }
    test "$ch" != "$cli_hash" || cli_change=0
    test "$mh $bh" != "$mac_hash $bundle_hash" || mac_change=0
    if test "$cli_change:$mac_change" = 0:0; then
      app_observed || { say 'No Mac parts changed; app not confirmed running'; exit 8; }
      say 'No Mac parts changed'; return 0
    fi
    if test "$mac_change" = 0 && compatible_sources "$old_mac_src" "$src"; then plan=cli; fi
    if test "$cli_change" = 0 && compatible_sources "$old_cli_src" "$src"; then plan=app; fi
  fi
  if test "$plan" != cli; then
  app_runs || { say "ABORT: the app is not running at start; nothing done"; exit 2; }
  fi
  # Every stop from the ask on and before the swap calls this: `open -g` changes nothing for an
  # app that runs, and the board must never be left closed by an install that did nothing.
  # Fails only when `open` fails; then the stop ends with 8. After a short wait the log says
  # whether the old app runs.
  reopen() {
    test "$plan" != cli || return 0
    keeper_warning 'old app could not be confirmed running'
    if open -g "$APP"; then say "Opened the old app again"; else say "COULD NOT open the old app again"; return 1; fi
    sleep 5
    app_observed
    case $? in
      0) OLD_OPEN=1; say "The old app runs again"
         keeper_restore || keeper_warning 'could not restore the watcher' ;;
      1) say "The old app is not seen running" ;;
      *) say "The old app's state cannot be read" ;;
    esac
  }
  # Only before journal publication. An interrupted backup keeps its marker
  # and any copies already made, never a premature completion record.
  require_closed() {
    test "$plan" != cli || return 0
    if test -n "$watch_file" && test -f "$watch_file" && ! test -L "$watch_file"; then
      read -r APP_STATUS SEEN_AT < "$watch_file"
    else
      app_or_its_pid_runs || return 0
      SEEN_AT=$(date -u +%H:%M:%SZ)
    fi
    local why='the app was opened again during the backup; nothing swapped (backup kept)'
    case "$1" in
      quit) why='the app was seen again after the quit; nothing done' ;;
      staging) why='the app was opened again while the new parts were staged; nothing swapped (backup kept)' ;;
    esac
    if test "$APP_STATUS" != 0; then
      UNKNOWN_AT=$SEEN_AT SEEN_AT=''
      why='could not tell whether the app is open; nothing swapped'
    fi
    printf '%s ABORT: %s\n' "${SEEN_AT:-$UNKNOWN_AT}" "$why" >> "$LOG"
    if test "$1" = staging; then discard_transaction_dirs; fi
    reopen || exit 8
    exit 3
  }
  check_interruption() {
    if test -n "$watch_file" && present "$watch_file"; then require_closed backup; fi
  }
  quit_start=$SECONDS
  if test "$plan" != cli; then
  local limit=$WAIT_LIMIT_S line
  # The app's own pids, so its quit is seen only when they no longer run.
  local listed
  # Without these pids the quit could be taken from Launch Services alone; read once more, then stop
  # before the ask, while nothing has changed.
  listed="$(app_lines 2>/dev/null)" || listed="$(app_lines 2>/dev/null)" || {
    say "ABORT: the process list cannot be read, so the app's quit could not be seen; nothing done"
    exit 2
  }
  APP_PIDS=''
  while read -r line; do test -z "$line" || APP_PIDS+="${line%% *} "; done <<< "$listed"
  OLD_OPEN=0 SEEN_AT='' UNKNOWN_AT='' INSTALL_STAGE=quit
  keeper_pause || { keeper_say "ABORT: cannot confirm crash keeper paused; nothing swapped"; exit 2; }
  trap 'stop_notice; lock_release' EXIT
  start_notice || :
  if ! ask_app; then
    say 'Automatic update request unavailable; waiting for a hand quit'
    limit=$HAND_QUIT_LIMIT_S
  fi
  say "WAITING for the app to quit"
  waited=0
  while app_or_its_pid_runs; do
    sleep 2
    waited=$((waited + 2))
    if test "$waited" -ge "$limit"; then
      say "GAVE UP after ${limit}s; nothing done"
      # A second app must not start on the databases the old process may still be closing.
      if { app_state; test "$?" = 1; } && old_app_pid_runs; then
        keeper_warning 'old app process may still be running'
        say "The app is not listed, but the old app's process may still run; it is not opened again"
        exit 3
      fi
      reopen || exit 8
      exit 3
    fi
  done
  # The quit must hold: an app seen again within a few seconds was a restart, not a quit.
  for _ in 1 2 3; do
    sleep 2
    require_closed quit
  done
  say "APP QUIT seen after ${waited}s"
  index=0
  changes=''
  for db in $DBS; do
    if test -z "${marks[index]}" || ! now=$(backup_metadata "$DATA/$db"); then state=unknown
    elif test "$now" = "${marks[index]}"; then state=same; same=$((same + 1))
    else state=changed; fi
    changes="$changes $db=$state"
    index=$((index + 1))
  done
  changes="metadata-unchanged=$same$changes"
  # Another process of the app's file may take one of these pids now.
  APP_PIDS=''
  old_bundle_count
  fi

  INSTALL_STAGE="backup: preparation"
  backup_start=$SECONDS
  # Refuse a replaced backup destination after the quit wait; it does not own the lock.
  if ! backups_dir_resolve install; then
    say "ABORT: $WHY; nothing changed"
    reopen || exit 8
    exit 2
  fi
  test "$(stage_id "$BACKUPS_REAL")" = "$backup_id" || { reopen || exit 8; exit 7; }
  /usr/bin/perl -e 'open my $d,"<&=9" or exit 1; my @a=stat($d); my @b=lstat($ARGV[0]); exit !(@a && @b && $a[0]==$b[0] && $a[1]==$b[1])' "$STATE" || { reopen || exit 8; exit 7; }
  # Recheck inputs after the quit wait.
  if present "$installed"; then
    test -f "$installed" && ! test -L "$installed" && test "$(<"$installed")" = "$old_receipt" || { reopen || exit 8; exit 2; }
  else test -z "$old_receipt" || { reopen || exit 8; exit 2; }; fi
  test "$(receipt_parts "$4")" = "$incoming" && verify_incoming "$4" "$NEW_CLI" "$NEW_APP" || { reopen || exit 8; exit 2; }
  STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
  # A folder without a whole stamp in its name is one no later run reads as this script's own.
  if ! [[ $STAMP =~ $STAMP_RE ]]; then
    say "ABORT: cannot make a backup stamp; nothing changed"
    reopen || exit 8
    exit 4
  fi
  B="$BACKUPS/stable-$STAMP"
  mkdir -m 700 -- "$B" || { say "ABORT: cannot make backup folder"; reopen || exit 8; exit 4; }
  # Its device and inode, so this install removes only the folder it made.
  OWN_B_ID="$(stat_id "$B")" || OWN_B_ID=''
  # The partner word is the fixed name the marker format asks for; no such folder is made.
  if ! marker_write "$B" backup "$STAMP" "$INSTALL_ID" "prev-$STAMP" "${DBS// /,}"; then
    say "ABORT: cannot write the backup marker; nothing changed"
    reopen || exit 8
    exit 4
  fi
  ok=1
  if test "$plan" != cli; then watch_file="$B/.reopened-$INSTALL_ID"; fi
  require_closed backup
  for n in $DBS; do
    f="$DATA/$n"
    INSTALL_STAGE="backup: $n copy"
    if backup_database "$f" "$B/$n" && require_closed backup &&
      INSTALL_STAGE="backup: $n integrity check" &&
      integrity=$(backup_read sqlite3 -readonly "$B/$n" 'PRAGMA integrity_check;') && test "$integrity" = ok; then
      require_closed backup
      INSTALL_STAGE="backup: $n text index"
      # On the copy only, and before the backup is published as complete.
      text_index_check "$B/$n"
      local index_result=$?
      check_interruption
      case "$index_result" in
        0)
          if test "$TI" = checked; then
            say "backup ok: $n ($(stat -f %z "$B/$n") bytes; text index checked)"
          else
            say "backup ok: $n ($(stat -f %z "$B/$n") bytes; text index not checked for this format: no nodes_fts)"
          fi ;;
        1)
          say "BACKUP FAILED: $n: $WHY"
          ok=0
          break ;;
        *)
          say "CHECK BROKEN: $n: $WHY. This is a fault of the check, not a proven bad backup"
          ok=0
          break ;;
      esac
    else
      check_interruption
      say "BACKUP FAILED: $n"
      ok=0
      break
    fi
    require_closed backup
  done
  if test "$ok" = 1; then
    INSTALL_STAGE="backup: other files"
    backup_read rsync -a --no-specials \
      --exclude '*.db' --exclude '*.db-wal' --exclude '*.db-shm' --exclude '*.db-journal' \
      --exclude '*.token' --exclude '*.sock' --exclude '*.socket' \
      --exclude "/$MARKER_NAME" --exclude "/$MARKER_NAME.tmp" \
      --exclude "/$COMPLETE_NAME" --exclude "/$COMPLETE_NAME.tmp" \
      --exclude "/$HELD_NAME" --exclude "/$HELD_NAME.tmp" \
      "$DATA/" "$B/" || { check_interruption; say "BACKUP FAILED: rsync"; ok=0; }
  fi
  watch_file=''
  if test "$ok" != 1; then
    say "ABORT before swap: nothing changed"
    reopen || exit 8
    exit 4
  fi
  # Every copy passed its check: only now is the backup published as complete.
  INSTALL_STAGE="backup: completion"
  if ! publish_complete "$B" "$INSTALL_ID"; then
    say "ABORT before swap: cannot mark the backup complete; nothing changed"
    reopen || exit 8
    exit 4
  fi
  say "BACKUP DONE: $B"
  swap_start=$SECONDS

  # The backup takes minutes. An app opened again meanwhile must not have its bundle moved.
  require_closed backup
  INSTALL_STAGE=staging
  local had=0 stage_app=$APP stage_cli=$CLI
  if present "$installed"; then had=1; fi
  transaction_paths
  local stage_failed='ABORT: cannot stage the new parts; nothing changed'
  mkdir -m 700 -- "$TX_RECORD" "$TX_APP" "$TX_CLI" || { say "$stage_failed"; reopen || exit 8; exit 5; }
  if test "$plan" != cli; then stage_app="$TX_APP/new.app"; ditto "$NEW_APP" "$stage_app" || { say "$stage_failed"; discard_transaction_dirs; reopen || exit 8; exit 5; }; fi
  require_closed staging
  if test "$plan" != app; then stage_cli="$TX_CLI/new"; cp -p "$NEW_CLI" "$stage_cli" || { say "$stage_failed"; discard_transaction_dirs; reopen || exit 8; exit 5; }; fi
  require_closed staging
  verify_incoming "$4" "$stage_cli" "$stage_app" && test "$(receipt_parts "$4")" = "$incoming" || { say "$stage_failed"; discard_transaction_dirs; reopen || exit 8; exit 5; }
  test "$plan" = app || old_cli_src=$src
  test "$plan" = cli || old_mac_src=$src
  printf '{"format":1,"hylla_source_commit":"%s","mac_source_commit":"%s","hylla_sha256":"%s","mac_program_sha256":"%s","mac_bundle_sha256":"%s","ios_build_number":"%s"}\n' "$old_cli_src" "$old_mac_src" "$cli_hash" "$mac_hash" "$bundle_hash" "$ios" > "$TX_RECORD/new" || { say "$stage_failed"; discard_transaction_dirs; reopen || exit 8; exit 5; }
  local aid cid rid
  aid=$(stage_id "$TX_APP") && cid=$(stage_id "$TX_CLI") && rid=$(stage_id "$TX_RECORD") || { say "$stage_failed"; reopen || exit 8; exit 5; }
  # Staging takes time. An app opened meanwhile must not have its bundle moved, and must not be
  # taken for the new app after the swap.
  require_closed staging
  printf '%s %s %s %s %s %s\n' "$INSTALL_ID" "$plan" "$had" "$aid" "$cid" "$rid" > "$TX_RECORD/journal" && ln "$TX_RECORD/journal" "$JOURNAL" || { say "$stage_failed"; discard_transaction_dirs; reopen || exit 8; exit 5; }
  # What the live check compares with: the control socket and the refusal file before the new app
  # can start, and the moment of the swap.
  INSTALL_STAGE=swap
  LIVE_SOCKET_BEFORE="$(socket_mark)"
  LIVE_REFUSAL_BEFORE="$(refusal_marks)"
  LIVE_PUBLISH_S="$(clock_s)"
  if ! { { test "$plan" = cli || publish_component "$TX_APP" "$APP" "$stage_app"; } &&
     { test "$plan" = app || publish_component "$TX_CLI" "$CLI"; } &&
     verify_incoming "$4" "$CLI" "$APP" && publish_component "$TX_RECORD" "$installed" &&
     { test "$plan" = cli || present "$STATE/keeper-paused/new-app" || mkdir "$STATE/keeper-paused/new-app"; } &&
     mv -- "$JOURNAL" "$STATE/.install-reopen"; }; then
    say 'Publication incomplete; restoring the prior release'
    recover_transaction && reopen
    exit 6
  fi
  INSTALL_STAGE=reopen
  local reopen_rc=0 own_rc=0
  test "$plan" = cli || live_wait_past_swap
  finish_reopen || reopen_rc=$?
  if test "$reopen_rc" != 0; then
    test "$plan" = cli || keeper_warning "reopen did not finish (code $reopen_rc)"
    local held=''
    test "$plan" = cli || held="the old app in $TX_APP/old"
    test "$plan" = app || held="${held:+$held, }the old program in $TX_CLI/old"
    test "$had" = 0 || held="$held, the prior receipt in $TX_RECORD/old"
    if test "$reopen_rc" = 6; then
      say "Release published; the pending record or the stage folders are not as recorded, or their removal failed (code 6). Look by hand. What this install replaced was held here, and may be partly removed: $held"
    else
      say "Release published; the reopen did not finish (code $reopen_rc). What this install replaced is still held: $held. Run --recover: it tries the reopen again and restores nothing"
    fi
    exit "$reopen_rc"
  fi
  live_start=$SECONDS
  if test "$plan" != cli; then
    closed=$((live_start - quit_start))
    finish_notice 'Hylla is back.'
  fi
  say "SWAP PASS: new app running; the old app and program are removed"
  # A program-only install starts no new app, so nothing has opened the data with the new code:
  # the older folders may go, this install's backup stays.
  if test "$plan" = cli; then
    live_tell "LIVE CHECK not run: no new app was started; the backup is kept: $B"
    install_clean_up
    return 0
  fi
  # Nothing is removed until the live databases the new app opened pass their checks. On a
  # failure every folder stays, this install's backup is held when the check proved damage, and the
  # install still ends 0.
  if ! live_checks_all; then
    keeper_warning 'live check failed; check the live databases before recovery'
    live_failed "$backup_id"
    return 0
  fi
  say "LIVE CHECK PASSED: $LIVE_PASSED; integrity, foreign keys, schema version, rows"
  keeper_resume
  INSTALL_REASON="the live databases passed their checks"
  # The clean-up reads this install's backup again from disk and removes no older folder unless
  # it passes every check. This install's backup goes only after the older folders.
  install_clean_up
  if test "$CLEAN_RC" != 0; then return 0; fi
  if ! live_app_same "$LIVE_APP_PID"; then
    live_failed "$backup_id"
    return 0
  fi
  remove_start=$SECONDS
  own_backup_remove || own_rc=$?
  case "$own_rc" in
    0) say "Removed this install's backup: $B; the live databases passed their checks" ;;
    9) live_tell "BACKUP KEPT: $WHY. The backup is kept: $B" ;;
    *) live_tell "BACKUP REMOVAL FAILED: $B may be partly removed. What is left with its marker reads as an incomplete backup of ours, which the next passed install removes" ;;
  esac
  return 0
}

usage() {
  echo "usage: $0 <new Hylla.app> <new hylla program> <log file, or \"\"> <release receipt> <expected team>" >&2
  echo "       $0 --recover" >&2
  echo "       $0 --clean-only [--offer-unmarked]" >&2
}

main() {
  local a clean=0 offer=0
  if test "${1:-}" = --recover; then test "$#" = 1 || return 64; recover_entry; return $?; fi
  case "${1:-}" in
    --*)
      for a in "$@"; do
        case "$a" in
          --clean-only) clean=1 ;;
          --offer-unmarked) offer=1 ;;
          *) usage; exit 64 ;;
        esac
      done
      if test "$clean" != 1; then usage; exit 64; fi
      clean_only_main "$offer"
      exit $?
      ;;
  esac
  if test "$#" -ne 5 || ! [[ $5 =~ ^[A-Z0-9]{10}$ ]]; then
    usage
    exit 64
  fi
  # Bash locals are visible to the install stages. Closed is the conservative
  # quit-request through confirmed reopen window, zero for a CLI-only update.
  local changes=metadata-unchanged=n/a start=$SECONDS quit_start='' backup_start='' swap_start='' live_start=''
  local cleanup_start='' remove_start='' summary_start end closed=0
  install_main "$1" "$2" "$3" "$4" "$5" || return $?
  # The install is done: what the summary says never changes the exit code.
  summary_start=$SECONDS
  held_summary || :
  end=$SECONDS
  # A skipped stage takes zero seconds, including on a no-change install.
  remove_start=${remove_start:-$summary_start}
  cleanup_start=${cleanup_start:-$remove_start}
  live_start=${live_start:-$cleanup_start}
  swap_start=${swap_start:-$live_start}
  backup_start=${backup_start:-$swap_start}
  quit_start=${quit_start:-$backup_start}
  say "STAGE SECONDS: plan=$((quit_start-start)) quit=$((backup_start-quit_start))" \
    "backup=$((swap_start-backup_start)) swap=$((live_start-swap_start)) live=$((cleanup_start-live_start))" \
    "cleanup=$((remove_start-cleanup_start)) remove=$((summary_start-remove_start)) summary=$((end-summary_start))" \
    "closed=$closed total=$((end-start)) $changes" || :
}

# Sourcing (the tests do) defines the functions and runs nothing.
if test "${BASH_SOURCE[0]}" = "$0"; then
  main "$@"
fi
