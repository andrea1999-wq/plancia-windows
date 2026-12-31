//! Sessions that open another program: web pages and XDMCP desktops.
use crate::{
    ai,
    app::App,
    ssh::{Way, s},
    tr,
    tunnels::{self, Proxy},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri_plugin_opener::OpenerExt;
use tokio::process::Command;

pub async fn open(app: &'static App, id: &str) -> Result<(), String> {
    let x = app.store.get_as(id, "session").ok_or_else(|| tr!("Sessione non trovata"))?;
    match s(&x, "kind") {
        "browser" => browser(app, &x).await,
        "xdmcp" => xdmcp(app, &x).await,
        _ => Err(tr!("Sessione non trovata")),
    }
}

// ---------- web pages ----------
/// Browsers already open with a profile of their own: opening again uses the same proxy.
static RUNNING: Mutex<Option<HashMap<String, u16>>> = Mutex::new(None);
/// Chrome, Edge o simili; in mancanza Firefox (true).
fn browsers() -> Option<(PathBuf, bool)> {
    if cfg!(windows) {
        let v = |k| std::env::var_os(k).map(PathBuf::from);
        let dirs: Vec<PathBuf> =
            [v("ProgramFiles(x86)"), v("ProgramFiles"), v("LOCALAPPDATA")].into_iter().flatten().collect();
        let at = |p: &str| dirs.iter().map(|d| d.join(p)).find(|f| f.is_file());
        return at("Microsoft/Edge/Application/msedge.exe")
            .or_else(|| at("Google/Chrome/Application/chrome.exe"))
            .map(|f| (f, false))
            .or_else(|| at("Mozilla Firefox/firefox.exe").map(|f| (f, true)));
    }
    ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "brave-browser"]
        .into_iter()
        .find_map(ai::find)
        .map(|f| (f, false))
        .or_else(|| ai::find("firefox").map(|f| (f, true)))
}
fn command(exe: &Path, firefox: bool, dir: &Path, port: u16, url: &str) -> Result<Command, String> {
    let e = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dir).map_err(e)?;
    let mut c = Command::new(exe);
    if firefox {
        let p = if port == 0 {
            String::new()
        } else {
            format!(
                "user_pref(\"network.proxy.type\", 1);\nuser_pref(\"network.proxy.socks\", \"127.0.0.1\");\nuser_pref(\"network.proxy.socks_port\", {port});\nuser_pref(\"network.proxy.socks_remote_dns\", true);\nuser_pref(\"network.proxy.allow_hijacking_localhost\", true);\n"
            )
        };
        std::fs::write(dir.join("user.js"), p).map_err(e)?;
        c.arg("--profile").arg(dir).arg(url)
    } else {
        c.arg(format!("--user-data-dir={}", dir.display())).args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-quic",
        ]);
        if port > 0 {
            c.arg(format!("--proxy-server=socks5://127.0.0.1:{port}")).arg("--proxy-bypass-list=<-loopback>");
        }
        c.arg(url)
    };
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k.starts_with("PLANCIA_") || k.starts_with("WEBKIT_") || k == "GDK_BACKEND" {
            c.env_remove(&*k);
        }
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok(c)
}
async fn browser(app: &'static App, x: &Value) -> Result<(), String> {
    let (id, url) = (s(x, "id").to_string(), s(x, "url"));
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(crate::app::invalid());
    }
    if x["jumpId"].is_null() && x["vpnId"].is_null() {
        return app.h.opener().open_url(url, None::<&str>).map_err(|e| e.to_string());
    }
    let (exe, firefox) =
        browsers().ok_or_else(|| tr!("Per passare da un ponte o da una VPN serve Chrome, Edge, Chromium o Firefox"))?;
    let dir = app.dir.join("browser").join(&id);
    let no = |e: std::io::Error| tr!("Il browser non si apre: {0}", e);
    let old = RUNNING.lock().unwrap().get_or_insert_default().get(&id).copied();
    if let Some(p) = old {
        command(&exe, firefox, &dir, p, url)?.spawn().map_err(no)?;
        return Ok(());
    }
    let way = Arc::new(Way::open(app, "main", x).await?);
    let proxy: Option<Proxy> = if way.system() { None } else { Some(tunnels::proxy(way.clone()).await?) };
    let port = proxy.as_ref().map_or(0, |p| p.port);
    let mut kid = command(&exe, firefox, &dir, port, url)?.spawn().map_err(no)?;
    RUNNING.lock().unwrap().get_or_insert_default().insert(id.clone(), port);
    // Bridge and VPN stay on as long as the browser is open.
    tokio::spawn(async move {
        let _ = kid.wait().await;
        RUNNING.lock().unwrap().get_or_insert_default().remove(&id);
        drop((way, proxy))
    });
    Ok(())
}

// ---------- XDMCP ----------
fn display() -> u16 {
    (20..200)
        .find(|n| {
            !Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
                && std::net::TcpListener::bind(("0.0.0.0", 6000 + n)).is_ok()
        })
        .unwrap_or(20)
}
/// The server draws on an X display inside a window: Xephyr on Linux, VcXsrv on Windows.
async fn xdmcp(app: &'static App, x: &Value) -> Result<(), String> {
    let exe = if cfg!(windows) {
        crate::x11::xserver()
            .ok_or_else(|| tr!("Per XDMCP serve VcXsrv: installalo da \"Altre opzioni\" di una sessione SSH"))?
    } else {
        ai::find("Xephyr").ok_or_else(|| tr!("Manca il programma \"Xephyr\" su questo PC"))?
    };
    let way = Way::open(app, "main", x).await?;
    if !way.system() {
        return Err(tr!("XDMCP usa UDP: non passa da un server ponte né da WireGuard"));
    }
    let (name, n, host) = (s(x, "name").to_string(), display(), s(x, "host"));
    let mut c = Command::new(exe);
    c.args([
        &format!(":{n}"),
        "-port",
        &x["port"].as_u64().unwrap_or(177).to_string(),
        "-query",
        host,
        "-listen",
        "tcp",
        "-once",
    ]);
    if cfg!(windows) {
        c.args(["-resize=randr", "-screen", "0", "1280x800"])
    } else {
        c.args(["-resizeable", "-screen", "1280x800", "-title", &format!("{name} – Plancia")])
    };
    let t0 = Instant::now();
    let mut kid = c
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = kid.wait().await;
        drop(way);
        if t0.elapsed() < Duration::from_secs(8) {
            app.send(
                "main",
                "notice",
                json!({
                    "message": tr!("{0} non risponde a XDMCP: controlla che sia attivo e che il firewall lasci passare", name),
                    "bad": true,
                }),
            )
        }
    });
    Ok(())
}
