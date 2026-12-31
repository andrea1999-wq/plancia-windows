//! Headscale: a private network that only Plancia enters, through a small program of its own.

use super::{Alive, Over, Route, Slot, mark, note};
use crate::{
    app::{App, test},
    ssh::{Boxed, s},
    tr, trace, vault, vpnconf,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    process::Command,
    time::{Instant, timeout},
};

// ---------- Headscale ----------
/// The engine (headscale/main.go) lives as long as its stdin is open: once that is closed, it turns off by itself.
pub struct Mesh {
    port: u16,
    token: String,
    name: String,
}
fn mesh_program() -> PathBuf {
    let n = if cfg!(windows) { "plancia-headscale.exe" } else { "plancia-headscale" };
    if let Some(p) = test("HEADSCALE") {
        return p.into();
    }
    if cfg!(debug_assertions) {
        return Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(if cfg!(windows) { "../build/headscale" } else { "../build/linux/headscale" })
            .join(n);
    }
    use tauri::Manager;
    crate::app().h.path().resource_dir().unwrap_or_default().join(n)
}
/// Folder with this device's identity, encrypted. Each PC has its own: it isn't synced.
pub fn mesh_dir(app: &App, id: &str) -> PathBuf {
    app.dir.join(format!(
        "headscale-{}",
        id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()
    ))
}
fn device() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .unwrap_or_default()
        .trim()
        .to_string()
}
pub async fn headscale(app: &'static App, id: &str, v: &Value, slot: &Arc<Slot>, over: Over) -> Result<Route, String> {
    use tokio::io::AsyncBufReadExt;
    let conf = vpnconf::headscale(s(v, "server"), s(v, "config"), s(v, "password"), &device())?;
    let token = vault::hex::<24>()?;
    let mut c = Command::new(mesh_program());
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let mut kid = c.spawn().map_err(|e| tr!("il motore Headscale non parte ({0})", e))?;
    let (pid, alive) = (kid.id().map(|i| note(app, i)), Alive::new(app, false));
    let mut life = kid.stdin.take().unwrap();
    let mut out = tokio::io::BufReader::new(kid.stdout.take().unwrap()).lines();
    life.write_all(format!("token={token}\ndir={}\n{conf}\n", mesh_dir(app, id).display()).as_bytes())
        .await
        .map_err(|_| tr!("non parte"))?;
    let mut end = Instant::now() + Duration::from_secs(45);
    let mut asked = false;
    let port = loop {
        let Ok(l) = tokio::time::timeout_at(end, out.next_line()).await else {
            return Err(if asked {
                tr!("il dispositivo non è stato approvato in tempo: riprova")
            } else {
                tr!("il server Headscale non risponde")
            });
        };
        let l = l.ok().flatten().ok_or_else(|| tr!("si è chiusa da sola"))?;
        match l.split_once(' ').unwrap_or((&l, "")) {
            ("porta", p) => break p.parse().map_err(|_| tr!("non parte"))?,
            ("accesso", u) if u.starts_with("https://") || u.starts_with("http://") => {
                asked = true;
                end = Instant::now() + Duration::from_secs(600);
                mark(app, id, slot, "apre", Some(tr!("Approva questo dispositivo: {0}", u)), false);
                // The server chooses the address: it opens by itself only if it is its own, otherwise the user decides.
                let (u, name, own) = (u.to_string(), s(v, "name").to_string(), vpnconf::same_site(s(v, "server"), u));
                tokio::spawn(async move {
                    use tauri_plugin_opener::OpenerExt;
                    if own
                        || app
                            .confirm(
                                tr!("Aprire questa pagina?"),
                                tr!("Per approvare questo dispositivo la VPN {0} rimanda a un altro indirizzo:\n\n{1}\n\nAprila solo se lo riconosci.", name, u),
                                tr!("Apri la pagina"),
                                true,
                            )
                            .await
                    {
                        let _ = app.h.opener().open_url(u, None::<&str>);
                    }
                });
            }
            ("attesa", _) => {
                asked = true;
                end = Instant::now() + Duration::from_secs(600);
                mark(app, id, slot, "apre", Some(tr!("In attesa che il server approvi questo dispositivo")), false)
            }
            ("errore", w) => return Err(mesh_error(w)),
            _ => {}
        }
    };
    let stop = slot.stop.clone();
    tokio::spawn(async move {
        let (_pid, _alive, _life) = (pid, alive, life);
        tokio::select! {
            l = out.next_line() => {
                over.send_replace(Some(
                    l.ok()
                        .flatten()
                        .and_then(|l| l.strip_prefix("errore ").map(mesh_error))
                        .unwrap_or_else(|| tr!("si è chiusa da sola"))
                ));
            }
            () = stop.cancelled() => {
                let _ = kid.kill().await;
                over.send_replace(Some(String::new()));
            }
        }
    });
    Ok(Route::Mesh(Mesh { port, token, name: s(v, "name").into() }))
}
fn mesh_error(w: &str) -> String {
    let (why, more) = w.split_once(' ').unwrap_or((w, ""));
    let more: String =
        B64.decode(more).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default().chars().take(200).collect();
    trace::note("headscale", &format!("{why} {more}"));
    match why {
        "scaduto" => {
            tr!("questo dispositivo è stato tolto dalla rete o è scaduto: riaccendi la VPN per approvarlo di nuovo")
        }
        "rifiutato" => tr!("il server Headscale rifiuta l'accesso: {0}", more),
        "configurazione" => tr!("configurazione rifiutata"),
        "chiusa" => tr!("si è chiusa da sola"),
        _ => tr!("non parte"),
    }
}
impl Mesh {
    pub async fn dial(&self, host: &str, port: u16) -> Result<Boxed, String> {
        let h = host.trim_matches(['[', ']']);
        if h.is_empty() || h.contains(char::is_whitespace) {
            return Err(tr!("Nome non trovato: {0}", host));
        }
        let f = async {
            let mut c = TcpStream::connect(("127.0.0.1", self.port)).await.ok()?;
            c.set_nodelay(true).ok()?;
            c.write_all(format!("{} {h} {port}\n", self.token).as_bytes()).await.ok()?;
            let mut r = String::new();
            while r.len() < 20 {
                match c.read_u8().await.ok()? {
                    b'\n' => break,
                    b => r.push(b as char),
                }
            }
            Some((c, r))
        };
        match timeout(Duration::from_secs(25), f).await.ok().flatten() {
            Some((c, r)) if r == "ok" => Ok(Box::new(c)),
            Some((_, r)) if r == "no rotta" => Err(tr!(
                "{0} non fa parte della rete \"{1}\": controlla che quel dispositivo sia collegato a Headscale",
                host,
                self.name
            )),
            Some((_, r)) if r == "no rete" => Err(tr!("{0}:{1} non risponde attraverso la VPN", host, port)),
            _ => Err(tr!("La VPN {0} non è collegata: il server Headscale non risponde", self.name)),
        }
    }
}
