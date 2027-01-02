//! Built-in VPNs: they turn on when needed and off when nobody uses them any more.

mod headscale;
mod openvpn;
mod wireguard;

pub use openvpn::program;

use crate::{
    app::{App, Q},
    ssh::s,
    tr, trace, vault, vaults,
};
use headscale::{Mesh, headscale};
use openvpn::openvpn;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{OnceCell, watch},
    time::{Instant, sleep, timeout},
};
use tokio_util::sync::CancellationToken;
use wireguard::{Proxy, wireguard};

pub enum Route {
    /// The network can be reached from the whole PC (OpenVPN).
    System(Instant),
    Proxy(Box<Proxy>),
    /// Headscale network, only for Plancia.
    Mesh(Mesh),
}
#[derive(Default)]
struct Slot {
    cell: OnceCell<Arc<Route>>,
    stop: CancellationToken,
    manual: AtomicBool,
}
/// `turn` changes at every use: whoever wanted to turn it off after half a minute of quiet notices. `system`: it
/// applies to the whole PC.
struct Live {
    state: &'static str,
    message: Option<String>,
    uses: usize,
    turn: u64,
    system: bool,
    slot: Option<Arc<Slot>>,
}
/// `one`: one OpenVPN at a time is turned on. `alive`: VPN programs still running, and how many of them apply to the
/// whole PC.
#[derive(Default)]
pub struct Vpns {
    m: Mutex<HashMap<String, Live>>,
    one: tokio::sync::Mutex<()>,
    alive: watch::Sender<(usize, usize)>,
    /** How many want it, and the lock that tells the other vaults. */
    whole_pc: Mutex<(usize, Option<std::fs::File>)>,
}
/// An OpenVPN of this vault is on, or about to be: the other vaults see it, and ask before turning on theirs.
struct WholePc(&'static App);
impl WholePc {
    fn new(app: &'static App) -> Self {
        let mut w = app.vpns.whole_pc.lock().unwrap();
        w.0 += 1;
        if w.1.is_none() {
            w.1 = vaults::hold_openvpn(&app.places)
        }
        Self(app)
    }
}
impl Drop for WholePc {
    fn drop(&mut self) {
        let mut w = self.0.vpns.whole_pc.lock().unwrap();
        w.0 -= 1;
        if w.0 == 0 {
            w.1 = None
        }
    }
}
/// Lives as long as the VPN's program, including the time it takes to close.
struct Alive(&'static App, Option<WholePc>);
impl Alive {
    fn new(app: &'static App, system: bool) -> Self {
        app.vpns.alive.send_modify(|n| {
            n.0 += 1;
            n.1 += usize::from(system)
        });
        Self(app, system.then(|| WholePc::new(app)))
    }
}
impl Drop for Alive {
    fn drop(&mut self) {
        self.0.vpns.alive.send_modify(|n| {
            n.0 -= 1;
            n.1 -= usize::from(self.1.is_some())
        })
    }
}
pub struct Use {
    app: &'static App,
    id: String,
    pub route: Arc<Route>,
}
struct Count(&'static App, String);
impl Drop for Count {
    fn drop(&mut self) {
        if !self.1.is_empty() {
            release(self.0, &self.1)
        }
    }
}
impl Drop for Use {
    fn drop(&mut self) {
        release(self.app, &self.id)
    }
}
fn cancelled() -> String {
    tr!("Annullato")
}

impl Vpns {
    fn at<T>(&self, id: &str, f: impl FnOnce(&mut Live) -> T) -> T {
        f(self.m.lock().unwrap().entry(id.into()).or_insert(Live {
            state: "spenta",
            message: None,
            uses: 0,
            turn: 0,
            system: false,
            slot: None,
        }))
    }
    pub fn state(&self, id: &str) -> Value {
        self.at(id, |l| {
            let mut v = json!({ "state": l.state, "uses": l.uses });
            if let Some(m) = &l.message {
                v["message"] = json!(m)
            }
            v
        })
    }
    pub fn up(&self, id: &str) -> bool {
        self.at(id, |l| l.state == "accesa")
    }
    pub fn stop(&self, app: &'static App, id: &str) {
        self.at(id, |l| {
            if let Some(x) = l.slot.take() {
                x.stop.cancel()
            }
            l.state = "spenta";
            l.message = None
        });
        app.push_soon()
    }
    pub fn stop_all(&self) {
        for l in self.m.lock().unwrap().values_mut() {
            if let Some(x) = l.slot.take() {
                x.stop.cancel()
            }
        }
    }
    /// Waits for the VPNs' programs to have really closed, five seconds at most.
    pub async fn wait_all_closed(&self) {
        self.wait_until(|n| n.0 == 0).await
    }
    async fn wait_until(&self, f: impl FnMut(&(usize, usize)) -> bool) {
        let _ = timeout(Duration::from_secs(5), self.alive.subscribe().wait_for(f)).await;
    }
    /// The other VPNs that are on for the whole PC. Those nobody uses any more are turned off at once; those in use
    /// remain.
    fn others(&self, app: &'static App, id: &str) -> Vec<String> {
        let mut busy = vec![];
        for (k, l) in self.m.lock().unwrap().iter_mut().filter(|(k, l)| *k != id && l.system) {
            let Some(x) = &l.slot else { continue };
            if l.uses > 0 || x.manual.load(SeqCst) {
                busy.push(k.clone())
            } else {
                l.slot.take().unwrap().stop.cancel();
                l.state = "spenta";
                l.message = None
            }
        }
        app.push_soon();
        busy
    }
}
/// Changes the state only if the VPN wasn't turned off or on again in the meantime.
fn mark(app: &'static App, id: &str, slot: &Arc<Slot>, state: &'static str, message: Option<String>, over: bool) {
    app.vpns.at(id, |l| {
        if l.slot.as_ref().is_some_and(|x| Arc::ptr_eq(x, slot)) {
            trace::note("vpn", &format!("{state} {}", message.as_deref().unwrap_or("")));
            l.state = state;
            l.message = message;
            if over {
                l.slot = None
            }
        }
    });
    app.push_soon()
}
fn release(app: &'static App, id: &str) {
    let Some((slot, turn)) = app.vpns.at(id, |l| {
        l.uses -= 1;
        if l.uses == 0 { l.slot.clone().map(|x| (x, l.turn)) } else { None }
    }) else {
        return app.push_soon();
    };
    app.push_soon();
    if slot.manual.load(SeqCst) {
        return;
    }
    let id = id.to_string();
    tauri::async_runtime::spawn(async move {
        sleep(Duration::from_secs(30)).await;
        if app.vpns.at(&id, |l| detach_if_unused(l, &slot, turn)) {
            app.push_soon()
        }
    });
}
/// Turns the VPN off only if nobody has used it since `turn`. Check and detachment are a single step: whoever arrives a
/// moment later turns on a new one, instead of getting the one being turned off.
fn detach_if_unused(l: &mut Live, slot: &Arc<Slot>, turn: u64) -> bool {
    let go = l.uses == 0
        && l.turn == turn
        && !slot.manual.load(SeqCst)
        && l.slot.as_ref().is_some_and(|x| Arc::ptr_eq(x, slot));
    if go {
        l.slot = None;
        slot.stop.cancel();
        l.state = "spenta";
        l.message = None
    }
    go
}
pub async fn acquire(app: &'static App, win: &str, id: &str) -> Result<Use, String> {
    app.vpns.at(id, |l| {
        l.uses += 1;
        l.turn += 1
    });
    let mut c = Count(app, id.into());
    let route = engine(app, win, id, false).await?;
    c.1.clear();
    app.push_soon();
    Ok(Use { app, id: id.into(), route })
}
pub async fn start(app: &'static App, id: &str) -> Result<(), String> {
    engine(app, "main", id, true).await.map(|_| ())
}
async fn engine(app: &'static App, win: &str, id: &str, manual: bool) -> Result<Arc<Route>, String> {
    let v =
        app.store.get_as(id, "vpn").ok_or_else(|| tr!("La VPN scelta non esiste più: modificala nella sessione"))?;
    let (system, mesh) = (v["kind"] == "openvpn", v["kind"] == "headscale");
    let slot = app.vpns.at(id, |l| {
        l.system = system;
        let x = l.slot.get_or_insert_default().clone();
        if manual {
            x.manual.store(true, SeqCst)
        }
        x
    });
    let r = slot
        .cell
        .get_or_try_init(|| async {
            mark(app, id, &slot, "apre", None, false);
            let (over, ended) = watch::channel(None);
            // OpenVPN closes by itself when it is stopped halfway: interrupting it from outside would leave the program
            // running.
            let r = if system {
                let _one = tokio::select! {
                    x = app.vpns.one.lock() => x,
                    () = slot.stop.cancelled() => return Err(cancelled())
                };
                // First it is said, then it is asked: if two vaults start together at least one notices.
                let _mine = WholePc::new(app);
                tokio::select! {
                    r = only_one_openvpn(app, win, id, s(&v, "name")) => r?,
                    () = slot.stop.cancelled() => return Err(cancelled())
                }
                openvpn(app, win, &v, &slot.stop, over).await?
            } else if mesh {
                tokio::select! {
                    r = headscale(app, id, &v, &slot, over) => r?,
                    () = slot.stop.cancelled() => return Err(cancelled())
                }
            } else {
                tokio::select! {
                    r = wireguard(app, &v, &slot.stop, over) => r?,
                    () = slot.stop.cancelled() => return Err(cancelled())
                }
            };
            mark(app, id, &slot, "accesa", None, false);
            let (slot, id, mut ended) = (slot.clone(), id.to_string(), ended);
            tokio::spawn(async move {
                let m: Option<String> = ended.wait_for(Option::is_some).await.ok().and_then(|x| x.clone());
                let m = m.filter(|x| !x.is_empty());
                mark(app, &id, &slot, if m.is_some() { "errore" } else { "spenta" }, m, true)
            });
            Ok(Arc::new(r))
        })
        .await
        .cloned();
    r.map_err(|e: String| {
        if e == cancelled() {
            mark(app, id, &slot, "spenta", None, true);
            e
        } else {
            mark(app, id, &slot, "errore", Some(e.clone()), true);
            tr!("VPN {0}: {1}", s(&v, "name"), e)
        }
    })
}
/// An OpenVPN changes the routes of the whole PC: with two on and identical networks one would end up on the other
/// customer's server. Before turning on a second one the user is asked.
async fn only_one_openvpn(app: &'static App, win: &str, id: &str, name: &str) -> Result<(), String> {
    let busy = app.vpns.others(app, id);
    app.vpns.wait_until(|n| n.1 <= busy.len()).await;
    let far = vaults::with_openvpn(&app.places);
    if busy.is_empty() && far.is_empty() {
        return Ok(());
    }
    let names = busy
        .iter()
        .map(|k| app.store.get(k).map_or_else(|| k.clone(), |v| s(&v, "name").into()))
        .chain(far.iter().map(|n| tr!("una dell'archivio {0}", n)))
        .collect::<Vec<String>>()
        .join(", ");
    app.ask(
        win,
        Q {
            title: tr!("Accendere anche la VPN {0}?", name),
            text: Some(tr!("È già accesa: {0}. Le OpenVPN valgono per tutto il PC: se le due reti usano gli stessi indirizzi, potresti finire sul server sbagliato.\n\nSe non sei sicuro, annulla e spegni prima l'altra dalla finestra VPN.", names)),
            ok: tr!("Accendi lo stesso"),
            danger: true,
            ..Q::default()
        },
    )
    .await
    .map(|_| ())
    .ok_or_else(cancelled)
}
type Over = watch::Sender<Option<String>>;
async fn free_port() -> Result<u16, String> {
    TcpListener::bind("127.0.0.1:0").await.and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|e| e.to_string())
}

// ---------- files and processes left behind ----------
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn write_temp(app: &App, text: &str) -> Result<Temp, String> {
    let t = Temp(app.places.vpn_conf(&vault::hex::<6>()?));
    crate::store::write_private(&t.0, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(t)
}
fn note(app: &App, pid: u32) -> Temp {
    let t = Temp(app.places.vpn_pid(pid));
    let _ = std::fs::write(&t.0, "");
    t
}
fn kill(pid: u32) {
    let _ = if cfg!(windows) {
        windowless("taskkill").args(["/F", "/PID", &pid.to_string()]).status()
    } else {
        windowless("kill").arg(pid.to_string()).status()
    };
}
/// For a while Windows remembers the names that weren't found before the VPN was on.
pub async fn forget_names() {
    if cfg!(windows) {
        let _ = tokio::task::spawn_blocking(|| windowless("ipconfig").arg("/flushdns").status()).await;
    }
}
fn windowless(p: &str) -> std::process::Command {
    let mut c = std::process::Command::new(p);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}
/// After an abrupt end: the files and VPN processes left behind are removed.
pub fn clean(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = f.file_name().to_string_lossy().into_owned();
        let hex = |t: &str| t.len() == 12 && t.bytes().all(|c| c.is_ascii_hexdigit());
        if n.strip_prefix("x11-").is_some_and(hex)
            || n.strip_prefix("vpn-")
                .and_then(|x| x.strip_suffix(".conf").or(x.strip_suffix(".gestione")))
                .is_some_and(hex)
            || n.starts_with("claude-mcp-") && n.ends_with(".json")
        {
            let _ = std::fs::remove_file(f.path());
        }
        let Some(pid) = n.strip_prefix("vpn-").and_then(|x| x.strip_suffix(".pid")).and_then(|x| x.parse::<u32>().ok())
        else {
            continue;
        };
        let _ = std::fs::remove_file(f.path());
        let name = if cfg!(windows) {
            windowless("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
                .stdout(Stdio::piped())
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase())
                .unwrap_or_default()
        } else {
            std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default()
        };
        if name.contains("wireproxy") || name.contains("plancia-heads") || name.contains("openvpn") {
            kill(pid)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shut_down_after_quiet() {
        let slot = Arc::new(Slot::default());
        let new = || Live { state: "accesa", message: None, uses: 0, turn: 3, system: false, slot: Some(slot.clone()) };
        // Used and released again before the time ran out: the half minute of the last use counts, not of the first.
        let mut l = new();
        assert!(!detach_if_unused(&mut l, &slot, 2) && l.slot.is_some());
        l.uses = 1;
        assert!(!detach_if_unused(&mut l, &slot, 3));
        l.uses = 0;
        l.slot = Some(Arc::default());
        assert!(!detach_if_unused(&mut l, &slot, 3));
        assert!(!slot.stop.is_cancelled());
        let mut l = new();
        assert!(
            detach_if_unused(&mut l, &slot, 3) && l.slot.is_none() && slot.stop.is_cancelled() && l.state == "spenta"
        )
    }
}
