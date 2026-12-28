//! VPN integrate: si accendono quando servono e si spengono quando nessuno le usa più.
use crate::{app::{App, Q, test}, ssh::{Boxed, s}, tr, trace, vault, vpnconf::{self, Wg}};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{collections::{HashMap, VecDeque}, net::IpAddr, path::{Path, PathBuf}, process::Stdio, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, process::Command, sync::{OnceCell, watch}, time::{Instant, sleep, sleep_until, timeout}};
use tokio_util::sync::CancellationToken;

pub enum Route { /// La rete è raggiungibile da tutto il PC (OpenVPN).
    System(Instant), Proxy(Box<Proxy>), /// Rete Headscale, solo per Plancia.
    Mesh(Mesh) }
#[derive(Default)] struct Slot { cell: OnceCell<Arc<Route>>, stop: CancellationToken, manual: AtomicBool }
/// `turn` cambia a ogni uso: chi voleva spegnerla dopo mezzo minuto di quiete se ne accorge. `system`: vale per tutto il PC.
struct Live { state: &'static str, message: Option<String>, uses: usize, turn: u64, system: bool, slot: Option<Arc<Slot>> }
/// `one`: una OpenVPN alla volta si accende. `alive`: programmi VPN ancora in funzione, e quanti di loro valgono per tutto il PC.
#[derive(Default)] pub struct Vpns { m: Mutex<HashMap<String, Live>>, one: tokio::sync::Mutex<()>, alive: watch::Sender<(usize, usize)> }
/// Vive quanto il programma della VPN, compreso il tempo che impiega a chiudersi.
struct Alive(&'static App, bool);
impl Alive { fn new(app: &'static App, system: bool) -> Self { app.vpns.alive.send_modify(|n| { n.0 += 1; n.1 += usize::from(system) }); Self(app, system) } }
impl Drop for Alive { fn drop(&mut self) { self.0.vpns.alive.send_modify(|n| { n.0 -= 1; n.1 -= usize::from(self.1) }) } }
pub struct Use { app: &'static App, id: String, pub route: Arc<Route> }
struct Count(&'static App, String);
impl Drop for Count { fn drop(&mut self) { if !self.1.is_empty() { release(self.0, &self.1) } } }
impl Drop for Use { fn drop(&mut self) { release(self.app, &self.id) } }
fn cancelled() -> String { tr!("Annullato") }

impl Vpns {
    fn at<T>(&self, id: &str, f: impl FnOnce(&mut Live) -> T) -> T { f(self.m.lock().unwrap().entry(id.into()).or_insert(Live { state: "spenta", message: None, uses: 0, turn: 0, system: false, slot: None })) }
    pub fn state(&self, id: &str) -> Value { self.at(id, |l| { let mut v = json!({ "state": l.state, "uses": l.uses }); if let Some(m) = &l.message { v["message"] = json!(m) } v }) }
    pub fn up(&self, id: &str) -> bool { self.at(id, |l| l.state == "accesa") }
    pub fn stop(&self, app: &'static App, id: &str) { self.at(id, |l| { if let Some(x) = l.slot.take() { x.stop.cancel() } l.state = "spenta"; l.message = None }); app.push_soon() }
    pub fn stop_all(&self) { for l in self.m.lock().unwrap().values_mut() { if let Some(x) = l.slot.take() { x.stop.cancel() } } }
    /// Aspetta che i programmi delle VPN si siano chiusi davvero, al massimo cinque secondi.
    pub async fn quiet(&self) { self.until(|n| n.0 == 0).await }
    async fn until(&self, f: impl FnMut(&(usize, usize)) -> bool) { let _ = timeout(Duration::from_secs(5), self.alive.subscribe().wait_for(f)).await; }
    /// Le altre VPN accese per tutto il PC. Quelle che non usa più nessuno si spengono subito; restano quelle in uso.
    fn others(&self, app: &'static App, id: &str) -> Vec<String> {
        let mut busy = vec![]; for (k, l) in self.m.lock().unwrap().iter_mut().filter(|(k, l)| *k != id && l.system) { let Some(x) = &l.slot else { continue }; if l.uses > 0 || x.manual.load(SeqCst) { busy.push(k.clone()) } else { l.slot.take().unwrap().stop.cancel(); l.state = "spenta"; l.message = None } } app.push_soon(); busy
    }
}
/// Cambia lo stato solo se nel frattempo la VPN non è stata spenta o riaccesa.
fn mark(app: &'static App, id: &str, slot: &Arc<Slot>, state: &'static str, message: Option<String>, over: bool) { app.vpns.at(id, |l| if l.slot.as_ref().is_some_and(|x| Arc::ptr_eq(x, slot)) { trace::note("vpn", &format!("{state} {}", message.as_deref().unwrap_or(""))); l.state = state; l.message = message; if over { l.slot = None } }); app.push_soon() }
fn release(app: &'static App, id: &str) {
    let Some((slot, turn)) = app.vpns.at(id, |l| { l.uses -= 1; if l.uses == 0 { l.slot.clone().map(|x| (x, l.turn)) } else { None } }) else { return app.push_soon() }; app.push_soon(); if slot.manual.load(SeqCst) { return } let id = id.to_string();
    tauri::async_runtime::spawn(async move { sleep(Duration::from_secs(30)).await; if app.vpns.at(&id, |l| rest(l, &slot, turn)) { app.push_soon() } });
}
/// Spegne la VPN solo se da `turn` non l'ha usata nessuno. Controllo e distacco sono un passo solo: chi arriva un attimo dopo ne accende una nuova, invece di trovarsi quella che si sta spegnendo.
fn rest(l: &mut Live, slot: &Arc<Slot>, turn: u64) -> bool { let go = l.uses == 0 && l.turn == turn && !slot.manual.load(SeqCst) && l.slot.as_ref().is_some_and(|x| Arc::ptr_eq(x, slot)); if go { l.slot = None; slot.stop.cancel(); l.state = "spenta"; l.message = None } go }
pub async fn acquire(app: &'static App, win: &str, id: &str) -> Result<Use, String> { app.vpns.at(id, |l| { l.uses += 1; l.turn += 1 }); let mut c = Count(app, id.into()); let route = engine(app, win, id, false).await?; c.1.clear(); app.push_soon(); Ok(Use { app, id: id.into(), route }) }
pub async fn start(app: &'static App, id: &str) -> Result<(), String> { engine(app, "main", id, true).await.map(|_| ()) }
async fn engine(app: &'static App, win: &str, id: &str, manual: bool) -> Result<Arc<Route>, String> {
    let v = app.store.get_as(id, "vpn").ok_or_else(|| tr!("La VPN scelta non esiste più: modificala nella sessione"))?; let (system, mesh) = (v["kind"] == "openvpn", v["kind"] == "headscale"); let slot = app.vpns.at(id, |l| { l.system = system; let x = l.slot.get_or_insert_default().clone(); if manual { x.manual.store(true, SeqCst) } x });
    let r = slot.cell.get_or_try_init(|| async {
        mark(app, id, &slot, "apre", None, false); let (over, ended) = watch::channel(None);
        // OpenVPN si chiude da sé quando la si ferma a metà: interromperla da fuori lascerebbe il programma acceso.
        let r = if system { let _one = tokio::select! { x = app.vpns.one.lock() => x, () = slot.stop.cancelled() => return Err(cancelled()) }; tokio::select! { r = alone(app, win, id, s(&v, "name")) => r?, () = slot.stop.cancelled() => return Err(cancelled()) } openvpn(app, win, &v, &slot.stop, over).await? } else if mesh { tokio::select! { r = headscale(app, id, &v, &slot, over) => r?, () = slot.stop.cancelled() => return Err(cancelled()) } } else { tokio::select! { r = wireguard(app, &v, &slot.stop, over) => r?, () = slot.stop.cancelled() => return Err(cancelled()) } };
        mark(app, id, &slot, "accesa", None, false); let (slot, id, mut ended) = (slot.clone(), id.to_string(), ended);
        tokio::spawn(async move { let m: Option<String> = ended.wait_for(Option::is_some).await.ok().and_then(|x| x.clone()); let m = m.filter(|x| !x.is_empty()); mark(app, &id, &slot, if m.is_some() { "errore" } else { "spenta" }, m, true) }); Ok(Arc::new(r))
    }).await.cloned();
    r.map_err(|e: String| { if e == cancelled() { mark(app, id, &slot, "spenta", None, true); e } else { mark(app, id, &slot, "errore", Some(e.clone()), true); tr!("VPN {0}: {1}", s(&v, "name"), e) } })
}
/// Una OpenVPN cambia le rotte di tutto il PC: con due accese e reti uguali si finirebbe sul server dell'altro cliente. Prima di accenderne una seconda si chiede.
async fn alone(app: &'static App, win: &str, id: &str, name: &str) -> Result<(), String> {
    let busy = app.vpns.others(app, id); app.vpns.until(|n| n.1 <= busy.len()).await; if busy.is_empty() { return Ok(()) }
    let names = busy.iter().map(|k| app.store.get(k).map_or_else(|| k.clone(), |v| s(&v, "name").into())).collect::<Vec<String>>().join(", ");
    app.ask(win, Q { title: tr!("Accendere anche la VPN {0}?", name), text: Some(tr!("È già accesa: {0}. Le OpenVPN valgono per tutto il PC: se le due reti usano gli stessi indirizzi, potresti finire sul server sbagliato.\n\nSe non sei sicuro, annulla e spegni prima l'altra dalla finestra VPN.", names)), ok: tr!("Accendi lo stesso"), danger: true, ..Q::default() }).await.map(|_| ()).ok_or_else(cancelled)
}
type Over = watch::Sender<Option<String>>;
async fn free_port() -> Result<u16, String> { TcpListener::bind("127.0.0.1:0").await.and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|e| e.to_string()) }

// ---------- file e processi lasciati indietro ----------
struct Temp(PathBuf);
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }
fn temp(app: &App, text: &str) -> Result<Temp, String> { let t = Temp(app.dir.join(format!("vpn-{}.conf", vault::hex::<6>()?))); crate::store::write_private(&t.0, text.as_bytes()).map_err(|e| e.to_string())?; Ok(t) }
fn note(app: &App, pid: u32) -> Temp { let t = Temp(app.dir.join(format!("vpn-{pid}.pid"))); let _ = std::fs::write(&t.0, ""); t }
fn kill(pid: u32) { let _ = if cfg!(windows) { quiet("taskkill").args(["/F", "/PID", &pid.to_string()]).status() } else { quiet("kill").arg(pid.to_string()).status() }; }
/// Windows ricorda per un po' i nomi non trovati prima che la VPN fosse accesa.
pub async fn forget_names() { if cfg!(windows) { let _ = tokio::task::spawn_blocking(|| quiet("ipconfig").arg("/flushdns").status()).await; } }
fn quiet(p: &str) -> std::process::Command { let mut c = std::process::Command::new(p); c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()); #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); } c }
/// Dopo una chiusura brusca: via i file e i processi VPN rimasti.
pub fn clean(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = f.file_name().to_string_lossy().into_owned(); let hex = |t: &str| t.len() == 12 && t.bytes().all(|c| c.is_ascii_hexdigit());
        if n.strip_prefix("x11-").is_some_and(hex) || n.strip_prefix("vpn-").and_then(|x| x.strip_suffix(".conf").or(x.strip_suffix(".gestione"))).is_some_and(hex) || n.starts_with("claude-mcp-") && n.ends_with(".json") { let _ = std::fs::remove_file(f.path()); }
        let Some(pid) = n.strip_prefix("vpn-").and_then(|x| x.strip_suffix(".pid")).and_then(|x| x.parse::<u32>().ok()) else { continue }; let _ = std::fs::remove_file(f.path());
        let name = if cfg!(windows) { quiet("tasklist").args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]).stdout(Stdio::piped()).output().map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase()).unwrap_or_default() } else { std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default() };
        if name.contains("wireproxy") || name.contains("plancia-heads") || name.contains("openvpn") { kill(pid) }
    }
}

// ---------- WireGuard ----------
pub struct Proxy { wg: Wg, port: u16, /** Il server ha risposto almeno una volta. */ linked: Arc<AtomicBool>, user: String, password: String }
fn wireproxy() -> PathBuf {
    let n = if cfg!(windows) { "wireproxy.exe" } else { "wireproxy" }; if let Some(p) = test("WIREPROXY") { return p.into() } if cfg!(debug_assertions) { return Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/wireproxy").join(n) }
    use tauri::Manager; crate::app().h.path().resource_dir().unwrap_or_default().join(n)
}
async fn wireguard(app: &'static App, v: &Value, stop: &CancellationToken, over: Over) -> Result<Route, String> {
    let wg = vpnconf::parse_wg(s(v, "config"))?; let p = Proxy { wg, port: free_port().await?, linked: Arc::default(), user: vault::hex::<9>()?, password: vault::hex::<24>()? }; let conf = temp(app, &vpnconf::wireproxy(&p.wg, p.port, &p.user, &p.password))?;
    let mut c = Command::new(wireproxy()); c.arg("-c").arg(&conf.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true); #[cfg(windows)] c.creation_flags(0x0800_0000);
    let mut kid = c.spawn().map_err(|e| tr!("wireproxy non parte ({0})", e))?; let (mark, alive) = (kid.id().map(|i| note(app, i)), Alive::new(app, false)); let log = Arc::new(Mutex::new(String::new())); let (mut err, l) = (kid.stderr.take().unwrap(), log.clone());
    tokio::spawn(async move { let mut b = [0; 4096]; while let Ok(n) = err.read(&mut b).await { if n == 0 { break } let mut l = l.lock().unwrap(); if l.len() < 65536 { l.push_str(&String::from_utf8_lossy(&b[..n])) } } });
    // La pagina di stato di wireproxy (-i) la leggerebbe chiunque su questo computer: che il server risponda lo si capisce dai suoi messaggi.
    let (out, seen) = (kid.stdout.take().unwrap(), p.linked.clone()); tokio::spawn(async move { use tokio::io::AsyncBufReadExt; let mut l = tokio::io::BufReader::new(out).split(b'\n'); while let Ok(Some(l)) = l.next_segment().await { if !seen.load(SeqCst) && String::from_utf8_lossy(&l).contains("Received handshake response") { seen.store(true, SeqCst) } } });
    let mut up = false; for _ in 0..100 { if TcpStream::connect(("127.0.0.1", p.port)).await.is_ok() { up = true; break } if let Ok(Some(_)) = kid.try_wait() { sleep(Duration::from_millis(100)).await; let l = log.lock().unwrap().to_lowercase(); return Err(if l.contains("lookup") || l.contains("no such host") { tr!("nome del server non trovato") } else { tr!("configurazione rifiutata") }) } sleep(Duration::from_millis(100)).await }
    if !up { return Err(tr!("non parte")) } drop(conf); let stop = stop.clone();
    tokio::spawn(async move { let (_mark, _alive) = (mark, alive); tokio::select! { _ = kid.wait() => { over.send_replace(Some(tr!("si è chiusa da sola"))); } () = stop.cancelled() => { let _ = kid.kill().await; over.send_replace(Some(String::new())); } } });
    Ok(Route::Proxy(Box::new(p)))
}
impl Proxy {
    pub async fn dial(&self, host: &str, port: u16) -> Result<Boxed, String> {
        let mut to = host.trim_matches(['[', ']']).to_string();
        // Senza DNS nel profilo i nomi si risolvono dal PC.
        if to.parse::<IpAddr>().is_err() && self.wg.dns.is_empty() { to = tokio::net::lookup_host((&*to, port)).await.ok().and_then(|mut l| l.next()).map(|a| a.ip().to_string()).ok_or_else(|| tr!("Nome non trovato: {0}", host))? }
        match timeout(Duration::from_secs(20), socks(self, &to, port)).await { Ok(Ok(c)) => Ok(Box::new(c)), _ => Err(if self.linked.load(SeqCst) { tr!("{0}:{1} non risponde attraverso la VPN", host, port) } else { tr!("La VPN non si collega: controlla che il server WireGuard sia raggiungibile e che il profilo sia ancora valido") }) }
    }
}
/// Cliente SOCKS5 con utente e password: restituisce il canale già collegato a destinazione.
async fn socks(p: &Proxy, host: &str, port: u16) -> std::io::Result<TcpStream> {
    let no = || std::io::Error::from(std::io::ErrorKind::ConnectionRefused); let mut c = TcpStream::connect(("127.0.0.1", p.port)).await?; c.set_nodelay(true)?; c.write_all(&[5, 1, 2]).await?; let mut r = [0; 2]; c.read_exact(&mut r).await?; if r != [5, 2] { return Err(no()) }
    let mut m = vec![1, p.user.len() as u8]; m.extend(p.user.bytes()); m.push(p.password.len() as u8); m.extend(p.password.bytes()); c.write_all(&m).await?; c.read_exact(&mut r).await?; if r[1] != 0 { return Err(no()) }
    let mut m = vec![5, 1, 0]; match host.parse::<IpAddr>() { Ok(IpAddr::V4(a)) => { m.push(1); m.extend(a.octets()) } Ok(IpAddr::V6(a)) => { m.push(4); m.extend(a.octets()) } Err(_) => { if host.len() > 255 { return Err(no()) } m.extend([3, host.len() as u8]); m.extend(host.bytes()) } } m.extend(port.to_be_bytes()); c.write_all(&m).await?;
    let mut h = [0; 4]; c.read_exact(&mut h).await?; if h[1] != 0 { return Err(no()) } let n = match h[3] { 1 => 6, 4 => 18, _ => c.read_u8().await? as usize + 2 }; c.read_exact(&mut vec![0; n]).await?; Ok(c)
}

// ---------- Headscale ----------
/// Il motore (headscale/main.go) vive finché ha stdin aperto: chiuso quello, si spegne da solo.
pub struct Mesh { port: u16, token: String, name: String }
fn mesh_program() -> PathBuf {
    let n = if cfg!(windows) { "plancia-headscale.exe" } else { "plancia-headscale" }; if let Some(p) = test("HEADSCALE") { return p.into() } if cfg!(debug_assertions) { return Path::new(env!("CARGO_MANIFEST_DIR")).join(if cfg!(windows) { "../build/headscale" } else { "../build/linux/headscale" }).join(n) }
    use tauri::Manager; crate::app().h.path().resource_dir().unwrap_or_default().join(n)
}
/// Cartella con l'identità di questo dispositivo, cifrata. Ogni PC ha la sua: non si sincronizza.
pub fn mesh_dir(app: &App, id: &str) -> PathBuf { app.dir.join(format!("headscale-{}", id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())) }
fn device() -> String { std::env::var("COMPUTERNAME").ok().or_else(|| std::fs::read_to_string("/etc/hostname").ok()).unwrap_or_default().trim().to_string() }
async fn headscale(app: &'static App, id: &str, v: &Value, slot: &Arc<Slot>, over: Over) -> Result<Route, String> {
    use tokio::io::AsyncBufReadExt; let conf = vpnconf::headscale(s(v, "server"), s(v, "config"), s(v, "password"), &device())?; let token = vault::hex::<24>()?;
    let mut c = Command::new(mesh_program()); c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true); #[cfg(windows)] c.creation_flags(0x0800_0000);
    let mut kid = c.spawn().map_err(|e| tr!("il motore Headscale non parte ({0})", e))?; let (pid, alive) = (kid.id().map(|i| note(app, i)), Alive::new(app, false)); let mut life = kid.stdin.take().unwrap(); let mut out = tokio::io::BufReader::new(kid.stdout.take().unwrap()).lines();
    life.write_all(format!("token={token}\ndir={}\n{conf}\n", mesh_dir(app, id).display()).as_bytes()).await.map_err(|_| tr!("non parte"))?; let mut end = Instant::now() + Duration::from_secs(45); let mut asked = false;
    let port = loop {
        let Ok(l) = tokio::time::timeout_at(end, out.next_line()).await else { return Err(if asked { tr!("il dispositivo non è stato approvato in tempo: riprova") } else { tr!("il server Headscale non risponde") }) }; let l = l.ok().flatten().ok_or_else(|| tr!("si è chiusa da sola"))?;
        match l.split_once(' ').unwrap_or((&l, "")) {
            ("porta", p) => break p.parse().map_err(|_| tr!("non parte"))?,
            ("accesso", u) if u.starts_with("https://") || u.starts_with("http://") => { asked = true; end = Instant::now() + Duration::from_secs(600); mark(app, id, slot, "apre", Some(tr!("Approva questo dispositivo: {0}", u)), false);
                // L'indirizzo lo sceglie il server: da solo si apre solo se è il suo, altrimenti decide l'utente.
                let (u, name, own) = (u.to_string(), s(v, "name").to_string(), vpnconf::same_site(s(v, "server"), u)); tokio::spawn(async move { use tauri_plugin_opener::OpenerExt; if own || app.confirm(tr!("Aprire questa pagina?"), tr!("Per approvare questo dispositivo la VPN {0} rimanda a un altro indirizzo:\n\n{1}\n\nAprila solo se lo riconosci.", name, u), tr!("Apri la pagina"), true).await { let _ = app.h.opener().open_url(u, None::<&str>); } }); }
            ("attesa", _) => { asked = true; end = Instant::now() + Duration::from_secs(600); mark(app, id, slot, "apre", Some(tr!("In attesa che il server approvi questo dispositivo")), false) }
            ("errore", w) => return Err(mesh_error(w)), _ => {}
        }
    };
    let stop = slot.stop.clone(); tokio::spawn(async move { let (_pid, _alive, _life) = (pid, alive, life); tokio::select! { l = out.next_line() => { over.send_replace(Some(l.ok().flatten().and_then(|l| l.strip_prefix("errore ").map(mesh_error)).unwrap_or_else(|| tr!("si è chiusa da sola")))); } () = stop.cancelled() => { let _ = kid.kill().await; over.send_replace(Some(String::new())); } } });
    Ok(Route::Mesh(Mesh { port, token, name: s(v, "name").into() }))
}
fn mesh_error(w: &str) -> String {
    let (why, more) = w.split_once(' ').unwrap_or((w, "")); let more: String = B64.decode(more).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default().chars().take(200).collect(); trace::note("headscale", &format!("{why} {more}"));
    match why { "scaduto" => tr!("questo dispositivo è stato tolto dalla rete o è scaduto: riaccendi la VPN per approvarlo di nuovo"), "rifiutato" => tr!("il server Headscale rifiuta l'accesso: {0}", more), "configurazione" => tr!("configurazione rifiutata"), "chiusa" => tr!("si è chiusa da sola"), _ => tr!("non parte") }
}
impl Mesh {
    pub async fn dial(&self, host: &str, port: u16) -> Result<Boxed, String> {
        let h = host.trim_matches(['[', ']']); if h.is_empty() || h.contains(char::is_whitespace) { return Err(tr!("Nome non trovato: {0}", host)) }
        let f = async { let mut c = TcpStream::connect(("127.0.0.1", self.port)).await.ok()?; c.set_nodelay(true).ok()?; c.write_all(format!("{} {h} {port}\n", self.token).as_bytes()).await.ok()?; let mut r = String::new(); while r.len() < 20 { match c.read_u8().await.ok()? { b'\n' => break, b => r.push(b as char) } } Some((c, r)) };
        match timeout(Duration::from_secs(25), f).await.ok().flatten() { Some((c, r)) if r == "ok" => Ok(Box::new(c)), Some((_, r)) if r == "no rotta" => Err(tr!("{0} non fa parte della rete \"{1}\": controlla che quel dispositivo sia collegato a Headscale", host, self.name)), Some((_, r)) if r == "no rete" => Err(tr!("{0}:{1} non risponde attraverso la VPN", host, port)), _ => Err(tr!("La VPN {0} non è collegata: il server Headscale non risponde", self.name)) }
    }
}

// ---------- OpenVPN ----------
pub fn program() -> Option<PathBuf> { if cfg!(windows) { let f = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into())).join("OpenVPN").join("bin").join("openvpn.exe"); f.is_file().then_some(f) } else { ["/usr/sbin/openvpn", "/usr/bin/openvpn", "/usr/local/sbin/openvpn"].iter().map(PathBuf::from).find(|f| f.is_file()) } }
struct Running { ended: watch::Receiver<Option<String>>, pid: Option<u32>, _files: Option<Temp> }
/// Risposta attesa dal comando in corso: (comando, si può ripetere, scadenza).
type Turn = Option<(String, bool, Instant)>;
struct Mgmt { k: TcpStream, buf: Vec<u8>, line: VecDeque<String>, turn: Turn, proc: Running, over: String, _mark: Option<Temp>, stop: CancellationToken, _alive: Alive }
fn quote(t: &str) -> Result<String, String> { if t.contains(['\r', '\n']) { return Err(tr!("Password con caratteri non validi")) } Ok(format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""))) }

async fn openvpn(app: &'static App, win: &str, v: &Value, stop: &CancellationToken, over: Over) -> Result<Route, String> {
    if program().is_none() && test("PLANCIA_OPENVPN").is_none() { return Err(tr!("manca il programma OpenVPN: installalo dalla finestra VPN")) }
    // Il profilo si ripulisce a ogni avvio, non solo quando lo si aggiunge: può essere arrivato da un archivio condiviso, e su Linux OpenVPN gira come root.
    let clean = vpnconf::clean_ovpn(s(v, "config"), |n| Err(tr!("Il profilo usa un file di un'altra cartella: {0}. Copialo accanto al profilo", n)))?;
    // Su Linux è OpenVPN a chiamare Plancia, su una porta già sua: nessuno la può occupare prima, e se Plancia si ferma OpenVPN si chiude. Su Windows il servizio di OpenVPN vuole il contrario.
    let door = if cfg!(windows) { None } else { Some(TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?) }; let port = match &door { Some(l) => l.local_addr().map_err(|e| e.to_string())?.port(), None => free_port().await? };
    let (secret, conf) = (vault::hex::<24>()?, temp(app, &clean.config)?); let mut args: Vec<String> = ["--config", &conf.0.to_string_lossy(), "--script-security", "1", "--auth-retry", "interact", "--management", "127.0.0.1", &port.to_string(), "stdin", "--management-query-passwords", "--management-hold", "--management-signal", "--verb", "3"].iter().map(|x| x.to_string()).collect();
    if door.is_some() { args.push("--management-client".into()) } if v["split"] == true { args.extend(["--pull-filter", "ignore", "redirect-gateway"].map(String::from)) }
    let direct = test("PLANCIA_OPENVPN"); let quick = cfg!(windows) || direct.is_some(); let mut proc = launch(app, &conf.0, args, &format!("{secret}\n"), direct).await?; let mut k = None; let alive = Alive::new(app, true);
    for _ in 0..if quick { 100 } else { 1800 } { if stop.is_cancelled() { if let Some(p) = proc.pid { kill(p) } return Err(cancelled()) } match &door {
        Some(l) => if let Ok(Ok((c, _))) = timeout(Duration::from_millis(50), l.accept()).await { if theirs(&c, &proc) { k = Some(c); break } trace::note("openvpn", "collegamento di un altro programma: rifiutato") }
        None => if let Ok(c) = TcpStream::connect(("127.0.0.1", port)).await { k = Some(c); break }
    } if let Some(m) = proc.ended.borrow().clone() { return Err(if m.is_empty() { tr!("OpenVPN rifiuta il profilo") } else { m }) } sleep(Duration::from_millis(100)).await }
    let Some(k) = k else { if let Some(p) = proc.pid { kill(p) } return Err(tr!("OpenVPN non risponde")) }; drop(conf); proc._files = None;
    let mut m = Mgmt { k, buf: vec![], line: VecDeque::new(), turn: None, proc, over: String::new(), _mark: None, stop: stop.clone(), _alive: alive };
    let r = tokio::select! { r = m.drive(app, win, v, &secret, false) => r, () = stop.cancelled() => Err(cancelled()) }; if let Err(e) = r { tokio::spawn(async move { m.end().await }); return Err(e) }
    let (w, v) = (win.to_string(), v.clone()); tokio::spawn(async move { let r = m.drive(app, &w, &v, &secret, true).await.err().unwrap_or_default(); m.end().await; over.send_replace(Some(if r == cancelled() { String::new() } else { r })) }); Ok(Route::System(Instant::now()))
}
impl Mgmt {
    /// Un comando alla volta, aspettando la risposta: su Windows due righe di fila a volte arrivano a OpenVPN come la prima ripetuta. Senza risposta si ripete una volta.
    async fn write(&mut self, c: String, again: bool) { let _ = self.k.write_all(format!("{c}\n").as_bytes()).await; self.turn = Some((c, again, Instant::now() + Duration::from_millis(1500))) }
    async fn next(&mut self) { if self.turn.is_none() && let Some(c) = self.line.pop_front() { self.write(c, true).await } }
    /// Lo sblocco è già in coda o in attesa di risposta. Un secondo farebbe danni: quando riceve un comando OpenVPN butta i messaggi non ancora spediti, e su Windows si perdeva la domanda della password.
    fn freeing(&self) -> bool { self.line.iter().chain(self.turn.iter().map(|t| &t.0)).any(|c| c == "hold release") }
    async fn say(&mut self, c: &str) { self.line.push_back(c.into()); self.next().await }
    async fn reply(&mut self, l: &str) { let Some((c, ..)) = &self.turn else { return }; let what = ["username", "password"].into_iter().find(|w| c.starts_with(&format!("{w} "))); if l.starts_with("SUCCESS:") && what.is_some_and(|w| !l.contains(&format!("{w} entered"))) { return } self.turn = None; self.next().await }
    async fn end(&mut self) { let _ = self.k.write_all(b"signal SIGTERM\n").await; let mut b = [0; 1024]; let closed = timeout(Duration::from_secs(3), async { while self.k.read(&mut b).await.unwrap_or(0) > 0 {} }).await.is_ok(); if !closed && let Some(p) = self.proc.pid { kill(p) } }
    /// Segue OpenVPN fino al collegamento (`up` = false) o fino alla fine (`up` = true).
    async fn drive(&mut self, app: &'static App, win: &str, v: &Value, secret: &str, up: bool) -> Result<(), String> {
        let patience = Duration::from_secs(45); let mut slow = Instant::now() + patience; let mut challenge: Option<(String, String, String)> = None; let alone = || tr!("si è chiusa da sola"); let denied = || tr!("utente o password errati");
        loop {
            let far = Instant::now() + Duration::from_secs(86400); let due = self.turn.as_ref().map_or(far, |t| t.2); let mut chunk = [0; 4096];
            let n = tokio::select! { n = self.k.read(&mut chunk) => n.unwrap_or(0), () = sleep_until(due) => { let (c, again, _) = self.turn.take().unwrap(); if again { self.write(c, false).await } else { self.next().await } continue } () = sleep_until(if up { far } else { slow }) => return Err(tr!("il server OpenVPN non risponde")), () = self.stop.cancelled() => return Err(cancelled()) };
            if n == 0 { let said = timeout(Duration::from_secs(1), self.proc.ended.wait_for(Option::is_some)).await.ok().and_then(|r| r.ok().and_then(|x| x.clone())).unwrap_or_default(); return Err([std::mem::take(&mut self.over), said].into_iter().find(|x| !x.is_empty()).unwrap_or_else(alone)) }
            self.buf.extend(&chunk[..n]); if self.buf.starts_with(b"ENTER PASSWORD:") {
                // Prima di dire qualunque cosa: dall'altra parte c'è davvero l'OpenVPN appena avviata?
                if !theirs(&self.k, &self.proc) { return Err(tr!("un altro programma di questo computer risponde al posto di OpenVPN: non ho mandato la password")) } self.buf.drain(..15); for c in [secret, "state on", "log on", "pid", "hold release"] { self.say(c).await } }
            while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let l = String::from_utf8_lossy(&self.buf.drain(..=i).collect::<Vec<_>>()).trim().to_string(); if l.starts_with("SUCCESS:") || l.starts_with("ERROR:") { self.reply(&l).await }
                if let Some(p) = l.strip_prefix("SUCCESS: pid=") { if let Ok(p) = p.trim().parse() { self._mark = Some(note(app, p)) } } else if l.starts_with(">HOLD:") { if !self.freeing() { self.say("hold release").await } } else if let Some(m) = l.strip_prefix(">LOG:") { trace::note("openvpn", m.splitn(3, ',').nth(2).unwrap_or("")) } else if let Some(m) = l.strip_prefix(">FATAL:") { return Err(m.chars().take(200).collect()) }
                else if let Some(p) = l.strip_prefix(">PASSWORD:") {
                    trace::note("openvpn", if p.starts_with("Need") { "chiede una password" } else { "password rifiutata" });
                    if p.starts_with("Verification Failed") { match crv(p) { Some(c) => { challenge = Some(c); continue } None => return Err(if p.contains("Private Key") { tr!("password della chiave errata") } else { denied() }) } }
                    // Mentre l'utente scrive non si conta il tempo.
                    if let Some(need) = Need::parse(p) { for c in answer(app, win, v, need, challenge.take()).await? { self.say(&c).await } slow = Instant::now() + patience }
                }
                else if let Some(t) = l.strip_prefix(">STATE:") {
                    trace::note("openvpn", &format!("stato {}", t.split_once(',').map_or(t, |x| x.1)));
                    let f: Vec<&str> = t.split(',').collect(); let (st, why) = (f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or("")); let auth = why.to_lowercase().contains("auth");
                    match st { "CONNECTED" if why == "ERROR" => return Err(tr!("collegata, ma il PC non ha accettato le rotte")), "CONNECTED" if !up => return Ok(()), "EXITING" if auth && self.over.is_empty() => self.over = denied(), "RECONNECTING" if auth && challenge.is_none() => return Err(denied()), _ => {} }
                }
            }
        }
    }
}
/// L'altro capo è l'OpenVPN avviata da noi? Su Linux gira come root (nelle prove, come questo utente); su Windows il servizio ne dice il numero.
#[cfg(target_os = "linux")]
fn theirs(k: &TcpStream, p: &Running) -> bool { let u = crate::peer::owner(k); if p.pid.is_some() { crate::peer::mine(k) } else { u == Some(0) } }
#[cfg(windows)]
fn theirs(k: &TcpStream, p: &Running) -> bool { p.pid.is_none_or(|n| crate::peer::process(k) == Some(n)) }
struct Need { what: String, login: bool, sc: Option<String> }
impl Need { fn parse(l: &str) -> Option<Self> { let (what, r) = l.strip_prefix("Need '")?.split_once("' ")?; let login = r.starts_with("username/password"); if !login && !r.starts_with("password") { return None } Some(Self { what: what.into(), login, sc: r.split_once(" SC:").and_then(|x| x.1.split_once(',')).map(|x| x.1.to_string()) }) } }
/// Seconda domanda del server (es. codice): (utente, stato, testo).
fn crv(l: &str) -> Option<(String, String, String)> { let mut p = l.split_once("CRV1:")?.1.splitn(4, ':'); let (_, state, user, text) = (p.next()?, p.next()?, p.next()?, p.next()?); Some((String::from_utf8(B64.decode(user).ok()?).ok()?, state.into(), text.trim_end_matches([']', '\'']).into())) }
async fn answer(app: &'static App, win: &str, v: &Value, n: Need, c: Option<(String, String, String)>) -> Result<Vec<String>, String> {
    let (name, w) = (s(v, "name"), quote(&n.what)?); let ask = |title: String, text: Option<String>, fields: Vec<(String, bool)>, ok: String| async move { app.ask(win, Q { title, text, fields, ok, danger: false }).await.map(|a| a.into_iter()).ok_or_else(cancelled) };
    if !n.login { let a = ask(tr!("VPN {0}: password della chiave", name), None, vec![(tr!("Password"), true)], tr!("Continua")).await?.next().unwrap_or_default(); return Ok(vec![format!("password {w} {}", quote(&a)?)]) }
    let pair = |u: &str, p: &str| -> Result<Vec<String>, String> { Ok(vec![format!("username {w} {}", quote(u)?), format!("password {w} {}", quote(p)?)]) };
    if let Some((user, state, text)) = c { let a = ask(format!("VPN {name}"), Some(text), vec![(tr!("Risposta"), false)], tr!("Continua")).await?.next().unwrap_or_default(); return pair(&user, &format!("CRV1::{state}::{a}")) }
    let (user, password) = (v["user"].as_str().filter(|x| !x.is_empty()), v["password"].as_str().filter(|x| !x.is_empty())); let mut f = vec![]; if user.is_none() { f.push((tr!("Utente"), false)) } if password.is_none() { f.push((tr!("Password"), true)) } if let Some(t) = &n.sc { f.push((t.clone(), false)) }
    let mut a = if f.is_empty() { vec![].into_iter() } else { ask(tr!("Accesso alla VPN {0}", name), None, f, tr!("Collegati")).await? }; let mut pick = |x: Option<&str>| x.map_or_else(|| a.next().unwrap_or_default(), String::from); let (u, p) = (pick(user), pick(password));
    let p = if n.sc.is_some() { format!("SCRV1:{}:{}", B64.encode(&p), B64.encode(pick(None))) } else { p }; pair(&u, &p)
}

/// Linux: OpenVPN chiede i permessi con la finestra di sistema (pkexec). Senza terminale non legge la password di gestione da stdin: passa da un file che sparisce appena è partito.
#[cfg(not(windows))]
async fn launch(_: &App, conf: &Path, args: Vec<String>, stdin: &str, direct: Option<String>) -> Result<Running, String> {
    let f = Temp(conf.with_extension("gestione")); crate::store::write_private(&f.0, stdin.as_bytes()).map_err(|e| e.to_string())?; let p = program().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut c = match &direct { Some(p) => Command::new(p), None => { let mut c = Command::new("pkexec"); c.arg(p); c } }; c.args(["--ignore-unknown-option", "ip-win32", "dhcp-renew", "dhcp-release", "register-dns", "block-outside-dns", "windows-driver"]).args(args.into_iter().map(|a| if a == "stdin" { f.0.to_string_lossy().into_owned() } else { a })).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut kid = c.spawn().map_err(|_| tr!("manca pkexec: serve per dare a OpenVPN i permessi di amministratore"))?; let (tx, ended) = watch::channel(None); let pid = direct.and(kid.id()); // con pkexec il processo è di root: si chiude con il comando di gestione, non da qui
    tokio::spawn(async move { let c = kid.wait().await.ok().and_then(|s| s.code()).unwrap_or(1); let _ = tx.send(Some(match c { 0 => String::new(), 126 => cancelled(), 127 => tr!("permesso di amministratore non concesso"), _ => tr!("OpenVPN si è fermato: controlla il profilo") })); }); Ok(Running { ended, pid, _files: Some(f) })
}
/// Il servizio avvia OpenVPN a nome dell'utente: con il livello che tokio usa di suo (solo identificazione) si ferma a "SetEntriesInAcl".
#[cfg(windows)] const SECURITY_IMPERSONATION: u32 = 0x0002_0000;
/// Windows: fa partire OpenVPN dal suo servizio. Plancia non ha bisogno dei diritti di amministratore.
#[cfg(windows)]
async fn launch(_: &App, conf: &Path, args: Vec<String>, stdin: &str, _: Option<String>) -> Result<Running, String> {
    let q = |a: &String| if a.chars().all(|c| c.is_ascii_alphanumeric() || "_.:\\-".contains(c)) { a.clone() } else { format!("\"{a}\"") }; let mut pipe = tokio::net::windows::named_pipe::ClientOptions::new().security_qos_flags(SECURITY_IMPERSONATION).open(r"\\.\pipe\openvpn\service").map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { tr!("il servizio \"OpenVPN Interactive Service\" non è attivo") } else { tr!("servizio OpenVPN: {0}", e) })?;
    let text = [conf.parent().unwrap().to_string_lossy().into_owned(), args.iter().map(q).collect::<Vec<_>>().join(" "), stdin.into()].join("\0") + "\0"; pipe.write_all(&text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()).await.map_err(|e| e.to_string())?;
    let mut b = vec![0; 8192]; let n = timeout(Duration::from_secs(15), pipe.read(&mut b)).await.map_err(|_| tr!("il servizio OpenVPN non risponde"))?.map_err(|e| e.to_string())?; let t = String::from_utf16_lossy(&b[..n].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).trim_end_matches('\0').to_string();
    let l: Vec<&str> = t.split('\n').collect(); let num = |i: usize| l.get(i).and_then(|x| u32::from_str_radix(x.trim().trim_start_matches("0x"), 16).ok());
    if num(0) != Some(0) { return Err(if t.contains("OpenVPN Administrators") || t.to_lowercase().contains("admin approval") { tr!("il tuo utente Windows non può usare profili suoi: aggiungilo al gruppo \"OpenVPN Administrators\", poi esci e rientra in Windows") } else { tr!("servizio OpenVPN: {0}", l[1..].join(" ")) }) }
    let (tx, ended) = watch::channel(None); tokio::spawn(async move { let mut b = [0; 1024]; let n = pipe.read(&mut b).await.unwrap_or(0); let _ = tx.send(Some(if n > 0 { tr!("OpenVPN si è fermato: controlla il profilo") } else { String::new() })); }); Ok(Running { ended, pid: num(1), _files: None })
}

#[cfg(test)]
mod tests { use super::*;
    #[test] fn spegnimento_dopo_la_quiete() {
        let slot = Arc::new(Slot::default()); let new = || Live { state: "accesa", message: None, uses: 0, turn: 3, system: false, slot: Some(slot.clone()) };
        // Usata e lasciata di nuovo prima dello scadere: conta il mezzo minuto dell'ultimo uso, non del primo.
        let mut l = new(); assert!(!rest(&mut l, &slot, 2) && l.slot.is_some()); l.uses = 1; assert!(!rest(&mut l, &slot, 3)); l.uses = 0; l.slot = Some(Arc::default()); assert!(!rest(&mut l, &slot, 3)); assert!(!slot.stop.is_cancelled());
        let mut l = new(); assert!(rest(&mut l, &slot, 3) && l.slot.is_none() && slot.stop.is_cancelled() && l.state == "spenta")
    }
    #[test] fn richieste() {
        let n = Need::parse("Need 'Auth' username/password SC:1,Codice, prego").unwrap(); assert_eq!((&*n.what, n.login, n.sc.as_deref()), ("Auth", true, Some("Codice, prego"))); let n = Need::parse("Need 'Private Key' password").unwrap(); assert!(!n.login && n.sc.is_none());
        assert_eq!(crv("Verification Failed: 'Auth' ['CRV1:R,E:abc:bWFyaW8=:Scrivi: il codice']"), Some(("mario".into(), "abc".into(), "Scrivi: il codice".into()))); assert_eq!(crv("Verification Failed: 'Auth'"), None); assert_eq!(quote("a\"\\").unwrap(), "\"a\\\"\\\\\""); assert!(quote("a\nb").is_err())
    }
}
