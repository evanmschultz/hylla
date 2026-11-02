// `open` is called from the app's Rust only; the ink commands are the webview's (DL-692).
const COMMANDS: &[&str] = &[
    "open",
    "ink_available",
    "ink_write",
    "ink_read",
    "ink_discard",
];

fn main() {
    tauri_plugin::Builder::new(COMMANDS).ios_path("ios").build();
}
