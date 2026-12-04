//! `lane land --hosted --batch`: several lanes' open pull requests land on one hosted run of main
//! with each of their heads merged in, through one batch pull request merged with a merge commit.

use super::*;

use std::process::Output;

/// Lanes `feat-l` and `feat-m`, each with one commit pushed and an open pull request, #1 and #2,
/// and a green hosted gate on whatever commit is judged.
struct Two {
    l: Land,
    second: Utf8PathBuf,
    h2: String,
}

fn open_pr(l: &Land, n: u32, branch: &str, head: &str) {
    l.pr(n, "OPEN", head, "main");
    fs::write(
        l.fx.stub.join(format!("prs/{n}/branch")),
        format!("{branch}\n"),
    )
    .expect("branch");
}

fn two() -> Two {
    let l = Land::new();
    let second = l.fx.make_lane("feat-m");
    let h2 = l.fx.commit_in(&second, "d.txt", "d\n");
    l.push_by_hand(&l.head);
    push_m(&l, &second, &h2);
    open_pr(&l, 1, "feat-l", &l.head);
    open_pr(&l, 2, "feat-m", &h2);
    l.proof(&format!("gate-proof: hosted __HEAD__ run {RUN}"), 0);
    Two { l, second, h2 }
}

fn push_m(l: &Land, second: &Utf8PathBuf, head: &str) {
    let spec = format!("{head}:refs/heads/feat-m");
    l.fx.git(second, &["push", "-q", "origin", &spec]);
}

impl Two {
    /// `lane land --hosted --batch <feat-l> <feat-m>` from the main checkout, with `more` flags.
    fn batch(&self, more: &[&str]) -> Output {
        let mut args = vec!["land", "--as", "orch", "--hosted"];
        args.extend_from_slice(more);
        args.extend(["--batch", self.l.lane.as_str(), self.second.as_str()]);
        self.l.fx.lane(&self.l.fx.main, &args)
    }

    /// The same batch run under another git identity, `who`.
    fn batch_as(&self, who: &str, more: &[&str]) -> Output {
        let mut args = vec!["land", "--as", "orch", "--hosted"];
        args.extend_from_slice(more);
        args.extend(["--batch", self.l.lane.as_str(), self.second.as_str()]);
        let email = format!("{who}@example.invalid");
        self.l
            .fx
            .cmd(common::BIN, &self.l.fx.main)
            .env("GIT_AUTHOR_NAME", who)
            .env("GIT_AUTHOR_EMAIL", &email)
            .env("GIT_COMMITTER_NAME", who)
            .env("GIT_COMMITTER_EMAIL", &email)
            .args(&args)
            .output()
            .expect("spawn lane")
    }

    /// The command a refusal names to drop this batch.
    fn drop_line(&self) -> String {
        format!(
            "lane land --as orch --hosted --drop --batch {} {}",
            self.l.lane, self.second
        )
    }

    fn calls(&self, start: &str) -> Vec<String> {
        self.l
            .gh_calls()
            .into_iter()
            .filter(|c| c.starts_with(start))
            .collect()
    }

    /// The batch branch the first `pr create` named.
    fn branch(&self) -> String {
        let create = self
            .calls("pr create")
            .into_iter()
            .next()
            .expect("pr create");
        let at = create.find("--head=batch-").expect("batch head") + "--head=".len();
        create[at..at + "batch-".len() + 9].to_owned()
    }

    /// Every `batch-` branch origin holds.
    fn batch_refs(&self) -> String {
        self.l.fx.git_text(
            &self.l.fx.origin,
            &["for-each-ref", "--format=%(refname)", "refs/heads/batch-*"],
        )
    }

    fn rev(&self, rev: &str) -> String {
        self.l
            .fx
            .git_text(&self.l.fx.origin, &["rev-parse", rev])
            .trim()
            .to_owned()
    }

    /// Nothing was pushed, opened, merged or closed, and no proof was asked.
    fn nothing_written(&self) {
        for start in ["pr create", "pr merge", "pr close"] {
            assert!(self.calls(start).is_empty(), "{:?}", self.l.gh_calls());
        }
        assert!(
            self.l.cargo_calls().is_empty(),
            "{:?}",
            self.l.cargo_calls()
        );
        assert_eq!(self.batch_refs(), "");
        assert_eq!(self.l.pr_state(1), "OPEN");
        assert_eq!(self.l.pr_state(2), "OPEN");
    }
}

fn out_text(out: &Output) -> String {
    format!("{}\n{}", stdout(out), stderr(out))
}

#[test]
fn two_green_lanes_land_by_one_batch_pull_request_merged_once_with_a_merge_commit() {
    let mut t = two();
    // The second lane changes the rules: the install runs once, after the one merge.
    t.l.fx.write(&t.second, ".hylla/constitutions.json", "{}\n");
    t.l.fx.git(&t.second, &["add", ".hylla/constitutions.json"]);
    t.l.fx
        .git(&t.second, &["commit", "-q", "-m", "docs: rules"]);
    t.h2 = t.l.fx.head(&t.second);
    push_m(&t.l, &t.second, &t.h2);
    let other = t.l.fx.make_lane("other-l");
    let main0 = t.rev("refs/heads/main");
    let out = t.batch(&[]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    let (h1, h2) = (&t.l.head, &t.h2);

    let creates = t.calls("pr create");
    assert_eq!(creates.len(), 1, "{creates:?}");
    assert!(
        creates[0].contains("--title=Batch of #1 #2"),
        "{}",
        creates[0]
    );
    assert!(
        creates[0].contains(&format!("#1 at {h1}")),
        "{}",
        creates[0]
    );
    assert!(
        creates[0].contains(&format!("#2 at {h2}")),
        "{}",
        creates[0]
    );
    let branch = t.branch();
    let m = t.l.merged(3);
    let f = t.rev(&format!("{m}^2"));
    // The branch names main and the pull requests with their heads, not the batch commit.
    let named = t.l.fx.stub.join("batch-name.txt");
    fs::write(&named, format!("main {main0}\n1 {h1}\n2 {h2}\n")).expect("name text");
    let id =
        t.l.fx
            .git_text(&t.l.fx.origin, &["hash-object", named.as_str()]);
    assert_eq!(branch, format!("batch-{}", &id.trim()[..9]), "{f}");
    assert_eq!(
        t.calls("pr merge"),
        vec![format!("pr merge 3 --merge --match-head-commit={f}")]
    );
    // main gets exactly the tree the run judged: main, then #1, then #2.
    assert_eq!(t.rev(&format!("{m}^1")), main0);
    assert_eq!(
        t.rev(&format!("{m}^{{tree}}")),
        t.rev(&format!("{f}^{{tree}}"))
    );
    assert_eq!(t.rev(&format!("{f}^2")), *h2);
    assert_eq!(t.rev(&format!("{f}^1^2")), *h1);
    assert_eq!(t.rev(&format!("{f}^1^1")), main0);
    for n in 1..=3 {
        assert_eq!(t.l.pr_state(n), "MERGED", "#{n}");
    }
    let text = stdout(&out);
    for line in [
        format!("landed {h1} as {m} (#1) by batch #3"),
        format!("landed {h2} as {m} (#2) by batch #3"),
        format!("removed the batch branch {branch}"),
        format!("{} kept at the commit that landed", t.l.lane),
        format!("{} kept at the commit that landed", t.second),
        format!("{other} merged"),
    ] {
        assert!(text.contains(&line), "{line}: {text}");
    }
    assert_eq!(t.batch_refs(), "");
    for call in t.l.gh_calls() {
        for bad in [
            "--squash",
            "--rebase",
            "--admin",
            "--auto",
            "--delete-branch",
            "--force",
        ] {
            assert!(!call.contains(bad), "{call}");
        }
    }
    assert_eq!(t.l.fx.head(&t.l.fx.main), m, "the main checkout was synced");
    assert_eq!(t.l.fx.head(&t.l.lane), *h1, "a batch lane keeps its head");
    assert_eq!(t.l.fx.head(&t.second), *h2, "a batch lane keeps its head");
    let main = t.l.fx.main.as_str();
    let installs: Vec<String> =
        t.l.cargo_calls()
            .into_iter()
            .filter(|c| c.contains("constitution"))
            .collect();
    let call = |root: &str| {
        format!("{main}|run --locked --quiet --package xtask -- constitution install --root {root}")
    };
    assert_eq!(installs, vec![call(main), call(other.as_str())]);
    let last = t.l.last_log();
    assert_eq!(last["result"], "done");
    assert_eq!(last["commit"], m.as_str());
    assert_eq!(last["pr"], 3);
    assert!(
        last["target"]
            .as_str()
            .is_some_and(|s| s.starts_with("hosted batch ")),
        "{last}"
    );
}

#[test]
fn a_second_run_finds_the_same_batch_and_a_run_after_a_lost_reply_merges_nothing_again() {
    let t = two();
    t.l.proof(
        &format!("gate-proof: hosted-pending __HEAD__: the gate check is in_progress; run {RUN}"),
        3,
    );
    let out = t.batch(&[]);
    assert_eq!(code(&out), 75, "{}", out_text(&out));
    assert!(
        stdout(&out)
            .contains("opened batch pull request #3 for #1 #2: https://github.invalid/o/r/pull/3"),
        "{}",
        stdout(&out)
    );
    let branch = t.branch();
    let out = t.batch(&[]);
    assert_eq!(code(&out), 75, "{}", out_text(&out));
    assert!(
        stdout(&out).contains("found batch pull request #3 for #1 #2"),
        "{}",
        stdout(&out)
    );
    assert_eq!(t.calls("pr create").len(), 1);
    assert_eq!(t.l.ref_updates(&branch), 1, "pushed once");
    assert_eq!(t.l.pr_state(3), "OPEN");

    t.l.proof(&format!("gate-proof: hosted __HEAD__ run {RUN}"), 0);
    let out = t.batch(&["--wait"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert_eq!(t.calls("pr create").len(), 1);
    assert_eq!(t.calls("pr merge").len(), 1);
    let m = t.l.merged(3);

    // The run died after the merge: the main checkout never moved.
    t.l.fx
        .git(&t.l.fx.main, &["reset", "-q", "--hard", &format!("{m}^1")]);
    let out = t.batch(&[]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert_eq!(t.calls("pr merge").len(), 1, "no merge is made again");
    assert_eq!(t.calls("pr create").len(), 1);
    for (h, n) in [(&t.l.head, 1), (&t.h2, 2)] {
        let line = format!("already landed {h} as {m} (#{n}) by batch #3");
        assert!(stdout(&out).contains(&line), "{line}: {}", stdout(&out));
    }
    assert_eq!(t.l.fx.head(&t.l.fx.main), m);
}

#[test]
fn a_conflict_refuses_the_whole_batch_naming_both_sides_and_writes_nothing() {
    for against_main in [false, true] {
        let t = two();
        let words = if against_main {
            t.l.fx.advance_origin("d.txt", "main\n");
            "pull request #2 conflicts with main in d.txt"
        } else {
            let h2 = t.l.fx.commit_in(&t.second, "c.txt", "other\n");
            push_m(&t.l, &t.second, &h2);
            "pull request #2 conflicts with #1 in c.txt"
        };
        let out = t.batch(&[]);
        assert_eq!(code(&out), REFUSED, "{against_main}: {}", out_text(&out));
        assert!(
            stderr(&out).contains(words),
            "{against_main}: {}",
            stderr(&out)
        );
        t.nothing_written();
    }
}

#[test]
fn a_red_batch_stays_open_merges_nothing_and_lands_when_the_same_command_finds_it_green() {
    let t = two();
    t.l.proof(
        &format!(
            "gate-proof: not-hosted __HEAD__: the gate check concluded failure; failed jobs: lint; run {RUN}"
        ),
        1,
    );
    let out = t.batch(&[]);
    assert_eq!(code(&out), REFUSED, "{}", out_text(&out));
    let drop = t.drop_line();
    for words in [
        "failed jobs: lint",
        "batch pull request #3 for #1 #2 has no passing hosted gate",
        "nothing landed",
        "run the failed job again on GitHub if it failed before our code ran",
        drop.as_str(),
        "then land them one at a time to find the one at fault",
    ] {
        assert!(stderr(&out).contains(words), "{words}: {}", stderr(&out));
    }
    let branch = t.branch();
    assert!(t.calls("pr close").is_empty(), "{:?}", t.l.gh_calls());
    assert_eq!(t.l.pr_state(3), "OPEN");
    assert_eq!(t.batch_refs().trim(), format!("refs/heads/{branch}"));
    assert_eq!(t.l.pr_state(1), "OPEN");
    assert_eq!(t.l.pr_state(2), "OPEN");
    assert!(!t.l.in_origin_main(&t.l.head));
    assert!(t.calls("pr merge").is_empty());

    // The failed job ran again on GitHub, on the same commit, and passed.
    t.l.proof(&format!("gate-proof: hosted __HEAD__ run {RUN}"), 0);
    let out = t.batch(&[]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert_eq!(t.calls("pr create").len(), 1);
    assert_eq!(t.calls("pr merge").len(), 1);
    assert_eq!(t.l.pr_state(3), "MERGED");
    assert_eq!(t.batch_refs(), "");
}

#[test]
fn drop_removes_the_batch_branch_first_then_closes_its_pull_request_and_a_second_drop_finds_none() {
    let t = two();
    t.l.proof(
        &format!(
            "gate-proof: not-hosted __HEAD__: the gate check concluded failure; failed jobs: lint; run {RUN}"
        ),
        1,
    );
    assert_eq!(code(&t.batch(&[])), REFUSED);
    let branch = t.branch();
    let out = t.batch(&["--drop"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    let text = stdout(&out);
    let removed = text
        .find(&format!("removed the batch branch {branch}"))
        .unwrap_or_else(|| panic!("{text}"));
    let closed = text
        .find("closed batch pull request #3")
        .unwrap_or_else(|| panic!("{text}"));
    assert!(removed < closed, "{text}");
    assert_eq!(t.l.pr_state(3), "CLOSED");
    assert_eq!(t.batch_refs(), "");
    assert_eq!(t.l.pr_state(1), "OPEN");
    assert_eq!(t.l.pr_state(2), "OPEN");
    assert!(t.calls("pr merge").is_empty());

    let out = t.batch(&["--drop"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert!(
        stdout(&out).contains("no batch of #1 #2 to drop"),
        "{}",
        stdout(&out)
    );
    assert_eq!(t.calls("pr close").len(), 1);
}

#[test]
fn a_batch_closed_by_hand_is_named_until_drop_removes_its_branch_then_a_new_one_opens() {
    let t = two();
    t.l.proof(
        &format!("gate-proof: hosted-pending __HEAD__: the gate check is in_progress; run {RUN}"),
        3,
    );
    assert_eq!(code(&t.batch(&[])), 75);
    let branch = t.branch();
    fs::write(t.l.fx.stub.join("prs/3/state"), "CLOSED\n").expect("close by hand");
    let out = t.batch(&[]);
    assert_eq!(code(&out), REFUSED, "{}", out_text(&out));
    for words in [
        "batch pull request #3 for #1 #2 was closed".to_owned(),
        t.drop_line(),
    ] {
        assert!(stderr(&out).contains(&words), "{words}: {}", stderr(&out));
    }
    assert_eq!(t.calls("pr create").len(), 1);

    // The branch outlived its closed pull request, as after a run that died between the two steps.
    let out = t.batch(&["--drop"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert!(
        stdout(&out).contains(&format!("removed the batch branch {branch}")),
        "{}",
        stdout(&out)
    );
    assert!(t.calls("pr close").is_empty(), "{:?}", t.l.gh_calls());
    assert_eq!(t.batch_refs(), "");

    t.l.proof(&format!("gate-proof: hosted __HEAD__ run {RUN}"), 0);
    let out = t.batch(&[]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert_eq!(t.calls("pr create").len(), 2);
    assert_eq!(t.l.pr_state(4), "MERGED");
    assert!(t.l.in_origin_main(&t.h2));
}

#[test]
fn a_batch_merge_cancels_the_runs_still_going_of_each_landed_pull_request() {
    for fails in [false, true] {
        let t = two();
        let (h1, h2) = (t.l.head.as_str(), t.h2.as_str());
        let runs = [
            run_json(11, "in_progress", h1, "feat-l", "pull_request"),
            run_json(12, "queued", h2, "feat-m", "pull_request"),
            run_json(13, "completed", h2, "feat-m", "pull_request"),
            run_json(14, "in_progress", h2, "feat-l", "pull_request"),
        ];
        t.l.knob("runs", &format!("[{}]", runs.join(",")));
        if fails {
            t.l.knob("run-cancel-fails", "HTTP 500");
        }
        let out = t.batch(&[]);
        assert_eq!(code(&out), 0, "{fails}: {}", out_text(&out));
        assert_eq!(
            t.calls("run cancel"),
            vec!["run cancel 11".to_owned(), "run cancel 12".to_owned()],
            "{fails}"
        );
        for (id, h) in [(11, h1), (12, h2)] {
            let line = if fails {
                format!("hosted gate: run {id} of {h} not cancelled")
            } else {
                format!("hosted gate: cancelled run {id} of {h}")
            };
            assert!(stdout(&out).contains(&line), "{line}: {}", stdout(&out));
        }
    }
}

#[test]
fn the_batch_is_found_under_another_identity_and_a_branch_holding_another_commit_refuses() {
    let t = two();
    t.l.proof(
        &format!("gate-proof: hosted-pending __HEAD__: the gate check is in_progress; run {RUN}"),
        3,
    );
    assert_eq!(code(&t.batch(&[])), 75);
    let branch = t.branch();
    let out = t.batch_as("u", &[]);
    assert_eq!(code(&out), 75, "{}", out_text(&out));
    assert!(
        stdout(&out).contains("found batch pull request #3 for #1 #2"),
        "{}",
        stdout(&out)
    );
    assert_eq!(t.calls("pr create").len(), 1);
    assert_eq!(t.l.ref_updates(&branch), 1, "pushed once");

    let f = t.rev(&format!("refs/heads/{branch}"));
    let main0 = t.rev("refs/heads/main");
    let origin = &t.l.fx.origin;
    let forged =
        t.l.fx
            .git_text(
                origin,
                &[
                    "commit-tree",
                    &format!("{main0}^{{tree}}"),
                    "-p",
                    &format!("{f}^1"),
                    "-p",
                    &t.h2,
                    "-m",
                    "forged",
                ],
            )
            .trim()
            .to_owned();
    for (case, at) in [
        ("another commit", main0.as_str()),
        ("another tree", forged.as_str()),
    ] {
        t.l.fx
            .git(origin, &["update-ref", &format!("refs/heads/{branch}"), at]);
        let out = t.batch(&[]);
        assert_eq!(code(&out), REFUSED, "{case}: {}", out_text(&out));
        for words in [branch.clone(), t.drop_line()] {
            assert!(
                stderr(&out).contains(&words),
                "{case}: {words}: {}",
                stderr(&out)
            );
        }
        assert_eq!(t.calls("pr create").len(), 1, "{case}");
    }
}

/// A commit on origin's main, made through the seed clone by the n-th cargo call as another
/// landing would, changing `file`.
fn main_moves_at(l: &Land, n: u32, file: &str) {
    l.knob(&format!("run.{n}"), &main_moves(l, file));
}

/// The same commit on origin's main, made by the k-th `gate-overlap` ask: after the move that ask
/// judges was read.
fn main_moves_in_ask(l: &Land, k: u32, file: &str) {
    l.knob(&format!("overlap-run.{k}"), &main_moves(l, file));
}

/// The script that puts a commit changing `file` on origin's main through the seed clone.
fn main_moves(l: &Land, file: &str) -> String {
    let seed = l.fx.seed.as_str();
    format!(
        "cd '{seed}' && git fetch -q origin && git checkout -q main && git reset -q --hard origin/main && mkdir -p \"$(dirname '{file}')\" && echo moved > '{file}' && git add '{file}' && git -c commit.gpgsign=false commit -qm 'chore: main moves' && git push -q origin main\n"
    )
}

#[test]
fn a_green_batch_whose_main_moved_merges_as_it_is_where_nothing_meets_and_is_void_where_it_meets() {
    // Each case: its name, the file main's move changes, what the map says, the words of the
    // void (none when the batch merges as it is), and how many gate-overlap asks the run makes.
    let cases: &[(&str, &str, &str, Option<&str>, usize)] = &[
        ("nothing meets", "moved.txt", "gate-overlap: none", None, 1),
        (
            "the map meets",
            "moved.txt",
            "gate-overlap: overlap hylla-mcp",
            Some("where the batch reaches: hylla-mcp"),
            1,
        ),
        (
            "a gate folder moved",
            ".github/moved.yml",
            "gate-overlap: none",
            Some("where the batch reaches: .github/"),
            0,
        ),
    ];
    for (case, file, map, void, asks) in cases {
        let t = two();
        let main0 = t.rev("refs/heads/main");
        // The first proof's cargo moves origin's main, as another landing would.
        main_moves_at(&t.l, 1, file);
        t.l.map_says(map, 0);
        let out = t.batch(&[]);
        assert_eq!(code(&out), 0, "{case}: {}", out_text(&out));
        let text = stdout(&out);
        assert_eq!(t.l.overlap_calls().len(), *asks, "{case}: {text}");
        let landed_by = if let Some(words) = void {
            for line in [
                "batch pull request #3 is void: origin/main moved from",
                words,
                "proof: the tested tree",
            ] {
                assert!(text.contains(line), "{case}: {line}: {text}");
            }
            assert!(!text.contains("does not reach"), "{case}: {text}");
            assert_eq!(t.l.pr_state(3), "CLOSED", "{case}");
            assert_eq!(t.calls("pr create").len(), 2, "{case}");
            4
        } else {
            for line in [
                "main moved 1 commit(s) since the batch was built, but in nothing this batch reaches; merging it".to_owned(),
                format!("proof: main moved where the batch does not reach: 1 commit(s) since {main0}, in {file}"),
            ] {
                assert!(text.contains(&line), "{case}: {line}: {text}");
            }
            assert!(!text.contains("is void"), "{case}: {text}");
            assert!(!text.contains("the tested tree"), "{case}: {text}");
            assert_eq!(t.calls("pr create").len(), 1, "{case}");
            3
        };
        let m = t.l.merged(landed_by);
        let f = t.rev(&format!("{m}^2"));
        assert_eq!(
            t.calls("pr merge"),
            vec![format!(
                "pr merge {landed_by} --merge --match-head-commit={f}"
            )],
            "{case}"
        );
        // The merge sits on the main that moved, with the batch as its second parent.
        let moved = t.rev(&format!("{m}^1"));
        assert_ne!(moved, main0, "{case}");
        assert_eq!(t.rev(&format!("{moved}^1")), main0, "{case}");
        assert_eq!(t.rev(&format!("{f}^2")), t.h2, "{case}");
        assert_eq!(t.rev(&format!("{f}^1^2")), t.l.head, "{case}");
        for n in [1, 2, landed_by] {
            assert_eq!(t.l.pr_state(n), "MERGED", "{case}: #{n}");
        }
        for (h, n) in [(&t.l.head, 1), (&t.h2, 2)] {
            let line = format!("landed {h} as {m} (#{n}) by batch #{landed_by}");
            assert!(text.contains(&line), "{case}: {line}: {text}");
        }
        assert_eq!(t.batch_refs(), "", "{case}: the batch branch is removed");
    }
}

#[test]
fn a_rerun_after_main_moved_finds_the_batch_it_opened_and_judges_that_one() {
    // Each case: the file main's move changes, and the batch pull request that lands.
    for (file, lands) in [("e.txt", 3), (".github/e.yml", 4)] {
        let t = two();
        t.l.proof(
            &format!(
                "gate-proof: hosted-pending __HEAD__: the gate check is in_progress; run {RUN}"
            ),
            3,
        );
        assert_eq!(code(&t.batch(&[])), 75, "{file}");
        let branch = t.branch();
        let main0 = t.rev("refs/heads/main");
        t.l.fx.advance_origin(file, "main\n");

        let out = t.batch(&[]);
        assert_eq!(code(&out), 75, "{file}: {}", out_text(&out));
        assert!(
            stdout(&out).contains("found batch pull request #3 for #1 #2"),
            "{file}: {}",
            stdout(&out)
        );
        assert_eq!(t.calls("pr create").len(), 1, "{file}: no second batch");
        assert_eq!(t.l.ref_updates(&branch), 1, "{file}: pushed once");
        assert_eq!(t.l.pr_state(3), "OPEN", "{file}");
        assert!(
            t.l.overlap_calls().is_empty(),
            "{file}: a pending batch asks no map"
        );

        t.l.proof(&format!("gate-proof: hosted __HEAD__ run {RUN}"), 0);
        let out = t.batch(&[]);
        assert_eq!(code(&out), 0, "{file}: {}", out_text(&out));
        let text = stdout(&out);
        assert_eq!(t.calls("pr merge").len(), 1, "{file}");
        assert_eq!(t.l.pr_state(lands), "MERGED", "{file}");
        let m = t.l.merged(lands);
        if lands == 3 {
            let line = format!(
                "proof: main moved where the batch does not reach: 1 commit(s) since {main0}, in {file}"
            );
            assert!(text.contains(&line), "{file}: {line}: {text}");
            assert_eq!(t.calls("pr create").len(), 1, "{file}");
            assert_eq!(t.l.overlap_calls().len(), 1, "{file}");
        } else {
            assert!(
                text.contains("batch pull request #3 is void: origin/main moved from"),
                "{file}: {text}"
            );
            assert!(text.contains("proof: the tested tree"), "{file}: {text}");
            assert_eq!(t.l.pr_state(3), "CLOSED", "{file}");
            assert_eq!(t.calls("pr create").len(), 2, "{file}");
            assert!(t.l.overlap_calls().is_empty(), "{file}");
        }
        assert_eq!(t.batch_refs(), "", "{file}");

        // The run died after the merge: a run after the lost reply merges nothing again.
        t.l.fx
            .git(&t.l.fx.main, &["reset", "-q", "--hard", &format!("{m}^1")]);
        let out = t.batch(&[]);
        assert_eq!(code(&out), 0, "{file}: {}", out_text(&out));
        assert_eq!(
            t.calls("pr merge").len(),
            1,
            "{file}: no merge is made again"
        );
        for (h, n) in [(&t.l.head, 1), (&t.h2, 2)] {
            let line = format!("already landed {h} as {m} (#{n}) by batch #{lands}");
            assert!(
                stdout(&out).contains(&line),
                "{file}: {line}: {}",
                stdout(&out)
            );
        }
    }
}

#[test]
fn drop_finds_a_red_batch_left_on_an_older_main_and_leaves_any_other_batch_branch() {
    let t = two();
    t.l.proof(
        &format!(
            "gate-proof: not-hosted __HEAD__: the gate check concluded failure; failed jobs: lint; run {RUN}"
        ),
        1,
    );
    assert_eq!(code(&t.batch(&[])), REFUSED);
    let branch = t.branch();
    let f = t.rev(&format!("refs/heads/{branch}"));
    let main0 = t.rev("refs/heads/main");
    let origin = &t.l.fx.origin;
    // Another batch branch at main, and one holding these heads under a name this batch never has.
    let copy =
        t.l.fx
            .git_text(
                origin,
                &[
                    "commit-tree",
                    &format!("{f}^{{tree}}"),
                    "-p",
                    &format!("{f}^1"),
                    "-p",
                    &t.h2,
                    "-m",
                    "copy",
                ],
            )
            .trim()
            .to_owned();
    for (n, name, at) in [
        (9, "batch-0123456ab", main0.as_str()),
        (10, "batch-abcdef012", copy.as_str()),
    ] {
        t.l.fx
            .git(origin, &["update-ref", &format!("refs/heads/{name}"), at]);
        open_pr(&t.l, n, name, at);
    }
    t.l.fx.advance_origin("e.txt", "main\n");

    let out = t.batch(&["--drop"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    let text = stdout(&out);
    let removed = text
        .find(&format!("removed the batch branch {branch}"))
        .unwrap_or_else(|| panic!("{text}"));
    let closed = text
        .find("closed batch pull request #3")
        .unwrap_or_else(|| panic!("{text}"));
    assert!(removed < closed, "{text}");
    assert_eq!(t.l.pr_state(3), "CLOSED");
    assert_eq!(
        t.batch_refs(),
        "refs/heads/batch-0123456ab\nrefs/heads/batch-abcdef012\n"
    );
    for n in [1, 2, 9, 10] {
        assert_eq!(t.l.pr_state(n), "OPEN", "#{n}");
    }
    assert!(t.calls("pr merge").is_empty());
    assert_eq!(t.calls("pr close"), vec!["pr close 3".to_owned()]);
    assert!(t.l.overlap_calls().is_empty());

    let out = t.batch(&["--drop"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert!(
        stdout(&out).contains("no batch of #1 #2 to drop"),
        "{}",
        stdout(&out)
    );
    assert_eq!(t.calls("pr close").len(), 1);
}

#[test]
fn a_batch_whose_head_moved_before_its_green_verdict_is_void_and_merges_nothing() {
    let t = two();
    let seed = t.l.fx.seed.as_str();
    t.l.knob(
        "run.1",
        &format!(
            "cd '{seed}' && git fetch -q origin && git checkout -q -B moved origin/feat-m && echo z > z.txt && git add z.txt && git -c commit.gpgsign=false commit -qm z && git push -q origin HEAD:feat-m\n"
        ),
    );
    let out = t.batch(&[]);
    assert_eq!(code(&out), REFUSED, "{}", out_text(&out));
    assert!(
        stdout(&out).contains("batch pull request #3 is void: origin's feat-m is at"),
        "{}",
        stdout(&out)
    );
    assert!(
        stderr(&out).contains("cannot go in a batch"),
        "{}",
        stderr(&out)
    );
    assert_eq!(t.l.pr_state(3), "CLOSED");
    assert_eq!(t.batch_refs(), "");
    assert!(t.calls("pr merge").is_empty());
    assert!(!t.l.in_origin_main(&t.l.head));
}

#[test]
fn main_that_moves_again_while_its_move_is_judged_is_judged_again_before_the_merge() {
    // Each case: the file main's second move changes, and whether that move voids the batch.
    for (file, void) in [("again.txt", false), (".github/again.yml", true)] {
        let t = two();
        let main0 = t.rev("refs/heads/main");
        main_moves_at(&t.l, 1, "moved.txt");
        main_moves_in_ask(&t.l, 1, file);
        t.l.map_says("gate-overlap: none", 0);
        let out = t.batch(&[]);
        assert_eq!(code(&out), 0, "{file}: {}", out_text(&out));
        let text = stdout(&out);
        assert!(
            text.contains("after the batch was judged; judging the move again"),
            "{file}: {text}"
        );
        let landed_by = if void {
            assert!(
                text.contains("batch pull request #3 is void: origin/main moved from"),
                "{file}: {text}"
            );
            assert!(text.contains("proof: the tested tree"), "{file}: {text}");
            assert_eq!(t.l.overlap_calls().len(), 1, "{file}");
            assert_eq!(t.l.pr_state(3), "CLOSED", "{file}");
            4
        } else {
            let line = format!(
                "proof: main moved where the batch does not reach: 2 commit(s) since {main0}"
            );
            assert!(text.contains(&line), "{file}: {line}: {text}");
            assert_eq!(t.l.overlap_calls().len(), 2, "{file}");
            assert_eq!(t.calls("pr create").len(), 1, "{file}");
            3
        };
        let m = t.l.merged(landed_by);
        // The merge sits on main after both moves.
        assert_eq!(t.rev(&format!("{m}^1^1^1")), main0, "{file}");
        assert_eq!(t.calls("pr merge").len(), 1, "{file}");
        for n in [1, 2, landed_by] {
            assert_eq!(t.l.pr_state(n), "MERGED", "{file}: #{n}");
        }
    }
}

#[test]
fn a_green_batch_whose_main_moved_only_into_the_batch_merges_with_the_tested_tree() {
    let t = two();
    let seed = t.l.fx.seed.as_str();
    let h1 = t.l.head.clone();
    // The first proof's cargo moves origin's main to #1's head, which the batch holds already.
    t.l.knob(
        "run.1",
        &format!("cd '{seed}' && git fetch -q origin && git push -q origin {h1}:refs/heads/main\n"),
    );
    let out = t.batch(&[]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    let text = stdout(&out);
    assert!(text.contains("proof: the tested tree"), "{text}");
    assert!(!text.contains("is void"), "{text}");
    assert!(t.l.overlap_calls().is_empty(), "{text}");
    assert_eq!(t.calls("pr create").len(), 1);
    let m = t.l.merged(3);
    assert_eq!(t.rev(&format!("{m}^1")), h1);
    for n in 1..=3 {
        assert_eq!(t.l.pr_state(n), "MERGED", "#{n}");
    }
}

#[test]
fn a_run_after_a_member_head_moved_drops_the_stale_batch_then_lands_a_new_one() {
    let t = two();
    t.l.proof(
        &format!(
            "gate-proof: not-hosted __HEAD__: the gate check concluded failure; failed jobs: lint; run {RUN}"
        ),
        1,
    );
    assert_eq!(code(&t.batch(&[])), REFUSED);
    let old = t.branch();
    // The builder fixes the second lane: its head moves, and its pull request follows it.
    let h2 = t.l.fx.commit_in(&t.second, "fix.txt", "fix\n");
    push_m(&t.l, &t.second, &h2);
    t.l.proof(&format!("gate-proof: hosted __HEAD__ run {RUN}"), 0);
    let out = t.batch(&[]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    let text = stdout(&out);
    let at = |line: &str| text.find(line).unwrap_or_else(|| panic!("{line}: {text}"));
    let said = at("batch #3 was built on older heads of #1 #2; dropping it");
    let removed = at(&format!("removed the batch branch {old}"));
    let closed = at("closed batch pull request #3");
    let opened = at("opened batch pull request #4 for #1 #2");
    assert!(
        said < removed && removed < closed && closed < opened,
        "{text}"
    );
    assert_eq!(t.calls("pr close"), vec!["pr close 3".to_owned()]);
    assert_eq!(t.l.pr_state(3), "CLOSED");
    assert_eq!(t.l.pr_state(4), "MERGED");
    assert!(t.l.in_origin_main(&h2));
    assert_eq!(t.batch_refs(), "");
}

#[test]
fn drop_finds_a_batch_whose_member_head_moved_by_its_body_and_leaves_any_other() {
    let t = two();
    t.l.proof(
        &format!(
            "gate-proof: not-hosted __HEAD__: the gate check concluded failure; failed jobs: lint; run {RUN}"
        ),
        1,
    );
    assert_eq!(code(&t.batch(&[])), REFUSED);
    let branch = t.branch();
    let f = t.rev(&format!("refs/heads/{branch}"));
    let body = fs::read_to_string(t.l.fx.stub.join("prs/3/body")).expect("body");
    assert!(
        body.contains(&format!("#1 at {}, #2 at {}", t.l.head, t.h2)),
        "{body}"
    );
    // A batch branch whose body names #1 and #5, and a branch not named as a batch whose body
    // names #1 and #2.
    for (n, name, text) in [
        (9, "batch-0123456ab", body.replace("#2", "#5")),
        (10, "feat-batch", body.clone()),
    ] {
        t.l.fx.git(
            &t.l.fx.origin,
            &["update-ref", &format!("refs/heads/{name}"), &f],
        );
        open_pr(&t.l, n, name, &f);
        fs::write(t.l.fx.stub.join(format!("prs/{n}/body")), text).expect("body");
    }
    let h2 = t.l.fx.commit_in(&t.second, "fix.txt", "fix\n");
    push_m(&t.l, &t.second, &h2);

    let out = t.batch(&["--drop"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    let text = stdout(&out);
    let removed = text
        .find(&format!("removed the batch branch {branch}"))
        .unwrap_or_else(|| panic!("{text}"));
    let closed = text
        .find("closed batch pull request #3")
        .unwrap_or_else(|| panic!("{text}"));
    assert!(removed < closed, "{text}");
    assert_eq!(t.l.pr_state(3), "CLOSED");
    assert_eq!(t.batch_refs(), "refs/heads/batch-0123456ab\n");
    assert_eq!(t.rev("refs/heads/feat-batch"), f);
    for n in [1, 2, 9, 10] {
        assert_eq!(t.l.pr_state(n), "OPEN", "#{n}");
    }
    assert_eq!(t.calls("pr close"), vec!["pr close 3".to_owned()]);

    let out = t.batch(&["--drop"]);
    assert_eq!(code(&out), 0, "{}", out_text(&out));
    assert!(
        stdout(&out).contains("no batch of #1 #2 to drop"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn a_dirty_unpushed_or_unopened_lane_refuses_before_anything_is_written() {
    for case in ["dirty", "unpushed", "no pull request"] {
        let t = two();
        let words = match case {
            "dirty" => {
                t.l.fx.write(&t.second, "scratch.txt", "x\n");
                "uncommitted changes"
            }
            "unpushed" => {
                t.l.fx.commit_in(&t.second, "e.txt", "e\n");
                "cannot go in a batch: origin's feat-m is at"
            }
            _ => {
                fs::remove_dir_all(t.l.fx.stub.join("prs/2")).expect("pr");
                "cannot go in a batch: it has no pull request for its head"
            }
        };
        let out = t.batch(&[]);
        assert_eq!(code(&out), REFUSED, "{case}: {}", out_text(&out));
        assert!(stderr(&out).contains(words), "{case}: {}", stderr(&out));
        for start in ["pr create", "pr merge", "pr close"] {
            assert!(t.calls(start).is_empty(), "{case}: {:?}", t.l.gh_calls());
        }
        assert!(t.l.cargo_calls().is_empty(), "{case}");
        assert_eq!(t.batch_refs(), "", "{case}");
    }
}

#[test]
fn a_pull_request_github_does_not_mark_merged_is_named_never_called_landed_and_exits_3() {
    let t = two();
    t.l.knob("no-indirect.2", "");
    let out = t.batch(&[]);
    assert_eq!(code(&out), 3, "{}", out_text(&out));
    let m = t.l.merged(3);
    let text = stdout(&out);
    assert!(
        text.contains(&format!("landed {} as {m} (#1) by batch #3", t.l.head)),
        "{text}"
    );
    assert!(!text.contains(&format!("landed {}", t.h2)), "{text}");
    assert!(
        text.contains(&format!(
            "pull request #2 reads OPEN although its head {} is in origin/main by batch #3",
            t.h2
        )),
        "{text}"
    );
    assert!(t.l.in_origin_main(&t.h2));
    assert_eq!(t.l.pr_state(2), "OPEN");
}

#[test]
fn a_batch_needs_two_lanes_and_the_hosted_route_alone() {
    let t = two();
    let (one, two) = (t.l.lane.as_str(), t.second.as_str());
    let out = t.l.fx.lane(
        &t.l.fx.main,
        &["land", "--as", "orch", "--hosted", "--batch", one],
    );
    assert_eq!(code(&out), REFUSED, "{}", out_text(&out));
    assert!(
        stderr(&out).contains("for one lane, run lane land --hosted in that lane"),
        "{}",
        stderr(&out)
    );
    for flags in [
        vec![],
        vec!["--tooling"],
        vec!["--docs-only"],
        vec!["--install-script"],
        vec!["--hosted", "--push-head"],
        vec!["--hosted", "--pushed-head"],
        vec!["--hosted", "--tooling"],
    ] {
        let mut args = vec!["land", "--as", "orch"];
        args.extend(flags.iter().copied());
        args.extend(["--batch", one, two]);
        let out = t.l.fx.lane(&t.l.fx.main, &args);
        assert_eq!(code(&out), 2, "{flags:?}: {}", stderr(&out));
    }
    let out = t.l.fx.lane(
        &t.l.fx.main,
        &["land", "--as", "orch", "--hosted", "--drop"],
    );
    assert_eq!(code(&out), 2, "--drop alone: {}", stderr(&out));
    t.nothing_written();
}
