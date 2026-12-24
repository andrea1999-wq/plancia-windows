/// I due comandi dell'interfaccia passano dai permessi di Tauri: valgono solo per le finestre elencate in capabilities/, mai per una pagina esterna.
fn main() { tauri_build::try_build(tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&["call", "piece"]))).expect("tauri-build") }
