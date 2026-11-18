#!/usr/bin/env bash
# Today's (UTC) GitHub Actions spend for one repository, and a daily cap on it.
#
#   ci-budget.sh check   Print one line. Exit 3 at or over the stop line, 0 under it. The
#                        workflow's `budget` job runs this before any paid work starts.
#   ci-budget.sh watch   At or over the limit: disable the workflow, cancel its queued and
#                        running runs, and record that this watcher disabled it. On a new UTC
#                        day: enable it again, but only if this watcher disabled it. Always
#                        appends one line to the log. A launchd agent runs it every 10 minutes.
#
# Needs gh and jq only. Fails closed: when the API cannot be read, `check` exits 2 (no run
# without a known budget) and `watch` logs the failure and changes nothing.
#
# Environment (all optional):
#   CI_BUDGET_REPO          owner/name; default $GITHUB_REPOSITORY, else evanmschultz/hylla
#   CI_BUDGET_WORKFLOW      the workflow `watch` disables and cancels; default ci.yml
#   CI_BUDGET_LIMIT_USD     the day's cap `watch` enforces; default 2.00
#   CI_BUDGET_STOP_USD      the line `check` refuses at; default 1.60 (see below)
#   CI_BUDGET_HOME          state and log folder; default $HOME/.hylla/ci-budget
#   CI_BUDGET_NOW           the current time as Unix seconds, for tests
#   CI_BUDGET_RETRY_SECONDS the pause before a failed read is tried once more; default 5
#
# WHY the stop line is 1.60: one run of ci.yml bills at most its budget job (1 minute) plus its
# test job's 60-minute timeout, 61 Linux minutes = 0.37 USD at the rate below. A run that starts
# at 1.59 therefore ends by 1.96, under the 2.00 limit. The dispatched warm run's timeout is 90
# minutes (0.55 USD), so ci.yml sets its stop line to 1.40. Runs on other pull requests at the
# same time can still pass the limit; the watcher's next tick cancels them.
set -euo pipefail

# No telemetry: gh sends no usage data and makes no update check from this script.
export GH_TELEMETRY=false
export GH_NO_UPDATE_NOTIFIER=1

# Per-minute USD for GitHub-hosted standard runners on a private repository.
# Source: https://docs.github.com/en/billing/reference/actions-runner-pricing (read 2026-11-12).
# GitHub rounds each job up to the whole minute. Included free minutes are NOT subtracted: every
# minute counts as paid, so the cap is conservative.
RATE_LINUX=0.006      # Linux 2-core x64: ubuntu-24.04, ubuntu-latest, ubuntu-22.04 (and -arm)
RATE_LINUX_SLIM=0.002 # Linux 1-core: ubuntu-slim
RATE_WINDOWS=0.010    # Windows 2-core: windows-2025, windows-latest
RATE_MACOS=0.062      # macOS 3/4-core: macos-26, macos-latest
# A label not listed above (a larger runner, self-hosted, a new image name) is priced at the
# older macOS figure, so an unknown runner makes the estimate err high, never low.
RATE_UNKNOWN=0.08

REPO="${CI_BUDGET_REPO:-${GITHUB_REPOSITORY:-evanmschultz/hylla}}"
WORKFLOW="${CI_BUDGET_WORKFLOW:-ci.yml}"
LIMIT_USD="${CI_BUDGET_LIMIT_USD:-2.00}"
STOP_USD="${CI_BUDGET_STOP_USD:-1.60}"
STATE_DIR="${CI_BUDGET_HOME:-$HOME/.hylla/ci-budget}"
STATE_FILE="$STATE_DIR/disabled-by-watcher"
NOTIFIED_FILE="$STATE_DIR/notified-on"
LOG_FILE="$STATE_DIR/watch.log"

usage() {
	echo "usage: ci-budget.sh check|watch" >&2
	exit 64
}

die() {
	echo "ci-budget: $*" >&2
	exit 2
}

# A USD amount as whole micro-dollars, so sums and comparisons are exact.
micro() {
	jq -nr --arg v "$1" '$v | tonumber | if . < 0 then error("negative") else . * 1000000 | round end' 2>/dev/null ||
		{ echo "ci-budget: '$1' is not a USD amount" >&2; exit 64; }
}

# Micro-dollars as USD with two decimals, rounded up to the cent.
usd() {
	jq -nr --argjson m "$1" '($m / 10000 | ceil) as $c
		| "\($c / 100 | floor).\($c % 100 | tostring | if length < 2 then "0" + . else . end)"'
}

RETRY_SECONDS="${CI_BUDGET_RETRY_SECONDS:-5}"

# A read of the API, tried once more after a pause: the API returns a passing 502 often enough
# that one failed read would otherwise fail a pull request's CI run. Only a whole answer is
# printed, so a page read before the failure is never counted twice.
gh_read() {
	local out
	if ! out="$(gh "$@")"; then
		sleep "$RETRY_SECONDS"
		out="$(gh "$@")" || return 1
	fi
	printf '%s\n' "$out"
}

NOW="${CI_BUDGET_NOW:-$(date -u +%s)}"
case "$NOW" in '' | *[!0-9]*) echo "ci-budget: CI_BUDGET_NOW must be Unix seconds" >&2; exit 64 ;; esac
DAY="$(jq -nr --argjson t "$NOW" '$t | strftime("%Y-%m-%d")')"

# Sets SPENT_MICRO, RUNS and MINUTES for every run created today; returns 1 when the API cannot
# be read. Each job is billed from started_at to completed_at, or to now while it still runs,
# rounded up to the whole minute, at its runner label's rate. A skipped job never gets a runner,
# though the API gives it a start and an end a second or two apart, so it bills nothing.
measure() {
	local ids id jobs="" page summary
	ids="$(gh_read api -X GET "repos/$REPO/actions/runs" -f "created=$DAY..$DAY" -f per_page=100 \
		--paginate --jq '.workflow_runs[].id')" || return 1
	RUNS=0
	for id in $ids; do
		case "$id" in *[!0-9]*) echo "ci-budget: unexpected run id '$id'" >&2; return 1 ;; esac
		RUNS=$((RUNS + 1))
		page="$(gh_read api -X GET "repos/$REPO/actions/runs/$id/jobs" -f filter=all -f per_page=100 \
			--paginate --jq '.jobs[] | {status, conclusion, started_at, completed_at, labels}')" || return 1
		jobs="$jobs$page"$'\n'
	done
	summary="$(printf '%s' "$jobs" | jq -sc \
		--argjson now "$NOW" \
		--argjson linux "$(micro "$RATE_LINUX")" \
		--argjson slim "$(micro "$RATE_LINUX_SLIM")" \
		--argjson windows "$(micro "$RATE_WINDOWS")" \
		--argjson macos "$(micro "$RATE_MACOS")" \
		--argjson unknown "$(micro "$RATE_UNKNOWN")" '
		def rate: (.labels // []) as $l
			| if any($l[]; . == "ubuntu-slim") then $slim
			elif any($l[]; test("^ubuntu-(latest|[0-9]+\\.[0-9]+)(-arm)?$")) then $linux
			elif any($l[]; test("^windows-(latest|[0-9]+)$")) then $windows
			elif any($l[]; test("^macos-(latest|[0-9]+)$")) then $macos
			else $unknown end;
		def minutes:
			if .started_at == null or .conclusion == "skipped" then 0
			else ((if .status == "completed" and .completed_at != null
					then .completed_at | fromdateiso8601 else $now end)
				- (.started_at | fromdateiso8601)) as $s
				| if $s <= 0 then 0 else ($s / 60 | ceil) end
			end;
		map({m: minutes, r: rate})
		| {minutes: (map(.m) | add // 0), micro: (map(.m * .r) | add // 0)}')" || return 1
	MINUTES="$(jq -nr --argjson s "$summary" '$s.minutes')"
	SPENT_MICRO="$(jq -nr --argjson s "$summary" '$s.micro')"
}

line() {
	echo "spent=$(usd "$SPENT_MICRO") limit=$(usd "$1") runs=$RUNS minutes=$MINUTES"
}

check() {
	local stop
	stop="$(micro "$STOP_USD")"
	measure || die "cannot read Actions usage for $REPO; refusing to run without a known budget"
	line "$stop"
	if [ "$SPENT_MICRO" -ge "$stop" ]; then
		echo "ci-budget: today's (UTC $DAY) Actions spend is at or over the stop line of \
$(usd "$stop") USD; hosted CI is off until the next UTC day" >&2
		exit 3
	fi
}

log() {
	printf '%s %s\n' "$(jq -nr --argjson t "$NOW" '$t | todate')" "$*" >>"$LOG_FILE"
}

notify() {
	local said=""
	[ -f "$NOTIFIED_FILE" ] && said="$(<"$NOTIFIED_FILE")"
	[ "$said" = "$DAY" ] && return 0
	command -v osascript >/dev/null 2>&1 || return 0
	osascript -e "display notification \"Hosted CI is off for today: spend $1 USD reached the $2 USD cap.\" with title \"Hylla CI budget\"" ||
		log "warning: the notification failed"
	printf '%s\n' "$DAY" >"$NOTIFIED_FILE"
}

# Cancels every queued, waiting or running run of $WORKFLOW; prints how many it cancelled.
cancel_runs() {
	local status ids id n=0
	for status in queued in_progress waiting pending requested; do
		ids="$(gh_read run list -R "$REPO" --workflow "$WORKFLOW" --status "$status" --limit 100 \
			--json databaseId --jq '.[].databaseId')" || return 1
		for id in $ids; do
			gh run cancel "$id" -R "$REPO" >/dev/null || return 1
			n=$((n + 1))
		done
	done
	echo "$n"
}

watch() {
	local limit disabled_on="" state cancelled said
	limit="$(micro "$LIMIT_USD")"
	mkdir -p "$STATE_DIR"
	chmod 700 "$STATE_DIR"
	if ! measure; then
		log "error: cannot read Actions usage for $REPO; changed nothing"
		exit 2
	fi
	said="$(line "$limit")"
	[ -f "$STATE_FILE" ] && disabled_on="$(<"$STATE_FILE")"
	if [ "$SPENT_MICRO" -ge "$limit" ]; then
		if ! state="$(gh_read api "repos/$REPO/actions/workflows/$WORKFLOW" --jq '.state')"; then
			log "$said error: cannot read $WORKFLOW's state; changed nothing"
			exit 2
		fi
		if [ "$state" = "active" ]; then
			if ! gh workflow disable "$WORKFLOW" -R "$REPO"; then
				log "$said error: disabling $WORKFLOW failed"
				exit 2
			fi
			printf '%s\n' "$DAY" >"$STATE_FILE"
			said="$said action=disabled"
			notify "$(usd "$SPENT_MICRO")" "$(usd "$limit")"
		fi
		if ! cancelled="$(cancel_runs)"; then
			log "$said error: cancelling $WORKFLOW's runs failed"
			exit 2
		fi
		log "$said workflow=$state cancelled=$cancelled"
	elif [ -n "$disabled_on" ] && [ "$disabled_on" != "$DAY" ]; then
		if ! gh workflow enable "$WORKFLOW" -R "$REPO"; then
			log "$said error: enabling $WORKFLOW failed"
			exit 2
		fi
		: >"$STATE_FILE"
		log "$said action=enabled disabled_on=$disabled_on"
	else
		log "$said action=none"
	fi
}

[ "$#" -eq 1 ] || usage
command -v gh >/dev/null 2>&1 || die "gh is not on PATH"
command -v jq >/dev/null 2>&1 || die "jq is not on PATH"
case "$1" in
check) check ;;
watch) watch ;;
*) usage ;;
esac
