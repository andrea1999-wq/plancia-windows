//! Another Plancia of this user, with another vault. What was copied there can be pasted here: the one in which it is pasted
//! asks the user and fetches it. The two talk directly, without a port and without a file, and only programs of the same user
//! on this PC can connect. The other one says what it has only to whoever knows what is in the clipboard, and never where
//! it is.
use crate::{
    app::{App, heavy},
    files::{Dst, Entry, Remote, base},
    listed::{Line, Listed, Supplier},
    pending::digest,
    ssh::Boxed,
    tr,
    transfer::{Item, Job, Window, chosen, readable, walk},
    vault, vaults,
};
use async_trait::async_trait;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};
use tokio_util::sync::{CancellationToken, DropGuard};

type E<T> = Result<T, String>;

/// Two versions that don't know each other don't talk.
const VERSION: u32 = 1;
/// Whoever is waiting for his server says so this often, and after this long without a word he is given up.
const BEAT: Duration = Duration::from_secs(15);
const SILENCE: Duration = Duration::from_secs(60);
/// A list of a hundred thousand files has ten megabytes.
const LONGEST: u32 = 64 << 20;
const PIECE: usize = 256 << 10;

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
enum Ask {
    /// Is this what was copied last? The text is never sent, only its digest.
    Look { version: u32, text: String },
    /// The user agrees: the list, please.
    Take { text: String },
    /// On a connection of its own: whoever gives up only has to close it.
    File { pass: String, n: usize },
}
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Say {
    /// Something else was copied, or nothing.
    Nothing,
    /// What was copied there is forgotten when it is locked.
    Locked,
    Version(u32),
    Held {
        items: usize,
        /// Milliseconds.
        age: u64,
    },
    Goods {
        pass: String,
        lines: Vec<Line>,
        failed: Vec<(String, String)>,
    },
    Alive,
    /// All of the file, this many bytes.
    End(u64),
    Bad(String),
}

// ---------- what goes over the line ----------
async fn send(io: &mut Boxed, kind: u8, b: &[u8]) -> std::io::Result<()> {
    let mut head = [kind; 5];
    head[1..].copy_from_slice(&(b.len() as u32).to_le_bytes());
    io.write_all(&head).await?;
    io.write_all(b).await?;
    io.flush().await
}
async fn say<T: Serialize>(io: &mut Boxed, x: &T) -> E<()> {
    send(io, b'j', &serde_json::to_vec(x).map_err(|e| e.to_string())?).await.map_err(|_| gone())
}
/// The kind and the content. An end of the connection is never the end of something.
async fn hear(io: &mut Boxed) -> E<(u8, Vec<u8>)> {
    let read = async {
        let mut head = [0; 5];
        io.read_exact(&mut head).await?;
        let n = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
        if n > LONGEST {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        // Not all at once: who says that much may never send it.
        let mut b = vec![];
        (&mut *io).take(n.into()).read_to_end(&mut b).await?;
        if b.len() == n as usize {
            Ok::<_, std::io::Error>((head[0], b))
        } else {
            Err(std::io::ErrorKind::UnexpectedEof.into())
        }
    };
    timeout(SILENCE, read).await.map_err(|_| silent())?.map_err(|_| gone())
}
async fn answer(io: &mut Boxed) -> E<Say> {
    loop {
        match hear(io).await? {
            (b'j', b) => match serde_json::from_slice(&b).map_err(|_| gone())? {
                Say::Alive => {}
                x => return Ok(x),
            },
            _ => return Err(gone()),
        }
    }
}
fn gone() -> String {
    tr!("L'altro archivio non è più aperto")
}
fn silent() -> String {
    tr!("L'altro archivio non risponde")
}

// ---------- the one in which it was copied ----------
/// What was given to somebody, as long as he is there.
struct Goods {
    from: Arc<dyn Remote>,
    /// By line. Where it really is stays here.
    files: Vec<(String, Entry)>,
    lines: Vec<Line>,
    failed: Vec<(String, String)>,
    /// The tab it was copied from is closing.
    stop: CancellationToken,
    /// It counts among the operations under way: whoever closes the window is warned.
    #[allow(dead_code)]
    turn: Box<dyn std::any::Any + Send + Sync>,
}
#[async_trait]
trait Shop: Send + Sync + 'static {
    async fn look(&self, text: &str) -> Say;
    async fn goods(&self, text: &str) -> E<Goods>;
}
#[derive(Default)]
struct Given(Mutex<HashMap<String, Arc<Goods>>>);
/// It is taken back as soon as the connection on which it was given ends.
struct Pass<'a>(&'a Given, String);
impl Drop for Pass<'_> {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().remove(&self.1);
    }
}

async fn serve(shop: Arc<dyn Shop>, given: Arc<Given>, mut io: Boxed) -> E<()> {
    loop {
        let (b'j', b) = hear(&mut io).await? else { return Err(gone()) };
        let Ok(ask) = serde_json::from_slice(&b) else { return say(&mut io, &Say::Version(VERSION)).await };
        match ask {
            Ask::Look { version, .. } if version != VERSION => say(&mut io, &Say::Version(VERSION)).await?,
            Ask::Look { text, .. } => say(&mut io, &shop.look(&text).await).await?,
            Ask::File { pass, n } => {
                let goods = given.0.lock().unwrap().get(&pass).cloned();
                return match goods.as_ref().and_then(|g| Some((g, g.files.get(n)?))) {
                    Some((g, (path, e))) if !e.dir => hand(&mut io, g, path, e).await,
                    _ => say(&mut io, &Say::Bad(gone())).await,
                };
            }
            Ask::Take { text } => {
                // Listing a large tree takes time.
                let goods = match beating(&mut io, shop.goods(&text)).await? {
                    Ok(g) => g,
                    Err(e) => return say(&mut io, &Say::Bad(e)).await,
                };
                let (pass, stop) = (vault::hex::<16>()?, goods.stop.clone());
                let (lines, failed) = (goods.lines.clone(), goods.failed.clone());
                given.0.lock().unwrap().insert(pass.clone(), Arc::new(goods));
                let _back = Pass(&given, pass.clone());
                say(&mut io, &Say::Goods { pass, lines, failed }).await?;
                // Nothing more is said here. Both can see that the other one is still there.
                loop {
                    let mut b = [0];
                    tokio::select! {
                        _ = io.read(&mut b) => return Ok(()),
                        () = stop.cancelled() => return Ok(()),
                        () = tokio::time::sleep(BEAT) => say(&mut io, &Say::Alive).await?,
                    }
                }
            }
        }
    }
}
/// Waits for it, and says now and then that it is still waiting.
async fn beating<T>(io: &mut Boxed, work: impl Future<Output = T>) -> E<T> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            r = &mut work => return Ok(r),
            () = tokio::time::sleep(BEAT) => say(io, &Say::Alive).await?,
        }
    }
}
async fn hand(io: &mut Boxed, g: &Goods, path: &str, e: &Entry) -> E<()> {
    let (mut w, mut r) = tokio::io::duplex(PIECE);
    let get = async move {
        let done = g.from.get(path, Some(e), &mut w).await;
        drop(w);
        done
    };
    let pass = async {
        let (mut b, mut n) = (vec![0; PIECE], 0);
        loop {
            match timeout(BEAT, r.read(&mut b)).await {
                Err(_) => say(io, &Say::Alive).await?,
                Ok(Ok(0)) => return Ok(n),
                Ok(Ok(k)) => {
                    n += k as u64;
                    timeout(SILENCE, send(io, b'd', &b[..k])).await.map_err(|_| silent())?.map_err(|_| gone())?
                }
                Ok(Err(e)) => return Err(e.to_string()),
            }
        }
    };
    // If the other one has gone there is no point in going on reading.
    let both = async { tokio::try_join!(async { Ok(get.await) }, pass) };
    let (done, n) = tokio::select! { r = both => r?, () = g.stop.cancelled() => (Err(gone()), 0) };
    say(io, &done.map_or_else(Say::Bad, |()| Say::End(n))).await
}

// ---------- the one in which it is pasted ----------
/// How to reach another vault. A connection of its own for each thing.
type Door = Arc<dyn Fn() -> BoxFuture<'static, E<Boxed>> + Send + Sync>;
/// What another vault has.
pub struct Offer {
    pub vault: Value,
    pub say: Say,
    text: String,
    door: Door,
}
impl Offer {
    async fn of(vault: Value, door: Door, text: &str) -> E<Self> {
        let mut io = door().await?;
        say(&mut io, &Ask::Look { version: VERSION, text: text.into() }).await?;
        Ok(Self { vault, say: answer(&mut io).await?, text: text.into(), door })
    }
    pub fn name(&self) -> &str {
        self.vault["name"].as_str().unwrap_or("")
    }
    /// The user has agreed. What comes back can be copied from like a server; the last part is what couldn't be read there.
    pub async fn take(self) -> E<(Listed, Vec<Item>, Vec<(String, String)>)> {
        let mut io = (self.door)().await?;
        say(&mut io, &Ask::Take { text: self.text }).await?;
        let (pass, lines, mut failed) = match answer(&mut io).await? {
            Say::Goods { pass, lines, failed } => (pass, lines, failed),
            Say::Bad(e) => return Err(e),
            _ => return Err(gone()),
        };
        // This connection lasts as long as the files are needed: both see from it that the other one is there.
        let (over, kept) = (Arc::new(AtomicBool::new(false)), CancellationToken::new());
        let (ended, dropped) = (over.clone(), kept.clone());
        tokio::spawn(async move {
            let end = async { while hear(&mut io).await.is_ok() {} };
            tokio::select! { () = end => {}, () = dropped.cancelled() => {} }
            ended.store(true, SeqCst)
        });
        let fetch = Fetch { door: self.door, pass, over, _kept: kept.drop_guard() };
        let (l, items, bad) = Listed::new(&lines, fetch);
        failed.extend(bad);
        Ok((l, items, failed))
    }
}
struct Fetch {
    door: Door,
    pass: String,
    over: Arc<AtomicBool>,
    _kept: DropGuard,
}
#[async_trait]
impl Supplier for Fetch {
    async fn hand(&self, n: usize, to: Dst<'_>) -> E<()> {
        let mut io = (self.door)().await?;
        say(&mut io, &Ask::File { pass: self.pass.clone(), n }).await?;
        let mut got = 0;
        loop {
            match hear(&mut io).await? {
                (b'd', b) => {
                    got += b.len() as u64;
                    to.write_all(&b).await.map_err(crate::files::written)?
                }
                (b'j', b) => match serde_json::from_slice(&b).map_err(|_| gone())? {
                    Say::Alive => {}
                    Say::End(n) if n == got => return to.flush().await.map_err(crate::files::written),
                    Say::Bad(e) => return Err(e),
                    _ => return Err(gone()),
                },
                _ => return Err(gone()),
            }
        }
    }
    async fn there(&self) -> bool {
        !self.over.load(SeqCst)
    }
}

// ---------- this program ----------
/// What was copied in this window.
struct Here(&'static App);
/// As it is compared: the clipboard of Windows has its own line ends.
pub fn mark(text: &str) -> String {
    digest(text.replace("\r\n", "\n").as_bytes())
}
#[async_trait]
impl Shop for Here {
    async fn look(&self, text: &str) -> Say {
        let held = self.0.held.lock().unwrap();
        match held.as_ref().filter(|h| h.text.as_deref().is_some_and(|t| mark(t) == text)) {
            Some(h) => Say::Held { items: h.items.len(), age: h.at.elapsed().as_millis() as u64 },
            None if self.0.store.status() != "aperto" => Say::Locked,
            None => Say::Nothing,
        }
    }
    async fn goods(&self, text: &str) -> E<Goods> {
        let app = self.0;
        let held = app.held.lock().unwrap().clone();
        let held = held.filter(|h| h.text.as_deref().is_some_and(|t| mark(t) == text)).ok_or_else(gone)?;
        let now = match crate::commands::tab(&held.tab) {
            Some(t) => t.remote().await.ok(),
            None => None,
        };
        // As when it is pasted here: the tab may have connected again, and the same path would be on another server.
        if !now.is_some_and(|r| Arc::ptr_eq(&r, &held.from)) {
            return Err(tr!("La sessione da cui hai copiato non è più aperta: copia di nuovo"));
        }
        let (turn, front) = (app.jobs.start(&[&held.tab]), Window { app, tab: held.tab.clone() });
        let job = turn.job(&front);
        let stop = job.stop.clone();
        let (files, lines, failed) = listed(&job, &held.from, &held.items).await?;
        Ok(Goods { from: held.from, files, lines, failed, stop, turn: Box::new(turn) })
    }
}
type Lines = (Vec<(String, Entry)>, Vec<Line>, Vec<(String, String)>);
/// Everything that was chosen, as a list. The reasons go out with names and without paths.
async fn listed(job: &Job<'_>, r: &Arc<dyn Remote>, items: &[Item]) -> E<Lines> {
    let mut skipped = vec![];
    let tops = chosen(job, &**r, items, &mut skipped).await?;
    let (folders, leaves) = readable(walk(&**r, job, tops).await?, &mut skipped);
    let (mut files, mut lines) = (vec![], vec![]);
    for n in folders.into_iter().chain(leaves) {
        job.check()?;
        // The list gives the length of the link and not of the file.
        let size = if n.e.link { r.size(&n.from).await?.unwrap_or(0) } else { n.e.size };
        lines.push(Line { path: n.rel, dir: n.e.dir, size, mtime: n.e.mtime, mode: n.e.mode });
        files.push((n.from, n.e))
    }
    let named = |(path, why): (String, String)| (base(&path).to_string(), why);
    Ok((files, lines, skipped.into_iter().map(named).collect()))
}
/// What the other open vaults say about what is in the clipboard.
pub async fn look(app: &'static App, text: &str) -> Vec<Offer> {
    let text = mark(text);
    // A vault may have been opened a moment ago.
    let others = heavy(move || {
        vaults::also_open(app);
        vaults::list(app)
    })
    .await;
    let ask = others.into_iter().filter(|v| v["open"] == true && v["me"] != true).map(|v| {
        let (at, text) =
            (address(app.places.program_dir(), vaults::outside(v["id"].as_str().unwrap_or(""))), text.clone());
        let door: Door = Arc::new(move || {
            let at = at.clone();
            Box::pin(async move { connect(&at?).await })
        });
        async move { timeout(Duration::from_secs(3), Offer::of(v, door, &text)).await.ok()?.ok() }
    });
    futures_util::future::join_all(ask).await.into_iter().flatten().collect()
}
/// From now on the other vaults of this user can ask. Where that isn't possible they only say that nothing is there.
pub fn begin(app: &'static App) {
    tauri::async_runtime::spawn(async move {
        let listened = async {
            let at = address(app.places.program_dir(), vaults::outside(app.places.id()))?;
            listen(&at, Arc::new(Here(app))).await
        };
        if let Err(e) = listened.await {
            eprintln!("vicini: {e}")
        }
    });
}
/// The same for everybody who uses this folder, and only for this user: the names of these things count for the whole PC.
fn address(program: &Path, vault: &str) -> E<String> {
    let place = digest(program.to_string_lossy().as_bytes());
    Ok(format!("it.plancia.app-{}-{}-{vault}", system::user()?, &place[..16]))
}
async fn listen(at: &str, shop: Arc<dyn Shop>) -> E<()> {
    let (mut door, given) = (system::Entrance::new(at)?, Arc::new(Given::default()));
    loop {
        // One that isn't ours has been refused.
        if let Some(io) = door.next().await? {
            tokio::spawn(serve(shop.clone(), given.clone(), io));
        }
    }
}
async fn connect(at: &str) -> E<Boxed> {
    system::connect(at).await
}

/// A name without a file, that the system forgets with the program. It counts for the whole PC, so each looks at who the
/// other one is.
#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use std::os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener as Listener, UnixStream as Stream},
    };
    use tokio::net::{UnixListener, UnixStream};

    fn no(e: std::io::Error) -> String {
        e.to_string()
    }
    pub fn user() -> E<String> {
        // SAFETY: asks the system for a number and can't fail.
        Ok(unsafe { libc::getuid() }.to_string())
    }
    /// The same user, and not shut up somewhere: a program in a container or a sandbox must not reach out of it like this.
    fn ours(s: &UnixStream) -> bool {
        let Ok(c) = s.peer_cred() else { return false };
        let same = |what: &str| {
            let of = |who: &str| std::fs::read_link(format!("/proc/{who}/ns/{what}")).ok();
            let theirs = c.pid().and_then(|p| of(&p.to_string()));
            theirs.is_some() && theirs == of("self")
        };
        // SAFETY: as above.
        c.uid() == unsafe { libc::getuid() } && same("mnt") && same("user")
    }
    pub struct Entrance(UnixListener);
    impl Entrance {
        pub fn new(at: &str) -> E<Self> {
            let l = Listener::bind_addr(&SocketAddr::from_abstract_name(at).map_err(no)?).map_err(no)?;
            l.set_nonblocking(true).map_err(no)?;
            Ok(Self(UnixListener::from_std(l).map_err(no)?))
        }
        pub async fn next(&mut self) -> E<Option<Boxed>> {
            let (s, _) = self.0.accept().await.map_err(no)?;
            Ok(if ours(&s) { Some(Box::new(s)) } else { None })
        }
    }
    pub async fn connect(at: &str) -> E<Boxed> {
        let at = SocketAddr::from_abstract_name(at).map_err(no)?;
        let s = heavy(move || Stream::connect_addr(&at)).await.map_err(|_| gone())?;
        s.set_nonblocking(true).map_err(no)?;
        let s = UnixStream::from_std(s).map_err(no)?;
        if ours(&s) { Ok(Box::new(s)) } else { Err(gone()) }
    }
}
/// A pipe that only this user may open, and not from another PC. Whoever connects looks at whose it is before saying
/// anything: somebody else could have taken the name first.
#[cfg(windows)]
mod system {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use windows::{
        Win32::{
            Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree},
            Security::{
                Authorization::{
                    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
                    SDDL_REVISION_1, SE_KERNEL_OBJECT,
                },
                GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
                TOKEN_QUERY, TOKEN_USER, TokenUser,
            },
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        },
        core::{HSTRING, PWSTR},
    };

    fn text(sid: PSID) -> Option<String> {
        let mut t = PWSTR::null();
        // SAFETY: a valid SID; what the system allocates is read once and freed.
        unsafe {
            ConvertSidToStringSidW(sid, &mut t).ok()?;
            let s = t.to_string().ok();
            LocalFree(Some(HLOCAL(t.0.cast())));
            s
        }
    }
    pub fn user() -> E<String> {
        // Aligned for the structure at its beginning.
        let (mut token, mut b, mut n) = (HANDLE::default(), [0u64; 32], 0);
        // SAFETY: the buffer is longer than any SID, and the token is closed again.
        let sid = unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(|e| e.to_string())?;
            let size = std::mem::size_of_val(&b) as u32;
            let r = GetTokenInformation(token, TokenUser, Some(b.as_mut_ptr().cast()), size, &mut n);
            let _ = CloseHandle(token);
            r.map_err(|e| e.to_string())?;
            text((*b.as_ptr().cast::<TOKEN_USER>()).User.Sid)
        };
        sid.ok_or_else(|| "SID".into())
    }
    fn path(at: &str) -> String {
        format!(r"\\.\pipe\{at}")
    }
    fn open(at: &str, first: bool) -> E<NamedPipeServer> {
        let me = user()?;
        // Owner: this user, also for a program started as administrator. Access: nobody else.
        let rule = HSTRING::from(format!("O:{me}D:P(A;;GA;;;{me})"));
        let mut d = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the description outlives the creation of the pipe, and is freed after it.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&rule, SDDL_REVISION_1, &mut d, None)
                .map_err(|e| e.to_string())?;
            let mut a = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: d.0,
                bInheritHandle: false.into(),
            };
            let mut o = ServerOptions::new();
            o.first_pipe_instance(first).reject_remote_clients(true);
            let p = o.create_with_security_attributes_raw(path(at), (&raw mut a).cast());
            LocalFree(Some(HLOCAL(d.0)));
            p.map_err(|e| e.to_string())
        }
    }
    pub struct Entrance(String, NamedPipeServer);
    impl Entrance {
        pub fn new(at: &str) -> E<Self> {
            Ok(Self(at.into(), open(at, true)?))
        }
        pub async fn next(&mut self) -> E<Option<Boxed>> {
            let came = self.1.connect().await;
            // The next one waits already before this one is served.
            let p = std::mem::replace(&mut self.1, open(&self.0, false)?);
            Ok(if came.is_ok() { Some(Box::new(p)) } else { None })
        }
    }
    fn owner(h: HANDLE) -> Option<String> {
        let (mut sid, mut d) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
        // SAFETY: the SID is inside the description, which is freed after it has been read.
        unsafe {
            let all = (Some(&raw mut sid), Some(&raw mut d));
            GetSecurityInfo(h, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, all.0, None, None, None, all.1)
                .ok()
                .ok()?;
            let t = text(sid);
            LocalFree(Some(HLOCAL(d.0)));
            t
        }
    }
    pub async fn connect(at: &str) -> E<Boxed> {
        for _ in 0..40 {
            match ClientOptions::new().open(path(at)) {
                Ok(p) if owner(HANDLE(p.as_raw_handle())) == user().ok() => return Ok(Box::new(p)),
                Ok(_) => return Err(gone()),
                // All of them are busy for a moment (ERROR_PIPE_BUSY).
                Err(e) if e.raw_os_error() == Some(231) => tokio::time::sleep(Duration::from_millis(50)).await,
                Err(_) => break,
            }
        }
        Err(gone())
    }
}
#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    use super::*;
    pub fn user() -> E<String> {
        Err(gone())
    }
    pub struct Entrance;
    impl Entrance {
        pub fn new(_: &str) -> E<Self> {
            Err(gone())
        }
        pub async fn next(&mut self) -> E<Option<Boxed>> {
            Err(gone())
        }
    }
    pub async fn connect(_: &str) -> E<Boxed> {
        Err(gone())
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;
    use crate::{
        fake::{ALL, Dir, Fake, Yes, files as contents, key, opened, world},
        pending::{Books, Pending},
        transfer::copy,
    };
    use std::sync::atomic::AtomicUsize;

    /// A vault in which something was copied, without a window.
    struct Test {
        r: Arc<Fake>,
        items: Vec<Item>,
        stop: CancellationToken,
        /// Nobody copied it, or it is locked.
        other: Option<Say>,
        /// How many are still holding something.
        held: Arc<AtomicUsize>,
    }
    struct Count(Arc<AtomicUsize>);
    impl Drop for Count {
        fn drop(&mut self) {
            self.0.fetch_sub(1, SeqCst);
        }
    }
    #[async_trait]
    impl Shop for Test {
        async fn look(&self, text: &str) -> Say {
            match &self.other {
                Some(s) => s.clone(),
                None if text == mark("/a/sito\n/a/uno") => Say::Held { items: self.items.len(), age: 5 },
                None => Say::Nothing,
            }
        }
        async fn goods(&self, _: &str) -> E<Goods> {
            let (yes, from): (_, Arc<dyn Remote>) = (Yes::default(), self.r.clone());
            let job = Job { front: &yes, stop: self.stop.clone() };
            let (files, lines, failed) = listed(&job, &from, &self.items).await?;
            self.held.fetch_add(1, SeqCst);
            Ok(Goods { from, files, lines, failed, stop: self.stop.clone(), turn: Box::new(Count(self.held.clone())) })
        }
    }
    const THERE: [&str; 10] = [
        "/",
        "/a/",
        "/a/sito/@750",
        "/a/sito/index=<html>",
        "/a/sito/chiave=segreta@600",
        "/a/sito/pipe|",
        "/a/sito/vuota/",
        "/a/uno=1111",
        "/a/vicino=non è stato copiato",
        "/a/sito/link>/a/uno",
    ];
    async fn open(other: Option<Say>) -> (Arc<Test>, Door, String) {
        let big = world(&["/a/sito/grande=x"]);
        let mut w = world(&THERE);
        w.extend(big);
        if let Some(t) = w.get_mut("/a/sito/grande") {
            t.what = crate::fake::What::File((0..3_000_000u32).map(|i| (i % 251) as u8).collect())
        }
        let items = [("/a/sito", true), ("/a/uno", false), ("/a/manca", false)];
        let items = items.map(|(p, dir)| Item { path: p.into(), dir }).into();
        let shop =
            Arc::new(Test { r: Fake::new(w, ALL), items, stop: CancellationToken::new(), other, held: Arc::default() });
        let at = address(Path::new(&format!("/prova/{}", vault::hex::<8>().unwrap())), "0").unwrap();
        let (s, a) = (shop.clone(), at.clone());
        tokio::spawn(async move { listen(&a, s).await.unwrap() });
        let a = at.clone();
        let door: Door = Arc::new(move || {
            let a = a.clone();
            Box::pin(async move { connect(&a).await })
        });
        for _ in 0..100 {
            if door().await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await
        }
        (shop, door, at)
    }
    async fn offer(door: &Door) -> E<Offer> {
        Offer::of(serde_json::json!({ "name": "Lavoro" }), door.clone(), &mark("/a/sito\r\n/a/uno")).await
    }
    /// Pastes it on another server.
    async fn paste(
        door: &Door,
        to: &Arc<Fake>,
        data: &Dir,
    ) -> E<(Option<crate::transfer::Outcome>, Vec<(String, String)>)> {
        let (l, items, failed) = offer(door).await?.take().await?;
        let (yes, pending) = (Yes::default(), Pending::new(&data.0));
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let job = Job { front: &yes, stop: to.stop.clone() };
        let (from, to): (Arc<dyn Remote>, Arc<dyn Remote>) = (Arc::new(l), to.clone());
        Ok((copy(&job, &books, &from, &items, &to, "/c").await?, failed))
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn from_one_vault_to_another() {
        let (shop, door, _) = open(None).await;
        assert_eq!(offer(&door).await.unwrap().say, Say::Held { items: 3, age: 5 });
        let (to, data) = (Fake::new(world(&["/", "/c/"]), ALL), Dir::new());
        let (o, failed) = paste(&door, &to, &data).await.unwrap();
        let o = o.unwrap();
        assert_eq!((o.done, o.names), (5, vec!["sito".to_string(), "uno".into()]));
        let now = contents(&to.world());
        let was = contents(&shop.r.world());
        for p in ["sito/index", "sito/chiave", "sito/grande", "uno"] {
            let of =
                |l: &[(String, String)], d: &str| l.iter().find(|f| f.0 == format!("{d}/{p}")).map(|f| f.1.clone());
            assert!(of(&now, "/c").is_some() && of(&now, "/c") == of(&was, "/a"), "{p}")
        }
        // Through a link its file arrives; permissions and times come along, and so does an empty folder.
        let w = to.world();
        assert_eq!((w["/c/sito/chiave"].mode, w["/c/sito"].mode), (0o600, 0o750));
        assert_eq!(w["/c/sito/index"].mtime, shop.r.world()["/a/sito/index"].mtime);
        assert!(w.contains_key("/c/sito/vuota") && now.contains(&("/c/sito/link".into(), "1111".into())));
        // What couldn't be read is named without saying where it is.
        let names: Vec<_> = failed.iter().map(|f| &*f.0).collect();
        assert_eq!(names, ["manca", "pipe"]);
        // Nobody holds anything any more.
        for _ in 0..200 {
            if shop.held.load(SeqCst) == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await
        }
        panic!("ancora tenuto")
    }
    #[tokio::test]
    async fn only_what_was_copied() {
        let (_, door, _) = open(None).await;
        let other = Offer::of(Value::Null, door.clone(), &mark("/etc/passwd")).await.unwrap();
        assert_eq!(other.say, Say::Nothing);
        // An invented pass, and a line that doesn't exist.
        for ask in [Ask::File { pass: "0".repeat(32), n: 0 }, Ask::File { pass: String::new(), n: 9 }] {
            let mut io = door().await.unwrap();
            say(&mut io, &ask).await.unwrap();
            assert!(matches!(answer(&mut io).await, Ok(Say::Bad(_))))
        }
        // Another version, and something that isn't ours at all.
        let mut io = door().await.unwrap();
        say(&mut io, &Ask::Look { version: 99, text: String::new() }).await.unwrap();
        assert_eq!(answer(&mut io).await, Ok(Say::Version(VERSION)));
        send(&mut io, b'j', b"{\"boh\":1}").await.unwrap();
        assert_eq!(answer(&mut io).await, Ok(Say::Version(VERSION)));
        let (_, door, _) = open(Some(Say::Locked)).await;
        assert_eq!(offer(&door).await.unwrap().say, Say::Locked);
    }
    /// The name belongs to the first one, and nobody else gets it.
    #[tokio::test]
    async fn one_door_for_each_vault() {
        let (shop, _, at) = open(None).await;
        assert!(listen(&at, shop).await.is_err() && connect("it.plancia.app-nessuno").await.is_err())
    }
    /// The vault it was copied in closes, or its tab. What has arrived is whole, and nothing temporary stays.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_source_goes_away() {
        for n in 1..60 {
            let (shop, door, _) = open(None).await;
            let (to, data) = (Fake::new(world(&["/", "/c/"]), ALL), Dir::new());
            let (r, stop) = (shop.r.clone(), shop.stop.clone());
            let close = async move {
                while r.steps() < n {
                    tokio::time::sleep(Duration::from_micros(50)).await
                }
                stop.cancel();
                std::future::pending::<()>().await
            };
            let done = tokio::select! { r = paste(&door, &to, &data) => r, () = close => unreachable!() };
            let was = contents(&shop.r.world());
            for (p, t) in contents(&to.world()) {
                let from = was.iter().any(|f| f.1 == t);
                assert!(from && !crate::fake::litter(&p), "{n}: {p} {done:?}")
            }
            let told = opened(&Pending::new(&data.0), &*to).await;
            assert!(!data.0.join("in-corso.json").exists(), "{n}: {told}");
            if matches!(&done, Ok((Some(o), _)) if o.done == 5) {
                assert!(n > 5);
                return;
            }
        }
        panic!("non è mai finita")
    }
}
