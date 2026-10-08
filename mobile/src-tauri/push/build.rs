fn main() {
    // No command reaches the webview: the app's own commands call the Swift side from Rust.
    tauri_plugin::Builder::new(&[]).ios_path("ios").build();
}
