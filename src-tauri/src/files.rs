//! File panel: the same operations for SFTP, FTP and S3. Each remote store only says how to read and write.
use crate::{app::App, ssh::Link, tr, vault};
use async_trait::async_trait;
use russh_sftp::{
    client::{Config, SftpSession, error::Error as SftpError},
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Instant,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf},
    task::JoinHandle,
};

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub link: bool,
    pub size: u64,
    pub mtime: i64,
    pub mode: u32,
    /** FTP only, for comparison: who owns the file. */
    #[serde(skip)]
    pub owner: String,
}
pub type Src<'a> = &'a mut (dyn AsyncRead + Send + Unpin);
pub type Dst<'a> = &'a mut (dyn AsyncWrite + Send + Unpin);
type E<T> = Result<T, String>;

#[async_trait]
pub trait Remote: Send + Sync {
    async fn home(&self) -> E<String>;
    async fn list(&self, dir: &str) -> E<Vec<Entry>>;
    /// None = it doesn't exist.
    async fn stat(&self, f: &str) -> E<Option<Entry>>;
    async fn get(&self, f: &str, to: Dst<'_>) -> E<()>;
    /// `fresh`: only if the file isn't there yet. `mode`: permissions of a new file.
    async fn put(&self, f: &str, from: Src<'_>, size: u64, fresh: bool, mode: Option<u32>) -> E<()>;
    async fn mkdir(&self, d: &str) -> E<()>;
    async fn rename(&self, a: &str, b: &str) -> E<()>;
    async fn remove(&self, f: &str, dir: bool) -> E<()>;
    async fn close(&self) {}
    /// True if `put` shows the file only when it is complete (S3).
    fn whole(&self) -> bool {
        false
    }
    /// Size of a file just written; None = the server doesn't say it.
    async fn size(&self, f: &str) -> E<Option<u64>> {
        Ok(self.stat(f).await?.map(|e| e.size))
    }
    /// Creates an empty file next to `f` to write in. None = `f` can only be rewritten in place (links, other people's
    /// files, protected folders).
    async fn aside(&self, _f: &str, _old: Option<&Entry>) -> E<Option<String>> {
        Ok(None)
    }
    /// Puts the complete file in place of `f`, with the permissions of the earlier one.
    async fn publish(&self, tmp: &str, f: &str, _old: Option<&Entry>) -> E<()> {
        self.rename(tmp, f).await
    }
}
/// Temporary name: whoever finds it after an interruption understands what it is.
pub fn partial(f: &str) -> E<String> {
    Ok(format!("{f}.{}.parziale", vault::hex::<4>()?))
}
/// For servers that can't rename over a file: the earlier one is moved, and goes back to its place if something goes
/// wrong.
pub async fn swap(r: &dyn Remote, tmp: &str, f: &str) -> E<()> {
    let keep = format!("{f}.{}.prima", vault::hex::<4>()?);
    r.rename(f, &keep).await?;
    if let Err(e) = r.rename(tmp, f).await {
        return Err(if r.rename(&keep, f).await.is_ok() {
            e
        } else {
            tr!("{0}. Il file di prima è rimasto come {1}", e, base(&keep))
        });
    }
    let _ = r.remove(&keep, false).await;
    Ok(())
}
pub fn join(d: &str, n: &str) -> String {
    format!("{}/{n}", d.trim_end_matches('/'))
}
pub fn base(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)
}
pub fn missing() -> String {
    tr!("File o cartella non trovati")
}

/// Seconds since 1970 for a UTC date.
pub fn epoch(y: i64, m: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    (era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468) * 86400 + h * 3600 + mi * 60 + s
}
pub fn month(t: &str) -> Option<i64> {
    ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"]
        .iter()
        .position(|m| t.to_lowercase().starts_with(m))
        .map(|i| i as i64 + 1)
}

// ---------- SFTP ----------
pub struct Sftp {
    s: SftpSession,
    _link: Arc<Link>,
}
fn say(e: SftpError) -> String {
    match &e {
        SftpError::Status(s) if s.status_code == StatusCode::PermissionDenied => tr!("Permesso negato"),
        SftpError::Status(s) if s.status_code == StatusCode::NoSuchFile => missing(),
        SftpError::Status(s) if !s.error_message.is_empty() => s.error_message.clone(),
        _ => e.to_string(),
    }
}
fn entry(name: &str, a: &FileAttributes) -> Entry {
    let m = a.permissions.unwrap_or(0);
    Entry {
        name: name.into(),
        dir: m & 0o170000 == 0o040000,
        link: m & 0o170000 == 0o120000,
        size: a.size.unwrap_or(0),
        mtime: a.mtime.unwrap_or(0) as i64,
        mode: m & 0o7777,
        owner: String::new(),
    }
}
impl Sftp {
    pub async fn open(link: Arc<Link>) -> E<Self> {
        let no = |e: russh::Error| tr!("Il server non offre SFTP: {0}", e);
        let c = link.h.channel_open_session().await.map_err(no)?;
        c.request_subsystem(true, "sftp").await.map_err(no)?;
        // As many blocks on their way as OpenSSH: over a distant line the speed depends on this.
        let config = Config { max_concurrent_writes: 64, request_timeout_secs: 60, ..Config::default() };
        let s = SftpSession::new_with_config(c.into_stream(), config)
            .await
            .map_err(|e| tr!("Il server non offre SFTP: {0}", e))?;
        s.set_timeout(60);
        Ok(Self { s, _link: link })
    }
}
#[async_trait]
impl Remote for Sftp {
    async fn home(&self) -> E<String> {
        self.s.canonicalize(".").await.map(|p| p.to_string()).map_err(say)
    }
    async fn list(&self, dir: &str) -> E<Vec<Entry>> {
        let rows: Vec<Entry> = self
            .s
            .read_dir(dir)
            .await
            .map_err(say)?
            .map(|r| entry(&r.file_name().to_string(), &r.metadata()))
            .collect();
        // Links take the data of what they point to; broken ones stay as they are.
        Ok(futures_util::future::join_all(rows.into_iter().map(|e| async {
            if !e.link {
                return e;
            }
            match self.s.metadata(join(dir, &e.name)).await {
                Ok(a) => Entry { link: true, ..entry(&e.name, &a) },
                Err(_) => e,
            }
        }))
        .await)
    }
    async fn stat(&self, f: &str) -> E<Option<Entry>> {
        match self.s.metadata(f).await {
            Ok(a) => Ok(Some(entry(base(f), &a))),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => {
                match self.s.symlink_metadata(f).await {
                    Ok(a) => Ok(Some(entry(base(f), &a))),
                    Err(_) => Ok(None),
                }
            }
            Err(e) => Err(say(e)),
        }
    }
    async fn get(&self, f: &str, to: Dst<'_>) -> E<()> {
        let mut r = self.s.open(f).await.map_err(say)?;
        copy(&mut r, to).await?;
        let _ = r.close().await;
        Ok(())
    }
    async fn put(&self, f: &str, from: Src<'_>, _: u64, fresh: bool, mode: Option<u32>) -> E<()> {
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | if fresh { OpenFlags::EXCLUDE } else { OpenFlags::TRUNCATE };
        let mut a = FileAttributes::empty();
        a.permissions = mode;
        let mut w = self.s.open_with_flags_and_attributes(f, flags, a).await.map_err(say)?;
        copy(from, &mut w).await?;
        w.close().await.map_err(|e| e.to_string())
    }
    async fn mkdir(&self, d: &str) -> E<()> {
        self.s.create_dir(d).await.map_err(say)
    }
    async fn rename(&self, a: &str, b: &str) -> E<()> {
        self.s.rename(a, b).await.map_err(say)
    }
    async fn remove(&self, f: &str, dir: bool) -> E<()> {
        if !dir {
            return self.s.remove_file(f).await.map_err(say);
        }
        self.s.remove_dir(f).await.map_err(|e| {
            if matches!(&e, SftpError::Status(s) if s.status_code == StatusCode::Failure) {
                tr!("La cartella non è vuota")
            } else {
                say(e)
            }
        })
    }
    async fn close(&self) {
        let _ = self.s.close().await;
    }
    async fn aside(&self, f: &str, old: Option<&Entry>) -> E<Option<String>> {
        let mut a = FileAttributes::empty();
        let mut was = None;
        if let Some(o) = old {
            let Ok(l) = self.s.symlink_metadata(f).await else { return Ok(None) };
            if entry("", &l).link || o.mode & 0o222 == 0 {
                return Ok(None);
            }
            a.permissions = Some(0o600);
            was = Some((l.uid, l.gid))
        }
        let tmp = partial(f)?;
        let Ok(w) = self
            .s
            .open_with_flags_and_attributes(&*tmp, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE, a)
            .await
        else {
            return Ok(None);
        };
        let _ = w.close().await;
        // The owner must stay the same: if that isn't possible, the earlier file is rewritten.
        if let Some((uid, gid)) = was {
            let same = match self.s.metadata(&*tmp).await {
                Ok(n) if (n.uid, n.gid) == (uid, gid) => true,
                Ok(_) => {
                    let mut n = FileAttributes::empty();
                    n.uid = uid;
                    n.gid = gid;
                    self.s.set_metadata(&*tmp, n).await.is_ok()
                }
                Err(_) => false,
            };
            if !same {
                let _ = self.s.remove_file(&*tmp).await;
                return Ok(None);
            }
        }
        Ok(Some(tmp))
    }
    async fn publish(&self, tmp: &str, f: &str, old: Option<&Entry>) -> E<()> {
        let Some(o) = old else { return self.rename(tmp, f).await };
        let mut a = FileAttributes::empty();
        a.permissions = Some(o.mode);
        self.s.set_metadata(tmp, a).await.map_err(say)?;
        if self.s.posix_rename(tmp, f).await.map_err(say)? { Ok(()) } else { swap(self, tmp, f).await }
    }
}
pub async fn copy(from: Src<'_>, to: Dst<'_>) -> E<()> {
    let mut b = vec![0; 262144];
    loop {
        let n = from.read(&mut b).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        to.write_all(&b[..n]).await.map_err(|e| e.to_string())?
    }
    to.flush().await.map_err(|e| e.to_string())
}

// ---------- shared operations ----------
/// Counts what was really read.
struct Tally<'a>(Src<'a>, u64);
impl AsyncRead for Tally<'_> {
    fn poll_read(mut self: Pin<&mut Self>, c: &mut Context, b: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        let n = b.filled().len();
        let r = Pin::new(&mut *self.0).poll_read(c, b);
        self.1 += (b.filled().len() - n) as u64;
        r
    }
}
/// Writes a whole file: first next to it, under another name, and only when it is complete in place of the earlier one.
/// An interruption never leaves half a file in place of a good one. `exact`: exactly `size` must arrive; otherwise what
/// was read counts (a file that grows while it is being uploaded).
pub async fn store(r: &dyn Remote, f: &str, from: Src<'_>, size: u64, exact: bool) -> E<()> {
    let mut from = Tally(from, 0);
    if r.whole() {
        return r.put(f, &mut from, size, false, None).await;
    }
    let old = r.stat(f).await?;
    if old.as_ref().is_some_and(|o| o.dir) {
        return Err(tr!("Esiste già una cartella con questo nome"));
    }
    let old = old.as_ref();
    let tmp = r.aside(f, old).await?;
    let to = tmp.as_deref().unwrap_or(f);
    let done = async {
        r.put(to, &mut from, size, false, None).await?;
        if exact && from.1 != size {
            return Err(tr!("Il file è più corto del previsto: caricamento annullato"));
        }
        if r.size(to).await?.is_some_and(|n| n != from.1) {
            return Err(tr!("Il file sul server non è completo: caricamento annullato"));
        }
        if tmp.is_some() {
            r.publish(to, f, old).await?
        }
        Ok(())
    }
    .await;
    match done {
        Err(e) if tmp.is_some() => {
            let _ = r.remove(to, false).await;
            Err(e)
        }
        Err(e) if from.1 > 0 => {
            Err(tr!("{0}. Attenzione: {1} sul server è rimasto incompleto, caricalo di nuovo", e, base(f)))
        }
        x => x,
    }
}
/// Natural order: "file2" before "file10", ignoring case.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| {
        let mut v: Vec<(u8, u64, String)> = vec![];
        let l = s.to_lowercase();
        let mut c = l.chars().peekable();
        while let Some(&x) = c.peek() {
            let d = x.is_ascii_digit();
            let mut t = String::new();
            while let Some(&y) = c.peek()
                && y.is_ascii_digit() == d
            {
                t.push(y);
                c.next();
            }
            v.push(if d { (0, t.parse().unwrap_or(u64::MAX), t) } else { (1, 0, t) })
        }
        v
    };
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}
pub async fn list(r: &dyn Remote, dir: &str) -> E<Vec<Entry>> {
    let mut l = r.list(dir).await?;
    l.retain(|e| e.name != "." && e.name != ".." && !e.name.contains('/'));
    l.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| natural(&a.name, &b.name)));
    Ok(l)
}
async fn stat_or_fail(r: &dyn Remote, f: &str) -> E<Entry> {
    r.stat(f).await?.ok_or_else(missing)
}
fn too_big() -> String {
    tr!("File troppo grande per l'editor (massimo 2 MB): scaricalo")
}
async fn bytes(r: &dyn Remote, f: &str) -> E<Vec<u8>> {
    let mut b = Cap(vec![], 2 << 20, too_big());
    r.get(f, &mut b).await?;
    Ok(b.0)
}
/// Memory with a ceiling: a server that declares little and sends data without end doesn't fill up the PC.
pub struct Cap(pub Vec<u8>, pub usize, pub String);
impl AsyncWrite for Cap {
    fn poll_write(mut self: Pin<&mut Self>, _: &mut Context, b: &[u8]) -> Poll<std::io::Result<usize>> {
        if self.0.len() + b.len() > self.1 {
            return Poll::Ready(Err(std::io::Error::other(self.2.clone())));
        }
        self.0.extend_from_slice(b);
        Poll::Ready(Ok(b.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

pub async fn read_text(r: &dyn Remote, f: &str) -> E<Value> {
    let st = stat_or_fail(r, f).await?;
    if st.size > 2 << 20 {
        return Err(too_big());
    }
    let b = bytes(r, f).await?;
    if b.contains(&0) {
        return Err(tr!("Non è un file di testo UTF-8: scaricalo"));
    }
    Ok(json!({
        "text": String::from_utf8(b).map_err(|_| tr!("Non è un file di testo UTF-8: scaricalo"))?,
        "mtime": st.mtime,
    }))
}
/// Saves keeping permissions and owner (rewrites the same file) and leaves a .bak copy of the earlier content.
pub async fn write_text(r: &dyn Remote, f: &str, text: &str, mtime: i64, backup: bool) -> E<Value> {
    let st = stat_or_fail(r, f).await?;
    if st.mtime != mtime {
        return Err(tr!(
            "Il file è cambiato sul server mentre lo modificavi: riaprilo per non perdere le altre modifiche"
        ));
    }
    let mut bak = Value::Null;
    if backup {
        let old = bytes(r, f).await?;
        let b = format!("{f}.bak-{}", vault::stamp());
        r.put(&b, &mut &old[..], old.len() as u64, true, Some(if st.mode == 0 { 0o600 } else { st.mode & 0o777 }))
            .await?;
        if stat_or_fail(r, &b).await?.size != old.len() as u64 {
            return Err(tr!("Copia di backup incompleta: file non modificato"));
        }
        bak = json!(b)
    }
    // The same file is rewritten and not a new one: otherwise a container that mounts it on its own would keep seeing
    // the old one.
    if let Err(e) = r.put(f, &mut text.as_bytes(), text.len() as u64, false, None).await {
        return Err(if r.whole() {
            e
        } else if let Some(b) = bak.as_str() {
            tr!("{0}. Il file sul server potrebbe essere incompleto: il contenuto di prima è in {1}", e, b)
        } else {
            tr!("{0}. Il file sul server potrebbe essere incompleto: non chiudere l'editor e salva di nuovo", e)
        });
    }
    Ok(json!({ "mtime": stat_or_fail(r, f).await?.mtime, "backup": bak }))
}
pub async fn rename(r: &dyn Remote, a: &str, b: &str) -> E<()> {
    if r.stat(b).await?.is_some() {
        return Err(tr!("Esiste già un elemento con questo nome"));
    }
    r.rename(a, b).await
}

/// The names come from the server: they are cleaned, so they can neither leave the chosen folder nor be invalid on
/// Windows.
pub fn safe_name(n: &str) -> String {
    // The % would become a Windows variable (%AppData%) in the save window.
    let mut c: String = n
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '%') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let t = c.trim_end_matches(['.', ' ']).len();
    if t < c.len() {
        c.truncate(t);
        c.push('_')
    }
    let stem = c.split('.').next().unwrap_or("").trim().to_lowercase();
    let device = matches!(&*stem, "con" | "prn" | "aux" | "nul" | "clock$" | "conin$" | "conout$")
        || stem.strip_prefix("com").or(stem.strip_prefix("lpt")).is_some_and(|x| {
            x.chars().count() == 1 && x.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        });
    if c.is_empty() || device { format!("_{c}") } else { c }
}

/// Counts the bytes that go by and tells the interface, ten times a second at most.
struct Meter<T> {
    app: &'static App,
    id: String,
    name: String,
    total: u64,
    done: u64,
    last: Option<Instant>,
    io: T,
}
impl<T> Meter<T> {
    fn add(&mut self, n: usize) {
        self.done += n as u64;
        if self.done >= self.total || self.last.is_none_or(|l| l.elapsed().as_millis() > 100) {
            self.last = Some(Instant::now());
            self.app.send(
                "main",
                "transfer",
                json!({ "id": self.id, "name": self.name, "done": self.done, "total": self.total }),
            )
        }
    }
}
impl<T: AsyncRead + Unpin> AsyncRead for Meter<T> {
    fn poll_read(mut self: Pin<&mut Self>, c: &mut Context, b: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        let n = b.filled().len();
        let r = Pin::new(&mut self.io).poll_read(c, b);
        let k = b.filled().len() - n;
        if k > 0 {
            self.add(k)
        }
        r
    }
}
impl<T: AsyncWrite + Unpin> AsyncWrite for Meter<T> {
    fn poll_write(mut self: Pin<&mut Self>, c: &mut Context, b: &[u8]) -> Poll<std::io::Result<usize>> {
        let r = Pin::new(&mut self.io).poll_write(c, b);
        if let Poll::Ready(Ok(n)) = r {
            self.add(n)
        }
        r
    }
    fn poll_flush(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(c)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(c)
    }
}
fn meter<T>(app: &'static App, id: &str, name: &str, total: u64, io: T) -> Meter<T> {
    Meter { app, id: id.into(), name: name.into(), total, done: 0, last: None, io }
}
/// Asks only once whether files that are already there may be overwritten.
pub async fn may_overwrite(app: &App, r: &dyn Remote, dir: &str, names: &[String]) -> E<bool> {
    let mut clash = vec![];
    for n in names {
        if r.stat(&join(dir, n)).await?.is_some() {
            clash.push(n.clone())
        }
    }
    Ok(clash.is_empty()
        || app
            .confirm(
                tr!("Sovrascrivere?"),
                tr!("Esistono già sul server:\n{0}", clash.iter().take(15).cloned().collect::<Vec<_>>().join("\n")),
                tr!("Sovrascrivi"),
                true,
            )
            .await)
}
pub async fn upload(app: &'static App, id: &str, r: &dyn Remote, locals: Vec<PathBuf>, dir: &str) -> E<usize> {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if !may_overwrite(app, r, dir, &locals.iter().map(|p| name(p)).collect::<Vec<_>>()).await? {
        return Ok(0);
    }
    let mut todo: Vec<(PathBuf, String)> = locals
        .into_iter()
        .rev()
        .map(|p| {
            let n = join(dir, &name(&p));
            (p, n)
        })
        .collect();
    let mut n = 0;
    let e = |e: std::io::Error| e.to_string();
    while let Some((l, to)) = todo.pop() {
        let st = tokio::fs::metadata(&l).await.map_err(e)?;
        if st.is_dir() {
            if r.stat(&to).await?.is_none() {
                r.mkdir(&to).await?
            }
            let mut d = tokio::fs::read_dir(&l).await.map_err(e)?;
            while let Some(x) = d.next_entry().await.map_err(e)? {
                todo.push((x.path(), join(&to, &x.file_name().to_string_lossy())))
            }
            continue;
        }
        let f = tokio::fs::File::open(&l).await.map_err(e)?;
        store(r, &to, &mut meter(app, id, &name(&l), st.len(), f), st.len(), false).await?;
        n += 1
    }
    Ok(n)
}
pub async fn download(app: &'static App, id: &str, r: &dyn Remote, remote: &str, local: PathBuf) -> E<usize> {
    let e = |e: std::io::Error| e.to_string();
    let mut todo = vec![(remote.to_string(), local, stat_or_fail(r, remote).await?)];
    let mut n = 0;
    while let Some((from, to, st)) = todo.pop() {
        if st.dir {
            tokio::fs::create_dir_all(&to).await.map_err(e)?;
            for x in list(r, &from).await?.into_iter().rev() {
                if !(x.link && x.dir) {
                    todo.push((join(&from, &x.name), to.join(safe_name(&x.name)), x))
                }
            }
            continue;
        }
        // Until it is complete it stays under another name.
        let part = PathBuf::from(format!("{}.parziale", to.display()));
        let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let done = async {
            let mut w = meter(app, id, &name, st.size, tokio::fs::File::create(&part).await.map_err(e)?);
            r.get(&from, &mut w).await?;
            w.shutdown().await.map_err(e)?;
            // A channel cut halfway must not look like a complete file. A file that grows in the meantime is fine.
            if w.done < st.size {
                return Err(tr!("{0} è arrivato incompleto: riprova", name));
            }
            Ok(())
        }
        .await;
        if let Err(m) = done {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(m);
        }
        tokio::fs::rename(&part, &to).await.map_err(e)?;
        n += 1
    }
    Ok(n)
}

// ---------- files dragged into the window ----------
/// The window gives the files' content, not the path: they arrive in pieces, and whoever writes waits for whoever
/// reads.
#[derive(Default)]
pub struct Drops(Mutex<HashMap<String, Drop>>);
struct Drop {
    w: DuplexStream,
    job: JoinHandle<E<()>>,
    tab: String,
    seen: Instant,
}
impl Drops {
    pub fn start(&self, app: &'static App, tab: String, r: Arc<dyn Remote>, to: String, size: u64) -> String {
        let (w, rd) = tokio::io::duplex(1 << 20);
        let id = uuid::Uuid::new_v4().to_string();
        let t = tab.clone();
        let job = tokio::spawn(async move {
            let n = base(&to).to_string();
            store(&*r, &to, &mut meter(app, &t, &n, size, rd), size, true).await
        });
        self.0.lock().unwrap().insert(id.clone(), Drop { w, job, tab, seen: Instant::now() });
        id
    }
    pub async fn chunk(&self, id: &str, b: &[u8]) -> E<()> {
        let mut d = self.0.lock().unwrap().remove(id).ok_or_else(crate::app::invalid)?;
        if d.w.write_all(b).await.is_err() {
            return Err(d.job.await.map_err(|e| e.to_string())?.err().unwrap_or_else(|| tr!("Connessione interrotta")));
        }
        d.seen = Instant::now();
        self.0.lock().unwrap().insert(id.into(), d);
        Ok(())
    }
    pub async fn end(&self, id: &str) -> E<()> {
        let Drop { w, job, .. } = self.0.lock().unwrap().remove(id).ok_or_else(crate::app::invalid)?;
        drop(w);
        job.await.map_err(|e| e.to_string())?
    }
    /// Interrupting means no longer sending: whoever writes sees the file is shorter and removes the temporary one.
    fn cut(&self, f: impl Fn(&str, &Drop) -> bool) -> Vec<JoinHandle<E<()>>> {
        self.0.lock().unwrap().extract_if(|k, d| f(k, d)).map(|(_, d)| d.job).collect()
    }
    pub fn cancel(&self, id: &str) {
        self.cut(|k, _| k == id);
    }
    pub fn clear(&self) {
        self.cut(|_, _| true);
    }
    /// Drags left halfway: the window isn't sending anything any more.
    pub fn sweep(&self) {
        self.cut(|_, d| d.seen.elapsed().as_secs() > 60);
    }
    /// Before closing a tab: a moment to remove the temporary files.
    pub async fn drop_tab(&self, tab: &str) {
        let l = self.cut(|_, d| d.tab == tab);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), futures_util::future::join_all(l)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A fake store. `room`: bytes it accepts before stopping; `lies`: shortens without saying so; `inplace`: doesn't
    /// allow files next to it.
    struct Fake {
        m: Mutex<HashMap<String, Vec<u8>>>,
        room: usize,
        lies: bool,
        inplace: bool,
    }
    fn fake(room: usize, lies: bool, inplace: bool) -> Fake {
        Fake { m: Mutex::new([("/a".to_string(), b"vecchio".to_vec())].into()), room, lies, inplace }
    }
    #[async_trait]
    impl Remote for Fake {
        async fn home(&self) -> E<String> {
            Ok("/".into())
        }
        async fn list(&self, _: &str) -> E<Vec<Entry>> {
            Ok(vec![])
        }
        async fn mkdir(&self, _: &str) -> E<()> {
            Ok(())
        }
        async fn get(&self, _: &str, _: Dst<'_>) -> E<()> {
            Ok(())
        }
        async fn stat(&self, f: &str) -> E<Option<Entry>> {
            Ok(self.m.lock().unwrap().get(f).map(|b| Entry {
                name: base(f).into(),
                size: b.len() as u64,
                ..Entry::default()
            }))
        }
        async fn put(&self, f: &str, from: Src<'_>, _: u64, _: bool, _: Option<u32>) -> E<()> {
            let mut b = vec![];
            from.read_to_end(&mut b).await.unwrap();
            let cut = b.len() > self.room;
            b.truncate(self.room);
            self.m.lock().unwrap().insert(f.into(), b);
            if cut && !self.lies { Err("caduta".into()) } else { Ok(()) }
        }
        async fn rename(&self, a: &str, b: &str) -> E<()> {
            let mut m = self.m.lock().unwrap();
            let x = m.remove(a).ok_or_else(missing)?;
            m.insert(b.into(), x);
            Ok(())
        }
        async fn remove(&self, f: &str, _: bool) -> E<()> {
            self.m.lock().unwrap().remove(f);
            Ok(())
        }
        async fn aside(&self, f: &str, _: Option<&Entry>) -> E<Option<String>> {
            if self.inplace {
                return Ok(None);
            }
            let t = partial(f)?;
            self.m.lock().unwrap().insert(t.clone(), vec![]);
            Ok(Some(t))
        }
    }
    #[tokio::test]
    async fn whole_files_or_nothing() {
        let state = |r: &Fake| {
            let m = r.m.lock().unwrap();
            (m.len(), m["/a"].clone())
        };
        let r = fake(99, false, false);
        store(&r, "/a", &mut &b"nuovo!"[..], 6, true).await.unwrap();
        assert_eq!(state(&r), (1, b"nuovo!".to_vec()));
        swap(&r, "/manca", "/a").await.unwrap_err();
        assert_eq!(state(&r), (1, b"nuovo!".to_vec()));
        // Connection dropped, server that truncates without saying so, window closed halfway: the earlier file stays
        // and there are no leftovers.
        for (r, size) in [(fake(3, false, false), 6), (fake(3, true, false), 6), (fake(99, false, false), 9)] {
            store(&r, "/a", &mut &b"nuovo!"[..], size, true).await.unwrap_err();
            assert_eq!(state(&r), (1, b"vecchio".to_vec()))
        }
        let r = fake(3, false, true);
        assert!(store(&r, "/a", &mut &b"nuovo!"[..], 6, true).await.unwrap_err().contains("incompleto"));
        let r = fake(99, false, false);
        store(&r, "/b", &mut &b"cresce"[..], 2, false).await.unwrap();
        assert_eq!(r.m.lock().unwrap()["/b"], b"cresce")
    }
    #[tokio::test]
    async fn ceiling() {
        let mut c = Cap(vec![], 10, "troppo".into());
        copy(&mut &[1u8; 10][..], &mut c).await.unwrap();
        assert_eq!(copy(&mut &[1u8; 1][..], &mut c).await, Err("troppo".into()));
        assert_eq!(c.0.len(), 10)
    }
    #[test]
    fn names() {
        for (a, b) in [
            ("../../x", ".._.._x"),
            ("a:b", "a_b"),
            ("con.txt", "_con.txt"),
            ("fine. ", "fine_"),
            ("..", "_"),
            ("", "_"),
            ("com1", "_com1"),
            ("comune", "comune"),
            ("COM²", "_COM²"),
            ("nul .txt", "_nul .txt"),
            ("CLOCK$", "_CLOCK$"),
            ("%AppData%\\x", "_AppData__x"),
        ] {
            assert_eq!(safe_name(a), b, "{a}")
        }
        let mut l = vec!["file10", "File2", "a", "B"];
        l.sort_by(|a, b| natural(a, b));
        assert_eq!(l, ["a", "B", "File2", "file10"]);
        assert_eq!((join("/", "a"), join("/x/", "a"), base("/x/y/")), ("/a".into(), "/x/a".into(), "y"))
    }
}
