# Pairing proof: an owned phone and desktop

The phone shows **Pair with Hylla** until it is paired. A phone-surface proof
must complete pairing before it can judge the terminal, header or modifier bar.

The automated pairing harness is not available. Its Rust replacement and real
phone-connection proof are owed on board card `nopython-followups-2026-11-08`.
Do not infer acceptance from unit tests or reuse a previous app bundle as proof.

## Required isolation

Each run owns its desktop test identity, data directory, WebDriver port,
remote-link port, Cargo target directory and simulator UDID. Never use the
installed app's identity, private state or the developer's simulator.

The desktop needs `wdio,tauri/custom-protocol` and a background launch that does
not take focus. Without `custom-protocol`, its window points at a dev server.
The phone needs a signed simulator build and an installed compatible iOS runtime.
An unsigned build cannot use its Keychain entitlement.

## Observable pairing proof

Use the real desktop's `remote_pairing_show` command through its embedded
WebDriver. The phone link must use the run's isolated settings and loopback
address. Approve the phone on that desktop, verify enrollment, then unlock.
Never print the pairing link or store its secret in configuration.

If the phone must start commands, declare the shipped whole-app command list
before it connects. Verify the declaration persisted in the isolated settings.
A build, pairing or declaration failure stops the proof; it is not a skip or pass.

Send a command from the phone and verify its output returns from the desktop.
Read screenshots of the phone's resulting surface. Record the exact build and
owned resources, then release only those resources through an approved lifecycle.

This proof opens a window and drives a simulator. It needs a separate authorized
run; a green browser or unit suite does not supply it.
