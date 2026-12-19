#!/usr/bin/env bash
# Pull request paths in, changes job outputs out. Never interpolate a path into the plan.
set -euo pipefail
rust=false
frontend=false
packages=
# The two plans share literal inputs, not policy. Validate the entire document before
# using any row. A partial read, including a failing jq, cannot narrow the plan.
read_shared() {
    local file=${BASH_SOURCE[0]%/*}/../../.github/gate-map.json
    jq -ers '
        def word: type == "string" and length > 0 and (test("[[:cntrl:]]") | not);
        def list: type == "array" and length > 0;
        def rows($n): list and all(.[]; length == $n and type == "array" and all(.[]; word));
        def pattern: type == "object" and length == 1 and (
            (.File | word) or (.Under | word and endswith("/")) or
            ((.UnderExt // .UnderNotExt // .InExt) | type == "array" and length == 2 and
              (.[0] | endswith("/")) and (.[1] | startswith("."))));
        def effect:
            if type == "string" then IN("Prose","Owner","VitestRealPrograms","RootLock",
                "RootManifest","E2eSpec","RealAppIfNative","Everything","LocalTool")
            else type == "object" and length == 1 and (
                (.PackageAt | word and endswith("/")) or
                (.Tier | IN("OwnedPins","Lint","Clippy","Discovery","Tests","GateTests","Doctests",
                  "Coverage","FeatureChecks","Foundation","FrontendStatic","VitestApp","VitestMobile",
                  "TauriClippy","TauriTest","MobileClippy","MobileTest","RealApp","E2e","TreeLeaks")) or
                ((.VitestFull // .VitestRelated) | IN("App","Mobile")) or
                (.VitestTests | IN("AppSrc","AppTests","E2e","OwnedProcess","OwnedProcessAndPhone",
                    "WorkWrites","PackageManager"))) end;
        select(length == 1) | .[0] |
        select(keys == ["hosted_commands","local_tool_modules","pr_both","reads","rules","run_service_items","vitest_reads"] and
            (.reads | rows(2)) and (.vitest_reads | rows(2)) and (.run_service_items | rows(2)) and
            (.hosted_commands | rows(3)) and (.local_tool_modules | list and all(.[]; word)) and
            (.pr_both | list and all(.[]; word)) and
            (.rules | list and all(.[]; (keys - ["effects","pat","why","pr"] == []) and
                (.pat | pattern) and (.why | word) and (.effects | list and all(.[]; effect)) and
                (if has("pr") then (.pr | IN("rust","both")) and .pat.File != null else true end))) and
            (first(.rules[] | select(.pat.Under == ".github/" or .pat.File == ".github/gate-map.json")) | .effects == ["Everything"])) |
        (.pr_both[] | "both:" + .),
        (.rules[] | select(.pr) | .pr + ":" + .pat.File),
        (.reads[][1] | select(startswith("app/")) | "both:" + .),
        (.reads[][1] | select(contains("/") | not) | "rust:" + .),
        (.vitest_reads[][1] | select(endswith(".rs")) | "both:" + .)
    ' "$file"
}

# Only a sourced batch reuses a snapshot. A fresh invocation never trusts the environment.
if [[ ${BASH_SOURCE[0]} == "$0" || ! ${gate_inputs+x} ]]; then
    if ! gate_inputs=$(read_shared 2>/dev/null) || [[ -z $gate_inputs ]]; then
        printf '%s\n' 'gate-map: cannot read .github/gate-map.json; every job required' >&2
        gate_inputs=
    fi
fi
if [[ -z $gate_inputs ]]; then rust=true; frontend=true; fi
while IFS= read -r path || [[ -n $path ]]; do
    case $'\n'"$gate_inputs"$'\n' in
        *$'\nboth:'"$path"$'\n'*) rust=true; frontend=true; continue ;;
        *$'\nrust:'"$path"$'\n'*) rust=true; continue ;;
    esac
    case "$path" in
        .github/* | scripts/ci/*) rust=true; frontend=true ;;
        *.rs) rust=true ;;
        crates/hylla-settings/seed/* | app/src-tauri/* | mobile/src-tauri/* | \
        app/tests/*.md | app/*/fixtures/*.md | app/*/tests/*.md | app/fixtures/*.md | \
        app/*Cargo.toml | app/*Cargo.lock | app/*package.json | app/*pnpm-lock.yaml | app/*pnpm-workspace.yaml)
            rust=true; frontend=true ;;
        app/*) frontend=true ;;
        .claude/* | .hylla/launcher/* | \
        .hylla/explain-kit/* | docs/constitution/* | \
        */Cargo.toml | */Cargo.lock | \
        deny-bans.toml | .cargo/* | .config/* | xtask/* | crates/* | \
        tests/* | */tests/* | fixtures/* | */fixtures/*) rust=true ;;
        scripts/* | mobile/* | .githooks/*) rust=true; frontend=true ;;
        '' | *.md | docs/* | .hylla/board/*) ;;
        *) rust=true; frontend=true ;;
    esac
done
if $rust; then packages=--workspace; fi

# The gate profile applies nextest's default filter; timing has its own nightly run.
selection='{"app":"full","mobile":"full","real_programs":true}'
printf '%s\n' "lint=$rust
test=$rust
test_parts=[1,2,3,4,5,6]
test_packages=$packages
archive_packages=$packages
test_filter=not group(=timing)
frontend_static=$frontend
frontend_unit=$frontend
frontend_selection=$selection
deps_security=$rust"
