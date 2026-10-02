## What changed

<!-- One or two sentences: the behaviour that is different after this PR, and why. -->

## How it was tested

<!-- The commands you ran and what they showed. Name any check you skipped and why. -->

## Checklist

- [ ] `cargo xtask ci-job changed` passes locally (the pre-push hook runs it; `cargo xtask setup` installs the hook)
- [ ] New or changed behaviour has a test that fails without the change
- [ ] No manifest or lockfile changed (dependencies are the maintainer's: open a Dependency request issue)
- [ ] No secrets, tokens, API keys or machine-specific paths in the diff
- [ ] A changed MCP tool signature or `#[tauri::command]` is called out above, so callers update in lockstep
