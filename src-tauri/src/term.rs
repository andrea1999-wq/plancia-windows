//! Open terminals: SSH and this PC's programs. The output arrives in small blocks and with a brake, so a fast log
//! doesn't fill the memory.
use crate::{
    ai,
    app::App,
    files::{Door, Remote, Sftp},
    ftp::Ftp,
    mirror::Mirror,
    s3::S3,
    ssh::{Link, s},
    tr,
    x11::{self, X11},
};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use russh::ChannelMsg;
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use tauri::ipc::InvokeResponseBody;
use tokio::{
    runtime::Handle,
    sync::{Notify, OnceCell, mpsc},
    time::{Instant, timeout, timeout_at},
};
use tokio_util::sync::CancellationToken;

pub enum Op {
    Write(Vec<u8>),
    Resize(u16, u16),
}
/// What is waiting to leave towards a terminal. A server that no longer reads must not fill the memory, and closing
/// must not queue behind what isn't leaving.
#[derive(Default)]
struct Line {
    q: Mutex<Waiting>,
    wake: Notify,
    stop: CancellationToken,
}
#[derive(Default)]
struct Waiting {
    text: VecDeque<Vec<u8>>,
    bytes: usize,
    /** Only the last size counts. */
    size: Option<(u16, u16)>,
}
const ROOM: usize = 8 << 20;
pub struct Queue(Arc<Line>);
pub struct Ops(Arc<Line>);
pub fn queue() -> (Queue, Ops) {
    let l = Arc::new(Line::default());
    (Queue(l.clone()), Ops(l))
}
impl Drop for Queue {
    fn drop(&mut self) {
        self.0.stop.cancel()
    }
}
impl Drop for Ops {
    fn drop(&mut self) {
        self.0.stop.cancel()
    }
}
impl Queue {
    /// False = there is no room. Pressed keys always get through: a Ctrl+C must be able to arrive.
    fn push(&self, o: Op) -> bool {
        if self.0.stop.is_cancelled() {
            return false;
        }
        let mut q = self.0.q.lock().unwrap();
        match o {
            Op::Write(d) => {
                if d.len() > 64 && q.bytes + d.len() > ROOM {
                    return false;
                }
                q.bytes += d.len();
                q.text.push_back(d)
            }
            Op::Resize(c, r) => q.size = Some((c, r)),
        }
        drop(q);
        self.0.wake.notify_one();
        true
    }
}
impl Ops {
    pub fn stop(&self) -> CancellationToken {
        self.0.stop.clone()
    }
    fn take(&self) -> Option<Op> {
        let mut q = self.0.q.lock().unwrap();
        if let Some((c, r)) = q.size.take() {
            return Some(Op::Resize(c, r));
        }
        let d = q.text.pop_front()?;
        q.bytes -= d.len();
        Some(Op::Write(d))
    }
    /// None = the tab is closing.
    pub async fn recv(&self) -> Option<Op> {
        loop {
            if self.0.stop.is_cancelled() {
                return None;
            }
            if let Some(o) = self.take() {
                return Some(o);
            }
            tokio::select! { () = self.0.wake.notified() => {} () = self.0.stop.cancelled() => return None }
        }
    }
}
/// An open tab. The mirror is there only for the sessions the AI may read.
pub struct Tab {
    pub id: String,
    pub name: String,
    pub host: String,
    pub kind: &'static str,
    pub alive: AtomicBool,
    pub ai: AtomicBool,
    /** Last time the AI used it. */
    pub used: AtomicI64,
    pub running: AtomicBool,
    pub mirror: Option<Mutex<Mirror>>,
    tx: Queue,
    pub link: Option<Arc<Link>>,
    pub files: OnceCell<Arc<dyn Remote>>,
    /** The saved session it was opened from, and what this tab has already tried to put in order on its server. */
    pub session: String,
    pub tidy: Mutex<HashSet<String>>,
    /** Inside tmux the screen belongs to tmux: Plancia can't see when a command ends. */
    pub tmux: bool,
    pub mons: crate::mon::Mons,
    pub unseen: Unseen,
}
impl Tab {
    pub fn new(id: String, name: &str, host: &str, kind: &'static str, tx: Queue) -> Self {
        Self {
            id,
            name: name.into(),
            host: host.into(),
            kind,
            alive: true.into(),
            ai: false.into(),
            used: 0.into(),
            running: false.into(),
            mirror: None,
            tx,
            link: None,
            files: OnceCell::new(),
            session: String::new(),
            tidy: Mutex::default(),
            tmux: false,
            mons: Default::default(),
            unseen: Unseen::default(),
        }
    }
    /// False = the tab is closed or already has too much text waiting.
    pub fn send(&self, o: Op) -> bool {
        if !self.alive.load(SeqCst) {
            return false;
        }
        if let (Op::Resize(c, r), Some(m)) = (&o, &self.mirror) {
            m.lock().unwrap().resize(*c, *r)
        }
        self.tx.push(o)
    }
    fn feed(&self, b: &[u8]) {
        if let Some(m) = &self.mirror {
            m.lock().unwrap().feed(b)
        }
    }
    /// The channel for the files is opened at the first request.
    pub async fn remote(&self) -> Result<Arc<dyn Remote>, String> {
        let off = || tr!("Sessione disconnessa");
        if !self.alive.load(SeqCst) {
            return Err(off());
        }
        self.files
            .get_or_try_init(|| async {
                let link = self.link.clone().ok_or_else(off)?;
                Ok::<_, String>(Arc::new(Sftp::open(Door::Ssh(link)).await?) as Arc<dyn Remote>)
            })
            .await
            .cloned()
    }
    pub async fn close(&self) {
        self.tx.0.stop.cancel();
        self.alive.store(false, SeqCst);
        if let Some(f) = self.files.get() {
            f.close().await
        }
        if let Some(l) = &self.link {
            l.close().await
        }
    }
}

/// Takes the complete UTF-8 text out of the buffer; a character split in half waits for the next block.
fn take(b: &mut Vec<u8>) -> String {
    let mut out = String::new();
    let mut i = 0;
    loop {
        match std::str::from_utf8(&b[i..]) {
            Ok(t) => {
                out.push_str(t);
                b.clear();
                return out;
            }
            Err(e) => {
                let n = i + e.valid_up_to();
                out.push_str(std::str::from_utf8(&b[i..n]).unwrap());
                match e.error_len() {
                    Some(k) => {
                        out.push('\u{fffd}');
                        i = n + k
                    }
                    None => {
                        b.drain(..n);
                        return out;
                    }
                }
            }
        }
    }
}
/// Text sent to the window and not drawn yet. A server that writes faster than the window can draw has to wait, instead
/// of filling the memory of the window.
#[derive(Default)]
pub struct Unseen {
    bytes: AtomicUsize,
    drawn: Notify,
}
impl Unseen {
    /// How much may be on its way.
    const ROOM: usize = 1 << 20;
    /// A minimised window hardly draws, but the program on the server must go on: after this wait the count starts again.
    const PATIENCE: Duration = Duration::from_millis(500);

    pub fn drawn(&self, bytes: usize) {
        let _ = self.bytes.try_update(SeqCst, SeqCst, |unseen| Some(unseen.saturating_sub(bytes)));
        self.drawn.notify_one();
    }

    async fn room(&self) {
        while self.bytes.load(SeqCst) > Self::ROOM {
            if timeout(Self::PATIENCE, self.drawn.notified()).await.is_err() {
                self.bytes.store(0, SeqCst);
            }
        }
    }
}

/// Carries the output of a terminal to the window, until it ends.
pub async fn pump(app: &App, tab: &Tab, mut output: mpsc::Receiver<Vec<u8>>) {
    /// What arrives within this time travels together.
    const GATHER: Duration = Duration::from_millis(6);
    const LARGEST: usize = 64 << 10;
    /// Up to here Tauri is faster with a line of text than with raw bytes.
    const SHORT: usize = 4 << 10;
    let screen = app.screens.lock().unwrap().remove(&tab.id);
    let mut pending = vec![];
    let mut sent = Instant::now() - GATHER;
    while let Some(chunk) = output.recv().await {
        pending.extend(chunk);
        // Text that comes alone, like the echo of a key, leaves at once: the wait is counted from the previous one.
        while pending.len() < LARGEST
            && let Ok(Some(chunk)) = timeout_at(sent + GATHER, output.recv()).await
        {
            pending.extend(chunk);
        }
        let text = take(&mut pending);
        if text.is_empty() {
            continue;
        }
        tab.feed(text.as_bytes());
        let Some(screen) = &screen else { continue };
        if text.len() < SHORT {
            let _ = screen.send(InvokeResponseBody::Json(json!(text).to_string()));
        } else {
            tab.unseen.bytes.fetch_add(text.len(), SeqCst);
            let _ = screen.send(InvokeResponseBody::Raw(text.into_bytes()));
            tab.unseen.room().await;
        }
        sent = Instant::now();
    }
}
pub fn add(app: &App, t: Tab) -> Arc<Tab> {
    let t = Arc::new(t);
    app.tabs.lock().unwrap().insert(t.id.clone(), t.clone());
    t
}
pub fn ended(app: &'static App, t: &Arc<Tab>, message: String) {
    if !t.alive.swap(false, SeqCst) || !app.tabs.lock().unwrap().get(&t.id).is_some_and(|x| Arc::ptr_eq(x, t)) {
        return;
    }
    t.tx.0.stop.cancel();
    t.ai.store(false, SeqCst);
    ai::drop_tab(app, &t.id);
    app.unhold_tab(&t.id);
    app.send("main", "closed", json!({ "id": t.id, "message": message }))
}

const TMUX: &str = include_str!("../../engine/data/tmux.sh");
/// The command that reopens this tab's tmux session. Without tmux on the server it says so and opens the normal
/// terminal.
fn tmux(id: &str) -> String {
    let name: String = id.chars().filter(char::is_ascii_alphanumeric).take(12).collect();
    format!(
        "sh -c '{}' plancia p{name} '{}'",
        TMUX.replace('\r', ""),
        tr!("tmux non è installato su questo server: se cade la linea il lavoro non si può riprendere")
            .replace('\'', "'\\''")
    )
}
/// `inside`: the command the terminal starts from and the name to show, for example the shell of a container on that
/// server.
pub async fn open_ssh(
    app: &'static App,
    id: String,
    session: &str,
    cols: u16,
    rows: u16,
    inside: Option<(&str, &str)>,
) -> Result<(), String> {
    let x = app.store.get_as(session, "session").ok_or_else(|| tr!("Sessione non trovata"))?;
    let link = Link::open(app, "main", x.clone(), None).await?;
    let err = |e: russh::Error| e.to_string();
    let ch = link.h.channel_open_session().await.map_err(err)?;
    let notice = |m: String| app.send("main", "notice", json!({ "message": m, "bad": true }));
    if x["x11"] == true && x11::available() {
        let d = X11::new(app, x["x11Clipboard"] == true)?;
        ch.request_x11(true, false, x11::NAME, d.cookie(), 0).await.map_err(err)?;
        *link.hooks.x11.lock().unwrap() = Some(d)
    }
    ch.request_pty(false, "xterm-256color", cols as u32, rows as u32, 0, 0, &[]).await.map_err(err)?;
    let keep = inside.is_none() && x["tmux"] == true;
    match inside {
        Some((run, _)) => ch.exec(false, run).await,
        None if keep => ch.exec(false, tmux(&id)).await,
        None => ch.request_shell(false).await,
    }
    .map_err(err)?;
    let (tx, ops) = queue();
    let (mut r, w) = ch.split();
    let user = s(&x, "user");
    let (refused, mut ask) = (
        tr!(
            "{0} non permette le finestre grafiche: serve X11Forwarding acceso e xauth installato sul server",
            s(&x, "name")
        ),
        x["x11"] == true,
    );
    let host = format!("{}@{}", if user.is_empty() { "?" } else { user }, s(&x, "host"));
    let (name, host) = match inside {
        Some((_, n)) => (n.to_string(), format!("{host} › {n}")),
        None => (s(&x, "name").into(), host),
    };
    let tab = add(
        app,
        Tab {
            mirror: Some(Mutex::new(Mirror::new(cols, rows))),
            link: Some(link.clone()),
            session: session.into(),
            tmux: keep,
            ..Tab::new(id, &name, &host, "ssh", tx)
        },
    );
    ai::opened(app, &tab);
    tokio::spawn(async move {
        let stop = ops.stop();
        while let Some(o) = ops.recv().await {
            let go = async {
                match o {
                    Op::Write(d) => w.data_bytes(d).await,
                    Op::Resize(c, r) => w.window_change(c as u32, r as u32, 0, 0).await,
                }
            };
            if tokio::select! { r = go => r.is_err(), () = stop.cancelled() => true } {
                break;
            }
        }
        let _ = timeout(Duration::from_secs(5), w.close()).await;
    });
    tokio::spawn(async move {
        let (out, rx) = mpsc::channel(64);
        let read = async move {
            let mut clean = false;
            while let Some(m) = r.wait().await {
                match m {
                    ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                        let _ = out.send(data.to_vec()).await;
                    }
                    ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } | ChannelMsg::Eof => clean = true,
                    ChannelMsg::Close => {
                        clean = true;
                        break;
                    }
                    // The server's first answer is about the graphical windows.
                    ChannelMsg::Success => ask = false,
                    ChannelMsg::Failure if ask => {
                        ask = false;
                        notice(refused.clone())
                    }
                    _ => {}
                }
            }
            clean
        };
        let (clean, ()) = tokio::join!(read, pump(app, &tab, rx));
        if let Some(x) = link.hooks.x11.lock().unwrap().take() {
            x.close()
        }
        ended(app, &tab, if clean { tr!("Sessione terminata") } else { tr!("Connessione interrotta") });
        link.close().await
    });
    Ok(())
}

/// A files-only tab: SFTP, FTP or S3. Here it connects at once, so an error shows on opening.
pub async fn open_files(app: &'static App, id: String, session: &str) -> Result<(), String> {
    let x = app.store.get_as(session, "session").ok_or_else(|| tr!("Sessione non trovata"))?;
    let mut link = None;
    let (kind, r): (&'static str, Arc<dyn Remote>) = match s(&x, "kind") {
        "ftp" => ("ftp", Arc::new(Ftp::open(app, &x).await?)),
        "s3" => ("s3", Arc::new(S3::open(app, &x).await?)),
        "sftp" => {
            let l = Link::open(app, "main", x.clone(), None).await?;
            link = Some(l.clone());
            ("sftp", Arc::new(Sftp::open(Door::Ssh(l)).await?))
        }
        _ => return Err(tr!("Sessione non trovata")),
    };
    let (tx, ops) = queue();
    let stop = ops.stop();
    let gone = link.as_ref().map(|l| l.gone.clone());
    let tab = add(
        app,
        Tab {
            link,
            files: OnceCell::from(r),
            session: session.into(),
            ..Tab::new(id, s(&x, "name"), s(&x, "host"), kind, tx)
        },
    );
    tokio::spawn(async move {
        let fell = async {
            match gone {
                Some(mut g) => {
                    let _ = g.changed().await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! { () = fell => {} () = stop.cancelled() => {} }
        drop(ops);
        ended(app, &tab, tr!("Connessione interrotta"))
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn open_pty(
    app: &'static App,
    id: String,
    name: &str,
    kind: &'static str,
    argv: &[String],
    cwd: &str,
    env: &[(&str, &str)],
    cols: u16,
    rows: u16,
    done: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let e = |e: anyhow::Error| e.to_string();
    let size = |cols, rows| PtySize { cols, rows, pixel_width: 0, pixel_height: 0 };
    let p = native_pty_system().openpty(size(cols, rows)).map_err(e)?;
    let mut c = CommandBuilder::new(&argv[0]);
    c.args(&argv[1..]);
    c.cwd(cwd);
    // The internal variables of Plancia and of the AppImage package aren't passed on to the programs it starts.
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k.starts_with("PLANCIA_") || k.starts_with("WEBKIT_") || k == "GDK_BACKEND" {
            c.env_remove(&*k)
        }
    }
    c.env("TERM", "xterm-256color");
    c.env("COLORTERM", "truecolor");
    for (k, v) in env {
        c.env(k, v)
    }
    let mut child = p.slave.spawn_command(c).map_err(e)?;
    drop(p.slave);
    let (mut r, mut w, mut kill) =
        (p.master.try_clone_reader().map_err(e)?, p.master.take_writer().map_err(e)?, child.clone_killer());
    let (tx, ops) = queue();
    let (stop, over) = (ops.stop(), ops.stop());
    let (out, rx) = mpsc::channel::<Vec<u8>>(64);
    let tab = add(app, Tab::new(id, name, &tr!("questo PC"), kind, tx));
    let master = Arc::new(Mutex::new(Some(p.master)));
    let (screen, rt) = (master.clone(), Handle::current());
    let gone = Arc::new(AtomicBool::new(false));
    let dead = gone.clone();
    std::thread::spawn(move || {
        while let Some(o) = rt.block_on(ops.recv()) {
            match o {
                Op::Write(d) => {
                    let _ = w.write_all(&d).and_then(|()| w.flush());
                }
                Op::Resize(c, r) => {
                    if let Some(m) = &*screen.lock().unwrap() {
                        let _ = m.resize(size(c, r));
                    }
                }
            }
        }
    });
    // Closing has a way of its own: a program that doesn't read holds up the write above, and it must be stopped all
    // the same.
    tokio::spawn(async move {
        stop.cancelled().await;
        let _ = tokio::task::spawn_blocking(move || {
            if !dead.load(SeqCst) {
                let _ = kill.kill();
            }
            let m = master.lock().unwrap().take();
            drop(m)
        })
        .await;
    });
    std::thread::spawn(move || {
        let mut b = [0; 16384];
        while let Ok(n) = r.read(&mut b) {
            if n == 0 || out.blocking_send(b[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let exit = tokio::task::spawn_blocking(move || {
        let c = child.wait().map_or(1, |s| s.exit_code());
        gone.store(true, SeqCst);
        over.cancel();
        c
    });
    tokio::spawn(async move {
        pump(app, &tab, rx).await;
        let c = exit.await.unwrap_or(1);
        done();
        ended(app, &tab, if c == 0 { tr!("Terminato") } else { tr!("Terminato (codice {0})", c) })
    });
    Ok(())
}
pub fn open_local(app: &'static App, id: String, cols: u16, rows: u16, what: &str) -> Result<(), String> {
    let v = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let winget = |p: &str| v(&["cmd.exe", "/d", "/c", "winget", "install", "--id", p, "--exact", "--source", "winget"]);
    let (name, argv) = match what {
        "vcxsrv" => {
            if !cfg!(windows) {
                return Err(tr!("VcXsrv serve solo su Windows"));
            }
            (tr!("Installazione VcXsrv"), winget("marha.VcXsrv"))
        }
        "openvpn" if cfg!(windows) => (tr!("Installazione OpenVPN"), winget("OpenVPNTechnologies.OpenVPN")),
        "openvpn" => (tr!("Installazione OpenVPN"), v(&["/bin/sh", "-c", &install("openvpn")?])),
        "mosh" if !cfg!(windows) => (tr!("Installazione {0}", "Mosh"), v(&["/bin/sh", "-c", &install("mosh")?])),
        "xephyr" if !cfg!(windows) => (
            tr!("Installazione {0}", "Xephyr"),
            v(&[
                "/bin/sh",
                "-c",
                &install(match () {
                    () if ai::find("apt").is_some() => "xserver-xephyr",
                    () if ai::find("pacman").is_some() => "xorg-server-xephyr",
                    () if ai::find("zypper").is_some() => "xorg-x11-server-extra",
                    () => "xorg-x11-server-Xephyr",
                })?,
            ]),
        ),
        _ => (tr!("Terminale locale"), s(&app.settings(), "shell").split_whitespace().map(String::from).collect()),
    };
    if argv.is_empty() {
        return Err(crate::app::invalid());
    }
    let setup = !what.is_empty();
    open_pty(app, id, &name, "local", &argv, &home(), &[], cols, rows, move || {
        if setup {
            app.push_soon()
        }
    })
}
/// Installation command with this distribution's package manager. It is shown before it runs.
pub fn install(pkg: &str) -> Result<String, String> {
    let how = [("apt", "apt install"), ("dnf", "dnf install"), ("zypper", "zypper install"), ("pacman", "pacman -S")]
        .into_iter()
        .find(|p| ai::find(p.0).is_some())
        .ok_or_else(|| tr!("Non so installare programmi su questa distribuzione: installa il pacchetto \"{0}\"", pkg))?
        .1;
    Ok(format!("echo '$ sudo {how} {pkg}'; exec sudo {how} {pkg}"))
}
pub fn home() -> String {
    std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(|_| ".".into())
}
pub fn arg(a: &[Value], i: usize) -> &str {
    a.get(i).and_then(Value::as_str).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn queue_with_a_ceiling() {
        let (q, ops) = queue();
        assert!(q.push(Op::Write(vec![1; ROOM])));
        assert!(!q.push(Op::Write(vec![2; 100])) && q.push(Op::Write(vec![3])), "i tasti passano sempre");
        assert!(q.push(Op::Resize(1, 1)) && q.push(Op::Resize(9, 8)));
        assert!(matches!(ops.recv().await, Some(Op::Resize(9, 8))));
        assert!(matches!(ops.recv().await, Some(Op::Write(d)) if d.len() == ROOM));
        assert!(q.push(Op::Write(vec![4; 100])));
        assert!(matches!(ops.recv().await, Some(Op::Write(d)) if d == [3]));
        // Closing goes ahead of what is waiting.
        ops.stop().cancel();
        assert!(ops.recv().await.is_none() && !q.push(Op::Write(vec![5])));
        let (q, ops) = queue();
        drop(q);
        assert!(ops.recv().await.is_none())
    }
    #[test]
    fn split_characters() {
        let mut b = "così €".as_bytes()[..8].to_vec();
        assert_eq!(take(&mut b), "così ");
        b.extend(&"€".as_bytes()[2..]);
        assert_eq!(take(&mut b), "€");
        assert!(b.is_empty());
        let mut c = vec![b'a', 0xff, b'b', 0xe2, 0x82];
        assert_eq!(take(&mut c), "a\u{fffd}b");
        assert_eq!(c, [0xe2, 0x82])
    }
}
