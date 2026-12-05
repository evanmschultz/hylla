//! `lane land`: push the proven commit, open or reuse its pull request, merge it, and check main.
//!
//! `gh` and `cargo` are stubs on PATH, and every test first proves they are the ones found. The
//! stub `gh` keeps pull requests as files and merges into the bare `origin` through the seed clone;
//! the stub `cargo` prints the proof line a test wrote. Nothing reaches the network or the real gh.
//! Origin's URL reads as a GitHub repository, rewritten by `insteadOf` to the bare `origin`, so the
//! stub can check that every call names it with `--repo`.

use crate::common;

use std::fs;

use camino::Utf8PathBuf;
use common::{Fixture, REFUSED, code, run_ok, stderr, stdout};
use hylla_lane::free::{POLICY, Policy};

mod batch;

const FIELDS: &str = "number,state,headRefOid,baseRefName,baseRefOid,isCrossRepository,mergeCommit";

/// The repository origin's URL names, as `lane land` passes it to gh.
const REPO: &str = "github.invalid/o/r";
const URL: &str = "https://github.invalid/o/r.git";

/// The stub gh. `__ORIGIN__` and `__SEED__` are filled in by the fixture. Knobs, as files in
/// `$STUB_DIR`: `merge-fails` (its text, or `merge refused` when empty, is the merge's error), `base-oid` (the base every read shows), `view-head` (the head
/// `pr view` shows), `view-head.<n>` (the head the n-th `pr view` shows), `main-moves` (main gets a commit just before the merge), `merge-swapped`
/// (the merge has H as first parent), `merge-arms-auto` (the merge only arms auto-merge),
/// `mergeable` (what `pr view --json=mergeable` says, `MERGEABLE` when absent), `mergeable-fails`
/// (its text is that read's error), `list-fails.<k>` (its text is the k-th `pr list`'s error),
/// `run-jobs` (what `run view --json=attempt,jobs` prints, `{"jobs":[]}` when absent), `run-view-fails`
/// (its text is that read's error), `runs` (what `run list` prints, `[]` when absent),
/// `run-list-fails` and `run-cancel-fails` (each's text is that call's error); and
/// `prs/<n>/pinned` keeps a pull request's head from following its branch. A merge of a pull
/// request from a `batch-` branch marks every other open pull request whose head main now holds
/// as merged, as GitHub does, unless `no-indirect.<n>` names it. `pr close` closes one. `pr list`
/// with no `--head` lists the pull requests from every branch, into `--base` when given. Each
/// pull request shows the body `pr create` gave it, or `prs/<n>/body`.
const GH: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$STUB_DIR/gh.log"
case "$*" in *" --repo=github.invalid/o/r") ;; *) echo "stub gh: the last argument is not --repo" >&2; exit 2;; esac
G=/opt/homebrew/bin/git
ORIGIN='__ORIGIN__'
SEED='__SEED__'
store="$STUB_DIR/prs"
mkdir -p "$store"
field() { cat "$store/$1/$2" 2>/dev/null; }
opt() { key="$1"; shift; for a in "$@"; do case "$a" in --"$key"=*) printf '%s' "${a#--"$key"=}";; esac; done; }
live_head() {
  if [ "$(field "$1" state)" = OPEN ] && [ ! -f "$store/$1/pinned" ]; then
    h=$("$G" --git-dir="$ORIGIN" rev-parse --verify -q "refs/heads/$(field "$1" branch)") && printf '%s\n' "$h" > "$store/$1/head"
  fi
  field "$1" head
}
json() {
  m=$(field "$1" merge)
  if [ -n "$m" ]; then mc="{\"oid\":\"$m\"}"; else mc=null; fi
  b=$("$G" --git-dir="$ORIGIN" rev-parse -q --verify "refs/heads/$(field "$1" base)")
  [ -f "$STUB_DIR/base-oid" ] && b=$(cat "$STUB_DIR/base-oid")
  h=$(live_head "$1")
  if [ -n "$2" ]; then
    v=$(( $(cat "$STUB_DIR/view.count" 2>/dev/null || echo 0) + 1 )); echo "$v" > "$STUB_DIR/view.count"
    [ -f "$STUB_DIR/view-head" ] && h=$(cat "$STUB_DIR/view-head")
    [ -f "$STUB_DIR/view-head.$v" ] && h=$(cat "$STUB_DIR/view-head.$v")
  fi
  body=$(field "$1" body | sed 's/\\/\\\\/g; s/"/\\"/g')
  printf '{"number":%s,"state":"%s","headRefName":"%s","headRefOid":"%s","baseRefName":"%s","baseRefOid":"%s","isCrossRepository":%s,"mergeCommit":%s,"body":"%s"}' \
    "$1" "$(field "$1" state)" "$(field "$1" branch)" "$h" "$(field "$1" base)" "$b" "$(field "$1" cross)" "$mc" "$body"
}
numbers() { ls "$store" | sort -n; }
case "$1 $2" in
"pr list")
  k=$(( $(cat "$STUB_DIR/list.count" 2>/dev/null || echo 0) + 1 )); echo "$k" > "$STUB_DIR/list.count"
  [ -f "$STUB_DIR/list-fails.$k" ] && { cat "$STUB_DIR/list-fails.$k" >&2; exit 1; }
  shift 2
  want=$(opt head "$@"); state=$(opt state "$@"); into=$(opt base "$@")
  sep=''; printf '['
  for n in $(numbers); do
    [ -z "$want" ] || [ "$(field "$n" branch)" = "$want" ] || continue
    [ -z "$into" ] || [ "$(field "$n" base)" = "$into" ] || continue
    s=$(field "$n" state)
    case "$state" in all) ;; merged) [ "$s" = MERGED ] || continue;; open) [ "$s" = OPEN ] || continue;; esac
    printf '%s' "$sep"; json "$n"; sep=','
  done
  printf ']\n';;
"pr create")
  shift 2
  branch=$(opt head "$@")
  for n in $(numbers); do
    if [ "$(field "$n" branch)" = "$branch" ] && [ "$(field "$n" state)" = OPEN ] && [ "$(field "$n" cross)" = false ]; then echo "a pull request already exists" >&2; exit 1; fi
  done
  h=$("$G" --git-dir="$ORIGIN" rev-parse --verify -q "refs/heads/$branch") || { echo "no remote branch" >&2; exit 1; }
  n=$(( $(numbers | tail -n 1) + 1 ))
  mkdir -p "$store/$n"
  printf 'OPEN\n' > "$store/$n/state"; printf '%s\n' "$branch" > "$store/$n/branch"
  opt base "$@" > "$store/$n/base"; printf 'false\n' > "$store/$n/cross"; printf '%s\n' "$h" > "$store/$n/head"
  opt body "$@" > "$store/$n/body"
  echo "https://github.invalid/o/r/pull/$n";;
"pr view")
  case "$*" in
  *--json=mergeable" "*)
    [ -f "$STUB_DIR/mergeable-fails" ] && { cat "$STUB_DIR/mergeable-fails" >&2; exit 1; }
    m=MERGEABLE; [ -f "$STUB_DIR/mergeable" ] && m=$(cat "$STUB_DIR/mergeable")
    printf '{"mergeable":"%s"}\n' "$m";;
  *--json=autoMergeRequest*)
    if [ -f "$store/$3/auto" ]; then echo '{"autoMergeRequest":{"mergeMethod":"MERGE"}}'; else echo '{"autoMergeRequest":null}'; fi;;
  *) json "$3" view; echo;;
  esac;;
"pr merge")
  n="$3"; shift 3
  case "$*" in *--disable-auto*) rm -f "$store/$n/auto"; echo "auto-merge off"; exit 0;; esac
  [ -f "$STUB_DIR/merge-fails" ] && { m=$(cat "$STUB_DIR/merge-fails"); echo "${m:-merge refused}" >&2; exit 1; }
  if [ -f "$STUB_DIR/merge-arms-auto" ]; then printf 'MERGE\n' > "$store/$n/auto"; echo "auto-merge armed"; exit 0; fi
  [ "$(field "$n" state)" = OPEN ] || { echo "not open" >&2; exit 1; }
  [ "$(live_head "$n")" = "$(opt match-head-commit "$@")" ] || { echo "head moved" >&2; exit 1; }
  h=$(field "$n" head)
  if [ -f "$STUB_DIR/main-moves" ]; then
    ( cd "$SEED" && "$G" fetch -q origin && "$G" checkout -q main && "$G" reset -q --hard origin/main \
      && echo moved > moved.txt && "$G" add moved.txt && "$G" -c commit.gpgsign=false commit -qm "chore: main moves" \
      && "$G" push -q origin main ) >&2 || exit 1
  fi
  if [ -f "$STUB_DIR/merge-swapped" ]; then
    ( cd "$SEED" && "$G" fetch -q origin && "$G" checkout -q --detach "$h" \
      && "$G" -c commit.gpgsign=false merge -q --no-ff -m "Merge pull request #$n" origin/main && "$G" push -q origin HEAD:main ) >&2 || exit 1
  else
    ( cd "$SEED" && "$G" fetch -q origin && "$G" checkout -q main && "$G" reset -q --hard origin/main \
      && "$G" -c commit.gpgsign=false merge -q --no-ff -m "Merge pull request #$n" "$h" && "$G" push -q origin main ) >&2 || exit 1
  fi
  "$G" -C "$SEED" rev-parse HEAD > "$store/$n/merge"
  printf 'MERGED\n' > "$store/$n/state"
  case "$(field "$n" branch)" in batch-*)
    for k in $(numbers); do
      [ "$(field "$k" state)" = OPEN ] || continue
      [ -f "$STUB_DIR/no-indirect.$k" ] && continue
      kh=$(live_head "$k")
      "$G" --git-dir="$ORIGIN" merge-base --is-ancestor "$kh" refs/heads/main && printf 'MERGED\n' > "$store/$k/state"
    done;;
  esac
  echo "merged #$n";;
"pr close")
  live_head "$3" > /dev/null
  printf 'CLOSED\n' > "$store/$3/state"
  echo "closed #$3";;
"run view")
  [ -f "$STUB_DIR/run-view-fails" ] && { cat "$STUB_DIR/run-view-fails" >&2; exit 1; }
  if [ -f "$STUB_DIR/run-jobs" ]; then cat "$STUB_DIR/run-jobs"; else echo '{"jobs":[]}'; fi;;
"run list")
  [ -f "$STUB_DIR/run-list-fails" ] && { cat "$STUB_DIR/run-list-fails" >&2; exit 1; }
  if [ -f "$STUB_DIR/runs" ]; then cat "$STUB_DIR/runs"; else echo '[]'; fi;;
"run cancel")
  [ -f "$STUB_DIR/run-cancel-fails" ] && { cat "$STUB_DIR/run-cancel-fails" >&2; exit 1; }
  echo "Request to cancel workflow $3 submitted.";;
*)
  echo "stub gh: unknown call $*" >&2; exit 2;;
esac
"#;

/// The stub cargo: logs its folder and argv. A rules install prints its list and question, names
/// the path in `install.changed` as changed when that file exists, logs the line it reads on
/// stdin and says it wrote nothing; any answer but yes fails as the install does. Any other call prints the proof the test wrote for this call
/// (`proof.<n>` for the n-th call when present, else `proof`); with `proof.<n>.signal` the n-th
/// call kills itself, as a cargo whose xtask was replaced under it can end. With `origin-moves.<n>`, the
/// n-th call puts a new commit on origin's main through the seed clone and fetches it into the
/// main checkout, as another session's landing and fetch would while the proof runs. With
/// `run.<n>`, a proof call numbered n first runs that file with sh. `__HEAD__` in a proof line stands for the
/// call's last argument, the commit it judges. A
/// `gate-overlap` call is logged to `overlap.log` instead, takes no cargo number, and prints
/// `overlap.out` (`gate-overlap: none` when absent) with the exit in `overlap.code` (0 when absent);
/// with `overlap-run.<k>`, the k-th `gate-overlap` call first runs that file with sh.
/// Cleanup calls never start a worker. They exit zero unless `cleanup-error` names a failure.
const CARGO: &str = r#"#!/bin/sh
case "$*" in *" gate-overlap "*)
  printf '%s|%s\n' "$PWD" "$*" >> "$STUB_DIR/overlap.log"
  k=$(( $(cat "$STUB_DIR/overlap.count" 2>/dev/null || echo 0) + 1 )); echo "$k" > "$STUB_DIR/overlap.count"
  [ -f "$STUB_DIR/overlap-run.$k" ] && { sh "$STUB_DIR/overlap-run.$k" >&2 || exit 3; }
  if [ -f "$STUB_DIR/overlap.out" ]; then cat "$STUB_DIR/overlap.out"; else echo "gate-overlap: none"; fi
  exit "$(cat "$STUB_DIR/overlap.code" 2>/dev/null || echo 0)";;
esac
n=$(( $(cat "$STUB_DIR/cargo.count" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$STUB_DIR/cargo.count"
printf '%s|%s\n' "$PWD" "$*" >> "$STUB_DIR/cargo.log"
case "$*" in *"constitution install"*)
  echo "constitution install will write, in $PWD:"
  [ -f "$STUB_DIR/install.changed" ] && echo "  changed since the last install: will be replaced: $(cat "$STUB_DIR/install.changed")"
  echo "Type yes to write them:"
  read -r answer; printf '%s\n' "$answer" >> "$STUB_DIR/install.stdin"
  [ "$answer" = yes ] || { echo "constitution install not accepted; nothing written" >&2; exit 1; }
  echo "constitution install: wrote 0 files"; exit 0;;
*" -- lane-cleanup "*)
  if [ -f "$STUB_DIR/cleanup-error" ]; then
    cat "$STUB_DIR/cleanup-error" >&2
    exit 1
  fi
  exit 0;;
esac
if [ -f "$STUB_DIR/origin-moves.$n" ]; then
  G=/opt/homebrew/bin/git
  ( cd '__SEED__' && "$G" fetch -q origin && "$G" checkout -q main && "$G" reset -q --hard origin/main \
    && echo moved > moved.txt && "$G" add moved.txt && "$G" -c commit.gpgsign=false commit -qm "chore: main moves" \
    && "$G" push -q origin main ) >&2 || exit 3
  "$G" fetch -q origin >&2 || exit 3
fi
[ -f "$STUB_DIR/run.$n" ] && { sh "$STUB_DIR/run.$n" >&2 || exit 3; }
[ -f "$STUB_DIR/proof.$n.signal" ] && kill -KILL $$
f="$STUB_DIR/proof.$n"
[ -f "$f.out" ] || f="$STUB_DIR/proof"
for a in "$@"; do last="$a"; done
sed "s/__HEAD__/$last/g" "$f.out"
[ -f "$f.err" ] && cat "$f.err" >&2
exit "$(cat "$f.code")"
"#;

struct Land {
    fx: Fixture,
    lane: Utf8PathBuf,
    head: String,
}

fn install(fx: &Fixture, name: &str, text: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    let path = fx.bin.join(name);
    fs::write(&path, text).expect("stub");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

impl Land {
    /// A lane `feat-l` with one commit, the stubs in place and proven to be what PATH finds.
    fn new() -> Self {
        let fx = Fixture::new();
        install(
            &fx,
            "gh",
            &GH.replace("__ORIGIN__", fx.origin.as_str())
                .replace("__SEED__", fx.seed.as_str()),
        );
        install(&fx, "cargo", &CARGO.replace("__SEED__", fx.seed.as_str()));
        install(
            &fx,
            "hylla-build",
            r#"#!/bin/sh
[ "$1" = --root ] && [ "$3" = inspect-owner ] || exit 1
if [ -f "$4/.hylla-build-owner" ]; then
    exec /bin/cat "$4/.hylla-build-owner"
fi
printf 'null\n'
"#,
        );
        let found = stdout(&run_ok(
            fx.cmd("/bin/sh", &fx.base)
                .args(["-c", "command -v gh; command -v cargo"]),
        ));
        assert_eq!(
            found,
            format!("{}\n{}\n", fx.bin.join("gh"), fx.bin.join("cargo")),
            "gh and cargo must be the stubs"
        );
        fx.git(&fx.origin, &["config", "core.logAllRefUpdates", "always"]);
        fx.git(&fx.root, &["config", "remote.origin.url", URL]);
        let rewrite = format!("url.{}.insteadOf", fx.origin);
        fx.git(&fx.root, &["config", &rewrite, URL]);
        let lane = fx.make_lane("feat-l");
        let head = fx.commit_in(&lane, "c.txt", "c\n");
        let land = Self { fx, lane, head };
        land.proof(
            &format!("gate-proof: landable {} receipt /r base /b", land.head),
            0,
        );
        land
    }

    fn proof(&self, line: &str, exit: i32) {
        self.proof_file("proof", line, exit);
    }

    /// The proof the n-th cargo call prints.
    fn proof_at(&self, n: u32, line: &str, exit: i32) {
        self.proof_file(&format!("proof.{n}"), line, exit);
    }

    /// What the n-th cargo call prints on stderr.
    fn proof_err_at(&self, n: u32, text: &str) {
        fs::write(
            self.fx.stub.join(format!("proof.{n}.err")),
            format!("{text}\n"),
        )
        .expect("err");
    }

    fn proof_file(&self, stem: &str, line: &str, exit: i32) {
        let dir = &self.fx.stub;
        fs::write(dir.join(format!("{stem}.out")), format!("{line}\n")).expect("proof");
        fs::write(dir.join(format!("{stem}.code")), format!("{exit}\n")).expect("code");
    }

    fn land(&self, args: &[&str]) -> std::process::Output {
        let mut all = vec!["land"];
        all.extend_from_slice(args);
        self.fx.lane(&self.lane, &all)
    }

    /// `lane land` with `LANE_TEST_NOW` naming the wall clock's Unix seconds at its start.
    fn land_at(&self, now: u64, args: &[&str]) -> std::process::Output {
        self.fx
            .cmd(common::BIN, &self.lane)
            .arg("land")
            .args(args)
            .env("LANE_TEST_NOW", now.to_string())
            .output()
            .expect("spawn lane")
    }

    fn lines(&self, file: &str) -> Vec<String> {
        fs::read_to_string(self.fx.stub.join(file))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Every gh argv, each checked to end with `--repo` and shown without it.
    fn gh_calls(&self) -> Vec<String> {
        let tail = format!(" --repo={REPO}");
        self.lines("gh.log")
            .into_iter()
            .map(|c| {
                c.strip_suffix(&tail)
                    .unwrap_or_else(|| panic!("gh call without {tail}: {c}"))
                    .to_owned()
            })
            .collect()
    }

    fn knob(&self, name: &str, text: &str) {
        fs::write(self.fx.stub.join(name), text).expect("knob");
    }

    fn cargo_calls(&self) -> Vec<String> {
        self.lines("cargo.log")
    }

    /// Every update origin's ref `name` saw, from its reflog.
    fn ref_updates(&self, name: &str) -> usize {
        fs::read_to_string(self.fx.origin.join("logs/refs/heads").join(name))
            .map(|t| t.lines().count())
            .unwrap_or(0)
    }

    fn origin_ref(&self, name: &str) -> Option<String> {
        let out = self
            .fx
            .cmd("/opt/homebrew/bin/git", &self.fx.origin)
            .args(["rev-parse", "--verify", "-q", &format!("refs/heads/{name}")])
            .output()
            .expect("git");
        out.status.success().then(|| stdout(&out).trim().to_owned())
    }

    fn in_origin_main(&self, commit: &str) -> bool {
        self.fx.git_code(
            &self.fx.origin,
            &["merge-base", "--is-ancestor", commit, "refs/heads/main"],
        ) == 0
    }

    /// A pull request the stub gh already holds.
    fn pr(&self, n: u32, state: &str, head: &str, base: &str) {
        self.pr_from(n, state, head, base, false);
    }

    /// A pull request, from a fork when `cross`.
    fn pr_from(&self, n: u32, state: &str, head: &str, base: &str, cross: bool) {
        let dir = self.fx.stub.join("prs").join(n.to_string());
        fs::create_dir_all(&dir).expect("pr");
        for (file, text) in [
            ("state", state),
            ("branch", "feat-l"),
            ("base", base),
            ("cross", if cross { "true" } else { "false" }),
            ("head", head),
        ] {
            fs::write(dir.join(file), format!("{text}\n")).expect("pr field");
        }
    }

    /// Keeps pull request n's head where the test set it.
    fn pin(&self, n: u32) {
        fs::write(self.fx.stub.join(format!("prs/{n}/pinned")), "").expect("pin");
    }

    fn pr_state(&self, n: u32) -> String {
        fs::read_to_string(self.fx.stub.join(format!("prs/{n}/state")))
            .expect("state")
            .trim()
            .to_owned()
    }

    fn push_by_hand(&self, commit: &str) {
        let spec = format!("{commit}:refs/heads/feat-l");
        self.fx.git(&self.lane, &["push", "-q", "origin", &spec]);
    }

    /// The last line of the main checkout's lane log, in its newest day's file: the file names
    /// are dates, so the greatest name is the newest day.
    fn last_log(&self) -> serde_json::Value {
        let logs = self.fx.main.join(".hylla/logs/lane");
        let day = fs::read_dir(&logs)
            .expect("log")
            .map(|e| e.expect("entry").path())
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .max()
            .expect("day");
        let text = fs::read_to_string(day).expect("read");
        serde_json::from_str(text.lines().last().expect("line")).expect("json")
    }

    fn merged(&self, n: u32) -> String {
        fs::read_to_string(self.fx.stub.join(format!("prs/{n}/merge")))
            .expect("merged")
            .trim()
            .to_owned()
    }
}

fn first_line(out: &std::process::Output) -> String {
    stdout(out).lines().next().unwrap_or_default().to_owned()
}

fn assert_refused(out: &std::process::Output, words: &str) {
    assert_eq!(code(out), REFUSED, "{}\n{}", stdout(out), stderr(out));
    assert!(stderr(out).contains(words), "{}", stderr(out));
}

#[test]
fn refusals_before_the_proof_push_nothing_and_call_neither_gh_nor_cargo() {
    let l = Land::new();
    assert_refused(
        &l.land(&["--as", "astra5c"]),
        "Only a session whose declared agent type is orch may run lane land",
    );
    assert_refused(
        &l.fx.lane(&l.fx.main, &["land", "--as", "orch"]),
        "never go on main",
    );
    l.fx.write(&l.lane, "scratch.txt", "x\n");
    assert_refused(&l.land(&["--as", "orch"]), "uncommitted changes");
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
    assert_eq!(l.origin_ref("feat-l"), None);
}

#[test]
fn a_missing_or_wrong_proof_refuses_before_any_write() {
    let l = Land::new();
    l.proof(
        &format!(
            "gate-proof: missing {}: no changed-job receipt at /x",
            l.head
        ),
        1,
    );
    assert_refused(&l.land(&["--as", "orch"]), "no changed-job receipt at /x");
    l.proof(
        &format!(
            "gate-proof: not-docs-only {}: src/a.rs: not a docs or rules path",
            l.head
        ),
        1,
    );
    assert_refused(
        &l.land(&["--as", "orch", "--docs-only"]),
        "src/a.rs: not a docs or rules path",
    );
    l.proof(&format!("gate-proof: docs-only {} 0 path(s)", l.head), 0);
    assert_refused(
        &l.land(&["--as", "orch", "--docs-only"]),
        "not docs or rules only",
    );
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert_eq!(l.origin_ref("feat-l"), None);
}

#[test]
fn a_proof_line_for_another_commit_or_no_line_is_a_failure_not_a_landing() {
    let l = Land::new();
    l.proof(
        &format!("gate-proof: landable {} receipt /r base /b", "0".repeat(40)),
        0,
    );
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    l.proof("", 0);
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert_eq!(l.origin_ref("feat-l"), None);
}

#[test]
fn a_remote_branch_with_other_commits_refuses_and_is_not_forced() {
    let l = Land::new();
    let other = l.fx.make_lane("other-l");
    let theirs = l.fx.commit_in(&other, "d.txt", "d\n");
    let spec = format!("{theirs}:refs/heads/feat-l");
    l.fx.git(&other, &["push", "-q", "origin", &spec]);
    assert_refused(
        &l.land(&["--as", "orch"]),
        &format!(
            "origin's feat-l holds 1 commit the lane's head {} lacks, and the lane's head holds 1 commit origin's feat-l lacks; nothing was pushed:",
            l.head
        ),
    );
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(theirs.as_str()));
    // Only the read of the branch's pull requests before the push.
    assert_eq!(
        l.gh_calls(),
        vec![format!(
            "pr list --head=feat-l --state=all --limit=200 --json={FIELDS}"
        )]
    );
}

#[test]
fn the_proven_commit_is_pushed_opened_merged_and_checked() {
    let l = Land::new();
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let h = &l.head;
    let m = l.merged(1);
    assert_eq!(first_line(&out), format!("landed {h} as {m} (#1)"));
    assert!(l.in_origin_main(h));
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), h);

    let list = format!("pr list --head=feat-l --state=all --limit=200 --json={FIELDS}");
    let view = format!("pr view 1 --json={FIELDS}");
    assert_eq!(
        l.gh_calls(),
        vec![
            list.clone(),
            list.clone(),
            format!(
                "pr create --base=main --head=feat-l --title=test: set-up --body=Lands {h}: its gate receipt was checked by lane land."
            ),
            list,
            view.clone(),
            view.clone(),
            format!("pr merge 1 --merge --match-head-commit={h}"),
            view,
        ]
    );
    let main = l.fx.main.as_str();
    let proof = format!("{main}|run --locked --quiet --package xtask -- gate-proof {h}");
    assert_eq!(l.cargo_calls(), vec![proof.clone(), proof]);
    for call in l.gh_calls() {
        for bad in ["--admin", "--auto", "--delete-branch", " -d", "--force"] {
            assert!(!call.contains(bad), "{call}");
        }
    }
    assert_eq!(l.ref_updates("feat-l"), 1, "one push, never forced");
    assert_eq!(
        l.origin_ref("feat-l").as_deref(),
        Some(h.as_str()),
        "the branch stays"
    );

    let last = l.last_log();
    assert_eq!(last["command"], "land");
    assert_eq!(last["result"], "done");
    assert_eq!(last["commit"], m.as_str());
    assert_eq!(last["pr"], 1);
}

/// A registered lane build folder, with its owner marker and a cargo build.
fn build_folder(l: &Land, folder: &Utf8PathBuf) {
    fs::create_dir_all(l.lane.join(".hylla")).expect("settings folder");
    fs::write(
        l.lane.join(".hylla/cargo-build.toml"),
        format!("[build]\ntarget-dir = \"{folder}\"\n"),
    )
    .expect("register");
    fs::create_dir_all(folder.join("debug/deps")).expect("folder");
    fs::write(
        folder.join(".hylla-build-owner"),
        serde_json::json!({"worktree": l.lane}).to_string(),
    )
    .expect("owner");
    fs::write(folder.join(".rustc_info.json"), "{}").expect("mark");
}

/// The xtask call freeing `folder` makes under the policy the tool ships with.
fn want_trims(l: &Land, folder: &Utf8PathBuf) -> Vec<String> {
    match POLICY {
        Policy::KeepNewest => vec![format!(
            "{}|run --locked --quiet --package xtask -- lane-cleanup {} {folder} build-trim {folder} --delete",
            l.fx.main, l.lane
        )],
        Policy::Empty => vec![format!(
            "{}|run --locked --quiet --package xtask -- lane-cleanup {} {folder} build-empty {folder} --delete --skip-busy",
            l.fx.main, l.lane
        )],
    }
}

/// The cargo calls that asked for scoped build-trim or build-empty.
fn trims(l: &Land) -> Vec<String> {
    l.cargo_calls()
        .into_iter()
        .filter(|c| c.contains("build-trim") || c.contains("build-empty"))
        .collect()
}

#[test]
fn landing_preserves_its_result_when_cleanup_does_not_run() {
    for (keep, child_error) in [
        (false, None),
        (
            false,
            Some("cleanup scope refused: the registration changed"),
        ),
        (true, None),
    ] {
        let l = Land::new();
        let folder = l.fx.builds.join("hylla-build-wt-feat-l");
        build_folder(&l, &folder);
        if let Some(error) = child_error {
            l.knob("cleanup-error", error);
        }
        let mut args = vec!["--as", "orch"];
        if keep {
            args.push("--keep-build");
        }
        let out = l.land(&args);
        assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
        assert!(l.in_origin_main(&l.head));
        assert!(folder.join(".rustc_info.json").is_file());
        let text = stdout(&out);
        if keep {
            assert!(trims(&l).is_empty(), "{:?}", trims(&l));
            assert!(
                text.contains("build output: left, as --keep-build asks"),
                "{text}"
            );
        } else {
            assert_eq!(trims(&l), want_trims(&l, &folder));
            let line = text
                .lines()
                .find(|t| t.starts_with(&format!("build output: {folder} left: ")))
                .unwrap_or_else(|| panic!("cleanup failure not reported: {text}"));
            let why = child_error.unwrap_or("cleanup worker did not consume its request");
            assert!(line.contains(why), "{line}");
            assert!(
                !text.contains("kept the newest build of each artifact"),
                "{text}"
            );
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn cleanup_verifier_requires_the_installed_operation_and_a_clean_landed_lane() {
    use std::time::{Duration, Instant};

    let l = Land::new();
    let folder = l.fx.builds.join("hylla-build-wt-feat-l");
    build_folder(&l, &folder);
    let verify = |op: &str, expected: Option<&str>| {
        let errors = l.fx.stub.join("verdict");
        let mut child =
            l.fx.cmd(common::BIN, &l.fx.main)
                .args([
                    "check-cleanup-request-scope",
                    l.fx.main.as_str(),
                    l.lane.as_str(),
                    folder.as_str(),
                    op,
                    folder.as_str(),
                ])
                .stdin(std::process::Stdio::null())
                .stderr(fs::File::create(&errors).unwrap())
                .spawn()
                .unwrap();
        let start = Instant::now();
        assert!(
            hylla_lane::free::wait_bounded(
                &mut child,
                Duration::from_secs(10),
                &mut || std::thread::sleep(Duration::from_millis(10)),
                &mut || start.elapsed(),
            )
            .unwrap()
        );
        let status = child.wait().unwrap();
        let why = fs::read_to_string(errors).unwrap();
        assert_eq!(status.success(), expected.is_none(), "{status}: {why}");
        if let Some(expected) = expected {
            assert!(why.contains(expected), "{why}");
        }
    };
    let (allowed, refused) = match POLICY {
        Policy::KeepNewest => ("build-trim", "build-empty"),
        Policy::Empty => ("build-empty", "build-trim"),
    };
    verify(allowed, Some("did not land"));
    l.fx.git(&l.lane, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    verify(allowed, None);
    verify(refused, Some("installed cleanup policy"));
    let dirty = l.lane.join("untracked");
    fs::write(&dirty, "pending").unwrap();
    verify(allowed, Some("uncommitted files"));
    fs::remove_file(dirty).unwrap();
    l.fx.git(&l.fx.main, &["merge", "--ff-only", "feat-l"]);
    let newer = l.fx.commit_in(&l.fx.main, "next", "next");
    l.fx.git(&l.lane, &["update-ref", "refs/remotes/origin/main", &newer]);
    l.fx.git(&l.lane, &["merge", "--no-ff", "-m", "sync", "origin/main"]);
    verify(allowed, None);
}

#[test]
fn lane_free_frees_only_a_landed_lane_and_only_for_an_orch() {
    let l = Land::new();
    let folder = l.fx.builds.join("hylla-build-wt-feat-l");
    build_folder(&l, &folder);
    let lane = l.lane.as_str();
    let main = l.fx.main.clone();

    let refusals = |landed: bool| {
        // (case, name, path, untracked file, words)
        let cases = [
            (
                "a builder",
                "astra5c",
                lane,
                false,
                "Only a session whose declared agent type is orch may run lane free",
            ),
            (
                "the main checkout",
                "orch",
                main.as_str(),
                false,
                "never frees the main checkout's",
            ),
            (
                "untracked files",
                "orch",
                lane,
                true,
                "has uncommitted changes; commit or clear them first.",
            ),
            (
                "not landed",
                "orch",
                lane,
                false,
                "holds commits origin/main lacks",
            ),
        ];
        for (case, name, path, untracked, words) in cases {
            if landed && words.contains("origin/main lacks") {
                continue;
            }
            let scratch = l.lane.join("scratch.txt");
            if untracked {
                fs::write(&scratch, "x\n").expect("untracked");
            }
            let out = l.fx.lane(&main, &["free", "--as", name, path]);
            if untracked {
                fs::remove_file(&scratch).expect("clean");
            }
            assert_eq!(code(&out), REFUSED, "{case}: {}", stderr(&out));
            assert!(stderr(&out).contains(words), "{case}: {}", stderr(&out));
            assert!(trims(&l).is_empty(), "{case}: {:?}", trims(&l));
        }
    };
    refusals(false);

    let out = l.land(&["--as", "orch", "--keep-build"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(trims(&l).is_empty(), "{:?}", trims(&l));
    refusals(true);
    let out = l.fx.lane(&main, &["free", "--as", "orch", lane]);
    assert_eq!(
        code(&out),
        i32::from(hylla_lane::EXIT_PARTIAL),
        "{}\n{}",
        stdout(&out),
        stderr(&out)
    );
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(
        lines[0].starts_with("freeing build output of wt-feat-l: ")
            && lines[0].ends_with(" 1 folder(s)…"),
        "{text}"
    );
    assert_eq!(
        lines[1],
        format!("build output: {folder} left: cleanup worker did not consume its request")
    );
    assert_eq!(trims(&l), want_trims(&l, &folder));
    let git_dir = l.fx.git_text(&l.lane, &["rev-parse", "--absolute-git-dir"]);
    let lock = Utf8PathBuf::from(git_dir.trim()).join(hylla_lane::lane_lock::LOCK_FILE);
    let state = fs::read_to_string(lock).expect("lane lock");
    let holder = hylla_lane::lane_lock::Holder::parse(&state).expect("free holder");
    assert_eq!(holder.command, "free");
    assert_eq!(state, holder.line(), "the unused request must be revoked");
    let last = l.last_log();
    assert_eq!(last["command"], "free");
    assert_eq!(last["target"], lane);
}

#[test]
fn a_second_run_after_success_writes_nothing() {
    let l = Land::new();
    assert_eq!(code(&l.land(&["--as", "orch"])), 0);
    let m = l.merged(1);
    let (gh, cargo) = (l.gh_calls().len(), l.cargo_calls().len());
    let main_updates = l.ref_updates("main");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(
        first_line(&out),
        format!("already landed {} as {m} (#1)", l.head)
    );
    assert!(
        stdout(&out).contains(&format!("{} already current", l.fx.main)),
        "{}",
        stdout(&out)
    );
    let calls = l.gh_calls();
    assert_eq!(calls.len(), gh + 1);
    assert_eq!(
        calls.last().map(String::as_str),
        Some(format!("pr list --head=feat-l --state=merged --limit=200 --json={FIELDS}").as_str())
    );
    assert_eq!(l.cargo_calls().len(), cargo);
    assert_eq!(l.ref_updates("main"), main_updates);
    assert_eq!(l.ref_updates("feat-l"), 1);
}

#[test]
fn a_branch_pushed_already_is_not_pushed_again() {
    let l = Land::new();
    l.push_by_hand(&l.head);
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(l.ref_updates("feat-l"), 1);
    assert!(l.in_origin_main(&l.head));
}

#[test]
fn a_merge_that_failed_reuses_its_pull_request_on_the_next_run() {
    let l = Land::new();
    fs::write(l.fx.stub.join("merge-fails"), "").expect("knob");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(!l.in_origin_main(&l.head));
    fs::remove_file(l.fx.stub.join("merge-fails")).expect("knob");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let creates = l
        .gh_calls()
        .iter()
        .filter(|c| c.starts_with("pr create"))
        .count();
    assert_eq!(creates, 1, "{:?}", l.gh_calls());
    assert_eq!(l.ref_updates("feat-l"), 1);
    assert!(l.in_origin_main(&l.head));
}

#[test]
fn a_closed_pull_request_for_the_commit_refuses() {
    let l = Land::new();
    l.push_by_hand(&l.head);
    l.pr(1, "CLOSED", &l.head, "main");
    assert_refused(&l.land(&["--as", "orch"]), "was closed");
    assert!(
        !l.gh_calls()
            .iter()
            .any(|c| c.starts_with("pr create") || c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
    assert!(!l.in_origin_main(&l.head));
}

#[test]
fn an_open_pull_request_into_another_base_refuses_before_any_push() {
    // (case, flags, a pushed head with a newer lane commit over it)
    for (case, flags, ahead) in [
        ("gate", &["--as", "orch"][..], false),
        ("hosted", &["--as", "orch", "--hosted"][..], false),
        (
            "hosted, lane ahead of its pushed head",
            &["--as", "orch", "--hosted"][..],
            true,
        ),
    ] {
        let l = Land::new();
        let pushed = if ahead {
            l.push_by_hand(&l.head);
            l.fx.commit_in(&l.lane, "e.txt", "e\n");
            Some(l.head.clone())
        } else {
            None
        };
        l.pr(1, "OPEN", &l.head, "release");
        l.pin(1);
        let out = l.land(flags);
        assert_refused(
            &out,
            "Pull request #1 from this lane's branch targets release, not main, and lane land lands only into main; retarget it to main or close it on GitHub, then run lane land again.",
        );
        assert_eq!(l.last_log()["refusal"]["kind"], "PrNotMain", "{case}");
        assert_eq!(l.origin_ref("feat-l"), pushed, "{case}: nothing pushed");
        // The local proof comes before the push; the hosted one only after it.
        let proofs = usize::from(case == "gate");
        assert_eq!(
            l.cargo_calls().len(),
            proofs,
            "{case}: {:?}",
            l.cargo_calls()
        );
        assert!(
            !l.gh_calls()
                .iter()
                .any(|c| c.starts_with("pr create") || c.starts_with("pr merge")),
            "{case}: {:?}",
            l.gh_calls()
        );
    }
}

#[test]
fn a_merged_or_closed_pull_request_into_another_base_is_not_mains() {
    for state in ["MERGED", "CLOSED"] {
        let l = Land::new();
        l.pr(1, state, &l.head, "release");
        l.pin(1);
        let out = l.land(&["--as", "orch"]);
        assert_eq!(code(&out), 0, "{state}: {}\n{}", stdout(&out), stderr(&out));
        let m = l.merged(2);
        assert_eq!(first_line(&out), format!("landed {} as {m} (#2)", l.head));
        assert_eq!(l.pr_state(1), state, "{state}");
    }
}

#[test]
fn a_proof_that_goes_stale_before_the_merge_refuses_the_merge() {
    let l = Land::new();
    l.proof_at(
        2,
        &format!("gate-proof: missing {}: origin/main moved", l.head),
        1,
    );
    assert_refused(&l.land(&["--as", "orch"]), "origin/main moved");
    assert!(!l.gh_calls().iter().any(|c| c.starts_with("pr merge")));
    assert!(!l.in_origin_main(&l.head));
}

#[test]
fn an_origin_main_that_moves_while_the_proof_runs_refuses_the_merge() {
    let l = Land::new();
    l.knob("origin-moves.2", "");
    assert_refused(
        &l.land(&["--as", "orch"]),
        "origin/main moved during the proof",
    );
    assert_eq!(l.cargo_calls().len(), 2, "{:?}", l.cargo_calls());
    assert!(
        !l.gh_calls().iter().any(|c| c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
    assert!(!l.in_origin_main(&l.head));
}

#[test]
fn docs_only_asks_for_the_docs_proof_and_says_so_on_the_pull_request() {
    let l = Land::new();
    l.proof(&format!("gate-proof: docs-only {} 1 path(s)", l.head), 0);
    let out = l.land(&["--as", "orch", "--docs-only"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let h = &l.head;
    let main = l.fx.main.as_str();
    let proof =
        format!("{main}|run --locked --quiet --package xtask -- gate-proof --docs-only {h}");
    assert_eq!(l.cargo_calls(), vec![proof.clone(), proof]);
    let body =
        format!("--body=Lands {h}: docs or rules only, with no gate round, checked by lane land.");
    assert!(
        l.gh_calls().iter().any(|c| c.ends_with(&body)),
        "{:?}",
        l.gh_calls()
    );
    assert!(l.in_origin_main(h));
}

#[test]
fn the_install_script_and_tooling_routes_ask_for_their_own_proof_and_say_so() {
    for (flag, word, body) in [
        (
            "--install-script",
            "install-script",
            "the install script alone, with no gate round; lane land checked only that every changed path is the install script or its test file. Its own tests and a verifier's read are the lander's duty, named on the card.",
        ),
        (
            "--tooling",
            "tooling",
            "tooling, or tooling and docs, with no gate round; lane land checked only that every changed path is a tooling or docs path. Lint and the tool's own tests on this commit are the lander's duty, named on the card.",
        ),
    ] {
        let l = Land::new();
        l.proof(&format!("gate-proof: {word} {} 2 path(s)", l.head), 0);
        let out = l.land(&["--as", "orch", flag]);
        assert_eq!(code(&out), 0, "{flag}: {}", stderr(&out));
        let h = &l.head;
        let main = l.fx.main.as_str();
        let proof = format!("{main}|run --locked --quiet --package xtask -- gate-proof {flag} {h}");
        assert_eq!(l.cargo_calls(), vec![proof.clone(), proof]);
        let body = format!("--body=Lands {h}: {body}");
        assert!(
            l.gh_calls().iter().any(|c| c.ends_with(&body)),
            "{flag}: {:?}",
            l.gh_calls()
        );
        assert!(l.in_origin_main(h));
    }
}

/// One run as the stub's `run list` prints it.
fn run_json(id: u64, status: &str, head: &str, branch: &str, event: &str) -> String {
    format!(
        r#"{{"databaseId":{id},"status":"{status}","headSha":"{head}","headBranch":"{branch}","event":"{event}"}}"#
    )
}

/// The `run cancel` calls the stub gh saw.
fn cancels(l: &Land) -> Vec<String> {
    l.gh_calls()
        .into_iter()
        .filter(|c| c.starts_with("run cancel"))
        .collect()
}

#[test]
fn a_landing_with_no_hosted_verdict_cancels_its_pull_requests_hosted_runs_still_going() {
    let other = "2".repeat(40);
    // Each case: its name, the flag, the runs `run list` gives as (id, status, head, event)
    // with `None` for the landed head on the lane's branch, `Some("other")` for another commit and
    // `Some("other branch")` for the landed head on another branch, the knob that fails a call, the runs cancelled, and the
    // words of the one hosted-gate line after the merge (`None`: no such line).
    type Case = (
        &'static str,
        &'static str,
        Vec<(u64, &'static str, Option<&'static str>, &'static str)>,
        Option<&'static str>,
        Vec<u64>,
        Option<&'static str>,
    );
    let cases: Vec<Case> = vec![
        (
            "tooling, one queued run",
            "--tooling",
            vec![(7, "queued", None, "pull_request")],
            None,
            vec![7],
            Some(
                "hosted gate: cancelled run 7 of H: its pull request is merged, so the run proves nothing more",
            ),
        ),
        (
            "tooling, a completed run",
            "--tooling",
            vec![(7, "completed", None, "pull_request")],
            None,
            vec![],
            None,
        ),
        (
            "tooling, one in progress and one completed",
            "--tooling",
            vec![
                (8, "in_progress", None, "pull_request"),
                (9, "completed", None, "pull_request"),
            ],
            None,
            vec![8],
            Some(
                "hosted gate: cancelled run 8 of H: its pull request is merged, so the run proves nothing more",
            ),
        ),
        (
            "tooling, runs of another commit or event",
            "--tooling",
            vec![
                (10, "queued", Some("other"), "pull_request"),
                (11, "queued", None, "push"),
            ],
            None,
            vec![],
            None,
        ),
        (
            "tooling, the same head on another branch and on the lane's",
            "--tooling",
            vec![
                (12, "queued", Some("other branch"), "pull_request"),
                (13, "queued", None, "pull_request"),
            ],
            None,
            vec![13],
            Some(
                "hosted gate: cancelled run 13 of H: its pull request is merged, so the run proves nothing more",
            ),
        ),
        (
            "tooling, the runs cannot be read",
            "--tooling",
            vec![(7, "queued", None, "pull_request")],
            Some("run-list-fails"),
            vec![],
            Some("hosted gate: the runs of H could not be read, so none was cancelled: "),
        ),
        (
            "tooling, the cancel fails",
            "--tooling",
            vec![(7, "queued", None, "pull_request")],
            Some("run-cancel-fails"),
            vec![7],
            Some("hosted gate: run 7 of H not cancelled: "),
        ),
        (
            "docs only, one queued run",
            "--docs-only",
            vec![(7, "queued", None, "pull_request")],
            None,
            vec![7],
            Some(
                "hosted gate: cancelled run 7 of H: its pull request is merged, so the run proves nothing more",
            ),
        ),
        (
            "install script, one queued run",
            "--install-script",
            vec![(7, "queued", None, "pull_request")],
            None,
            vec![7],
            Some(
                "hosted gate: cancelled run 7 of H: its pull request is merged, so the run proves nothing more",
            ),
        ),
        (
            "hosted, one queued run",
            "--hosted",
            vec![(7, "queued", None, "pull_request")],
            None,
            vec![],
            None,
        ),
    ];
    for (name, flag, runs, fails, cancelled, line) in cases {
        let l = Land::new();
        let h = l.head.clone();
        let proof = match flag {
            "--tooling" => format!("gate-proof: tooling {h} 2 path(s)"),
            "--docs-only" => format!("gate-proof: docs-only {h} 1 path(s)"),
            "--install-script" => format!("gate-proof: install-script {h} 2 path(s)"),
            _ => format!("gate-proof: hosted {h} run {RUN}"),
        };
        l.proof(&proof, 0);
        let runs: Vec<String> = runs
            .iter()
            .map(|(id, status, head, event)| {
                let (head, branch) = match head {
                    None => (h.as_str(), "feat-l"),
                    Some("other branch") => (h.as_str(), "feat-x"),
                    Some(_) => (other.as_str(), "feat-l"),
                };
                run_json(*id, status, head, branch, event)
            })
            .collect();
        l.knob("runs", &format!("[{}]", runs.join(",")));
        if let Some(knob) = fails {
            l.knob(knob, "gh: Server Error (HTTP 502)");
        }
        let out = l.land(&["--as", "orch", flag]);
        let (o, e) = (stdout(&out), stderr(&out));
        assert_eq!(code(&out), 0, "{name}: {o}\n{e}");
        assert!(l.in_origin_main(&h), "{name}");
        let lists: Vec<String> = l
            .gh_calls()
            .into_iter()
            .filter(|c| c.starts_with("run list"))
            .collect();
        let want_lists = if flag == "--hosted" {
            vec![]
        } else {
            vec![format!(
                "run list --workflow=hosted-gate.yml --event=pull_request --commit={h} --limit=100 --json=databaseId,status,headSha,headBranch,event"
            )]
        };
        assert_eq!(lists, want_lists, "{name}");
        let want: Vec<String> = cancelled
            .iter()
            .map(|id| format!("run cancel {id}"))
            .collect();
        assert_eq!(cancels(&l), want, "{name}");
        let said: Vec<&str> = o
            .lines()
            .filter(|x| x.starts_with("hosted gate: "))
            .collect();
        match line {
            Some(words) => {
                let words = words.replace(" H", &format!(" {h}"));
                assert_eq!(said.len(), 1, "{name}: {o}");
                assert!(said[0].starts_with(&words), "{name}: {o}");
                if fails.is_some() {
                    assert!(
                        said[0].contains("gh: Server Error (HTTP 502)"),
                        "{name}: {o}"
                    );
                }
            }
            None => assert!(said.is_empty(), "{name}: {o}"),
        }
    }
}

#[test]
fn a_second_tooling_run_after_a_lost_reply_cancels_no_completed_run() {
    let l = Land::new();
    let h = l.head.clone();
    l.proof(&format!("gate-proof: tooling {h} 2 path(s)"), 0);
    l.knob(
        "runs",
        &format!("[{}]", run_json(7, "queued", &h, "feat-l", "pull_request")),
    );
    assert_eq!(code(&l.land(&["--as", "orch", "--tooling"])), 0);
    assert_eq!(cancels(&l), vec!["run cancel 7".to_owned()]);
    l.knob(
        "runs",
        &format!(
            "[{}]",
            run_json(7, "completed", &h, "feat-l", "pull_request")
        ),
    );
    let out = l.land(&["--as", "orch", "--tooling"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        first_line(&out).starts_with(&format!("already landed {h} as ")),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        cancels(&l),
        vec!["run cancel 7".to_owned()],
        "no second cancel"
    );
}

#[test]
fn the_install_script_refuses_while_a_round_holds_the_gate_lock() {
    let l = Land::new();
    l.proof(
        &format!("gate-proof: install-script {} 2 path(s)", l.head),
        0,
    );
    let lock = l.fx.hold_gate_lock();
    let out = l.land(&["--as", "orch", "--install-script"]);
    assert_refused(&out, "waits for a running round to end");
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert_eq!(l.origin_ref("feat-l"), None);
    drop(lock);
}

#[test]
fn the_install_script_lands_with_no_round_in_the_tests_gate_folder() {
    let l = Land::new();
    l.proof(
        &format!("gate-proof: install-script {} 2 path(s)", l.head),
        0,
    );
    let out = l.land(&["--as", "orch", "--install-script"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(l.in_origin_main(&l.head));
}

#[test]
fn a_path_outside_the_install_script_or_tooling_set_refuses_before_any_write() {
    for (flag, no, words) in [
        (
            "--install-script",
            "not-install-script",
            "not the install script alone",
        ),
        ("--tooling", "not-tooling", "not tooling only"),
    ] {
        let l = Land::new();
        l.proof(
            &format!("gate-proof: {no} {}: crates/a.rs: app code", l.head),
            1,
        );
        let out = l.land(&["--as", "orch", flag]);
        assert_refused(&out, "crates/a.rs: app code");
        assert_refused(&out, words);
        assert!(l.gh_calls().is_empty(), "{flag}: {:?}", l.gh_calls());
        assert_eq!(l.origin_ref("feat-l"), None);
    }
    let l = Land::new();
    let out = l.land(&["--as", "orch", "--tooling", "--docs-only"]);
    assert_eq!(code(&out), 2, "{}", stderr(&out));
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
}

#[test]
fn a_commit_already_in_main_with_no_pull_request_is_done() {
    let l = Land::new();
    l.fx.git(&l.lane, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!("already in origin/main: {}\n", l.head)
    );
    assert!(l.cargo_calls().is_empty());
}

#[test]
fn every_gh_call_names_origins_repository() {
    let l = Land::new();
    assert_eq!(code(&l.land(&["--as", "orch"])), 0);
    let raw = l.lines("gh.log");
    assert!(!raw.is_empty());
    for call in raw {
        assert!(call.ends_with(&format!(" --repo={REPO}")), "{call}");
    }
}

#[test]
fn a_base_github_shows_other_than_the_proven_tip_refuses_the_merge() {
    let l = Land::new();
    l.knob("base-oid", &"0".repeat(40));
    assert_refused(&l.land(&["--as", "orch"]), "another tip of main");
    l.knob("base-oid", "");
    assert_refused(&l.land(&["--as", "orch"]), "another tip of main");
    assert!(!l.gh_calls().iter().any(|c| c.starts_with("pr merge")));
    assert!(!l.in_origin_main(&l.head));
}

#[test]
fn several_open_pull_requests_for_the_commit_refuse() {
    let l = Land::new();
    l.push_by_hand(&l.head);
    l.pr(1, "OPEN", &l.head, "main");
    l.pr(2, "OPEN", &l.head, "main");
    assert_refused(
        &l.land(&["--as", "orch"]),
        "2 open pull requests come from feat-l",
    );
    assert!(
        !l.gh_calls()
            .iter()
            .any(|c| c.starts_with("pr create") || c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
}

#[test]
fn an_open_pull_request_from_the_branch_with_another_head_refuses() {
    let l = Land::new();
    let other = "e".repeat(40);
    l.pr(1, "OPEN", &other, "main");
    l.pin(1);
    assert_refused(&l.land(&["--as", "orch"]), &format!("shows head {other}"));
    assert!(
        !l.gh_calls()
            .iter()
            .any(|c| c.starts_with("pr create") || c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
}

#[test]
fn a_pull_request_that_reads_another_head_before_the_merge_refuses() {
    let l = Land::new();
    let other = "e".repeat(40);
    // The first view, after the push, shows H; the second, read again after the second proof,
    // shows another head.
    l.knob("view-head.2", &other);
    let out = l.land(&["--as", "orch"]);
    assert_refused(&out, &format!("shows head {other}"));
    assert!(
        !stdout(&out).contains("still shows head"),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        l.cargo_calls().len(),
        2,
        "the proof was asked again before the read"
    );
    let views = l
        .gh_calls()
        .iter()
        .filter(|c| c.starts_with("pr view") && !c.contains("--json=mergeable"))
        .count();
    assert_eq!(views, 2, "{:?}", l.gh_calls());
    assert!(!l.gh_calls().iter().any(|c| c.starts_with("pr merge")));
    assert!(!l.in_origin_main(&l.head));
}

#[test]
fn a_pull_request_that_shows_another_head_with_no_push_of_this_run_refuses_at_once() {
    let l = Land::new();
    l.push_by_hand(&l.head);
    let other = "e".repeat(40);
    l.knob("view-head", &other);
    let out = l.land(&["--as", "orch"]);
    assert_refused(&out, &format!("shows head {other}"));
    assert!(
        !stdout(&out).contains("still shows head"),
        "{}",
        stdout(&out)
    );
    assert!(!l.gh_calls().iter().any(|c| c.starts_with("pr merge")));
}

#[test]
fn a_fork_pull_request_with_the_same_branch_and_head_is_never_used() {
    let l = Land::new();
    l.pr_from(1, "OPEN", &l.head, "main", true);
    l.pin(1);
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let m = l.merged(2);
    assert_eq!(first_line(&out), format!("landed {} as {m} (#2)", l.head));
    assert_eq!(l.pr_state(1), "OPEN");
    assert!(!l.gh_calls().iter().any(|c| c.starts_with("pr merge 1")));
}

#[test]
fn a_remote_branch_behind_the_commit_is_pushed_forward_not_forced() {
    let l = Land::new();
    let behind = l.fx.git_text(&l.lane, &["rev-parse", "HEAD^"]);
    l.push_by_hand(behind.trim());
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(
        l.ref_updates("feat-l"),
        2,
        "the hand push and one fast-forward"
    );
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(l.head.as_str()));
    assert!(l.in_origin_main(&l.head));
}

#[test]
fn a_merge_whose_second_parent_is_not_the_commit_fails() {
    let l = Land::new();
    // Main must move first, or merging it into H changes nothing.
    l.knob("main-moves", "");
    l.knob("merge-swapped", "");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(
        stderr(&out).contains("has second parent"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_merge_on_a_main_that_moved_during_it_fails_loudly() {
    let l = Land::new();
    l.knob("main-moves", "");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(
        stderr(&out).contains("not the proven base"),
        "{}",
        stderr(&out)
    );
    assert!(l.in_origin_main(&l.head));
}

#[test]
fn a_hosted_landing_lands_when_main_moves_during_its_proof_or_github_shows_another_base() {
    for (knob, text) in [
        ("origin-moves.2", String::new()),
        ("base-oid", "0".repeat(40)),
    ] {
        let l = Land::new();
        let h = l.head.clone();
        l.knob(knob, &text);
        l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
        let out = l.land(&["--as", "orch", "--hosted"]);
        assert_eq!(code(&out), 0, "{knob}: {}\n{}", stdout(&out), stderr(&out));
        let m = l.merged(1);
        assert!(
            stdout(&out).contains(&format!("landed {h} as {m} (#1)")),
            "{knob}: {}",
            stdout(&out)
        );
        assert!(l.in_origin_main(&h), "{knob}");
        assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &h); 2], "{knob}");
    }
}

#[test]
fn a_hosted_merge_on_a_main_that_moved_during_it_lands_and_syncs_and_installs_in_the_same_run() {
    let mut l = Land::new();
    let other = l.fx.make_lane("other-l");
    l.fx.write(&l.lane, ".hylla/constitutions.json", "{}\n");
    l.fx.git(&l.lane, &["add", ".hylla/constitutions.json"]);
    l.fx.git(&l.lane, &["commit", "-q", "-m", "docs: rules"]);
    l.head = l.fx.head(&l.lane);
    let h = l.head.clone();
    l.knob("main-moves", "");
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let m = l.merged(1);
    let moved =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^1")]);
    let first =
        l.fx.git_text(&l.fx.origin, &["log", "-1", "--format=%s", moved.trim()]);
    assert_eq!(first.trim(), "chore: main moves");
    let text = stdout(&out);
    assert!(text.contains(&format!("landed {h} as {m} (#1)")), "{text}");
    let main = l.fx.main.as_str();
    assert!(text.contains(&format!("{main} merged")), "{text}");
    assert!(text.contains(&format!("{other} merged")), "{text}");
    assert_eq!(l.fx.head(&l.fx.main), m);
    let installs: Vec<String> = l
        .cargo_calls()
        .into_iter()
        .filter(|c| c.contains("constitution"))
        .collect();
    let call = |root: &str| {
        format!("{main}|run --locked --quiet --package xtask -- constitution install --root {root}")
    };
    assert_eq!(installs, vec![call(main), call(other.as_str())]);
    assert!(
        text.contains(&format!(
            "{main} rules installed: constitution install: wrote 0 files"
        )),
        "{text}"
    );
}

#[test]
fn a_merge_that_only_arms_auto_merge_is_turned_off_and_fails() {
    let l = Land::new();
    l.knob("merge-arms-auto", "");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(stderr(&out).contains("auto-merge"), "{}", stderr(&out));
    assert!(
        l.gh_calls()
            .contains(&"pr merge 1 --disable-auto".to_owned()),
        "{:?}",
        l.gh_calls()
    );
    assert!(!l.fx.stub.join("prs/1/auto").exists());
    assert!(!l.in_origin_main(&l.head));
}

#[test]
fn a_main_checkout_with_a_tracked_change_outside_xtask_refuses_before_the_proof() {
    let l = Land::new();
    l.fx.write(&l.fx.main, "a.txt", "changed\n");
    assert_refused(
        &l.land(&["--as", "orch"]),
        "The main checkout has uncommitted changes",
    );
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
}

#[test]
fn a_main_checkout_with_an_untracked_file_where_xtask_builds_from_refuses() {
    let l = Land::new();
    l.fx.write(&l.fx.main, "crates/hylla-config/src/x.rs", "fn x() {}\n");
    assert_refused(
        &l.land(&["--as", "orch"]),
        "The main checkout has uncommitted changes",
    );
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
}

#[test]
fn an_untracked_file_at_the_main_checkouts_root_does_not_refuse() {
    let l = Land::new();
    l.fx.write(&l.fx.main, "pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(l.in_origin_main(&l.head));
}

#[test]
fn a_main_checkout_with_changed_xtask_refuses_before_the_proof() {
    let l = Land::new();
    l.fx.write(&l.fx.main, "xtask/src/x.rs", "fn x() {}\n");
    assert_refused(
        &l.land(&["--as", "orch"]),
        "The main checkout has uncommitted changes",
    );
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert_eq!(l.origin_ref("feat-l"), None);
}

#[test]
fn a_landing_syncs_every_lane_after_its_merge() {
    let l = Land::new();
    let dirty = l.fx.make_lane("dirty-l");
    l.fx.commit_in(&dirty, "own.txt", "mine\n");
    l.fx.write(&dirty, "b.txt", "local edit\n");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let m = l.merged(1);
    let text = stdout(&out);
    assert!(text.contains(&format!("{} merged", l.fx.main)), "{text}");
    assert!(
        text.contains(&format!(
            "{} kept at the commit that landed; lane cut --slot starts its next branch",
            l.lane
        )),
        "{text}"
    );
    assert!(text.contains(&format!("{dirty} merged")), "{text}");
    assert_eq!(l.fx.head(&l.fx.main), m);
    assert_eq!(l.fx.head(&l.lane), l.head);
    assert_eq!(
        l.fx.git_code(&dirty, &["merge-base", "--is-ancestor", &m, "HEAD"]),
        0
    );
    assert_eq!(
        fs::read_to_string(dirty.join("b.txt")).expect("b"),
        "local edit\n"
    );
    assert!(
        !l.cargo_calls().iter().any(|c| c.contains("constitution")),
        "{:?}",
        l.cargo_calls()
    );
}

#[test]
fn a_landing_from_the_gate_checkout_gives_no_cut_slot_advice() {
    let l = Land::new();
    // The fixture ignores .hylla/, so the marker leaves the lane clean, as in the gate's checkout.
    l.fx.write(&l.lane, ".hylla/gate-checkout", "");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!("{} kept at the commit that landed", l.lane)),
        "{text}"
    );
    assert!(!text.contains("cut --slot"), "{text}");
}

#[test]
fn a_lane_the_sync_after_a_landing_skips_is_named_and_the_landing_stands() {
    let l = Land::new();
    let other = l.fx.make_lane("other-l");
    l.fx.write(&other, "c.txt", "mine\n");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    assert!(l.in_origin_main(&l.head));
    assert!(
        stdout(&out).contains(&format!(
            "{other} skipped: uncommitted or untracked files at paths main brings: c.txt"
        )),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        fs::read_to_string(other.join("c.txt")).expect("c"),
        "mine\n"
    );
}

#[test]
fn a_landing_that_changes_the_rules_installs_them_in_main_and_each_synced_lane() {
    let mut l = Land::new();
    let other = l.fx.make_lane("other-l");
    let skipped = l.fx.make_lane("skipped-l");
    l.fx.write(&skipped, ".hylla/constitutions.json", "mine\n");
    l.fx.write(&l.lane, ".hylla/constitutions.json", "{}\n");
    l.fx.git(&l.lane, &["add", ".hylla/constitutions.json"]);
    l.fx.git(&l.lane, &["commit", "-q", "-m", "docs: rules"]);
    l.head = l.fx.head(&l.lane);
    l.proof(
        &format!("gate-proof: landable {} receipt /r base /b", l.head),
        0,
    );
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    assert!(l.in_origin_main(&l.head));
    let main = l.fx.main.as_str();
    let installs: Vec<String> = l
        .cargo_calls()
        .into_iter()
        .filter(|c| c.contains("constitution"))
        .collect();
    let call = |root: &str| {
        format!("{main}|run --locked --quiet --package xtask -- constitution install --root {root}")
    };
    assert_eq!(installs, vec![call(main), call(other.as_str())]);
    assert_eq!(l.lines("install.stdin"), vec!["yes"; 2]);
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "{main} rules installed: constitution install: wrote 0 files"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!("{skipped} rules not installed: not synced")),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(skipped.join(".hylla/constitutions.json")).expect("rules"),
        "mine\n"
    );
}

#[test]
fn a_lane_whose_files_do_not_match_its_new_head_after_the_sync_gets_no_sync_advice() {
    let mut l = Land::new();
    let wrong = l.fx.make_lane("mismatch-l");
    l.fx.commit_in(&wrong, "own.txt", "mine\n");
    // The hook rewrites the file the landing brings once that lane's merge is made, as an abort
    // of the merge's files under it would leave them; other checkouts are left alone.
    let hooks = l.fx.root.join("hooks");
    fs::create_dir_all(&hooks).expect("hooks");
    let hook = hooks.join("post-merge");
    fs::write(
        &hook,
        "#!/bin/sh\ncase \"$(pwd)\" in */wt-mismatch-l) printf 'rewritten\\n' > c.txt;; esac\n",
    )
    .expect("hook");
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod");
    l.fx.write(&l.lane, ".hylla/constitutions.json", "{}\n");
    l.fx.git(&l.lane, &["add", ".hylla/constitutions.json"]);
    l.fx.git(&l.lane, &["commit", "-q", "-m", "docs: rules"]);
    l.head = l.fx.head(&l.lane);
    l.proof(
        &format!("gate-proof: landable {} receipt /r base /b", l.head),
        0,
    );
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    assert!(l.in_origin_main(&l.head));
    let main = l.fx.main.as_str();
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "{wrong} merged, but its index or files do not match its new head at 1 path (c.txt); an orch must look before any commit there; nothing was repaired\n"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "{wrong} rules not installed: it merged, but its index or files do not match its new head; an orch must look before any commit there, and once the lane matches its head, run: cd {main} && "
        )),
        "{text}"
    );
    assert!(!text.contains("after lane sync"), "{text}");
    assert_eq!(
        fs::read_to_string(wrong.join("c.txt")).expect("c"),
        "rewritten\n",
        "nothing was repaired"
    );
}

#[test]
fn an_install_that_names_a_generated_file_a_person_changed_is_answered_no_and_left_to_orch() {
    let mut l = Land::new();
    l.fx.write(&l.lane, ".hylla/constitutions.json", "{}\n");
    l.fx.git(&l.lane, &["add", ".hylla/constitutions.json"]);
    l.fx.git(&l.lane, &["commit", "-q", "-m", "docs: rules"]);
    l.head = l.fx.head(&l.lane);
    l.proof(
        &format!("gate-proof: landable {} receipt /r base /b", l.head),
        0,
    );
    fs::write(
        l.fx.stub.join("install.changed"),
        ".claude/agents/builder.md\n",
    )
    .expect("changed");
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    assert!(l.in_origin_main(&l.head));
    assert_eq!(l.lines("install.stdin"), vec!["no"]);
    let main = l.fx.main.as_str();
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "{main} rules not installed: it names generated files a person changed since the last install (will be replaced: .claude/agents/builder.md), so it was answered no; read its list, then run: cd {main} && cargo run"
        )),
        "{text}"
    );
}

#[test]
fn a_second_run_after_a_merge_whose_reply_was_lost_does_the_sync_it_missed() {
    let l = Land::new();
    assert_eq!(code(&l.land(&["--as", "orch"])), 0);
    let m = l.merged(1);
    // The first run died after the merge: the main checkout never moved.
    l.fx.git(&l.fx.main, &["reset", "-q", "--hard", &format!("{m}^1")]);
    let out = l.land(&["--as", "orch"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(
        first_line(&out),
        format!("already landed {} as {m} (#1)", l.head)
    );
    assert!(
        stdout(&out).contains(&format!("{} merged", l.fx.main)),
        "{}",
        stdout(&out)
    );
    assert_eq!(l.fx.head(&l.fx.main), m);
}

const RUN: &str = "https://github.invalid/o/r/actions/runs/7";

#[test]
fn the_hosted_route_pushes_and_opens_first_then_merges_on_a_passing_gate_check() {
    let l = Land::new();
    let h = &l.head;
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let m = l.merged(1);
    assert!(
        stdout(&out).contains(&format!("landed {h} as {m} (#1)")),
        "{}",
        stdout(&out)
    );
    assert!(l.in_origin_main(h));
    let main = l.fx.main.as_str();
    let proof =
        format!("{main}|run --locked --quiet --package xtask -- gate-proof --hosted {REPO} {h}");
    assert_eq!(l.cargo_calls(), vec![proof.clone(), proof]);
    let create = l
        .gh_calls()
        .into_iter()
        .find(|c| c.starts_with("pr create"))
        .expect("pr create");
    assert!(create.ends_with(&format!(
        "--body=Lands {h}: the hosted gate's gate check on this exact commit, checked by lane land before the merge."
    )), "{create}");
}

#[test]
fn a_lane_behind_main_lands_on_its_own_green_gate_when_main_moved_in_nothing_it_reaches() {
    let l = Land::new();
    let h = l.head.clone();
    l.fx.advance_origin("d.txt", "d\n");
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!(
            "main moved 1 commit(s) since {h}, but in nothing this change reaches; landing it"
        )),
        "{}",
        stdout(&out)
    );
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(h.as_str()));
    let m = l.merged(1);
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), h);
    assert_eq!(l.fx.head(&l.fx.main), m, "the main checkout was synced");
}

#[test]
fn a_hosted_gate_with_no_verdict_yet_exits_75_with_the_pull_request_open_and_nothing_merged() {
    let l = Land::new();
    let h = &l.head;
    l.proof(
        &format!("gate-proof: hosted-pending {h}: the gate check is in_progress; run {RUN}"),
        3,
    );
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 75, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stderr(&out).contains("the gate check is in_progress"),
        "{}",
        stderr(&out)
    );
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(h.as_str()));
    assert_eq!(l.pr_state(1), "OPEN");
    assert!(!l.in_origin_main(h));
    assert!(
        !l.gh_calls().iter().any(|c| c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
    assert_eq!(l.cargo_calls().len(), 1);

    let last = l.last_log();
    assert_eq!(last["result"], "pending");
    assert_eq!(last["target"], "hosted");

    // The next run reuses the pull request and lands once the check passed.
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let creates = l
        .gh_calls()
        .iter()
        .filter(|c| c.starts_with("pr create"))
        .count();
    assert_eq!(creates, 1);
    assert!(l.in_origin_main(h));
}

#[test]
fn a_failed_hosted_gate_refuses_with_its_failed_jobs_and_run_and_merges_nothing() {
    let l = Land::new();
    let h = &l.head;
    l.proof(
        &format!(
            "gate-proof: not-hosted {h}: the gate check concluded failure; failed jobs: lint, rust tests 2/6; run {RUN}"
        ),
        1,
    );
    assert_refused(
        &l.land(&["--as", "orch", "--hosted"]),
        &format!("failed jobs: lint, rust tests 2/6; run {RUN}"),
    );
    assert_eq!(l.pr_state(1), "OPEN");
    assert!(!l.in_origin_main(h));
    assert!(
        !l.gh_calls().iter().any(|c| c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
}

#[test]
fn a_wait_looks_again_after_a_look_killed_by_a_signal_and_lands_on_the_next_green_one() {
    let l = Land::new();
    let h = &l.head;
    l.knob("proof.1.signal", "");
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted", "--wait"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains("hosted gate: no verdict from look 1 of 3 in a row (gate-proof gave exit signal and 0 line(s)"),
        "{}",
        stdout(&out)
    );
    assert!(l.in_origin_main(h));
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, h); 3]);
}

#[test]
fn three_looks_in_a_row_with_no_verdict_end_the_wait_with_their_error_and_merge_nothing() {
    let l = Land::new();
    let h = &l.head;
    l.knob("proof.1.signal", "");
    // A look that prints no line at all counts as one with no verdict too.
    l.proof_at(2, "", 0);
    l.knob("proof.3.signal", "");
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted", "--wait"]);
    assert_eq!(code(&out), 1, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stderr(&out).contains(&format!(
            "gate-proof gave exit signal and 0 line(s), not one verdict for {h}"
        )),
        "{}",
        stderr(&out)
    );
    for look in ["look 1 of 3", "look 2 of 3"] {
        assert!(stdout(&out).contains(look), "{look}: {}", stdout(&out));
    }
    assert!(!stdout(&out).contains("look 3 of 3"), "{}", stdout(&out));
    assert_eq!(l.pr_state(1), "OPEN");
    assert!(!l.in_origin_main(h));
    assert!(
        !l.gh_calls().iter().any(|c| c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
    assert_eq!(l.cargo_calls().len(), 3);
}

#[test]
fn a_wait_looks_again_after_a_github_server_error_and_a_404_fails_at_once() {
    // Each case: gh's error in the first look, whether the wait lands on the next green look, and
    // how many looks it took.
    for (name, error, lands, looks) in [
        ("502", "gh: Server Error (HTTP 502)", true, 2),
        ("404", "gh: Not Found (HTTP 404)", false, 1),
    ] {
        let l = Land::new();
        let h = &l.head;
        l.proof_at(1, "", 1);
        l.proof_err_at(
            1,
            &format!(
                "Error: gate-proof: gh api repos/o/r/commits/{h}/check-runs?per_page=100 failed: {error}"
            ),
        );
        l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
        let out = l.land(&["--as", "orch", "--hosted", "--wait"]);
        let (o, e) = (stdout(&out), stderr(&out));
        assert_eq!(
            l.cargo_calls().len(),
            looks + usize::from(lands),
            "{name}: {o}\n{e}"
        );
        if lands {
            assert_eq!(code(&out), 0, "{name}: {o}\n{e}");
            assert!(
                o.contains("hosted gate: no verdict from look 1 of 3 in a row (gate-proof gave exit 1 and 0 line(s)"),
                "{name}: {o}"
            );
            assert!(l.in_origin_main(h), "{name}");
        } else {
            assert_eq!(code(&out), 1, "{name}: {o}\n{e}");
            assert!(e.contains(error), "{name}: {e}");
            assert!(!o.contains("no verdict from look"), "{name}: {o}");
            assert!(!l.in_origin_main(h), "{name}");
        }
    }
}

const NO_RUN: &str = "no .github/workflows/hosted-gate.yml pull request run for this commit yet";

#[test]
fn a_wait_with_no_pull_request_run_for_20_looks_names_the_cause_once_and_goes_on() {
    // Each case: what gh says of mergeable (None: that read fails), and the words of the one hint.
    for (name, mergeable, words) in [
        (
            "conflicting",
            Some("CONFLICTING"),
            Some(
                "conflicts with main, and GitHub makes no run for a pull request that conflicts with its base: merge main into the lane with lane sync --as orch --lane",
            ),
        ),
        (
            "mergeable",
            Some("MERGEABLE"),
            Some("close and reopen pull request #1, or push a new head"),
        ),
        ("the read fails", None, None),
    ] {
        let l = Land::new();
        let h = &l.head;
        l.proof(&format!("gate-proof: hosted-pending {h}: {NO_RUN}"), 3);
        // Look 21 finds the gate green, and step 5 asks once more.
        for n in [21, 22] {
            l.proof_at(n, &format!("gate-proof: hosted {h} run {RUN}"), 0);
        }
        match mergeable {
            Some(m) => l.knob("mergeable", m),
            None => l.knob("mergeable-fails", "gh: Server Error (HTTP 502)"),
        }
        let out = l.land(&["--as", "orch", "--hosted", "--wait"]);
        let (o, e) = (stdout(&out), stderr(&out));
        assert_eq!(code(&out), 0, "{name}: {o}\n{e}");
        assert!(l.in_origin_main(h), "{name}");
        let hints: Vec<&str> = o.lines().filter(|x| x.contains("after 10 min")).collect();
        match words {
            Some(words) => {
                assert_eq!(hints.len(), 1, "{name}: {o}");
                assert!(hints[0].contains(words), "{name}: {}", hints[0]);
            }
            None => assert!(hints.is_empty(), "{name}: {o}"),
        }
        let reads = l
            .gh_calls()
            .iter()
            .filter(|c| c.contains("--json=mergeable"))
            .count();
        assert_eq!(reads, 1, "{name}: one read of mergeable");
        assert_eq!(l.cargo_calls().len(), 22, "{name}");
    }
}

#[test]
fn a_wait_names_the_jobs_github_still_queues_or_runs_and_merges_nothing_when_it_runs_out() {
    // The wall clock at the start: 20:19:05 UTC, so the 10th minute of the wait reads 20:29:05
    // and its end, after 12 min, 20:31:05.
    const START: u64 = 1_796_242_745;
    const JOBS: &str = r#"{"jobs":[{"name":"lint","status":"completed","startedAt":"2026-12-02T18:00:00Z"},{"name":"mac tauri","status":"queued","startedAt":"2026-12-02T18:38:00Z"},{"name":"mac crates","status":"in_progress","startedAt":"2026-12-02T20:19:00Z"}]}"#;
    let later = "nothing failed and nothing was merged, and the pull request stays open; run lane land --hosted --wait again, or add --wait-minutes <n> to wait longer.";
    // Each case: the flags past --hosted, whether the jobs read fails, how many looks stay
    // pending (None: every one), the line of the 10th minute, the end of the error, and how
    // many reads of the jobs it makes.
    let queued = "the gate check is queued";
    for (name, flags, fails, pending, line, end, reads) in [
        (
            "runs out",
            vec!["--wait", "--wait-minutes", "12"],
            false,
            None,
            Some(format!(
                "hosted gate: {queued}; run {RUN}; still waiting at GitHub: mac tauri queued 111 min with no runner; mac crates in progress 10 min"
            )),
            Some(format!(
                "still after 12 min of waiting in this run, of the 12 min --wait allows: {queued}; run {RUN}; still waiting at GitHub: mac tauri queued 113 min with no runner; mac crates in progress 12 min; {later}"
            )),
            2,
        ),
        (
            "the jobs read fails",
            vec!["--wait", "--wait-minutes", "12"],
            true,
            None,
            None,
            Some(format!(
                "still after 12 min of waiting in this run, of the 12 min --wait allows: {queued}; run {RUN}; {later}"
            )),
            2,
        ),
        (
            "the run finishes",
            vec!["--wait", "--wait-minutes", "12"],
            false,
            Some(3),
            None,
            None,
            0,
        ),
        ("no wait", vec![], false, None, None, None, 0),
    ] {
        let l = Land::new();
        let h = &l.head;
        let pending_line = format!("gate-proof: hosted-pending {h}: {queued}; run {RUN}");
        match pending {
            None => l.proof(&pending_line, 3),
            Some(n) => {
                for k in 1..=n {
                    l.proof_at(k, &pending_line, 3);
                }
                l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
            }
        }
        l.knob("run-jobs", JOBS);
        if fails {
            l.knob("run-view-fails", "gh: Server Error (HTTP 502)");
        }
        let mut args = vec!["--as", "orch", "--hosted"];
        args.extend(flags.iter().copied());
        let out = l.land_at(START, &args);
        let (o, e) = (stdout(&out), stderr(&out));
        let listed: Vec<&str> = o
            .lines()
            .filter(|x| x.contains("still waiting at GitHub"))
            .collect();
        match &line {
            Some(line) => assert_eq!(listed, vec![line.as_str()], "{name}: {o}"),
            None => assert!(listed.is_empty(), "{name}: {o}"),
        }
        assert!(!o.contains("no answer from read"), "{name}: {o}");
        match (&end, pending) {
            (Some(end), _) => {
                assert_eq!(code(&out), 75, "{name}: {o}\n{e}");
                assert!(e.trim_end().ends_with(end.as_str()), "{name}: {e}");
            }
            (None, Some(_)) => {
                assert_eq!(code(&out), 0, "{name}: {o}\n{e}");
                assert!(l.in_origin_main(h), "{name}");
            }
            (None, None) => {
                assert_eq!(code(&out), 75, "{name}: {o}\n{e}");
                assert!(
                    e.contains("run lane land --hosted again later, or with --wait."),
                    "{name}: {e}"
                );
            }
        }
        if code(&out) == 75 {
            assert!(!l.in_origin_main(h), "{name}");
            assert_eq!(l.pr_state(1), "OPEN", "{name}");
        }
        let jobs_reads: Vec<String> = l
            .gh_calls()
            .into_iter()
            .filter(|c| c.starts_with("run view"))
            .collect();
        assert_eq!(
            jobs_reads,
            vec!["run view 7 --json=attempt,jobs".to_owned(); reads],
            "{name}"
        );
    }
}

#[test]
fn without_a_wait_no_pull_request_run_names_a_conflict_with_main() {
    for (name, mergeable, named) in [
        ("conflicting", "CONFLICTING", true),
        ("mergeable", "MERGEABLE", false),
    ] {
        let l = Land::new();
        let h = &l.head;
        l.proof(&format!("gate-proof: hosted-pending {h}: {NO_RUN}"), 3);
        l.knob("mergeable", mergeable);
        let out = l.land(&["--as", "orch", "--hosted"]);
        let (o, e) = (stdout(&out), stderr(&out));
        assert_eq!(code(&out), 75, "{name}: {o}\n{e}");
        assert!(e.contains(NO_RUN), "{name}: {e}");
        assert_eq!(
            e.contains("conflicts with main, and GitHub makes no run for a pull request that conflicts with its base"),
            named,
            "{name}: {e}"
        );
        assert!(!l.in_origin_main(h), "{name}");
    }
}

#[test]
fn under_a_wait_a_pull_request_list_that_github_failed_is_read_again() {
    // Each case: the first `pr list`'s error, the flags, and whether the landing goes on.
    for (name, error, wait, lands) in [
        (
            "502 under --wait",
            "non-200 OK status code: 502 Bad Gateway body: \"\"",
            true,
            true,
        ),
        (
            "network under --wait",
            "error connecting to api.github.com",
            true,
            true,
        ),
        (
            "404 under --wait",
            "HTTP 404: Not Found (https://api.github.com/graphql)",
            true,
            false,
        ),
        (
            "502 without --wait",
            "non-200 OK status code: 502 Bad Gateway body: \"\"",
            false,
            false,
        ),
    ] {
        let l = Land::new();
        let h = &l.head;
        l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
        l.knob("list-fails.1", error);
        let mut args = vec!["--as", "orch", "--hosted"];
        if wait {
            args.push("--wait");
        }
        let out = l.land(&args);
        let (o, e) = (stdout(&out), stderr(&out));
        if lands {
            assert_eq!(code(&out), 0, "{name}: {o}\n{e}");
            assert!(
                o.contains("no answer from read 1 of 3 in a row"),
                "{name}: {o}"
            );
            assert!(l.in_origin_main(h), "{name}");
        } else {
            assert_eq!(code(&out), 1, "{name}: {o}\n{e}");
            assert!(e.contains(error), "{name}: {e}");
            assert!(!o.contains("no answer from read"), "{name}: {o}");
            assert!(!l.in_origin_main(h), "{name}");
        }
    }
}

#[test]
fn without_a_wait_a_look_killed_by_a_signal_fails_at_once() {
    let l = Land::new();
    let h = &l.head;
    l.knob("proof.1.signal", "");
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 1, "{}\n{}", stdout(&out), stderr(&out));
    assert!(stderr(&out).contains("exit signal"), "{}", stderr(&out));
    assert!(!l.in_origin_main(h));
    assert_eq!(l.cargo_calls().len(), 1);
}

#[test]
fn wait_needs_hosted_and_hosted_takes_no_other_proof() {
    let l = Land::new();
    for args in [
        vec!["--as", "orch", "--wait"],
        vec!["--as", "orch", "--hosted", "--wait-minutes", "5"],
        vec!["--as", "orch", "--hosted", "--docs-only"],
        vec!["--as", "orch", "--hosted", "--tooling"],
        vec!["--as", "orch", "--hosted", "--install-script"],
        vec!["--as", "orch", "--hosted", "--wait", "--wait-minutes", "0"],
        vec!["--as", "orch", "--push-head"],
        vec!["--as", "orch", "--tooling", "--push-head"],
        vec!["--as", "orch", "--tooling", "--wait"],
        vec!["--as", "orch", "--docs-only", "--wait"],
        vec!["--as", "orch", "--install-script", "--wait"],
        vec!["--as", "orch", "--hosted", "--tooling", "--wait"],
        vec!["--as", "orch", "--tooling", "--wait-minutes", "5"],
        vec!["--as", "orch", "--docs-only", "--wait-minutes", "5"],
        vec!["--as", "orch", "--pushed-head"],
        vec!["--as", "orch", "--tooling", "--pushed-head"],
        vec!["--as", "orch", "--docs-only", "--pushed-head"],
        vec!["--as", "orch", "--install-script", "--pushed-head"],
        vec!["--as", "orch", "--hosted", "--push-head", "--pushed-head"],
    ] {
        let out = l.land(&args);
        assert_eq!(code(&out), 2, "{args:?}: {}", stderr(&out));
    }
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
}

impl Land {
    /// Pushes the lane's commit, moves origin's main, and merges it into the lane as lane sync
    /// does; returns the lane's new head, a merge of main on top of the pushed one.
    fn merge_main_on_top(&self) -> String {
        self.push_by_hand(&self.head);
        self.fx.advance_origin("d.txt", "d\n");
        self.fx.git(&self.lane, &["fetch", "-q", "origin"]);
        self.fx
            .git(&self.lane, &["merge", "-q", "--no-edit", "origin/main"]);
        self.fx.head(&self.lane)
    }
}

fn hosted_proof(l: &Land, h: &str) -> String {
    format!(
        "{}|run --locked --quiet --package xtask -- gate-proof --hosted {REPO} {h}",
        l.fx.main
    )
}

#[test]
fn a_lane_with_only_merges_of_main_on_its_pushed_head_lands_that_head_and_pushes_nothing() {
    // Main moved by a change of its own since R's base, which meets nothing R's change reaches,
    // so R's own green gate is the whole proof.
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    assert_ne!(local, r);
    l.proof(&format!("gate-proof: hosted {r} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(
        first_line(&out),
        format!(
            "judging the pushed head {r}, not the lane's head {local}: every commit between them is a merge of origin/main that git redoes to the same tree, so nothing is pushed"
        )
    );
    assert_eq!(l.ref_updates("feat-l"), 1, "only the push by hand");
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(r.as_str()));
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &r); 2]);
    assert!(
        l.gh_calls()
            .contains(&format!("pr merge 1 --merge --match-head-commit={r}")),
        "{:?}",
        l.gh_calls()
    );
    let m = l.merged(1);
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), r);
    assert!(
        stdout(&out).contains(&format!("landed {r} as {m} (#1)")),
        "{}",
        stdout(&out)
    );
    assert_eq!(l.fx.head(&l.lane), local, "the lane keeps its head");
    assert_eq!(l.fx.head(&l.fx.main), m, "the main checkout was synced");
    assert!(
        stdout(&out).contains(&format!(
            "{} kept at its head {local}, which adds only clean merges of origin/main to the commit that landed",
            l.lane
        )),
        "{}",
        stdout(&out)
    );

    // A second run finds the landing by the pushed head and writes nothing.
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!("already landed {r} as {m} (#1)")),
        "{}",
        stdout(&out)
    );
    assert_eq!(l.ref_updates("feat-l"), 1);
}

#[test]
fn a_green_pushed_head_github_cannot_merge_refuses_and_push_head_pushes_the_lanes_head() {
    // Each case: GitHub's mergeable word, whether --push-head is passed, and whether main moved
    // again after the lane merged it, so the lane's head lacks the newest main.
    for (mergeable, push_head, behind) in [
        ("CONFLICTING", false, false),
        ("CONFLICTING", true, false),
        ("CONFLICTING", false, true),
        ("CONFLICTING", true, true),
        ("MERGEABLE", false, false),
        ("UNKNOWN", false, false),
    ] {
        let case = format!("{mergeable} push-head {push_head} behind {behind}");
        let l = Land::new();
        let r = l.head.clone();
        let local = l.merge_main_on_top();
        if behind {
            l.fx.advance_origin("e.txt", "e\n");
        }
        l.knob("mergeable", mergeable);
        l.proof(&format!("gate-proof: hosted {r} run {RUN}"), 0);
        if push_head && !behind {
            // The lane's head that --push-head pushes has no verdict yet.
            l.proof_at(
                2,
                &format!(
                    "gate-proof: hosted-pending {local}: the gate check is in_progress; run {RUN}"
                ),
                3,
            );
        }
        let mut args = vec!["--as", "orch", "--hosted"];
        if push_head {
            args.push("--push-head");
        }
        let out = l.land(&args);
        let calls = l.gh_calls();
        let merges = calls.iter().filter(|c| c.starts_with("pr merge")).count();
        let asked = calls
            .iter()
            .filter(|c| *c == "pr view 1 --json=mergeable")
            .count();
        assert_eq!(asked, 1, "{case}: {calls:?}");
        match (mergeable, push_head) {
            ("CONFLICTING", _) if behind => {
                // With or without --push-head: the lane's head would conflict as well.
                assert_refused(
                    &out,
                    &format!(
                        "the pushed head {r} is green but GitHub cannot merge it into main (conflicts), and the lane's head {local} does not hold the newest main; nothing was pushed: merge main into the lane (lane sync --as <your name> --lane {}), then run lane land --hosted --push-head.",
                        l.lane
                    ),
                );
                assert_eq!(l.ref_updates("feat-l"), 1, "{case}: only the push by hand");
                assert_eq!(
                    l.origin_ref("feat-l").as_deref(),
                    Some(r.as_str()),
                    "{case}"
                );
                assert_eq!(merges, 0, "{case}");
                assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &r)], "{case}");
            }
            ("CONFLICTING", false) => {
                assert_refused(
                    &out,
                    &format!(
                        "the pushed head {r} is green but GitHub cannot merge it into main (conflicts); nothing was pushed: the lane's head {local} holds main merged in, and lane land --hosted --push-head pushes it, which starts a new hosted run."
                    ),
                );
                assert_eq!(l.ref_updates("feat-l"), 1, "{case}: only the push by hand");
                assert_eq!(merges, 0, "{case}");
                assert_eq!(l.pr_state(1), "OPEN", "{case}");
            }
            ("CONFLICTING", true) => {
                assert_eq!(code(&out), 75, "{case}: {}\n{}", stdout(&out), stderr(&out));
                assert!(
                    stdout(&out).contains(&format!(
                        "the pushed head {r} is green but GitHub cannot merge it into main (conflicts); pushing the lane's head {local}, as --push-head asks"
                    )),
                    "{case}: {}",
                    stdout(&out)
                );
                assert_eq!(
                    l.origin_ref("feat-l").as_deref(),
                    Some(local.as_str()),
                    "{case}"
                );
                assert_eq!(merges, 0, "{case}");
                assert_eq!(
                    l.cargo_calls(),
                    vec![hosted_proof(&l, &r), hosted_proof(&l, &local)],
                    "{case}"
                );
            }
            _ => {
                assert_eq!(code(&out), 0, "{case}: {}\n{}", stdout(&out), stderr(&out));
                assert_eq!(l.ref_updates("feat-l"), 1, "{case}: only the push by hand");
                let m = l.merged(1);
                let second =
                    l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
                assert_eq!(second.trim(), r, "{case}");
            }
        }
    }
}

#[test]
fn a_merge_that_fails_on_conflicts_after_an_unknown_read_refuses_the_pushed_head() {
    // GitHub still computes mergeability (UNKNOWN) when it is read, and the merge call then
    // fails with a conflict. Each case: whether a pushed head is judged, and whether main moved
    // again after the lane merged it.
    let conflict = "GraphQL: Pull Request has merge conflicts (mergePullRequest)";
    for (pushed, behind) in [(true, false), (true, true), (false, false)] {
        let case = format!("pushed {pushed} behind {behind}");
        let l = Land::new();
        let r = l.head.clone();
        let local = if pushed {
            l.merge_main_on_top()
        } else {
            r.clone()
        };
        if behind {
            l.fx.advance_origin("e.txt", "e\n");
        }
        l.knob("mergeable", "UNKNOWN");
        l.knob("merge-fails", conflict);
        l.proof(&format!("gate-proof: hosted {r} run {RUN}"), 0);
        let out = l.land(&["--as", "orch", "--hosted"]);
        match (pushed, behind) {
            (true, false) => assert_refused(
                &out,
                &format!(
                    "the pushed head {r} is green but GitHub cannot merge it into main (conflicts); nothing was pushed: the lane's head {local} holds main merged in, and lane land --hosted --push-head pushes it, which starts a new hosted run."
                ),
            ),
            (true, true) => assert_refused(
                &out,
                &format!(
                    "the pushed head {r} is green but GitHub cannot merge it into main (conflicts), and the lane's head {local} does not hold the newest main; nothing was pushed: merge main into the lane (lane sync --as <your name> --lane {}), then run lane land --hosted --push-head.",
                    l.lane
                ),
            ),
            _ => {
                // The lane's own head: nothing newer to push, so the merge's error stands.
                assert_eq!(code(&out), 1, "{case}: {}\n{}", stdout(&out), stderr(&out));
                assert!(stderr(&out).contains(conflict), "{case}: {}", stderr(&out));
            }
        }
        if pushed {
            assert_eq!(l.ref_updates("feat-l"), 1, "{case}: only the push by hand");
        }
        assert_eq!(l.pr_state(1), "OPEN", "{case}");
        assert!(!l.in_origin_main(&r), "{case}");
    }
}

#[test]
fn a_pending_check_on_the_pushed_head_exits_75_and_pushes_nothing() {
    let l = Land::new();
    let r = l.head.clone();
    l.merge_main_on_top();
    l.proof(
        &format!("gate-proof: hosted-pending {r}: the gate check is in_progress; run {RUN}"),
        3,
    );
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 75, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(l.ref_updates("feat-l"), 1);
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(r.as_str()));
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &r)]);
}

/// What a lane holds over its pushed head in a case of the table below, besides clean merges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    /// A real commit after a merge of main.
    Commit,
    /// A merge of main that holds a hand-made change: git's own merge gives another tree.
    HandMadeChange,
    /// A merge whose second parent is a commit origin/main does not hold.
    SideCommit,
    /// A merge of main whose conflict was resolved by hand.
    ResolvedConflict,
}

#[test]
fn a_lane_with_more_than_clean_merges_of_main_on_its_pushed_head_pushes_its_head() {
    for over in [
        Over::Commit,
        Over::HandMadeChange,
        Over::SideCommit,
        Over::ResolvedConflict,
    ] {
        let case = format!("{over:?}");
        let l = Land::new();
        match over {
            Over::Commit => {
                l.merge_main_on_top();
                l.fx.commit_in(&l.lane, "e.txt", "e\n");
            }
            Over::HandMadeChange => {
                l.merge_main_on_top();
                l.fx.write(&l.lane, "e.txt", "e\n");
                l.fx.git(&l.lane, &["add", "e.txt"]);
                l.fx.git(&l.lane, &["commit", "-q", "--amend", "--no-edit"]);
            }
            Over::SideCommit => {
                l.merge_main_on_top();
                l.fx.git(&l.lane, &["switch", "-q", "-c", "side", &l.head]);
                l.fx.commit_in(&l.lane, "s.txt", "s\n");
                l.fx.git(&l.lane, &["switch", "-q", "feat-l"]);
                l.fx.git(&l.lane, &["merge", "-q", "--no-edit", "side"]);
            }
            Over::ResolvedConflict => {
                // Main adds the lane's file with other words; the lane keeps its own by hand.
                l.push_by_hand(&l.head);
                l.fx.advance_origin("c.txt", "main's c\n");
                l.fx.git(&l.lane, &["fetch", "-q", "origin"]);
                let merged =
                    l.fx.git_code(&l.lane, &["merge", "-q", "--no-edit", "origin/main"]);
                assert_ne!(merged, 0, "the merge must conflict");
                l.fx.write(&l.lane, "c.txt", "c\n");
                l.fx.git(&l.lane, &["add", "c.txt"]);
                l.fx.git(&l.lane, &["commit", "-q", "--no-edit"]);
            }
        }
        let local = l.fx.head(&l.lane);
        l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
        let out = l.land(&["--as", "orch", "--hosted"]);
        assert_eq!(code(&out), 0, "{case}: {}\n{}", stdout(&out), stderr(&out));
        assert!(
            !stdout(&out).contains("pushed head"),
            "{case}: {}",
            stdout(&out)
        );
        assert_eq!(l.ref_updates("feat-l"), 2, "{case}");
        assert_eq!(l.origin_ref("feat-l").as_deref(), Some(local.as_str()));
        assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &local); 2], "{case}");
        let m = l.merged(1);
        let second =
            l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
        assert_eq!(second.trim(), local, "{case}");
    }
}

/// A reason gate-proof gives when the hosted gate failed on the commit.
fn failed(r: &str) -> String {
    format!("the gate check of {r} concluded failure; failed jobs: lint; run {RUN}")
}

#[test]
fn a_refused_pushed_head_refuses_and_pushes_nothing_so_its_hosted_run_stands() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    let reason = failed(&r);
    l.proof(&format!("gate-proof: not-hosted {r}: {reason}"), 1);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_refused(
        &out,
        &format!(
            "the pushed head {r} is refused by the hosted proof ({reason}); nothing was pushed: do what the reason names, or push the lane's head and judge it with lane land --hosted --push-head."
        ),
    );
    assert!(!stdout(&out).contains("pushing"), "{}", stdout(&out));
    assert_eq!(l.ref_updates("feat-l"), 1, "only the push by hand");
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(r.as_str()));
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &r)]);
    assert_eq!(l.pr_state(1), "OPEN");
    assert!(!l.in_origin_main(&r));
    assert!(
        !l.gh_calls().iter().any(|c| c.starts_with("pr merge")),
        "{:?}",
        l.gh_calls()
    );
    assert_eq!(l.fx.head(&l.lane), local, "the lane keeps its head");
}

#[test]
fn after_a_merge_by_hand_of_the_pushed_head_a_second_run_finds_it_landed_and_syncs() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    l.proof(&format!("gate-proof: not-hosted {r}: {}", failed(&r)), 1);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), REFUSED, "{}\n{}", stdout(&out), stderr(&out));
    run_ok(l.fx.cmd(l.fx.bin.join("gh").as_str(), &l.lane).args([
        "pr",
        "merge",
        "1",
        "--merge",
        &format!("--match-head-commit={r}"),
        &format!("--repo={REPO}"),
    ]));
    let m = l.merged(1);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!("already landed {r} as {m} (#1)")),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "{} kept at its head {local}, which adds only clean merges of origin/main to the commit that landed; lane cut --slot starts its next branch",
            l.lane
        )),
        "{text}"
    );
    assert_eq!(l.fx.head(&l.fx.main), m, "the main checkout was synced");
    assert_eq!(l.ref_updates("feat-l"), 1);
}

#[test]
fn a_closed_pull_request_for_the_pushed_head_refuses_and_push_head_opens_a_new_one() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    l.pr(1, "CLOSED", &r, "main");
    l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_refused(
        &out,
        &format!(
            "pull request #1 for the pushed head {r} was closed; nothing was pushed: reopen it on GitHub if it should land, or push the lane's head to a new pull request with lane land --hosted --push-head."
        ),
    );
    assert_eq!(l.ref_updates("feat-l"), 1, "only the push by hand");
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());

    let out = l.land(&["--as", "orch", "--hosted", "--push-head"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!(
            "pull request #1 for the pushed head {r} was closed; pushing the lane's head {local}, as --push-head asks"
        )),
        "{}",
        stdout(&out)
    );
    assert_eq!(l.pr_state(1), "CLOSED");
    let m = l.merged(2);
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), local);
    assert_eq!(l.ref_updates("feat-l"), 2);
}

#[test]
fn push_head_lands_a_passing_pushed_head_and_pushes_nothing() {
    let l = Land::new();
    let r = l.head.clone();
    l.merge_main_on_top();
    l.proof(&format!("gate-proof: hosted {r} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted", "--push-head"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(!stdout(&out).contains("pushing"), "{}", stdout(&out));
    let m = l.merged(1);
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), r);
    assert_eq!(l.ref_updates("feat-l"), 1, "only the push by hand");
    let last = l.last_log();
    assert_eq!(last["target"], "hosted push-head");
    assert_eq!(last["result"], "done");
}

#[test]
fn a_pull_request_that_still_shows_the_old_head_after_a_push_refuses_once_and_the_next_run_lands() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    l.proof_at(1, &format!("gate-proof: not-hosted {r}: {}", failed(&r)), 1);
    l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
    // GitHub shows R on the pull request for longer than the run looks after its push of the
    // lane's head: four more looks, then the refusal.
    l.knob("view-head", &r);
    let out = l.land(&["--as", "orch", "--hosted", "--push-head"]);
    assert_refused(&out, &format!("Pull request #1 shows head {r}"));
    let again = format!("pull request #1 still shows head {r} after this run's push");
    assert_eq!(stdout(&out).matches(&again).count(), 4, "{}", stdout(&out));
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(local.as_str()));
    fs::remove_file(l.fx.stub.join("view-head")).expect("knob");
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let m = l.merged(1);
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), local);
    assert_eq!(l.ref_updates("feat-l"), 2);
}

#[test]
fn push_head_pushes_and_judges_the_lanes_head_when_the_pushed_head_is_refused() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    l.proof_at(1, &format!("gate-proof: not-hosted {r}: {}", failed(&r)), 1);
    l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted", "--push-head"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!(
            "the pushed head {r} has no passing hosted gate ({}); pushing the lane's head {local}, as --push-head asks",
            failed(&r)
        )),
        "{}",
        stdout(&out)
    );
    assert_eq!(l.ref_updates("feat-l"), 2);
    assert_eq!(
        l.cargo_calls(),
        vec![
            hosted_proof(&l, &r),
            hosted_proof(&l, &local),
            hosted_proof(&l, &local)
        ]
    );
    assert!(
        l.gh_calls()
            .contains(&format!("pr merge 1 --merge --match-head-commit={local}")),
        "{:?}",
        l.gh_calls()
    );
    assert_eq!(
        l.gh_calls()
            .iter()
            .filter(|c| c.starts_with("pr create"))
            .count(),
        1
    );
    assert_eq!(l.last_log()["target"], "hosted push-head");
    // The lane's head is what landed, not a head with clean merges over it.
    assert!(
        stdout(&out).contains(&format!(
            "{} kept at the commit that landed; lane cut --slot starts its next branch",
            l.lane
        )),
        "{}",
        stdout(&out)
    );
    assert!(
        !stdout(&out).contains("adds only clean merges"),
        "{}",
        stdout(&out)
    );
}

impl Land {
    /// Pushes the lane's commit R with an open pull request for it, then commits a newer change
    /// in the lane, as a builder's fix while R's run goes; returns the lane's new head.
    fn commit_over_pushed_head(&self) -> String {
        self.push_by_hand(&self.head);
        self.pr(1, "OPEN", &self.head, "main");
        self.fx.commit_in(&self.lane, "e.txt", "e\n")
    }
}

/// What R's hosted gate says in a case of the table below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Green,
    Pending,
    Red,
}

/// Which head a case of the table below expects to land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lands {
    Nothing,
    PushedHead,
    LanesHead,
}

#[test]
fn a_lane_ahead_of_its_pushed_head_pushes_only_over_a_refused_run_or_when_a_flag_says() {
    // (R's gate, flag, R's proofs asked, exit, pushes after the push by hand, what lands, words)
    #[rustfmt::skip]
    let cases = [
        (Gate::Green, None, 1, REFUSED, 0, Lands::Nothing, "whose hosted gate passed; nothing was pushed"),
        (Gate::Pending, None, 1, REFUSED, 0, Lands::Nothing, "whose hosted gate has no verdict yet (the gate check is in_progress; run"),
        (Gate::Red, None, 1, 0, 1, Lands::LanesHead, "has no passing hosted gate"),
        (Gate::Green, Some("--pushed-head"), 2, 0, 0, Lands::PushedHead, "as --pushed-head asks; the lane's newer commits stay unpushed"),
        (Gate::Pending, Some("--pushed-head"), 1, 75, 0, Lands::Nothing, "the gate check is in_progress"),
        (Gate::Red, Some("--pushed-head"), 1, REFUSED, 0, Lands::Nothing, "is refused by the hosted proof"),
        (Gate::Green, Some("--push-head"), 0, 0, 1, Lands::LanesHead, "as --push-head asks; the push cancels the pushed head's hosted run"),
        (Gate::Pending, Some("--push-head"), 0, 0, 1, Lands::LanesHead, "as --push-head asks; the push cancels the pushed head's hosted run"),
        (Gate::Red, Some("--push-head"), 0, 0, 1, Lands::LanesHead, "as --push-head asks; the push cancels the pushed head's hosted run"),
    ];
    for (gate, flag, r_proofs, exit, pushes, lands, words) in cases {
        let case = format!("{gate:?} {flag:?}");
        let l = Land::new();
        let r = l.head.clone();
        let local = l.commit_over_pushed_head();
        // Only where the lane keeps unlanded commits, since a freeing adds a cargo call.
        let folder = l.fx.builds.join("hylla-build-wt-feat-l");
        if lands == Lands::PushedHead {
            build_folder(&l, &folder);
        }
        let r_line = match gate {
            Gate::Green => (format!("gate-proof: hosted {r} run {RUN}"), 0),
            Gate::Pending => (
                format!("gate-proof: hosted-pending {r}: the gate check is in_progress; run {RUN}"),
                3,
            ),
            Gate::Red => (format!("gate-proof: not-hosted {r}: {}", failed(&r)), 1),
        };
        for n in 1..=r_proofs {
            l.proof_at(n, &r_line.0, r_line.1);
        }
        l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
        let mut args = vec!["--as", "orch", "--hosted"];
        args.extend(flag);
        let out = l.land(&args);
        let text = format!("{}{}", stdout(&out), stderr(&out));
        assert_eq!(code(&out), exit, "{case}: {text}");
        assert!(text.contains(words), "{case}: {text}");
        assert_eq!(l.ref_updates("feat-l"), 1 + pushes, "{case}");
        let mut proofs = vec![hosted_proof(&l, &r); r_proofs as usize];
        if lands == Lands::LanesHead {
            proofs.extend(vec![hosted_proof(&l, &local); 2]);
        }
        assert_eq!(l.cargo_calls(), proofs, "{case}");
        assert_eq!(l.fx.head(&l.lane), local, "{case}: the lane keeps its head");
        match lands {
            Lands::Nothing => {
                assert_eq!(
                    l.origin_ref("feat-l").as_deref(),
                    Some(r.as_str()),
                    "{case}"
                );
                assert_eq!(l.pr_state(1), "OPEN", "{case}");
                assert!(!l.in_origin_main(&r), "{case}");
            }
            Lands::PushedHead | Lands::LanesHead => {
                let want = if lands == Lands::PushedHead {
                    &r
                } else {
                    &local
                };
                let m = l.merged(1);
                let second =
                    l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
                assert_eq!(second.trim(), want, "{case}");
                assert!(
                    l.gh_calls()
                        .contains(&format!("pr merge 1 --merge --match-head-commit={want}")),
                    "{case}: {:?}",
                    l.gh_calls()
                );
            }
        }
        if exit == REFUSED && flag.is_none() {
            assert!(
                stderr(&out).contains(&format!(
                    "the lane's head {local} holds commits newer than the pushed head {r}, whose hosted gate "
                )),
                "{case}: {text}"
            );
            assert!(
                stderr(&out).ends_with(
                    "; nothing was pushed: lane land --hosted --pushed-head lands the pushed head as it is and leaves the lane's newer commits unpushed, and lane land --hosted --push-head pushes the lane's head, which cancels the pushed head's run.\n"
                ),
                "{case}: {text}"
            );
        }
        if gate == Gate::Red && flag.is_none() {
            assert!(
                stdout(&out).contains(&format!(
                    "the pushed head {r} has no passing hosted gate ({}); pushing the lane's head {local}, which holds newer commits",
                    failed(&r)
                )),
                "{case}: {text}"
            );
        }
        if lands == Lands::PushedHead {
            assert!(
                stdout(&out).contains(&format!(
                    "{} kept at its head {local}, which holds commits newer than {r} that are not landed and not pushed; lane cut --slot starts its next branch",
                    l.lane
                )),
                "{case}: {text}"
            );
            assert_eq!(l.last_log()["target"], "hosted pushed-head", "{case}");
            assert!(
                stdout(&out)
                    .contains("build output: left, since the lane holds commits that did not land"),
                "{case}: {text}"
            );
            assert!(trims(&l).is_empty(), "{case}: {:?}", trims(&l));
            assert!(
                folder.join("debug/deps").is_dir(),
                "{case}: the folder stays"
            );
            assert_eq!(
                l.fx.head(&l.fx.main),
                l.merged(1),
                "{case}: main was synced"
            );
            let cut = l.fx.lane(
                &l.fx.main,
                &[
                    "cut",
                    "--as",
                    "orch",
                    "--for",
                    "astra5c",
                    "next-b",
                    "--slot",
                    l.lane.as_str(),
                ],
            );
            assert_eq!(code(&cut), 0, "{case}: {}", stderr(&cut));
            assert!(
                stdout(&cut).contains("old branch feat-l keeps commits not in origin/main"),
                "{case}: {}",
                stdout(&cut)
            );
            assert_eq!(
                l.fx.git_text(&l.fx.main, &["rev-parse", "refs/heads/feat-l"])
                    .trim(),
                local,
                "{case}: the old branch keeps the newer commit"
            );
        }
    }
}

#[test]
fn a_lane_ahead_of_a_pushed_head_whose_run_has_a_failed_job_pushes_its_head() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.commit_over_pushed_head();
    let running = "the hosted gate's run is in_progress and its gate check has not started";
    l.proof_at(
        1,
        &format!("gate-proof: hosted-pending {r}: {running}; run {RUN}"),
        3,
    );
    l.proof(
        &format!("gate-proof: hosted-pending {local}: {running}; run {RUN}"),
        3,
    );
    l.knob(
        "run-jobs",
        r#"{"attempt":1,"jobs":[{"name":"lint","status":"completed","conclusion":"failure"},{"name":"mac crates","status":"in_progress","conclusion":""}]}"#,
    );
    let out = l.land(&["--as", "orch", "--hosted"]);
    let (o, e) = (stdout(&out), stderr(&out));
    assert_eq!(code(&out), 75, "{o}\n{e}");
    assert!(
        o.contains(&format!(
            "the pushed head {r}'s hosted run can only end red: job lint concluded failure; pushing the lane's head {local}, which holds newer commits, and its push replaces that run"
        )),
        "{o}"
    );
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(local.as_str()));
    assert_eq!(
        l.ref_updates("feat-l"),
        2,
        "the push by hand and the lane's head"
    );
    assert_eq!(
        l.cargo_calls(),
        vec![hosted_proof(&l, &r), hosted_proof(&l, &local)]
    );
    assert!(!l.in_origin_main(&local));
    assert_eq!(run_reads(&l), vec!["run view 7 --json=attempt,jobs"]);
}

/// The `run view` calls in the stub gh's log.
fn run_reads(l: &Land) -> Vec<String> {
    l.gh_calls()
        .into_iter()
        .filter(|c| c.starts_with("run view"))
        .collect()
}

#[test]
fn a_lane_ahead_of_a_pushed_head_whose_run_jobs_cannot_be_read_refuses_and_pushes_nothing() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.commit_over_pushed_head();
    let running = "the hosted gate's run is in_progress and its gate check has not started";
    l.proof(
        &format!("gate-proof: hosted-pending {r}: {running}; run {RUN}"),
        3,
    );
    l.knob("run-view-fails", "gh: Server Error (HTTP 502)");
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_refused(
        &out,
        &format!("the lane's head {local} holds commits newer than the pushed head {r}"),
    );
    let e = stderr(&out);
    assert!(
        e.contains("its run's jobs could not be read: gh ")
            && e.contains("failed (exit 1): gh: Server Error (HTTP 502)"),
        "{e}"
    );
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &r)]);
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(r.as_str()));
    assert_eq!(l.ref_updates("feat-l"), 1, "only the push by hand");
    assert_eq!(run_reads(&l), vec!["run view 7 --json=attempt,jobs"]);
}

#[test]
fn a_lane_ahead_of_a_pushed_head_with_no_open_pull_request_pushes_its_head_with_no_proof_of_it() {
    let l = Land::new();
    l.push_by_hand(&l.head);
    let local = l.fx.commit_in(&l.lane, "e.txt", "e\n");
    l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(l.ref_updates("feat-l"), 2);
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &local); 2]);
    assert!(
        l.gh_calls().contains(&format!(
            "pr list --head=feat-l --state=all --limit=200 --json={FIELDS}"
        )),
        "{:?}",
        l.gh_calls()
    );
}

#[test]
fn an_open_pull_request_that_still_shows_an_older_head_guards_the_pushed_head() {
    let l = Land::new();
    let r = l.head.clone();
    let older = l.fx.git_text(&l.lane, &["rev-parse", &format!("{r}^")]);
    let local = l.commit_over_pushed_head();
    // GitHub still shows the head before R on the open pull request.
    l.pr(1, "OPEN", older.trim(), "main");
    l.pin(1);
    l.proof(
        &format!("gate-proof: hosted-pending {r}: the gate check is in_progress; run {RUN}"),
        3,
    );
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_refused(
        &out,
        &format!("the lane's head {local} holds commits newer than the pushed head {r}"),
    );
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &r)]);
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(r.as_str()));
    assert_eq!(l.ref_updates("feat-l"), 1, "only the push by hand");
}

#[test]
fn a_closed_pull_request_for_a_pushed_head_the_lane_is_ahead_of_refuses_unless_push_head() {
    let l = Land::new();
    let r = l.head.clone();
    l.push_by_hand(&r);
    l.pr(1, "CLOSED", &r, "main");
    let local = l.fx.commit_in(&l.lane, "e.txt", "e\n");
    l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_refused(
        &out,
        &format!(
            "pull request #1 for the pushed head {r} was closed; nothing was pushed: reopen it on GitHub if it should land, or push the lane's head to a new pull request with lane land --hosted --push-head."
        ),
    );
    assert_eq!(l.last_log()["refusal"]["kind"], "PushedHeadClosed");
    assert_eq!(l.ref_updates("feat-l"), 1, "only the push by hand");
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
    assert!(
        !l.gh_calls().iter().any(|c| c.starts_with("pr create")),
        "{:?}",
        l.gh_calls()
    );

    let out = l.land(&["--as", "orch", "--hosted", "--push-head"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(l.pr_state(1), "CLOSED");
    let m = l.merged(2);
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), local);
}

#[test]
fn pushed_head_on_a_diverged_remote_branch_refuses_as_diverged() {
    let l = Land::new();
    let r = l.head.clone();
    // Origin's branch holds a commit the lane lacks.
    l.fx.git(&l.lane, &["switch", "-q", "--detach", &format!("{r}^")]);
    let other = l.fx.commit_in(&l.lane, "o.txt", "o\n");
    l.push_by_hand(&other);
    l.fx.git(&l.lane, &["switch", "-q", "feat-l"]);
    let out = l.land(&["--as", "orch", "--hosted", "--pushed-head"]);
    assert_refused(
        &out,
        &format!(
            "origin's feat-l holds 1 commit the lane's head {r} lacks, and the lane's head holds 1 commit origin's feat-l lacks; nothing was pushed: after git fetch origin, read origin's commits with git log --oneline {r}..origin/feat-l, then merge them into the lane if they belong or land the lane from a new branch, and never force a push."
        ),
    );
    assert_eq!(l.last_log()["refusal"]["kind"], "RemoteDiverged");
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(other.as_str()));
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
}

#[test]
fn a_refused_proof_of_the_head_push_head_pushed_says_it_was_pushed() {
    let l = Land::new();
    let local = l.commit_over_pushed_head();
    l.proof(
        &format!("gate-proof: not-hosted {local}: {}", failed(&local)),
        1,
    );
    let out = l.land(&["--as", "orch", "--hosted", "--push-head"]);
    assert_refused(
        &out,
        &format!(
            "the lane's head {local}, pushed as --push-head asked, has no passing hosted gate ({}); do what the reason names, then run lane land --hosted again.",
            failed(&local)
        ),
    );
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(local.as_str()));
    assert_eq!(l.last_log()["refusal"]["kind"], "PushedLaneHeadNotHosted");
}

#[test]
fn pushed_head_with_no_pushed_head_below_the_lane_refuses_and_with_the_same_head_lands_it() {
    let l = Land::new();
    l.proof(&format!("gate-proof: hosted {} run {RUN}", l.head), 0);
    assert_refused(
        &l.land(&["--as", "orch", "--hosted", "--pushed-head"]),
        "origin's feat-l holds no commit the lane's head is ahead of, so --pushed-head has nothing to land; run lane land --hosted without it.",
    );
    assert!(l.gh_calls().is_empty(), "{:?}", l.gh_calls());
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
    assert_eq!(l.origin_ref("feat-l"), None);

    l.push_by_hand(&l.head);
    let out = l.land(&["--as", "orch", "--hosted", "--pushed-head"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(l.in_origin_main(&l.head));
    assert_eq!(l.ref_updates("feat-l"), 1);
}

#[test]
fn a_second_run_after_a_landing_whose_branch_github_deleted_finds_it_landed_and_pushes_nothing() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    l.proof(&format!("gate-proof: hosted {r} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let m = l.merged(1);
    // The repository deletes a head branch once its pull request merged.
    l.fx.git(&l.fx.origin, &["update-ref", "-d", "refs/heads/feat-l"]);
    let (gh, cargo) = (l.gh_calls().len(), l.cargo_calls().len());
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert_eq!(
        first_line(&out),
        format!(
            "already landed {r} as {m} (#1); the lane's head {local} adds only clean merges of origin/main to it"
        )
    );
    assert!(
        text.contains(&format!(
            "{} kept at its head {local}, which adds only clean merges of origin/main to the commit that landed",
            l.lane
        )),
        "{text}"
    );
    assert_eq!(l.origin_ref("feat-l"), None, "nothing pushed");
    assert_eq!(l.cargo_calls().len(), cargo, "no proof asked");
    assert_eq!(
        l.gh_calls()[gh..],
        [format!(
            "pr list --head=feat-l --state=merged --limit=200 --json={FIELDS}"
        )],
        "only the read of merged pull requests"
    );
    let last = l.last_log();
    assert_eq!(last["result"], "done");
    assert_eq!(last["commit"], m.as_str());
    assert_eq!(last["pr"], 1);

    // With no merged pull request to name, the lane still holds nothing to land.
    let l = Land::new();
    let base = l.fx.git_text(&l.lane, &["rev-parse", "HEAD^"]);
    l.fx.git(&l.lane, &["reset", "-q", "--hard", base.trim()]);
    l.fx.advance_origin("d.txt", "d\n");
    l.fx.git(&l.lane, &["fetch", "-q", "origin"]);
    l.fx.git(
        &l.lane,
        &["merge", "-q", "--no-ff", "--no-edit", "origin/main"],
    );
    let local = l.fx.head(&l.lane);
    let out = l.land(&["--as", "orch", "--hosted"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(
        first_line(&out),
        format!(
            "already in origin/main: the lane's head {local} adds only clean merges of origin/main, so nothing is left to land"
        )
    );
    assert_eq!(l.origin_ref("feat-l"), None);
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
}

#[test]
fn pushed_head_on_a_lane_whose_own_head_main_holds_names_that_head_landed() {
    // The lane's newer commit reached main by another pull request while origin's branch stayed
    // at R: no line may call it unlanded.
    let l = Land::new();
    let r = l.head.clone();
    l.push_by_hand(&r);
    let local = l.fx.commit_in(&l.lane, "e.txt", "e\n");
    let spec = format!("{local}:refs/heads/other");
    l.fx.git(&l.lane, &["push", "-q", "origin", &spec]);
    l.fx.git(&l.fx.seed, &["fetch", "-q", "origin"]);
    l.fx.git(
        &l.fx.seed,
        &["merge", "-q", "--no-ff", "--no-edit", "origin/other"],
    );
    l.fx.git(&l.fx.seed, &["push", "-q", "origin", "main"]);
    let out = l.land(&["--as", "orch", "--hosted", "--pushed-head"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!("already in origin/main: {local}")),
        "{text}"
    );
    assert!(!text.contains("not landed"), "{text}");
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(r.as_str()));
    assert!(l.cargo_calls().is_empty(), "{:?}", l.cargo_calls());
}

#[test]
fn a_wait_survives_a_fetch_that_lost_a_ref_lock_after_it_and_still_lands() {
    let l = Land::new();
    let h = &l.head;
    l.fx.stub_git();
    // The first look is pending; the fetch right after the wait's green look loses to another
    // session's fetch once.
    l.proof_at(
        1,
        &format!("gate-proof: hosted-pending {h}: the gate check is in_progress; run {RUN}"),
        3,
    );
    l.proof(&format!("gate-proof: hosted {h} run {RUN}"), 0);
    l.fx.fetch_fails(2, common::LOST_REF_LOCK);
    let out = l.land(&["--as", "orch", "--hosted", "--wait"]);
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    let waited = text
        .find("hosted gate: the gate check is in_progress")
        .unwrap_or_else(|| panic!("no wait: {text}"));
    let retried: Vec<_> = text
        .match_indices("fetch --quiet origin: another fetch held a ref lock (try 1 of 4: error: cannot lock ref")
        .collect();
    assert_eq!(retried.len(), 1, "{text}");
    assert!(retried[0].0 > waited, "the retry is after the wait: {text}");
    assert!(l.in_origin_main(h));
    assert_eq!(l.pr_state(1), "MERGED");
    assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, h); 3]);
    assert!(l.fx.fetch_calls() >= 4, "{}", l.fx.fetch_calls());
}

impl Land {
    /// Commits each of `files` in the lane in one commit, as a builder's change; the lane's head
    /// becomes the head that lands.
    fn change(&mut self, files: &[&str]) {
        for f in files {
            self.fx.write(&self.lane, f, &format!("{f}\n"));
            self.fx.git(&self.lane, &["add", f]);
        }
        self.fx
            .git(&self.lane, &["commit", "-q", "-m", "test: the change"]);
        self.head = self.fx.head(&self.lane);
    }

    /// Commits each of `files` to origin's main, one commit each, as other landings do.
    fn main_moves(&self, files: &[&str]) {
        for f in files {
            self.fx.advance_origin(f, &format!("main's {f}\n"));
        }
    }

    /// Every `gate-overlap` call the stub cargo saw, with the folder it ran in.
    fn overlap_calls(&self) -> Vec<String> {
        self.lines("overlap.log")
    }

    /// The map's answer: `out` on stdout and exit `code`.
    fn map_says(&self, out: &str, code: i32) {
        self.knob("overlap.out", &format!("{out}\n"));
        self.knob("overlap.code", &format!("{code}\n"));
    }

    fn merged_nothing(&self) -> bool {
        !self.in_origin_main(&self.head)
            && !self.gh_calls().iter().any(|c| c.starts_with("pr merge"))
    }
}

/// How a row of the table below ends. `{h}` stands for the head and `{lane}` for the lane.
enum Ends {
    /// Lands, with this line on stdout, or with no line naming main's move when `None`.
    Lands(Option<&'static str>),
    /// Refuses (77) with these words and merges nothing.
    Refused(&'static str),
    /// Fails (1) with these words and merges nothing.
    Fails(&'static str),
}

/// A row of the table below: the case, the route, what main gained, what the branch changed
/// (beside the fixture's c.txt), the map's answer, whether the map is asked, and how it ends.
type Row<'a> = (
    &'a str,
    &'a str,
    &'a [&'a str],
    &'a [&'a str],
    Option<(&'a str, i32)>,
    bool,
    Ends,
);

#[test]
fn a_landing_refuses_when_main_moved_since_its_head_where_its_change_reaches() {
    let sqlite = "crates/hylla-storage-sqlite/src/schema.rs";
    let mcp = "crates/hylla-mcp/src/tools.rs";
    let glossary = "crates/hylla-glossary/src/lib.rs";
    let tool = ".claude/hooks/guard.sh";
    let apart = "main moved 1 commit(s) since {h}, but in nothing this change reaches; landing it";
    let rows: &[Row<'_>] = &[
        (
            "the head holds main",
            "--hosted",
            &[],
            &[mcp],
            None,
            false,
            Ends::Lands(None),
        ),
        (
            "main moved in an unrelated crate",
            "--hosted",
            &[glossary],
            &[mcp],
            Some(("gate-overlap: none", 0)),
            true,
            Ends::Lands(Some(apart)),
        ),
        (
            "pull requests 641 and 644: main moved in the same crate",
            "--hosted",
            &["crates/hylla-storage-sqlite/src/probe.rs"],
            &[sqlite],
            Some(("gate-overlap: overlap hylla-storage-sqlite", 0)),
            true,
            Ends::Refused(
                "main has moved in hylla-storage-sqlite since {h}, and gate never ran that with this change; merge main into the lane (lane sync --as <your name> --lane {lane}), then run lane land --hosted --push-head, which pushes the lane's head, and land when gate is green on it.",
            ),
        ),
        (
            "pull requests 632 and 635: main moved in a crate the branch's crate depends on",
            "--hosted",
            &["crates/hylla-storage-sqlite/src/lib.rs"],
            &[mcp],
            Some(("gate-overlap: overlap hylla-mcp", 0)),
            true,
            Ends::Refused("main has moved in hylla-mcp since {h}"),
        ),
        (
            "main moved in a crate the branch reaches only through its dependents",
            "--hosted",
            &["crates/hylla-cli/src/main.rs"],
            &[sqlite],
            Some(("gate-overlap: overlap hylla-cli", 0)),
            true,
            Ends::Refused("main has moved in hylla-cli since {h}"),
        ),
        (
            "pull request 603: main moved under xtask, the map asked nothing",
            "--hosted",
            &["xtask/src/guard.rs"],
            &[mcp],
            None,
            false,
            Ends::Refused("main has moved in xtask/ since {h}"),
        ),
        (
            "main moved hosted CI",
            "--hosted",
            &[".github/workflows/hosted-gate.yml"],
            &[mcp],
            None,
            false,
            Ends::Refused("main has moved in .github/ since {h}"),
        ),
        (
            "the map fails",
            "--hosted",
            &[glossary],
            &[mcp],
            Some(("", 1)),
            true,
            Ends::Fails("gate-overlap"),
        ),
        (
            "the map gives no answer",
            "--hosted",
            &[glossary],
            &[mcp],
            Some(("gate-overlap: maybe", 0)),
            true,
            Ends::Fails(
                "xtask gate-overlap gave no one answer of none or overlap: gate-overlap: maybe",
            ),
        ),
        (
            "a tooling change after main moved under xtask",
            "--tooling",
            &["xtask/src/guard.rs"],
            &[tool],
            None,
            false,
            Ends::Refused(
                "main has moved in xtask/ since {h}, which is xtask or a tool this change changes too; merge main into the lane (lane sync --as <your name> --lane {lane}), run lint and the tool's own tests on the new head, then run lane land --tooling again.",
            ),
        ),
        (
            "a tooling change after main moved in the same tool",
            "--tooling",
            &[".claude/hooks/README.md"],
            &[tool],
            None,
            false,
            Ends::Refused("main has moved in .claude/hooks/ since {h}"),
        ),
        (
            "a tooling change after main moved elsewhere",
            "--tooling",
            &[mcp, "scripts/other.sh"],
            &[tool],
            None,
            false,
            Ends::Lands(Some(
                "main moved 2 commit(s) since {h}, but not under xtask or a tool this change changes; landing it",
            )),
        ),
        (
            "a docs change after main moved under xtask",
            "--docs-only",
            &["xtask/src/guard.rs"],
            &["docs/notes.md"],
            None,
            false,
            Ends::Lands(None),
        ),
    ];
    for (case, flag, main, branch, map, asks, ends) in rows {
        let mut l = Land::new();
        l.change(branch);
        l.main_moves(main);
        let h = l.head.clone();
        let proof = match *flag {
            "--hosted" => format!("gate-proof: hosted {h} run {RUN}"),
            "--tooling" => format!("gate-proof: tooling {h} 2 path(s)"),
            _ => format!("gate-proof: docs-only {h} 1 path(s)"),
        };
        l.proof(&proof, 0);
        if let Some((out, code)) = map {
            l.map_says(out, *code);
        }
        let out = l.land(&["--as", "orch", flag]);
        let words = |w: &str| w.replace("{h}", &h).replace("{lane}", l.lane.as_str());
        let (text, err) = (stdout(&out), stderr(&out));
        match ends {
            Ends::Lands(line) => {
                assert_eq!(code(&out), 0, "{case}: {text}\n{err}");
                assert!(l.in_origin_main(&h), "{case}");
                match line {
                    Some(line) => assert!(text.contains(&words(line)), "{case}: {text}"),
                    None => assert!(!text.contains("main moved"), "{case}: {text}"),
                }
            }
            Ends::Refused(w) => {
                assert_eq!(code(&out), REFUSED, "{case}: {text}\n{err}");
                assert!(err.contains(&words(w)), "{case}: {err}");
                assert!(l.merged_nothing(), "{case}");
            }
            Ends::Fails(w) => {
                assert_eq!(code(&out), 1, "{case}: {text}\n{err}");
                assert!(err.contains(w), "{case}: {err}");
                assert!(l.merged_nothing(), "{case}");
            }
        }
        let calls = l.overlap_calls();
        if *asks {
            let side = |flag: &str, paths: &[&str]| -> String {
                paths.iter().map(|p| format!(" {flag} {p}")).collect()
            };
            let mut mine = vec!["c.txt"];
            mine.extend_from_slice(branch);
            mine.sort_unstable();
            let mut theirs = main.to_vec();
            theirs.sort_unstable();
            let want = format!(
                "{}|run --locked --quiet --package xtask -- gate-overlap{}{}",
                l.fx.main,
                side("--main", &theirs),
                side("--branch", &mine)
            );
            assert_eq!(calls, vec![want], "{case}");
        } else {
            assert!(calls.is_empty(), "{case}: {calls:?}");
        }
    }
}

#[test]
fn a_pushed_head_older_than_main_where_they_meet_refuses_and_push_head_pushes_the_lanes_head() {
    // Each case: whether --push-head is passed, and whether main moved again after the lane
    // merged it, so the lane's head lacks the newest main.
    for (push_head, behind) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("push-head {push_head}, behind {behind}");
        let l = Land::new();
        let r = l.head.clone();
        let local = l.merge_main_on_top();
        if behind {
            l.fx.advance_origin("e.txt", "e\n");
        }
        l.map_says("gate-overlap: overlap hylla-mcp", 0);
        l.proof_at(1, &format!("gate-proof: hosted {r} run {RUN}"), 0);
        l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
        let mut args = vec!["--as", "orch", "--hosted"];
        if push_head {
            args.push("--push-head");
        }
        let out = l.land(&args);
        let (text, err) = (stdout(&out), stderr(&out));
        if push_head && !behind {
            assert_eq!(code(&out), 0, "{case}: {text}\n{err}");
            assert!(
                text.contains(&format!(
                    "the pushed head {r} is green, but main has moved in hylla-mcp since it; pushing the lane's head {local}, as --push-head asks"
                )),
                "{case}: {text}"
            );
            assert_eq!(l.ref_updates("feat-l"), 2, "{case}");
            let m = l.merged(1);
            let second =
                l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
            assert_eq!(second.trim(), local, "{case}");
            // The lane's head holds main, so only the pushed head was asked about.
            assert_eq!(l.overlap_calls().len(), 1, "{case}");
            continue;
        }
        assert_eq!(code(&out), REFUSED, "{case}: {text}\n{err}");
        let want = if behind {
            format!(
                "main has moved in hylla-mcp since {r}, and gate never ran that with this change; merge main into the lane (lane sync --as <your name> --lane {})",
                l.lane
            )
        } else {
            format!(
                "main has moved in hylla-mcp since {r}, and gate never ran that with this change; the lane's head {local} holds main, so run lane land --hosted --push-head, which pushes it, and land when gate is green on it."
            )
        };
        assert!(err.contains(&want), "{case}: {err}");
        assert_eq!(l.ref_updates("feat-l"), 1, "{case}: only the push by hand");
        assert!(
            !l.gh_calls().iter().any(|c| c.starts_with("pr merge")),
            "{case}: {:?}",
            l.gh_calls()
        );
        assert!(!l.in_origin_main(&r), "{case}");
    }
}

/// What R's run with no verdict yet does in a case of the table below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stale {
    /// The lane's merged head is pushed, with this run's line.
    Pushes,
    /// Nothing is pushed, and exit 75 names main's move and --push-head.
    Says,
    /// Nothing is pushed, and exit 75 says what it said before main's move was asked.
    AsBefore,
    /// The lane holds a real commit over R: what --hosted does over such a head, asked nothing.
    Ahead,
}

#[test]
fn a_pushed_head_with_no_verdict_yet_under_main_that_moved_where_it_meets_pushes_the_merged_head_with_push_head()
 {
    // (flag, whether main's move meets R's change, whether the lane holds a real commit, exit,
    // map asks, what happens)
    #[rustfmt::skip]
    let cases = [
        (Some("--push-head"), true, false, 75, 1, Stale::Pushes),
        (None, true, false, 75, 1, Stale::Says),
        (Some("--pushed-head"), true, false, 75, 1, Stale::Says),
        (Some("--push-head"), false, false, 75, 1, Stale::AsBefore),
        (None, false, false, 75, 1, Stale::AsBefore),
        (None, true, true, REFUSED, 0, Stale::Ahead),
        (Some("--push-head"), true, true, 75, 0, Stale::Ahead),
    ];
    for (flag, meet, real, exit, asks, ends) in cases {
        let case = format!("{flag:?} meets {meet} real commit {real}");
        let l = Land::new();
        let r = l.head.clone();
        let local = if real {
            l.fx.advance_origin("d.txt", "d\n");
            l.commit_over_pushed_head()
        } else {
            l.merge_main_on_top()
        };
        if meet {
            l.map_says("gate-overlap: overlap hylla-mcp", 0);
        }
        let running = "the gate check is in_progress";
        // --push-head over a real commit pushes with no look at R, so its first proof is L's.
        if !(real && flag.is_some()) {
            l.proof_at(
                1,
                &format!("gate-proof: hosted-pending {r}: {running}; run {RUN}"),
                3,
            );
        }
        l.proof(
            &format!("gate-proof: hosted-pending {local}: {running}; run {RUN}"),
            3,
        );
        let mut args = vec!["--as", "orch", "--hosted"];
        args.extend(flag);
        let out = l.land(&args);
        let text = format!("{}{}", stdout(&out), stderr(&out));
        assert_eq!(code(&out), exit, "{case}: {text}");
        assert_eq!(
            l.overlap_calls().len(),
            asks,
            "{case}: {:?}",
            l.overlap_calls()
        );
        let pushed_line = format!(
            "the pushed head {r}'s hosted run is not finished, but main has moved in hylla-mcp since it, so its verdict could not land; pushing the lane's head {local}, as --push-head asks"
        );
        let clause = format!(
            "main has already moved in hylla-mcp since it, so its verdict could not land, and lane land --hosted --push-head pushes the lane's merged head {local} now"
        );
        match ends {
            Stale::Pushes => {
                assert!(text.contains(&pushed_line), "{case}: {text}");
                assert_eq!(
                    l.origin_ref("feat-l").as_deref(),
                    Some(local.as_str()),
                    "{case}"
                );
                assert_eq!(l.ref_updates("feat-l"), 2, "{case}");
                assert!(
                    text.contains(&format!(
                        "{local} has no hosted gate verdict yet ({running}"
                    )),
                    "{case}: {text}"
                );
                assert_eq!(
                    l.cargo_calls(),
                    vec![hosted_proof(&l, &r), hosted_proof(&l, &local)],
                    "{case}"
                );
            }
            Stale::Says | Stale::AsBefore => {
                assert!(!text.contains("pushing the lane's head"), "{case}: {text}");
                assert_eq!(
                    l.origin_ref("feat-l").as_deref(),
                    Some(r.as_str()),
                    "{case}"
                );
                assert_eq!(l.ref_updates("feat-l"), 1, "{case}: only the push by hand");
                assert!(
                    text.contains(&format!("{r} has no hosted gate verdict yet ({running}")),
                    "{case}: {text}"
                );
                assert_eq!(
                    text.contains(&clause),
                    ends == Stale::Says,
                    "{case}: {text}"
                );
                assert_eq!(l.cargo_calls(), vec![hosted_proof(&l, &r)], "{case}");
            }
            Stale::Ahead => {
                let words = if flag.is_some() {
                    format!(
                        "pushing the lane's head {local} over the pushed head {r}, as --push-head asks"
                    )
                } else {
                    format!(
                        "the lane's head {local} holds commits newer than the pushed head {r}, whose hosted gate has no verdict yet"
                    )
                };
                assert!(text.contains(&words), "{case}: {text}");
                assert!(!text.contains("main has already moved"), "{case}: {text}");
            }
        }
        assert!(!l.in_origin_main(&r), "{case}");
        assert_eq!(l.fx.head(&l.lane), local, "{case}: the lane keeps its head");
    }
}

#[test]
fn a_wait_with_push_head_pushes_the_merged_head_after_one_look_at_a_stale_pushed_head() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.merge_main_on_top();
    l.map_says("gate-overlap: overlap hylla-mcp", 0);
    l.proof_at(
        1,
        &format!("gate-proof: hosted-pending {r}: the gate check is in_progress; run {RUN}"),
        3,
    );
    l.proof(&format!("gate-proof: hosted {local} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted", "--wait", "--push-head"]);
    let text = stdout(&out);
    assert_eq!(code(&out), 0, "{text}\n{}", stderr(&out));
    assert!(
        text.contains(&format!(
            "the pushed head {r}'s hosted run is not finished, but main has moved in hylla-mcp since it, so its verdict could not land; pushing the lane's head {local}, as --push-head asks"
        )),
        "{text}"
    );
    assert!(
        !text.contains("hosted gate: the gate check is in_progress"),
        "R's run is never waited on: {text}"
    );
    let m = l.merged(1);
    let second =
        l.fx.git_text(&l.fx.origin, &["rev-parse", &format!("{m}^2")]);
    assert_eq!(second.trim(), local);
    // One look at R, then L's wait and its proof before the merge; L holds main, so the map
    // is asked only about R.
    assert_eq!(
        l.cargo_calls(),
        vec![
            hosted_proof(&l, &r),
            hosted_proof(&l, &local),
            hosted_proof(&l, &local)
        ]
    );
    assert_eq!(l.overlap_calls().len(), 1);
}

#[test]
fn pushed_head_refuses_a_pushed_head_older_than_main_where_they_meet() {
    let l = Land::new();
    let r = l.head.clone();
    let local = l.commit_over_pushed_head();
    l.fx.advance_origin("d.txt", "d\n");
    l.map_says("gate-overlap: overlap hylla-mcp", 0);
    l.proof(&format!("gate-proof: hosted {r} run {RUN}"), 0);
    let out = l.land(&["--as", "orch", "--hosted", "--pushed-head"]);
    assert_refused(
        &out,
        &format!(
            "main has moved in hylla-mcp since {r}, and gate never ran that with this change; merge main into the lane (lane sync --as <your name> --lane {})",
            l.lane
        ),
    );
    assert_eq!(l.origin_ref("feat-l").as_deref(), Some(r.as_str()));
    assert_eq!(l.fx.head(&l.lane), local);
    assert!(!l.in_origin_main(&r));
}
