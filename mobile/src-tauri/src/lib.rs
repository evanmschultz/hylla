//! Hylla on the phone: the Tauri v2 iOS shell hosting the Hylla app. Native surfaces are the
//! encrypted desktop link (device identity and link commands, keys held in the Keychain) and
//! `tauri-plugin-store`, which the app uses only to delete the pairing link an older build kept.

pub mod link_commands;
pub mod link_identity;
pub mod phone_lock;

/// App entry. On iOS the `mobile_entry_point` attribute exports this as the
/// symbol the generated Xcode project's `main` calls; desktop `main.rs` calls
/// it directly. Panics if the Tauri runtime fails to start — there is no
/// caller to hand an error to.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_store::Builder::new().build());
    // The scanner ships no desktop target, so the host build carries no camera.
    #[cfg(target_os = "ios")]
    let builder = builder.plugin(tauri_plugin_barcode_scanner::init());
    // Suspended/Resumed exist only on mobile: iOS resign-active and will-enter-foreground.
    #[cfg(mobile)]
    let builder = builder.on_window_event(|window, event| {
        use tauri::Manager;
        match event {
            tauri::WindowEvent::Suspended => window
                .state::<phone_lock::PhoneLock>()
                .on_suspended(phone_lock::Moment::now()),
            tauri::WindowEvent::Resumed => {
                link_commands::resumed(window.app_handle(), phone_lock::Moment::now())
            }
            _ => {}
        }
    });
    builder
        .setup(|app| {
            use tauri::Manager;
            use tauri_plugin_store::StoreExt;
            let store = app.store(phone_lock::STORE)?;
            let seeds = phone_lock::seed(|key| store.get(key));
            if !seeds.is_empty() {
                for (key, value) in seeds {
                    store.set(key, value);
                }
                store.save()?;
            }
            app.manage(phone_lock::PhoneLock::new(
                phone_lock::LockDeclaration::parse(|key| store.get(key)),
            ));
            Ok(())
        })
        .manage(link_identity::Secrets(std::sync::Arc::new(
            link_identity::Keychain,
        )))
        .manage(link_commands::LinkSession::default())
        .invoke_handler(tauri::generate_handler![
            link_identity::link_device_public_key,
            link_commands::link_pair,
            link_commands::link_open,
            link_commands::link_send,
            link_commands::link_close,
            link_commands::link_forget,
            link_commands::link_status,
            phone_lock::phone_unlock,
            phone_lock::phone_lock_state
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
