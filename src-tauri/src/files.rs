//! File panel: the same operations for SFTP, FTP and S3. Each remote store only says how to read and write.
use crate::{
    pending::{BEFORE, Books, Op, PARTIAL, Place, Step, digest},
    ssh::{Boxed, Link},
    steady::Steady,
    tr,
    transfer::inside,
    vault,
};
use async_trait::async_trait;
use futures_util::future::BoxFuture;
use russh_sftp::{
    client::{Config, RawSftpSession, SftpSession, error::Error as SftpError, fs::File},
    protocol::{FileAttributes, OpenFlags, Packet, StatusCode},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::OnceCell,
    time::{sleep, timeout},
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
    /** SFTP only: user and group, by number. */
    #[serde(skip)]
    pub ids: Option<(u32, u32)>,
    /** A pipe, a socket, a device, or a link that leads nowhere. Opening a pipe blocks the server's whole channel. */
    #[serde(skip)]
    pub special: bool,
    /** S3 only: the mark of this very content, for replacing exactly that. */
    #[serde(skip)]
    pub tag: String,
}
impl Entry {
    /// Is this still what the user was shown? Some stores write the same mark in two ways.
    pub fn still(&self, now: &Self) -> bool {
        let marked = !self.tag.is_empty() && self.tag == now.tag;
        marked || (self.dir, self.size, self.mtime) == (now.dir, now.size, now.mtime)
    }
}
/// What a file or folder gets besides its content. `None`: whatever the server gives.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Look {
    pub ids: Option<(u32, u32)>,
    pub mode: Option<u32>,
    pub mtime: Option<i64>,
    /// It already has its name for good: on Windows too it may become one that nobody may write.
    pub last: bool,
}
/// Why a rename didn't work.
#[derive(Debug, PartialEq)]
pub enum Stuck {
    /// The server said no and nothing has changed. `disk`: the two places may be on different disks.
    Refused { why: String, disk: bool },
    /// The answer never arrived: it may have happened all the same.
    Unknown(String),
}
impl From<String> for Stuck {
    fn from(why: String) -> Self {
        Self::Refused { why, disk: false }
    }
}
impl From<Stuck> for String {
    fn from(s: Stuck) -> Self {
        match s {
            Stuck::Refused { why, .. } => why,
            Stuck::Unknown(why) => tr!("{0}. Non so se il server l'ha fatto: ricarica l'elenco e controlla", why),
        }
    }
}
pub type Src<'a> = &'a mut (dyn AsyncRead + Send + Unpin);
pub type Dst<'a> = &'a mut (dyn AsyncWrite + Send + Unpin);
type E<T> = Result<T, String>;

#[async_trait]
pub trait Remote: Send + Sync {
    async fn home(&self) -> E<String>;
    /// Where the session leads, as `ident::target` says.
    fn server(&self) -> String {
        String::new()
    }
    async fn list(&self, dir: &str) -> E<Vec<Entry>>;
    /// Like `list`, for whoever goes down into the folders: there a link must not pass for a folder, or deleting would
    /// empty what it leads to.
    async fn descend(&self, dir: &str) -> E<Vec<Entry>> {
        self.list(dir).await
    }
    /// When something in this folder was made, removed or renamed for the last time, in seconds; if the folder is gone, a
    /// time that never was. `None`: only a new list would tell.
    async fn touched(&self, _dir: &str) -> E<Option<i64>> {
        Ok(None)
    }
    /// None = it doesn't exist.
    async fn stat(&self, f: &str) -> E<Option<Entry>>;
    /// `was`: the file as it was listed. Another one has its name by now if somebody has put a link there, and that one
    /// may be nobody's business: only the open file tells.
    async fn get(&self, f: &str, was: Option<&Entry>, to: Dst<'_>) -> E<()>;
    /// `fresh`: only if the file isn't there yet. `mode`: permissions of a new file.
    async fn put(&self, f: &str, from: Src<'_>, size: u64, fresh: bool, mode: Option<u32>) -> E<()>;
    /// Writes a whole file in its place. `old`: what is there and may go; `None`: nothing is there. A server that can do
    /// that makes sure of it itself, at the moment in which the file gets its name.
    async fn put_over(&self, f: &str, from: Src<'_>, size: u64, _old: Option<&Entry>) -> E<()> {
        self.put(f, from, size, false, None).await
    }
    async fn mkdir(&self, d: &str) -> E<()>;
    /// To a free name. Some servers replace what is there without a word: whoever calls looks first.
    async fn rename(&self, a: &str, b: &str) -> Result<(), Stuck>;
    async fn remove(&self, f: &str, dir: bool) -> E<()>;
    async fn close(&self) {}
    /// True if `put` shows the file only when it is complete (S3).
    fn whole(&self) -> bool {
        false
    }
    /// A store of its own, like an S3 bucket: it is only deleted when it is empty.
    fn is_store(&self, _path: &str) -> bool {
        false
    }
    /// Size of a file just written; None = the server doesn't say it.
    async fn size(&self, f: &str) -> E<Option<u64>> {
        Ok(self.stat(f).await?.map(|e| e.size))
    }
    /// Like `stat`, but a link is a link and not what it points to.
    async fn lstat(&self, f: &str) -> E<Option<Entry>> {
        self.stat(f).await
    }
    /// A last look at a file that has just been looked at, right before it is replaced.
    async fn glance(&self, f: &str) -> E<Option<Entry>> {
        self.lstat(f).await
    }
    /// An entry of a list with its time to the second, where the list doesn't have it.
    async fn precise(&self, _f: &str, e: Entry) -> E<Entry> {
        Ok(e)
    }
    /// Does the server itself find something under this name? Where capitals make no difference that is more than what its
    /// list shows.
    async fn finds(&self, f: &str) -> E<bool> {
        Ok(self.lstat(f).await?.is_some())
    }
    /// The file a link leads to in the end. None = the server can't say.
    async fn resolve(&self, _f: &str) -> Option<String> {
        None
    }
    /// Creates the empty file `tmp`, which must not exist yet, to write in it; `private`: only for its owner. `old` is
    /// the file it will replace: it gets the same owner. False = not possible here (other people's files, protected
    /// folders), and nothing was left.
    async fn aside(&self, _tmp: &str, _old: Option<&Entry>, _private: bool) -> E<bool> {
        Ok(false)
    }
    /// Permissions, time and owner.
    async fn dress(&self, _f: &str, _look: &Look) -> E<()> {
        Ok(())
    }
    /// Takes the place of the file `b` in one step. False = the server doesn't do that.
    async fn replace(&self, _a: &str, _b: &str) -> Result<bool, Stuck> {
        Ok(false)
    }
    /// Can the server promise that something is on its disk, and not only in its memory?
    async fn settles(&self) -> bool {
        false
    }
    /// Waits until a file, or the names in a folder, are on the server's disk.
    async fn settle(&self, _f: &str) -> E<()> {
        Err(tr!("Il server non conferma la scrittura su disco"))
    }
    /// The server copies a file by itself, without passing from the PC. False = it can't and nothing was written.
    /// `old`: as for `put_over`.
    async fn twin(
        &self,
        _from: &str,
        _was: &Entry,
        _to: &str,
        _old: Option<&Entry>,
        _done: &(dyn Fn(u64) + Send + Sync),
    ) -> E<bool> {
        Ok(false)
    }
    /// Can `replace` take the place of a file for certain in one step? Only then may something that exists nowhere else be
    /// moved in place of another file.
    async fn trades(&self) -> bool {
        false
    }
    /// Can something get a temporary name here at all? Whoever has to try does so with the file `probe`, which is gone
    /// again afterwards unless the server can't remove.
    async fn drafts(&self, _probe: &str) -> E<bool> {
        Ok(true)
    }
    /// How many answers have never come to something that changes the server. It may still do it, after somebody has
    /// looked and found nothing: some servers have a process for every connection, and the new one doesn't wait for the
    /// one that hangs.
    fn owed(&self) -> usize {
        0
    }
    /// Does the server write its names in Latin-1? FTP finds that out from the first one it sees.
    fn latin(&self) -> bool {
        false
    }
    fn speak_latin(&self) {}
    /// Is it a Windows server? There a backslash separates folders too, and "." is a name in every one of them. Some of
    /// the others find that name so odd that they answer with an error.
    async fn windows(&self, dir: &str) -> E<bool> {
        Ok(self.lstat(&join(dir, ".\\.")).await.is_ok_and(|e| e.is_some()))
    }
    /// Do its names follow the rules of Windows? Cygwin on Windows knows backslashes, but allows every name.
    async fn drives(&self) -> bool {
        false
    }
    /// Which disk a folder is on. None = the server doesn't say.
    async fn disk(&self, _dir: &str) -> Option<Disk> {
        None
    }
    /// How many bytes one may still write in a folder. None = the server doesn't say.
    async fn room(&self, _dir: &str) -> Option<u64> {
        None
    }
    /// Announces a file too large for a single go and returns the number the server gives it. `None`: that isn't needed.
    /// `over`: it replaces another one.
    async fn announce(&self, _f: &str, _size: u64, _over: bool) -> E<Option<String>> {
        Ok(None)
    }
    /// Sends it in parts. They stay on the server, where nobody sees them, until all of them are there or somebody
    /// forgets them.
    async fn put_parts(&self, _f: &str, _number: &str, _from: Src<'_>, _size: u64, _old: Option<&Entry>) -> E<()> {
        Ok(())
    }
    /// Drops the parts of an upload that won't be completed.
    async fn forget(&self, _f: &str, _number: &str) -> E<()> {
        Ok(())
    }
    /// After an error: is it only about that file, or has the server gone?
    async fn alive(&self) -> bool {
        matches!(timeout(Duration::from_secs(15), self.home()).await, Ok(Ok(_)))
    }
}
/// The number of a file system and what else sets two apart: some systems give all of them the same number.
pub type Disk = [u64; 5];

const NAME: usize = 255;
/// Temporary name: whoever finds it after an interruption understands what it is, and the clean-up recognises it by the
/// number of the operation. A name that would become too long is shortened: nobody has to read it back.
pub fn partial(f: &str, id: &str) -> String {
    let end = format!(".{id}{PARTIAL}");
    let (dir, name) = f.split_at(f.rfind('/').map_or(0, |i| i + 1));
    format!("{dir}{}{end}", &name[..name.floor_char_boundary(NAME - end.len())])
}
/// For servers that can't rename over a file: the earlier one is moved, and goes back to its place if something goes
/// wrong. In between nothing has the name, so this is only for content that still exists where it came from.
/// `old`: what the user has agreed to replace.
pub async fn swap(r: &dyn Remote, op: &Op, tmp: &str, f: &str, old: &Entry) -> Result<(), Stuck> {
    let keep = format!("{f}.{}{BEFORE}", op.id());
    if base(&keep).len() > NAME {
        return Err(tr!("Il nome è troppo lungo per sostituire questo file in modo sicuro").into());
    }
    if let Err(e) = r.rename(f, &keep).await {
        // Windows gives a file its new name first and takes the old one away afterwards. If some program has it open, the
        // second step fails, and now it has two names.
        if matches!(e, Stuck::Refused { .. })
            && r.lstat(&keep).await.is_ok_and(|e| e.is_some())
            && !(r.lstat(f).await.is_ok_and(|e| e.is_some()) && sweep(r, &keep).await)
        {
            op.leave()
        }
        return Err(e);
    }
    let done = match r.lstat(&keep).await {
        // Since the question somebody has put a folder there: nobody has agreed to lose that.
        Ok(Some(e)) if e.dir && !e.link => Err(exists().into()),
        // Nor what somebody has written there in the last moment. Some servers give another time with another name.
        Ok(Some(e)) if e.size != old.size => Err(changed().into()),
        Ok(_) => r.rename(tmp, f).await,
        Err(e) => Err(Stuck::Unknown(e)),
    };
    // Here it is the new file that some program has open, and it has its place all the same.
    let done = match done {
        Err(Stuck::Refused { .. }) if both(r, tmp, f).await => {
            if !sweep(r, tmp).await {
                op.leave()
            }
            Ok(())
        }
        r => r,
    };
    if let Err(e) = done {
        // Without an answer the names stay as they are: the next opening of the session puts them in order.
        if matches!(e, Stuck::Unknown(_)) {
            return Err(e);
        }
        return Err(if r.rename(&keep, f).await.is_ok() {
            e
        } else {
            op.keep();
            tr!("{0}. Il file di prima è rimasto come {1}", String::from(e), base(&keep)).into()
        });
    }
    if !sweep(r, &keep).await {
        op.leave()
    }
    Ok(())
}
/// Does one file have both names? Windows gives it the new one first and takes the old one away afterwards. If some
/// program has it open the second step fails, and so does taking the new one back: the server says no, and it has two.
async fn both(r: &dyn Remote, a: &str, b: &str) -> bool {
    let look = |e: Entry| (e.size, e.mtime, e.mode, e.ids);
    match (r.lstat(a).await, r.lstat(b).await) {
        (Ok(Some(a)), Ok(Some(b))) => !a.dir && a.ids.is_some() && look(a) == look(b),
        _ => false,
    }
}
/// Gives something of the user another name, which has just been free.
pub async fn move_to(r: &dyn Remote, from: &str, to: &str) -> Result<(), Stuck> {
    // For Windows a file nobody may write is also one whose names nobody may take away: it would have two.
    let shut = if r.windows(up(from)).await? {
        r.lstat(from).await?.filter(|e| !e.dir && e.mode != 0 && e.mode & 0o200 == 0).map(|e| e.mode)
    } else {
        None
    };
    let dress = async |f: &str, mode| {
        let _ = r.dress(f, &Look { mode: Some(mode), last: true, ..Look::default() }).await;
    };
    if let Some(m) = shut {
        dress(from, m | 0o200).await
    }
    let done = r.rename(from, to).await;
    if let Some(m) = shut {
        dress(if done.is_ok() { to } else { from }, m).await
    }
    match done {
        // That can also be a copy somebody has just made there. So nothing is removed. And where capitals make no
        // difference these are one name.
        Err(e @ Stuck::Refused { .. }) if from.to_lowercase() != to.to_lowercase() && both(r, from, to).await => Err(
            tr!("{0}. Forse un programma lo tiene aperto, e adesso ha due nomi: controlla {1}", String::from(e), to)
                .into(),
        ),
        r => r,
    }
}
/// Removes something temporary, folders with their content included. False = it may still be there.
pub async fn sweep(r: &dyn Remote, f: &str) -> bool {
    for wait in [0, 300, 1000] {
        sleep(Duration::from_millis(wait)).await;
        match r.lstat(f).await {
            Ok(None) => return true,
            Ok(Some(e)) if clear(r, f, e.dir && !e.link).await.is_ok() => return true,
            // The server doesn't list everything, so it isn't known whether this is a link. It is ours in any case.
            Err(e) if e == incomplete() && clear(r, f, false).await.is_ok() => return true,
            _ if !r.alive().await => return false,
            _ => {}
        }
    }
    false
}
/// Where a folder really is. A server removes only by path, and whoever may write in a folder can put a link in its place
/// after it has been listed: from then on the path leads somewhere else.
pub struct Home {
    path: String,
    real: Option<String>,
}
impl Home {
    pub async fn of(r: &dyn Remote, path: &str) -> Self {
        Self { real: r.resolve(path).await, path: path.trim_end_matches('/').into() }
    }
    /// `dir` is this folder or one below it. Between this look and the removal there is still a moment, but not the
    /// minutes a question can stay open.
    pub async fn check(&self, r: &dyn Remote, dir: &str) -> E<()> {
        let Some(real) = &self.real else { return Ok(()) };
        let want = format!("{}{}", real.trim_end_matches('/'), &dir.trim_end_matches('/')[self.path.len()..]);
        match r.resolve(dir).await {
            Some(now) if now.trim_end_matches('/') == want => Ok(()),
            Some(_) => Err(tr!("{0} adesso porta in un'altra cartella: lì non tocco niente", dir)),
            None => Err(missing()),
        }
    }
    /// It may already have the permissions of a folder nobody writes in. Only after a refusal: this too goes through a
    /// link.
    async fn open(&self, r: &dyn Remote, dir: &str) -> E<()> {
        self.check(r, dir).await?;
        r.dress(dir, &Look { mode: Some(0o700), ..Look::default() }).await?;
        self.check(r, dir).await
    }
    /// Removes something in a temporary folder.
    async fn remove(&self, r: &dyn Remote, f: &str, dir: bool) -> E<()> {
        self.check(r, up(f)).await?;
        if r.remove(f, dir).await.is_ok() {
            return Ok(());
        }
        self.open(r, up(f)).await?;
        r.remove(f, dir).await
    }
}
async fn clear(r: &dyn Remote, f: &str, dir: bool) -> E<()> {
    if !dir {
        return r.remove(f, false).await;
    }
    // From above for the list, from below to remove. Links are removed as links.
    let home = Home::of(r, up(f)).await;
    let mut folders = vec![f.to_string()];
    let mut i = 0;
    while i < folders.len() {
        let d = folders[i].clone();
        let l = match list(r, &d).await {
            Ok(l) => l,
            Err(_) => {
                home.open(r, &d).await?;
                list(r, &d).await?
            }
        };
        for e in l {
            let x = join(&d, &e.name);
            if e.dir && !e.link { folders.push(x) } else { home.remove(r, &x, false).await? }
        }
        i += 1
    }
    for d in folders[1..].iter().rev() {
        home.remove(r, d, true).await?
    }
    // The folder this one is in belongs to the user: its permissions stay as they are.
    home.check(r, up(f)).await?;
    r.remove(f, true).await
}
pub fn join(d: &str, n: &str) -> String {
    format!("{}/{n}", d.trim_end_matches('/'))
}
pub fn base(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)
}
/// The folder a path is in.
pub fn up(p: &str) -> &str {
    match p.trim_end_matches('/').rfind('/') {
        None | Some(0) => "/",
        Some(i) => &p[..i],
    }
}
/// Then a folder can't be copied or removed as a whole: nobody knows what isn't in the list.
pub fn incomplete() -> String {
    tr!("Il server non elenca tutto quello che c'è in questa cartella")
}
pub fn missing() -> String {
    tr!("File o cartella non trovati")
}
pub fn denied() -> String {
    tr!("Permesso negato")
}
/// Every further file would only end the same way.
pub fn full() -> String {
    tr!("Sul server non c'è più spazio")
}
pub fn no_room() -> String {
    tr!("Sul server non c'è abbastanza spazio per questo file")
}
pub fn full_here() -> String {
    tr!("Su questo PC non c'è più spazio")
}
/// Why something couldn't be written, here or there.
pub fn written(e: std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        StorageFull | QuotaExceeded => full_here(),
        _ => Some(e.to_string()).filter(|t| !matches!(&**t, "" | "Failure")).unwrap_or_else(no_reason),
    }
}
/// OpenSSH has only one word for everything it has none for.
pub fn no_reason() -> String {
    tr!("Il server risponde solo \"Failure\", senza motivo: forse lo spazio è finito o il disco è in sola lettura")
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
    door: Door,
    second: tokio::sync::Mutex<Second>,
    /// The temporary files, open from the moment they are made until they get their place: content and permissions go to
    /// them and not to their names, where somebody may have put a link by then.
    open: Mutex<HashMap<String, File>>,
    windows: OnceCell<bool>,
}
/// Where a channel to the server's files comes from.
pub enum Door {
    Ssh(Arc<Link>),
    #[cfg(test)]
    Test(Box<dyn Fn() -> E<Boxed> + Send + Sync>),
}
impl Door {
    async fn open(&self) -> E<Boxed> {
        match self {
            Self::Ssh(link) => {
                let no = |e: russh::Error| tr!("Il server non offre SFTP: {0}", e);
                let c = link.h.channel_open_session().await.map_err(no)?;
                c.request_subsystem(true, "sftp").await.map_err(no)?;
                Ok(Box::new(c.into_stream()))
            }
            #[cfg(test)]
            Self::Test(start) => start(),
        }
    }
}
/// A second channel to the same server, opened when it is first needed. While a server copies a file by itself it
/// answers nothing else on that channel, and the library offers neither the copy nor the list of what the server can do.
enum Second {
    New,
    Refused,
    Open(Arc<Raw>),
}
struct Raw {
    s: RawSftpSession,
    copies: bool,
    settles: bool,
    /// It says how long its answers may be. OpenSSH does so since 8.5.
    limits: bool,
}
fn say(e: SftpError) -> String {
    match &e {
        SftpError::Status(s) if s.status_code == StatusCode::PermissionDenied => denied(),
        SftpError::Status(s) if s.status_code == StatusCode::NoSuchFile => missing(),
        // OpenSSH has only this word for everything else, whatever the reason.
        SftpError::Status(s) if s.status_code == StatusCode::Failure && matches!(&*s.error_message, "" | "Failure") => {
            no_reason()
        }
        SftpError::Status(s) if !s.error_message.is_empty() => s.error_message.clone(),
        SftpError::UnexpectedBehavior(_) | SftpError::IO(_) => tr!("Connessione interrotta"),
        _ => e.to_string(),
    }
}
/// Did the server answer? Only then is it certain that nothing has happened.
fn stuck(e: SftpError) -> Stuck {
    match &e {
        SftpError::Status(s) if !matches!(s.status_code, StatusCode::NoConnection | StatusCode::ConnectionLost) => {
            // Servers have no word of their own for "that is another disk": it is a plain failure.
            Stuck::Refused { disk: s.status_code == StatusCode::Failure, why: say(e) }
        }
        _ => Stuck::Unknown(say(e)),
    }
}
fn no_right(e: &SftpError) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == StatusCode::PermissionDenied)
}
fn entry(name: &str, a: &FileAttributes) -> Entry {
    let m = a.permissions.unwrap_or(0);
    let kind = m & 0o170000;
    Entry {
        name: name.into(),
        dir: kind == 0o040000,
        link: kind == 0o120000,
        size: a.size.unwrap_or(0),
        mtime: a.mtime.unwrap_or(0) as i64,
        mode: m & 0o7777,
        ids: a.uid.zip(a.gid),
        special: !matches!(kind, 0 | 0o040000 | 0o100000 | 0o120000),
        ..Entry::default()
    }
}
/// Is the open file the one that was listed? A server that says neither whose it is nor who may read it says nothing here.
///
/// What may be read by more people than the list said gives nothing away: Windows' OpenSSH says 0666 or 0444 of every open
/// file, whatever it shows in its lists.
fn same(now: &FileAttributes, was: &Entry) -> E<()> {
    let owner = now.uid.zip(now.gid).is_some_and(|i| was.ids.is_some_and(|w| w != i));
    if owner || was.mode != 0 && now.permissions.is_some_and(|m| was.mode & !m & 0o444 != 0) {
        return Err(tr!("Al posto di questo file adesso ce n'è un altro: non l'ho letto"));
    }
    Ok(())
}
impl Raw {
    /// How much is copied by one request: the server has to answer within `WAIT`, and in between one can stop.
    const PIECE: u64 = 64 << 20;
    const WAIT: u64 = 300;

    async fn open(door: &Door) -> Option<Self> {
        let config = Config { request_timeout_secs: Self::WAIT, ..Config::default() };
        let s = RawSftpSession::new_with_config(door.open().await.ok()?, config);
        let can = s.init().await.ok()?.extensions;
        let has = |n: &str| can.get(n).is_some_and(|v| v == "1");
        Some(Self { copies: has("copy-data"), settles: has("fsync@openssh.com"), limits: has("limits@openssh.com"), s })
    }
    async fn copy(&self, from: &str, was: &Entry, to: &str, done: &(dyn Fn(u64) + Send + Sync)) -> E<bool> {
        let none = FileAttributes::empty;
        let Ok(a) = self.s.open(from, OpenFlags::READ, none()).await else { return Ok(false) };
        let seen = self.s.fstat(a.handle.clone()).await.map_err(say)?.attrs;
        same(&seen, was)?;
        // A size of 0 can also mean that the server doesn't know it (/proc): only reading tells.
        let Some(size) = seen.size.filter(|n| *n > 0) else {
            self.s.close(a.handle).await.map_err(say)?;
            return Ok(false);
        };
        // It is open already, for `aside`. Where that is once too often, it is written there.
        let Ok(b) = self.s.open(to, OpenFlags::WRITE, none()).await else {
            self.s.close(a.handle).await.map_err(say)?;
            return Ok(false);
        };
        // The temporary file is still empty. Something else under its name is a link somebody has put there.
        if self.s.fstat(b.handle.clone()).await.map_err(say)?.attrs.size.is_some_and(|n| n > 0) {
            return Err(tr!("Al posto del file provvisorio ce n'è un altro: non ci ho scritto"));
        }
        let mut off = 0;
        while off < size {
            let n = Self::PIECE.min(size - off);
            let ask = russh_sftp::ser::to_bytes(&(&a.handle, off, n, &b.handle, off)).map_err(|e| e.to_string())?;
            let answer = self.s.extended("copy-data", ask.to_vec()).await.map_err(say)?;
            let good = matches!(&answer, Packet::Status(s) if s.status_code == StatusCode::Ok);
            let there = self.s.fstat(b.handle.clone()).await.map_err(say)?.attrs.size;
            if !good && off == 0 && there == Some(0) {
                self.s.close(a.handle).await.map_err(say)?;
                self.s.close(b.handle).await.map_err(say)?;
                return Ok(false);
            }
            // OpenSSH up to 10.6 says OK even if the last 64 KB didn't fit on the disk. The next piece would then leave
            // a hole of zeros, and the size at the end would be right.
            if !good || there != Some(off + n) {
                return Err(tr!("Il file sul server non è completo: copia annullata"));
            }
            off += n;
            // After every piece, and not only at the end: a wait that long looks as if nothing happened any more.
            if self.settles {
                self.s.fsync(b.handle.clone()).await.map_err(say)?;
            }
            done(off)
        }
        self.s.close(b.handle).await.map_err(say)?;
        self.s.close(a.handle).await.map_err(say)?;
        Ok(true)
    }
}
impl Sftp {
    /// The open file with this temporary name. Whoever doesn't put it back closes it.
    fn kept(&self, f: &str) -> Option<File> {
        self.open.lock().unwrap().remove(f)
    }
    fn keep(&self, f: &str, w: File) {
        self.open.lock().unwrap().insert(f.into(), w);
    }
    /// All those at `root` or below it.
    fn under(&self, root: &str) -> Vec<File> {
        self.open.lock().unwrap().extract_if(|f, _| inside(f, root)).map(|x| x.1).collect()
    }
    /// Before something temporary gets its name: this is the last moment in which the server can say that it couldn't
    /// write everything.
    async fn shut(&self, root: &str) -> E<()> {
        for w in self.under(root) {
            w.close().await.map_err(written)?
        }
        Ok(())
    }
    /// Writes the open file `f`. Meanwhile the second channel has the server put on its disk what is there already: on the
    /// first one everything would wait for that, also what is still to be written.
    async fn fill(&self, f: &str, from: Src<'_>, to: &mut File) -> E<()> {
        let twin = OnceCell::new();
        let open = async || {
            let x = self.second().await.filter(|x| x.settles).ok_or(())?;
            let w = x.s.open(f, OpenFlags::WRITE, FileAttributes::empty()).await.map_err(drop)?;
            Ok::<_, ()>((x, w.handle))
        };
        let settle = || -> BoxFuture<bool> {
            Box::pin(async {
                let Ok((x, w)) = twin.get_or_try_init(open).await else { return false };
                x.s.fsync(w.clone()).await.is_ok()
            })
        };
        let mut unfinished = Unfinished(self, true);
        let r = copy(from, &mut Steady::new(to, settle)).await;
        unfinished.1 = match twin.get() {
            Some((x, w)) => x.s.close(w.clone()).await.is_err(),
            None => false,
        };
        r
    }
    /// Permissions, times and owner go to the open file. A folder is opened like a file for this, and if in that moment
    /// somebody puts a link in its place, what is open doesn't look like what was there.
    async fn set(&self, f: &str, a: FileAttributes) -> E<()> {
        if let Some(w) = self.kept(f) {
            let done = w.set_metadata(a).await.map_err(say);
            self.keep(f, w);
            return done;
        }
        let there = self.s.symlink_metadata(f).await.map_err(say)?;
        // Windows says of an open file that everybody may read it, whatever it says of its name.
        let windows = self.windows(".").await?;
        let look = |x: &FileAttributes| (x.uid, x.gid, x.permissions.filter(|_| !windows), x.mtime);
        let e = entry("", &there);
        if e.link || e.special {
            return Err(link());
        }
        match self.s.open(f).await {
            Ok(d) if look(&d.metadata().await.map_err(say)?) == look(&there) => d.set_metadata(a).await.map_err(say),
            Ok(_) => Err(link()),
            // One that may not be read, or a server that opens no folders.
            Err(_) => self.s.set_metadata(f, a).await.map_err(say),
        }
    }
    async fn second(&self) -> Option<Arc<Raw>> {
        let mut s = self.second.lock().await;
        if matches!(*s, Second::New) {
            let raw = timeout(Duration::from_secs(20), Raw::open(&self.door)).await.ok().flatten();
            *s = raw.map_or(Second::Refused, |r| Second::Open(Arc::new(r)))
        }
        if let Second::Open(r) = &*s { Some(r.clone()) } else { None }
    }
    pub async fn open(door: Door) -> E<Self> {
        // As many blocks on their way as OpenSSH: over a distant line the speed depends on this.
        let config = Config { max_concurrent_writes: 64, request_timeout_secs: 60, ..Config::default() };
        let s = SftpSession::new_with_config(door.open().await?, config)
            .await
            .map_err(|e| tr!("Il server non offre SFTP: {0}", e))?;
        s.set_timeout(60);
        Ok(Self { s, door, second: Second::New.into(), open: Mutex::default(), windows: OnceCell::new() })
    }
    /// OpenSSH for Windows up to 8.1 replaces a file by removing it first and renaming then. If the second step fails, or
    /// the PC stops in between, neither the earlier file nor the new one is left. Whoever can't be asked counts as one.
    async fn removes_first(&self) -> E<bool> {
        Ok(self.windows(".").await? && !self.second().await.is_some_and(|x| x.limits))
    }
}

#[async_trait]
impl Remote for Sftp {
    async fn home(&self) -> E<String> {
        self.s.canonicalize(".").await.map(|p| p.to_string()).map_err(say)
    }
    fn server(&self) -> String {
        match &self.door {
            Door::Ssh(link) => link.place.clone(),
            #[cfg(test)]
            Door::Test(_) => String::new(),
        }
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
                Err(_) => Entry { special: true, ..e },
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
    async fn get(&self, f: &str, was: Option<&Entry>, to: Dst<'_>) -> E<()> {
        let mut r = self.s.open(f).await.map_err(say)?;
        if let Some(was) = was {
            same(&r.metadata().await.map_err(say)?, was)?
        }
        copy(&mut r, to).await?;
        let _ = r.close().await;
        Ok(())
    }
    async fn put(&self, f: &str, from: Src<'_>, _: u64, fresh: bool, mode: Option<u32>) -> E<()> {
        // `aside` has made this one, and nothing else can have its place.
        if let Some(mut w) = self.kept(f) {
            self.fill(f, from, &mut w).await?;
            self.keep(f, w);
            return Ok(());
        }
        let how = if fresh { OpenFlags::EXCLUDE } else { OpenFlags::TRUNCATE };
        let a = FileAttributes { permissions: mode, ..FileAttributes::empty() };
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | how;
        let mut w = self.s.open_with_flags_and_attributes(f, flags, a).await.map_err(say)?;
        self.fill(f, from, &mut w).await?;
        w.close().await.map_err(written)
    }
    async fn size(&self, f: &str) -> E<Option<u64>> {
        let Some(w) = self.kept(f) else { return Ok(self.stat(f).await?.map(|e| e.size)) };
        let now = w.metadata().await;
        self.keep(f, w);
        Ok(now.map_err(say)?.size)
    }
    async fn mkdir(&self, d: &str) -> E<()> {
        self.s.create_dir(d).await.map_err(say)
    }
    async fn rename(&self, a: &str, b: &str) -> Result<(), Stuck> {
        self.shut(a).await?;
        self.s.rename(a, b).await.map_err(stuck)
    }
    async fn replace(&self, a: &str, b: &str) -> Result<bool, Stuck> {
        self.shut(a).await?;
        if self.removes_first().await.map_err(Stuck::Unknown)? {
            return Ok(false);
        }
        self.s.posix_rename(a, b).await.map_err(stuck)
    }
    async fn remove(&self, f: &str, dir: bool) -> E<()> {
        if !dir {
            drop(self.kept(f));
            return self.s.remove_file(f).await.map_err(say);
        }
        self.s.remove_dir(f).await.map_err(|e| {
            if matches!(&e, SftpError::Status(s) if s.status_code == StatusCode::Failure) {
                tr!("La cartella non è vuota")
            } else {
                say(e)
            }
        })?;
        drop(self.under(f));
        Ok(())
    }
    async fn close(&self) {
        *self.second.lock().await = Second::Refused;
        let _ = self.s.close().await;
    }
    async fn lstat(&self, f: &str) -> E<Option<Entry>> {
        match self.s.symlink_metadata(f).await {
            Ok(a) => Ok(Some(entry(base(f), &a))),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => {
                // Somebody has removed it: then it must not take up room on the server any more.
                drop(self.under(f));
                Ok(None)
            }
            Err(e) => Err(say(e)),
        }
    }
    async fn touched(&self, dir: &str) -> E<Option<i64>> {
        Ok(Some(self.stat(dir).await?.map_or(-1, |e| e.mtime)))
    }
    async fn resolve(&self, f: &str) -> Option<String> {
        self.s.canonicalize(f).await.ok().map(|p| p.to_string())
    }
    async fn aside(&self, tmp: &str, old: Option<&Entry>, private: bool) -> E<bool> {
        if old.is_some_and(|o| o.link || o.mode & 0o222 == 0) {
            return Ok(false);
        }
        let mut a = FileAttributes::empty();
        if private || old.is_some() {
            a.permissions = Some(0o600)
        }
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        let w = match self.s.open_with_flags_and_attributes(tmp, flags, a).await {
            Ok(w) => w,
            Err(e) if no_right(&e) => return Ok(false),
            Err(e) => return Err(say(e)),
        };
        // The owner must stay the same. It is given to the open file: under its name there may be a link by now.
        let mut kept = Ok(());
        if let Some(ids) = old.and_then(|o| o.ids) {
            let now = w.metadata().await.map_err(say)?;
            if now.uid.zip(now.gid) != Some(ids) {
                let a = FileAttributes { uid: Some(ids.0), gid: Some(ids.1), ..FileAttributes::empty() };
                kept = w.set_metadata(a).await.map_err(say)
            }
        }
        if let Err(e) = kept {
            drop(w);
            self.s.remove_file(tmp).await.map_err(|_| e)?;
            return Ok(false);
        }
        self.keep(tmp, w);
        Ok(true)
    }
    async fn dress(&self, f: &str, look: &Look) -> E<()> {
        // For Windows a file nobody may write is one that can't be renamed or removed either.
        let windows = !look.last && look.mode.is_some_and(|m| m & 0o200 == 0) && self.windows(".").await?;
        let look = &Look { mode: look.mode.map(|m| if windows { m | 0o200 } else { m }), ..look.clone() };
        // First the owner: changing it takes away some of the permissions.
        if let Some((uid, gid)) = look.ids {
            self.set(f, FileAttributes { uid: Some(uid), gid: Some(gid), ..FileAttributes::empty() }).await?
        }
        if look.mode.is_none() && look.mtime.is_none() {
            return Ok(());
        }
        let time = look.mtime.and_then(|t| u32::try_from(t).ok());
        self.set(f, FileAttributes { permissions: look.mode, atime: time, mtime: time, ..FileAttributes::empty() })
            .await
    }
    async fn settles(&self) -> bool {
        self.second().await.is_some_and(|x| x.settles)
    }
    /// OpenSSH opens a folder for reading like a file, and that is enough to have its names written to the disk.
    /// A temporary file is finished with that, and it isn't kept open any longer: in a large folder there are thousands.
    async fn settle(&self, f: &str) -> E<()> {
        let w = match self.kept(f) {
            Some(w) => w,
            // Windows puts only what is open for writing on the disk, also a folder. For the rest its server answers OK
            // without having done anything.
            None if self.windows(".").await? => self.s.open_with_flags(f, OpenFlags::WRITE).await.map_err(say)?,
            None => self.s.open(f).await.map_err(say)?,
        };
        w.sync_all().await.map_err(say)?;
        w.close().await.map_err(written)
    }
    /// Without the extension the library says no by itself, and with it the server refuses these names.
    async fn trades(&self) -> bool {
        !matches!(self.s.posix_rename("", "").await, Ok(false)) && self.removes_first().await.is_ok_and(|r| !r)
    }
    async fn twin(
        &self,
        from: &str,
        was: &Entry,
        to: &str,
        _: Option<&Entry>,
        done: &(dyn Fn(u64) + Send + Sync),
    ) -> E<bool> {
        let Some(x) = self.second().await.filter(|x| x.copies) else { return Ok(false) };
        // Whoever stops waiting leaves the server copying: that channel is given up, and with it the copy ends.
        let mut unfinished = Unfinished(self, true);
        let r = x.copy(from, was, to, done).await;
        unfinished.1 = r.is_err();
        r
    }
    async fn windows(&self, _: &str) -> E<bool> {
        let look = async || match self.s.symlink_metadata("./.\\.").await {
            Ok(_) => Ok(true),
            Err(e) => match stuck(e) {
                Stuck::Refused { .. } => Ok(false),
                Stuck::Unknown(why) => Err(why),
            },
        };
        self.windows.get_or_try_init(look).await.copied()
    }
    /// Who is kept in a folder of his own sees no drive. But only Cygwin gives every file an owner with a number of his own:
    /// OpenSSH for Windows always says 0.
    async fn drives(&self) -> bool {
        if !self.windows(".").await.unwrap_or(false) {
            return false;
        }
        let home = self.home().await.unwrap_or_default();
        let b = home.trim_start_matches('/').as_bytes();
        let drive = b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':';
        drive || !self.lstat(&home).await.is_ok_and(|e| e.and_then(|e| e.ids).is_some_and(|i| i != (0, 0)))
    }
    async fn disk(&self, dir: &str) -> Option<Disk> {
        let i = self.s.fs_info(dir).await.ok()??;
        Some([i.fs_id, i.flags, i.block_size, i.fragment_size, i.name_max])
    }
    async fn room(&self, dir: &str) -> Option<u64> {
        let i = self.s.fs_info(dir).await.ok()??;
        Some(i.blocks_avail.saturating_mul(i.fragment_size))
    }
}
struct Unfinished<'a>(&'a Sftp, bool);
impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if self.1
            && let Ok(mut s) = self.0.second.try_lock()
        {
            *s = Second::New
        }
    }
}
/// At the end everything is flushed: over SFTP this also waits for the server's disk, if the server can do that.
pub async fn copy(from: Src<'_>, to: Dst<'_>) -> E<()> {
    let mut b = vec![0; 262144];
    loop {
        let n = from.read(&mut b).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        to.write_all(&b[..n]).await.map_err(written)?
    }
    to.flush().await.map_err(written)
}

// ---------- shared operations ----------
/// Where a file goes, and what the user has agreed to.
#[derive(Default)]
pub struct Goal {
    pub to: String,
    /// The closest folder on the way that was there before the operation. Temporary names appear only here, and on the
    /// same disk as the target.
    pub near: String,
    /// The folders below `near` that aren't there yet, from above, with their permissions.
    pub missing: Vec<(String, Option<u32>)>,
    pub replace: bool,
    /// What the user has agreed to replace. Another content under that name isn't his to lose: it stays.
    pub seen: Option<Entry>,
    /// Nobody else may read it until it is complete.
    pub private: bool,
    /// Its number among the files of the entry.
    pub n: usize,
    /// It may be rewritten in place where nothing else is possible. Only for what is still on the PC: a crash then
    /// leaves half a file on the server.
    pub rewrite: bool,
    /// Length and time of the original on this PC. The folder of the server may be mounted here, and then rewriting the
    /// file in place would empty the only one.
    pub mine: Option<(u64, i64)>,
}
impl Goal {
    /// What gets the final name at the end: the file, or the first of the folders that are made for it. A folder
    /// appears together with its first file, never empty.
    fn top(&self) -> &str {
        self.missing.first().map_or(&self.to, |m| &m.0)
    }
    /// Could the file on the server be the original itself? Some servers give the time only by the minute.
    fn itself(&self, there: &Entry) -> bool {
        self.mine.is_some_and(|(size, time)| {
            // And some in their own local time: then whole quarters of an hour lie in between.
            let apart = (there.mtime - time).abs();
            let rest = (apart % 900).min(900 - apart % 900);
            let close = if there.mtime % 60 == 0 { rest < 60 } else { rest == 0 };
            there.size == size && close && apart <= 26 * 3600
        })
    }
}
/// A file on its way to a server: first next to its place, under another name, and only when it is complete in place of
/// the earlier one. An interruption never leaves half a file in place of a good one.
pub struct Draft<'a> {
    r: &'a dyn Remote,
    op: &'a Op,
    goal: &'a Goal,
    old: Option<Entry>,
    /// How many answers the server owed before this file.
    owed: usize,
    /// What has the temporary name. `None`: the file is written directly in its place.
    root: Option<String>,
    /// Where the content goes.
    pub file: String,
}
impl<'a> Draft<'a> {
    pub async fn new(r: &'a dyn Remote, op: &'a Op, goal: &'a Goal) -> E<Self> {
        let old = if goal.missing.is_empty() {
            r.lstat(&goal.to).await?
        } else if !r.whole() && !op.made(goal.top()) && r.lstat(goal.top()).await?.is_some() {
            // Somebody has made the folder in the meantime: better said now than after every one of its files.
            return Err(exists());
        } else {
            None
        };
        match &old {
            Some(o) if o.dir && !o.link => return Err(tr!("Esiste già una cartella con questo nome")),
            Some(_) if !goal.replace => return Err(exists()),
            Some(o) if !o.link && goal.seen.as_ref().is_some_and(|was| !was.still(o)) => {
                return Err(changed());
            }
            Some(o) if o.special && !o.link => return Err(special()),
            // Putting something in place of a link would cut it off from its file. Writing through it could empty the very
            // file that is being read, and an interruption would leave half of it. Whoever knows where it leads goes
            // there.
            Some(o) if o.link => return Err(link()),
            _ => {}
        }
        let mut d = Self { r, op, goal, old, owed: r.owed(), root: None, file: goal.to.clone() };
        if r.whole() {
            return Ok(d);
        }
        // Before the folders are made: where nothing can be renamed or removed they would stay.
        let root = partial(&join(&goal.near, base(goal.top())), op.id());
        d.file = d.inside(&root, &goal.to);
        d.root = Some(root.clone());
        let begun = async { Ok(r.drafts(&root).await? && d.begin(&root).await?) }.await;
        match begun {
            Ok(true) => return Ok(d),
            Err(e) => {
                d.discard().await;
                return Err(e);
            }
            Ok(false) => d.discard().await,
        }
        if !goal.rewrite {
            return Err(if d.old.is_none() {
                tr!("In questa cartella non puoi creare file")
            } else {
                tr!("Qui non posso preparare il file nuovo accanto a quello che c'è: non l'ho toccato")
            });
        }
        if d.old.as_ref().is_some_and(|o| goal.itself(o)) {
            return Err(tr!("Sul server c'è già lo stesso file, o è proprio questo: non l'ho toccato"));
        }
        op.step(Step::InPlace, goal.n)?;
        d.root = None;
        d.file = goal.to.clone();
        for (folder, _) in &goal.missing {
            let made = match r.lstat(folder).await {
                Ok(None) => d.make(folder).await,
                r => r.map(|_| ()),
            };
            if let Err(e) = made {
                d.unmake().await;
                return Err(e);
            }
        }
        Ok(d)
    }
    /// The same path, under the temporary name.
    fn inside(&self, root: &str, path: &str) -> String {
        format!("{root}{}", &path[self.goal.top().len()..])
    }
    async fn begin(&self, root: &str) -> E<bool> {
        for (folder, mode) in &self.goal.missing {
            let d = self.inside(root, folder);
            self.r.mkdir(&d).await?;
            // At once as protected as the original, but with room for us to write.
            if let Some(m) = mode {
                let _ = self.r.dress(&d, &Look { mode: Some(m | 0o700), ..Look::default() }).await;
            }
        }
        self.r.aside(&self.file, self.old.as_ref(), self.goal.private).await
    }
    /// Did it get a temporary name?
    pub fn aside(&self) -> bool {
        self.root.is_some()
    }
    /// Writes the content.
    pub async fn put(&self, from: Src<'_>, size: u64) -> E<()> {
        let Some(number) = self.r.announce(&self.file, size, self.old.is_some()).await? else {
            return self.r.put_over(&self.file, from, size, self.old.as_ref()).await;
        };
        // Nobody sees the parts of an upload that isn't completed, and they cost money: its number is written down before
        // the first one is sent.
        if let Err(e) = self.op.in_parts(self.goal.n, &number) {
            let _ = self.r.forget(&self.file, &number).await;
            return Err(e);
        }
        self.r.put_parts(&self.file, &number, from, size, self.old.as_ref()).await?;
        self.op.no_parts(&number);
        Ok(())
    }
    /// The server copies the content by itself, where it can.
    pub async fn twin(&self, from: &str, was: &Entry, done: &(dyn Fn(u64) + Send + Sync)) -> E<bool> {
        self.r.twin(from, was, &self.file, self.old.as_ref(), done).await
    }
    /// Is what arrived there as long as what was sent?
    pub async fn check(&self, bytes: u64) -> E<()> {
        if !self.r.whole() && self.r.size(&self.file).await?.is_some_and(|n| n != bytes) {
            return Err(tr!("Il file sul server non è completo: caricamento annullato"));
        }
        Ok(())
    }
    /// Puts the complete file in its place. The one that was there passes on its permissions.
    async fn publish(&self, look: &Look) -> Result<(), Stuck> {
        let Some(root) = &self.root else {
            if !self.r.whole() {
                self.op.step(Step::Copy, 0)?
            }
            return Ok(());
        };
        let to = self.goal.top();
        if let Some(o) = &self.old {
            let mode = Some(o.mode).filter(|m| *m != 0);
            self.r.dress(root, &Look { mode, ids: None, ..look.clone() }).await?;
            // Sending the content can have taken hours, and meanwhile somebody may have gone on working in that file.
            if self.r.glance(to).await?.is_some_and(|now| now.link || !o.still(&now)) {
                return Err(changed().into());
            }
            return if self.r.replace(root, to).await? { Ok(()) } else { swap(self.r, self.op, root, to, o).await };
        }
        // Not every disk knows permissions and times: the content is what counts.
        let _ = self.r.dress(&self.file, look).await;
        if self.r.finds(to).await? {
            return Err(exists().into());
        }
        match self.r.rename(root, to).await {
            Err(Stuck::Refused { .. }) if both(self.r, root, to).await => {
                if !sweep(self.r, root).await {
                    self.op.leave()
                }
                Ok(())
            }
            r => r,
        }
    }
    async fn discard(&self) {
        if let Some(root) = &self.root
            && !sweep(self.r, root).await
        {
            self.op.leave()
        }
        for number in self.op.parts(self.goal.n) {
            if self.r.forget(&self.file, &number).await.is_ok() { self.op.no_parts(&number) } else { self.op.leave() }
        }
    }
    /// A folder under its final name. That it is ours is written down as soon as it is certain.
    async fn make(&self, folder: &str) -> E<()> {
        self.r.mkdir(folder).await?;
        if let Err(e) = self.op.mark(folder, true) {
            let _ = self.r.remove(folder, true).await;
            return Err(e);
        }
        Ok(())
    }
    /// The folders made for a file that was to be written in its place and didn't arrive. One with something in it can't
    /// be removed like this.
    async fn unmake(&self) {
        // Otherwise the next opening does it, and for that it has to know that there may be some.
        let mut sure = self.r.owed() == self.owed && self.r.alive().await;
        for (folder, _) in self.goal.missing.iter().rev() {
            if !self.op.made(folder) {
                // It may be there all the same: made by somebody else, or by us without an answer.
                sure &= matches!(self.r.lstat(folder).await, Ok(None))
            } else if self.r.remove(folder, true).await.is_ok() {
                let _ = self.op.mark(folder, false);
            }
        }
        let _ = if sure { self.op.step(Step::Copy, 0) } else { self.op.unsure(self.goal.n) };
    }
    /// The last step: `done` says how the content arrived.
    pub async fn end(self, done: E<()>, look: &Look) -> Result<(), Stuck> {
        let e = match done {
            Ok(()) => match self.publish(look).await {
                Ok(()) => return Ok(()),
                // It may have got its place all the same: nothing is touched until the names can be read again.
                Err(Stuck::Unknown(e)) => {
                    self.op.leave();
                    return Err(Stuck::Unknown(e));
                }
                Err(e) => String::from(e),
            },
            Err(e) => e,
        };
        // Then the server may still do it, and what can be seen now says nothing.
        let owed = self.r.owed() != self.owed;
        if self.root.is_some() || self.r.whole() {
            self.discard().await;
            return Err(if owed && self.r.whole() { Stuck::Unknown(e) } else { e.into() });
        }
        // Rewritten in place: opening it may have been refused, and then it is still as it was.
        let same = !owed && self.r.lstat(&self.file).await.is_ok_and(|now| now == self.old);
        if same || !owed && self.old.is_none() && sweep(self.r, &self.file).await {
            self.unmake().await;
            return Err(e.into());
        }
        if owed {
            // The files that follow have steps of their own.
            let _ = self.op.unsure(self.goal.n);
        }
        Err(tr!("{0}. Attenzione: {1} sul server è rimasto incompleto, caricalo di nuovo", e, base(&self.goal.to))
            .into())
    }
}
pub fn exists() -> String {
    tr!("Esiste già un elemento con questo nome")
}
/// It isn't what the user was shown any more.
pub fn changed() -> String {
    tr!("Nel frattempo è cambiato sul server: non l'ho sostituito")
}
pub fn link() -> String {
    tr!("Al suo posto c'è un collegamento: non lo sostituisco")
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
    Ok(tidy(r.list(dir).await?))
}
pub async fn descend(r: &dyn Remote, dir: &str) -> E<Vec<Entry>> {
    Ok(tidy(r.descend(dir).await?))
}
fn tidy(mut l: Vec<Entry>) -> Vec<Entry> {
    // The last ones no real server lists: a path with a zero in it makes some of them end the connection.
    l.retain(|e| !matches!(&*e.name, "" | "." | "..") && !e.name.contains(['/', '\0']));
    l.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| natural(&a.name, &b.name)));
    l
}
async fn stat_or_fail(r: &dyn Remote, f: &str) -> E<Entry> {
    r.stat(f).await?.ok_or_else(missing)
}
/// Neither a file nor a folder: reading it could wait forever.
pub fn special() -> String {
    tr!("Non è un file normale (pipe, dispositivo o collegamento interrotto)")
}
pub fn too_big() -> String {
    tr!("File troppo grande per l'editor (massimo 2 MB): scaricalo")
}
pub async fn bytes(r: &dyn Remote, f: &str) -> E<Vec<u8>> {
    let mut b = Cap(vec![], 2 << 20, too_big());
    r.get(f, None, &mut b).await?;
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
    if st.special {
        return Err(special());
    }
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
/// `backup` false: the copy goes away as soon as the file is complete. Until then it is needed in any case.
pub async fn write_text(r: &dyn Remote, books: &Books<'_>, f: &str, text: &str, mtime: i64, backup: bool) -> E<Value> {
    let st = stat_or_fail(r, f).await?;
    if st.mtime != mtime {
        return Err(tr!(
            "Il file è cambiato sul server mentre lo modificavi: riaprilo per non perdere le altre modifiche"
        ));
    }
    // Where a file shows only when it is complete, the earlier one is safe without a copy.
    if r.whole() && !backup {
        r.put(f, &mut text.as_bytes(), text.len() as u64, false, None).await?;
        return Ok(json!({ "mtime": stat_or_fail(r, f).await?.mtime, "backup": null }));
    }
    let old = bytes(r, f).await?;
    let mut bak = format!("{f}.bak-{}", vault::stamp());
    if r.lstat(&bak).await?.is_some() {
        // Saved twice in one second: the copy of the first time isn't ours any more.
        bak = format!("{bak}-{}", vault::hex::<2>()?)
    }
    // Without that promise a power cut there can take the file and its copy at once: then the earlier text stays here.
    let promised = r.whole() || r.settles().await;
    let edited = [books.session.clone(), r.server(), f.to_string()];
    let was: Vec<String> = [digest(&old)].into_iter().chain(books.pending.lately(&edited)).take(20).collect();
    let (files, now) = (vec![f.into(), bak.clone()], digest(text.as_bytes()));
    let place = Place { files, was: was.clone(), now, keep: backup, ..Place::default() };
    let op = books.open_edit(r, place, (!promised).then_some(&*old)).await?;
    let (owed, begun) = (r.owed(), AtomicBool::new(false));
    let done = async {
        let mode = if st.mode == 0 { 0o600 } else { st.mode & 0o777 };
        r.put(&bak, &mut &old[..], old.len() as u64, true, Some(mode)).await?;
        if stat_or_fail(r, &bak).await?.size != old.len() as u64 {
            return Err(tr!("Copia di backup incompleta: file non modificato"));
        }
        // Its name too must be on the disk before the file is touched, where the server can do that.
        let _ = r.settle(up(f)).await;
        // The same file is rewritten and not a new one: otherwise a container that mounts it on its own would keep
        // seeing the old one.
        begun.store(true, SeqCst);
        r.put(f, &mut text.as_bytes(), text.len() as u64, false, None).await?;
        let now = stat_or_fail(r, f).await?;
        if now.size != text.len() as u64 {
            return Err(tr!("Il file sul server non è completo: caricamento annullato"));
        }
        Ok(now.mtime)
    }
    .await;
    // Without an answer the server may still empty the file later, however it looks now.
    let late = r.owed() != owed && begun.load(SeqCst);
    // The copy stays if it was asked for, or if it is the only one with the earlier content.
    let touched = done.is_err() && (late || !bytes(r, f).await.is_ok_and(|b| b == old));
    let needed = if done.is_ok() { backup } else { touched };
    if !needed && !sweep(r, &bak).await {
        op.leave()
    }
    match &done {
        Ok(mtime) if !promised => op.saved(edited, was, *mtime),
        _ => {}
    }
    // Without an answer the next opening of the session looks again at what has become of the file.
    // A copy that stays has had its name settled before the file was touched.
    let dir = [up(f)];
    if needed && !r.alive().await {
        op.leave()
    }
    op.close(r, if needed { &[] } else { &dir }).await;
    match done {
        Ok(mtime) => Ok(json!({ "mtime": mtime, "backup": backup.then_some(bak) })),
        Err(e) if touched => {
            Err(tr!("{0}. Il file sul server potrebbe essere incompleto: il contenuto di prima è in {1}", e, bak))
        }
        Err(e) => Err(e),
    }
}
pub async fn rename(r: &dyn Remote, a: &str, b: &str) -> E<()> {
    // Only other capitals are the same file for some servers, and then it is there already.
    let same = a.to_lowercase() == b.to_lowercase();
    if r.stat(b).await?.is_some() || !same && r.finds(b).await? {
        return Err(exists());
    }
    Ok(move_to(r, a, b).await?)
}

/// The names come from the server: they are cleaned, so they can neither leave the chosen folder nor be invalid on
/// Windows.
pub fn safe_name(n: &str) -> String {
    // The % would become a Windows variable (%AppData%) in the save window.
    let mut c: String = n
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '%')
                || c.is_control()
                // Marks that turn the direction of the text: "exe.pdf" could be "fdp.exe".
                || crate::risk::hidden(c.encode_utf8(&mut [0; 4]))
            {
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
    if c.is_empty() || device(&c) { format!("_{c}") } else { c }
}
/// "CON", "com1.txt": on Windows these are devices, in every folder.
fn device(n: &str) -> bool {
    let stem = n.split('.').next().unwrap_or("").trim().to_lowercase();
    matches!(&*stem, "con" | "prn" | "aux" | "nul" | "clock$" | "conin$" | "conout$")
        || stem.strip_prefix("com").or(stem.strip_prefix("lpt")).is_some_and(|x| {
            x.chars().count() == 1 && x.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        })
}
/// Why a path can't be made on a Windows server; `None` = it can. Some of these names would end up elsewhere without an
/// error: after a colon Windows writes into a hidden part of another file, and a dot at the end disappears.
pub fn not_for_windows(path: &str) -> Option<String> {
    if path.contains('\\') {
        return Some(tr!("Per questo server la barra rovesciata nel nome separa le cartelle: finirebbe altrove"));
    }
    let bad = |n: &str| {
        n.contains(|c: char| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || c.is_ascii_control())
            || n.ends_with(['.', ' '])
            || device(n)
    };
    path.split('/').any(bad).then(|| tr!("Windows non accetta questo nome"))
}

#[cfg(test)]
mod tests {
    use super::*;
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
            // Read from right to left it would be a document.
            ("conto_\u{202e}fdp.exe", "conto__fdp.exe"),
        ] {
            assert_eq!(safe_name(a), b, "{a}")
        }
        let mut l = vec!["file10", "File2", "a", "B"];
        l.sort_by(|a, b| natural(a, b));
        assert_eq!(l, ["a", "B", "File2", "file10"]);
        assert_eq!((join("/", "a"), join("/x/", "a"), base("/x/y/")), ("/a".into(), "/x/a".into(), "y"));
        assert_eq!((up("/x/y/"), up("/x"), up("/")), ("/x", "/", "/"));
        let long = partial(&format!("/x/{}", "è".repeat(120)), "12345678");
        assert!(base(&long).len() <= NAME && long.ends_with(".12345678.parziale"), "{long}");
        let l = ["", ".", "..", "a/b", "a\0b", "a"].map(|n| Entry { name: n.into(), ..Entry::default() });
        assert_eq!(tidy(l.to_vec()).into_iter().map(|e| e.name).collect::<Vec<_>>(), ["a"])
    }
    /// The library's own words say nothing to the user.
    #[test]
    fn a_line_that_drops_in_words() {
        let e = SftpError::UnexpectedBehavior("sender dropped".into());
        assert_eq!(say(e), tr!("Connessione interrotta"))
    }
    /// The folder of the server is mounted on the PC, and some servers give the time only by the minute, or their own local
    /// one.
    #[test]
    fn a_file_that_is_its_own_original() {
        const DAY: i64 = 86400;
        let goal = Goal { mine: Some((7, 9 * DAY + 125)), ..Goal::default() };
        for (size, apart, same) in [
            (7, 0, true),
            (7, -5, true),
            (7, 1, false),
            (7, -65, false),
            (8, 0, false),
            (7, 3600, true),
            (7, -5 * 3600 - 1800, true),
            (7, 3600 - 5, true),
            (7, 3601, false),
            (7, 2 * DAY, false),
        ] {
            let there = Entry { size, mtime: 9 * DAY + 125 + apart, ..Entry::default() };
            assert_eq!(goal.itself(&there), same, "{size} {apart}")
        }
        assert!(!Goal::default().itself(&Entry::default()))
    }
    /// Somebody has put a link in place of a file that was listed. Only what the open file says counts, and what more people
    /// may read than the list said gives nothing away.
    #[test]
    fn another_file_than_the_listed_one() {
        let a = |uid, gid, mode: u32| {
            let (uid, gid, permissions) = (Some(uid), Some(gid), Some(0o100000 | mode));
            FileAttributes { uid, gid, permissions, ..FileAttributes::empty() }
        };
        let was = entry("pagina", &a(0, 0, 0o644));
        for (now, ok) in [
            (a(0, 0, 0o644), true),
            (a(0, 0, 0o666), true),
            (a(0, 0, 0o600), false),
            // Like /etc/shadow on Red Hat: nobody at all may read it.
            (a(0, 0, 0), false),
            (a(1, 0, 0o644), false),
            (a(0, 1, 0o644), false),
            (FileAttributes::empty(), true),
        ] {
            assert_eq!(same(&now, &was).is_ok(), ok, "{now:?}")
        }
        // Windows shows 0600 in its lists, and 0444 of the same file when it is open.
        assert!(same(&a(0, 0, 0o444), &entry("", &a(0, 0, 0o600))).is_ok())
    }
}

/// A small SFTP server in memory. What is open stays the same whatever becomes of its name, as on a real disk.
#[cfg(test)]
mod small_server {
    use super::*;
    use crate::{
        fake::{Dir, Yes, key},
        pending::Pending,
        relocate::relocate,
        transfer::{Dropped, Item, Job, Outcome, copy as copy_files, dropped, upload},
    };
    use russh_sftp::{
        protocol::{Attrs, Data, File as Row, Handle, Name, SftpHandle, Status, Version},
        server::{Handler, run},
    };
    use std::collections::BTreeMap;

    #[derive(Clone, Debug, PartialEq, Default)]
    struct Thing {
        dir: bool,
        link: Option<String>,
        text: Vec<u8>,
        mode: u32,
        mtime: u32,
    }
    type Files = BTreeMap<String, Arc<Mutex<Thing>>>;
    /// The ways of a server.
    #[derive(Clone, Copy, Default)]
    struct Ways {
        /// Windows: of an open file it always says that everybody may read it, and what is open already isn't opened a
        /// second time.
        windows: bool,
        /// The disk is full, and that shows only when a file is closed.
        full: bool,
        /// It doesn't copy by itself.
        plain: bool,
        /// Windows with OpenSSH up to 8.1: to replace a file it removes it first.
        old: bool,
        /// Somebody else who works in the same folders, before every request from the n-th one on.
        others: Option<(usize, fn(&mut Files))>,
        /// Windows: who logs in sees only his own folder, and it has no drive.
        caged: bool,
        /// The owner of everything. OpenSSH for Windows always says 0.
        owner: Option<u32>,
        /// Windows: some program watches this folder.
        watched: Option<&'static str>,
        /// Nobody may make files in this one.
        closed: Option<&'static str>,
    }
    #[derive(Default)]
    struct Inner {
        files: Files,
        open: HashMap<Vec<u8>, Arc<Mutex<Thing>>>,
        lists: HashMap<Vec<u8>, Vec<Row>>,
        /// How many requests there were, and how many files were open at most.
        count: usize,
        most: usize,
        /// What is open for writing: only that can be put on a Windows disk.
        writing: Vec<Vec<u8>>,
        /// How many names have changed since the disk was last up to date.
        loose: usize,
        /// How long the files were each time one was put on the disk.
        settled: Vec<usize>,
        /// How often a file was replaced in one step.
        traded: usize,
        /// Some program on the server has the file with this content open: it can get a second name and lose none.
        held: Option<&'static str>,
        /// The same for the one with this name.
        stays: Option<&'static str>,
    }
    impl Inner {
        /// On Windows also a file nobody may write keeps every name it has.
        fn busy(&self, path: &str, windows: bool) -> bool {
            let Some(t) = self.files.get(path).map(|t| t.lock().unwrap().clone()) else { return false };
            let open = self.held.is_some_and(|h| t.text == h.as_bytes()) || self.stays == Some(path);
            open || windows && !t.dir && t.mode & 0o200 == 0
        }
    }
    #[derive(Clone)]
    struct Server {
        inner: Arc<Mutex<Inner>>,
        ways: Ways,
    }
    /// One connection to it. What it has opened ends with it.
    struct Channel {
        server: Server,
        open: Vec<Vec<u8>>,
    }
    impl Drop for Channel {
        fn drop(&mut self) {
            self.inner.lock().unwrap().open.retain(|h, _| !self.open.contains(h))
        }
    }
    impl std::ops::Deref for Channel {
        type Target = Server;
        fn deref(&self) -> &Server {
            &self.server
        }
    }
    const NEW: u32 = 20;
    /// "/d/" a folder, "/f=content" a file, at the end "@600" the permissions.
    fn server(l: &[&str], ways: Ways) -> Server {
        let mut files = Files::new();
        for t in l {
            let (t, mode) = t.split_once('@').map_or((*t, 0o755), |x| (x.0, u32::from_str_radix(x.1, 8).unwrap()));
            let (path, text) = t.split_once('=').unwrap_or((t, ""));
            let dir = !t.contains('=');
            let path = if t == "/" { t } else { path.trim_end_matches('/') };
            let thing = Thing { dir, mode, text: text.into(), mtime: 9, link: None };
            files.insert(path.into(), Arc::new(Mutex::new(thing)));
        }
        Server { inner: Arc::new(Mutex::new(Inner { files, ..Inner::default() })), ways }
    }
    fn real(files: &Files, path: &str, last: bool) -> String {
        let mut at = String::new();
        for (i, p) in path.split('/').filter(|p| !p.is_empty()).enumerate() {
            at = join(&at, p);
            if (last || i + 2 < path.split('/').count())
                && let Some(to) = files.get(&at).and_then(|t| t.lock().unwrap().link.clone())
            {
                at = to
            }
        }
        if at.is_empty() { "/".into() } else { at }
    }
    fn attrs(t: &Thing, owner: u32) -> FileAttributes {
        let kind = if t.link.is_some() {
            0o120000
        } else if t.dir {
            0o040000
        } else {
            0o100000
        };
        let (size, permissions) = (Some(t.text.len() as u64), Some(kind | t.mode));
        let (uid, mtime) = (Some(owner), Some(t.mtime));
        FileAttributes { size, permissions, uid, gid: uid, mtime, ..FileAttributes::empty() }
    }
    type Answer<T> = Result<T, StatusCode>;
    const NO: StatusCode = StatusCode::Failure;
    const GONE: StatusCode = StatusCode::NoSuchFile;
    fn ok(id: u32) -> Answer<Status> {
        Ok(Status { id, status_code: StatusCode::Ok, error_message: "Ok".into(), language_tag: "en".into() })
    }
    impl Server {
        async fn remote(&self) -> Arc<dyn Remote> {
            let me = self.clone();
            let start = move || {
                let (a, b) = tokio::io::duplex(1 << 20);
                tokio::spawn(run(b, Channel { server: me.clone(), open: vec![] }));
                Ok(Box::new(a) as Boxed)
            };
            Arc::new(Sftp::open(Door::Test(Box::new(start))).await.unwrap())
        }
        /// Every request passes from here.
        fn on<T>(&self, act: impl FnOnce(&mut Inner) -> Answer<T>) -> Answer<T> {
            let mut s = self.inner.lock().unwrap();
            s.count += 1;
            if let Some((_, what)) = self.ways.others.filter(|o| s.count >= o.0) {
                what(&mut s.files)
            }
            act(&mut s)
        }
        fn open_file(&self, h: &[u8]) -> Answer<Arc<Mutex<Thing>>> {
            self.on(|s| s.open.get(h).cloned().ok_or(NO))
        }
        fn look(&self, id: u32, path: &str, last: bool) -> Answer<Attrs> {
            self.on(|s| {
                let t = s.files.get(&real(&s.files, path, last)).ok_or(GONE)?;
                Ok(Attrs { id, attrs: attrs(&t.lock().unwrap(), self.owner()) })
            })
        }
        fn owner(&self) -> u32 {
            self.ways.owner.unwrap_or(if self.ways.windows { 0 } else { 7 })
        }
        fn at(&self, path: &str) -> Thing {
            self.inner.lock().unwrap().files[path].lock().unwrap().clone()
        }
        fn names(&self) -> Vec<String> {
            self.inner.lock().unwrap().files.keys().cloned().collect()
        }
        /// Is everything closed again? A connection that was given up ends a moment later.
        async fn closed(&self) -> bool {
            for _ in 0..200 {
                if self.inner.lock().unwrap().open.is_empty() {
                    return true;
                }
                sleep(Duration::from_millis(5)).await
            }
            false
        }
    }
    fn change(t: &Mutex<Thing>, a: &FileAttributes) {
        let mut t = t.lock().unwrap();
        t.mode = a.permissions.map_or(t.mode, |m| m & 0o7777);
        t.mtime = a.mtime.unwrap_or(t.mtime)
    }
    impl Handler for Channel {
        type Error = StatusCode;
        fn unimplemented(&self) -> StatusCode {
            StatusCode::OpUnsupported
        }
        async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Answer<Version> {
            let mut v = Version::new();
            let can = ["posix-rename@openssh.com", "fsync@openssh.com", "copy-data"];
            let can = if self.ways.plain { &can[..2] } else { &can[..] };
            let new = (!self.ways.old).then_some("limits@openssh.com");
            v.extensions.extend(can.iter().copied().chain(new).map(|n| (n.to_string(), "1".to_string())));
            Ok(v)
        }
        async fn open(&mut self, id: u32, f: String, flags: OpenFlags, a: FileAttributes) -> Answer<Handle> {
            let h = self.on(|s| {
                let at = real(&s.files, &f, true);
                let old = s.files.get(&at).cloned();
                let busy = |t: &Arc<Mutex<Thing>>| s.open.values().any(|o| Arc::ptr_eq(o, t));
                if self.ways.windows && old.as_ref().is_some_and(busy) {
                    return Err(NO);
                }
                if flags.contains(OpenFlags::WRITE) && self.ways.watched == Some(&*at) {
                    return Err(NO);
                }
                let t = match old {
                    Some(_) if flags.contains(OpenFlags::EXCLUDE) => return Err(NO),
                    Some(t) => t,
                    None if !flags.contains(OpenFlags::CREATE) || !s.files.contains_key(up(&at)) => return Err(GONE),
                    None if self.ways.closed == Some(up(&at)) => return Err(StatusCode::PermissionDenied),
                    None => {
                        let mode = a.permissions.unwrap_or(0o644) & 0o777;
                        let t = Arc::new(Mutex::new(Thing { mode, mtime: NEW, ..Thing::default() }));
                        s.files.insert(at, t.clone());
                        t
                    }
                };
                if flags.contains(OpenFlags::TRUNCATE) {
                    t.lock().unwrap().text.clear()
                }
                let h = format!("f{}", s.count).into_bytes();
                if flags.contains(OpenFlags::WRITE) {
                    s.writing.push(h.clone())
                }
                s.open.insert(h.clone(), t);
                s.most = s.most.max(s.open.len());
                Ok(h)
            })?;
            self.open.push(h.clone());
            Ok(Handle { id, handle: h.into() })
        }
        async fn close(&mut self, id: u32, h: SftpHandle) -> Answer<Status> {
            let t = self.on(|s| {
                s.lists.remove(h.as_bytes());
                Ok(s.open.remove(h.as_bytes()))
            })?;
            let written = t.is_some_and(|t| t.lock().unwrap().text.starts_with(b"nuovo"));
            if self.ways.full && written { Err(NO) } else { ok(id) }
        }
        async fn read(&mut self, id: u32, h: SftpHandle, from: u64, n: u32) -> Answer<Data> {
            let t = self.open_file(h.as_bytes())?;
            let data: Vec<u8> = t.lock().unwrap().text.iter().skip(from as usize).take(n as usize).copied().collect();
            if data.is_empty() { Err(StatusCode::Eof) } else { Ok(Data { id, data }) }
        }
        async fn write(&mut self, id: u32, h: SftpHandle, at: u64, data: Vec<u8>) -> Answer<Status> {
            let t = self.open_file(h.as_bytes())?;
            let (at, mut t) = (at as usize, t.lock().unwrap());
            let end = t.text.len().max(at + data.len());
            t.text.resize(end, 0);
            t.text[at..at + data.len()].copy_from_slice(&data);
            ok(id)
        }
        async fn lstat(&mut self, id: u32, f: String) -> Answer<Attrs> {
            match f.strip_suffix(".\\.").filter(|_| self.ways.windows) {
                Some(dir) => self.look(id, dir.trim_start_matches('.'), false),
                None => self.look(id, &f, false),
            }
        }
        async fn stat(&mut self, id: u32, f: String) -> Answer<Attrs> {
            self.look(id, &f, true)
        }
        async fn fstat(&mut self, id: u32, h: SftpHandle) -> Answer<Attrs> {
            let t = self.open_file(h.as_bytes())?.lock().unwrap().clone();
            let mut attrs = attrs(&t, self.owner());
            if self.ways.windows && !t.dir {
                attrs.permissions = Some(0o100666)
            }
            Ok(Attrs { id, attrs })
        }
        async fn setstat(&mut self, id: u32, f: String, a: FileAttributes) -> Answer<Status> {
            self.on(|s| {
                change(s.files.get(&real(&s.files, &f, true)).ok_or(GONE)?, &a);
                ok(id)
            })
        }
        async fn fsetstat(&mut self, id: u32, h: SftpHandle, a: FileAttributes) -> Answer<Status> {
            change(&*self.open_file(h.as_bytes())?, &a);
            ok(id)
        }
        async fn opendir(&mut self, id: u32, d: String) -> Answer<Handle> {
            self.on(|s| {
                let d = real(&s.files, &d, true);
                if !s.files.get(&d).ok_or(GONE)?.lock().unwrap().dir {
                    return Err(NO);
                }
                let inside = s.files.iter().filter(|(p, _)| *p != "/" && up(p) == d);
                let row = |(p, t): (&String, &Arc<Mutex<Thing>>)| Row {
                    filename: base(p).into(),
                    longname: String::new(),
                    attrs: attrs(&t.lock().unwrap(), self.owner()),
                };
                let (l, h) = (inside.map(row).collect(), format!("d{}", s.count));
                s.lists.insert(h.clone().into(), l);
                Ok(Handle { id, handle: h.into() })
            })
        }
        async fn readdir(&mut self, id: u32, h: SftpHandle) -> Answer<Name> {
            let files = self.on(|s| Ok(s.lists.get_mut(h.as_bytes()).map(std::mem::take).unwrap_or_default()))?;
            if files.is_empty() { Err(StatusCode::Eof) } else { Ok(Name { id, files }) }
        }
        async fn remove(&mut self, id: u32, f: String) -> Answer<Status> {
            self.on(|s| {
                let f = real(&s.files, &f, false);
                if s.files.get(&f).ok_or(GONE)?.lock().unwrap().dir || s.busy(&f, self.ways.windows) {
                    return Err(NO);
                }
                s.files.remove(&f);
                s.loose += 1;
                ok(id)
            })
        }
        async fn mkdir(&mut self, id: u32, d: String, _: FileAttributes) -> Answer<Status> {
            self.on(|s| {
                let d = real(&s.files, &d, false);
                if s.files.contains_key(&d) || !s.files.contains_key(up(&d)) {
                    return Err(NO);
                }
                s.files
                    .insert(d, Arc::new(Mutex::new(Thing { dir: true, mode: 0o755, mtime: NEW, ..Thing::default() })));
                ok(id)
            })
        }
        async fn rmdir(&mut self, id: u32, d: String) -> Answer<Status> {
            self.on(|s| {
                let d = real(&s.files, &d, false);
                let empty = s.files.keys().filter(|p| inside(p, &d)).count() == 1;
                if !empty || !s.files[&d].lock().unwrap().dir {
                    return Err(NO);
                }
                s.files.remove(&d);
                ok(id)
            })
        }
        async fn realpath(&mut self, id: u32, f: String) -> Answer<Name> {
            if self.ways.windows && !self.ways.caged && f == "." {
                return Ok(Name { id, files: vec![Row::dummy("/C:/Users/io")] });
            }
            self.on(|s| Ok(Name { id, files: vec![Row::dummy(real(&s.files, f.trim_start_matches('.'), true))] }))
        }
        /// "/a" and "/b" are on two disks.
        async fn rename(&mut self, id: u32, a: String, b: String) -> Answer<Status> {
            self.on(|s| {
                let (a, b) = (real(&s.files, &a, false), real(&s.files, &b, false));
                let on = |p: &str| p.starts_with("/b/");
                if s.files.contains_key(&b) || on(&a) != on(&b) {
                    return Err(NO);
                }
                s.loose += 1;
                if s.busy(&a, self.ways.windows) {
                    let t = s.files[&a].clone();
                    s.files.insert(b, t);
                    return Err(NO);
                }
                carry(&mut s.files, &a, &b);
                ok(id)
            })
        }
        async fn extended(&mut self, id: u32, what: String, data: Vec<u8>) -> Answer<Packet> {
            let (mut rest, mut parts) = (&data[..], vec![]);
            // A text has its length before it. Numbers have none, and here they don't matter.
            while let Some((n, t)) = rest.split_first_chunk::<4>() {
                let n = u32::from_be_bytes(*n) as usize;
                if what == "copy-data" && parts.len() == 1 {
                    rest = &rest[16..];
                    parts.push(vec![]);
                    continue;
                }
                if n > t.len() {
                    break;
                }
                parts.push(t[..n].to_vec());
                rest = &t[n..]
            }
            match &*what {
                // No limits.
                "limits@openssh.com" => {
                    return Ok(Packet::ExtendedReply(russh_sftp::protocol::ExtendedReply { id, data: vec![0; 32] }));
                }
                "fsync@openssh.com" => {
                    let t = self.open_file(&parts[0])?.lock().unwrap().clone();
                    let mut s = self.inner.lock().unwrap();
                    if !t.dir {
                        s.settled.push(t.text.len())
                    }
                    if !self.ways.windows || s.writing.contains(&parts[0]) {
                        s.loose = 0
                    }
                }
                "copy-data" => {
                    let (a, b) = (self.open_file(&parts[0])?, self.open_file(&parts[2])?);
                    let text = a.lock().unwrap().text.clone();
                    b.lock().unwrap().text = text
                }
                "posix-rename@openssh.com" if !parts[0].is_empty() => self.on(|s| {
                    let [a, b] = [0, 1].map(|i| real(&s.files, &String::from_utf8_lossy(&parts[i]), false));
                    s.files.remove(&b);
                    (s.loose, s.traded) = (s.loose + 1, s.traded + 1);
                    if self.ways.old {
                        return Err(NO);
                    }
                    carry(&mut s.files, &a, &b);
                    Ok(())
                })?,
                _ => return Err(NO),
            }
            ok(id).map(Packet::Status)
        }
    }
    fn carry(files: &mut Files, a: &str, b: &str) {
        for p in files.keys().filter(|p| inside(p, a)).cloned().collect::<Vec<_>>() {
            let t = files.remove(&p).unwrap();
            files.insert(format!("{b}{}", &p[a.len()..]), t);
        }
    }
    struct Desk {
        pc: Dir,
        data: Dir,
        stop: tokio_util::sync::CancellationToken,
    }
    impl Desk {
        fn new() -> Self {
            let d = Self { pc: Dir::new(), data: Dir::new(), stop: Default::default() };
            std::fs::create_dir_all(d.pc.0.join("foto")).unwrap();
            for n in ["pagina", "foto/a"] {
                std::fs::write(d.pc.0.join(n), "nuovo testo").unwrap()
            }
            d
        }
        async fn run<T>(&self, work: impl AsyncFnOnce(&Job<'_>, &Books<'_>) -> T) -> T {
            let (pending, yes) = (Pending::new(&self.data.0), Yes::default());
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            work(&Job { front: &yes, stop: self.stop.clone() }, &books).await
        }
        async fn upload(&self, r: &Arc<dyn Remote>, name: &str, dir: &str) -> E<Option<Outcome>> {
            self.run(async |job, books| upload(job, books, &**r, vec![self.pc.0.join(name)], dir).await).await
        }
        async fn copy(&self, r: &Arc<dyn Remote>, path: &str, is_dir: bool, dir: &str) -> E<Option<Outcome>> {
            let l = [Item { path: path.into(), dir: is_dir }];
            self.run(async |job, books| copy_files(job, books, r, &l, r, dir).await).await
        }
        fn noted(&self) -> bool {
            self.data.0.join("in-corso.json").exists()
        }
    }
    /// Its lists show other permissions than its open files, and none of that is another file.
    #[tokio::test]
    async fn from_windows() {
        for plain in [false, true] {
            let ways = Ways { windows: true, plain, ..Ways::default() };
            let s = server(&["/", "/c/", "/a/@711", "/a/uno=1@600", "/a/due=2@444"], ways);
            let o = Desk::new().copy(&s.remote().await, "/a", true, "/c").await.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len()), (2, 0), "{o:?}");
            let now = ["/c/a", "/c/a/uno", "/c/a/due"].map(|f| s.at(f)).map(|t| (t.mode, t.text));
            // The last one stays writable: on Windows nobody could rename or remove it any more.
            assert_eq!(now, [(0o711, vec![]), (0o600, b"1".to_vec()), (0o644, b"2".to_vec())])
        }
    }
    /// Up to 8.1 OpenSSH for Windows removes the earlier file and renames then. Here the second step always fails, as it
    /// does when a virus scanner has the new file open.
    #[tokio::test]
    async fn an_old_windows() {
        for old in [true, false] {
            let s = server(&["/", "/c/", "/c/pagina=vecchio"], Ways { windows: true, old, ..Ways::default() });
            let (r, d) = (s.remote().await, Desk::new());
            let o = d.upload(&r, "pagina", "/c").await.unwrap().unwrap();
            assert_eq!(
                (o.done, &*s.at("/c/pagina").text, s.names().len()),
                (1, &b"nuovo testo"[..], 3),
                "{old}: {o:?}"
            );
            assert_eq!((r.trades().await, s.inner.lock().unwrap().traded), (!old, usize::from(!old)));
            // The names are on the disk too: until then something temporary could come back when nobody looks for it.
            assert_eq!((s.inner.lock().unwrap().loose, d.noted()), (0, false));
        }
    }
    /// A program on the server has the earlier file open. It gets a second name, and that one can't go yet. Every further
    /// try gives it one more.
    #[tokio::test]
    async fn a_file_that_is_in_use() {
        for tries in [1, 2] {
            let s = server(&["/", "/c/", "/c/pagina=vecchio"], Ways { windows: true, old: true, ..Ways::default() });
            s.inner.lock().unwrap().held = Some("vecchio");
            let (r, d) = (s.remote().await, Desk::new());
            for n in 1..=tries {
                let o = d.upload(&r, "pagina", "/c").await.unwrap().unwrap();
                assert_eq!((o.done, o.skipped.len(), &*s.at("/c/pagina").text), (0, 1, &b"vecchio"[..]), "{o:?}");
                assert!(d.noted() && s.names().len() == 3 + n, "{:?}", s.names());
            }
            crate::fake::opened(&Pending::new(&d.data.0), &*r).await;
            assert!(d.noted() && s.names().len() == 3 + tries, "{:?}", s.names());
            s.inner.lock().unwrap().held = None;
            let told = crate::fake::opened(&Pending::new(&d.data.0), &*r).await;
            assert_eq!((s.names().len(), &*s.at("/c/pagina").text, d.noted()), (3, &b"vecchio"[..], false), "{told}")
        }
        // The program has ended, and the next try works: of all those names none stays.
        for tries in [1, 2, 3] {
            let s = server(&["/", "/c/", "/c/pagina=vecchio"], Ways { windows: true, old: true, ..Ways::default() });
            s.inner.lock().unwrap().held = Some("vecchio");
            let (r, d) = (s.remote().await, Desk::new());
            for _ in 0..tries {
                d.upload(&r, "pagina", "/c").await.unwrap().unwrap();
            }
            s.inner.lock().unwrap().held = None;
            assert_eq!(d.upload(&r, "pagina", "/c").await.unwrap().unwrap().done, 1);
            let told = crate::fake::opened(&Pending::new(&d.data.0), &*r).await;
            assert_eq!((s.names(), d.noted()), (["/", "/c", "/c/pagina"].map(String::from).into(), false), "{told}");
            assert!(s.at("/c/pagina").text == b"nuovo testo" && !told.contains(".prima"), "{told}")
        }
    }
    /// A virus scanner has the new file open: it gets its name all the same, although the server says no.
    #[tokio::test]
    async fn a_new_file_that_is_in_use() {
        for (old, there) in
            [(true, &["/", "/c/", "/c/pagina=vecchio"][..]), (true, &["/", "/c/"]), (false, &["/", "/c/"])]
        {
            let s = server(there, Ways { windows: true, old, ..Ways::default() });
            s.inner.lock().unwrap().held = Some("nuovo testo");
            let (r, d) = (s.remote().await, Desk::new());
            let o = d.upload(&r, "pagina", "/c").await.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len(), &*s.at("/c/pagina").text), (1, 0, &b"nuovo testo"[..]), "{o:?}");
            // The temporary name can't go yet, and somebody has to know of it.
            assert!(d.noted() && s.names().len() == 4, "{:?}", s.names());
            s.inner.lock().unwrap().held = None;
            let told = crate::fake::opened(&Pending::new(&d.data.0), &*r).await;
            assert_eq!((s.names().len(), d.noted()), (3, false), "{told}")
        }
    }
    /// For Windows a file nobody may write is one nobody may take a name away from. Renamed or moved it would have two.
    #[tokio::test]
    async fn a_file_nobody_may_write_on_windows() {
        let l = ["/", "/a/", "/b/", "/c/", "/a/modello=1@444"];
        let to = async |s: &Server, dir: &str| {
            let (r, items) = (s.remote().await, [Item { path: "/a/modello".into(), dir: false }]);
            let d = Desk::new();
            let o = d.run(async |job, books| relocate(job, books, &r, &items, dir, false, &mut vec![]).await).await;
            o.unwrap().unwrap()
        };
        let windows = Ways { windows: true, ..Ways::default() };
        let s = server(&l, windows);
        rename(&*s.remote().await, "/a/modello", "/a/nuovo").await.unwrap();
        assert_eq!((s.names().len(), s.at("/a/nuovo").mode), (5, 0o444));
        // In another folder, and on another disk. There it can be written: nobody can lock a file before it has its name.
        for (dir, mode) in [("/c", 0o444), ("/b", 0o644)] {
            let (s, file) = (server(&l, windows), format!("{dir}/modello"));
            let o = to(&s, dir).await;
            assert_eq!((o.done, o.skipped.len(), s.names().len()), (1, 0, 5), "{o:?} {:?}", s.names());
            assert_eq!((s.at(&file).mode, s.at(&file).text), (mode, b"1".to_vec()))
        }
        // To another disk, and some program has it open: the copy is there, and the original is as it was.
        let s = server(&l, windows);
        s.inner.lock().unwrap().stays = Some("/a/modello");
        let o = to(&s, "/b").await;
        assert_eq!((o.done, o.skipped.len(), s.at("/a/modello").mode), (1, 1, 0o444), "{o:?}");
        assert_eq!((s.names().len(), s.at("/b/modello").text), (6, b"1".to_vec()));
        // A virus scanner has the copy open when it is to get its name. Both stay, and the user knows where.
        let s = server(&["/", "/a/", "/b/", "/a/modello=1"], windows);
        s.inner.lock().unwrap().held = Some("1");
        let (r, d, items) = (s.remote().await, Desk::new(), [Item { path: "/a/modello".into(), dir: false }]);
        let o = d.run(async |job, books| relocate(job, books, &r, &items, "/b", false, &mut vec![]).await).await;
        let o = o.unwrap().unwrap();
        assert!(o.done == 0 && o.skipped[0].1.contains("due nomi: controlla /b/modello"), "{o:?}");
        s.inner.lock().unwrap().held = None;
        crate::fake::opened(&Pending::new(&d.data.0), &*r).await;
        assert_eq!(
            (s.names(), d.noted()),
            (["/", "/a", "/a/modello", "/b", "/b/modello"].map(String::from).into(), false)
        );
        // Some program has it open. Then neither of the two names can go, and whoever reads the message knows it.
        let s = server(&l, windows);
        s.inner.lock().unwrap().held = Some("1");
        let e = rename(&*s.remote().await, "/a/modello", "/a/nuovo").await.unwrap_err();
        assert!(e.contains("due nomi: controlla /a/nuovo"), "{e}");
        assert_eq!((s.names().len(), s.at("/a/modello").mode), (6, 0o444))
    }
    /// The folder a session starts in, or one that a program watches: Windows doesn't open it a second time.
    #[tokio::test]
    async fn a_folder_that_is_watched() {
        for old in [true, false] {
            let ways = Ways { windows: true, old, watched: Some("/c"), ..Ways::default() };
            let s = server(&["/", "/c/", "/c/pagina=vecchio"], ways);
            let (r, d) = (s.remote().await, Desk::new());
            let o = d.upload(&r, "pagina", "/c").await.unwrap().unwrap();
            assert_eq!((o.done, s.names().len(), &*s.at("/c/pagina").text), (1, 3, &b"nuovo testo"[..]));
            // Only that the last file has gone isn't on the disk yet, so the entry stays. Later it goes without a word.
            assert_eq!((s.inner.lock().unwrap().loose, d.noted()), (1, true));
            let told = crate::fake::opened(&Pending::new(&d.data.0), &*r).await;
            assert_eq!((&*told, s.names().len(), d.noted()), ("", 3, false))
        }
    }
    /// In that folder one may change files and make none. What is dragged there is written in its place, and there is
    /// nothing temporary that could come back: no entry waits for it.
    #[tokio::test]
    async fn a_folder_where_nothing_can_be_made() {
        let ways = Ways { windows: true, watched: Some("/c"), closed: Some("/c"), ..Ways::default() };
        let s = server(&["/", "/c/", "/c/pagina=vecchio"], ways);
        let (r, d) = (s.remote().await, Desk::new());
        let (mut w, rd) = tokio::io::duplex(64);
        w.write_all(b"nuovo").await.unwrap();
        drop(w);
        let f = Dropped { to: "/c/pagina".into(), size: 5, replace: true, seen: None, mtime: Some(7) };
        d.run(async |job, books| dropped(job, books, &*r, f, rd).await).await.unwrap();
        assert_eq!((&*s.at("/c/pagina").text, s.names().len(), d.noted()), (&b"nuovo"[..], 3, false))
    }
    /// After a colon Windows writes into a hidden part of another file, which then stays there empty.
    #[tokio::test]
    async fn names_windows_does_not_know() {
        let all = [
            "/",
            "/c/",
            "/a/",
            "/a/ok=1",
            "/a/log-10:30.txt=2",
            "/a/con=3",
            "/a/fine.=4",
            "/a/x\\y=5",
            "/a/d:/",
            "/a/d:/z=6",
        ];
        for windows in [true, false] {
            let s = server(&all, Ways { windows, ..Ways::default() });
            let (o, was) = (Desk::new().copy(&s.remote().await, "/a", true, "/c").await.unwrap().unwrap(), all.len());
            assert_eq!((o.done, o.skipped.len()), if windows { (1, 5) } else { (6, 0) }, "{o:?}");
            assert_eq!(s.names().len() - was, if windows { 2 } else { 8 }, "{:?}", s.names())
        }
        // Kept in his own folder one sees no drive, and Cygwin has no such rules.
        for (owner, n) in [(None, (1, 5)), (Some(7), (5, 1))] {
            let s = server(&all, Ways { windows: true, caged: true, owner, ..Ways::default() });
            let o = Desk::new().copy(&s.remote().await, "/a", true, "/c").await.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len()), n, "{owner:?}: {o:?}")
        }
        for (bad, n) in
            [(true, "a:b"), (true, "a/nul.txt"), (true, "a "), (true, "b?"), (false, "a.b/c d"), (false, "è")]
        {
            assert_eq!(not_for_windows(n).is_some(), bad, "{n}")
        }
    }
    /// The user's own file may end like a temporary one.
    #[tokio::test]
    async fn a_name_like_ours() {
        let s = server(&["/", "/bilancio.parziale=vecchio@600"], Ways::default());
        let (r, d) = (s.remote().await, Desk::new());
        d.run(async |_, books| write_text(&*r, books, "/bilancio.parziale", "nuovo", 9, false).await).await.unwrap();
        assert_eq!((s.at("/bilancio.parziale").text, s.names().len()), (b"nuovo".to_vec(), 2))
    }
    /// Another user of the server may write in the folder where the new file goes. As soon as something temporary is there
    /// he puts a link in its place, to what belongs to somebody else.
    #[tokio::test]
    async fn a_link_in_place_of_what_is_temporary() {
        fn swap(files: &mut Files) {
            let Some(tmp) = files.keys().find(|p| up(p) == "/pub" && p.ends_with(PARTIAL)).cloned() else { return };
            if files[&tmp].lock().unwrap().link.is_some() {
                return;
            }
            let to = if files[&tmp].lock().unwrap().dir { "/etc" } else { "/etc/a" };
            files.retain(|p, _| !inside(p, &tmp));
            files.insert(tmp, Arc::new(Mutex::new(Thing { link: Some(to.into()), ..Thing::default() })));
        }
        let all =
            ["/", "/etc/@700", "/etc/a=segreto@600", "/pub/@777", "/pub/pagina=sua@666", "/qui/", "/qui/foto/@711"];
        for (what, plain) in [("pagina", false), ("foto", false), ("/qui/foto", false), ("/qui/foto", true)] {
            for n in 1.. {
                let s = server(&all, Ways { plain, others: Some((n, swap)), ..Ways::default() });
                s.inner.lock().unwrap().files.insert(
                    "/qui/foto/a".into(),
                    Arc::new(Mutex::new(Thing { text: b"nuovo".into(), mode: 0o644, ..Thing::default() })),
                );
                let (etc, a) = (s.at("/etc"), s.at("/etc/a"));
                let (r, d) = (s.remote().await, Desk::new());
                let o = if what.starts_with('/') {
                    d.copy(&r, what, true, "/pub").await
                } else {
                    d.upload(&r, what, "/pub").await
                };
                assert!(s.at("/etc") == etc && s.at("/etc/a") == a, "{what}, {n}: {:?} {o:?}", s.at("/etc/a"));
                if s.inner.lock().unwrap().count < n {
                    break;
                }
            }
        }
    }
    /// It refuses everything and never says why. After the third file in a row there is no point in going on.
    #[tokio::test]
    async fn a_server_that_refuses_them_all() {
        let s = server(&["/", "/c/", "/a/", "/a/x=vecchio"], Ways { full: true, plain: true, ..Ways::default() });
        let (r, d) = (s.remote().await, Desk::new());
        for n in 0..9 {
            std::fs::write(d.pc.0.join(format!("foto/{n}")), "nuovo testo").unwrap()
        }
        let e = d.upload(&r, "foto", "/c").await.unwrap_err();
        assert!(e.contains("un file dopo l'altro") && !d.noted(), "{e}");
        assert_eq!(s.names().len(), 4);
        // With something that has arrived before, those that are missing are named.
        std::fs::write(d.pc.0.join("foto/0"), "altro").unwrap();
        let o = d.upload(&r, "foto", "/c").await.unwrap().unwrap();
        let late = o.skipped.iter().filter(|s| s.1 == "Non ancora copiato").count();
        assert!(o.done + o.skipped.len() == 10 && late > 0 && o.note.is_some(), "{o:?}")
    }
    /// Only closing a file tells that it didn't fit: until then it must not take the place of the earlier one.
    #[tokio::test]
    async fn a_disk_that_is_full_at_the_end() {
        for plain in [false, true] {
            let s = server(
                &["/", "/c/", "/c/pagina=vecchio", "/a/", "/a/x=nuovo"],
                Ways { full: true, plain, ..Ways::default() },
            );
            let (r, d) = (s.remote().await, Desk::new());
            let was = s.names();
            for o in [d.upload(&r, "pagina", "/c").await, d.copy(&r, "/a/x", false, "/c").await] {
                let o = o.unwrap().unwrap();
                assert_eq!((o.done, o.skipped.len()), (0, 1), "{o:?}")
            }
            assert_eq!((s.names(), s.at("/c/pagina").text, s.closed().await), (was, b"vecchio".to_vec(), true))
        }
    }
    /// Whether a folder has changed, without reading it. One that is gone has changed too.
    #[tokio::test]
    async fn touched() {
        let s = server(&["/", "/c/"], Ways::default());
        let r = s.remote().await;
        assert_eq!((r.touched("/c").await, r.touched("/d").await), (Ok(Some(9)), Ok(Some(-1))))
    }
    /// A large file goes on the server's disk while it arrives, and however it ends nothing stays open.
    #[tokio::test]
    async fn large() {
        const ALL: usize = 1_000_000;
        for (windows, old) in [(false, false), (false, true), (true, false)] {
            let there = if old { "/c/grande=vecchio" } else { "/c/" };
            let s = server(&["/", "/c/", there], Ways { windows, ..Ways::default() });
            let (r, d) = (s.remote().await, Desk::new());
            std::fs::write(d.pc.0.join("grande"), vec![b'x'; ALL]).unwrap();
            d.upload(&r, "grande", "/c").await.unwrap().unwrap();
            let l = s.inner.lock().unwrap().settled.clone();
            // This Windows opens nothing a second time: there it all comes at the end, as with a small file.
            assert!(
                l.last() == Some(&ALL) && if windows { l.len() == 1 } else { l.len() > 3 && l[0] < ALL / 2 },
                "{l:?}"
            );
            assert!(s.at("/c/grande").text.len() == ALL && s.closed().await && !d.noted());
        }
        for n in 1.. {
            let s = server(&["/", "/c/"], Ways::default());
            let (r, d) = (s.remote().await, Desk::new());
            std::fs::write(d.pc.0.join("grande"), vec![b'x'; ALL]).unwrap();
            let press = async {
                while s.inner.lock().unwrap().count < n {
                    tokio::task::yield_now().await
                }
                d.stop.cancel();
                std::future::pending::<()>().await
            };
            tokio::select! { _ = d.upload(&r, "grande", "/c") => {} () = press => {} }
            assert!(s.closed().await && s.names().len() < 4, "{n}: {:?}", s.names());
            if s.inner.lock().unwrap().count < n {
                break;
            }
        }
        // Nobody waits any more, in the middle of whatever it is. The first request opens the file: whoever leaves then
        // never hears what the server has called it.
        for n in 2.. {
            let s = server(&["/", "/c/"], Ways::default());
            let (r, text) = (s.remote().await, vec![b'x'; 300_000]);
            let mut from = &text[..];
            let reached = async {
                while s.inner.lock().unwrap().count < n {
                    tokio::task::yield_now().await
                }
            };
            tokio::select! {
                done = r.put("/c/grande", &mut from, 300_000, true, None) => {
                    done.unwrap();
                    break
                }
                () = reached => {}
            }
            assert!(s.closed().await, "{n}")
        }
    }
    /// A server lets only so many files be open at once.
    #[tokio::test]
    async fn no_file_stays_open() {
        let many: Vec<String> = (0..50).map(|i| format!("/a/sito/{i}=nuovo")).collect();
        let l: Vec<&str> =
            ["/", "/a/", "/b/", "/c/", "/a/sito/"].into_iter().chain(many.iter().map(|t| &**t)).collect();
        for plain in [false, true] {
            let s = server(&l, Ways { plain, ..Ways::default() });
            let (r, d) = (s.remote().await, Desk::new());
            d.copy(&r, "/a/sito", true, "/c").await.unwrap();
            let items = [Item { path: "/a/sito".into(), dir: true }];
            let o = d.run(async |job, books| relocate(job, books, &r, &items, "/b", false, &mut vec![]).await).await;
            let o = o.unwrap().unwrap();
            assert!(o.done == 1 && s.names().len() == 4 + 51 * 2 && !d.noted(), "{o:?}");
            let most = s.inner.lock().unwrap().most;
            assert!(most < 5 && s.closed().await, "{most}")
        }
        // Somebody has removed what was in a temporary folder. That shows when it is looked for, or when the folder goes.
        for look in [true, false] {
            let s = server(&["/", "/x/"], Ways::default());
            let r = s.remote().await;
            assert!(r.aside("/x/a", None, true).await.unwrap());
            s.inner.lock().unwrap().files.remove("/x/a");
            if look {
                assert_eq!(r.lstat("/x/a").await, Ok(None))
            } else {
                r.remove("/x", true).await.unwrap()
            }
            assert!(s.closed().await)
        }
        // The same with the temporary file itself, or the user stops.
        fn clear(files: &mut Files) {
            files.retain(|p, _| !p.ends_with(PARTIAL))
        }
        for (n, stop) in (1..).flat_map(|n| [(n, false), (n, true)]) {
            let others = Some((n, clear as fn(&mut Files))).filter(|_| !stop);
            let s = server(&["/", "/c/"], Ways { others, ..Ways::default() });
            let (r, d) = (s.remote().await, Desk::new());
            let press = async {
                while stop && s.inner.lock().unwrap().count < n {
                    tokio::task::yield_now().await
                }
                if stop {
                    d.stop.cancel()
                }
                std::future::pending::<()>().await
            };
            tokio::select! { _ = d.upload(&r, "pagina", "/c") => {} () = press => {} }
            assert!(s.closed().await, "{n}");
            if s.inner.lock().unwrap().count < n {
                break;
            }
        }
    }
}

/// Against the program that really does it, OpenSSH's sftp-server, without a network in between:
/// cargo test -- --ignored --test-threads=1 real_server
#[cfg(all(test, unix))]
mod real_server {
    use super::*;
    use crate::{
        download,
        fake::{ALL, Dir, Fake, Yes, key, opened, world},
        pending::Pending,
        relocate::relocate,
        transfer::{Item, Job, Outcome, chosen, copy, delete, upload},
    };
    use std::{
        collections::BTreeMap,
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
        path::{Path, PathBuf},
        sync::Mutex,
        time::Instant,
    };
    use tokio::process::{Child, Command};
    use tokio_util::sync::CancellationToken;

    /// One process per channel. Killing them all is a line that drops.
    #[derive(Default, Clone)]
    pub struct Program(Arc<Mutex<Vec<Child>>>);
    impl Program {
        pub fn start(&self) -> E<Boxed> {
            // As many open files as after a login.
            let mut c = Command::new("sh");
            c.args(["-c", "ulimit -n 1024; exec /usr/lib/openssh/sftp-server"]);
            c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true);
            let mut c = c.spawn().map_err(|e| e.to_string())?;
            let io = tokio::io::join(c.stdout.take().unwrap(), c.stdin.take().unwrap());
            self.0.lock().unwrap().push(c);
            Ok(Box::new(io))
        }
        fn door(&self) -> Door {
            let me = self.clone();
            Door::Test(Box::new(move || me.start()))
        }
        fn kill(&self) {
            self.0.lock().unwrap().iter_mut().for_each(|c| drop(c.start_kill()))
        }
        async fn remote(&self) -> Arc<dyn Remote> {
            Arc::new(Sftp::open(self.door()).await.unwrap())
        }
    }
    /// Two folders on two disks, as in the container of the tests: the second one is small.
    struct Two {
        disk: Dir,
        small: Dir,
        data: Dir,
    }
    fn two() -> Two {
        let here = |base: &str| {
            let d = Path::new(base).join(format!("plancia-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&d).unwrap();
            Dir(d)
        };
        let t = Two { disk: here("/tmp"), small: here("/dev/shm"), data: here("/tmp") };
        let dev = |d: &Dir| d.0.metadata().unwrap().dev();
        assert_ne!(dev(&t.disk), dev(&t.small), "servono due dischi diversi");
        t
    }
    impl Two {
        fn at(&self, n: &str) -> String {
            self.disk.0.join(n).to_str().unwrap().into()
        }
        fn far(&self) -> String {
            self.small.0.to_str().unwrap().into()
        }
        /// A tree with everything a move has to keep.
        fn tree(&self) {
            fs::create_dir_all(self.at("sito/privata/fondo")).unwrap();
            for (n, t, mode) in [("sito/index", "<html>", 0o644), ("sito/privata/chiave", "segreta", 0o400)] {
                fs::write(self.at(n), t).unwrap();
                fs::set_permissions(self.at(n), PermissionsExt::from_mode(mode)).unwrap()
            }
            fs::write(self.at("sito/privata/fondo/grande"), vec![7; 300_000]).unwrap();
            fs::write(self.at("sito/vuoto"), "").unwrap();
            for (n, mode) in [("sito/privata/fondo", 0o700), ("sito/privata", 0o1710), ("sito", 0o2751)] {
                fs::set_permissions(self.at(n), PermissionsExt::from_mode(mode)).unwrap()
            }
            for n in ["sito/index", "sito/privata/fondo", "sito/privata", "sito"] {
                let f = fs::File::open(self.at(n)).unwrap();
                f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_234_567_890)).unwrap()
            }
        }
        async fn run<T>(&self, work: impl AsyncFnOnce(&Job<'_>, &Books<'_>) -> T) -> (T, Vec<String>) {
            let (yes, pending) = (Yes::default(), Pending::new(&self.data.0));
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let r = work(&Job { front: &yes, stop: CancellationToken::new() }, &books).await;
            let l = yes.0.lock().unwrap().clone();
            (r, l)
        }
        fn noted(&self) -> bool {
            self.data.0.join("in-corso.json").exists()
        }
    }
    /// Path → permissions, time, content.
    fn seen(d: &str) -> BTreeMap<String, (u32, i64, Vec<u8>)> {
        let mut out = BTreeMap::new();
        let mut todo = vec![PathBuf::from(d)];
        while let Some(p) = todo.pop() {
            let m = p.symlink_metadata().unwrap();
            let c = if m.is_dir() {
                todo.extend(fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
                b"/".to_vec()
            } else if m.is_symlink() {
                fs::read_link(&p).unwrap().into_os_string().into_encoded_bytes()
            } else if m.is_file() {
                fs::read(&p).unwrap()
            } else {
                b"|".to_vec()
            };
            out.insert(p.strip_prefix(d).unwrap().to_str().unwrap().into(), (m.mode(), m.mtime(), c));
        }
        out
    }
    fn item(path: String) -> Item {
        let dir = Path::new(&path).is_dir();
        Item { path, dir }
    }
    async fn move_it(
        job: &Job<'_>,
        books: &Books<'_>,
        r: &Arc<dyn Remote>,
        from: &str,
        to: &str,
    ) -> E<Option<Outcome>> {
        relocate(job, books, r, &[item(from.into())], to, false, &mut vec![from.into()]).await
    }

    #[tokio::test]
    #[ignore]
    async fn the_server_copies_by_itself() {
        let t = two();
        // More than two pieces, with an end that isn't round.
        let big: Vec<u8> = (0..(130 << 20) + 12345u32).map(|i| (i * 7 + (i >> 9)) as u8).collect();
        fs::write(t.at("grande"), &big).unwrap();
        fs::create_dir(t.at("qui")).unwrap();
        let p = Program::default();
        let r = p.remote().await;
        let t0 = Instant::now();
        let steps = Mutex::new(vec![]);
        assert!(r.aside(&t.at("qui/copia"), None, true).await.unwrap());
        assert!(
            r.twin(&t.at("grande"), &Entry::default(), &t.at("qui/copia"), None, &|n| steps.lock().unwrap().push(n))
                .await
                .unwrap()
        );
        println!("130 MB in {:?}", t0.elapsed());
        assert_eq!(*steps.lock().unwrap(), [64 << 20, 128 << 20, big.len() as u64]);
        assert!(fs::read(t.at("qui/copia")).unwrap() == big);
        assert!(r.settles().await);
        r.settle(&t.at("qui")).await.unwrap();
        // The size of these files is 0, and yet there is something in them: only reading tells.
        fs::remove_file(t.at("qui/copia")).unwrap();
        let (o, _) = t
            .run(async |job, books| copy(job, books, &r, &[item("/proc/version".into())], &r, &t.at("qui")).await)
            .await;
        assert_eq!(o.unwrap().unwrap().done, 1);
        assert_eq!(fs::read(t.at("qui/version")).unwrap(), fs::read("/proc/version").unwrap());
        assert!(!t.noted())
    }
    #[tokio::test]
    #[ignore]
    async fn to_another_disk_and_back() {
        let t = two();
        t.tree();
        let was = seen(&t.at("sito"));
        let r = Program::default().remote().await;
        assert_ne!(r.disk(&t.at("")).await, r.disk(&t.far()).await);
        let (o, _) = t.run(async |job, books| move_it(job, books, &r, &t.at("sito"), &t.far()).await).await;
        let mut o = o.unwrap().unwrap();
        assert!(o.hint.take().is_some_and(|n| n.contains("Attributi estesi")));
        assert_eq!(o, Outcome { done: 1, names: vec!["sito".into()], ..Outcome::default() });
        assert!(seen(&(t.far() + "/sito")) == was, "permessi, orari e contenuto");
        assert_eq!(seen(&t.at("")).len(), 1);
        // A single file, and back.
        let (o, _) =
            t.run(async |job, books| move_it(job, books, &r, &(t.far() + "/sito/index"), &t.at("")).await).await;
        assert_eq!(o.unwrap().unwrap().done, 1);
        assert!(seen(&t.at("index"))[""] == was["index"]);
        assert!(!t.noted() && seen(&t.far()).len() == was.len());
        // A folder nobody may write in: the originals couldn't be removed, so nothing is copied either.
        let d = t.far() + "/sito/privata";
        fs::set_permissions(&d, PermissionsExt::from_mode(0o500)).unwrap();
        let (o, _) = t.run(async |job, books| move_it(job, books, &r, &(t.far() + "/sito"), &t.at("")).await).await;
        let o = o.unwrap().unwrap();
        assert!(o.done == 0 && o.skipped[0].1.contains("non puoi scrivere"), "{o:?}");
        assert!(!t.noted() && seen(&t.at("")).len() == 2);
        fs::set_permissions(&d, PermissionsExt::from_mode(0o700)).unwrap()
    }
    /// The server lets about a thousand files be open at once.
    #[tokio::test]
    #[ignore]
    async fn more_files_than_can_be_open() {
        let t = two();
        fs::create_dir(t.at("sito")).unwrap();
        for i in 0..1200 {
            fs::write(t.at(&format!("sito/{i}")), "x").unwrap()
        }
        let r = Program::default().remote().await;
        let (o, _) = t.run(async |job, books| move_it(job, books, &r, &t.at("sito"), &t.far()).await).await;
        assert_eq!(o.unwrap().unwrap().done, 1);
        assert_eq!((seen(&(t.far() + "/sito")).len(), seen(&t.at("")).len(), t.noted()), (1201, 1, false))
    }
    #[tokio::test]
    #[ignore]
    async fn links_pipes_and_replacing() {
        let t = two();
        t.tree();
        let r = Program::default().remote().await;
        assert!(std::process::Command::new("mkfifo").arg(t.at("sito/pipe")).status().unwrap().success());
        symlink(t.at("sito/index"), t.at("sito/link")).unwrap();
        symlink("/manca", t.at("sito/rotto")).unwrap();
        symlink("/", t.at("sito/tutto")).unwrap();
        let was = seen(&t.at("sito"));
        // None of these can be moved to another disk as it is, and a pipe must not be opened.
        let (o, _) = t.run(async |job, books| move_it(job, books, &r, &t.at("sito"), &t.far()).await).await;
        let o = o.unwrap().unwrap();
        assert_eq!((o.done, o.skipped.len()), (0, 1), "{o:?}");
        assert!(seen(&t.at("sito")) == was && seen(&t.far()).len() == 1);
        // A copy leaves them out and says so.
        let (o, _) = t.run(async |job, books| copy(job, books, &r, &[item(t.at("sito"))], &r, &t.far()).await).await;
        let o = o.unwrap().unwrap();
        assert_eq!((o.done, o.skipped.len()), (5, 3), "{o:?}");
        let mut now = seen(&(t.far() + "/sito"));
        assert_eq!(now.remove("link").unwrap().2, b"<html>");
        let mut left = was.clone();
        left.retain(|k, _| !matches!(&**k, "pipe" | "link" | "rotto" | "tutto"));
        assert_eq!(now.keys().collect::<Vec<_>>(), left.keys().collect::<Vec<_>>());
        for (k, v) in &now {
            assert_eq!((v.0 & 0o777, &v.2), (left[k].0 & 0o777, &left[k].2), "{k}");
            assert!(v.2 == b"/" || v.1 == left[k].1, "{k}")
        }
        // Moving in place of a file, and a link in place of the file it leads to.
        fs::write(t.at("index"), "vecchio").unwrap();
        let (o, q) = t.run(async |job, books| move_it(job, books, &r, &t.at("sito/index"), &t.at("")).await).await;
        assert_eq!((o.unwrap().unwrap().done, q.len()), (1, 1));
        assert!(seen(&t.at("index"))[""] == was["index"]);
        symlink(t.at("index"), t.at("sito/index")).unwrap();
        let (o, _) = t.run(async |job, books| move_it(job, books, &r, &t.at("sito/index"), &t.at("")).await).await;
        assert_eq!(o.unwrap().unwrap().skipped.len(), 1);
        assert_eq!(fs::read(t.at("index")).unwrap(), b"<html>");
        // The same folder by two paths: the file must not replace itself.
        symlink(t.at(""), t.far() + "/altra").unwrap();
        let (o, _) =
            t.run(async |job, books| move_it(job, books, &r, &t.at("index"), &(t.far() + "/altra")).await).await;
        assert_eq!(o.unwrap().unwrap().skipped.len(), 1);
        assert_eq!(fs::read(t.at("index")).unwrap(), b"<html>");
        // Deleting: links and pipes are removed, what they lead to stays.
        let (o, _) = t.run(async |job, _| delete(job, &*r, &[item(t.far() + "/sito"), item(t.at("sito"))]).await).await;
        let o = o.unwrap().unwrap();
        assert!(o.skipped.is_empty() && !Path::new(&t.at("sito")).exists(), "{o:?}");
        assert!(
            !Path::new(&(t.far() + "/altra")).symlink_metadata().unwrap().is_dir()
                && Path::new(&t.at("index")).exists()
        );
        assert!(!t.noted())
    }
    #[tokio::test]
    #[ignore]
    async fn a_full_disk() {
        let t = two();
        let room = 200 << 20;
        fs::create_dir(t.at("sito")).unwrap();
        fs::write(t.at("sito/a"), "piccolo").unwrap();
        fs::write(t.at("sito/b"), vec![1u8; room]).unwrap();
        fs::write(t.at("sito/c"), "dopo").unwrap();
        let was = seen(&t.at("sito"));
        for twin in [true, false] {
            let p = Program::default();
            let s = Sftp::open(p.door()).await.unwrap();
            if !twin {
                *s.second.lock().await = Second::Refused
            }
            let r: Arc<dyn Remote> = Arc::new(s);
            let (o, _) = t.run(async |job, books| move_it(job, books, &r, &t.at("sito"), &t.far()).await).await;
            let o = o.unwrap().unwrap();
            assert!(seen(&t.at("sito")) == was, "l'originale è intero");
            if twin {
                assert_eq!((o.done, o.skipped.len(), seen(&t.far()).len()), (0, 1, 1))
            }
            let _ = fs::remove_dir_all(t.far() + "/sito");
            // A copy: the others arrive, the one that didn't fit is named.
            let (o, _) =
                t.run(async |job, books| copy(job, books, &r, &[item(t.at("sito"))], &r, &t.far()).await).await;
            let o = o.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len()), (2, 1), "{o:?}");
            assert!(twin || o.skipped[0].1 == no_room(), "{o:?}");
            assert_eq!(seen(&t.far()).keys().collect::<Vec<_>>(), ["", "sito", "sito/a", "sito/c"]);
            fs::remove_dir_all(t.far() + "/sito").unwrap();
            assert!(!t.noted())
        }
    }
    /// The line drops at any moment, a hundred times. The next opening puts the server in order.
    #[tokio::test]
    #[ignore]
    async fn a_line_that_drops() {
        let (mut early, mut over) = (0, 0);
        for i in 0..120u64 {
            let t = two();
            t.tree();
            for n in 0..6 {
                fs::write(t.at(&format!("sito/f{n}")), vec![n; 2_000_000]).unwrap()
            }
            fs::create_dir(t.at("altrove")).unwrap();
            let was = seen(&t.at("sito"));
            let p = Program::default();
            let r = p.remote().await;
            let far = i % 3 == 0;
            let to = if far { t.far() } else { t.at("altrove") };
            let kill = async {
                sleep(Duration::from_micros(500 + i * 400)).await;
                p.kill();
                std::future::pending::<()>().await
            };
            let work = t.run(async |job, books| {
                if far {
                    move_it(job, books, &r, &t.at("sito"), &to).await
                } else if i % 3 == 1 {
                    copy(job, books, &r, &[item(t.at("sito"))], &r, &to).await
                } else {
                    upload(job, books, &*r, vec![PathBuf::from(t.at("sito"))], &to).await
                }
            });
            let (o, _) = tokio::select! { o = work => o, () = kill => unreachable!() };
            p.kill();
            let (noted, told) = (t.noted(), format!("{o:?}"));
            let r = Program::default().remote().await;
            let pending = Pending::new(&t.data.0);
            let news = opened(&pending, &*r).await;
            assert!(!t.noted(), "{i}: {news}");
            let now = seen(&to);
            let said = format!("{i}: {told}\n{news}\n{:?}", now.keys());
            assert!(!now.keys().any(|k| k.contains(PARTIAL)), "{said}");
            let copied: BTreeMap<_, _> =
                now.iter().filter_map(|(k, v)| Some((k.strip_prefix("sito")?.trim_start_matches('/'), v))).collect();
            for (k, v) in &copied {
                assert!(v.2 == was[*k].2, "{k} non è intero, {said}")
            }
            let left = if Path::new(&t.at("sito")).exists() { seen(&t.at("sito")) } else { BTreeMap::new() };
            if far {
                // All or nothing.
                assert!(copied.is_empty() && left == was || copied.len() == was.len(), "{said}");
                if !copied.is_empty() {
                    assert!(copied.iter().all(|(k, v)| **v == was[*k]), "{said}");
                    assert!(left.is_empty() || told.contains("skipped: [(") || !news.is_empty(), "{said}")
                }
            } else {
                assert!(left == was)
            }
            if noted { early += 1 } else { over += 1 }
        }
        println!("interrotte {early}, finite {over}");
        assert!(early > 20 && over > 5, "le interruzioni non hanno colpito: {early} e {over}")
    }
    /// Three files that nobody has chosen, in a folder another path leads to.
    fn others(t: &Two) -> String {
        let d = t.at("etc");
        fs::create_dir(&d).unwrap();
        for n in ["passwd", "shadow", "fstab"] {
            fs::write(format!("{d}/{n}"), format!("vero {n}")).unwrap()
        }
        fs::set_permissions(format!("{d}/shadow"), PermissionsExt::from_mode(0o600)).unwrap();
        d
    }
    /// Another user of the server owns the folder and puts a link in its place while the question is on the screen.
    struct Swap(String, String);
    #[async_trait]
    impl crate::transfer::Front for Swap {
        async fn ask(&self, _: crate::transfer::Question) -> E<bool> {
            fs::rename(&self.0, format!("{}.via", self.0)).unwrap();
            symlink(&self.1, &self.0).unwrap();
            Ok(true)
        }
        async fn choose(&self, _: &str, _: &[crate::clash::Clash]) -> E<Option<Vec<crate::clash::Want>>> {
            unreachable!()
        }
        fn show(&self, _: crate::transfer::Progress<'_>) {}
    }
    #[tokio::test]
    #[ignore]
    async fn a_folder_swapped_during_the_question() {
        let t = two();
        let etc = others(&t);
        let was = seen(&etc);
        fs::create_dir_all(t.at("pub/roba")).unwrap();
        for n in ["passwd", "shadow", "fstab"] {
            fs::write(t.at(&format!("pub/roba/{n}")), "esca").unwrap()
        }
        let r = Program::default().remote().await;
        let front = Swap(t.at("pub/roba"), etc.clone());
        let o = delete(&Job { front: &front, stop: CancellationToken::new() }, &*r, &[item(t.at("pub/roba"))]).await;
        assert_eq!(o.unwrap().unwrap().done, 0);
        assert!(seen(&etc) == was);
        // The same between the copy and the removal of the originals of a move to another disk.
        let (dir, home) = (t.at("pub/roba.via"), Home::of(&*r, &t.at("pub")).await);
        assert!(home.check(&*r, &dir).await.is_ok() && home.check(&*r, &t.at("pub/roba")).await.is_err())
    }
    /// Waits until somebody has made something in `dir`, or closed something he was reading, and then does `what`.
    fn when(mask: u32, dir: &str, what: impl FnOnce() + Send + 'static) -> std::thread::JoinHandle<()> {
        let dir = std::ffi::CString::new(dir).unwrap();
        // SAFETY: a text that ends with a zero, and a buffer of the length that is declared.
        let fd = unsafe { libc::inotify_init1(0) };
        assert!(unsafe { libc::inotify_add_watch(fd, dir.as_ptr(), mask) } >= 0);
        std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            unsafe { libc::read(fd, b.as_mut_ptr().cast(), b.len()) };
            what();
            unsafe { libc::close(fd) };
        })
    }
    /// After an interruption the number of the operation can be read in the names it has left. Somebody makes a folder
    /// with it, and as soon as that has been listed he puts a link in place of a folder inside.
    #[tokio::test]
    #[ignore]
    async fn the_clean_up_and_a_link() {
        for _ in 0..20 {
            let t = two();
            let etc = others(&t);
            let was = seen(&etc);
            let r = Program::default().remote().await;
            let pending = Pending::new(&t.data.0);
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            fs::create_dir(t.at("pub")).unwrap();
            let place = crate::pending::Place { folders: vec![t.at("pub")], ..Default::default() };
            let id = books.open(&*r, Step::Copy, place).await.unwrap().id().to_string();
            let evil = t.at(&format!("pub/x.{id}.parziale"));
            fs::create_dir_all(format!("{evil}/c")).unwrap();
            let (c, link) = (format!("{evil}/c"), etc.clone());
            let swap = when(libc::IN_CLOSE_NOWRITE, &evil, move || {
                if fs::remove_dir(&c).is_ok() {
                    let _ = symlink(link, c);
                }
            });
            opened(&pending, &*r).await;
            swap.join().unwrap();
            assert!(seen(&etc) == was)
        }
    }
    /// The same with the temporary file, as soon as it appears, and with a file that has been listed to be copied.
    #[tokio::test]
    #[ignore]
    async fn a_file_that_becomes_a_link() {
        for i in 0..40 {
            let t = two();
            let etc = others(&t);
            let was = seen(&etc);
            for d in ["pub", "pub/roba", "www"] {
                fs::create_dir(t.at(d)).unwrap()
            }
            fs::write(t.at("pagina"), "dell'utente").unwrap();
            fs::write(t.at("pub/roba/leggimi"), "esca").unwrap();
            let shadow = format!("{etc}/shadow");
            let r = Program::default().remote().await;
            let swap = if i < 20 {
                let dir = t.at("pub");
                when(libc::IN_CREATE, &t.at("pub"), move || {
                    let mut l = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path());
                    if let Some(tmp) = l.find(|p| p.to_str().unwrap().ends_with(PARTIAL)) {
                        let _ = fs::remove_file(&tmp).and_then(|()| symlink(&shadow, &tmp));
                    }
                })
            } else {
                let f = t.at("pub/roba/leggimi");
                when(libc::IN_CLOSE_NOWRITE, &t.at("pub/roba"), move || {
                    let _ = fs::remove_file(&f).and_then(|()| symlink(&shadow, &f));
                })
            };
            let _ = t
                .run(async |job, books| match i {
                    0..10 => upload(job, books, &*r, vec![t.at("pagina").into()], &t.at("pub")).await,
                    10..20 => copy(job, books, &r, &[item(t.at("pagina"))], &r, &t.at("pub")).await,
                    _ => copy(job, books, &r, &[item(t.at("pub/roba"))], &r, &t.at("www")).await,
                })
                .await;
            swap.join().unwrap();
            assert!(seen(&etc) == was, "{i}: scritto nel file di altri");
            let got = seen(&t.at("www"));
            assert!(!got.values().any(|f| f.2 == b"vero shadow"), "{i}: letto il file di altri")
        }
    }
    /// The PC's file is the server's file (a share, or a session to this same PC), in a folder where nothing new can be
    /// made: rewriting it in place would empty it before it is read.
    #[tokio::test]
    #[ignore]
    async fn a_file_uploaded_onto_itself() {
        let t = two();
        fs::create_dir(t.at("etc")).unwrap();
        fs::write(t.at("etc/conf"), vec![b'x'; 3_000_000]).unwrap();
        fs::set_permissions(t.at("etc"), PermissionsExt::from_mode(0o555)).unwrap();
        let r = Program::default().remote().await;
        let (o, q) =
            t.run(async |job, books| upload(job, books, &*r, vec![t.at("etc/conf").into()], &t.at("etc")).await).await;
        fs::set_permissions(t.at("etc"), PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!((o.unwrap().unwrap().skipped.len(), q.len()), (1, 1));
        assert_eq!(fs::metadata(t.at("etc/conf")).unwrap().len(), 3_000_000);
        assert!(!t.noted())
    }
    /// From another server: what everybody could change there nobody else can change here, and what shows no permissions
    /// doesn't stay closed. A name with a zero in it would make sftp-server end.
    #[tokio::test]
    #[ignore]
    async fn from_another_server() {
        let t = two();
        let r = Program::default().remote().await;
        let there =
            ["/", "/a/", "/a/sito/@777", "/a/sito/x=x@666", "/a/sito/i=i@0", "/a/sito/b\0x=2", "/a/sito/z=z@600"];
        let a: Arc<dyn Remote> = Fake::new(world(&there), ALL);
        let l = [Item { path: "/a/sito".into(), dir: true }];
        let (o, _) = t.run(async |job, books| copy(job, books, &a, &l, &r, &t.at("")).await).await;
        assert_eq!(o.unwrap().unwrap().done, 3);
        let mode = |n: &str| fs::metadata(t.at(n)).unwrap().mode() & 0o777;
        assert_eq!(["sito", "sito/x", "sito/i", "sito/z"].map(mode), [0o755, 0o644, 0o644, 0o600]);
        // A folder that may be listed and not entered looks empty.
        fs::set_permissions(t.at("sito"), PermissionsExt::from_mode(0o644)).unwrap();
        fs::create_dir(t.at("qui")).unwrap();
        let l = [Item { path: t.at("sito"), dir: true }];
        let (o, _) = t.run(async |job, books| copy(job, books, &r, &l, &r, &t.at("qui")).await).await;
        let (d, _) = t.run(async |job, _| delete(job, &*r, &l).await).await;
        fs::set_permissions(t.at("sito"), PermissionsExt::from_mode(0o755)).unwrap();
        for o in [o, d] {
            let o = o.unwrap().unwrap();
            assert!(o.done == 0 && o.skipped[0].1.contains("Permesso negato"), "{o:?}")
        }
    }
    /// The times have only seconds: what is written again in the same second as before must not pass for the same.
    #[tokio::test]
    #[ignore]
    async fn a_change_in_the_same_second() {
        let t = two();
        fs::create_dir(t.at("sito")).unwrap();
        fs::write(t.at("sito/z"), vec![7u8; 60 << 20]).unwrap();
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
        sleep(Duration::from_nanos(1_050_000_000 - now().subsec_nanos() as u64)).await;
        fs::write(t.at("sito/a"), "stato 1").unwrap();
        let f = t.at("sito/a");
        let writer = tokio::spawn(async move {
            sleep(Duration::from_millis(60)).await;
            let f = fs::OpenOptions::new().write(true).open(f);
            f.and_then(|mut f| std::io::Write::write_all(&mut f, b"stato 2")).unwrap()
        });
        let r = Program::default().remote().await;
        let (o, _) = t.run(async |job, books| move_it(job, books, &r, &t.at("sito"), &t.far()).await).await;
        writer.await.unwrap();
        let (a, b) = (seen(&t.at("")), seen(&t.far()));
        assert!(a.values().chain(b.values()).any(|f| f.2 == b"stato 2"), "{o:?}")
    }
    /// The same for a download, on this side.
    #[tokio::test]
    #[ignore]
    async fn a_download_that_drops() {
        for i in 0..40u64 {
            let t = two();
            t.tree();
            let was = seen(&t.at("sito"));
            let p = Program::default();
            let r = p.remote().await;
            let killer = p.clone();
            tokio::spawn(async move {
                sleep(Duration::from_micros(300 + i * 300)).await;
                killer.kill()
            });
            let (o, _) = t
                .run(async |job, books| {
                    let tops = chosen(job, &*r, &[item(t.at("sito"))], &mut vec![]).await?;
                    let names = download::called(&tops);
                    download::download(job, books.pending, &*r, tops, &t.small.0, &names, false).await
                })
                .await;
            let now = seen(&t.far());
            for (k, v) in now.iter().filter(|x| x.0.starts_with("sito")) {
                assert!(v.2 == was[k["sito".len()..].trim_start_matches('/')].2, "{i}: {k} {o:?}")
            }
            assert!(!t.noted(), "di qua si mette in ordine subito")
        }
    }
}
