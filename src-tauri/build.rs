/// The interface's commands go through Tauri's permissions: they are valid only for the windows listed in
/// capabilities/, never for an external page.
fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["call", "piece", "screen"])),
    )
    .expect("tauri-build")
}
