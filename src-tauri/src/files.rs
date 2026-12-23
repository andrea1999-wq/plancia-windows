//! Pannello File: le stesse operazioni per SFTP, FTP e S3. Ogni archivio remoto dice solo come si legge e si scrive.
use crate::{app::App, ssh::Link, tr, vault};
use async_trait::async_trait;
use russh_sftp::{client::{SftpSession, error::Error as SftpError}, protocol::{FileAttributes, OpenFlags, StatusCode}};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, pin::Pin, sync::{Arc, Mutex}, task::{Context, Poll}, time::Instant};
use tokio::{io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf}, task::JoinHandle};

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Entry { pub name: String, pub dir: bool, pub link: bool, pub size: u64, pub mtime: i64, pub mode: u32 }
pub type Src<'a> = &'a mut (dyn AsyncRead + Send + Unpin);
pub type Dst<'a> = &'a mut (dyn AsyncWrite + Send + Unpin);
type E<T> = Result<T, String>;

#[async_trait]
pub trait Remote: Send + Sync {
    async fn home(&self) -> E<String>;
    async fn list(&self, dir: &str) -> E<Vec<Entry>>;
    /// None = non esiste.
    async fn stat(&self, f: &str) -> E<Option<Entry>>;
    async fn get(&self, f: &str, to: Dst<'_>) -> E<()>;
    /// `fresh`: solo se il file non c'è ancora. `mode`: permessi di un file nuovo.
    async fn put(&self, f: &str, from: Src<'_>, size: u64, fresh: bool, mode: Option<u32>) -> E<()>;
    async fn mkdir(&self, d: &str) -> E<()>;
    async fn rename(&self, a: &str, b: &str) -> E<()>;
    async fn remove(&self, f: &str, dir: bool) -> E<()>;
    async fn close(&self) {}
}
pub fn join(d: &str, n: &str) -> String { format!("{}/{n}", d.trim_end_matches('/')) }
pub fn base(p: &str) -> &str { p.trim_end_matches('/').rsplit('/').next().unwrap_or(p) }
pub fn missing() -> String { tr!("File o cartella non trovati") }

/// Secondi dal 1970 per una data UTC.
pub fn epoch(y: i64, m: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 { let y = if m <= 2 { y - 1 } else { y }; let era = y.div_euclid(400); let yoe = y - era * 400; let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1; (era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468) * 86400 + h * 3600 + mi * 60 + s }
pub fn month(t: &str) -> Option<i64> { ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| t.to_lowercase().starts_with(m)).map(|i| i as i64 + 1) }

// ---------- SFTP ----------
pub struct Sftp { s: SftpSession, _link: Arc<Link> }
fn say(e: SftpError) -> String { match &e { SftpError::Status(s) if s.status_code == StatusCode::PermissionDenied => tr!("Permesso negato"), SftpError::Status(s) if s.status_code == StatusCode::NoSuchFile => missing(), SftpError::Status(s) if !s.error_message.is_empty() => s.error_message.clone(), _ => e.to_string() } }
fn entry(name: &str, a: &FileAttributes) -> Entry { let m = a.permissions.unwrap_or(0); Entry { name: name.into(), dir: m & 0o170000 == 0o040000, link: m & 0o170000 == 0o120000, size: a.size.unwrap_or(0), mtime: a.mtime.unwrap_or(0) as i64, mode: m & 0o7777 } }
impl Sftp {
    pub async fn open(link: Arc<Link>) -> E<Self> {
        let no = |e: russh::Error| tr!("Il server non offre SFTP: {0}", e); let c = link.h.channel_open_session().await.map_err(no)?; c.request_subsystem(true, "sftp").await.map_err(no)?;
        let s = SftpSession::new(c.into_stream()).await.map_err(|e| tr!("Il server non offre SFTP: {0}", e))?; s.set_timeout(60); Ok(Self { s, _link: link })
    }
}
#[async_trait]
impl Remote for Sftp {
    async fn home(&self) -> E<String> { self.s.canonicalize(".").await.map(|p| p.to_string()).map_err(say) }
    async fn list(&self, dir: &str) -> E<Vec<Entry>> {
        let rows: Vec<Entry> = self.s.read_dir(dir).await.map_err(say)?.map(|r| entry(&r.file_name().to_string(), &r.metadata())).collect();
        // I collegamenti prendono i dati di ciò a cui puntano; quelli interrotti restano come sono.
        Ok(futures_util::future::join_all(rows.into_iter().map(|e| async { if !e.link { return e } match self.s.metadata(join(dir, &e.name)).await { Ok(a) => Entry { link: true, ..entry(&e.name, &a) }, Err(_) => e } })).await)
    }
    async fn stat(&self, f: &str) -> E<Option<Entry>> { match self.s.metadata(f).await { Ok(a) => Ok(Some(entry(base(f), &a))), Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => match self.s.symlink_metadata(f).await { Ok(a) => Ok(Some(entry(base(f), &a))), Err(_) => Ok(None) }, Err(e) => Err(say(e)) } }
    async fn get(&self, f: &str, to: Dst<'_>) -> E<()> { let mut r = self.s.open(f).await.map_err(say)?; copy(&mut r, to).await?; let _ = r.close().await; Ok(()) }
    async fn put(&self, f: &str, from: Src<'_>, _: u64, fresh: bool, mode: Option<u32>) -> E<()> {
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | if fresh { OpenFlags::EXCLUDE } else { OpenFlags::TRUNCATE }; let mut a = FileAttributes::empty(); a.permissions = mode;
        let mut w = self.s.open_with_flags_and_attributes(f, flags, a).await.map_err(say)?; copy(from, &mut w).await?; w.close().await.map_err(|e| e.to_string())
    }
    async fn mkdir(&self, d: &str) -> E<()> { self.s.create_dir(d).await.map_err(say) }
    async fn rename(&self, a: &str, b: &str) -> E<()> { self.s.rename(a, b).await.map_err(say) }
    async fn remove(&self, f: &str, dir: bool) -> E<()> { if !dir { return self.s.remove_file(f).await.map_err(say) } self.s.remove_dir(f).await.map_err(|e| if matches!(&e, SftpError::Status(s) if s.status_code == StatusCode::Failure) { tr!("La cartella non è vuota") } else { say(e) }) }
    async fn close(&self) { let _ = self.s.close().await; }
}
pub async fn copy(from: Src<'_>, to: Dst<'_>) -> E<()> { let mut b = vec![0; 262144]; loop { let n = from.read(&mut b).await.map_err(|e| e.to_string())?; if n == 0 { break } to.write_all(&b[..n]).await.map_err(|e| e.to_string())? } to.flush().await.map_err(|e| e.to_string()) }

// ---------- operazioni comuni ----------
/// Ordine naturale: "file2" prima di "file10", senza badare alle maiuscole.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| { let mut v: Vec<(u8, u64, String)> = vec![]; let l = s.to_lowercase(); let mut c = l.chars().peekable(); while let Some(&x) = c.peek() { let d = x.is_ascii_digit(); let mut t = String::new(); while let Some(&y) = c.peek() && y.is_ascii_digit() == d { t.push(y); c.next(); } v.push(if d { (0, t.parse().unwrap_or(u64::MAX), t) } else { (1, 0, t) }) } v }; key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}
pub async fn list(r: &dyn Remote, dir: &str) -> E<Vec<Entry>> { let mut l = r.list(dir).await?; l.retain(|e| e.name != "." && e.name != ".." && !e.name.contains('/')); l.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| natural(&a.name, &b.name))); Ok(l) }
async fn must(r: &dyn Remote, f: &str) -> E<Entry> { r.stat(f).await?.ok_or_else(missing) }
fn too_big() -> String { tr!("File troppo grande per l'editor (massimo 2 MB): scaricalo") }
async fn bytes(r: &dyn Remote, f: &str) -> E<Vec<u8>> { let mut b = Cap(vec![], 2 << 20, too_big()); r.get(f, &mut b).await?; Ok(b.0) }
/// Memoria con un tetto: un server che dichiara poco e manda dati senza fine non riempie il PC.
pub struct Cap(pub Vec<u8>, pub usize, pub String);
impl AsyncWrite for Cap {
    fn poll_write(mut self: Pin<&mut Self>, _: &mut Context, b: &[u8]) -> Poll<std::io::Result<usize>> { if self.0.len() + b.len() > self.1 { return Poll::Ready(Err(std::io::Error::other(self.2.clone()))) } self.0.extend_from_slice(b); Poll::Ready(Ok(b.len())) }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context) -> Poll<std::io::Result<()>> { Poll::Ready(Ok(())) } fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context) -> Poll<std::io::Result<()>> { Poll::Ready(Ok(())) }
}

pub async fn read_text(r: &dyn Remote, f: &str) -> E<Value> {
    let st = must(r, f).await?; if st.size > 2 << 20 { return Err(too_big()) }
    let b = bytes(r, f).await?; if b.contains(&0) { return Err(tr!("Non è un file di testo UTF-8: scaricalo")) }
    Ok(json!({ "text": String::from_utf8(b).map_err(|_| tr!("Non è un file di testo UTF-8: scaricalo"))?, "mtime": st.mtime }))
}
/// Salva mantenendo permessi e proprietario (riscrive lo stesso file) e lascia una copia .bak del contenuto di prima.
pub async fn write_text(r: &dyn Remote, f: &str, text: &str, mtime: i64, backup: bool) -> E<Value> {
    let st = must(r, f).await?; if st.mtime != mtime { return Err(tr!("Il file è cambiato sul server mentre lo modificavi: riaprilo per non perdere le altre modifiche")) } let mut bak = Value::Null;
    if backup {
        let old = bytes(r, f).await?; let b = format!("{f}.bak-{}", vault::stamp()); r.put(&b, &mut &old[..], old.len() as u64, true, Some(if st.mode == 0 { 0o600 } else { st.mode & 0o777 })).await?;
        if must(r, &b).await?.size != old.len() as u64 { return Err(tr!("Copia di backup incompleta: file non modificato")) } bak = json!(b)
    }
    r.put(f, &mut text.as_bytes(), text.len() as u64, false, None).await?; Ok(json!({ "mtime": must(r, f).await?.mtime, "backup": bak }))
}
pub async fn rename(r: &dyn Remote, a: &str, b: &str) -> E<()> { if r.stat(b).await?.is_some() { return Err(tr!("Esiste già un elemento con questo nome")) } r.rename(a, b).await }

/// I nomi arrivano dal server: si puliscono, così non possono uscire dalla cartella scelta né essere non validi su Windows.
pub fn safe_name(n: &str) -> String {
    let mut c: String = n.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32 { '_' } else { c }).collect(); let t = c.trim_end_matches(['.', ' ']).len(); if t < c.len() { c.truncate(t); c.push('_') }
    let stem = c.split('.').next().unwrap_or("").to_lowercase(); let device = matches!(&*stem, "con" | "prn" | "aux" | "nul") || stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()); if c.is_empty() || device { format!("_{c}") } else { c }
}

/// Conta i byte che passano e lo dice all'interfaccia, al massimo dieci volte al secondo.
struct Meter<T> { app: &'static App, id: String, name: String, total: u64, done: u64, last: Option<Instant>, io: T }
impl<T> Meter<T> { fn add(&mut self, n: usize) { self.done += n as u64; if self.done >= self.total || self.last.is_none_or(|l| l.elapsed().as_millis() > 100) { self.last = Some(Instant::now()); self.app.send("main", "transfer", json!({ "id": self.id, "name": self.name, "done": self.done, "total": self.total })) } } }
impl<T: AsyncRead + Unpin> AsyncRead for Meter<T> { fn poll_read(mut self: Pin<&mut Self>, c: &mut Context, b: &mut ReadBuf) -> Poll<std::io::Result<()>> { let n = b.filled().len(); let r = Pin::new(&mut self.io).poll_read(c, b); let k = b.filled().len() - n; if k > 0 { self.add(k) } r } }
impl<T: AsyncWrite + Unpin> AsyncWrite for Meter<T> {
    fn poll_write(mut self: Pin<&mut Self>, c: &mut Context, b: &[u8]) -> Poll<std::io::Result<usize>> { let r = Pin::new(&mut self.io).poll_write(c, b); if let Poll::Ready(Ok(n)) = r { self.add(n) } r }
    fn poll_flush(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<std::io::Result<()>> { Pin::new(&mut self.io).poll_flush(c) } fn poll_shutdown(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<std::io::Result<()>> { Pin::new(&mut self.io).poll_shutdown(c) }
}
fn meter<T>(app: &'static App, id: &str, name: &str, total: u64, io: T) -> Meter<T> { Meter { app, id: id.into(), name: name.into(), total, done: 0, last: None, io } }
/// Chiede una volta sola se si può scrivere sopra ai file che ci sono già.
pub async fn may_overwrite(app: &App, r: &dyn Remote, dir: &str, names: &[String]) -> E<bool> {
    let mut clash = vec![]; for n in names { if r.stat(&join(dir, n)).await?.is_some() { clash.push(n.clone()) } }
    Ok(clash.is_empty() || app.confirm(tr!("Sovrascrivere?"), tr!("Esistono già sul server:\n{0}", clash.iter().take(15).cloned().collect::<Vec<_>>().join("\n")), tr!("Sovrascrivi"), true).await)
}
pub async fn upload(app: &'static App, id: &str, r: &dyn Remote, locals: Vec<PathBuf>, dir: &str) -> E<usize> {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned(); if !may_overwrite(app, r, dir, &locals.iter().map(|p| name(p)).collect::<Vec<_>>()).await? { return Ok(0) }
    let mut todo: Vec<(PathBuf, String)> = locals.into_iter().rev().map(|p| { let n = join(dir, &name(&p)); (p, n) }).collect(); let mut n = 0; let e = |e: std::io::Error| e.to_string();
    while let Some((l, to)) = todo.pop() {
        let st = tokio::fs::metadata(&l).await.map_err(e)?;
        if st.is_dir() { if r.stat(&to).await?.is_none() { r.mkdir(&to).await? } let mut d = tokio::fs::read_dir(&l).await.map_err(e)?; while let Some(x) = d.next_entry().await.map_err(e)? { todo.push((x.path(), join(&to, &x.file_name().to_string_lossy()))) } continue }
        let f = tokio::fs::File::open(&l).await.map_err(e)?; r.put(&to, &mut meter(app, id, &name(&l), st.len(), f), st.len(), false, None).await?; n += 1
    }
    Ok(n)
}
pub async fn download(app: &'static App, id: &str, r: &dyn Remote, remote: &str, local: PathBuf) -> E<usize> {
    let e = |e: std::io::Error| e.to_string(); let mut todo = vec![(remote.to_string(), local, must(r, remote).await?)]; let mut n = 0;
    while let Some((from, to, st)) = todo.pop() {
        if st.dir { tokio::fs::create_dir_all(&to).await.map_err(e)?; for x in list(r, &from).await?.into_iter().rev() { if !(x.link && x.dir) { todo.push((join(&from, &x.name), to.join(safe_name(&x.name)), x)) } } continue }
        // Finché non è completo resta con un altro nome.
        let part = PathBuf::from(format!("{}.parziale", to.display())); let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let done = async { let mut w = meter(app, id, &name, st.size, tokio::fs::File::create(&part).await.map_err(e)?); r.get(&from, &mut w).await?; w.shutdown().await.map_err(e) }.await;
        if let Err(m) = done { let _ = tokio::fs::remove_file(&part).await; return Err(m) } tokio::fs::rename(&part, &to).await.map_err(e)?; n += 1
    }
    Ok(n)
}

// ---------- file trascinati nella finestra ----------
/// La finestra dà il contenuto dei file, non il percorso: arrivano a pezzi, e chi scrive aspetta chi legge.
#[derive(Default)]
pub struct Drops(Mutex<HashMap<String, Drop>>);
struct Drop { w: DuplexStream, job: JoinHandle<E<()>>, left: u64 }
impl Drops {
    pub fn start(&self, app: &'static App, tab: String, r: Arc<dyn Remote>, to: String, size: u64) -> String {
        let (w, rd) = tokio::io::duplex(1 << 20); let id = uuid::Uuid::new_v4().to_string(); let job = tokio::spawn(async move { let n = base(&to).to_string(); r.put(&to, &mut meter(app, &tab, &n, size, rd), size, false, None).await });
        self.0.lock().unwrap().insert(id.clone(), Drop { w, job, left: size }); id
    }
    pub async fn chunk(&self, id: &str, b: &[u8]) -> E<()> { let mut d = self.0.lock().unwrap().remove(id).ok_or_else(crate::app::invalid)?; if d.w.write_all(b).await.is_err() { return Err(d.job.await.map_err(|e| e.to_string())?.err().unwrap_or_else(|| tr!("Connessione interrotta"))) } d.left = d.left.saturating_sub(b.len() as u64); self.0.lock().unwrap().insert(id.into(), d); Ok(()) }
    pub async fn end(&self, id: &str) -> E<()> { let Drop { w, job, left } = self.0.lock().unwrap().remove(id).ok_or_else(crate::app::invalid)?; drop(w); job.await.map_err(|e| e.to_string())??; if left > 0 { return Err(tr!("Il file è più corto del previsto: caricamento annullato")) } Ok(()) }
}

#[cfg(test)]
mod tests { use super::*;
    #[tokio::test] async fn tetto() { let mut c = Cap(vec![], 10, "troppo".into()); copy(&mut &[1u8; 10][..], &mut c).await.unwrap(); assert_eq!(copy(&mut &[1u8; 1][..], &mut c).await, Err("troppo".into())); assert_eq!(c.0.len(), 10) }
    #[test] fn nomi() {
        for (a, b) in [("../../x", ".._.._x"), ("a:b", "a_b"), ("con.txt", "_con.txt"), ("fine. ", "fine_"), ("..", "_"), ("", "_"), ("com1", "_com1"), ("comune", "comune")] { assert_eq!(safe_name(a), b, "{a}") }
        let mut l = vec!["file10", "File2", "a", "B"]; l.sort_by(|a, b| natural(a, b)); assert_eq!(l, ["a", "B", "File2", "file10"]); assert_eq!((join("/", "a"), join("/x/", "a"), base("/x/y/")), ("/a".into(), "/x/a".into(), "y"))
    }
}
