---
name: release-real-app-pass
description: Use when you are the releasing orch and write the real-app list the developer walks before a release.
---

# release-real-app-pass

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

Before each release the developer walks a short written list on the real app (the shared rules "tests without the app" and "standing orders", Rule Zero). The releasing orch writes it. No agent starts the app or a simulator for it.

## the list

- One line for each surface the release changed, and each surface no release has yet walked: one thing to do, and what he should see.
- Accessibility first, because nothing else proves it on the real window: VoiceOver reads the surface; focus moves between the native and the web parts; contrast on his screen; motion; target size.
- Then what only a real run shows for this release: a native change (the bridge, windows, drag and drop, the clipboard, a native plugin).
- Keep it short enough to walk in one sitting. Leave out what a headless page test already proves (names, roles, keyboard paths).

Put the list on one card in Discussions, written the Karpathy way. Card each thing he finds; an accessibility finding is fixed before the release.
