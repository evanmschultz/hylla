# hylla-push

The Swift side of Apple push on the Hylla phone. It:

- asks the person once whether Hylla may show notifications;
- registers this install with Apple and returns the device token, plus the push host it belongs
  to (`sandbox` for a development-signed build, `production` for TestFlight);
- hands the link a tapped push carried to the app, which opens it like any link iOS opens.

The app's Rust side (`../src/push.rs`, `../src/question_link.rs`) and the desktop's
(`app/src-tauri/src/modules/remote/rpc/cmd_push.rs`) are tested in their crates. The repo has no
Swift test target, so the Swift side is checked by hand, below.

## Manual check (signed build, real iPhone)

Needs: a signed dev build installed on the phone, the phone paired, and the desktop declaring
`apns` (README, "Phone alerts for questions"). Check each line and write down what you saw.

1. **The build is signed for push.** On the Mac:
   `codesign -d --entitlements - "<the built Hylla Dev.app>"` lists `aps-environment` =
   `development`. For a TestFlight export, the same command on the exported app says
   `production`.
2. **Permission is asked once.** Open the app. When it connects to the desktop, iOS asks to
   allow notifications. Allow it. Close and reopen the app: it does not ask again.
3. **The token reaches the desktop.** On the desktop, read the desktop's `settings.db`:
   `sqlite3 -readonly <settings.db> "select key, value from settings where key like 'apns_device.%'"`
   shows one row for this phone, with a token and `"environment":"sandbox"`.
4. **A push arrives.** Ask a question on the board. The phone shows "Hylla — A card needs you".
   The text of the question is not in the notification.
5. **Tapping opens the card.** Tap the notification with the app closed (swiped away). The app
   opens on the board, on the card holding that question.
6. **In front, it still shows.** With the app open on another screen, ask again. The banner
   appears; tapping it opens the card.
7. **No means no.** Delete the app, reinstall, pair, and tap "Don't Allow". The app stays
   connected and shows no error. The desktop's next alert says no phone has registered.
