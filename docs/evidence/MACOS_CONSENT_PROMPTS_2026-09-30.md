# macOS consent prompts that freeze an agent: decision document

Claim tags: **DOCUMENTED** = Apple page. **DTS** = Apple engineer on Apple's forum. **REPORTED** = blog, vendor page or GitHub issue. **MEASURED** = read from this repo. **INFERRED** = reasoning. **UNKNOWN** = no source found.

I worked only from the three verified reports. Where they gave no URL, I say so in Sources.

## 1. The answer in three lines

1. No route was found to answer the prompt from the phone; a remote click is UNKNOWN, not ruled out, and should not be planned on.
2. The best fix is to stop the prompt happening: ask once at setup while the user is at the Mac, and keep that grant across updates.
3. For prompts that still slip through, Hylla should detect the stall, tell the phone, and offer a cancel. Cancel needs one probe first.

## 2. Why the agent froze

1. macOS guards Downloads, Documents, Desktop and a few other folders. (DOCUMENTED)
2. The first time an app touches one, macOS shows a consent prompt on the Mac's screen.
3. The calling thread is blocked until someone clicks. Apple: "the calling thread is actually blocked, waiting for the user to approve or deny". (Apple session, read from a third-party transcript)
4. Apple documents no time limit. Reports show waits of 27 and 50 minutes, and a "silent deadlock". (REPORTED)
5. The prompt is charged to the "responsible" app, not to `ls`. One answer covers that whole app. (DTS)
6. No public API was found that tells an app "a prompt is pending". (INFERRED from absence)
7. So Hylla, the phone and Claude's own remote control all saw a quiet terminal, not a prompt.
8. Hylla's `Info.plist` has only camera and microphone keys, with no folder keys. (MEASURED)
9. Which process macOS blamed on 2026-09-30 is UNKNOWN. The daemon calls `setsid()` at `crates/hylla-sessions/src/daemon.rs:128`. (MEASURED)

## 3. Options

"Away" below means away from the Mac. The phone link is local network only today, so "away from home" is a separate problem (see option J).

| # | Option | What the user sees | What it needs, and whose Apple account | App Store risk (iOS app) | Solves "not at my Mac"? | Effort |
| --- | --- | --- | --- | --- | --- | --- |
| A | Ask at setup | One "Allow" click per folder, once, at the Mac | Hylla's account for stable Developer ID signing, so the grant survives updates. The user needs none. | None; Mac side only | Well, for folders asked in advance | Small |
| B | Full Disk Access | User adds Hylla by hand in System Settings | Hylla's account, same as A. The user needs none. | None | Best prevention (REPORTED, one blog, macOS 26.4) | Small, but every agent can then read the whole disk |
| C | Fix attribution | Prompt names Hylla; one grant covers all agents | Daemon inside the app bundle, or `AssociatedBundleIdentifiers` (DTS advice). Hylla's account. | None | Makes A and B dependable | Medium; needs a probe |
| D | Deny by default | Agent gets an error at once, no prompt | A declared deny rule in the harness definition (Claude Code: `denyRead`). No account. | None | Well, if it works. Order of sandbox and consent checks is UNKNOWN | Small, per harness |
| E | Detect the stall | Nothing by itself | Daemon watches for a silent, idle command. The log route needs an admin user (DTS, hedged). No account. | None | Enables F and G | Medium |
| F | Notify the phone | "Agent is waiting on your Mac" | In-app over the paired link: no account. With the app closed: push through Hylla's paid account. | Low; guideline 4.5.4 applies. Local Push entitlement unlikely to be granted (INFERRED). | Well: you know at once | Small in-app; medium for push |
| G | Cancel from the phone | "Stop this command" button | Daemon signals the command. No account. | None | Partly. Whether a signal frees it is UNKNOWN; the dialog likely stays on the Mac; one report says the parent can be left denied | Small after a probe |
| H | Run agents outside the GUI session | No prompt; access just denied | Prompts appear only in a GUI login session (DTS). No account. | None | Well, but agents lose those folders | Large; rests on one forum post |
| I | Click the prompt remotely | Phone taps "Allow" | Synthetic clicks need a user-granted permission; whether this dialog accepts them is UNKNOWN. Screen Sharing is UNKNOWN too. | High if via screen mirroring (4.2.7) | Fully, if it works at all | Large; defeats a consent control |
| J | Internet relay | Phone works away from home | A relay server | High: 4.2.7 text needs a local-network link to a user-owned host. Whether review applies 4.2.7 to Hylla is UNKNOWN | Extends F and G to anywhere | Large |
| K | Management profile | No prompts | Device management and supervision (DOCUMENTED) | None | Not usable for ordinary users | Not applicable |

## 4. Recommendation: four layers, smallest first

Run the four probes first. They are short and they decide layers 1 and 4.

1. Signal a child that is blocked on a prompt. Does it exit? Does the dialog stay? Is the parent left denied?
2. Read `responsiblepid` for a daemon child, before and after the Hylla app quits.
3. Read `com.apple.TCC` log entries as a standard user.
4. Grant Full Disk Access, then list a protected folder on macOS 26.

**Layer 1: prevent**

1. Desktop app: add the folder usage-description keys to `Info.plist`. Apple calls the Downloads key "optional, but highly recommended".
2. Desktop app: a setup step that touches each protected folder while the user is at the Mac. Triggering the alert is the only way into the Files and Folders list (DTS).
3. Desktop app: offer Full Disk Access as an opt-in with written steps. The Settings deep link is unsupported (DTS), so steps are the fallback.
4. Sessions daemon: make macOS charge prompts to Hylla (probe 2 decides how).
5. Harness runner: ship a deny rule for protected folders in the default harness definition, user-editable.
6. Release: Developer ID signing and notarization on Hylla's account. Ad-hoc builds prompt again after each rebuild (DTS).

**Layer 2: detect**

1. Sessions daemon: flag a foreground command that is silent and idle past a declared time.
2. This is a guess, not a reading of the prompt. The message should say "may be waiting on your Mac".
3. Optional: read the `tccd` log lines `AUTHREQ_PROMPTING` on admin accounts.

**Layer 3: notify**

1. Sessions daemon posts a board question and sends it over the paired link.
2. iOS app shows it in-app. No new entitlement.
3. Later: push through Hylla's account. Today `mobile/src-tauri` has no push or background-mode keys. (MEASURED)

**Layer 4: cancel**

1. iOS app: a "stop this command" action on that notice.
2. Sessions daemon: signal the command, then tell the agent to move on.
3. Build only after probe 1. If the parent is left denied, cancel must also say "restart Hylla to retry".

## 5. What is not possible or not allowed

1. No app can pre-approve these folders on its own. `tccutil` can only reset.
2. Pre-approval by profile needs device management and supervision. Ordinary users do not have that.
3. No public API reports a pending prompt. (INFERRED)
4. Hylla cannot add itself to the Files and Folders list silently. The alert must fire.
5. The Local Push entitlement is meant for networks with no push service at all, such as ships and hospitals.
6. `kickstart` cannot switch on Screen Sharing since macOS 12.1.
7. A sandboxed Mac App Store build fits agent spawning poorly; children inherit the sandbox (DTS).
8. Nothing here needs the user to hold an Apple developer account. No opened source puts any requirement on the user.

## 6. Open questions for the developer

1. Full Disk Access: offer it at all? It ends the prompts and gives every agent the whole disk.
2. Deny by default: should agents be refused protected folders unless the user opts in?
3. Push: add it now, or is in-app notice over the paired link enough for MVP?
4. Away from home: is an internet relay wanted? It carries the 4.2.7 risk.
5. Running agents outside the GUI session: worth a design pass, or dropped?
6. Remote click (option I): drop it, or probe it once to close the question?
7. Stall time limit: who declares it, and what happens on expiry (notify only, or auto-cancel)?

## 7. Sources

Apple pages
- https://support.apple.com/guide/security/controlling-app-access-to-files-secddd1d86a6/web
- https://support.apple.com/guide/deployment/privacy-preferences-policy-control-payload-dep38df53c2a/web
- https://developer.apple.com/app-store/review/guidelines/
- https://developer.apple.com/support/compare-memberships/
- https://developer.apple.com/library/archive/technotes/tn2277/_index.html

Apple engineers on Apple's forum
- https://developer.apple.com/forums/thread/678819
- https://developer.apple.com/forums/thread/678816
- https://developer.apple.com/forums/thread/118508
- https://developer.apple.com/forums/thread/758774?answerId=794648022
- https://developer.apple.com/forums/thread/125438
- https://developer.apple.com/forums/thread/747532
- https://developer.apple.com/forums/thread/691093
- https://developer.apple.com/forums/thread/761314

Blogs, vendor pages and issues
- https://eclecticlight.co/2026/04/07/privacy-protected-folders/
- https://eclecticlight.co/2026/04/08/privacy-files-folders-or-full-disk-access/
- https://objective-see.org/blog/blog_0x7F.html
- https://objective-see.org/blog/blog_0x36.html
- https://support.controlup.com/docs/remote-control-permissions-on-macos
- https://code.claude.com/docs/en/remote-control
- https://github.com/multica-ai/multica/issues/8720
- https://github.com/syncthing/syncthing/issues/10876
- https://github.com/randlee/atm-core/issues/1533
- https://github.com/anthropics/claude-code/issues/97824
- https://github.com/anthropics/claude-code/issues/59065
- https://github.com/manaflow-ai/cmux/pull/2811
- https://gitlab.com/gnachman/iterm2/-/issues/10519

Cited in the reports with no URL passed to me
- Apple's 2018 and 2019 sessions on consent prompts and synthetic events.
- TN3179, and the Local Push, background push and Live Activities pages.
- The `tccutil` man page, Anthropic's sandbox page, and the Qt and Ghostty items.

Not covered
- Windows and Linux.
- The unopened sources the three reports list under "not confirmed".
- All four probes; nothing was run on this Mac.
