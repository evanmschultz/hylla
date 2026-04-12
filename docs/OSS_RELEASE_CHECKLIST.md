# OSS Release Checklist (Planned)

This is a living checklist of GitHub OSS setup tasks to complete before the
public launch. It is intentionally verbose so nothing is forgotten.

## Repo Protections

- [ ] Protect `main` branch (require PRs, no direct pushes).
- [ ] Require status checks to pass (ci, lint, tests, etc.).
- [ ] Require at least 1 review (2 if you want stricter gate).
- [ ] Dismiss stale approvals when new commits are pushed.
- [ ] Require signed commits (optional; decide policy).
- [ ] Restrict who can push to `main` (admins only).
- [ ] Enforce linear history (optional).

## Org Identity + Ownership

- [ ] Verify the org’s domain so the org profile shows a Verified badge.
- [ ] Set the org contact email to an org-domain address.
- [ ] Keep your personal GitHub account as an **org owner** (admin) so you can
      work normally from your personal account while the org owns the repos.
- [ ] Add the org email to your personal GitHub account and verify it.
- [ ] (Optional, enterprise only) Restrict org notifications to verified
      domains after verification.

Notes:
- GitHub personal accounts can belong to multiple orgs and act as owners; you do
  not need a separate org user to work in org repos.
- Domain verification + notification restrictions are org-level; repo settings
  remain per-repo.

## Project Hygiene

- [ ] Add `LICENSE` (Apache-2.0 per plan).
- [ ] Add `CODE_OF_CONDUCT.md` (e.g., Contributor Covenant).
- [ ] Add `CONTRIBUTING.md` (workflow, test requirements, branch policy).
- [ ] Add `SECURITY.md` (vulnerability reporting + timelines).
- [ ] Add `GOVERNANCE.md` (optional; decision process).
- [ ] Add `CODEOWNERS` for core files (schema, ingest, MCP, CI).
- [ ] Add issue templates (bug, feature, allowlist update request).
- [ ] Add PR template (problem/approach/tests/coverage/checklist).
- [ ] Add a public roadmap (link to `roadmap.md` or move to `docs/`).

## Multi-Repo Consistency (Hylla + Fixtures)

- [ ] Apply **repo-specific** protections to all org repos, including fixture
      repos (branch protection, required checks, templates, etc.).
- [ ] Mirror the same repo hygiene files (LICENSE, SECURITY, templates) across
      fixture repos as needed.

## CI + Release

- [ ] Ensure CI runs on PRs + pushes (already in place).
- [ ] Add release workflow (tag → artifacts → checksums).
- [ ] Use annotated SemVer tags (`v0.1.0`, `v0.1.0-rc.1`, `v0.1.0-alpha.1`) so GoReleaser can inject `main.version` and auto-mark prereleases.
- [ ] Run `goreleaser release --snapshot --clean` locally before the first public tag if you want a dry-run check.
- [ ] Add Brew tap + other package manager updates (Phase 7B plan).
- [ ] Add changelog or release notes template.
- [ ] Validate `mage check` is the required deterministic status check.
- [ ] Verify live LLM checks stay conditional on relevant changed files and are not blanket-required for every PR.

## Fixture Repo Workflow (Planned)

- [ ] Update `CONTRIBUTING.md` and PR templates to explain fixture repo flow:
      - If a PR requires fixture changes, open a fixture PR first.
      - Include the fixture PR URL in the Hylla PR template.
      - Hylla PRs must not merge until the fixture PR is approved/merged.
- [ ] CI should attempt to use fixture PR branches for testing:
      - Preferred: use a shared branch name across Hylla + fixture repos.
      - CI checks if the fixture repo has a branch matching the Hylla PR branch.
      - If it exists, checkout that branch for tests; otherwise fall back to
        the fixture default branch.
- [ ] CI should verify fixture PR status when linked:
      - Use GitHub API to read fixture PR status + author.
      - Require fixture PR approval/merge before Hylla PR can merge.
      - If the fixture PR is missing or unapproved, CI fails with a clear
        message explaining what to do.

## Fixture PR Gating (Notes)

This is **not** a built-in GitHub feature; we will implement a custom CI check.
The check can read a fixture PR URL from the Hylla PR body and then:

- verify the fixture PR author matches the Hylla PR author (optional policy)
- ensure the fixture PR is approved/merged
- use the fixture PR head branch/sha for tests

This is possible because GitHub Actions can checkout a different repository at
an explicit branch or SHA using `actions/checkout` with `repository` + `ref`.

## Security / Supply Chain

- [ ] Enable GitHub Advanced Security (if available).
- [ ] Enable secret scanning (default for public repos).
- [ ] Enable Dependabot (Go modules + GitHub Actions).
- [ ] Set CODEQL scanning (optional but recommended).
- [ ] Pin Actions by SHA where practical.
- [ ] Document how secrets are handled (no secrets in repo).

## Community + Support

- [ ] Enable Discussions (if desired).
- [ ] Decide on support channel (GitHub Discussions, Discord, etc.).
- [ ] Add a triage process (labels + response SLAs).

## Release Readiness Notes

- [ ] Ensure `.hylla/config.example.toml` and docs are up to date.
- [ ] Confirm config precedence and local overrides are documented.
- [ ] Validate schema + DQL examples in docs/README_NOTES.md.
- [ ] Ensure allowlist + structured output policy is documented.

## Pre-Launch Dry Run

- [ ] Make the repo public in a staging fork first.
- [ ] Run full CI and release pipeline on a tag.
- [ ] Validate install via Brew/Scoop/apt/yum (when available).
- [ ] Validate MCP usage with fresh install.

## References

- Verify org domains: https://docs.github.com/en/organizations/managing-organization-settings/verifying-or-approving-a-domain-for-your-organization
- Restrict notifications to verified domains (enterprise): https://docs.github.com/en/enterprise-cloud@latest/organizations/managing-organization-settings/restricting-email-notifications-to-verified-domains
- Personal accounts in orgs: https://docs.github.com/en/get-started/learning-about-github/githubs-account-types#personal-accounts
- Checkout other repos/refs in Actions: https://github.com/actions/checkout#usage
