Output "__OUTPUT_GIF__"

Set Width 1600
Set Height 900
Set TypingSpeed 0ms
Set WaitTimeout 60s

Hide
Type "cd __REPO_ROOT__"
Enter
Show

Type "__HYLLA_BIN__ --config __HYLLA_CONFIG__ --log-level debug"
Enter
Wait+Screen /Global navigation and quick actions\./
Sleep 350ms
Screenshot "__SHOT_DIR__/01-home-modal.png"

Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Enter
Wait+Screen /Update ingested data/
Wait+Screen /Press p to adopt or edit/
Sleep 350ms
Screenshot "__SHOT_DIR__/02-update-screen.png"

Type "p"
Wait+Screen /Set update policy/
Wait+Screen /Choose how the editable lineage under this target should advance during future update operations\./
Sleep 250ms
Screenshot "__SHOT_DIR__/03-update-policy-modal.png"

Type "j"
Sleep 80ms
Type "j"
Sleep 80ms
Enter
Wait+Screen /Saving update policy/
Sleep 300ms
Screenshot "__SHOT_DIR__/04-update-policy-work-screen.png"

Wait+Screen /Update policy saved/
Sleep 250ms
Screenshot "__SHOT_DIR__/05-update-policy-saved-modal.png"
Enter

Wait+Screen /Update ingested data/
Wait+Screen /pinned policy/
Sleep 350ms
Screenshot "__SHOT_DIR__/06-update-screen-refreshed.png"

Escape
Wait+Screen /Chats|No chats yet/
Ctrl+C
Wait+Screen /Exit Hylla/
Enter
Wait+Screen /Hylla exited cleanly/
Sleep 200ms
