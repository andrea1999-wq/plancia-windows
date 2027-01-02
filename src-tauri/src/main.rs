#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Plancia: the interface's commands and the windows.
mod ai;
mod app;
mod audit;
mod badge;
mod cert;
mod clash;
mod clip;
mod commands;
mod desk;
mod download;
mod exec;
mod explorer;
mod ext;
#[cfg(test)]
mod fake;
mod files;
mod ftp;
mod guard;
mod hello;
mod ident;
mod jobs;
mod keyboard;
mod lines;
mod listed;
mod mcp;
mod mirror;
mod moba;
mod mon;
mod neighbour;
mod oldtls;
#[cfg(any(windows, target_os = "linux"))]
mod peer;
mod pending;
mod places;
mod rdp;
mod relocate;
mod s3;
mod ssh;
mod steady;
mod stepca;
mod term;
mod trace;
mod transfer;
mod tunnels;
mod update;
mod vaults;
mod vpn;
mod x11;
use app::{App, heavy, invalid, test};
use commands::{Call, quit, running};
use places::Places;
use plancia_motore::{drive, i18n, risk, store, tr, vault, vpnconf};
use serde_json::{Value, json};
use ssh::s;
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tokio_rustls::rustls;

static APP: OnceLock<App> = OnceLock::new();
pub fn app() -> &'static App {
    APP.get().expect("avvio")
}
/// The view of a terminal about to open: its text arrives there directly, without passing from the events.
#[tauri::command]
fn screen(window: WebviewWindow, id: String, output: tauri::ipc::Channel) -> Result<(), String> {
    if window.label() != "main" {
        return Err(tr!("Non consentito"));
    }
    app().screens.lock().unwrap().insert(id, output);
    Ok(())
}
/// A piece of a dragged file: raw bytes, without going through text.
#[tauri::command]
async fn piece(window: WebviewWindow, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let id = request.headers().get("x-id").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let tauri::ipc::InvokeBody::Raw(b) = request.body() else { return Err(invalid()) };
    // Also with Plancia locked: only a drag that was under way has a number.
    if window.label() != "main" {
        return Err(tr!("Non consentito"));
    }
    app().drops.chunk(&id, b).await
}

/// A command of the interface: see `commands`.
#[tauri::command]
async fn call(window: WebviewWindow, method: String, args: Vec<Value>) -> Value {
    let win = window.label();
    if !(method == "testOut" && test("PLANCIA_TEST").is_some()) && !commands::allowed(win, &method, term::arg(&args, 0))
    {
        return json!({ "error": tr!("Non consentito") });
    }
    match commands::run(&Call { window: win, name: &method, args: &args }).await {
        Ok(value) => json!({ "value": value }),
        Err(error) => {
            trace::note("comando", &format!("{method}: {error}"));
            json!({ "error": error })
        }
    }
}

/// First opening: it starts from a copy of the Electron version's vault, which stays untouched. Syncing is turned on by
/// hand.
fn bring(places: &Places) {
    let to = places.vault_file();
    if !places.id().is_empty() || to.exists() || test("PLANCIA_DATA").is_some() {
        return;
    }
    let Some(base) = places.program_dir().parent() else { return };
    for n in ["Plancia", "plancia"] {
        let f = base.join(n).join(places::VAULT);
        if f.is_file() {
            let _ = std::fs::copy(f, to);
            return;
        }
    }
}
/// A Plancia started as administrator doesn't hear one started normally: that one would end without a word, and no window
/// would come to the front. All it can say is to show the window.
#[cfg(windows)]
fn hear_everybody(id: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, FindWindowW, MSGFLT_ALLOW, WM_COPYDATA,
    };
    let wide = |t: String| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // The names are those of tauri-plugin-single-instance.
    let (class, name) = (wide(format!("{id}-sic")), wide(format!("{id}-siw")));
    // SAFETY: both texts end with a zero and live as long as the call; without the window nothing happens.
    unsafe {
        let w = FindWindowW(class.as_ptr(), name.as_ptr());
        if !w.is_null() {
            ChangeWindowMessageFilterEx(w, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
        }
    }
}
/// Started together with the PC: it stays minimised and doesn't ask for Windows Hello until it is opened.
const QUIET: &str = "--avvio";
pub fn quiet() -> bool {
    std::env::args().any(|a| a == QUIET)
}
/// The window shows only Plancia's interface: a link dragged over it or an external page never open in here, where
/// commands could be given.
pub fn at_home(u: &tauri::Url) -> bool {
    u.scheme() == "tauri"
        || matches!(u.scheme(), "http" | "https") && u.host_str() == Some("tauri.localhost")
        || u.as_str() == "about:blank"
}
/// If Plancia crashes, the system must not save its memory to disk: with the vault open it contains passwords and keys.
fn no_dumps() {
    // SAFETY: system calls without pointers being kept; a refusal leaves things as they are.
    #[cfg(target_os = "linux")]
    unsafe {
        let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if libc::getrlimit(libc::RLIMIT_CORE, &mut l) == 0 {
            l.rlim_cur = 0;
            libc::setrlimit(libc::RLIMIT_CORE, &l);
        }
    }
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::ErrorReporting::WerSetFlags(
            windows_sys::Win32::System::ErrorReporting::WER_FAULT_REPORTING_FLAG_NOHEAP,
        );
    }
}
/// The main window. Closing it asks first, if something is still open.
fn open_window(t: &tauri::App) -> tauri::Result<()> {
    let b = WebviewWindowBuilder::new(t, "main", WebviewUrl::App("index.html".into()))
        .title(vaults::title(app()))
        .inner_size(1440., 900.)
        .min_inner_size(820., 520.)
        .background_color(app::paper(&app().settings()))
        .disable_drag_drop_handler()
        .on_navigation(at_home)
        .focused(!quiet());
    let w = match app().places.webview() {
        Some(d) => b.data_directory(d),
        None => b,
    }
    .build()?;
    vaults::mark(app(), &w);
    if quiet() {
        let _ = w.minimize();
    }
    let me = w.clone();
    let low = AtomicBool::new(false);
    w.on_window_event(move |e| match e {
        WindowEvent::CloseRequested { api, .. } => {
            let what = running();
            if what.is_empty() || test("PLANCIA_TEST").is_some() {
                return;
            }
            api.prevent_close();
            let me = me.clone();
            let what = what.join(", ");
            app()
                .h
                .dialog()
                .message(tr!("Ancora aperti: {0}. Chiudere Plancia?", what))
                .title(vaults::title(app()))
                .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom(
                    tr!("Chiudi Plancia"),
                    tr!("Annulla"),
                ))
                .show(move |ok| {
                    if ok {
                        let _ = me.destroy();
                    }
                })
        }
        WindowEvent::Resized(_) => desk::tell_minimised(app(), &me, &low),
        WindowEvent::Focused(true) => vaults::ahead(app(), &me),
        WindowEvent::Destroyed => quit(),
        _ => {}
    });
    Ok(())
}

/// What goes on by itself: the lock when nobody is there, the archive on the drive, the log of the assistants.
fn background_work() {
    // Each on its own: if the drive or the disk stall, the inactivity lock still goes off.
    let nap = || tokio::time::sleep(Duration::from_secs(5));
    tauri::async_runtime::spawn(async move {
        let (mut tick, mut looked, mut tidied) = (vault::now(), vault::now(), vault::now());
        loop {
            nap().await;
            let a = app();
            let t = vault::now();
            let min = a.settings()["lockMinutes"].as_f64().unwrap_or(15.);
            // A jump in the clock means the PC was suspended.
            if t - tick > 60_000 || min > 0. && (t - a.last.load(SeqCst)) as f64 > min * 60000. {
                a.lock()
            }
            tick = t;
            ai::rest(a);
            a.drops.sweep();
            // A disk that wasn't there at the start may be there now, with what an interruption has left on it.
            if t - tidied > 600_000 {
                tidied = t;
                tokio::spawn(heavy(|| {
                    app().pending.clean_here();
                    app().tell_news()
                }));
            }
            if t - looked > 6 * 3_600_000 && a.store.status() == "aperto" {
                looked = t;
                tokio::spawn(a.updater.check(a, true));
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        loop {
            nap().await;
            if heavy(guard::locked).await {
                app().lock()
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        loop {
            nap().await;
            if heavy(|| {
                audit::seal(app(), false);
                vaults::sync(app())
            })
            .await
            {
                app().push()
            }
        }
    });
    // Names, colours and common settings changed in another vault's window, and which ones are open.
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(vaults::pause()).await;
            if heavy(|| vaults::refresh(app())).await {
                app().push()
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        let mut stuck = false;
        loop {
            nap().await;
            let a = app();
            let n = heavy(|| {
                app().audit.retry();
                app().audit.waiting()
            })
            .await;
            if stuck == (n > 0) {
                continue;
            }
            stuck = n > 0;
            a.push();
            if stuck {
                a.send(
                    "main",
                    "notice",
                    json!({
                        "message": tr!("Il registro AI non si riesce a scrivere sul disco: le ultime righe sono solo in memoria. Controlla lo spazio libero e i permessi"),
                        "bad": true,
                    }),
                )
            }
        }
    });
}

/// Only in the tests: JavaScript commands to run in a window, one per line.
fn obey_tests() {
    std::thread::spawn(|| {
        for l in std::io::stdin().lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            match app().h.get_webview_window(s(&v, "win")) {
                Some(w) => {
                    let _ = w.eval(s(&v, "js"));
                }
                None => println!("@@{}", json!([v["id"], "{\"e\":\"finestra assente\"}"])),
            }
        }
    });
}

fn main() {
    no_dumps();
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        return mcp::bridge();
    }
    let places = Places::of_user().map(|p| vaults::chosen(&p, std::env::args().skip(1)));
    let mut context = tauri::generate_context!();
    if let Some(p) = &places {
        context.config_mut().identifier = p.identifier()
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|h, _, _| {
            if let Some(w) = h.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
                // The window is there, so the program is ready.
                tauri::async_runtime::spawn(heavy(|| vaults::last(app())));
            }
        }))
        .plugin(tauri_plugin_autostart::Builder::new().arg(QUIET).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![call, piece, screen])
        .setup(|t| {
            let places = places.ok_or(tauri::Error::UnknownPath)?;
            places.create()?;
            trace::start(&places);
            #[cfg(windows)]
            hear_everybody(&places.identifier());
            i18n::set(&app::language(&mcp::read_settings(&places)));
            bring(&places);
            let hold = match vaults::take(&places) {
                Ok(f) => f,
                Err(m) => {
                    let h = t.handle().clone();
                    t.dialog().message(m).title("Plancia").show(move |_| h.exit(1));
                    return Ok(());
                }
            };
            let _ = APP.set(App::new(t.handle().clone(), places, hold)?);
            vaults::begin(app());
            // What an interrupted download has left here. A slow disk must not hold up the window.
            tauri::async_runtime::spawn_blocking(|| {
                app().pending.clean_here();
                app().tell_news()
            });
            open_window(t)?;
            #[cfg(windows)]
            vaults::watch(app());
            explorer::start();
            neighbour::begin(app());
            tauri::async_runtime::spawn(async {
                if heavy(|| app().hello.look()).await {
                    app().push()
                }
            });
            update::outcome(app());
            tauri::async_runtime::spawn(async {
                let _ = mcp::apply(app()).await;
            });
            background_work();
            if test("PLANCIA_TEST").is_some() {
                obey_tests()
            }
            Ok(())
        })
        .build(context)
        .expect("Plancia non si avvia")
        // Once the last window is closed Tauri would leave at once: first `quit` finishes turning off the VPNs.
        .run(|_, e| {
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = e {
                api.prevent_exit()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn nobody_else_opens_the_data() {
        use std::os::unix::fs::PermissionsExt;
        let d = fake::Dir::new();
        std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        places::Places::new(d.0.clone()).create().unwrap();
        assert_eq!(d.0.metadata().unwrap().permissions().mode() & 0o777, 0o700)
    }
    #[test]
    fn only_its_own_page() {
        let u = |t: &str| at_home(&tauri::Url::parse(t).unwrap());
        assert!(u("tauri://localhost/index.html") && u("http://tauri.localhost/index.html#desktop=1"));
        for t in [
            "https://male.it/",
            "http://tauri.localhost.male.it/",
            "file:///etc/passwd",
            "data:text/html,x",
            "http://127.0.0.1:8006/",
        ] {
            assert!(!u(t), "{t}")
        }
    }
}
