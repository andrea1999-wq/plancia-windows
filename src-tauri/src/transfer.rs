//! Copying between servers and from this PC, deleting, files dragged into the window. First the whole tree is listed, then
//! there is a single question, then the files go one at a time: each one is complete under its name, or isn't there.
use crate::{
    app::{App, Q, heavy},
    clash::{Clash, Names, Side, Want, other_kind},
    files::{
        Cap, Draft, Entry, Goal, Home, Look, Remote, Stuck, base, descend, exists, full, incomplete, join, link, list,
        missing, no_reason, no_room, not_for_windows, special, up,
    },
    pending::{AtWork, Books, Op, Pass, Place, Step, shown, some},
    tr,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf},
    sync::oneshot,
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

type E<T> = Result<T, String>;

/// Something chosen in the panel. `dir`: to delete, a link to a folder isn't one.
#[derive(Deserialize, Clone, Debug)]
pub struct Item {
    pub path: String,
    pub dir: bool,
}
/// How an operation ended.
#[derive(Serialize, Default, Debug, PartialEq)]
pub struct Outcome {
    pub done: usize,
    /// What is now in the target folder because of it.
    pub names: Vec<String>,
    /// Path and reason.
    pub skipped: Vec<(String, String)>,
    /// Something the user has to know, for example where a file has ended up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// How many the user wanted to leave as they are.
    #[serde(skip_serializing_if = "none")]
    pub left: usize,
    /// Said in place of the good news, because it went another way than expected. Nobody has to do anything about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The user was asked about a move and wanted a copy.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub copied: bool,
}
/// More names than that nobody reads.
const MANY: usize = 500;
fn none(n: &usize) -> bool {
    *n == 0
}
impl Outcome {
    pub fn note(&mut self, t: String) {
        self.note = Some(match self.note.take() {
            Some(n) => format!("{n}\n{t}"),
            None => t,
        })
    }
    pub fn named(&mut self, name: &str) {
        if !self.names.iter().any(|n| n == name) {
            self.names.push(name.into())
        }
    }
    /// The same for what can be taken up again: what has arrived is there as a whole.
    pub fn halfway(self, job: &Job<'_>, why: String, of: usize) -> E<Option<Self>> {
        let again = self.done > 0 && !job.stop.is_cancelled();
        let mut out = self.stopped(job, why, of)?;
        if let Some(o) = out.as_mut().filter(|_| again) {
            o.note(tr!("Ripeti e scegli «Salta» per quelli che ci sono già: così arriva solo il resto"))
        }
        Ok(out)
    }
    /// These weren't even begun. Whoever comes back must see what is missing, and not count it.
    pub fn missing(&mut self, names: impl ExactSizeIterator<Item = String>) {
        let n = names.len();
        self.skipped.extend(names.take(MANY).map(|n| (n, tr!("Non ancora copiato"))));
        if n > MANY {
            self.skipped.push((format!("… +{}", n - MANY), tr!("Non ancora copiato")))
        }
    }
    /// What came of a part of it that was done another way.
    pub fn add(&mut self, other: Self) {
        self.done += other.done;
        self.left += other.left;
        other.names.iter().for_each(|n| self.named(n));
        self.skipped.extend(other.skipped);
        other.note.into_iter().for_each(|n| self.note(n));
        self.hint = self.hint.take().or(other.hint)
    }
    /// After an interruption, with `of` things to do in all. `None` = nothing has happened.
    pub fn stopped(mut self, job: &Job<'_>, why: String, of: usize) -> E<Option<Self>> {
        if self.done == 0 && self.note.is_none() {
            // A stop says nothing more, unless it has left something the user has to know.
            return if job.stop.is_cancelled() && why == stopped() { Ok(None) } else { Err(why) };
        }
        // Whoever has stopped it knows why.
        if job.stop.is_cancelled() && why == stopped() {
            self.hint = Some(tr!("Interrotto dopo {0} di {1}", self.done, of))
        } else {
            self.note(tr!("{0}. Fatti prima: {1} di {2}", why, self.done, of))
        }
        Ok(Some(self))
    }
}

pub struct Question {
    pub title: String,
    pub text: String,
    pub ok: String,
    pub danger: bool,
}
pub struct Progress<'a> {
    pub name: &'a str,
    pub done: u64,
    pub total: u64,
    /// File `n` of `of`; 0 = it isn't known how many there are.
    pub n: usize,
    pub of: usize,
}
/// Whoever is in front of an operation: the window, or a test.
#[async_trait]
pub trait Front: Send + Sync {
    /// An error if nobody has answered: whoever comes back must know that nothing has happened.
    async fn ask(&self, q: Question) -> E<bool>;
    /// The same with a second way of doing it, for whose button `other` is the word: `Some(true)` = that one.
    async fn either(&self, q: Question, _other: String) -> E<Option<bool>> {
        Ok(self.ask(q).await?.then_some(false))
    }
    /// What is to become of each of these, in the folder `at`. `None` = then nothing at all.
    async fn choose(&self, at: &str, l: &[Clash]) -> E<Option<Vec<Want>>>;
    fn show(&self, p: Progress<'_>);
    /// The name of the session, as the user gave it: with several servers open a question must say which one it means.
    fn server(&self) -> String {
        String::new()
    }
}
pub struct Window {
    pub app: &'static App,
    pub tab: String,
}
#[async_trait]
impl Front for Window {
    async fn ask(&self, q: Question) -> E<bool> {
        let q = Q { title: q.title, text: Some(q.text), ok: q.ok, danger: q.danger, ..Q::default() };
        // Listing a large folder takes long enough for the user to leave: the question waits until he is back.
        let answer = self.app.ask_within("main", q, Duration::MAX).await;
        answer.map(|a| a.is_some()).map_err(|()| unanswered())
    }
    async fn either(&self, q: Question, other: String) -> E<Option<bool>> {
        let q =
            Q { title: q.title, text: Some(q.text), ok: q.ok, other: Some(other), danger: q.danger, ..Q::default() };
        let answer = self.app.ask_within("main", q, Duration::MAX).await.map_err(|()| unanswered())?;
        Ok(answer.map(|a| !a.is_empty()))
    }
    async fn choose(&self, at: &str, l: &[Clash]) -> E<Option<Vec<Want>>> {
        let clash = Some(json!({ "at": at, "list": l }));
        let q = Q { title: tr!("Esiste già"), ok: tr!("Avanti"), clash, ..Q::default() };
        let Some(a) = self.app.ask_within("main", q, Duration::MAX).await.map_err(|()| unanswered())? else {
            return Ok(None);
        };
        let all: Option<Vec<Want>> = a.iter().map(|t| Want::read(t)).collect();
        let fits =
            |a: &Vec<Want>| a.len() == l.len() && !a.iter().zip(l).any(|(w, c)| *w == Want::Replace && c.no.is_some());
        all.filter(fits).map(Some).ok_or_else(crate::app::invalid)
    }
    fn server(&self) -> String {
        self.app.tabs.lock().unwrap().get(&self.tab).map(|t| t.name.clone()).unwrap_or_default()
    }
    fn show(&self, p: Progress<'_>) {
        let mut v = json!({ "id": self.tab, "name": p.name, "done": p.done, "total": p.total });
        if p.of > 0 {
            v["n"] = json!(p.n);
            v["of"] = json!(p.of)
        }
        self.app.send("main", "transfer", v)
    }
}
fn unanswered() -> String {
    tr!("Nessuno ha risposto alla domanda: non è stato fatto niente")
}
pub struct Job<'a> {
    pub front: &'a dyn Front,
    pub stop: CancellationToken,
}
pub fn stopped() -> String {
    tr!("Annullato")
}
impl Job<'_> {
    /// One answer for each of them. `None` = then nothing at all.
    pub async fn choose(&self, at: &str, l: &[Clash]) -> E<Option<Vec<Want>>> {
        if l.is_empty() { Ok(Some(vec![])) } else { self.front.choose(at, l).await }
    }
    pub fn check(&self) -> E<()> {
        if self.stop.is_cancelled() { Err(stopped()) } else { Ok(()) }
    }
    /// Being stopped before anything has happened isn't an error: `None`, as after a no.
    pub fn end(&self, done: E<Option<Outcome>>) -> E<Option<Outcome>> {
        done.or_else(|e| if self.stop.is_cancelled() && e == stopped() { Ok(None) } else { Err(e) })
    }
    /// After a stop the transfer ends by itself, because its content ends with an error. One that is stuck is left.
    pub async fn unless_stopped<T>(&self, work: impl Future<Output = E<T>>) -> E<T> {
        let stop = self.stop.clone();
        let patience = async move {
            stop.cancelled().await;
            tokio::time::sleep(Duration::from_secs(1)).await
        };
        tokio::select! { r = work => r, () = patience => Err(stopped()) }
    }
    pub fn gauge<'b>(&'b self, name: &'b str, total: u64, n: usize, of: usize) -> Gauge<'b> {
        Gauge { job: self.front, stop: &self.stop, name, total, n, of, seen: Mutex::new((0, None)) }
    }
}

/// Counts the bytes that go by and tells the interface, ten times a second at most.
pub struct Gauge<'a> {
    job: &'a dyn Front,
    stop: &'a CancellationToken,
    name: &'a str,
    total: u64,
    n: usize,
    of: usize,
    seen: Mutex<(u64, Option<Instant>)>,
}
impl<'a> Gauge<'a> {
    pub fn reach(&self, done: u64) {
        let mut seen = self.seen.lock().unwrap();
        seen.0 = done;
        if done >= self.total || seen.1.is_none_or(|l| l.elapsed().as_millis() > 100) {
            seen.1 = Some(Instant::now());
            drop(seen);
            self.job.show(Progress { name: self.name, done, total: self.total, n: self.n, of: self.of })
        }
    }
    pub fn seen(&self) -> u64 {
        self.seen.lock().unwrap().0
    }
    pub fn through<T>(&'a self, io: T) -> Through<'a, T> {
        Through { gauge: self, io }
    }
}
/// A content that passes under a gauge. After a stop it ends with an error.
pub struct Through<'a, T> {
    gauge: &'a Gauge<'a>,
    io: T,
}
impl<T> Through<'_, T> {
    fn go_on(&self) -> std::io::Result<()> {
        if self.gauge.stop.is_cancelled() { Err(std::io::Error::other(stopped())) } else { Ok(()) }
    }
    fn add(&self, n: usize) {
        if n > 0 {
            self.gauge.reach(self.gauge.seen() + n as u64)
        }
    }
}
impl<T: AsyncRead + Unpin> AsyncRead for Through<'_, T> {
    fn poll_read(mut self: Pin<&mut Self>, c: &mut Context, b: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        self.go_on()?;
        let n = b.filled().len();
        let r = Pin::new(&mut self.io).poll_read(c, b);
        self.add(b.filled().len() - n);
        r
    }
}
impl<T: AsyncWrite + Unpin> AsyncWrite for Through<'_, T> {
    fn poll_write(mut self: Pin<&mut Self>, c: &mut Context, b: &[u8]) -> Poll<std::io::Result<usize>> {
        self.go_on()?;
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

// ---------- what there is to do ----------
/// Something in a tree: where it is, and its path below the target folder.
#[derive(Clone, Debug)]
pub struct Node<P> {
    pub from: P,
    pub rel: String,
    pub e: Entry,
}
#[derive(Debug)]
pub struct Tree<P> {
    /// From above.
    pub folders: Vec<Node<P>>,
    /// Everything else: links too, even if they lead to a folder.
    pub leaves: Vec<Node<P>>,
    /// What could not be read, and why.
    pub failed: Vec<(String, String)>,
}
impl<P> Default for Tree<P> {
    fn default() -> Self {
        Self { folders: vec![], leaves: vec![], failed: vec![] }
    }
}
/// The folders to make, from above, and the files to write.
pub type Load<P> = (Vec<Node<P>>, Vec<Node<P>>);
/// The panel shows a name that isn't UTF-8 with replacement characters, and with those the server doesn't find it.
pub fn unreadable(name: &str) -> bool {
    name.contains('\u{fffd}')
}
pub fn no_name() -> String {
    tr!("Il nome contiene caratteri che Plancia non sa leggere")
}
pub fn trim(dir: &str) -> &str {
    let t = dir.trim_end_matches('/');
    if t.is_empty() { "/" } else { t }
}
/// Is `path` the folder `dir` or something in it?
pub fn inside(path: &str, dir: &str) -> bool {
    path.strip_prefix(trim(dir)).is_some_and(|x| x.is_empty() || x.starts_with('/') || dir == "/")
}
/// The chosen items as the server shows them now: one list per folder, not a question for every name.
pub async fn chosen(
    job: &Job<'_>,
    r: &dyn Remote,
    items: &[Item],
    skipped: &mut Vec<(String, String)>,
) -> E<Vec<Node<String>>> {
    let mut lists: HashMap<&str, Vec<Entry>> = HashMap::new();
    let mut seen = HashSet::new();
    let mut out = vec![];
    for i in items.iter().filter(|i| seen.insert((&i.path, i.dir))) {
        let dir = up(&i.path);
        if !lists.contains_key(dir) {
            let l = match job.unless_stopped(descend(r, dir)).await {
                Err(e) if e == incomplete() => one_by_one(r, dir, items, skipped).await,
                l => l?,
            };
            lists.insert(dir, l);
        }
        let name = base(&i.path);
        match lists[dir].iter().find(|e| e.name == name && (e.dir == i.dir || e.link)) {
            Some(e) => out.push(Node { from: trim(&i.path).into(), rel: name.into(), e: e.clone() }),
            None if skipped.iter().any(|s| s.0 == i.path) => {}
            None => skipped.push((i.path.clone(), missing())),
        }
    }
    Ok(out)
}
/// The list of the folder stops too early: what was chosen in it can be looked up all the same.
async fn one_by_one(r: &dyn Remote, dir: &str, items: &[Item], skipped: &mut Vec<(String, String)>) -> Vec<Entry> {
    let mut l = vec![];
    for i in items.iter().filter(|i| up(&i.path) == dir) {
        match r.lstat(&i.path).await {
            Ok(e) => l.extend(e),
            Err(e) => skipped.push((i.path.clone(), e)),
        }
    }
    l
}
/// Lists everything below. Links aren't followed.
pub async fn walk(r: &dyn Remote, job: &Job<'_>, tops: Vec<Node<String>>) -> E<Tree<String>> {
    let mut tree = Tree::default();
    let mut todo = VecDeque::from(tops);
    while let Some(n) = todo.pop_front() {
        if !n.e.dir || n.e.link || unreadable(&n.e.name) {
            tree.leaves.push(n);
            continue;
        }
        job.check()?;
        // A list can be very long, or never end.
        match job.unless_stopped(descend(r, &n.from)).await {
            // OpenSSH shows a folder that one may list but not enter as an empty one.
            Ok(l) if l.is_empty() && n.e.mode != 0 && n.e.mode & 0o111 == 0 => {
                tree.failed.push((n.from, tr!("Permesso negato")))
            }
            Ok(l) => {
                todo.extend(l.into_iter().map(|e| Node {
                    from: join(&n.from, &e.name),
                    rel: format!("{}/{}", n.rel, e.name),
                    e,
                }));
                tree.folders.push(n)
            }
            Err(e) if !job.stop.is_cancelled() && r.alive().await => tree.failed.push((n.from, e)),
            Err(e) => return Err(e),
        }
    }
    Ok(tree)
}
/// Which files are still below a path; a folder without files counts itself.
pub async fn remaining(r: &dyn Remote, path: &str) -> E<Vec<String>> {
    struct Nobody;
    #[async_trait]
    impl Front for Nobody {
        async fn ask(&self, _: Question) -> E<bool> {
            Ok(false)
        }
        async fn choose(&self, _: &str, _: &[Clash]) -> E<Option<Vec<Want>>> {
            Ok(None)
        }
        fn show(&self, _: Progress<'_>) {}
    }
    let Some(e) = r.lstat(path).await? else { return Ok(vec![]) };
    let job = Job { front: &Nobody, stop: CancellationToken::new() };
    let tree = walk(r, &job, vec![Node { from: path.into(), rel: base(path).into(), e }]).await?;
    let mut left: Vec<String> =
        tree.leaves.into_iter().map(|n| n.from).chain(tree.failed.into_iter().map(|f| f.0)).collect();
    if left.is_empty() {
        left.push(path.into())
    }
    Ok(left)
}
/// What of a tree can be read as a file. The rest is named with its reason.
pub fn readable(tree: Tree<String>, skipped: &mut Vec<(String, String)>) -> Load<String> {
    let mut files = vec![];
    for n in tree.leaves {
        let why = if unreadable(&n.e.name) {
            no_name()
        } else if n.e.link && n.e.dir {
            tr!("È un collegamento a una cartella")
        } else if n.e.special {
            special()
        } else {
            files.push(n);
            continue;
        };
        skipped.push((n.from, why))
    }
    skipped.extend(tree.failed);
    (tree.folders, files)
}
/// "name (2).ext", "name (3).ext"… until one isn't taken.
pub fn free_name(name: &str, dir: bool, taken: impl Fn(&str) -> bool) -> String {
    let dot = if dir {
        None
    } else {
        // ".bashrc" has no ending, "x.tar.gz" has a double one.
        name.rfind('.').filter(|i| *i > 0).map(|i| match name[..i].strip_suffix(".tar") {
            Some(stem) if !stem.is_empty() => stem.len(),
            _ => i,
        })
    };
    let (stem, end) = name.split_at(dot.unwrap_or(name.len()));
    (2..).map(|n| format!("{stem} ({n}){end}")).find(|n| !taken(n)).unwrap_or_default()
}
// ---------- towards a server ----------
/// Where the files come from.
#[async_trait]
trait Origin: Send + Sync {
    type At: Send + Sync;
    /// The originals are on this PC. Then links on the server are followed, and where nothing else is possible a file is
    /// rewritten in place.
    const HERE: bool;
    fn name(&self, at: &Self::At) -> String;
    fn look(&self, e: &Entry) -> Look;
    /// Writes the content and says how long it is.
    async fn fill(
        &self,
        job: &Job<'_>,
        n: &Node<Self::At>,
        dst: &dyn Remote,
        d: &Draft<'_>,
        gauge: &Gauge<'_>,
    ) -> E<u64>;
    async fn alive(&self) -> bool;
}
struct Pc;
#[async_trait]
impl Origin for Pc {
    type At = PathBuf;
    const HERE: bool = true;
    fn name(&self, at: &PathBuf) -> String {
        at.display().to_string()
    }
    fn look(&self, _: &Entry) -> Look {
        Look::default()
    }
    async fn fill(
        &self,
        job: &Job<'_>,
        n: &Node<PathBuf>,
        dst: &dyn Remote,
        d: &Draft<'_>,
        gauge: &Gauge<'_>,
    ) -> E<u64> {
        let e = |e: std::io::Error| e.to_string();
        let mut f = tokio::fs::File::open(&n.from).await.map_err(e)?;
        let size = f.metadata().await.map_err(e)?.len();
        // The files of some disks have no size, and yet there is something in them: only reading tells.
        if size == 0 && dst.whole() && f.read(&mut [0]).await.map_err(e)? > 0 {
            return Err(no_size());
        }
        job.unless_stopped(d.put(&mut gauge.through(f), size)).await?;
        // A file that grows while it is being uploaded: what was read counts.
        Ok(gauge.seen())
    }
    async fn alive(&self) -> bool {
        true
    }
}
struct Server<'a> {
    r: &'a dyn Remote,
    /// The target is the same connection: the server can copy by itself.
    same: bool,
}
#[async_trait]
impl Origin for Server<'_> {
    type At = String;
    const HERE: bool = false;
    fn name(&self, at: &String) -> String {
        at.clone()
    }
    fn look(&self, e: &Entry) -> Look {
        // On another server "the group" and "the others" are other people: there they can't change it.
        let mask = if self.same { 0o777 } else { 0o755 };
        let (mode, mtime) = (Some(e.mode & mask).filter(|m| *m != 0), Some(e.mtime).filter(|t| *t > 0));
        Look { mode, mtime, ..Look::default() }
    }
    async fn fill(
        &self,
        job: &Job<'_>,
        n: &Node<String>,
        dst: &dyn Remote,
        d: &Draft<'_>,
        gauge: &Gauge<'_>,
    ) -> E<u64> {
        if self.same {
            let reach = |done| gauge.reach(done);
            let copy = d.twin(&n.from, &n.e, &reach);
            // S3 finishes a copy, and replaces what was there, even if nobody waits for it any more. So its answer is
            // waited for also after a stop: otherwise the user would be told that nothing has happened.
            let copied = if dst.whole() { copy.await? } else { job.unless_stopped(copy).await? };
            if copied {
                return Ok(gauge.seen());
            }
        }
        job.unless_stopped(stream(self.r, n, dst, d, gauge)).await
    }
    async fn alive(&self) -> bool {
        self.r.alive().await
    }
}
/// Carries a file from one server to another, through the memory of this PC and never over its disk.
async fn stream(src: &dyn Remote, n: &Node<String>, dst: &dyn Remote, d: &Draft<'_>, gauge: &Gauge<'_>) -> E<u64> {
    // The list gives the length of the link and not of the file; and S3 wants to know the size before it starts.
    let size = if n.e.link || dst.whole() { src.size(&n.from).await?.unwrap_or(0) } else { n.e.size };
    if size == 0 && dst.whole() && !empty(src, &n.from).await? {
        return Err(no_size());
    }
    pipe(src, n, size, gauge, Target::Draft(d)).await
}
fn no_size() -> String {
    tr!("Il server non dice quanto è grande questo file, e S3 deve saperlo prima")
}
/// What a pipe writes into.
pub enum Target<'a> {
    Draft(&'a Draft<'a>),
    /// A file that is already there, empty.
    File(&'a dyn Remote, &'a str),
}
/// Reads a file from `src` and writes it at the same time.
pub async fn pipe(src: &dyn Remote, n: &Node<String>, size: u64, gauge: &Gauge<'_>, to: Target<'_>) -> E<u64> {
    let (mut w, r) = tokio::io::duplex(1 << 20);
    let (tell, told) = oneshot::channel();
    // Each end belongs to its own half: whoever finishes first drops it, and the other one doesn't wait forever.
    let reading = async move {
        let done = src.get(&n.from, Some(&n.e), &mut w).await;
        drop(w);
        let _ = tell.send(done);
    };
    let writing = async move {
        let mut from = gauge.through(Whole { io: r, told, least: size, seen: 0 });
        match to {
            Target::Draft(d) => d.put(&mut from, size).await,
            Target::File(r, f) => r.put(f, &mut from, size, false, None).await,
        }
    };
    tokio::join!(reading, writing).1?;
    Ok(gauge.seen())
}
/// Some files have no size, like those of /proc, and some servers don't say it. Reading one byte tells.
async fn empty(r: &dyn Remote, f: &str) -> E<bool> {
    let full = "full".to_string();
    match r.get(f, None, &mut Cap(vec![], 0, full.clone())).await {
        Ok(()) => Ok(true),
        Err(e) if e == full => Ok(false),
        Err(e) => Err(e),
    }
}
/// The end of a pipe that says "end of file" only if the file has really been read to the end: a dropped line must not
/// look like a shorter file.
struct Whole {
    io: DuplexStream,
    told: oneshot::Receiver<E<()>>,
    least: u64,
    seen: u64,
}
impl AsyncRead for Whole {
    fn poll_read(mut self: Pin<&mut Self>, c: &mut Context, b: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        let n = b.filled().len();
        std::task::ready!(Pin::new(&mut self.io).poll_read(c, b))?;
        let k = (b.filled().len() - n) as u64;
        self.seen += k;
        if k > 0 || b.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let done = std::task::ready!(Pin::new(&mut self.told).poll(c));
        Poll::Ready(match done {
            Ok(Ok(())) if self.seen >= self.least => Ok(()),
            Ok(Ok(())) => Err(std::io::Error::other(tr!("Il file è più corto del previsto: caricamento annullato"))),
            Ok(Err(e)) => Err(std::io::Error::other(e)),
            Err(_) => Err(std::io::Error::other(tr!("Connessione interrotta"))),
        })
    }
}

/// A file with its place on the server.
struct Spot<P> {
    n: Node<P>,
    to: String,
    /// What is there, and the user has agreed to replace.
    old: Option<Entry>,
}
/// The target folder and what is already in it.
#[derive(Default)]
struct Yard {
    /// The folders that were there before, with their content.
    old: HashMap<String, Vec<Entry>>,
    /// Those made by this operation.
    made: HashSet<String>,
    /// The old ones in which a temporary name has been.
    used: HashSet<String>,
    /// Permissions of the new ones.
    modes: HashMap<String, u32>,
    /// The old ones in which "Logs" and "logs" are the same name: that is up to the disk, not to the server.
    folds: HashSet<String>,
}
impl Yard {
    /// Something that is to get a place here has the same name as something that is there, except for capitals. Is it
    /// the same for the server too? Then it is found also under the other one.
    async fn look_for_folds(&mut self, r: &dyn Remote, dir: &str, names: &[&str]) -> E<()> {
        let there = &self.old[dir];
        let exact: HashSet<&str> = there.iter().map(|e| &*e.name).collect();
        let lower: HashSet<String> = there.iter().map(|e| e.name.to_lowercase()).collect();
        // One no is not enough: a server that is asked for a folder may only know how to look for files.
        for n in names.iter().filter(|n| !exact.contains(**n) && lower.contains(&n.to_lowercase())) {
            if r.finds(&join(dir, n)).await? {
                self.folds.insert(dir.into());
                break;
            }
        }
        Ok(())
    }
    fn there(&self, dir: &str) -> bool {
        self.old.contains_key(dir) || self.made.contains(dir)
    }
    fn at(&self, path: &str, dir: bool) -> Option<&Entry> {
        let (l, name) = (self.old.get(up(path))?, base(path));
        // On S3 a file and a folder can have the same name.
        let find = |same: &dyn Fn(&&Entry) -> bool| {
            l.iter().filter(same).find(|e| e.dir == dir).or_else(|| l.iter().find(same))
        };
        let folded = || find(&|e| e.name.to_lowercase() == name.to_lowercase());
        find(&|e| e.name == name).or_else(|| if self.folds.contains(up(path)) { folded() } else { None })
    }
    /// The closest old folder, and the new ones on the way to `path`.
    fn way(&self, path: &str) -> (String, Vec<(String, Option<u32>)>) {
        let mut missing = vec![];
        let mut d = up(path);
        while !self.there(d) && d != "/" {
            missing.push((d.to_string(), self.modes.get(d).copied()));
            d = up(d)
        }
        missing.reverse();
        while !self.old.contains_key(d) && d != "/" {
            d = up(d)
        }
        (d.into(), missing)
    }
}

/// Gives what is called `from`, and everything in it, another name.
fn call<P>(l: &mut [Node<P>], from: &str, to: &str) {
    for n in l {
        if let Some(rest) = n.rel.strip_prefix(from).filter(|r| r.is_empty() || r.starts_with('/')) {
            n.rel = format!("{to}{rest}")
        }
    }
}
/// How much there is in a folder. That helps to decide, but nobody wants to wait for it.
pub async fn weigh(r: &dyn Remote, job: &Job<'_>, path: &str, e: &Entry, until: Instant) -> Side {
    let node = Node { from: path.to_string(), rel: base(path).into(), e: e.clone() };
    let left = until.saturating_duration_since(Instant::now());
    match tokio::time::timeout(left, walk(r, job, vec![node])).await {
        Ok(Ok(t)) if t.failed.is_empty() => heap(t.leaves.iter().map(|n| n.e.size)),
        _ => Side::of(e),
    }
}
pub fn heap(sizes: impl Iterator<Item = u64>) -> Side {
    let (n, size) = sizes.fold((0, 0), |(n, s), x| (n + 1, s + x));
    Side { files: Some(n), size: Some(size), time: None }
}
/// So long may it take to look into the folders that are already there, all together.
pub const WEIGHING: Duration = Duration::from_secs(3);

/// Writes a list of folders and files below `dir`. `None` = the user has changed his mind. `merge`: he has already said that
/// folders with the same name are to become one.
#[allow(clippy::too_many_arguments)]
async fn bring<O: Origin>(
    job: &Job<'_>,
    books: &Books<'_>,
    from: &O,
    dst: &dyn Remote,
    dir: &str,
    (mut folders, mut files): Load<O::At>,
    mut out: Outcome,
    merge: bool,
) -> E<Option<Outcome>> {
    let mut yard = Yard::default();
    yard.old.insert(dir.into(), list(dst, dir).await?);
    let mut closed = vec![];
    let odd = folders.iter().chain(&files).any(|n| not_for_windows(&n.rel).is_some()) && dst.windows(dir).await?;
    let drives = odd && dst.drives().await;
    let refused = |rel: &str| not_for_windows(rel).filter(|_| drives || odd && rel.contains('\\'));
    let first: Vec<&str> = folders.iter().chain(&files).map(|n| &*n.rel).filter(|r| !r.contains('/')).collect();
    yard.look_for_folds(dst, dir, &first).await?;
    let mut names = Names::default();
    names.take(dir, yard.old[dir].iter().map(|e| &*e.name).chain(first));
    // First the folders: what is in them depends on it.
    let (mut tops, mut clash, until) = (vec![], vec![], Instant::now() + WEIGHING);
    for f in folders.iter().filter(|f| !f.rel.contains('/') && refused(&f.rel).is_none()) {
        let Some(e) = yard.at(&join(dir, &f.rel), true) else { continue };
        if e.dir && (merge || e.link && !O::HERE) {
            continue;
        }
        let new = heap(files.iter().filter(|n| inside(&n.rel, &f.rel)).map(|n| n.e.size));
        let old = if e.dir { weigh(dst, job, &join(dir, &e.name), e, until).await } else { Side::of(e) };
        let next = names.next(dir, &f.rel, true);
        clash.push(Clash::new(e.name.clone(), true, [new, old], next, (!e.dir).then(|| other_kind(true))));
        tops.push(f.rel.clone())
    }
    let Some(wants) = job.choose(dir, &clash).await? else { return Ok(None) };
    for ((rel, c), want) in tops.iter().zip(&clash).zip(wants) {
        match want {
            Want::Replace => {}
            Want::Both => {
                call(&mut folders, rel, &c.next);
                call(&mut files, rel, &c.next)
            }
            Want::Skip => {
                out.left += 1;
                folders.retain(|n| !inside(&n.rel, rel));
                files.retain(|n| !inside(&n.rel, rel))
            }
        }
    }
    // What each folder is to get.
    let mut within: HashMap<&str, Vec<&str>> = HashMap::new();
    for n in folders.iter().chain(&files) {
        let (d, name) = n.rel.rsplit_once('/').unwrap_or(("", &n.rel));
        within.entry(d).or_default().push(name)
    }
    let mut within = |d: &str| within.remove(d).unwrap_or_default();
    for f in &folders {
        let to = join(dir, &f.rel);
        if let Some(why) = refused(&f.rel) {
            out.skipped.push((from.name(&f.from), why));
            closed.push(to);
            continue;
        }
        if let Some(m) = from.look(&f.e).mode {
            yard.modes.insert(to.clone(), m);
        }
        let why = match yard.at(&to, true) {
            None => continue,
            Some(e) if e.dir && e.link && !O::HERE => link(),
            Some(e) if e.dir => {
                yard.old.insert(to.clone(), list(dst, &to).await?);
                let new = within(&f.rel);
                yard.look_for_folds(dst, &to, &new).await?;
                names.take(&to, yard.old[&to].iter().map(|e| &*e.name).chain(new));
                continue;
            }
            Some(_) => other_kind(true),
        };
        out.skipped.push((from.name(&f.from), why));
        closed.push(to)
    }
    let shut = |p: &str| closed.iter().any(|d| inside(p, d));
    let mut spots: Vec<Spot<O::At>> = vec![];
    // Two files of the choice can lead to the same one there: names that differ only in case, or a link to it.
    let mut given: HashMap<String, usize> = HashMap::new();
    // Links on the server that lead elsewhere: the folder of their file is one of those we write in.
    let mut far = HashMap::new();
    for n in files {
        let mut to = join(dir, &n.rel);
        if shut(&to) {
            continue;
        }
        if let Some(why) = refused(&n.rel) {
            out.skipped.push((from.name(&n.from), why));
            continue;
        }
        let old = yard.at(&to, false).cloned();
        let why = match &old {
            Some(e) if e.special && !e.link && !e.dir => Some(special()),
            Some(e) if e.link && !O::HERE => Some(link()),
            _ => None,
        };
        if let Some(why) = why {
            out.skipped.push((from.name(&n.from), why));
            continue;
        }
        if old.as_ref().is_some_and(|e| e.link && !e.dir)
            && let Some(real) = dst.resolve(&to).await
        {
            far.insert(up(&real).to_string(), vec![]);
            to = real
        } else if let Some(e) = &old {
            // Under its own name it is found also by those who look for it only in the list.
            to = join(up(&to), &e.name)
        }
        let key = if yard.folds.contains(&yard.way(&to).0) { to.to_lowercase() } else { to.clone() };
        if let Some(first) = given.get(&key).copied() {
            // The place belongs to the one that has exactly this name.
            let link = |o: &Option<Entry>| o.as_ref().is_some_and(|o| o.link);
            let mine = !link(&old) && old.as_ref().is_some_and(|o| o.name == base(&n.rel));
            let late = Spot { n, to, old };
            let other = if mine { std::mem::replace(&mut spots[first], late) } else { late };
            let name = shown(&spots[first].n.rel);
            let why = if link(&other.old) {
                tr!("Sul server è un collegamento allo stesso file di {0}", name)
            } else {
                tr!("Per questo server ha lo stesso nome di {0}", name)
            };
            out.skipped.push((from.name(&other.n.from), why));
            continue;
        }
        given.insert(key, spots.len());
        spots.push(Spot { n, to, old })
    }
    let (mut at, mut clash) = (vec![], vec![]);
    for (i, s) in spots.iter_mut().enumerate() {
        let Some(old) = s.old.take() else { continue };
        job.check()?;
        let old = if old.dir { old } else { dst.precise(&s.to, old).await? };
        let (d, name) = s.n.rel.rsplit_once('/').map_or(("", &*s.n.rel), |x| x);
        let parent = if d.is_empty() { dir.to_string() } else { join(dir, d) };
        // What is there can have other capitals, and it is that one the user is asked about.
        let path = if d.is_empty() { old.name.clone() } else { join(d, &old.name) };
        let (sides, next) = ([Side::file(s.n.e.size, s.n.e.mtime), Side::of(&old)], names.next(&parent, name, false));
        clash.push(Clash::new(path, false, sides, next, old.dir.then(|| other_kind(false))));
        at.push(i);
        s.old = Some(old)
    }
    let Some(wants) = job.choose(dir, &clash).await? else { return Ok(None) };
    let mut gone = HashSet::new();
    for ((i, c), want) in at.into_iter().zip(&clash).zip(wants) {
        let s = &mut spots[i];
        match want {
            Want::Replace => {}
            Want::Skip => {
                out.left += 1;
                gone.insert(i);
            }
            Want::Both => {
                s.n.rel = s.n.rel.rsplit_once('/').map_or_else(|| c.next.clone(), |(d, _)| join(d, &c.next));
                (s.to, s.old) = (join(dir, &s.n.rel), None)
            }
        }
    }
    let mut i = 0..;
    spots.retain(|_| i.next().is_some_and(|i| !gone.contains(&i)));
    let all = folders.iter().map(|n| &*n.rel).chain(spots.iter().map(|s| &*s.n.rel));
    let order: Vec<String> = all.filter(|r| !r.contains('/')).map(String::from).collect();
    yard.old.extend(far);
    // The files are needed to find again one rewritten in place, or an upload in parts.
    let named = O::HERE || dst.whole();
    let new = folders.iter().map(|f| join(dir, &f.rel)).filter(|d| !yard.old.contains_key(d) && !shut(d));
    let place = Place {
        folders: [dir].into_iter().chain(yard.old.keys().map(|d| &**d).filter(|d| *d != dir)).map(Into::into).collect(),
        files: spots.iter().filter(|_| named).map(|s| s.to.clone()).collect(),
        fresh: if O::HERE { new.collect() } else { vec![] },
        ..Place::default()
    };
    let op = books.open(dst, Step::Copy, place).await?;
    let (mut broken, mut lost, mut mute, mut room) = (None, vec![], 0, None);
    let of = spots.len();
    for (i, s) in spots.iter().enumerate() {
        if room.is_some_and(|n| n < s.n.e.size) {
            out.skipped.push((from.name(&s.n.from), no_room()));
            lost.push(&s.to);
            continue;
        }
        let done = match job.check() {
            Ok(()) => one(job, &op, from, dst, &mut yard, s, i, of).await,
            Err(e) => Err(e.into()),
        };
        let Err(e) = done else {
            out.done += 1;
            mute = 0;
            out.named(s.n.rel.split('/').next().unwrap_or_default());
            continue;
        };
        let unknown = matches!(e, Stuck::Unknown(_));
        let why = String::from(e);
        // A full disk takes none of the others either. Some servers don't say that it is full, and not even why they refuse.
        mute = if why == no_reason() { mute + 1 } else { 0 };
        if mute > 0 {
            room = dst.room(dir).await.filter(|n| *n < s.n.e.size)
        }
        let over = if why == full() || room.is_some_and(|n| n < 1 << 20) {
            Some(full())
        } else {
            (mute == 3).then(|| tr!("Il server rifiuta un file dopo l'altro senza dire perché: forse il disco è pieno"))
        };
        // There is some room, and smaller ones may still find it.
        let why = if room.is_some() {
            mute = 0;
            no_room()
        } else {
            why
        };
        if over.is_some() || unknown || job.stop.is_cancelled() || !dst.alive().await || !from.alive().await {
            broken = Some(over.unwrap_or(why));
            if !job.stop.is_cancelled() {
                out.missing(spots[i..].iter().map(|s| from.name(&s.n.from)))
            }
            break;
        }
        out.skipped.push((from.name(&s.n.from), why));
        lost.push(&s.to)
    }
    if broken.is_none() {
        // Those of the files that didn't work would now appear empty, as if nothing had been in them.
        let bad = |d: &str| shut(d) || lost.iter().any(|f| inside(f, d));
        let new: Vec<_> = folders.iter().filter(|f| !bad(&join(dir, &f.rel))).collect();
        for f in &new {
            let to = join(dir, &f.rel);
            if yard.there(&to) {
                continue;
            }
            // Folders without files: with those below it, all at once.
            let below: Vec<_> = new.iter().map(|x| join(dir, &x.rel)).filter(|x| inside(x, &to)).collect();
            yard.used.insert(yard.way(&to).0);
            match bare(&op, dst, &yard, &to, &below).await {
                Ok(()) => {
                    yard.made.extend(below);
                    out.named(f.rel.split('/').next().unwrap_or_default())
                }
                Err(e) if dst.alive().await => out.skipped.push((from.name(&f.from), e.into())),
                Err(e) => {
                    broken = Some(e.into());
                    break;
                }
            }
        }
    }
    // While they were being filled we had to be able to write in them.
    for f in folders.iter().rev() {
        let to = join(dir, &f.rel);
        if let Some(m) = yard.modes.get(&to).filter(|m| **m | 0o700 != **m && yard.made.contains(&to))
            && dst.dress(&to, &Look { mode: Some(*m), ..Look::default() }).await.is_err()
            && !dst.alive().await
        {
            break;
        }
    }
    let used: Vec<&str> = yard.used.iter().map(|d| &**d).collect();
    op.close(dst, &used).await;
    out.names.sort_by_key(|n| order.iter().position(|o| o == n));
    match broken {
        Some(why) => out.halfway(job, why, of),
        None => Ok(Some(out)),
    }
}
#[allow(clippy::too_many_arguments)]
async fn one<O: Origin>(
    job: &Job<'_>,
    op: &Op,
    from: &O,
    dst: &dyn Remote,
    yard: &mut Yard,
    s: &Spot<O::At>,
    i: usize,
    of: usize,
) -> Result<(), Stuck> {
    let (near, missing) = yard.way(&s.to);
    let look = from.look(&s.n.e);
    let goal = Goal {
        to: s.to.clone(),
        near,
        missing,
        replace: s.old.is_some(),
        seen: s.old.clone(),
        // If the original shows no permissions the file keeps those it is made with: nothing would open it again.
        private: look.mode.is_some(),
        n: i,
        rewrite: O::HERE,
        mine: O::HERE.then_some((s.n.e.size, s.n.e.mtime)),
    };
    yard.used.insert(goal.near.clone());
    let gauge = job.gauge(base(&s.n.rel), s.n.e.size, i + 1, of);
    let d = Draft::new(dst, op, &goal).await?;
    let filled = async {
        let n = from.fill(job, &s.n, dst, &d, &gauge).await?;
        d.check(n).await
    }
    .await;
    d.end(filled, &look).await?;
    yard.made.extend(goal.missing.into_iter().map(|m| m.0));
    Ok(())
}
/// Makes a folder and those below it, which contain no files, so that they appear together.
async fn bare(op: &Op, dst: &dyn Remote, yard: &Yard, to: &str, below: &[String]) -> Result<(), Stuck> {
    let root = crate::files::partial(&join(&yard.way(to).0, base(to)), op.id());
    if dst.whole() || !dst.drafts(&root).await? {
        for d in below {
            dst.mkdir(d).await?
        }
        if !dst.whole() && !crate::files::sweep(dst, &root).await {
            op.leave()
        }
        return Ok(());
    }
    let look = |d: &str| Look { mode: yard.modes.get(d).map(|m| m | 0o700), ..Look::default() };
    let done = async {
        for d in below {
            let at = format!("{root}{}", &d[to.len()..]);
            dst.mkdir(&at).await?;
            let _ = dst.dress(&at, &look(d)).await;
        }
        if dst.finds(to).await? {
            return Err(exists().into());
        }
        dst.rename(&root, to).await
    }
    .await;
    match &done {
        Err(Stuck::Unknown(_)) => op.leave(),
        Err(_) if !crate::files::sweep(dst, &root).await => op.leave(),
        _ => {}
    }
    done
}

/// The root of S3 without a chosen bucket: a folder made there would become a bucket.
pub fn needs_bucket(r: &dyn Remote, dir: &str) -> E<()> {
    if r.whole() && dir == "/" { Err(tr!("Scegli prima un bucket")) } else { Ok(()) }
}

/// Copies between two servers, or on the same one. Whatever goes wrong with a single file is told at the end, and the
/// others go on.
pub async fn copy(
    job: &Job<'_>,
    books: &Books<'_>,
    src: &Arc<dyn Remote>,
    items: &[Item],
    dst: &Arc<dyn Remote>,
    dir: &str,
) -> E<Option<Outcome>> {
    copy_into(job, books, src, items, dst, dir, false).await
}
/// `merge`: folders with the same name become one, and nobody has to be asked about that any more.
pub async fn copy_into(
    job: &Job<'_>,
    books: &Books<'_>,
    src: &Arc<dyn Remote>,
    items: &[Item],
    dst: &Arc<dyn Remote>,
    dir: &str,
    merge: bool,
) -> E<Option<Outcome>> {
    let (same, dir) = (Arc::ptr_eq(src, dst), trim(dir));
    needs_bucket(&**dst, dir)?;
    let mut out = Outcome::default();
    let mut tops = chosen(job, &**src, items, &mut out.skipped).await?;
    let mut taken: HashSet<String> = list(&**dst, dir).await?.into_iter().map(|e| e.name.to_lowercase()).collect();
    let mut used = HashSet::new();
    tops.retain_mut(|n| {
        if same && n.e.dir && inside(dir, &n.from) {
            out.skipped.push((n.from.clone(), into_itself()));
            return false;
        }
        // A copy next to its original, or two things with the same name from different folders. Two names that differ
        // only in case are two names: a disk that takes them for one refuses the second, because nobody has agreed to
        // replace the first.
        if same && up(&n.from) == dir || used.contains(&n.rel) {
            n.rel = free_name(&n.rel, n.e.dir, |x| taken.contains(&x.to_lowercase()))
        }
        taken.insert(n.rel.to_lowercase());
        used.insert(n.rel.clone());
        true
    });
    let tree = walk(&**src, job, tops).await?;
    let load = readable(tree, &mut out.skipped);
    bring(job, books, &Server { r: &**src, same }, &**dst, dir, load, out, merge).await
}
pub fn into_itself() -> String {
    tr!("Una cartella non si può mettere dentro se stessa")
}

/// From this PC to a server.
pub async fn upload(
    job: &Job<'_>,
    books: &Books<'_>,
    dst: &dyn Remote,
    files: Vec<PathBuf>,
    dir: &str,
) -> E<Option<Outcome>> {
    let dir = trim(dir);
    needs_bucket(dst, dir)?;
    let mut out = Outcome::default();
    let tree = heavy(move || walk_here(files)).await;
    out.skipped.extend(tree.failed);
    bring(job, books, &Pc, dst, dir, (tree.folders, tree.leaves), out, false).await
}
/// Lists files and folders of this PC. Links inside a folder are followed only to files: one to a folder could lead
/// around in a circle, or bring in the whole disk. What the user has chosen directly is followed in any case.
fn walk_here(files: Vec<PathBuf>) -> Tree<PathBuf> {
    let mut tree = Tree::default();
    let (mut used, mut taken) = (HashSet::new(), HashSet::new());
    let mut todo: VecDeque<(PathBuf, String, bool)> = VecDeque::new();
    for f in files {
        let mut name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if used.contains(&name) {
            name = free_name(&name, f.is_dir(), |x| taken.contains(&x.to_lowercase()))
        }
        taken.insert(name.to_lowercase());
        used.insert(name.clone());
        todo.push_back((f, name, true))
    }
    while let Some((f, rel, chosen)) = todo.pop_front() {
        let mut fail = |why: String| tree.failed.push((f.display().to_string(), why));
        if unreadable(&rel) {
            // On the server it would get a name that nobody can use afterwards.
            fail(no_name());
            continue;
        }
        let link = !chosen && f.symlink_metadata().is_ok_and(|m| m.is_symlink());
        let m = match f.metadata() {
            Ok(m) => m,
            Err(_) if link => {
                fail(special());
                continue;
            }
            Err(e) => {
                fail(e.to_string());
                continue;
            }
        };
        let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        let mtime = time.map_or(0, |t| t.as_secs() as i64);
        let e = Entry { name: base(&rel).into(), dir: m.is_dir(), size: m.len(), mtime, ..Entry::default() };
        if m.is_dir() && link {
            fail(tr!("È un collegamento a una cartella"))
        } else if m.is_dir() {
            match std::fs::read_dir(&f).and_then(|l| l.collect::<Result<Vec<_>, _>>()) {
                Ok(mut l) => {
                    l.sort_by_key(|x| x.file_name());
                    todo.extend(
                        l.into_iter().map(|x| (x.path(), format!("{rel}/{}", x.file_name().to_string_lossy()), false)),
                    );
                    tree.folders.push(Node { from: f, rel, e })
                }
                Err(e) => fail(e.to_string()),
            }
        } else if m.is_file() {
            tree.leaves.push(Node { from: f, rel, e })
        } else {
            fail(special())
        }
    }
    tree
}

// ---------- deleting ----------
/// Deletes what was chosen, folders with their content. First everything is listed: the question says how much it is, and
/// only what was counted is removed.
///
/// `ask` false: the user has said so with the key he has pressed. What is never deleted stays all the same.
pub async fn remove(job: &Job<'_>, r: &dyn Remote, items: &[Item], ask: bool) -> E<Option<Outcome>> {
    let mut out = Outcome::default();
    let mut trees = vec![];
    for top in chosen(job, r, items, &mut out.skipped).await? {
        let path = top.from.clone();
        // Before the list, and before the question, which can stay open for long.
        let home = Home::of(r, up(&path)).await;
        let tree = walk(r, job, vec![top]).await?;
        match refuse_delete(r, &tree).await {
            Some(why) => out.skipped.push((path, why)),
            None => trees.push((path, tree, home)),
        }
    }
    let count = |f: fn(&Tree<String>) -> usize| trees.iter().map(|t| f(&t.1)).sum::<usize>();
    let (files, folders) = (count(|t| t.leaves.len()), count(|t| t.folders.len()));
    if trees.is_empty() {
        return Ok(Some(out));
    }
    let names: Vec<String> = trees.iter().map(|t| t.0.clone()).collect();
    let server = job.front.server();
    let q = if files + folders == 1 {
        one_deleted(&names[0], &server)
    } else {
        let bytes = trees.iter().flat_map(|t| &t.1.leaves).filter(|n| !n.e.link).map(|n| n.e.size).sum();
        Question {
            title: if names.len() == 1 {
                tr!("Eliminare {0} da «{1}»?", shown(base(&names[0])), shown(&server))
            } else {
                tr!("Eliminare {0} elementi da «{1}»?", names.len(), shown(&server))
            },
            // The warning comes before the names: in a small window the end of a long list isn't on the screen.
            text: tr!(
                "File: {0}\nCartelle: {1}\nIn tutto: {2}\n\nSul server non c'è un cestino: quello che elimini non si può recuperare.\n\n{3}",
                files,
                folders,
                size(bytes),
                together(&names)
            ),
            ok: tr!("Elimina"),
            danger: true,
        }
    };
    if ask && !job.front.ask(q).await? {
        return Ok(None);
    }
    let mut all = vec![];
    for (_, t, home) in &trees {
        all.extend(t.leaves.iter().map(|n| (n, false, home)));
        all.extend(t.folders.iter().rev().map(|n| (n, true, home)))
    }
    let mut told = Instant::now();
    for (i, (n, dir, home)) in all.iter().enumerate() {
        // What stays below says enough.
        if *dir && out.skipped.iter().any(|(p, _)| inside(p, &n.from)) {
            continue;
        }
        let done = match job.check() {
            Ok(()) => match home.check(r, up(&n.from)).await {
                Ok(()) => r.remove(&n.from, *dir).await,
                e => e,
            },
            e => e,
        };
        match done {
            Ok(()) => out.done += 1,
            Err(e) if job.stop.is_cancelled() || !r.alive().await => return out.stopped(job, e, all.len()),
            Err(e) => out.skipped.push((n.from.clone(), e)),
        }
        // Thousands of small files go by in a second: the eye needs only some of them.
        if i + 1 == all.len() || told.elapsed().as_millis() > 100 {
            told = Instant::now();
            let (done, total) = (i as u64 + 1, all.len() as u64);
            job.front.show(Progress { name: base(&n.from), done, total, n: i + 1, of: all.len() })
        }
    }
    Ok(Some(out))
}
#[cfg(test)]
pub async fn delete(job: &Job<'_>, r: &dyn Remote, items: &[Item]) -> E<Option<Outcome>> {
    remove(job, r, items, true).await
}
/// Names from the same folder, which is said only once.
fn together(paths: &[String]) -> String {
    let dir = up(&paths[0]);
    if paths.len() == 1 || paths.iter().any(|p| up(p) != dir) {
        return some(paths, 15);
    }
    let names: Vec<String> = paths.iter().map(|p| base(p).to_string()).collect();
    format!("{}\n{}", shown(&join(dir, "")), some(&names, 15))
}
/// The short question for a single file or an empty folder.
pub fn one_deleted(path: &str, server: &str) -> Question {
    Question {
        title: tr!("Eliminare {0} da «{1}»?", shown(base(path)), shown(server)),
        text: tr!("Sul server non c'è un cestino: quello che elimini non si può recuperare.\n\n{0}", shown(path)),
        ok: tr!("Elimina"),
        danger: true,
    }
}
async fn refuse_delete(r: &dyn Remote, tree: &Tree<String>) -> Option<String> {
    if let Some((path, why)) = tree.failed.first() {
        return Some(tr!("Non riesco a leggere {0}, quindi non elimino niente: {1}", path, why));
    }
    if let Some(n) = tree.leaves.iter().find(|n| unreadable(&n.e.name)) {
        return Some(tr!("Non elimino niente: {0} ha un nome che Plancia non sa leggere", n.from));
    }
    // One "yes" must not cost a whole bucket.
    if tree.leaves.len() + tree.folders.len() > 1 && tree.folders.iter().any(|n| r.is_store(&n.from)) {
        return Some(tr!("La cartella non è vuota"));
    }
    let mount = mounted(r, tree).await?;
    Some(tr!("In {0} è collegato un altro disco: si svuoterebbe. Scollegalo prima", mount))
}
/// The first folder of a tree that is on another disk than the one it is in.
pub async fn mounted(r: &dyn Remote, tree: &Tree<String>) -> Option<String> {
    let mut disks = HashMap::new();
    for f in &tree.folders {
        let parent = up(&f.from);
        if !disks.contains_key(parent) {
            disks.insert(parent, r.disk(parent).await);
        }
        let mine = r.disk(&f.from).await;
        // Whoever doesn't answer can't be compared.
        if let (Some(a), Some(b)) = (disks[parent], mine)
            && a != b
        {
            return Some(f.from.clone());
        }
        disks.insert(&f.from, mine);
    }
    None
}
fn size(n: u64) -> String {
    let (mut n, mut i) = (n as f64, 0);
    while n >= 1024. && i < 4 {
        n /= 1024.;
        i += 1
    }
    let t = if i == 0 || n >= 10. { format!("{n:.0}") } else { format!("{n:.1}") };
    let t = if crate::i18n::get() == "en" { t } else { t.replace('.', ",") };
    format!("{t} {}", ["B", "KB", "MB", "GB", "TB"][i])
}

// ---------- files dragged into the window ----------
/// Something that is about to be dragged to a name that may be taken. `path`: below the target folder.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Coming {
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub time: i64,
    /// How many there are in a folder.
    pub files: usize,
}
/// What the user wants to become of it.
#[derive(Serialize, Default, Debug)]
pub struct Agreed {
    /// Other names, for files and for whole folders.
    pub called: HashMap<String, String>,
    pub left: Vec<String>,
    /// What may be replaced, with its path: only as it is now.
    #[serde(skip)]
    pub there: HashMap<String, Entry>,
}
/// Asks about the names that are already there. A name can also be a path inside a dragged folder: then it is looked up in
/// that folder. `None` = the user has changed his mind.
pub async fn may_overwrite(job: &Job<'_>, r: &dyn Remote, dir: &str, l: &[Coming]) -> E<Option<Agreed>> {
    let (mut seen, mut names, mut out): (HashMap<&str, Vec<Entry>>, _, _) =
        (HashMap::new(), Names::default(), Agreed::default());
    for c in l {
        let (at, name) = c.path.rsplit_once('/').unwrap_or(("", &c.path));
        if !seen.contains_key(at) {
            seen.insert(at, list(r, &if at.is_empty() { dir.into() } else { join(dir, at) }).await?);
            names.take(at, seen[at].iter().map(|e| &*e.name))
        }
        names.take(at, [name])
    }
    let until = Instant::now() + WEIGHING;
    for folders in [true, false] {
        let (mut of, mut clash) = (vec![], vec![]);
        for c in l.iter().filter(|c| c.dir == folders) {
            let moved = |p: &String| inside(&c.path, p);
            if out.called.keys().any(moved) || out.left.iter().any(moved) {
                continue;
            }
            let (at, name) = c.path.rsplit_once('/').unwrap_or(("", &c.path));
            let Some(e) = seen[at].iter().find(|e| e.name == name) else { continue };
            let path = join(dir, &c.path);
            let e = if e.dir { e.clone() } else { r.precise(&path, e.clone()).await? };
            let new = if c.dir { Side { files: Some(c.files), ..Side::default() } } else { Side::file(c.size, c.time) };
            let old = if e.dir && c.dir { weigh(r, job, &path, &e, until).await } else { Side::of(&e) };
            let no = (e.dir != c.dir).then(|| other_kind(c.dir));
            clash.push(Clash::new(c.path.clone(), c.dir, [new, old], names.next(at, name, c.dir), no));
            of.push((path, e))
        }
        let Some(wants) = job.choose(dir, &clash).await? else { return Ok(None) };
        for ((c, (path, e)), want) in clash.into_iter().zip(of).zip(wants) {
            match want {
                Want::Both => {
                    let to = c.path.rsplit_once('/').map_or_else(|| c.next.clone(), |(d, _)| join(d, &c.next));
                    out.called.insert(c.path, to);
                }
                Want::Replace if c.dir => {}
                Want::Replace => drop(out.there.insert(path, e)),
                Want::Skip => out.left.push(c.path),
            }
        }
    }
    Ok(Some(out))
}
/// Why this can't be made in that folder, because of its name.
pub async fn refused(r: &dyn Remote, dir: &str, name: &str) -> E<Option<String>> {
    let Some(why) = not_for_windows(name) else { return Ok(None) };
    let no = r.windows(dir).await? && (name.contains('\\') || r.drives().await);
    Ok(no.then_some(why))
}
/// The window gives the files' content, not the path: they arrive in pieces, and whoever writes waits for whoever
/// reads.
#[derive(Default)]
pub struct Drops {
    all: Mutex<HashMap<String, Drop>>,
    /// The tabs into which something is being dragged, and when it was last seen: the files of a folder come one after
    /// the other, and they go on arriving after Plancia has been locked.
    passes: Mutex<HashMap<String, (Arc<Pass>, Instant)>>,
    /// By tab, what the user has agreed to replace in the last drag.
    agreed: Mutex<HashMap<String, HashMap<String, Entry>>>,
}
struct Drop {
    /// While a piece is on its way it is in use, and the drag must be stoppable all the same.
    w: Arc<tokio::sync::Mutex<DuplexStream>>,
    stop: CancellationToken,
    job: JoinHandle<E<()>>,
    tab: String,
    seen: Instant,
}
/// A file from the window.
pub struct Dropped {
    pub to: String,
    /// Exactly this much must arrive.
    pub size: u64,
    /// It was in the question.
    pub replace: bool,
    /// What was there then.
    pub seen: Option<Entry>,
    /// When it was changed on this PC.
    pub mtime: Option<i64>,
}
/// Written like any other upload.
pub async fn dropped(job: &Job<'_>, books: &Books<'_>, r: &dyn Remote, f: Dropped, rd: DuplexStream) -> E<()> {
    let size = f.size;
    // Writing next to a link would cut it off from its file: the new content goes next to that.
    let link = r.lstat(&f.to).await?.is_some_and(|e| e.link);
    let to = if link { r.resolve(&f.to).await } else { None }.unwrap_or(f.to);
    // The folders it comes in appear together with their first file: if that doesn't arrive none of them stays.
    let (mut near, mut missing) = (up(&to).to_string(), vec![]);
    while !r.whole() && near != "/" && r.lstat(&near).await?.is_none() {
        missing.insert(0, (near.clone(), None));
        near = up(&near).into()
    }
    // Only what is new: on a Windows server every path begins with "C:".
    if let Some(why) = refused(r, &near, &to[near.len()..]).await? {
        return Err(why);
    }
    let place = Place {
        folders: vec![near.clone()],
        files: vec![to.clone()],
        fresh: missing.iter().map(|m| m.0.clone()).collect(),
        ..Place::default()
    };
    let op = books.open(r, Step::Copy, place).await?;
    let mine = f.mtime.map(|t| (size, t));
    let goal = Goal { to, near, missing, replace: f.replace, seen: f.seen, rewrite: true, mine, ..Goal::default() };
    let gauge = job.gauge(base(&goal.to), size, 0, 0);
    let mut aside = true;
    let done = async {
        let d = Draft::new(r, &op, &goal).await?;
        aside = d.aside();
        let arrived = async {
            job.unless_stopped(d.put(&mut gauge.through(rd), size)).await?;
            if gauge.seen() != size {
                return Err(tr!("Il file è più corto del previsto: caricamento annullato"));
            }
            d.check(size).await
        }
        .await;
        d.end(arrived, &Look::default()).await
    }
    .await;
    // Where nothing temporary can be made there is nothing that could come back either.
    if !aside && !r.alive().await {
        op.leave()
    }
    let dirs = [&*goal.near];
    op.close(r, if aside { &dirs } else { &[] }).await;
    Ok(done?)
}
/// How long a drag may take from one file to the next.
const NEXT: u64 = 60;
impl Drops {
    pub fn agreed(&self, tab: &str, there: HashMap<String, Entry>) {
        self.agreed.lock().unwrap().insert(tab.into(), there);
    }
    /// What the answer was about; each file once.
    pub fn was_there(&self, tab: &str, path: &str) -> Option<Entry> {
        self.agreed.lock().unwrap().get_mut(tab)?.remove(path)
    }
    /// A drag goes on in this tab also with Plancia locked, if it was under way.
    pub fn goes_on(&self, tab: &str) -> bool {
        self.pass(tab).is_some()
    }
    fn pass(&self, tab: &str) -> Option<Arc<Pass>> {
        let running: HashSet<String> = self.all.lock().unwrap().values().map(|d| d.tab.clone()).collect();
        let mut passes = self.passes.lock().unwrap();
        passes.retain(|t, p| p.1.elapsed().as_secs() < NEXT || running.contains(t));
        passes.get(tab).map(|p| p.0.clone())
    }
    fn seen(&self, tab: &str) {
        self.passes.lock().unwrap().entry(tab.into()).and_modify(|p| p.1 = Instant::now());
    }
    pub fn start(
        &self,
        front: Window,
        session: String,
        r: Arc<dyn Remote>,
        f: Dropped,
        busy: Option<AtWork>,
    ) -> E<String> {
        // A new one as long as that is possible: the password may have changed since the last file.
        let pass = match (front.app.store.key(), self.pass(&front.tab)) {
            (Some(key), _) => Arc::new(Pass::new(&key)?),
            (None, Some(p)) => p,
            _ => return Err(tr!("Plancia è bloccata")),
        };
        self.passes.lock().unwrap().insert(front.tab.clone(), (pass.clone(), Instant::now()));
        let (w, rd) = tokio::io::duplex(1 << 20);
        let id = uuid::Uuid::new_v4().to_string();
        let (tab, stop) = (front.tab.clone(), CancellationToken::new());
        let mine = stop.clone();
        let job = tokio::spawn(async move {
            let _busy = busy;
            let books = Books { pending: &front.app.pending, session, key: &|| None, pass: Some(&pass) };
            dropped(&Job { front: &front, stop: mine }, &books, &*r, f, rd).await
        });
        let d = Drop { w: Arc::new(w.into()), stop, job, tab, seen: Instant::now() };
        self.all.lock().unwrap().insert(id.clone(), d);
        Ok(id)
    }
    pub async fn chunk(&self, id: &str, b: &[u8]) -> E<()> {
        let w = self.all.lock().unwrap().get_mut(id).map(|d| {
            d.seen = Instant::now();
            d.w.clone()
        });
        if w.ok_or_else(crate::app::invalid)?.lock().await.write_all(b).await.is_ok() {
            self.all.lock().unwrap().entry(id.into()).and_modify(|d| d.seen = Instant::now());
            return Ok(());
        }
        // Whoever was writing has ended: the reason is there.
        let d = self.all.lock().unwrap().remove(id);
        match d {
            Some(d) => {
                Err(d.job.await.map_err(|e| e.to_string())?.err().unwrap_or_else(|| tr!("Connessione interrotta")))
            }
            None => Err(stopped()),
        }
    }
    pub async fn end(&self, id: &str) -> E<()> {
        let Drop { w, job, tab, .. } = self.all.lock().unwrap().remove(id).ok_or_else(crate::app::invalid)?;
        drop(w);
        let done = job.await.map_err(|e| e.to_string())?;
        self.seen(&tab);
        done
    }
    /// Whoever writes removes the temporary file by itself.
    fn cut(&self, f: impl Fn(&str, &Drop) -> bool) -> Vec<JoinHandle<E<()>>> {
        let out: Vec<_> = self.all.lock().unwrap().extract_if(|k, d| f(k, d)).map(|(_, d)| d).collect();
        out.into_iter()
            .map(|d| {
                d.stop.cancel();
                d.job
            })
            .collect()
    }
    pub fn cancel(&self, id: &str) {
        self.cut(|k, _| k == id);
    }
    /// Drags left halfway: the window isn't sending anything any more.
    pub fn sweep(&self) {
        // A piece that takes long because the server is slow isn't left halfway.
        self.cut(|_, d| d.seen.elapsed().as_secs() > NEXT && d.w.try_lock().is_ok());
    }
    /// Before closing a tab, or the program (`None`): a moment to remove the temporary files.
    pub async fn finish(&self, tab: Option<&str>) {
        self.passes.lock().unwrap().retain(|t, _| tab.is_some_and(|x| t != x));
        self.agreed.lock().unwrap().retain(|t, _| tab.is_some_and(|x| t != x));
        let l = self.cut(|_, d| tab.is_none_or(|t| d.tab == t));
        let _ = tokio::time::timeout(Duration::from_secs(3), futures_util::future::join_all(l)).await;
    }
    pub fn stop(&self, tab: &str) {
        self.cut(|_, d| d.tab == tab);
    }
    pub fn count(&self) -> usize {
        self.all.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fake::{
            ALL, Can, Dir, Fake, WAYS, Way, What, Wish, World, Yes, every_stop, files, litter, once, sound, work, world,
        },
        pending::Pending,
    };
    use futures_util::future::BoxFuture;
    type Any = for<'a> fn(&'a Job<'a>, &'a Books<'a>, &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>>;

    fn item(path: &str, dir: bool) -> Item {
        Item { path: path.into(), dir }
    }
    /// Copies "/a/sito" and "/a/uno" to "/c", on the same server.
    fn copy_there<'a>(job: &'a Job<'a>, books: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
        Box::pin(async move {
            let o = copy(job, books, r, &[item("/a/sito", true), item("/a/uno", false)], r, "/c").await?;
            o.map(|o| format!("{o:?}")).ok_or_else(stopped)
        })
    }
    const SITE: [&str; 10] = [
        "/",
        "/a/",
        "/a/sito/@750",
        "/a/sito/index=<html>",
        "/a/sito/privata/@700",
        "/a/sito/privata/chiave=segreta@600",
        "/a/sito/vuota/",
        "/a/uno=1111",
        "/c/",
        "/c/altro=resta",
    ];
    const SLOW: Can = Can { replace: false, twin: false, root: false, ..ALL };
    /// Windows, where somebody has every folder open.
    const WATCHED: Can = Can { watched: true, ..SLOW };

    /// An FTP server that promises nothing and has a process for every connection.
    const FTP: Can = Can { settle: false, ..SLOW };

    #[tokio::test]
    async fn copies() {
        for can in [ALL, SLOW, WATCHED, Can { settle: false, ..ALL }] {
            let f = Fake::new(world(&SITE), can);
            let yes = Yes::default();
            once(&f, &yes, copy_there).await.unwrap();
            let w = f.world();
            let there = |p: &str| (w[p].what.clone(), w[p].mode);
            for p in ["sito", "sito/index", "sito/privata", "sito/privata/chiave", "sito/vuota", "uno"] {
                assert_eq!(there(&format!("/c/{p}")), there(&format!("/a/{p}")), "{p}")
            }
            assert_eq!(w["/c/uno"].mtime, w["/a/uno"].mtime);
            assert_eq!(w.len(), 10 + 6);
            assert!(yes.0.lock().unwrap().is_empty(), "niente da chiedere")
        }
    }
    #[tokio::test]
    async fn a_copy_stopped_anywhere() {
        for can in [ALL, SLOW, WATCHED] {
            let n = every_stop(|| Fake::new(world(&SITE), can), &WAYS, copy_there, |a, b, told| sound(a, b, told, &[]));
            assert!(n.await.unwrap() > 200)
        }
        // Without the promise of the server's disk, everything but its power cut.
        let make = || Fake::new(world(&SITE), Can { settle: false, ..ALL });
        every_stop(make, &WAYS[..8], copy_there, |a, b, told| sound(a, b, told, &[])).await.unwrap();
        // Or when the server does something only after everybody has looked.
        let make = || Fake::new(world(&SITE), FTP);
        every_stop(make, &[Way::Late], copy_there, |a, b, told| sound(a, b, told, &[])).await.unwrap();
    }
    /// Since the question somebody has put a folder in place of the file.
    #[tokio::test]
    async fn a_folder_in_place_of_the_file() {
        let mut there = SITE.to_vec();
        there.push("/c/uno=vecchissimo");
        let mut met = 0;
        for n in 1.. {
            let f = Fake::new(world(&there), SLOW);
            f.meanwhile(n, |w| {
                if w.get("/c/uno").is_some_and(|t| t.what != What::Folder) {
                    w.remove("/c/uno");
                    w.extend(world(&["/c/uno/", "/c/uno/tesi=anni"]))
                }
            });
            let _ = once(&f, &Yes::default(), copy_there).await;
            assert!(!f.wrote() || files(&f.world()).iter().any(|x| x.1 == "anni"), "{n}");
            met += usize::from(f.wrote());
            if f.repair() < n {
                break;
            }
        }
        assert!(met > 10, "{met}")
    }
    /// The line has dropped while a file was being replaced, and the user uploads it again in the same tab. The next
    /// opening finds what both have left.
    #[cfg(unix)]
    #[tokio::test]
    async fn uploaded_again_before_the_clean_up() {
        let pc = on_the_pc();
        let l = vec![pc.0.join("uno")];
        for way in [Way::Mute, Way::Lost, Way::LostAfter, Way::Late] {
            for n in 1.. {
                let f = Fake::new(world(&["/", "/c/", "/c/uno=vecchio"]), FTP);
                let was = f.world();
                f.break_at(n, way);
                let (yes, dir) = (Yes::default(), Dir::new());
                let pending = Pending::new(&dir.0);
                let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
                let job = Job { front: &yes, stop: f.stop.clone() };
                let mut told = format!("{:?}", upload(&job, &books, &*f, l.clone(), "/c").await);
                let over = f.repair() < n;
                told += &format!("{:?}", upload(&job, &books, &*f, l.clone(), "/c").await);
                // The next start: this one leaves what the server still owes alone for a while.
                drop(pending);
                told += &crate::fake::opened(&Pending::new(&dir.0), &*f).await;
                if let Err(e) = sound(&was, &f.world(), &told, &[("/c/uno", "nuovo uno")]) {
                    panic!("{way:?} a {n}: {e}\n{told}\n{:?}", files(&f.world()))
                }
                if over {
                    break;
                }
            }
        }
    }
    /// Names that differ only in case are two files on a server that sees them so, and stay as they are.
    #[tokio::test]
    async fn upper_and_lower_case() {
        let f = Fake::new(world(&["/", "/a/", "/b/", "/a/Makefile=1", "/a/makefile=2", "/b/Makefile=3", "/c/"]), ALL);
        let go = work(|job, books, r| {
            Box::pin(async move {
                let l = ["/a/Makefile", "/a/makefile", "/b/Makefile"].map(|p| item(p, false));
                copy(job, books, r, &l, r, "/c").await.map(|o| format!("{o:?}"))
            })
        });
        once(&f, &Yes::default(), go).await.unwrap();
        let now = files(&f.world()).into_iter().filter(|x| x.0.starts_with("/c")).collect::<Vec<_>>();
        let want = [("/c/Makefile", "1"), ("/c/Makefile (2)", "3"), ("/c/makefile", "2")];
        assert_eq!(now, want.map(|(a, b)| (a.to_string(), b.to_string())))
    }
    /// Nobody answers the question: that isn't a no, and it isn't silence either.
    #[tokio::test]
    async fn a_question_without_an_answer() {
        struct Away;
        #[async_trait]
        impl Front for Away {
            async fn ask(&self, _: Question) -> E<bool> {
                Err("nessuno".into())
            }
            async fn choose(&self, _: &str, _: &[Clash]) -> E<Option<Vec<Want>>> {
                Err("nessuno".into())
            }
            fn show(&self, _: Progress<'_>) {}
        }
        let f = Fake::new(world(&["/", "/a/", "/a/x=1", "/c/", "/c/x=2"]), ALL);
        let (was, dir) = (f.world(), Dir::new());
        let pending = Pending::new(&dir.0);
        let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
        let job = Job { front: &Away, stop: f.stop.clone() };
        let r: Arc<dyn Remote> = f.clone();
        let l = [item("/a/x", false)];
        assert_eq!(copy(&job, &books, &r, &l, &r, "/c").await, Err("nessuno".into()));
        assert_eq!(delete(&job, &*r, &l).await, Err("nessuno".into()));
        assert_eq!(f.world(), was)
    }
    /// For a Windows server a backslash separates folders. There "." is a name in every folder.
    #[tokio::test]
    async fn a_name_that_leaves_the_folder() {
        for windows in [true, false] {
            let a = Fake::new(world(&["/", "/a/", "/a/..\\avvio.bat=x", "/a/b\\c/", "/a/b\\c/d=d", "/a/buono=b"]), ALL);
            let b = Fake::new(world(&["/", "/c/"]), ALL);
            if windows {
                b.w.lock().unwrap().extend(world(&["/c/a/.\\./", "/c/.\\./"]))
            }
            let (yes, dir) = (Yes::default(), Dir::new());
            let pending = Pending::new(&dir.0);
            let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
            let job = Job { front: &yes, stop: b.stop.clone() };
            let (from, to): (Arc<dyn Remote>, Arc<dyn Remote>) = (a.clone(), b.clone());
            let o = copy(&job, &books, &from, &[item("/a", true)], &to, "/c").await.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len()), if windows { (1, 2) } else { (3, 0) }, "{o:?}");
            assert_eq!(b.world().keys().any(|p| p.contains("avvio")), !windows)
        }
    }
    /// A list that never ends must be stoppable all the same.
    #[tokio::test]
    async fn stopping_an_endless_list() {
        let f = Fake::new(world(&SITE), ALL);
        f.break_at(1, Way::Crash);
        let yes = Yes::default();
        let job = Job { front: &yes, stop: f.stop.clone() };
        let press = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            f.stop.cancel()
        };
        let l = [item("/a/sito", true)];
        let (o, ()) = tokio::join!(tokio::time::timeout(Duration::from_secs(5), delete(&job, &*f, &l)), press);
        assert_eq!(o.expect("non si ferma"), Err(stopped()))
    }
    /// What comes from the server must not look like a part of the question.
    #[test]
    fn names_in_questions() {
        let q = one_deleted("/a/piccolo\n\nFile: 0\n\u{202e}exe", "srv");
        assert!(q.title.lines().count() == 1 && !q.title.contains('\u{202e}') && !q.text.contains("\nFile: 0"));
        assert!(one_deleted(&"x".repeat(18_000), "srv").title.len() < 400)
    }
    #[tokio::test]
    async fn a_copy_over_files_stopped_anywhere() {
        let mut there = SITE.to_vec();
        there.extend(["/c/sito/@711", "/c/sito/index=vecchio@640#33", "/c/uno=vecchissimo@600"]);
        let new = [("/c/sito/index", "<html>"), ("/c/uno", "1111")];
        for can in [ALL, Can { root: true, ..SLOW }, Can { watched: true, ..ALL }, Can { root: true, ..WATCHED }] {
            let make = || Fake::new(world(&there), can);
            let yes = Yes::default();
            let f = make();
            once(&f, &yes, copy_there).await.unwrap();
            let w = f.world();
            let q = yes.0.lock().unwrap().join("");
            assert!(q.contains("sito/index") && q.contains("uno") && !q.contains("chiave"), "{q}");
            // What was there keeps its permissions and its owner, and so does the folder.
            assert_eq!((w["/c/sito/index"].mode, w["/c/sito/index"].ids), (0o640, (33, 33)));
            assert_eq!((w["/c/uno"].mode, w["/c/sito"].mode), (0o600, 0o711));
            for (p, t) in new {
                assert!(files(&w).contains(&(p.into(), t.into())))
            }
            every_stop(make, &WAYS, copy_there, |a, b, told| sound(a, b, told, &new)).await.unwrap();
        }
        let make = || Fake::new(world(&there), Can { root: true, ..FTP });
        every_stop(make, &[Way::Late], copy_there, |a, b, told| sound(a, b, told, &new)).await.unwrap();
    }
    /// Everything one can answer, in every way a copy can stop. What was there stays as it was, unless it was to go.
    #[tokio::test]
    async fn every_answer() {
        let mut l = SITE.to_vec();
        l.extend([
            "/c/sito/",
            "/c/sito/index=vecchio",
            "/c/uno=vecchissimo",
            "/c/uno (2)=preso",
            "/a/x/",
            "/a/x/y=y",
            "/c/x=un file",
        ]);
        let go = work(|job, books, r| {
            Box::pin(async move {
                let l = [item("/a/sito", true), item("/a/x", true), item("/a/uno", false)];
                copy(job, books, r, &l, r, "/c").await.map(|o| format!("{o:?}"))
            })
        });
        let s3 = Can { whole: true, settle: false, ..ALL };
        for can in [ALL, Can { root: true, ..WATCHED }, Can { folds: true, ..ALL }, s3] {
            let make = |wish: Wish| {
                let f = Fake::new(world(&l), can);
                *f.wish.lock().unwrap() = Some(wish);
                f
            };
            let ways = if can.settle { &WAYS[..] } else { &WAYS[..8] };
            let was = files(&Fake::new(world(&l), can).world());
            let run = async |wish: Wish| {
                let (f, yes) = (make(wish), Yes(Default::default(), Some(wish)));
                let told = once(&f, &yes, &go).await.unwrap();
                let new: Vec<_> = files(&f.world()).into_iter().filter(|x| !was.contains(x)).collect();
                let old = was.iter().filter(|x| files(&f.world()).contains(x)).count();
                (new.into_iter().map(|(p, t)| format!("{p}={t}")).collect::<Vec<_>>(), was.len() - old, told)
            };
            let (new, lost, told) = run(|_| Want::Both).await;
            let want =
                ["/c/sito (2)/index=<html>", "/c/sito (2)/privata/chiave=segreta", "/c/uno (3)=1111", "/c/x (2)/y=y"];
            assert_eq!((&*new, lost), (&want.map(String::from)[..], 0), "{told}");
            assert!(told.contains("names: [\"sito (2)\", \"x (2)\", \"uno (3)\"]"), "{told}");
            every_stop(|| make(|_| Want::Both), ways, &go, |a, b, t| sound(a, b, t, &[])).await.unwrap();
            // The folder becomes one with the other, and in it each file has an answer of its own.
            let mixed: Wish = |c| match &*c.path {
                "sito" => Want::Replace,
                "uno" => Want::Skip,
                _ => Want::Both,
            };
            let (new, lost, told) = run(mixed).await;
            let want = ["/c/sito/index (2)=<html>", "/c/sito/privata/chiave=segreta", "/c/x (2)/y=y"];
            assert_eq!((&*new, lost), (&want.map(String::from)[..], 0), "{told}");
            every_stop(|| make(mixed), ways, &go, |a, b, t| sound(a, b, t, &[])).await.unwrap();
            let (new, lost, told) = run(|_| Want::Skip).await;
            assert!(new.is_empty() && lost == 0 && told.contains("left: 3"), "{told}")
        }
    }
    /// What is dragged in is asked about before the window sends it, and gets its names from here.
    #[tokio::test]
    async fn names_for_what_is_dragged() {
        let l = ["/", "/c/", "/c/foto/", "/c/foto/a=vecchia", "/c/foto/b=vecchia", "/c/uno=vecchio", "/c/due/"];
        let coming =
            [("foto", true), ("foto/a", false), ("foto/b", false), ("uno", false), ("due", false), ("tre", false)]
                .map(|(path, dir)| Coming { path: path.into(), dir, size: 3, time: 9, files: 2 });
        let go = async |wish: Wish| {
            let (f, yes) = (Fake::new(world(&l), ALL), Yes(Default::default(), Some(wish)));
            let a =
                may_overwrite(&Job { front: &yes, stop: f.stop.clone() }, &*f, "/c", &coming).await.unwrap().unwrap();
            let mut called: Vec<_> = a.called.into_iter().map(|(a, b)| format!("{a} → {b}")).collect();
            let mut there: Vec<_> = a.there.into_keys().collect();
            called.sort();
            there.sort();
            (called.join(", "), a.left.join(", "), there.join(", "), yes.0.into_inner().unwrap().join("; "))
        };
        // With another name for the folder there is nothing to ask about its files.
        let (called, left, there, asked) = go(|_| Want::Both).await;
        assert_eq!((&*called, &*left, &*there), ("due → due (2), foto → foto (2), uno → uno (2)", "", ""));
        assert_eq!(asked, "cartelle|foto; file|uno\ndue");
        let (called, left, there, asked) = go(|c| match &*c.path {
            "foto/a" => Want::Both,
            _ if c.no.is_some() => Want::Skip,
            _ => Want::Replace,
        })
        .await;
        assert_eq!((&*called, &*left, &*there), ("foto/a → foto/a (2)", "due", "/c/foto/b, /c/uno"));
        assert_eq!(asked, "cartelle|foto; file|foto/a\nfoto/b\nuno\ndue")
    }
    /// Somebody else puts a file there while the copy is running. The user hasn't been asked about it: it stays.
    #[tokio::test]
    async fn what_appears_later_stays() {
        for (rude, gaps) in [(false, 0), (true, 1)] {
            let mut lost = 0;
            for n in 1.. {
                let f = Fake::new(world(&SITE), Can { rude, ..ALL });
                f.meanwhile(n, |w| w.extend(world(&["/c/uno=altrui"])));
                let yes = Yes::default();
                let _ = once(&f, &yes, copy_there).await;
                if f.repair() < n {
                    break;
                }
                // Early enough it is in the question, and the user says yes.
                let asked = !yes.0.lock().unwrap().is_empty();
                if !asked && !files(&f.world()).iter().any(|f| f.1 == "altrui") {
                    lost += 1
                }
            }
            // A server that replaces when renaming leaves the moment between looking and renaming.
            assert_eq!(lost, gaps)
        }
        // And a link is never replaced, not even with a yes: its file would be cut off, or emptied while it is read.
        let f = Fake::new(world(&["/", "/c/", "/c/x=testo", "/c/uno>/c/x"]), ALL);
        let was = f.world();
        let dir = Dir::new();
        let pending = Pending::new(&dir.0);
        let op = pending.open_local(vec![]).unwrap();
        let goal = Goal { to: "/c/uno".into(), near: "/c".into(), replace: true, ..Goal::default() };
        assert!(Draft::new(&*f, &op, &goal).await.is_err_and(|e| e == link()));
        assert_eq!(f.world(), was)
    }
    /// Somebody goes on working in a file while the copy is running that is to replace it. What the user was shown may go,
    /// but not this.
    #[tokio::test]
    async fn what_changes_later_stays() {
        fn edit(w: &mut World) {
            if let Some(t) = w.get_mut("/c/uno") {
                (t.what, t.mtime) = (What::File(b"lavoro altrui".into()), 5000)
            }
        }
        /// Says yes, and remembers when.
        struct Asked(Arc<Fake>, std::sync::atomic::AtomicUsize);
        #[async_trait]
        impl Front for Asked {
            async fn ask(&self, _: Question) -> E<bool> {
                unreachable!()
            }
            async fn choose(&self, _: &str, l: &[Clash]) -> E<Option<Vec<Want>>> {
                self.1.store(self.0.steps(), std::sync::atomic::Ordering::SeqCst);
                Ok(Some(l.iter().map(|_| Want::Replace).collect()))
            }
            fn show(&self, _: Progress<'_>) {}
        }
        let start: Vec<&str> = SITE.into_iter().chain(["/c/uno=vecchio"]).collect();
        // Where the server replaces in one step a moment stays between the last look and that step. Where the earlier file
        // is moved aside that one is looked at, and S3 does it by itself.
        let s3 = Can { whole: true, settle: false, ..ALL };
        for (can, gaps) in [(ALL, 1), (SLOW, 0), (FTP, 0), (s3, 0), (Can { twin: false, ..s3 }, 0)] {
            let (mut lost, mut kept) = (0, 0);
            for n in 1.. {
                let f = Fake::new(world(&start), can);
                f.meanwhile(n, edit);
                let (front, dir) = (Asked(f.clone(), 0.into()), Dir::new());
                let pending = Pending::new(&dir.0);
                let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
                let r: Arc<dyn Remote> = f.clone();
                let done = copy_there(&Job { front: &front, stop: f.stop.clone() }, &books, &r).await;
                let asked = front.1.load(std::sync::atomic::Ordering::SeqCst);
                let all = files(&f.world());
                assert!(!all.iter().any(|x| litter(&x.0)), "{can:?} {n}: {all:?}");
                if f.steps() < n {
                    assert!(all.contains(&("/c/uno".into(), "1111".into())), "{can:?}");
                    break;
                }
                if f.wrote() && n > asked {
                    let there = all.contains(&("/c/uno".into(), "lavoro altrui".into()));
                    lost += usize::from(!there);
                    // And it is said, unless he came after everything was over.
                    let told = done.as_ref().is_ok_and(|t| t.contains("è cambiato sul server"));
                    let over = done.as_ref().is_ok_and(|t| t.contains("done: 3"));
                    assert!(!there || told || over, "{can:?} {n}: {done:?}");
                    kept += usize::from(there && told)
                }
            }
            assert!(lost == gaps && kept > 1, "{can:?}: {lost} persi, {kept} rimasti")
        }
    }
    /// The same for what is moved in place of a file, and for what is dragged in from the PC.
    #[tokio::test]
    async fn what_changes_later_stays_in_every_way() {
        fn edit(w: &mut World) {
            if let Some(t) = w.get_mut("/c/uno") {
                (t.what, t.mtime) = (What::File(b"lavoro altrui".into()), 5000)
            }
        }
        let drag = work(|job, books, r| {
            Box::pin(async move {
                let drops = Drops::default();
                let Some(there) =
                    may_overwrite(job, &**r, "/c", &[Coming { path: "uno".into(), ..Coming::default() }]).await?
                else {
                    return Err(stopped());
                };
                drops.agreed("t", there.there);
                let (mut w, rd) = tokio::io::duplex(64);
                w.write_all(b"1111").await.unwrap();
                drop(w);
                let seen = drops.was_there("t", "/c/uno");
                assert!(seen.is_some() && drops.was_there("t", "/c/uno").is_none());
                let f = Dropped { to: "/c/uno".into(), size: 4, replace: true, seen, mtime: None };
                dropped(job, books, &**r, f, rd).await.map(|()| "done".into())
            })
        });
        let shift = work(|job, books, r| {
            Box::pin(async move {
                let l = [item("/a/uno", false)];
                let o = crate::relocate::relocate(job, books, r, &l, "/c", false, &mut vec![]).await?;
                let o = o.ok_or_else(stopped)?;
                if o.done == 1 { Ok("done".into()) } else { Err(format!("{:?}", o.skipped)) }
            })
        });
        let start = ["/", "/a/", "/a/uno=1111", "/c/", "/c/uno=vecchio"];
        for drags in [true, false] {
            let (mut lost, mut kept) = (0, 0);
            for n in 1.. {
                let f = Fake::new(world(&start), ALL);
                f.meanwhile(n, edit);
                let yes = Yes::default();
                let done = if drags { once(&f, &yes, &drag).await } else { once(&f, &yes, &shift).await };
                if f.steps() < n {
                    assert!(done.is_ok() && files(&f.world()).contains(&("/c/uno".into(), "1111".into())));
                    break;
                }
                let there = files(&f.world()).contains(&("/c/uno".into(), "lavoro altrui".into()));
                // The first operation is the list: what is there by then is in the question.
                lost += usize::from(!there && f.wrote() && n > if drags { 1 } else { 3 });
                kept += usize::from(there && done.is_err_and(|e| e.contains("è cambiato sul server")));
            }
            assert!(lost <= 1 && kept > 1, "{drags}: {lost} persi, {kept} rimasti")
        }
    }
    /// What was moved aside to be replaced can't go back, because a program has already begun another file there. Now it is
    /// the only one with that content, and the clean-up must not take it for the usual case.
    #[tokio::test]
    async fn a_log_that_goes_on() {
        let start: Vec<&str> = SITE.into_iter().chain(["/c/uno=vecchio"]).collect();
        let mut met = 0;
        for n in 1.. {
            let f = Fake::new(world(&start), SLOW);
            // Whenever the name is free, the program makes the file again; before that it has written one more line.
            f.meanwhile(n, |w| {
                if let Some(t) = w.get_mut("/c/uno") {
                    t.what = What::File(b"vecchio e nuovo".into())
                }
            });
            let (dir, yes) = (Dir::new(), Yes::default());
            let pending = Pending::new(&dir.0);
            let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
            let r: Arc<dyn Remote> = f.clone();
            let job = Job { front: &yes, stop: f.stop.clone() };
            let running = copy_there(&job, &books, &r);
            tokio::pin!(running);
            let again = async {
                loop {
                    let mut w = f.w.lock().unwrap();
                    if w.keys().any(|k| k.ends_with(".prima")) && !w.contains_key("/c/uno") {
                        w.extend(world(&["/c/uno=riga dopo"]))
                    }
                    drop(w);
                    tokio::task::yield_now().await
                }
            };
            f.mix.store(1, std::sync::atomic::Ordering::SeqCst);
            let done = tokio::select! { d = &mut running => d, () = again => unreachable!() };
            if f.steps() < n {
                break;
            }
            let told = format!("{done:?}{}", crate::fake::opened(&pending, &*f).await);
            let all = files(&f.world());
            if told.contains("è rimasto come") {
                met += 1;
                let old = all.iter().find(|x| x.0.ends_with(".prima"));
                assert!(old.is_some_and(|o| o.1.starts_with("vecchio") && told.contains(&o.0)), "{n}: {all:?} {told}")
            }
        }
        assert!(met > 0)
    }
    /// Two files of the choice have the same name there: the place belongs to the one that is called exactly so.
    #[tokio::test]
    async fn two_names_for_one_place() {
        let start = ["/", "/a/", "/a/Makefile=GRANDE", "/a/makefile=piccolo", "/c/", "/c/makefile=vecchio"];
        for folds in [true, false] {
            let f = Fake::new(world(&start), Can { folds, ..ALL });
            // The source is another server, where they are two.
            let from: Arc<dyn Remote> = Fake::new(world(&start), ALL);
            let (yes, dir) = (Yes::default(), Dir::new());
            let pending = Pending::new(&dir.0);
            let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
            let to: Arc<dyn Remote> = f.clone();
            let l = [item("/a/Makefile", false), item("/a/makefile", false)];
            let o =
                copy(&Job { front: &yes, stop: f.stop.clone() }, &books, &from, &l, &to, "/c").await.unwrap().unwrap();
            let there: Vec<_> = files(&f.world()).into_iter().filter(|x| x.0.starts_with("/c/")).collect();
            assert!(there.contains(&("/c/makefile".into(), "piccolo".into())), "{there:?}");
            assert_eq!((there.len(), o.done, o.skipped.len()), if folds { (1, 1, 1) } else { (2, 2, 0) }, "{o:?}");
            assert_eq!(yes.0.lock().unwrap().len(), 1)
        }
    }
    /// A disk that makes no difference can be a folder of one that does: there "uno" isn't "Uno".
    #[tokio::test]
    async fn a_folder_without_capitals() {
        let f = Fake::new(
            world(&[
                "/",
                "/a/",
                "/a/x/",
                "/a/x/uno=nuovo",
                "/a/x/usb/",
                "/a/x/usb/Foto=nuova",
                "/c/",
                "/c/x/",
                "/c/x/Uno=resta",
            ]),
            Can { folds: true, ..ALL },
        );
        *f.folds_in.lock().unwrap() = "/c/x/usb";
        f.w.lock().unwrap().extend(world(&["/c/x/usb/", "/c/x/usb/foto=vecchia"]));
        let yes = Yes::default();
        let go = work(|job, books, r| {
            Box::pin(async move { copy(job, books, r, &[item("/a/x", true)], r, "/c").await.map(|o| format!("{o:?}")) })
        });
        once(&f, &yes, go).await.unwrap();
        let there: Vec<_> = files(&f.world()).into_iter().filter(|x| x.0.starts_with("/c/")).collect();
        let want = [("/c/x/Uno", "resta"), ("/c/x/uno", "nuovo"), ("/c/x/usb/foto", "nuova")];
        assert_eq!(there, want.map(|(p, t)| (p.to_string(), t.to_string())));
        let asked = yes.0.lock().unwrap().concat();
        assert!(asked.contains("x/usb/foto") && !asked.contains("uno"), "{asked}")
    }
    /// The same when one of them is a link to the other. Whatever the order, the file gets what is called like it.
    #[tokio::test]
    async fn a_file_and_a_link_to_it() {
        let pc = Dir::new();
        for (n, t) in [("vero", "VERO"), ("altro", "ALTRO")] {
            std::fs::write(pc.0.join(n), t).unwrap()
        }
        for l in [["vero", "altro"], ["altro", "vero"]] {
            let f = Fake::new(world(&["/", "/c/", "/c/vero=vecchio", "/c/altro>/c/vero"]), ALL);
            let (yes, dir) = (Yes::default(), Dir::new());
            let pending = Pending::new(&dir.0);
            let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
            let job = Job { front: &yes, stop: f.stop.clone() };
            let o = upload(&job, &books, &*f, l.map(|n| pc.0.join(n)).into(), "/c").await.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len()), (1, 1), "{o:?}");
            assert!(o.skipped[0].1.contains("collegamento allo stesso file di vero"), "{o:?}");
            assert_eq!(files(&f.world()), [("/c/vero".to_string(), "VERO".to_string())])
        }
    }
    /// To a Windows server "Logs" and "logs" are the same. Otherwise everything would be sent and then refused.
    #[tokio::test]
    async fn names_that_differ_only_in_case() {
        let copy_site = work(|job, books, r| {
            Box::pin(async move {
                let o = copy(job, books, r, &[item("/a/sito", true), item("/a/uno", false)], r, "/c").await?;
                o.map(|o| format!("{o:?}")).ok_or_else(stopped)
            })
        });
        let start: Vec<&str> =
            SITE.into_iter().chain(["/c/SITO/", "/c/SITO/Index=vecchio", "/c/Uno=vecchio"]).collect();
        for folds in [true, false] {
            let f = Fake::new(world(&start), Can { folds, ..ALL });
            let yes = Yes::default();
            once(&f, &yes, &copy_site).await.unwrap();
            let asked = yes.0.lock().unwrap().concat();
            let names = |w: &World| files(w).into_iter().filter(|x| x.0.starts_with("/c/")).count();
            // The names of those that are there: it is them that will be replaced.
            assert_eq!(asked.contains("Uno") && asked.contains("sito/Index"), folds, "{asked}");
            assert_eq!(names(&f.world()), if folds { 4 } else { 6 }, "{:?}", files(&f.world()));
            assert_eq!(files(&f.world()).iter().filter(|x| x.1 == "vecchio").count(), if folds { 0 } else { 2 })
        }
    }
    /// The harness itself: wrong ways of doing it must not pass.
    #[tokio::test]
    async fn wrong_orders_are_caught() {
        fn direct<'a>(_: &'a Job<'a>, _: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
            // Straight to the final name.
            Box::pin(async move { r.put("/c/uno", &mut &b"1111"[..], 4, true, None).await.map(|()| String::new()) })
        }
        fn unwritten<'a>(_: &'a Job<'a>, _: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
            // Under a temporary name that nobody has written down.
            Box::pin(async move {
                r.put("/c/uno.0000.part", &mut &b"1111"[..], 4, true, None).await?;
                Ok(r.rename("/c/uno.0000.part", "/c/uno").await.map(|()| String::new())?)
            })
        }
        fn empty_folder<'a>(_: &'a Job<'a>, _: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
            Box::pin(async move { r.mkdir("/c/nuova").await.map(|()| String::new()) })
        }
        let make = || Fake::new(world(&SITE), ALL);
        for (work, what) in [(direct as Any, "incompleto"), (unwritten, "è rimasto"), (empty_folder, "vuota")] {
            let e = every_stop(make, &WAYS, work, |a, b, told| sound(a, b, told, &[])).await.unwrap_err();
            assert!(e.contains(what), "{e}")
        }
    }
    #[tokio::test]
    async fn what_a_copy_leaves_out() {
        let f = Fake::new(
            world(&[
                "/",
                "/a/",
                "/a/d/",
                "/a/d/x=x",
                "/a/d/pipe|",
                "/a/d/file>/a/d/x",
                "/a/d/cartella>/c",
                "/a/d/rotto>/manca",
                "/a/d/no\u{fffd}=?",
                "/c/",
                "/c/x=resta",
                "/c/e/",
                "/c/f>/c/x",
                "/a/e=file",
                "/a/f=nuovo",
                "/a/x/",
            ]),
            ALL,
        );
        let r: Arc<dyn Remote> = f.clone();
        let (yes, dir) = (Yes::default(), Dir::new());
        let pending = Pending::new(&dir.0);
        let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
        let job = Job { front: &yes, stop: f.stop.clone() };
        let l = ["/a/d", "/a/e", "/a/f", "/a/x", "/a/manca"].map(|p| item(p, matches!(p, "/a/d" | "/a/x")));
        let o = copy(&job, &books, &r, &l, &r, "/c").await.unwrap().unwrap();
        let mut skipped: Vec<_> = o.skipped.iter().map(|s| &*s.0).collect();
        skipped.sort();
        assert_eq!(skipped, ["/a/d/cartella", "/a/d/no\u{fffd}", "/a/d/pipe", "/a/d/rotto", "/a/f", "/a/manca"]);
        // A file where there is a folder, and the other way round: neither can take the other one's place.
        assert_eq!((o.done, o.left, &*o.names), (2, 2, &["d".to_string()][..]));
        assert_eq!(std::mem::take(&mut *yes.0.lock().unwrap()), ["cartelle|x", "file|e"]);
        let w = f.world();
        assert_eq!(files(&w).iter().filter(|f| f.0.starts_with("/c/")).count(), 3);
        assert!(
            files(&w).contains(&("/c/d/file".into(), "x".into()))
                && files(&w).contains(&("/c/x".into(), "resta".into()))
        );
        // Into itself, and next to itself.
        let o = copy(&job, &books, &r, &[item("/a/d", true)], &r, "/a/d").await.unwrap().unwrap();
        assert_eq!((o.done, o.skipped.len()), (0, 1));
        let o = copy(&job, &books, &r, &[item("/a/d", true), item("/a/e", false)], &r, "/a/").await.unwrap().unwrap();
        assert_eq!(o.names, ["d (2)", "e (2)"]);
        assert!(yes.0.lock().unwrap().is_empty())
    }
    #[tokio::test]
    async fn between_two_servers() {
        // The fault is once on the side that reads and once on the side that writes.
        let there = || world(&["/", "/c/", "/c/uno=vecchio"]);
        let new = [("/c/uno", "1111")];
        for reading in [false, true] {
            for way in WAYS.into_iter().filter(|w| *w != Way::PowerCut) {
                for n in 1.. {
                    let (a, b) = (Fake::new(world(&SITE), ALL), Fake::new(there(), SLOW));
                    let bad = if reading { &a } else { &b };
                    bad.break_at(n, way);
                    let (yes, dir) = (Yes::default(), Dir::new());
                    let mut told = String::new();
                    {
                        let pending = Pending::new(&dir.0);
                        let books =
                            Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
                        let job = Job { front: &yes, stop: bad.stop.clone() };
                        let (from, to): (Arc<dyn Remote>, Arc<dyn Remote>) = (a.clone(), b.clone());
                        let l = [item("/a/sito", true), item("/a/uno", false)];
                        tokio::select! {
                            r = copy(&job, &books, &from, &l, &to, "/c") => told = format!("{r:?}"),
                            () = bad.crash() => {}
                        }
                    }
                    let over = bad.repair() < n;
                    let pending = Pending::new(&dir.0);
                    told += &crate::fake::opened(&pending, &*b).await;
                    assert_eq!(a.world(), world(&SITE), "l'originale non si tocca");
                    let source = || a.world().into_iter().filter(|x| !x.0.starts_with("/c"));
                    let (mut all, mut now) = (there(), b.world());
                    all.extend(source());
                    now.extend(source());
                    if let Err(e) = sound(&all, &now, &told, &new) {
                        panic!("{way:?} a {n}, {reading}: {e}\n{told}\n{:?}", files(&b.world()))
                    }
                    if over {
                        assert!(
                            files(&b.world()).contains(&("/c/sito/privata/chiave".into(), "segreta".into())),
                            "{told}"
                        );
                        break;
                    }
                }
            }
        }
    }
    fn delete_it<'a>(job: &'a Job<'a>, _: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
        Box::pin(async move {
            let l = [item("/a/sito", true), item("/a/uno", false), item("/a/collegamento", false)];
            delete(job, &**r, &l).await?.map(|o| format!("{o:?}")).ok_or_else(stopped)
        })
    }
    /// With the key for it nobody is asked. What is never deleted stays all the same.
    #[tokio::test]
    async fn deletes_without_a_question() {
        let f = Fake::new(world(&["/", "/a/", "/a/sito/", "/a/sito/index=1", "/a/uno=1", "/a/due=2"]), ALL);
        let yes = Yes::default();
        let job = Job { front: &yes, stop: f.stop.clone() };
        let l = [item("/a/sito", true), item("/a/uno", false)];
        let o = remove(&job, &*f, &l, false).await.unwrap().unwrap();
        assert!(o.done == 3 && o.skipped.is_empty() && yes.0.lock().unwrap().is_empty(), "{o:?}");
        assert_eq!(f.world().into_keys().collect::<Vec<_>>(), ["/", "/a", "/a/due"])
    }
    #[tokio::test]
    async fn deletes_only_what_was_counted() {
        let mut l = SITE.to_vec();
        l.extend(["/a/collegamento>/c", "/a/sito/dentro>/c/altro"]);
        let make = || Fake::new(world(&l), ALL);
        let (f, yes) = (make(), Yes::default());
        once(&f, &yes, delete_it).await.unwrap();
        assert_eq!(f.world().into_keys().collect::<Vec<_>>(), ["/", "/a", "/c", "/c/altro"]);
        let q = yes.0.lock().unwrap().join("");
        assert!(q.contains("File: 5") && q.contains("Cartelle: 3") && q.contains("17 B"), "{q}");
        // Whatever happens, what wasn't chosen stays.
        let check = |_: &World, now: &World, _: &str| {
            if now.contains_key("/c/altro") && now.contains_key("/a") { Ok(()) } else { Err("troppo".to_string()) }
        };
        every_stop(make, &WAYS, delete_it, check).await.unwrap();
        // Another disk inside would be emptied, and a name that can't be read would stop it halfway.
        for (extra, item_path) in [("/b/dato=1", "/b"), ("/a/sito/no\u{fffd}=1", "/a/sito")] {
            let mut l = SITE.to_vec();
            l.extend(["/b/", extra]);
            let f = Fake::new(world(&l), ALL);
            let was = f.world();
            let job = Job { front: &yes, stop: f.stop.clone() };
            let o = delete(&job, &*f, &[item(item_path, true)]).await.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len(), f.world() == was), (0, 1, true), "{o:?}")
        }
    }
    #[test]
    fn free_names() {
        let taken = |l: &'static [&'static str]| move |n: &str| l.contains(&n);
        for (name, dir, there, want) in [
            ("a.txt", false, &[][..], "a (2).txt"),
            ("a.txt", false, &["a (2).txt", "a (3).txt"][..], "a (4).txt"),
            (".bashrc", false, &[][..], ".bashrc (2)"),
            ("v1.2", true, &[][..], "v1.2 (2)"),
            ("x.tar.gz", false, &[][..], "x (2).tar.gz"),
            (".tar.gz", false, &[][..], ".tar (2).gz"),
            ("senza", false, &[][..], "senza (2)"),
        ] {
            assert_eq!(free_name(name, dir, taken(there)), want, "{name}")
        }
        assert!(inside("/a/b", "/a") && inside("/a", "/a/") && inside("/a", "/") && !inside("/ab", "/a"));
        assert_eq!((trim("/"), trim("/a/"), trim("/a")), ("/", "/a", "/a"))
    }

    /// A small tree on this PC, with everything that isn't followed.
    #[cfg(unix)]
    fn on_the_pc() -> Dir {
        let d = Dir::new();
        let p = |n: &str| d.0.join(n);
        std::fs::create_dir_all(p("foto/estate")).unwrap();
        for (n, t) in [("foto/a", "aaaa"), ("foto/estate/b", "bbbb"), ("uno", "nuovo uno"), ("nota", "nota")] {
            std::fs::write(p(n), t).unwrap()
        }
        for (link, to) in [("foto/tutto", "/".into()), ("foto/nota", p("nota")), ("scelto", p("foto"))] {
            std::os::unix::fs::symlink(to, p(link)).unwrap()
        }
        let pipe = std::ffi::CString::new(p("foto/pipe").to_str().unwrap()).unwrap();
        // SAFETY: a text that ends with a zero.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        d
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn uploads() {
        let pc = on_the_pc();
        let l = ["foto", "uno", "scelto"].map(|n| pc.0.join(n)).to_vec();
        let go = work(|job, books, r| {
            let l = l.clone();
            Box::pin(async move { upload(job, books, &**r, l, "/c").await.map(|o| format!("{o:?}")) })
        });
        // "/c/uno" is a link: the file it leads to gets the new content and stays where it is.
        let there = ["/", "/a/", "/a/vero=vecchio@640#33", "/c/", "/c/uno>/a/vero", "/c/altro=resta"];
        let new =
            [("/a/vero", "nuovo uno"), ("/c/foto/a", "aaaa"), ("/c/foto/estate/b", "bbbb"), ("/c/foto/nota", "nota")];
        for can in [ALL, Can { root: true, ..SLOW }] {
            let make = || Fake::new(world(&there), can);
            let f = make();
            let told = once(&f, &Yes::default(), &go).await.unwrap();
            assert!(told.contains("tutto") && told.contains("pipe") && !told.contains("/foto/nota"), "{told}");
            let w = f.world();
            for (p, t) in new {
                assert!(files(&w).contains(&(p.into(), t.into())), "{p}")
            }
            assert_eq!((w["/a/vero"].mode, w["/a/vero"].ids), (0o640, (33, 33)));
            assert!(w.contains_key("/c/scelto/estate/b") && files(&w).len() == 1 + 3 + 3 + 1);
            every_stop(make, &WAYS, &go, |a, b, told| sound(a, b, told, &new)).await.unwrap();
        }
        // The file of somebody else, whose owner can't be kept: it is rewritten in place. If that stops halfway the
        // user learns which file it is; the content is still on the PC.
        let make = || Fake::new(world(&there), Can { root: false, ..ALL });
        let f = make();
        once(&f, &Yes::default(), &go).await.unwrap();
        assert_eq!(
            (f.world()["/a/vero"].what.clone(), f.world()["/a/vero"].ids),
            (crate::fake::What::File("nuovo uno".into()), (33, 33))
        );
        let check = |a: &World, b: &World, told: &str| {
            let half = b["/a/vero"] != a["/a/vero"] && !files(b).contains(&("/a/vero".into(), "nuovo uno".into()));
            if half && !told.contains("vero") {
                return Err("a metà e nessuno lo sa".into());
            }
            let (mut a, mut b) = (a.clone(), b.clone());
            a.remove("/a/vero");
            b.remove("/a/vero");
            sound(&a, &b, told, &new)
        };
        every_stop(make, &WAYS, &go, check).await.unwrap();
        // A server that can't rename: everything goes straight to its place. The folders made for a file that didn't
        // arrive go again, and a half one is named.
        let make = || Fake::new(world(&["/", "/c/"]), Can { drafts: false, ..FTP });
        let check = |a: &World, b: &World, told: &str| {
            // The originals are on the PC: here they stand for what may arrive.
            let pc = world(&["/", "/pc/", "/pc/1=aaaa", "/pc/2=bbbb", "/pc/3=nota", "/pc/4=nuovo uno"]);
            let (mut a, mut b) = (a.clone(), b.clone());
            a.extend(pc.clone());
            b.extend(pc);
            sound(&a, &b, told, &[])
        };
        every_stop(make, &WAYS[..8], &go, check).await.unwrap();
        every_stop(make, &[Way::Late], &go, check).await.unwrap();
    }
    /// Somebody else makes the same folder in that moment, and then the file doesn't arrive. However empty it is, it isn't
    /// ours to remove.
    #[tokio::test]
    async fn a_folder_somebody_made_meanwhile() {
        let (pc, mut met) = (Dir::new(), 0);
        std::fs::create_dir(pc.0.join("foto")).unwrap();
        std::fs::write(pc.0.join("foto/a"), "aaaa").unwrap();
        for (n, k) in (1..12).flat_map(|n| (n + 1..24).map(move |k| (n, k))) {
            let f = Fake::new(world(&["/", "/c/"]), Can { drafts: false, ..ALL });
            f.meanwhile(n, |w| {
                if !w.contains_key("/c/foto") {
                    w.extend(world(&["/c/foto/"]))
                }
            });
            f.break_at(k, Way::Error);
            let (yes, dir) = (Yes::default(), Dir::new());
            let pending = Pending::new(&dir.0);
            let books = Books { pending: &pending, session: "s".into(), key: &crate::fake::key, pass: None };
            let job = Job { front: &yes, stop: f.stop.clone() };
            let _ = upload(&job, &books, &*f, vec![pc.0.join("foto")], "/c").await;
            f.repair();
            crate::fake::opened(&pending, &*f).await;
            assert!(!f.wrote() || f.world().contains_key("/c/foto"), "{n}, {k}");
            assert_eq!(pending.count(), 0);
            met += usize::from(f.wrote())
        }
        assert!(met > 20, "{met}")
    }
    #[tokio::test]
    async fn drops() {
        let there = ["/", "/c/", "/c/uno=vecchio@640#33"];
        let go = |sent: &'static [u8], size: u64| {
            work(move |job, books, r| {
                Box::pin(async move {
                    let (mut w, rd) = tokio::io::duplex(64);
                    let feed = async move {
                        let _ = w.write_all(sent).await;
                    };
                    let f = Dropped { to: "/c/uno".into(), size, replace: true, seen: None, mtime: None };
                    let (done, ()) = tokio::join!(dropped(job, books, &**r, f, rd), feed);
                    done.map(|()| String::new())
                })
            })
        };
        // A file of a folder: that one appears together with it. And one that somebody has put there since the question.
        let inside = |replace: bool, to: &'static str| {
            work(move |job, books, r| {
                Box::pin(async move {
                    let (mut w, rd) = tokio::io::duplex(64);
                    let feed = async move { drop(w.write_all(b"nuovo").await) };
                    let f = Dropped { to: to.into(), size: 5, replace, seen: None, mtime: Some(7) };
                    let (done, ()) = tokio::join!(dropped(job, books, &**r, f, rd), feed);
                    done.map(|()| String::new())
                })
            })
        };
        for can in [ALL, FTP, Can { drafts: false, ..FTP }] {
            let make = || Fake::new(world(&there), can);
            let f = make();
            once(&f, &Yes::default(), inside(false, "/c/foto/estate/a")).await.unwrap();
            assert!(files(&f.world()).contains(&("/c/foto/estate/a".into(), "nuovo".into())));
            let e = once(&f, &Yes::default(), inside(false, "/c/uno")).await.unwrap_err();
            assert!(e == exists() && files(&f.world()).contains(&("/c/uno".into(), "vecchio".into())));
            let new = [("/c/foto/estate/a", "nuovo")];
            let go = inside(false, "/c/foto/estate/a");
            every_stop(make, &WAYS[..8], go, |a, b, t| sound(a, b, t, &new)).await.unwrap();
        }
        for can in [ALL, SLOW, Can { root: true, ..SLOW }, Can { root: true, ..WATCHED }] {
            let make = || Fake::new(world(&there), can);
            let f = make();
            once(&f, &Yes::default(), go(b"nuovo", 5)).await.unwrap();
            assert!(files(&f.world()).contains(&("/c/uno".into(), "nuovo".into())), "{can:?}");
            // The window has stopped halfway: what was there stays.
            if can.root {
                let f = make();
                let e = once(&f, &Yes::default(), go(b"nuovo", 9)).await.unwrap_err();
                assert!(e.contains("più corto") && f.world() == world(&there), "{e}");
                every_stop(make, &WAYS, go(b"nuovo", 5), |a, b, t| sound(a, b, t, &[("/c/uno", "nuovo")]))
                    .await
                    .unwrap();
            }
        }
    }
}
