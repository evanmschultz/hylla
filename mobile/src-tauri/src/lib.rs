//! Hylla Mobile: a Tauri v2 iOS shell. Slice one hosts a single bundled page;
//! the only native surface is `tauri-plugin-store` (board URL persistence).

/// App entry. On iOS the `mobile_entry_point` attribute exports this as the
/// symbol the generated Xcode project's `main` calls; desktop `main.rs` calls
/// it directly. Panics if the Tauri runtime fails to start — there is no
/// caller to hand an error to.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_store::Builder::new().build())
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
