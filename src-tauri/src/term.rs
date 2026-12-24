//! Terminali aperti: SSH e programmi di questo PC. L'uscita arriva a piccoli blocchi e con freno, così un log veloce non riempie la memoria.
use crate::{ai, app::App, files::{Remote, Sftp}, ftp::Ftp, mirror::Mirror, s3::S3, ssh::{Link, s}, tr, x11::{self, X11}};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use russh::ChannelMsg;
use serde_json::{Value, json};
use std::{io::{Read, Write}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicI64, Ordering::SeqCst}}, time::Duration};
use tokio::sync::{OnceCell, mpsc};

pub enum Op { Write(Vec<u8>), Resize(u16, u16), Close }
/// Una scheda aperta. Lo specchio c'è solo per le sessioni che l'AI può leggere.
pub struct Tab { pub id: String, pub name: String, pub host: String, pub kind: &'static str, pub alive: AtomicBool, pub ai: AtomicBool, /** Ultima volta che l'AI l'ha usata. */ pub used: AtomicI64, pub running: AtomicBool, pub mirror: Option<Mutex<Mirror>>, tx: mpsc::UnboundedSender<Op>, pub link: Option<Arc<Link>>, pub files: OnceCell<Arc<dyn Remote>>, pub mons: crate::mon::Mons }
impl Tab {
    pub fn new(id: String, name: &str, host: &str, kind: &'static str, tx: mpsc::UnboundedSender<Op>) -> Self { Self { id, name: name.into(), host: host.into(), kind, alive: true.into(), ai: false.into(), used: 0.into(), running: false.into(), mirror: None, tx, link: None, files: OnceCell::new(), mons: Default::default() } }
    pub fn send(&self, o: Op) { if !self.alive.load(SeqCst) { return } if let (Op::Resize(c, r), Some(m)) = (&o, &self.mirror) { m.lock().unwrap().resize(*c, *r) } let _ = self.tx.send(o); }
    fn feed(&self, b: &[u8]) { if let Some(m) = &self.mirror { m.lock().unwrap().feed(b) } }
    /// Il canale dei file si apre alla prima richiesta.
    pub async fn remote(&self) -> Result<Arc<dyn Remote>, String> { let off = || tr!("Sessione disconnessa"); if !self.alive.load(SeqCst) { return Err(off()) } self.files.get_or_try_init(|| async { Ok::<_, String>(Arc::new(Sftp::open(self.link.clone().ok_or_else(off)?).await?) as Arc<dyn Remote>) }).await.cloned() }
    pub async fn close(&self) { self.send(Op::Close); self.alive.store(false, SeqCst); if let Some(f) = self.files.get() { f.close().await } if let Some(l) = &self.link { l.close().await } }
}

/// Toglie dal buffer il testo UTF-8 completo; un carattere spezzato a metà aspetta il blocco dopo.
fn take(b: &mut Vec<u8>) -> String {
    let mut out = String::new(); let mut i = 0;
    loop { match std::str::from_utf8(&b[i..]) {
        Ok(t) => { out.push_str(t); b.clear(); return out }
        Err(e) => { let n = i + e.valid_up_to(); out.push_str(std::str::from_utf8(&b[i..n]).unwrap()); match e.error_len() { Some(k) => { out.push('\u{fffd}'); i = n + k } None => { b.drain(..n); return out } } }
    } }
}
pub async fn pump(app: &App, tab: &Tab, mut rx: mpsc::Receiver<Vec<u8>>) {
    let mut b = vec![];
    while let Some(d) = rx.recv().await {
        b.extend(d); let end = tokio::time::Instant::now() + Duration::from_millis(6);
        while b.len() < 65536 && let Ok(Some(d)) = tokio::time::timeout_at(end, rx.recv()).await { b.extend(d) }
        let t = take(&mut b); if !t.is_empty() { tab.feed(t.as_bytes()); app.send("main", "data", json!({ "id": tab.id, "data": t })) }
    }
}
pub fn add(app: &App, t: Tab) -> Arc<Tab> { let t = Arc::new(t); app.tabs.lock().unwrap().insert(t.id.clone(), t.clone()); t }
pub fn ended(app: &'static App, t: &Arc<Tab>, message: String) {
    if !t.alive.swap(false, SeqCst) || !app.tabs.lock().unwrap().get(&t.id).is_some_and(|x| Arc::ptr_eq(x, t)) { return }
    t.ai.store(false, SeqCst); ai::drop_tab(app, &t.id); app.send("main", "closed", json!({ "id": t.id, "message": message }))
}

pub async fn open_ssh(app: &'static App, id: String, session: &str, cols: u16, rows: u16) -> Result<(), String> {
    let x = app.store.get_as(session, "session").ok_or_else(|| tr!("Sessione non trovata"))?; let link = Link::open(app, "main", x.clone(), None).await?; let err = |e: russh::Error| e.to_string();
    let ch = link.h.channel_open_session().await.map_err(err)?; let notice = |m: String| app.send("main", "notice", json!({ "message": m, "bad": true }));
    if x["x11"] == true && x11::available() { let d = X11::new(app, x["x11Clipboard"] == true); ch.request_x11(true, false, x11::NAME, d.cookie(), 0).await.map_err(err)?; *link.hooks.x11.lock().unwrap() = Some(d) }
    ch.request_pty(false, "xterm-256color", cols as u32, rows as u32, 0, 0, &[]).await.map_err(err)?; ch.request_shell(false).await.map_err(err)?;
    let (tx, mut ops) = mpsc::unbounded_channel(); let (mut r, w) = ch.split(); let user = s(&x, "user"); let (refused, mut ask) = (tr!("{0} non permette le finestre grafiche: serve X11Forwarding acceso e xauth installato sul server", s(&x, "name")), x["x11"] == true);
    let tab = add(app, Tab { mirror: Some(Mutex::new(Mirror::new(cols, rows))), link: Some(link.clone()), ..Tab::new(id, s(&x, "name"), &format!("{}@{}", if user.is_empty() { "?" } else { user }, s(&x, "host")), "ssh", tx) }); ai::opened(app, &tab);
    tokio::spawn(async move { while let Some(o) = ops.recv().await { if match o { Op::Write(d) => w.data_bytes(d).await, Op::Resize(c, r) => w.window_change(c as u32, r as u32, 0, 0).await, Op::Close => Err(russh::Error::Disconnect) }.is_err() { break } } let _ = w.close().await; });
    tokio::spawn(async move {
        let (out, rx) = mpsc::channel(64);
        let read = async move { let mut clean = false; while let Some(m) = r.wait().await { match m {
            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => { let _ = out.send(data.to_vec()).await; } ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } | ChannelMsg::Eof => clean = true, ChannelMsg::Close => { clean = true; break }
            // La prima risposta del server riguarda le finestre grafiche.
            ChannelMsg::Success => ask = false, ChannelMsg::Failure if ask => { ask = false; notice(refused.clone()) } _ => {}
        } } clean };
        let (clean, ()) = tokio::join!(read, pump(app, &tab, rx)); if let Some(x) = link.hooks.x11.lock().unwrap().take() { x.close() }
        ended(app, &tab, if clean { tr!("Sessione terminata") } else { tr!("Connessione interrotta") }); link.close().await
    });
    Ok(())
}

/// Scheda di soli file: SFTP, FTP o S3. Qui si collega subito, così un errore si vede all'apertura.
pub async fn open_files(app: &'static App, id: String, session: &str) -> Result<(), String> {
    let x = app.store.get_as(session, "session").ok_or_else(|| tr!("Sessione non trovata"))?; let mut link = None;
    let (kind, r): (&'static str, Arc<dyn Remote>) = match s(&x, "kind") { "ftp" => ("ftp", Arc::new(Ftp::open(app, &x).await?)), "s3" => ("s3", Arc::new(S3::open(app, &x).await?)), "sftp" => { let l = Link::open(app, "main", x.clone(), None).await?; link = Some(l.clone()); ("sftp", Arc::new(Sftp::open(l).await?)) } _ => return Err(tr!("Sessione non trovata")) };
    let (tx, mut ops) = mpsc::unbounded_channel(); let gone = link.as_ref().map(|l| l.gone.clone()); let tab = add(app, Tab { link, files: OnceCell::from(r), ..Tab::new(id, s(&x, "name"), s(&x, "host"), kind, tx) });
    tokio::spawn(async move { let fell = async { match gone { Some(mut g) => { let _ = g.changed().await; } None => std::future::pending().await } }; tokio::select! { () = fell => {} () = async { while let Some(o) = ops.recv().await { if matches!(o, Op::Close) { return } } } => {} } ended(app, &tab, tr!("Connessione interrotta")) }); Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn open_pty(app: &'static App, id: String, name: &str, kind: &'static str, argv: &[String], cwd: &str, env: &[(&str, &str)], cols: u16, rows: u16, done: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let e = |e: anyhow::Error| e.to_string(); let size = |cols, rows| PtySize { cols, rows, pixel_width: 0, pixel_height: 0 };
    let p = native_pty_system().openpty(size(cols, rows)).map_err(e)?; let mut c = CommandBuilder::new(&argv[0]); c.args(&argv[1..]); c.cwd(cwd);
    // Le variabili interne di Plancia e del pacchetto AppImage non passano ai programmi avviati.
    for (k, _) in std::env::vars_os() { let k = k.to_string_lossy(); if k.starts_with("PLANCIA_") || k.starts_with("WEBKIT_") || k == "GDK_BACKEND" { c.env_remove(&*k) } }
    c.env("TERM", "xterm-256color"); c.env("COLORTERM", "truecolor"); for (k, v) in env { c.env(k, v) }
    let mut child = p.slave.spawn_command(c).map_err(e)?; drop(p.slave); let (mut r, mut w, mut kill) = (p.master.try_clone_reader().map_err(e)?, p.master.take_writer().map_err(e)?, child.clone_killer());
    let (tx, mut ops) = mpsc::unbounded_channel(); let (out, rx) = mpsc::channel::<Vec<u8>>(64); let tab = add(app, Tab::new(id, name, &tr!("questo PC"), kind, tx.clone())); let master = p.master;
    std::thread::spawn(move || { while let Some(o) = ops.blocking_recv() { match o { Op::Write(d) => { let _ = w.write_all(&d).and_then(|()| w.flush()); } Op::Resize(c, r) => { let _ = master.resize(size(c, r)); } Op::Close => { let _ = kill.kill(); break } } } }); // chiude anche il terminale
    std::thread::spawn(move || { let mut b = [0; 16384]; while let Ok(n) = r.read(&mut b) { if n == 0 || out.blocking_send(b[..n].to_vec()).is_err() { break } } });
    let exit = tokio::task::spawn_blocking(move || { let c = child.wait().map_or(1, |s| s.exit_code()); let _ = tx.send(Op::Close); c });
    tokio::spawn(async move { pump(app, &tab, rx).await; let c = exit.await.unwrap_or(1); done(); ended(app, &tab, if c == 0 { tr!("Terminato") } else { tr!("Terminato (codice {0})", c) }) });
    Ok(())
}
pub fn open_local(app: &'static App, id: String, cols: u16, rows: u16, what: &str) -> Result<(), String> {
    let v = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>(); let winget = |p: &str| v(&["cmd.exe", "/d", "/c", "winget", "install", "--id", p, "--exact", "--source", "winget"]);
    let (name, argv) = match what {
        "vcxsrv" => { if !cfg!(windows) { return Err(tr!("VcXsrv serve solo su Windows")) } (tr!("Installazione VcXsrv"), winget("marha.VcXsrv")) }
        "openvpn" if cfg!(windows) => (tr!("Installazione OpenVPN"), winget("OpenVPNTechnologies.OpenVPN")), "openvpn" => (tr!("Installazione OpenVPN"), v(&["/bin/sh", "-c", &install("openvpn")?])),
        "mosh" if !cfg!(windows) => (tr!("Installazione {0}", "Mosh"), v(&["/bin/sh", "-c", &install("mosh")?])), "xephyr" if !cfg!(windows) => (tr!("Installazione {0}", "Xephyr"), v(&["/bin/sh", "-c", &install(match () { () if ai::find("apt").is_some() => "xserver-xephyr", () if ai::find("pacman").is_some() => "xorg-server-xephyr", () if ai::find("zypper").is_some() => "xorg-x11-server-extra", () => "xorg-x11-server-Xephyr" })?])),
        _ => (tr!("Terminale locale"), s(&app.settings(), "shell").split_whitespace().map(String::from).collect())
    };
    if argv.is_empty() { return Err(crate::app::invalid()) } let setup = !what.is_empty(); open_pty(app, id, &name, "local", &argv, &home(), &[], cols, rows, move || if setup { app.push_soon() })
}
/// Comando di installazione con il gestore dei pacchetti di questa distribuzione. Si vede prima di partire.
pub fn install(pkg: &str) -> Result<String, String> { let how = [("apt", "apt install"), ("dnf", "dnf install"), ("zypper", "zypper install"), ("pacman", "pacman -S")].into_iter().find(|p| ai::find(p.0).is_some()).ok_or_else(|| tr!("Non so installare programmi su questa distribuzione: installa il pacchetto \"{0}\"", pkg))?.1; Ok(format!("echo '$ sudo {how} {pkg}'; exec sudo {how} {pkg}")) }
pub fn home() -> String { std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(|_| ".".into()) }
pub fn arg(a: &[Value], i: usize) -> &str { a.get(i).and_then(Value::as_str).unwrap_or("") }

#[cfg(test)]
mod tests { use super::take;
    #[test] fn caratteri_spezzati() { let mut b = "così €".as_bytes()[..8].to_vec(); assert_eq!(take(&mut b), "così "); b.extend(&"€".as_bytes()[2..]); assert_eq!(take(&mut b), "€"); assert!(b.is_empty()); let mut c = vec![b'a', 0xff, b'b', 0xe2, 0x82]; assert_eq!(take(&mut c), "a\u{fffd}b"); assert_eq!(c, [0xe2, 0x82]) }
}
