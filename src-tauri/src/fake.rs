//! Only for the tests: a server that lives in memory, with folders, links, owners and two disks. It counts every
//! operation and can stop at any of them, in every way a real one can. `every_stop` runs an operation again and again,
//! stopping it one step later each time, and looks at what is left.
use crate::{
    clash::{Clash, Want},
    files::{Disk, Dst, Entry, Look, Remote, Src, Stuck, base, changed, exists, join, missing, up},
    pending::{BEFORE, Books, PARTIAL, Pending},
    transfer::{Front, Job, Progress, Question},
    vault::{Kdf, Unlocked},
};
use async_trait::async_trait;
use futures_util::future::BoxFuture;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Notify,
};
use tokio_util::sync::CancellationToken;

type E<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Folder,
    File(Vec<u8>),
    Link(String),
    Pipe,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub what: What,
    pub mode: u32,
    pub ids: (u32, u32),
    pub mtime: i64,
    /// Is the content on the disk, or only in the server's memory?
    pub safe: bool,
}
pub type World = BTreeMap<String, Thing>;
/// "/d/" a folder, "/f=content" a file, "/l>/f" a link, "/p|" a pipe; at the end "@640" the permissions, "#33" the owner.
pub fn world(l: &[&str]) -> World {
    let mut w = World::new();
    for (i, t) in l.iter().enumerate() {
        let (t, owner) = t.split_once('#').map_or((*t, 1000), |x| (x.0, x.1.parse().unwrap()));
        let (t, mode) = t.split_once('@').map_or((t, None), |x| (x.0, Some(u32::from_str_radix(x.1, 8).unwrap())));
        let (path, what) = if let Some(x) = t.split_once('=') {
            (x.0, What::File(x.1.into()))
        } else if let Some(x) = t.split_once('>') {
            (x.0, What::Link(x.1.into()))
        } else if let Some(x) = t.strip_suffix('|') {
            (x, What::Pipe)
        } else {
            (if t == "/" { t } else { t.trim_end_matches('/') }, What::Folder)
        };
        let mode = mode.unwrap_or(if what == What::Folder { 0o755 } else { 0o644 });
        w.insert(path.into(), Thing { what, mode, ids: (owner, owner), mtime: 1000 + i as i64, safe: true });
    }
    w
}
/// A path with its content, for comparing.
pub fn files(w: &World) -> Vec<(String, String)> {
    let one = |(p, t): (&String, &Thing)| match &t.what {
        What::File(b) => Some((p.clone(), String::from_utf8_lossy(b).into_owned())),
        _ => None,
    };
    w.iter().filter_map(one).collect()
}

/// How something can go wrong at one operation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// The server refuses.
    Error,
    /// It is done, but the answer never arrives.
    Mute,
    /// The line drops, before or after.
    Lost,
    LostAfter,
    /// Plancia or the PC stops, before or after.
    Crash,
    CrashAfter,
    /// The user stops.
    Stop,
    /// The server loses its power, and with it everything that isn't on its disk.
    PowerCut,
    /// The answer doesn't arrive, and the server does it only later, when somebody has already looked. Only where every
    /// connection has a process of its own, as with FTP.
    Late,
    /// The same, and meanwhile Plancia or the PC stops and is there again.
    Hangs,
}
pub const WAYS: [Way; 9] = {
    use Way::*;
    [Error, Mute, Lost, LostAfter, Crash, CrashAfter, Stop, Hangs, PowerCut]
};

/// What this server knows.
#[derive(Clone, Copy, Debug)]
pub struct Can {
    /// Rename over a file.
    pub replace: bool,
    pub settle: bool,
    pub twin: bool,
    /// We are root there.
    pub root: bool,
    /// Renaming replaces what is there without a word.
    pub rude: bool,
    /// The second disk knows neither owners nor permissions, and doesn't say so.
    pub plain: bool,
    /// Files can get a temporary name. Not on an FTP server that can't rename.
    pub drafts: bool,
    /// Like S3: a rename is a copy and then a removal.
    pub whole: bool,
    /// "Logs" and "logs" are the same name.
    pub folds: bool,
    /// Somebody has every folder open, and then Windows doesn't open it a second time to have its names written.
    pub watched: bool,
    /// In place of a file on another disk it copies, and doesn't wait for the disk.
    pub windows: bool,
    /// proftpd: to another disk it always copies by itself, and doesn't wait either.
    pub copies: bool,
}
pub const ALL: Can = Can {
    replace: true,
    settle: true,
    twin: true,
    root: true,
    rude: false,
    plain: false,
    drafts: true,
    whole: false,
    folds: false,
    watched: false,
    windows: false,
    copies: false,
};

type Other = (usize, fn(&mut World));
pub struct Fake {
    pub w: Mutex<World>,
    pub can: Can,
    /// What is below this path is on another disk.
    disk: &'static str,
    /// What the user wants, for `every_stop`.
    pub wish: Mutex<Option<Wish>>,
    /// Capitals make no difference only below this path.
    pub folds_in: Mutex<&'static str>,
    /// The states a power cut can bring back: names reach the disk in order, but nobody knows how far.
    past: Mutex<Vec<World>>,
    /// The same for each disk on its own: what one of them has written says nothing about the other.
    each: Mutex<[Vec<World>; 2]>,
    count: AtomicUsize,
    fault: Mutex<Option<(usize, Way)>>,
    /// What somebody else does on the server just before that operation.
    others: Mutex<Option<Other>>,
    changed: AtomicBool,
    dead: AtomicBool,
    /// Not 0: several operations at once mix, differently for each number.
    pub mix: AtomicUsize,
    /// What it still has to do.
    late: Mutex<Vec<(String, Option<Thing>)>>,
    owed: AtomicUsize,
    /// Its second disk isn't there: another one shows in its place.
    pub elsewhere: AtomicBool,
    /// Where the session leads.
    pub place: Mutex<String>,
    pub stop: CancellationToken,
    crashed: Notify,
}
impl Fake {
    pub fn new(w: World, can: Can) -> Arc<Self> {
        Arc::new(Self {
            w: Mutex::new(w),
            can,
            disk: "/b",
            wish: Mutex::default(),
            folds_in: Mutex::new("/"),
            past: Mutex::default(),
            each: Mutex::default(),
            count: AtomicUsize::new(0),
            fault: Mutex::default(),
            others: Mutex::default(),
            changed: false.into(),
            dead: false.into(),
            mix: AtomicUsize::new(0),
            late: Mutex::default(),
            owed: AtomicUsize::new(0),
            elsewhere: false.into(),
            place: Mutex::default(),
            stop: CancellationToken::new(),
            crashed: Notify::new(),
        })
    }
    pub fn break_at(&self, n: usize, way: Way) {
        *self.fault.lock().unwrap() = Some((n, way))
    }
    pub fn meanwhile(&self, n: usize, what: fn(&mut World)) {
        *self.others.lock().unwrap() = Some((n, what))
    }
    /// Did somebody else really change something?
    pub fn wrote(&self) -> bool {
        self.changed.load(SeqCst)
    }
    pub async fn crash(&self) {
        self.crashed.notified().await
    }
    /// The server is there again. What it still has to do isn't done yet.
    pub fn revive(&self) {
        self.dead.store(false, SeqCst);
        *self.fault.lock().unwrap() = None
    }
    /// The same, and all is done. Returns how many operations there were.
    pub fn repair(&self) -> usize {
        self.revive();
        let (late, mut w) = (std::mem::take(&mut *self.late.lock().unwrap()), self.w.lock().unwrap());
        // What was to be moved or removed may have gone meanwhile: then the answer is a no that nobody hears.
        if late.iter().find(|l| l.1.is_none()).is_none_or(|l| w.contains_key(&l.0)) {
            for (path, t) in late {
                match t {
                    Some(t) if w.contains_key(up(&path)) => drop(w.insert(path, t)),
                    Some(_) => {}
                    None => drop(w.remove(&path)),
                }
            }
        }
        drop(w);
        self.steps()
    }
    pub fn world(&self) -> World {
        self.w.lock().unwrap().clone()
    }
    pub fn set(&self, w: World) {
        *self.w.lock().unwrap() = w;
        self.past.lock().unwrap().clear()
    }
    /// What a power cut could still bring back.
    pub fn past(&self) -> Vec<World> {
        self.past.lock().unwrap().clone()
    }
    fn part(&self, w: &World, second: bool) -> World {
        w.iter().filter(|x| self.on(x.0) == second).map(|x| (x.0.clone(), x.1.clone())).collect()
    }
    /// Every state in which the two disks can be after a power cut, each as far as it had got.
    pub fn both(&self) -> Vec<World> {
        let mut l = self.each.lock().unwrap().clone();
        l[0].push(self.part(&self.world(), false));
        l[1].push(self.part(&self.world(), true));
        let mut out = vec![];
        for a in &l[0] {
            for b in &l[1] {
                let mut w = a.clone();
                w.extend(b.clone());
                forget(&mut w);
                out.push(w)
            }
        }
        out
    }
    pub fn steps(&self) -> usize {
        self.count.load(SeqCst)
    }
    fn on(&self, path: &str) -> bool {
        path == self.disk || path.starts_with(&format!("{}/", self.disk))
    }
    /// Every operation passes from here. `half`: what is left if it stops in the middle.
    async fn op<T>(
        &self,
        act: impl FnOnce(&mut World) -> Result<T, Stuck>,
        half: impl FnOnce(&mut World),
    ) -> Result<T, Stuck> {
        let mix = self.mix.load(SeqCst);
        if mix > 0 {
            let k = (self.steps() + 1).wrapping_mul(2654435761).wrapping_mul(mix * 2 + 1) >> 13;
            for _ in 0..k % 5 {
                tokio::task::yield_now().await
            }
        }
        let gone = || Err(Stuck::Unknown("caduta".into()));
        if self.dead.load(SeqCst) {
            return gone();
        }
        let n = self.count.fetch_add(1, SeqCst) + 1;
        if let Some((_, what)) = self.others.lock().unwrap().filter(|o| o.0 == n) {
            let mut w = self.w.lock().unwrap();
            let was = w.clone();
            what(&mut w);
            self.changed.store(*w != was, SeqCst)
        }
        let way = self.fault.lock().unwrap().filter(|f| f.0 == n).map(|f| f.1);
        let run = |f: &mut dyn FnMut(&mut World)| {
            let mut w = self.w.lock().unwrap();
            let was = w.clone();
            f(&mut w);
            for second in [false, true] {
                let old = self.part(&was, second);
                if old != self.part(&w, second) {
                    self.each.lock().unwrap()[usize::from(second)].push(old)
                }
            }
            if *w != was {
                self.past.lock().unwrap().push(was)
            }
        };
        if let Some(Way::Late | Way::Hangs) = way {
            let was = self.world();
            let mut then = was.clone();
            // The content isn't on its way any more by then: a file is only opened, and with that emptied or halved.
            half(&mut then);
            if then == was {
                let _ = act(&mut then);
            }
            let gone = was.keys().filter(|p| !then.contains_key(*p)).map(|p| (p.clone(), None)).collect::<Vec<_>>();
            let new = then.into_iter().filter(|(p, t)| was.get(p) != Some(t)).map(|(p, t)| (p, Some(t)));
            self.late.lock().unwrap().extend(gone.into_iter().chain(new));
            if way == Some(Way::Hangs) {
                self.crashed.notify_one();
                return std::future::pending().await;
            }
            self.owed.fetch_add(1, SeqCst);
            return Err(Stuck::Unknown("tempo scaduto".into()));
        }
        let (mut act, mut half, mut done) = (Some(act), Some(half), None);
        match way {
            None | Some(Way::Stop | Way::Mute | Way::LostAfter | Way::CrashAfter) => {
                run(&mut |w| done = Some(act.take().unwrap()(w)))
            }
            _ => run(&mut |w| half.take().unwrap()(w)),
        }
        match way {
            None => done.unwrap(),
            Some(Way::Stop) => {
                self.stop.cancel();
                done.unwrap()
            }
            Some(Way::Error) => Err(Stuck::Refused { why: "errore".into(), disk: true }),
            Some(Way::Mute) => Err(Stuck::Unknown("tempo scaduto".into())),
            Some(Way::Lost | Way::LostAfter | Way::PowerCut) => {
                self.dead.store(true, SeqCst);
                gone()
            }
            Some(Way::Crash | Way::CrashAfter) => {
                self.crashed.notify_one();
                std::future::pending().await
            }
            Some(Way::Late | Way::Hangs) => unreachable!(),
        }
    }
    async fn look<T>(&self, f: impl FnOnce(&World) -> E<T>) -> E<T> {
        Ok(self.op(|w| Ok(f(w)?), |_| {}).await?)
    }
    /// What is on the disk now stays. On the other one only if they are written together.
    fn commit(&self, path: &str) {
        self.past.lock().unwrap().clear();
        self.each.lock().unwrap()[usize::from(self.on(path))].clear()
    }
}
/// What wasn't on the disk yet is empty after a power cut.
fn forget(w: &mut World) {
    for t in w.values_mut().filter(|t| !t.safe && matches!(t.what, What::File(_))) {
        t.what = What::File(vec![])
    }
}
/// Follows the links on the way, and with `last` also the one at the end.
fn real(w: &World, path: &str, last: bool) -> String {
    let mut at = String::new();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    for (i, p) in parts.iter().enumerate() {
        at = join(&at, p);
        for _ in 0..9 {
            match w.get(&at) {
                Some(Thing { what: What::Link(to), .. }) if last || i + 1 < parts.len() => at = to.clone(),
                _ => break,
            }
        }
    }
    if at.is_empty() { "/".into() } else { at }
}
fn entry(name: &str, t: &Thing) -> Entry {
    Entry {
        name: name.into(),
        dir: t.what == What::Folder,
        link: matches!(t.what, What::Link(_)),
        size: if let What::File(b) = &t.what { b.len() as u64 } else { 0 },
        mtime: t.mtime,
        mode: t.mode,
        ids: Some(t.ids),
        special: t.what == What::Pipe,
        ..Entry::default()
    }
}
/// Where something new can be made.
fn free(w: &World, path: &str) -> E<String> {
    let path = join(&real(w, up(path), true), base(path));
    match w.get(up(&path)) {
        Some(t) if t.what != What::Folder => Err(missing()),
        None => Err(missing()),
        _ if w.contains_key(&path) => Err(exists()),
        _ => Ok(path),
    }
}
fn below(w: &World, d: &str) -> Vec<String> {
    w.keys().filter(|k| crate::transfer::inside(k, d)).cloned().collect()
}
const NEW: Thing = Thing { what: What::Folder, mode: 0o755, ids: (0, 0), mtime: 5, safe: true };

#[async_trait]
impl Remote for Fake {
    async fn home(&self) -> E<String> {
        if self.dead.load(SeqCst) { Err("caduta".into()) } else { Ok("/".into()) }
    }
    fn server(&self) -> String {
        self.place.lock().unwrap().clone()
    }
    async fn list(&self, dir: &str) -> E<Vec<Entry>> {
        let dir = &self.called(dir);
        self.look(|w| {
            let d = real(w, dir, true);
            if w.get(&d).is_none_or(|t| t.what != What::Folder) {
                return Err(missing());
            }
            let one = |(p, t): (&String, &Thing)| match (&t.what, w.get(&real(w, p, true))) {
                (What::Link(_), Some(to)) => Entry { link: true, ..entry(base(p), to) },
                (What::Link(_), None) => Entry { special: true, ..entry(base(p), t) },
                _ => entry(base(p), t),
            };
            Ok(w.iter().filter(|(p, _)| *p != "/" && up(p) == d).map(one).collect())
        })
        .await
    }
    async fn stat(&self, f: &str) -> E<Option<Entry>> {
        let f = &self.called(f);
        self.look(|w| Ok(w.get(&real(w, f, true)).or(w.get(f)).map(|t| entry(base(f), t)))).await
    }
    async fn lstat(&self, f: &str) -> E<Option<Entry>> {
        let f = &self.called(f);
        self.look(|w| Ok(w.get(&real(w, f, false)).map(|t| entry(base(f), t)))).await
    }
    async fn resolve(&self, f: &str) -> Option<String> {
        self.look(|w| Ok(real(w, f, true))).await.ok()
    }
    async fn get(&self, f: &str, _: Option<&Entry>, to: Dst<'_>) -> E<()> {
        let b = self
            .look(|w| match w.get(&real(w, f, true)).map(|t| &t.what) {
                Some(What::File(b)) => Ok(b.clone()),
                Some(What::Pipe) => panic!("{f} è una pipe: qui un server vero si blocca"),
                _ => Err(missing()),
            })
            .await?;
        // The line can also drop in the middle.
        for half in b.chunks(b.len().div_ceil(2).max(1)) {
            to.write_all(half).await.map_err(|e| e.to_string())?;
            self.look(|_| Ok(())).await?
        }
        Ok(())
    }
    async fn put(&self, f: &str, from: Src<'_>, _: u64, fresh: bool, mode: Option<u32>) -> E<()> {
        let f = &self.called(f);
        let mut b = vec![];
        let read = from.read_to_end(&mut b).await;
        let write = |w: &mut World, b: &[u8], safe: bool| -> E<()> {
            let at = if w.contains_key(&real(w, f, false)) && !fresh { real(w, f, true) } else { free(w, f)? };
            let new = Thing { what: What::Pipe, mode: mode.unwrap_or(0o644), ids: self.me(), ..NEW };
            let t = w.entry(at).or_insert(new);
            t.what = What::File(b.into());
            t.safe = safe;
            Ok(())
        };
        let half = |w: &mut World| drop(write(w, &b[..b.len() / 2], false));
        if let Err(e) = read {
            self.op(|w| Ok(write(w, &b, false)?), half).await?;
            return Err(e.to_string());
        }
        self.op(|w| Ok(write(w, &b, self.can.settle)?), half).await?;
        // At the end SFTP waits for the server's disk.
        if self.can.settle {
            self.commit(f)
        }
        Ok(())
    }
    async fn put_over(&self, f: &str, from: Src<'_>, size: u64, old: Option<&Entry>) -> E<()> {
        if !self.can.whole {
            return self.put(f, from, size, false, None).await;
        }
        let mut b = vec![];
        from.read_to_end(&mut b).await.map_err(|e| e.to_string())?;
        let write = |w: &mut World| {
            self.expected(w, f, old)?;
            w.insert(f.into(), Thing { what: What::File(b.clone()), mode: 0o644, ids: self.me(), ..NEW });
            Ok(())
        };
        Ok(self.op(write, |_| {}).await?)
    }
    async fn mkdir(&self, d: &str) -> E<()> {
        let d = &self.called(d);
        let make = |w: &mut World| {
            let d = free(w, d)?;
            w.insert(d, Thing { ids: self.me(), ..NEW });
            Ok(())
        };
        Ok(self.op(make, |_| {}).await?)
    }
    async fn rename(&self, a: &str, b: &str) -> Result<(), Stuck> {
        let (a, b) = (&self.called(a), &self.called(b));
        if self.can.whole {
            let copy = |w: &mut World| {
                let t = w.get(a).cloned().ok_or_else(missing)?;
                w.insert(b.into(), t);
                Ok(())
            };
            self.op(copy, |_| {}).await?;
            return self.remove(a, false).await.map_err(Stuck::Unknown);
        }
        let go = |w: &mut World| {
            let b = if self.can.rude { b.to_string() } else { free(w, b)? };
            self.carry(w, a, &b)
        };
        self.op(go, |_| {}).await
    }
    async fn replace(&self, a: &str, b: &str) -> Result<bool, Stuck> {
        let (a, b) = (&self.called(a), &self.called(b));
        if !self.can.replace {
            return Ok(false);
        }
        let go = |w: &mut World| {
            let b = join(&real(w, up(b), true), base(b));
            // The same file under two names: the server says that it is done, and does nothing.
            if real(w, a, false) == b {
                return Ok(true);
            }
            if w.get(&b).is_some_and(|t| t.what == What::Folder) {
                return Err(exists().into());
            }
            if self.can.windows && self.on(a) != self.on(&b) {
                let t = w.remove(&real(w, a, false)).ok_or_else(missing)?;
                w.insert(b, Thing { safe: false, ..t });
                return Ok(true);
            }
            self.carry(w, a, &b).map(|()| true)
        };
        self.op(go, |_| {}).await
    }
    async fn remove(&self, f: &str, dir: bool) -> E<()> {
        let f = &self.called(f);
        let go = |w: &mut World| {
            let f = real(w, f, false);
            let t = w.get(&f).ok_or_else(missing)?;
            if (t.what == What::Folder) != dir {
                return Err("tipo sbagliato".to_string().into());
            }
            if below(w, &f).len() > 1 {
                return Err("non è vuota".to_string().into());
            }
            w.remove(&f);
            Ok(())
        };
        Ok(self.op(go, |_| {}).await?)
    }
    async fn aside(&self, tmp: &str, old: Option<&Entry>, private: bool) -> E<bool> {
        let tmp = &self.called(tmp);
        if old.is_some_and(|o| o.link || o.mode & 0o222 == 0) {
            return Ok(false);
        }
        let mode = if private || old.is_some() { 0o600 } else { 0o644 };
        let make = |w: &mut World| {
            let at = free(w, tmp)?;
            w.insert(at, Thing { what: What::File(vec![]), mode, ids: self.me(), ..NEW });
            Ok(())
        };
        self.op(make, |_| {}).await?;
        if let Some(ids) = old.and_then(|o| o.ids).filter(|i| *i != self.me()) {
            if !self.can.root {
                self.remove(tmp, false).await?;
                return Ok(false);
            }
            self.dress(tmp, &Look { ids: Some(ids), ..Look::default() }).await?
        }
        Ok(true)
    }
    async fn dress(&self, f: &str, look: &Look) -> E<()> {
        let f = &self.called(f);
        let go = |w: &mut World| {
            let f = real(w, f, true);
            let plain = self.can.plain && self.on(&f);
            let t = w.get_mut(&f).ok_or_else(missing)?;
            if plain {
                return Ok(());
            }
            if let Some(ids) = look.ids.filter(|i| *i != t.ids) {
                if !self.can.root {
                    return Err("permesso negato".to_string().into());
                }
                t.ids = ids
            }
            t.mode = look.mode.unwrap_or(t.mode);
            t.mtime = look.mtime.unwrap_or(t.mtime);
            Ok(())
        };
        Ok(self.op(go, |_| {}).await?)
    }
    async fn settles(&self) -> bool {
        self.can.settle
    }
    async fn settle(&self, f: &str) -> E<()> {
        let f = &self.called(f);
        if !self.can.settle {
            return Err("fsync?".into());
        }
        let go = |w: &mut World| {
            let t = w.get_mut(&real(w, f, true)).ok_or_else(missing)?;
            if self.can.watched && t.what == What::Folder {
                return Err("Failure".to_string().into());
            }
            t.safe = true;
            Ok(())
        };
        self.op(go, |_| {}).await?;
        self.commit(f);
        Ok(())
    }
    async fn trades(&self) -> bool {
        self.can.replace
    }
    async fn windows(&self, dir: &str) -> E<bool> {
        Ok(self.can.windows || self.lstat(&join(dir, ".\\.")).await.is_ok_and(|e| e.is_some()))
    }
    async fn drafts(&self, _: &str) -> E<bool> {
        Ok(self.can.drafts)
    }
    fn whole(&self) -> bool {
        self.can.whole
    }
    fn owed(&self) -> usize {
        self.owed.load(SeqCst)
    }
    async fn twin(
        &self,
        from: &str,
        _: &Entry,
        to: &str,
        old: Option<&Entry>,
        done: &(dyn Fn(u64) + Send + Sync),
    ) -> E<bool> {
        if !self.can.twin {
            return Ok(false);
        }
        let to = &self.called(to);
        if self.can.whole {
            let copy = |w: &mut World| {
                self.expected(w, to, old)?;
                let t = w.get(from).cloned().ok_or_else(missing)?;
                let n = if let What::File(b) = &t.what { b.len() } else { 0 };
                w.insert(to.into(), t);
                Ok(n as u64)
            };
            done(self.op(copy, |_| {}).await?);
            return Ok(true);
        }
        let write = |w: &mut World, half: bool| -> E<u64> {
            let Some(What::File(b)) = w.get(&real(w, from, true)).map(|t| t.what.clone()) else {
                return Err(missing());
            };
            let n = if half { b.len() / 2 } else { b.len() };
            let t = w.get_mut(to).ok_or_else(missing)?;
            t.what = What::File(b[..n].into());
            t.safe = !half && self.can.settle;
            Ok(n as u64)
        };
        let n = self.op(|w| Ok(write(w, false)?), |w| drop(write(w, true))).await?;
        if self.can.settle {
            self.commit(to)
        }
        done(n);
        Ok(true)
    }
    async fn disk(&self, dir: &str) -> Option<Disk> {
        Some([(self.on(dir) && !self.elsewhere.load(SeqCst)).into(); 5])
    }
}
impl Fake {
    /// The name as it is there, if capitals make no difference.
    fn called(&self, path: &str) -> String {
        if !self.can.folds {
            return path.into();
        }
        let w = self.w.lock().unwrap();
        let mut at = String::new();
        for p in path.split('/').filter(|p| !p.is_empty()) {
            let next = join(&at, p);
            let here = crate::transfer::inside(&next, *self.folds_in.lock().unwrap());
            let same = |k: &&String| **k == next || here && k.to_lowercase() == next.to_lowercase();
            at = w.keys().find(same).cloned().unwrap_or(next)
        }
        if at.is_empty() { "/".into() } else { at }
    }
    /// Is there what the condition says?
    fn expected(&self, w: &World, f: &str, old: Option<&Entry>) -> E<()> {
        match (w.get(f).map(|t| entry(base(f), t)), old) {
            (None, None) => Ok(()),
            (Some(now), Some(old)) if old.still(&now) => Ok(()),
            (_, None) => Err(exists()),
            _ => Err(changed()),
        }
    }
    fn me(&self) -> (u32, u32) {
        if self.can.root { (0, 0) } else { (1000, 1000) }
    }
    fn carry(&self, w: &mut World, a: &str, b: &str) -> Result<(), Stuck> {
        let a = real(w, a, false);
        if !w.contains_key(&a) {
            return Err(missing().into());
        }
        if self.on(&a) != self.on(b) {
            if self.can.copies && w[&a].what != What::Folder {
                let t = w.remove(&a).unwrap();
                w.insert(b.into(), Thing { safe: false, ..t });
                return Ok(());
            }
            return Err(Stuck::Refused { why: "Failure".into(), disk: true });
        }
        for k in below(w, &a) {
            let t = w.remove(&k).unwrap();
            w.insert(format!("{b}{}", &k[a.len()..]), t);
        }
        Ok(())
    }
}

/// What a test wants to become of a name that is taken.
pub type Wish = fn(&Clash) -> Want;
/// Says yes to every question and remembers them. Without a wish, what arrives takes the place of everything it can.
#[derive(Default)]
pub struct Yes(pub Mutex<Vec<String>>, pub Option<Wish>);
#[async_trait]
impl Front for Yes {
    async fn ask(&self, q: Question) -> E<bool> {
        self.0.lock().unwrap().push(format!("{}|{}", q.title, q.text));
        Ok(true)
    }
    async fn choose(&self, _: &str, l: &[Clash]) -> E<Option<Vec<Want>>> {
        let names: Vec<&str> = l.iter().map(|c| &*c.path).collect();
        self.0.lock().unwrap().push(format!("{}|{}", if l[0].dir { "cartelle" } else { "file" }, names.join("\n")));
        let wish = self.1.unwrap_or(|c| if c.no.is_none() { Want::Replace } else { Want::Skip });
        Ok(Some(l.iter().map(wish).collect()))
    }
    fn show(&self, _: Progress<'_>) {}
}
pub fn key() -> Option<Unlocked> {
    Some(Unlocked::from_raw(&[7; 32], Kdf { name: "scrypt".into(), n: 65536, r: 8, p: 1, salt: "AAAA".into() }))
}
/// A folder of its own, gone at the end.
pub struct Dir(pub PathBuf);
impl Dir {
    pub fn new() -> Self {
        let fast = Path::new("/dev/shm");
        let base = if fast.is_dir() { fast.into() } else { std::env::temp_dir() };
        let d = base.join(format!("plancia-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&d).unwrap();
        Self(d)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The next opening of the session, and what the user is told then. A little later Plancia looks once more.
pub async fn opened(pending: &Arc<Pending>, r: &dyn Remote) -> String {
    let told = looked(pending, r).await;
    pending.later();
    [told, looked(pending, r).await].concat()
}
/// Only the first look.
pub async fn looked(pending: &Arc<Pending>, r: &dyn Remote) -> String {
    let told = Mutex::new(vec![]);
    pending.clean_there(r, &key().unwrap(), "s", |_| true, |m| told.lock().unwrap().push(m)).await;
    told.into_inner().unwrap().join("\n")
}
/// What it returns is what the user is told.
pub trait Work: for<'a> Fn(&'a Job<'a>, &'a Books<'a>, &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {}
impl<T: for<'a> Fn(&'a Job<'a>, &'a Books<'a>, &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>>> Work for T {}
/// So that the compiler knows what the arguments of a closure are.
pub fn work<T: for<'a> Fn(&'a Job<'a>, &'a Books<'a>, &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>>>(f: T) -> T {
    f
}
/// Runs `work` once without disturbing it.
pub async fn once(fake: &Arc<Fake>, front: &Yes, work: impl Work) -> E<String> {
    let dir = Dir::new();
    let pending = Pending::new(&dir.0);
    let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
    let r: Arc<dyn Remote> = fake.clone();
    let done = work(&Job { front, stop: fake.stop.clone() }, &books, &r).await;
    // Where the server promises nothing the editor's text stays here for a while. And where its folders can't be settled
    // somebody has to look once more, without a word.
    let read = || std::fs::read_to_string(dir.0.join("in-corso.json")).unwrap_or_default();
    let left = read();
    if fake.can.watched && (left.contains("\"done\"") || left.contains("\"quiet\":true")) {
        let now = fake.world();
        assert_eq!((opened(&pending, &**fake).await, read(), fake.world()), (String::new(), String::new(), now));
        return done;
    }
    assert!(left.is_empty() || !fake.can.settle && left.contains("\"saved\""), "l'annotazione è rimasta: {left}");
    done
}
/// Stops `work` at every operation in every way, lets the clean-up run as at the next start, and has `check` look at the
/// result: what was there before, what is there now, what the user was told. Returns the first thing that is wrong.
pub async fn every_stop(
    make: impl Fn() -> Arc<Fake>,
    ways: &[Way],
    work: impl Work,
    check: impl Fn(&World, &World, &str) -> E<()>,
) -> E<usize> {
    let mut runs = 0;
    for way in ways {
        for n in 1.. {
            let (fake, dir) = (make(), Dir::new());
            let front = Yes(Mutex::default(), *fake.wish.lock().unwrap());
            let before = fake.world();
            fake.break_at(n, *way);
            let mut pending = Pending::new(&dir.0);
            let mut told = String::new();
            {
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let r: Arc<dyn Remote> = fake.clone();
                let job = Job { front: &front, stop: fake.stop.clone() };
                tokio::select! {
                    r = work(&job, &books, &r) => told += &format!("{r:?}\n"),
                    () = fake.crash() => {}
                }
            }
            let over = fake.steps() < n;
            if *way == Way::Hangs {
                fake.revive();
                drop(pending);
                pending = Pending::new(&dir.0);
                told += &looked(&pending, &*fake).await
            }
            let notes = dir.0.join("in-corso.json");
            let bad =
                |e: String, w: &World| Err(format!("{way:?} a {n}: {e}\n{told}\n{:#?}\n{:?}", files(w), w.keys()));
            // An error or a stop leaves nothing at once, unless it is written down for later.
            if matches!(way, Way::Error | Way::Stop)
                && !notes.exists()
                && let Some(p) = fake.world().keys().find(|k| litter(k) && !told.contains(k.as_str()))
            {
                return bad(format!("è rimasto {p}"), &fake.world());
            }
            fake.repair();
            let mut ends = vec![fake.world()];
            if *way == Way::PowerCut {
                ends.extend(fake.past.lock().unwrap().iter().cloned());
                ends.iter_mut().for_each(forget)
            }
            let here = || std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().path());
            let written: Vec<_> = here().map(|f| (f.clone(), std::fs::read(f).unwrap())).collect();
            for w in ends {
                *fake.w.lock().unwrap() = w;
                // The next start: only the disk remembers.
                drop(pending);
                written.iter().for_each(|(f, b)| std::fs::write(f, b).unwrap());
                pending = Pending::new(&dir.0);
                pending.clean_here();
                pending.news();
                let news = opened(&pending, &*fake).await;
                let now = fake.world();
                if here().next().is_some() {
                    return bad("l'annotazione è rimasta".into(), &now);
                }
                if let Err(e) = check(&before, &now, &format!("{told}{news}")) {
                    return bad(format!("{e}\n{news}"), &now);
                }
            }
            runs += 1;
            if over {
                break;
            }
        }
    }
    Ok(runs)
}
pub fn litter(path: &str) -> bool {
    path.split('/').any(|n| n.ends_with(PARTIAL) || n.ends_with(BEFORE) || n.contains(".bak-"))
}
/// What must hold however an operation ends. `replaced`: files the user has agreed to replace, with the new content.
pub fn sound(before: &World, now: &World, told: &str, replaced: &[(&str, &str)]) -> E<()> {
    let (was, is) = (files(before), files(now));
    for (path, text) in &was {
        let new = replaced.iter().find(|r| r.0 == path).is_some_and(|r| is.contains(&(path.clone(), r.1.into())));
        if !new && !is.iter().any(|f| f.1 == *text) {
            return Err(format!("perso: {path}"));
        }
    }
    for (path, text) in &is {
        let whole = was.iter().any(|f| f.1 == *text) || replaced.iter().any(|r| r.1 == text);
        if !whole && !told.contains(path) {
            return Err(format!("incompleto: {path} ({text:?})"));
        }
    }
    for p in now.keys().filter(|p| litter(p)) {
        if !told.contains(p.as_str()) {
            return Err(format!("è rimasto {p}"));
        }
    }
    // A new folder without a file in it is a leftover too, unless the original was empty.
    let empty = |w: &World, d: &str| !below(w, d).iter().any(|k| w[k].what != What::Folder);
    for (p, _) in now.iter().filter(|(p, t)| t.what == What::Folder && !before.contains_key(*p)) {
        let copy_of_empty =
            before.iter().any(|(q, t)| t.what == What::Folder && base(q) == base(p) && empty(before, q));
        // Whether one is ours can't always be seen: then the user must know of it, or of the last one in it.
        let known = || below(now, p).iter().any(|q| told.contains(&format!("La cartella {q} sul server è vuota")));
        if empty(now, p) && !copy_of_empty && !known() {
            return Err(format!("cartella vuota: {p}"));
        }
    }
    Ok(())
}
