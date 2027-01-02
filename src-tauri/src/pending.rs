//! What is under way with the files, written down before it starts. If Plancia, the PC or the line stops in the middle,
//! the next start puts this PC in order and the next opening of the session its server: nothing temporary stays behind,
//! and whoever has something left to do is told.
//!
//! One entry per operation. Every temporary name ends with the entry's number, so the clean-up touches only what this
//! operation made. An entry goes only when its work is done and what it has found has been told: in doubt it stays, a few
//! hundred bytes in Plancia's own folder. After an interruption the server is looked at twice, because what it was doing
//! may still hang and appear later.
use crate::{
    files::{Disk, Entry, Remote, bytes, denied, incomplete, join, list, missing, partial, sweep, too_big, up},
    store::write_atomic,
    tr,
    transfer::inside,
    vault::{self, Kdf, Unlocked},
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

type E<T> = Result<T, String>;
/// A file or folder that isn't complete yet.
pub const PARTIAL: &str = ".parziale";
/// The file from before, moved aside while the new one takes its place. Only copies and uploads do that, whose content
/// still exists elsewhere.
pub const BEFORE: &str = ".prima";
/// A server that hasn't answered may still do what it was told, and one that can't promise it may still have what it was
/// given only in its memory. After this time neither is likely any more.
const OVER: Duration = Duration::from_secs(600);
/// The list of what is under way, in the app's folder.
pub const LIST: &str = "in-corso.json";

/// How far an operation is: it decides what the clean-up may do.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// The originals are all still there: what is temporary can go.
    Copy,
    /// A file on the server is being rewritten in place.
    InPlace,
    /// It has ended well and everything is on the server's disk, except perhaps that the last temporary file is gone.
    Done,
    /// The clean-up has found an earlier file that is up to the user: from now on it isn't removed, whatever it finds.
    Keep,
    /// The copy is complete and the originals are being removed: nothing may be removed any more.
    Delete,
    /// The editor is rewriting a file; the earlier content is in a copy.
    Edit,
    /// The editor has finished, but the server doesn't say whether the file is on its disk. `n` is the time of the file.
    Saved,
    /// Only the file that shows us a folder in Explorer: nothing has been downloaded there yet. `n` is 1 as soon as the
    /// first folder is the one it is in.
    Marker,
}

/// Where on a server an operation works. The names of servers and files are nobody's business: on disk this part is
/// encrypted with the key of the vault, once, at the beginning. So locking Plancia halfway changes nothing.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Place {
    pub session: String,
    /// Where the session led then, as `Remote::server` says it. If that has changed, the same paths belong to others.
    pub server: String,
    /// Goes into the digests of what the user has been told: otherwise one could try out which names give them.
    pub salt: String,
    /// The folders where temporary names can appear.
    pub folders: Vec<String>,
    /// The disk each of them is on: after a restart of the server it may not be there yet.
    pub disks: Vec<Option<Disk>>,
    /// The files being written. `n` of the entry points to one of them.
    pub files: Vec<String>,
    /// The folders that aren't there yet, from above: whoever rewrites in place makes them under their final names.
    pub fresh: Vec<String>,
    /// Source and target, when something is moved.
    pub pair: Option<(String, String)>,
    /// The disk the source is on.
    pub origin: Option<Disk>,
    /// The editor: what the file contained before, as digests. The first one right before this save, the others before the
    /// saves of the last minutes.
    pub was: Vec<String>,
    /// The editor: what it must contain now.
    pub now: String,
    /// The editor: the user wants the copy of the earlier content to stay.
    pub keep: bool,
    /// The editor: for a server that can't promise that anything is on its disk the earlier content stays here, in a file of
    /// its own, because the list is written again at every step. This is the key of that file, so a new password doesn't
    /// concern it.
    pub text: Option<String>,
    /// The server writes its names in Latin-1.
    pub latin: bool,
}
pub fn digest(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Row {
    id: String,
    step: Step,
    #[serde(default)]
    n: usize,
    /// Since when this is a leftover: a clean-up has found it, or its operation has ended without an answer. 0: not yet.
    #[serde(default)]
    since: i64,
    /// Folders on this PC where temporary names can appear.
    #[serde(default)]
    local: Vec<PathBuf>,
    /// A `Place`, encrypted.
    #[serde(default)]
    place: Option<String>,
    /// The key of `place`, if it has one of its own: this one is encrypted with the key of the vault.
    #[serde(default)]
    key: Option<String>,
    /// While the password changes: the same as `key` or `place`, for the new password.
    #[serde(default)]
    next: Option<String>,
    /// Uploads in parts: which of the files, and the number the server has given. It says nothing about either.
    #[serde(default)]
    parts: Vec<(usize, String)>,
    /// Files written in their place of which nobody knows what has become. The folders in `Place::fresh` may be there
    /// without them.
    #[serde(default)]
    unsure: Vec<usize>,
    /// Which of the folders in `Place::fresh` this operation has made and not removed again: only these are its own.
    #[serde(default)]
    made: Vec<usize>,
    /// What the user has been told, as digests: no notice comes twice.
    #[serde(default)]
    said: Vec<String>,
    /// He has been told that an earlier file is still there under the name it was moved to. So it stays.
    #[serde(default)]
    keeps: bool,
    /// Of the folders in `Place::folders`, those that somebody has to look at again. None: all of them.
    #[serde(default)]
    open: Vec<usize>,
    /// A move that has ended well, or of which everything has been said.
    #[serde(default)]
    quiet: bool,
}
impl Row {
    /// What is encrypted with the key of the vault.
    fn locked(&mut self) -> Option<&mut String> {
        self.key.as_mut().or(self.place.as_mut())
    }
    fn read(&self, key: &Unlocked) -> Option<Place> {
        let open = |t: &str, key: &Unlocked| vault::unseal(&vault::parse(t).ok()?, key).ok()?.pop();
        let place = self.place.as_deref()?;
        let v = match &self.key {
            None => open(place, key)?,
            Some(own) => open(place, &unpack(&open(own, key)?, key.kdf.clone())?)?,
        };
        serde_json::from_value(v).ok()
    }
}
fn unpack(v: &Value, kdf: Kdf) -> Option<Unlocked> {
    Some(Unlocked::from_raw(&B64.decode(v.as_str()?).ok()?.try_into().ok()?, kdf))
}

/// What is written down. What this version doesn't understand stays as it is: a newer one may have made it.
#[derive(Default, Clone)]
struct Notes {
    rows: Vec<Row>,
    strange: Vec<Value>,
}

pub struct Pending {
    file: PathBuf,
    notes: Mutex<Notes>,
    /// The entries somebody in this process is working on: the others are leftovers.
    live: Mutex<HashSet<String>>,
    /// Entries whose server still owes an answer, and since when: until it is over a clean-up would find nothing, and
    /// what it looks for would appear afterwards. With its session: it only waits, and who connects again may look before.
    late: Mutex<HashMap<String, (Instant, Option<String>)>>,
    /// The last save of each file, on servers that promise nothing.
    saved: Mutex<HashMap<Edited, Save>>,
    /// For each folder that can't be settled by itself: the last entry that waits for it, and since when.
    held: Mutex<HashMap<Edited, (String, Instant)>>,
    /// Held as long as Plancia runs. Without it another Plancia is using the same folder, and its files aren't leftovers.
    lock: Mutex<Option<Lock>>,
    /// What to tell the user as soon as the window can show it, with the entry it comes from. That one stays until then:
    /// Plancia may be closed before it is unlocked.
    news: Mutex<Vec<(String, String)>>,
    /// Whoever changes something on the server of a session shares its lock, and the clean-up has it alone.
    turns: Mutex<HashMap<String, Arc<RwLock<()>>>>,
    /// The same for all of them: the password changes only when nobody is at work.
    all: Arc<RwLock<()>>,
}
/// A file in the editor, or a folder: its session, its server and its path.
type Edited = [String; 3];
struct Save {
    id: String,
    at: Instant,
    was: Vec<String>,
}
/// Somebody is changing something on the server of a session.
pub struct AtWork(#[allow(dead_code)] (OwnedRwLockReadGuard<()>, OwnedRwLockReadGuard<()>));

/// An operation under way. Dropping it without `finish` leaves its entry for the next clean-up.
pub struct Op {
    pending: Arc<Pending>,
    id: String,
    session: String,
    dirty: AtomicBool,
    late: AtomicBool,
    /// How many answers this server owed when it began.
    owed: usize,
    /// As in `Place`.
    folders: Vec<String>,
    fresh: Vec<String>,
}
/// An entry not written yet: the encrypted part is ready, so it can be opened even if Plancia has been locked meanwhile.
pub struct Sealed {
    id: String,
    session: String,
    place: String,
    key: Option<String>,
    folders: Vec<String>,
    fresh: Vec<String>,
    /// The content of the file with the earlier text, encrypted.
    text: Option<String>,
}
/// A key of its own for files dragged into the window: they go on with Plancia locked, when that of the vault is gone.
/// Whoever finds it learns only where these files were going.
pub struct Pass {
    key: Unlocked,
    /// The same one, encrypted with the key of the vault.
    sealed: String,
}
impl Pass {
    pub fn new(vault: &Unlocked) -> E<Self> {
        let raw = vault::random::<32>()?;
        let sealed = vault::seal(&vec![json!(B64.encode(raw))], vault)?;
        Ok(Self { key: Unlocked::from_raw(&raw, vault.kdf.clone()), sealed })
    }
}

/// Opens the entries of one session. The key is asked for only at that moment and not kept.
pub struct Books<'a> {
    pub pending: &'a Arc<Pending>,
    pub session: String,
    pub key: &'a (dyn Fn() -> Option<Unlocked> + Send + Sync),
    pub pass: Option<&'a Pass>,
}
impl Books<'_> {
    pub async fn seal(&self, r: &dyn Remote, mut place: Place) -> E<Sealed> {
        if place.disks.is_empty() {
            place.disks = disks(r, &place.folders).await
        }
        let (id, folders, fresh) = (vault::hex::<4>()?, place.folders.clone(), place.fresh.clone());
        let (session, server, salt) = (self.session.clone(), r.server(), vault::hex::<8>()?);
        let place = vec![json!(Place { session: session.clone(), server, salt, latin: r.latin(), ..place })];
        let (place, key) = match self.pass {
            Some(p) => (vault::seal(&place, &p.key)?, Some(p.sealed.clone())),
            None => (vault::seal(&place, &(self.key)().ok_or_else(|| tr!("Plancia è bloccata"))?)?, None),
        };
        Ok(Sealed { id, session, place, key, folders, fresh, text: None })
    }
    pub async fn open(&self, r: &dyn Remote, step: Step, place: Place) -> E<Op> {
        let sealed = self.seal(r, place).await?;
        self.pending.open(r, step, sealed)
    }
    /// For the editor. `old`: the earlier content, if it has to stay here too.
    pub async fn open_edit(&self, r: &dyn Remote, mut place: Place, old: Option<&[u8]>) -> E<Op> {
        let mut text = None;
        if let Some(old) = old {
            let raw = vault::random::<32>()?;
            text = Some(vault::seal(&vec![json!(B64.encode(old))], &Unlocked::from_raw(&raw, vault::new_kdf()?))?);
            place.text = Some(B64.encode(raw))
        }
        let sealed = Sealed { text, ..self.seal(r, place).await? };
        self.pending.open(r, Step::Edit, sealed)
    }
}
pub async fn disks(r: &dyn Remote, folders: &[String]) -> Vec<Option<Disk>> {
    futures_util::future::join_all(folders.iter().map(|d| r.disk(d))).await
}

impl Op {
    pub fn id(&self) -> &str {
        &self.id
    }
    fn change(&self, f: impl FnOnce(&mut Row)) -> E<()> {
        self.pending.change(|notes| {
            if let Some(row) = notes.rows.iter_mut().find(|r| r.id == self.id) {
                f(row)
            }
        })
    }
    /// Written to disk before it returns: what follows relies on it.
    pub fn step(&self, step: Step, n: usize) -> E<()> {
        self.change(|row| (row.step, row.n) = (step, n))
    }
    /// The file `n` was to be written in its place, and it isn't certain what is there, or that its new folders are gone.
    pub fn unsure(&self, n: usize) -> E<()> {
        self.leave();
        self.change(|row| row.unsure.push(n))
    }
    /// A folder of `Place::fresh` has been made, or (`ours` false) removed again. Whatever else has its name belongs to
    /// somebody else, also if it is empty.
    pub fn mark(&self, folder: &str, ours: bool) -> E<()> {
        let Some(i) = self.fresh.iter().position(|d| d == folder) else { return Ok(()) };
        self.change(|row| {
            row.made.retain(|m| *m != i);
            if ours {
                row.made.push(i)
            }
        })
    }
    pub fn made(&self, folder: &str) -> bool {
        let notes = self.pending.notes.lock().unwrap();
        let row = notes.rows.iter().find(|r| r.id == self.id);
        row.is_some_and(|r| r.made.iter().any(|i| self.fresh.get(*i).is_some_and(|d| d == folder)))
    }
    /// The server has given a number to an upload in parts of the file `n`.
    pub fn in_parts(&self, n: usize, number: &str) -> E<()> {
        self.change(|row| row.parts.push((n, number.into())))
    }
    /// It is complete, or its parts are gone. If this can't be written down, the clean-up finds nothing to drop.
    pub fn no_parts(&self, number: &str) {
        let _ = self.change(|row| row.parts.retain(|p| p.1 != number));
    }
    pub fn parts(&self, n: usize) -> Vec<String> {
        let notes = self.pending.notes.lock().unwrap();
        let row = notes.rows.iter().find(|r| r.id == self.id);
        row.into_iter().flat_map(|r| &r.parts).filter(|p| p.0 == n).map(|p| p.1.clone()).collect()
    }
    /// The marker has appeared in this folder. The others were only possible.
    pub fn seen(&self, folder: &Path) -> E<()> {
        if folder.to_str().is_none() {
            return Ok(());
        }
        self.change(|row| {
            row.local.retain(|d| d != folder);
            row.local.insert(0, folder.into());
            row.n = 1
        })
    }
    /// What was moved aside couldn't go back, because somebody has put something else in its place: now it is the only
    /// one with that content.
    pub fn keep(&self) {
        self.leave();
        let _ = self.change(|row| row.keeps = true);
    }
    /// Something temporary could not be removed: the entry stays for the next time.
    pub fn leave(&self) {
        self.dirty.store(true, SeqCst)
    }
    /// The server may still do what it was told before nobody was left to hear its answer. The entry stays, and is looked at
    /// once more when that is over.
    fn wait(&self, since: i64) {
        self.leave();
        self.late.store(true, SeqCst);
        // If this can't be written down, the next look counts as the first one again.
        let _ = self.change(|row| row.since = since);
    }
    /// The editor's file is written, but it may still be only in the memory of the server.
    pub fn saved(&self, file: Edited, was: Vec<String>, mtime: i64) {
        self.leave();
        let now = vault::now();
        if self.change(|row| (row.step, row.n, row.since) = (Step::Saved, mtime.max(0) as usize, now)).is_ok() {
            let save = Save { id: self.id.clone(), at: Instant::now(), was };
            // The content before this save is in this entry: the one of the last save isn't needed any more.
            if let Some(last) = self.pending.saved.lock().unwrap().insert(file, save) {
                self.pending.close(&last.id)
            }
        }
    }
    pub fn finish(self) {
        if !self.dirty.load(SeqCst) {
            self.pending.close(&self.id)
        }
    }
    /// The end of what an operation has done on a server. The temporary names are gone: that too must be on the server's
    /// disk before the entry is given up, or a power cut there would bring one back when nobody looks for it any more.
    pub async fn close(self, r: &dyn Remote, folders: &[&str]) {
        let mut open = vec![];
        for d in folders {
            // Twice, because one refusal can have any reason.
            if r.settle(d).await.is_ok() || r.settle(d).await.is_ok() {
                continue;
            }
            if !r.alive().await {
                self.leave();
                break;
            }
            if !r.settles().await {
                break;
            }
            open.push(*d)
        }
        if !open.is_empty() && !self.dirty.load(SeqCst) {
            self.hold(r, &open).await
        }
        // An answer that never came is not a no: the server may do it later, after we have looked and found nothing.
        if r.owed() != self.owed {
            self.wait(vault::now())
        }
        self.finish()
    }
    /// Windows opens a folder for that only if nobody else has it open: not the one a session starts in, nor one that some
    /// program watches. A file of its own does the same for everything done before it, but not for its own removal. So the
    /// entry stays until that is certain too, and then it goes without a word.
    async fn hold(&self, r: &dyn Remote, folders: &[&str]) {
        // The editor has only its copy to remove, and what it did before went to the disk with the file.
        let edit = self.step_now() == Some(Step::Edit);
        let (since, mut sure) = (Instant::now(), true);
        for d in folders.iter().filter(|_| !edit) {
            sure &= mark(r, d, &self.id).await.is_ok()
        }
        self.leave();
        let open = folders.iter().filter_map(|d| self.folders.iter().position(|f| f == d)).collect();
        let now = vault::now();
        let noted = self.change(|row| {
            (row.since, row.open) = (now, open);
            // Once the originals are being removed it stays at that: the copy is the one that counts. And unless it is
            // certain that they are gone, somebody has to look whether they have come back.
            if row.step == Step::Delete { row.quiet = sure } else { row.step = Step::Done }
        });
        // Otherwise the next command looks for what may have stayed.
        if !sure || noted.is_err() {
            return;
        }
        self.late.store(true, SeqCst);
        if let [d] = folders
            && !edit
        {
            let (key, me) = ([self.session.clone(), r.server(), d.to_string()], (self.id.clone(), Instant::now()));
            let last = self.pending.held.lock().unwrap().insert(key, me);
            // What the last one was waiting for has gone to the disk together with this.
            if let Some((id, _)) = last.filter(|l| l.1 < since) {
                self.pending.close(&id)
            }
        }
    }
    /// Its work is done, and it only has to be looked at once more.
    fn waits(&self) -> bool {
        let notes = self.pending.notes.lock().unwrap();
        notes.rows.iter().any(|r| r.id == self.id && (r.step == Step::Done || r.quiet))
    }
    fn step_now(&self) -> Option<Step> {
        let notes = self.pending.notes.lock().unwrap();
        notes.rows.iter().find(|r| r.id == self.id).map(|r| r.step)
    }
}
impl Drop for Op {
    fn drop(&mut self) {
        if self.late.load(SeqCst) {
            let waits = self.waits().then(|| self.session.clone());
            self.pending.late.lock().unwrap().insert(self.id.clone(), (Instant::now(), waits));
        }
        self.pending.live.lock().unwrap().remove(&self.id);
    }
}

/// Makes the names in a folder safe from a power cut. Windows opens no folders like files.
pub fn settle_folder(dir: &Path) -> io::Result<()> {
    if !cfg!(unix) {
        return Ok(());
    }
    match fs::File::open(dir)?.sync_all() {
        // Folders shared by a virtual machine and some network disks don't know that.
        Err(e) if matches!(e.kind(), io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported) => Ok(()),
        r => r,
    }
}
/// The same for a file that has just been given its name: on Windows it is asked of the file.
pub fn settle_name(file: &Path) -> io::Result<()> {
    if cfg!(windows) {
        let open = || fs::OpenOptions::new().write(true).open(file);
        let mut f = open();
        for wait in [20, 100, 500] {
            if f.is_err() {
                // A virus scanner holds what is new for a moment.
                std::thread::sleep(Duration::from_millis(wait));
                f = open()
            }
        }
        return f?.sync_all();
    }
    file.parent().map_or(Ok(()), settle_folder)
}

/// Two Plancias can run at once only without the desktop's message bus, which keeps the second one from starting. On
/// Windows that always works.
#[cfg(unix)]
type Lock = fs::File;
#[cfg(unix)]
fn only_one(dir: &Path) -> Option<Lock> {
    let f = fs::File::open(dir).ok()?;
    // Some network disks know no locks: there nobody can be recognised.
    (!matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock))).then_some(f)
}
#[cfg(not(unix))]
type Lock = ();
#[cfg(not(unix))]
fn only_one(_: &Path) -> Option<Lock> {
    Some(())
}

impl Pending {
    pub fn new(dir: &Path) -> Arc<Self> {
        let me = Self {
            file: dir.join(LIST),
            notes: Mutex::default(),
            live: Mutex::default(),
            late: Mutex::default(),
            saved: Mutex::default(),
            held: Mutex::default(),
            lock: Mutex::default(),
            news: Mutex::default(),
            turns: Mutex::default(),
            all: Arc::default(),
        };
        me.mine();
        Arc::new(me)
    }
    /// Are we the only ones here? Whoever was here before may have ended in the meantime, for example after an update:
    /// then what is on the disk counts.
    fn mine(&self) -> bool {
        let mut lock = self.lock.lock().unwrap();
        if lock.is_none() {
            // What can't be read must not be overwritten either: until it can, nothing is begun.
            *lock = self.file.parent().and_then(only_one).filter(|_| self.load().is_ok())
        }
        lock.is_some()
    }
    fn load(&self) -> io::Result<()> {
        drop_drafts(&self.file);
        let text = match fs::read(&self.file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            r => r?,
        };
        let all: Vec<Value> = if text.is_empty() {
            vec![]
        } else if let Ok(l) = serde_json::from_slice(&text) {
            l
        } else {
            // It is always replaced as a whole, so this is a damaged disk. Nothing in it can be used, but it isn't ours
            // to throw away.
            fs::rename(&self.file, self.file.with_extension("rovinato"))?;
            vec![]
        };
        let mut notes = Notes::default();
        for v in all {
            match serde_json::from_value(v.clone()) {
                Ok(row) => notes.rows.push(row),
                Err(_) => notes.strange.push(v),
            }
        }
        // Plancia has ended between an entry and its text.
        for (name, path) in beside(&self.file) {
            let id = name.strip_prefix(LIST).and_then(|n| n.strip_prefix('.')).filter(|id| number(id));
            if id.is_some_and(|id| {
                !notes.rows.iter().any(|r| r.id == id) && !notes.strange.iter().any(|v| v["id"] == id)
            }) {
                let _ = fs::remove_file(path);
            }
        }
        *self.notes.lock().unwrap() = notes;
        Ok(())
    }
    /// Changes the entries, on disk first: if it doesn't take them, everything stays as it was.
    fn change(&self, f: impl FnOnce(&mut Notes)) -> E<()> {
        let mut notes = self.notes.lock().unwrap();
        let mut next = notes.clone();
        f(&mut next);
        self.write(&next).map_err(unwritten)?;
        *notes = next;
        Ok(())
    }
    fn write(&self, notes: &Notes) -> io::Result<()> {
        if notes.rows.is_empty() && notes.strange.is_empty() {
            // If a power cut brings the file back, the clean-up finds nothing to do.
            return match fs::remove_file(&self.file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let rows = notes.rows.iter().map(|r| json!(r)).chain(notes.strange.iter().cloned());
        write_atomic(&self.file, &Value::Array(rows.collect()).to_string())?;
        settle_name(&self.file)
    }
    /// The file with the earlier text of an entry.
    fn text_file(&self, id: &str) -> PathBuf {
        self.file.with_file_name(format!("{LIST}.{id}"))
    }
    /// What is in it. `None`: there is none.
    fn text(&self, id: &str, key: &str) -> E<Option<Vec<u8>>> {
        let sealed = match fs::read_to_string(self.text_file(id)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            t => vault::parse(&t.map_err(|e| e.to_string())?)?,
        };
        let text = unpack(&json!(key), sealed.kdf.clone()).and_then(|own| vault::unseal(&sealed, &own).ok()?.pop());
        Ok(text.and_then(|t| B64.decode(t.as_str()?).ok()))
    }
    fn add(self: &Arc<Self>, row: Row, text: Option<String>) -> E<Op> {
        if !self.mine() {
            return Err(tr!("Un'altra Plancia sta usando questi dati: chiudila, poi riprova"));
        }
        self.live.lock().unwrap().insert(row.id.clone());
        let op = self.op(row.id.clone());
        // First the text: an entry without it would promise something that isn't there, and a text without its entry goes at
        // the next start.
        let file = self.text_file(&op.id);
        let kept =
            text.map_or(Ok(()), |t| write_atomic(&file, &t).and_then(|()| settle_name(&file)).map_err(unwritten));
        kept.and_then(|()| self.change(|notes| notes.rows.push(row))).inspect_err(|_| {
            drop_drafts(&file);
            let _ = fs::remove_file(&file);
        })?;
        Ok(op)
    }
    pub fn open(self: &Arc<Self>, r: &dyn Remote, step: Step, s: Sealed) -> E<Op> {
        let mut op = self.add(row(s.id, step, vec![], Some(s.place), s.key), s.text)?;
        (op.session, op.folders, op.fresh, op.owed) = (s.session, s.folders, s.fresh, r.owed());
        Ok(op)
    }
    /// An operation that writes on this PC.
    pub fn open_local(self: &Arc<Self>, folders: Vec<PathBuf>) -> E<Op> {
        // Only text can be written down: a folder with another name would be left out of the clean-up.
        if folders.iter().any(|f| f.to_str().is_none()) {
            return Err(tr!("Il nome di questa cartella contiene caratteri non validi: scegline un'altra"));
        }
        self.add(row(vault::hex::<4>()?, Step::Copy, folders, None, None), None)
    }
    /// A file that Explorer is about to create, in one of these folders or elsewhere.
    pub fn open_marker(self: &Arc<Self>, id: String, mut folders: Vec<PathBuf>) -> E<Op> {
        folders.retain(|f| f.to_str().is_some());
        self.add(row(id, Step::Marker, folders, None, None), None)
    }
    fn close(&self, id: &str) {
        // If the disk refuses, the entry only costs a useless clean-up at the next start.
        let mut notes = self.notes.lock().unwrap();
        notes.rows.retain(|r| r.id != id);
        let gone = self.write(&notes).is_ok();
        // Its text goes only when that is certain: if a power cut brought the entry back, it would find none.
        let text = self.text_file(id);
        if gone && text.exists() && self.file.parent().is_some_and(|d| settle_folder(d).is_ok()) {
            let _ = fs::remove_file(text);
        }
    }
    fn busy(&self) -> HashSet<String> {
        let mut busy = self.live.lock().unwrap().clone();
        let late = self.late.lock().unwrap();
        busy.extend(late.iter().filter(|l| l.1.0.elapsed() < OVER).map(|l| l.0.clone()));
        busy
    }
    /// Takes the leftovers that satisfy `f`, so that nobody else works on them at the same time.
    fn claim(self: &Arc<Self>, owed: usize, f: impl Fn(&Row) -> bool) -> Vec<(Row, Op)> {
        if !self.mine() {
            return vec![];
        }
        let busy = self.busy();
        let notes = self.notes.lock().unwrap();
        let mut live = self.live.lock().unwrap();
        let free = notes.rows.iter().filter(|r| !busy.contains(&r.id) && f(r) && live.insert(r.id.clone()));
        let op = |r: &Row| {
            let mut op = self.op(r.id.clone());
            op.owed = owed;
            op
        };
        free.map(|r| (r.clone(), op(r))).collect()
    }
    fn op(self: &Arc<Self>, id: String) -> Op {
        let (pending, no) = (self.clone(), || AtomicBool::new(false));
        Op { pending, id, session: String::new(), dirty: no(), late: no(), owed: 0, folders: vec![], fresh: vec![] }
    }
    /// The leftovers on servers.
    fn left(&self) -> HashSet<String> {
        let busy = self.busy();
        let notes = self.notes.lock().unwrap();
        notes.rows.iter().filter(|r| r.place.is_some() && !busy.contains(&r.id)).map(|r| r.id.clone()).collect()
    }
    fn turn_of(&self, session: &str) -> Arc<RwLock<()>> {
        self.turns.lock().unwrap().entry(session.into()).or_default().clone()
    }
    /// Before something is changed on the server of a session: a clean-up under way there ends first.
    pub async fn work(&self, session: &str) -> AtWork {
        let turn = self.turn_of(session);
        AtWork((self.all.clone().read_owned().await, turn.read_owned().await))
    }
    /// `None` as long as somebody is changing something on some server.
    pub fn alone(&self) -> Option<OwnedRwLockWriteGuard<()>> {
        self.all.clone().try_write_owned().ok()
    }
    /// Is there something to put in order that hasn't been `tried` in this tab? Not while somebody is changing something
    /// on the same server: what he has just moved to a free name could be replaced by the file that was there before.
    pub fn turn(&self, session: &str, tried: &Mutex<HashSet<String>>) -> Option<OwnedRwLockWriteGuard<()>> {
        // The first time in this tab. Perhaps it is a new connection because the server has been down, and then what has
        // come back goes at once. The empty name belongs to no entry.
        if tried.lock().unwrap().insert(String::new()) {
            self.late.lock().unwrap().retain(|_, l| l.1.as_deref() != Some(session));
            // So no operation on this connection can say that the last one is over.
            self.held.lock().unwrap().retain(|k, _| k[0] != session)
        }
        if self.left().is_subset(&tried.lock().unwrap()) {
            return None;
        }
        self.turn_of(session).try_write_owned().ok()
    }
    /// The news not told yet.
    pub fn news(&self) -> Vec<String> {
        let news = std::mem::take(&mut *self.news.lock().unwrap());
        news.into_iter()
            .map(|(text, id)| {
                self.close(&id);
                text
            })
            .collect()
    }

    /// Before the password changes: a crash right after it would leave entries that only the earlier key opens. So each
    /// of them also gets a version for the new one, until `reseal`.
    pub fn foresee(&self, now: &Unlocked, password: &str) -> E<()> {
        if self.notes.lock().unwrap().rows.iter().all(|r| r.place.is_none()) {
            return Ok(());
        }
        let next = vault::derive(password, &vault::new_kdf()?)?;
        self.change(|notes| {
            for row in &mut notes.rows {
                row.next = row.locked().and_then(|t| other_key(t, now, &next))
            }
        })
    }
    /// The password has changed, or it hasn't (`was` and `now` are the same): the entries move to the key that counts.
    pub fn reseal(&self, was: &Unlocked, now: &Unlocked) {
        if self.notes.lock().unwrap().rows.iter().all(|r| r.place.is_none()) {
            return;
        }
        let _ = self.change(|notes| {
            for row in &mut notes.rows {
                if let Some(t) = row.locked()
                    && let Some(new) = other_key(t, was, now)
                {
                    *t = new;
                    row.next = None
                }
            }
        });
    }
    /// After unlocking with the password: if Plancia ended while it was being changed, some entries still have the
    /// earlier key, and next to it the version for this one.
    pub fn catch_up(&self, password: &str, key: &Unlocked) {
        if self.notes.lock().unwrap().rows.iter().all(|r| r.next.is_none()) {
            return;
        }
        let _ = self.change(|notes| {
            for row in notes.rows.iter_mut().filter(|r| r.next.is_some()) {
                if row.read(key).is_some() {
                    row.next = None;
                    continue;
                }
                let next = row.next.as_deref().and_then(|t| Some((t, vault::parse(t).ok()?.kdf)));
                let new = next.and_then(|(t, kdf)| other_key(t, &vault::derive(password, &kdf).ok()?, key));
                if let (Some(t), Some(new)) = (row.locked(), new) {
                    *t = new;
                    row.next = None
                }
            }
        });
    }

    /// At start: removes from this PC what an interrupted download has left.
    pub fn clean_here(self: &Arc<Self>) {
        for (row, op) in self.claim(0, |r| !r.local.is_empty() || r.step == Step::Marker) {
            if row.step == Step::Marker {
                let gone = |dir: &PathBuf| clean_folder(dir, &row.id) || nowhere(dir);
                let clean = row.local.iter().filter(|d| !gone(d)).count() == 0;
                // A disk that isn't there yet may come back. Where the marker was only possible, that isn't worth waiting for
                // ever.
                let old = row.n == 0 && row.since != 0 && vault::now().abs_diff(row.since) > 30 * 86_400_000;
                if clean || old {
                    op.finish()
                } else if row.since == 0 {
                    let _ = op.change(|row| row.since = vault::now());
                }
                continue;
            }
            // A folder that isn't there may be on a disk that comes back.
            if row.local.iter().filter(|dir| !clean_folder(dir, &row.id)).count() == 0 {
                let text = tr!(
                    "Uno scaricamento in {0} si era interrotto: controlla che ci sia tutto",
                    row.local[0].display()
                );
                self.news.lock().unwrap().push((text, row.id))
            }
        }
    }

    /// After a session is opened: puts its server in order. `tell` gets what the user has to know, before the entry goes.
    pub async fn clean_there(
        self: &Arc<Self>,
        r: &dyn Remote,
        key: &Unlocked,
        session: &str,
        exists: impl Fn(&str) -> bool,
        tell: impl Fn(String),
    ) {
        // Only its own ones: two customers can have a server at the same address, and there the same paths are other files.
        let here = |r: &Row| r.read(key).is_some_and(|p| p.session == session || !exists(&p.session));
        for (row, mut op) in self.claim(r.owed(), here) {
            let Some(place) = row.read(key) else { continue };
            if place.session != session {
                // Its session has been deleted, and nobody will open it again: at least the user has to know.
                if !matches!(row.step, Step::Saved | Step::Done)
                    && let Some(at) = place.folders.first().or(place.files.first())
                {
                    tell(tr!(
                        "Un'operazione sui file in {0} si era interrotta, ma la sua sessione non c'è più: su quel server può essere rimasto qualcosa a metà",
                        at
                    ))
                }
                op.finish();
                continue;
            }
            if place.latin {
                r.speak_latin()
            }
            (op.session, op.fresh) = (session.into(), place.fresh.clone());
            let over = row.since != 0 && vault::now().abs_diff(row.since) >= OVER.as_millis() as u64;
            let mut news = vec![];
            let done = Work { r, op: &op, row: &row, place: &place, over }.finish(&mut news).await;
            let said = |t: &String| digest(format!("{}{t}", place.salt).as_bytes());
            news.retain(|t| !row.said.contains(&said(t)));
            let told: Vec<String> = news.iter().map(said).collect();
            news.into_iter().for_each(&tell);
            // Without an answer from the server, or without its disk, the entry stays for the next time.
            if done.is_ok() {
                op.close(r, &[]).await
            } else if !told.is_empty() {
                let _ = op.change(|row| row.said.extend(told));
            }
            if done.is_err() && !r.alive().await {
                // The others would only wait for the same line.
                break;
            }
        }
    }
    /// The leftovers that a tab has already tried to put in order: it doesn't do so at every command.
    pub fn tried(&self, tried: &Mutex<HashSet<String>>) {
        tried.lock().unwrap().extend(self.left())
    }
    /// What a file of the editor contained before the saves of the last minutes, which the server may still lose.
    pub fn lately(&self, file: &Edited) -> Vec<String> {
        let saved = self.saved.lock().unwrap();
        saved.get(file).filter(|s| s.at.elapsed() < OVER).map(|s| s.was.clone()).unwrap_or_default()
    }
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.notes.lock().unwrap().rows.len()
    }
    /// Time goes by, and whatever a server still had to do is over.
    #[cfg(test)]
    pub fn later(&self) {
        self.late.lock().unwrap().clear();
        let old = |r: &mut Row| r.since = r.since.min(1);
        self.change(|notes| notes.rows.iter_mut().for_each(old)).unwrap()
    }
}
fn unwritten(e: io::Error) -> String {
    tr!("Non riesco ad annotare l'operazione su questo PC, quindi mi fermo: {0}", e)
}
fn row(id: String, step: Step, local: Vec<PathBuf>, place: Option<String>, key: Option<String>) -> Row {
    Row {
        id,
        step,
        n: 0,
        since: 0,
        local,
        place,
        key,
        next: None,
        parts: vec![],
        unsure: vec![],
        made: vec![],
        said: vec![],
        keeps: false,
        open: vec![],
        quiet: false,
    }
}
fn other_key(text: &str, was: &Unlocked, now: &Unlocked) -> Option<String> {
    vault::seal(&vault::unseal(&vault::parse(text).ok()?, was).ok()?, now).ok()
}

/// `write_atomic` was interrupted while writing the entries.
fn drop_drafts(file: &Path) {
    let start = format!(".{}.", file.file_name().unwrap_or_default().to_string_lossy());
    for (n, path) in beside(file) {
        if n.starts_with(&start) && n.ends_with(".tmp") {
            let _ = fs::remove_file(path);
        }
    }
}
/// What is in the same folder.
fn beside(file: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    let l = file.parent().and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten();
    l.map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
}
/// It isn't there, and not only because its disk isn't: a stick that has been pulled out still has it.
pub fn nowhere(path: &Path) -> bool {
    let gone = path.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    gone && path.parent().is_some_and(|d| fs::read_dir(d).is_ok())
}
/// Removes from this folder of the PC exactly the temporary names of an operation. False = the folder isn't reachable
/// or something stays.
fn clean_folder(dir: &Path, id: &str) -> bool {
    let end = format!(".{id}{PARTIAL}");
    let Ok(entries) = fs::read_dir(dir) else { return false };
    let mut clean = true;
    for e in entries {
        let Ok(e) = e else { return false };
        if !e.file_name().to_string_lossy().ends_with(&end) {
            continue;
        }
        // The type of the entry itself: a link is removed, never followed.
        let gone = match e.file_type() {
            Ok(t) if t.is_dir() => fs::remove_dir_all(e.path()),
            _ => fs::remove_file(e.path()),
        };
        clean &= gone.is_ok()
    }
    clean
}

/// Up to `max` lines.
pub fn lines(l: &[String], max: usize) -> String {
    let mut t = l.iter().take(max).cloned().collect::<Vec<_>>().join("\n");
    if l.len() > max {
        t.push('\n');
        t.push_str(&tr!("… e altri {0}", l.len() - max))
    }
    t
}
/// Up to `max` names, one per line.
pub fn some(names: &[String], max: usize) -> String {
    let shown: Vec<String> = names.iter().map(|n| shown(n)).collect();
    lines(&shown, max)
}
/// A name inside a question. It comes from the server: it must neither look like a part of the question nor push its
/// buttons out of the window.
pub fn shown(name: &str) -> String {
    let odd = |c: char| matches!(c, '\n' | '\t') || crate::risk::hidden(c.encode_utf8(&mut [0; 4]));
    let mut t: String = name.chars().take(300).map(|c| if odd(c) { '\u{fffd}' } else { c }).collect();
    if name.chars().nth(300).is_some() {
        t.push('…')
    }
    t
}

fn gone() -> String {
    tr!("Connessione interrotta")
}
/// The number of an operation.
fn number(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|c| c.is_ascii_hexdigit())
}
/// A name moved aside: "x.0123abcd.prima" → "x".
fn before(n: &str) -> Option<&str> {
    let (name, id) = n.strip_suffix(BEFORE)?.rsplit_once('.')?;
    number(id).then_some(name)
}
/// The clean-up of one entry on its server. An error: it stays for another time.
struct Work<'a> {
    r: &'a dyn Remote,
    op: &'a Op,
    row: &'a Row,
    place: &'a Place,
    /// It has been a leftover for so long that the server isn't doing anything for it any more.
    over: bool,
}
impl Work<'_> {
    /// An error: the entry stays for another time.
    async fn finish(&self, news: &mut Vec<String>) -> E<()> {
        let place = self.place;
        if place.server != self.r.server() {
            // What has ended well has left nothing there, and nothing of it will be looked for any more.
            if self.row.step == Step::Done || self.row.quiet {
                return Ok(());
            }
            let well = self.row.step == Step::Saved;
            if let Some(at) = place.folders.first().or(place.files.first()).filter(|_| !well) {
                news.push(tr!(
                    "Un'operazione sui file in {0} si era interrotta quando questa sessione portava a un altro server: lì può essere rimasto qualcosa a metà",
                    at
                ))
            }
            return Err(gone());
        }
        match self.row.step {
            Step::Delete => {
                // What there was to say has been said at the first look. After that only something temporary can appear.
                if self.row.quiet {
                    self.finish_quietly().await?
                } else {
                    self.finish_move(news).await?
                }
                if self.over { Ok(()) } else { Err(self.wait()) }
            }
            // A save: only whether its copy is really gone wasn't certain.
            Step::Done if !place.now.is_empty() => {
                if let ([_, copy], Some(was)) = (&place.files[..], place.was.first())
                    && self.r.lstat(copy).await?.is_some()
                    && read(self.r, copy).await.as_ref() == Some(was)
                    && !sweep(self.r, copy).await
                {
                    return Err(gone());
                }
                if self.over { Ok(()) } else { Err(self.wait()) }
            }
            Step::Edit | Step::Saved => self.finish_edit(news).await,
            // It is on this PC, and `clean_here` sees to it.
            Step::Marker => Ok(()),
            Step::Copy | Step::InPlace | Step::Keep | Step::Done => {
                self.finish_copy(news).await?;
                // What was under way at the end of Plancia may appear only now.
                if self.over { Ok(()) } else { Err(self.wait()) }
            }
        }
    }
    /// Many servers have a process for every connection, and the one of the Plancia that has ended may still hang. Since
    /// when nobody knows: the first look counts.
    fn wait(&self) -> String {
        self.op.wait(if self.row.since == 0 { vault::now() } else { self.row.since });
        if self.row.step == Step::Delete {
            let _ = self.op.change(|row| row.quiet = true);
        }
        gone()
    }
    /// After a restart of the server its disk may not be there yet: then its folder is missing, or an empty one shows in
    /// its place. Some disks get another number at every start, so this counts only if nothing was found.
    async fn elsewhere(&self, dir: &str, was: Option<Disk>) -> bool {
        was.is_some() && self.r.disk(dir).await.is_some_and(|d| Some(d) != was)
    }
    async fn finish_copy(&self, news: &mut Vec<String>) -> E<()> {
        let (r, place) = (self.r, self.place);
        let (mut all, mut found) = (Ok(()), false);
        if let Some((from, _)) = &place.pair {
            unmark(r, up(from), self.op.id()).await?
        }
        // On S3 nothing gets a temporary name.
        let (well, open) = (self.row.step == Step::Done, &self.row.open);
        let here = |i: &usize| !r.whole() && (open.is_empty() || open.contains(i));
        for (i, dir) in place.folders.iter().enumerate().filter(|f| here(&f.0)) {
            let done = match self.clean_folder(dir, news).await {
                // Somebody has removed the folder since, or its disk has got another number: then there is nothing left to
                // look for.
                Err(e) if well && e == missing() => continue,
                Ok(false) if well => continue,
                Ok(false) if self.elsewhere(dir, place.disks.get(i).copied().flatten()).await => Err(gone()),
                done => done.map(|some| found |= some),
            };
            // One folder that isn't there at the moment must not keep the others waiting.
            if done.is_err() && !r.alive().await {
                return done;
            }
            all = all.and(done)
        }
        // Nothing has come back.
        if well && !found {
            return all;
        }
        for (n, number) in &self.row.parts {
            let Some(f) = place.files.get(*n) else { continue };
            match r.forget(f, number).await {
                // Trying again would change nothing. Usually the store drops them by itself after some days.
                Err(e) if e == denied() => news.push(tr!(
                    "Del caricamento di {0} sono rimaste delle parti sul server S3: questa chiave non può eliminarle (AbortMultipartUpload)",
                    f
                )),
                done => all = all.and(done),
            }
        }
        let mut half = self.row.unsure.clone();
        if self.row.step == Step::InPlace {
            half.push(self.row.n)
        }
        half.sort();
        half.dedup();
        let half: Vec<&String> = half.iter().filter_map(|n| place.files.get(*n)).collect();
        for d in place.fresh.iter().rev().filter(|d| half.iter().any(|f| inside(f, d))) {
            if self.op.made(d) {
                // Made for a file that never arrived. One with something in it can't be removed like this.
                if r.remove(d, true).await.is_ok() {
                    let _ = self.op.mark(d, false);
                }
            } else if r.lstat(d).await?.is_some_and(|e| e.dir && !e.link) && list(r, d).await?.is_empty() {
                // It was to be made in that moment, or somebody has made it since: that can't be seen any more.
                news.push(tr!("La cartella {0} sul server è vuota, forse per un caricamento interrotto", d))
            }
        }
        if let Some((from, to)) = &place.pair {
            // If the original is gone, the move was over.
            if r.lstat(from).await?.is_none() {
                return all;
            }
            if r.lstat(to).await?.is_none() {
                news.push(tr!("Lo spostamento di {0} si era interrotto: è ancora al suo posto", from));
                return all;
            }
            // The last step may not have reached the disk of this PC: only looking tells whether the original is whole.
            let mut part = false;
            for p in crate::transfer::remaining(r, to).await? {
                part |= r.lstat(&format!("{from}{}", &p[to.len()..])).await?.is_none()
            }
            news.push(if part {
                tr!(
                    "Lo spostamento di {0} si era interrotto e lì manca già qualcosa: è tutto in {1}, non eliminarlo",
                    from,
                    to
                )
            } else {
                tr!(
                    "Lo spostamento di {0} si era interrotto: l'originale è ancora al suo posto, e c'è anche {1}",
                    from,
                    to
                )
            })
        } else if !half.is_empty() {
            for f in half {
                news.push(tr!("{0} sul server può essere rimasto incompleto: caricalo di nuovo", f))
            }
        } else if let Some(dir) = place.folders.first() {
            news.push(tr!("Un'operazione sui file in {0} si era interrotta: controlla che ci sia tutto", dir))
        }
        all
    }
    /// The files moved aside go first: whether they are still needed shows from the temporary ones. True = there was
    /// something of this operation.
    async fn clean_folder(&self, dir: &str, news: &mut Vec<String>) -> E<bool> {
        let (r, id) = (self.r, self.op.id());
        let (new, old) = (format!(".{id}{PARTIAL}"), format!(".{id}{BEFORE}"));
        // A list that stops early says nothing about what isn't in it. For other errors this one is enough.
        let (rows, all) = match r.descend(dir).await {
            Ok(l) => (l, true),
            Err(e) => (r.list(dir).await?, e != incomplete()),
        };
        let find = |n: &str| rows.iter().find(|e| e.name == n);
        // Some servers rename a file by giving it a second name and then taking away the first. Stopped in between, both
        // are there, and they are the same file.
        let twins = |a: &str, b: &str| {
            let what = |e: &Entry| (e.size, e.mtime, e.mode, e.ids);
            matches!((find(a), find(b)), (Some(a), Some(b)) if a.ids.is_some() && !a.dir && what(a) == what(b))
        };
        for aside in rows.iter().filter(|e| e.name.ends_with(&old)) {
            let name = aside.name.strip_suffix(&old).unwrap_or_default();
            let (draft, at) = (partial(name, id), join(dir, &aside.name));
            // The same file under two names, because a program had it open. That can have happened more than once, and then
            // each of them has one more.
            let others = || rows.iter().filter(|e| e.name != aside.name && before(&e.name) == Some(name));
            let again = |e: &Entry| twins(&e.name, &aside.name);
            let there = find(name).is_some();
            if twins(name, &aside.name) || there && !self.row.keeps && others().any(again) {
                if !sweep(r, &at).await {
                    return Err(gone());
                }
                continue;
            }
            let several = others().next().is_some();
            // It is missing, and all that is left of it is one file: whoever comes first gives it back its name.
            if !there && others().all(again) {
                r.rename(&at, &join(dir, name)).await.map_err(String::from)?;
                continue;
            }
            // The new file has its place, and the earlier one can go, unless it isn't clear that this is the new one:
            // somebody has put another file there, or two operations were at it, or what was moved aside is a folder.
            let halfway = twins(name, &draft);
            let odd = several || aside.dir && !aside.link || find(&draft).is_some() && !halfway;
            if odd || self.row.keeps || self.row.step == Step::Keep {
                // On the disk before the temporary file goes, or the next clean-up would take this for the usual case.
                self.op.step(Step::Keep, 0)?;
                news.push(tr!("Il file di prima è rimasto come {0}", at))
            } else if !sweep(r, &at).await {
                return Err(gone());
            }
        }
        // Its content still exists where it came from.
        for draft in rows.iter().filter(|e| e.name.ends_with(&new)) {
            if !sweep(r, &join(dir, &draft.name)).await {
                return Err(gone());
            }
        }
        if !all {
            news.push(tr!(
                "{0} è così piena che il server non la elenca tutta: se ci trovi un nome che finisce in {1}, eliminalo",
                dir,
                new
            ));
            return Err(incomplete());
        }
        Ok(rows.iter().any(|e| (e.name.ends_with(&new) || e.name.ends_with(&old)) && !marks(&e.name, id)))
    }
    /// The second look at a move to another disk: only what is temporary can have appeared since. And should the disk have
    /// forgotten that the copy has its name, it gets it again.
    async fn finish_quietly(&self) -> E<()> {
        let r = self.r;
        let Some((from, to)) = &self.place.pair else { return Ok(()) };
        for f in [from, to] {
            unmark(r, up(f), self.op.id()).await?
        }
        let draft = partial(to, self.op.id());
        if r.lstat(to).await?.is_none() && r.lstat(&draft).await?.is_some() {
            r.rename(&draft, to).await.map_err(String::from)?
        }
        Ok(())
    }
    /// A move to another disk, stopped while the originals were being removed: the copy was complete by then. Here
    /// nothing is removed, whatever is found.
    async fn finish_move(&self, news: &mut Vec<String>) -> E<()> {
        let r = self.r;
        let Some((from, to)) = &self.place.pair else { return Ok(()) };
        let draft = partial(to, self.op.id());
        if r.lstat(from).await?.is_none() {
            // Removed to the end, or is its disk not there yet?
            r.list(up(from)).await?;
            if self.elsewhere(up(from), self.place.origin).await {
                return Err(gone());
            }
        }
        if r.lstat(to).await?.is_none() {
            if r.lstat(&draft).await?.is_none() {
                news.push(tr!(
                    "Lo spostamento di {0} si era interrotto e la copia {1} non c'è più: controlla gli originali",
                    from,
                    to
                ));
                r.list(up(to)).await?;
                let was = self.place.disks.first().copied().flatten();
                return if self.elsewhere(up(to), was).await { Err(gone()) } else { Ok(()) };
            }
            r.rename(&draft, to).await.map_err(String::from)?
        }
        // Since then somebody may have gone on working in the old folder. What isn't in the copy as it is must not be
        // offered for deletion.
        let (mut same, mut other) = (vec![], vec![]);
        let look = |e: Entry| (e.dir, e.link, if e.dir { (0, 0) } else { (e.size, e.mtime) });
        for p in crate::transfer::remaining(r, from).await? {
            let copy = r.lstat(&format!("{to}{}", &p[from.len()..])).await?.map(look);
            if r.lstat(&p).await?.map(look) == copy { same.push(p) } else { other.push(p) }
        }
        if !same.is_empty() {
            news.push(tr!(
                "Lo spostamento di {0} si era interrotto. {1} è completo; questi originali ci sono ancora e puoi eliminarli:\n{2}",
                from,
                to,
                some(&same, 15)
            ))
        }
        if !other.is_empty() {
            news.push(tr!(
                "Lo spostamento di {0} in {1} si era interrotto. Questi non sono nella copia, o sono cambiati dopo: non eliminarli\n{2}",
                from,
                to,
                some(&other, 15)
            ))
        }
        Ok(())
    }
    /// The editor was stopped while rewriting a file, or the server could not promise that it had it on its disk.
    async fn finish_edit(&self, news: &mut Vec<String>) -> E<()> {
        let (r, place, saved) = (self.r, self.place, self.row.step == Step::Saved);
        let ([file, copy], [was, older @ ..]) = (&place.files[..], &place.was[..]) else { return Ok(()) };
        // Through a link it is the file behind it that was written, and its time that counts.
        let mut there = r.stat(file).await?;
        let copied = r.lstat(copy).await?;
        if there.is_none() || copied.is_none() {
            // Really gone, or is its disk not there yet?
            r.list(up(file)).await?;
        }
        let seen = match &there {
            Some(e) if !e.special => match bytes(r, file).await {
                Ok(b) => digest(&b),
                // A link that leads nowhere any more.
                Err(e) if e == missing() => {
                    there = None;
                    String::new()
                }
                // After a good save that may be a matter of the moment, or of permissions: it says nothing about damage.
                Err(e) if saved && e != too_big() => return Err(e),
                // Unreadable and too large to be the text of the editor are the same here: somebody else has written it.
                Err(_) => String::new(),
            },
            _ => String::new(),
        };
        if !r.alive().await {
            return Err(gone());
        }
        let (earlier, written) = (seen == *was, seen == place.now);
        let whole = copied.is_some() && read(r, copy).await.as_ref() == Some(was);
        if saved {
            let ours = |e: &Entry| e.mtime <= self.row.n as i64;
            // What a power cut leaves of the save is as old as the save, or it is what was there before the last saves.
            // Something else that is much older was put there by somebody.
            let damaged = |e: &Entry| ours(e) && (e.mtime > self.row.n as i64 - 600 || older.contains(&seen));
            // Gone or changed after that: somebody has done it on purpose.
            if written || earlier || !there.as_ref().is_some_and(damaged) {
                if !place.keep {
                    // Usually it has gone long ago, unless the connection had broken off before.
                    if copied.is_some() && !sweep(r, copy).await {
                        return Err(gone());
                    }
                } else if !whole
                    && copied.as_ref().is_some_and(ours)
                    && let Some(old) = self.text()?
                {
                    // The copy is as new as the file: what happened to one may have happened to the other.
                    r.put(copy, &mut &old[..], old.len() as u64, false, None).await?
                }
                // As long as the server may still lose the new text, the earlier one stays here.
                if written && !self.over {
                    return Err(gone());
                }
                if earlier && !written && there.as_ref().is_some_and(ours) {
                    news.push(tr!(
                        "Il server non ha conservato l'ultimo salvataggio di {0}: contiene di nuovo il testo di prima",
                        file
                    ))
                }
                return Ok(());
            }
        } else if earlier || written {
            // The server may still be waiting for its disk, and then it empties the file; or what it has written is only in
            // its memory. Until neither is likely any more the earlier content stays.
            if !self.over {
                return Err(self.wait());
            }
            let needed = written && place.keep;
            return if needed || copied.is_none() || sweep(r, copy).await { Ok(()) } else { Err(gone()) };
        }
        // The second name is always the same: if the clean-up stops here, the next one finds what it has written.
        let second = format!("{copy}-{}", self.op.id());
        let at = if whole {
            copy
        } else if read(r, &second).await.as_ref() == Some(was) {
            &second
        } else if let Some(old) = self.text()? {
            let (at, fresh) = if copied.is_some() { (&second, false) } else { (copy, true) };
            r.put(at, &mut &old[..], old.len() as u64, fresh, Some(0o600)).await?;
            at
        } else if copied.is_some() {
            copy
        } else {
            return Ok(());
        };
        news.push(tr!("Il salvataggio di {0} si era interrotto: il contenuto di prima è in {1}", file, at));
        Ok(())
    }
    /// The earlier content, if it was kept on this PC.
    fn text(&self) -> E<Option<Vec<u8>>> {
        self.place.text.as_ref().map_or(Ok(None), |key| self.op.pending.text(self.op.id(), key))
    }
}
async fn read(r: &dyn Remote, f: &str) -> Option<String> {
    bytes(r, f).await.ok().map(|b| digest(&b))
}

/// Makes everything done so far in a folder of the server final. Opening the folder itself and asking for it is the
/// exact way; where that doesn't work, a file of its own does it. True = its removal isn't final yet.
pub async fn barrier(r: &dyn Remote, dir: &str, id: &str) -> E<bool> {
    if r.settle(dir).await.is_ok() {
        return Ok(false);
    }
    mark(r, dir, id).await.map(|()| true)
}
/// The name of a file that is only there to see what happens to it. Nothing of anybody is in it, and nothing of anybody is
/// called like this, not even under its temporary name.
pub fn marker(id: &str) -> E<String> {
    Ok(partial(&format!("{MARKER}{}", vault::hex::<4>()?), id))
}
const MARKER: &str = "plancia-prova-";
fn marks(name: &str, id: &str) -> bool {
    name.strip_prefix(MARKER).and_then(|n| n.strip_suffix(PARTIAL)?.split_once('.')).is_some_and(|(_, of)| of == id)
}
/// Those of an operation can also be in a folder where it has nothing else, and that one may have gone meanwhile.
async fn unmark(r: &dyn Remote, dir: &str, id: &str) -> E<()> {
    let l = match r.list(dir).await {
        Err(e) if e == missing() => return Ok(()),
        l => l?,
    };
    for e in l.iter().filter(|e| marks(&e.name, id) && !e.dir) {
        if !sweep(r, &join(dir, &e.name)).await {
            return Err(gone());
        }
    }
    Ok(())
}
/// The disks write in order: what was done before a file is on them together with it. Only for a server that settles files:
/// there `put` ends with that.
async fn mark(r: &dyn Remote, dir: &str, id: &str) -> E<()> {
    let marker = join(dir, &marker(id)?);
    r.put(&marker, &mut &b"plancia"[..], 7, true, Some(0o600)).await?;
    if sweep(r, &marker).await { Ok(()) } else { Err(gone()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Kdf;
    use crate::{
        fake::{
            ALL, Can, Dir, Fake, Thing, WAYS, Way, What, World, Yes, every_stop, files, key, looked, once, opened,
            sound, work, world,
        },
        files::{Stuck, write_text},
    };
    use std::sync::atomic::AtomicUsize;
    use tokio::time::timeout;

    fn names(d: &Path) -> Vec<String> {
        let mut l: Vec<_> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        l.sort();
        l
    }
    /// Only what this operation made, and links as links.
    #[test]
    fn this_pc_is_put_in_order() {
        let (d, data) = (Dir::new(), Dir::new());
        let p = |n: &str| d.0.join(n);
        let pending = Pending::new(&data.0);
        let op = pending.open_local(vec![d.0.clone(), p("sotto")]).unwrap();
        let id = op.id().to_string();
        fs::create_dir_all(p(&format!("cartella.{id}.parziale/dentro"))).unwrap();
        fs::create_dir(p("sotto")).unwrap();
        fs::create_dir_all(p(&format!("altra/x.{id}.parziale"))).unwrap();
        for n in ["mio", "mio.parziale", "mio.00000000.parziale", &format!("{id}.parziale.txt"), "sotto/mio"] {
            fs::write(p(n), "x").unwrap()
        }
        for n in [format!("a.{id}.parziale"), format!("sotto/b.{id}.parziale"), format!("cartella.{id}.parziale/c")] {
            fs::write(p(&n), "x").unwrap()
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(p("altra"), p(&format!("link.{id}.parziale"))).unwrap();
        // As long as it is under way nobody touches it.
        pending.clean_here();
        assert!(p(&format!("a.{id}.parziale")).exists());
        drop(op);
        drop(pending);
        fs::write(data.0.join(".in-corso.json.123.tmp"), "[").unwrap();
        let pending = Pending::new(&data.0);
        pending.clean_here();
        let mine = format!("{id}.parziale.txt");
        let mut want = vec!["altra", "mio", "mio.00000000.parziale", "mio.parziale", "sotto", &mine];
        want.sort();
        assert_eq!(names(&d.0), want);
        assert_eq!(names(&p("sotto")), ["mio"]);
        assert_eq!(names(&p("altra")), [format!("x.{id}.parziale")]);
        // Plancia may be closed before anybody has read it.
        assert_eq!(names(&data.0), ["in-corso.json"]);
        assert_eq!(pending.news().len(), 1);
        assert!(pending.news().is_empty() && names(&data.0).is_empty())
    }
    #[test]
    fn a_disk_that_comes_back_later() {
        let (d, data) = (Dir::new(), Dir::new());
        let usb = d.0.join("usb");
        let pending = Pending::new(&data.0);
        let id = pending.open_local(vec![usb.clone()]).unwrap().id().to_string();
        pending.clean_here();
        assert_eq!(names(&data.0), ["in-corso.json"]);
        fs::create_dir(&usb).unwrap();
        fs::write(usb.join(format!("x.{id}.parziale")), "x").unwrap();
        pending.clean_here();
        assert!(names(&usb).is_empty() && pending.news().len() == 1 && names(&data.0).is_empty());
        // However long it takes, and whatever a PC with an empty battery believes the date is.
        fs::write(usb.join("x.0123abcd.parziale"), "x").unwrap();
        let old = json!([{ "id": "0123abcd", "step": "copy", "since": 1_577_836_800_000i64, "local": [usb] }]);
        fs::write(data.0.join("in-corso.json"), old.to_string()).unwrap();
        drop(pending);
        Pending::new(&data.0).clean_here();
        assert!(names(&usb).is_empty())
    }
    /// One entry that this version doesn't understand must not take the others with it, and a file that can't be read
    /// just now must not be overwritten.
    #[test]
    fn strange_entries_stay() {
        let (d, data) = (Dir::new(), Dir::new());
        let notes = data.0.join("in-corso.json");
        let id = Pending::new(&data.0).open_local(vec![d.0.clone()]).unwrap().id().to_string();
        fs::write(d.0.join(format!("film.{id}.parziale")), "x").unwrap();
        let mut v: Vec<Value> = serde_json::from_str(&fs::read_to_string(&notes).unwrap()).unwrap();
        let strange = json!({ "id": "11111111", "step": "stream", "since": 1, "nuovo": [1] });
        v.push(strange.clone());
        fs::write(&notes, json!(v).to_string()).unwrap();
        let pending = Pending::new(&data.0);
        pending.clean_here();
        assert!(names(&d.0).is_empty() && pending.news().len() == 1);
        pending.open_local(vec![d.0.clone()]).unwrap().finish();
        assert_eq!(serde_json::from_str::<Vec<Value>>(&fs::read_to_string(&notes).unwrap()).unwrap(), [strange]);
        drop(pending);
        // A folder in its place: reading fails, and not because there is nothing.
        fs::remove_file(&notes).unwrap();
        fs::create_dir(&notes).unwrap();
        let pending = Pending::new(&data.0);
        assert!(pending.open_local(vec![]).is_err() && notes.is_dir());
        fs::remove_dir(&notes).unwrap();
        assert!(pending.open_local(vec![]).is_ok());
        // A damaged one is put aside: it must not stop everything for ever.
        drop(pending);
        fs::write(&notes, b"[{\xff").unwrap();
        assert!(Pending::new(&data.0).open_local(vec![]).is_ok());
        assert_eq!(names(&data.0), ["in-corso.json", "in-corso.rovinato"])
    }
    /// The files of the other one aren't leftovers.
    #[cfg(unix)]
    #[test]
    fn two_plancias_on_the_same_data() {
        let (d, data) = (Dir::new(), Dir::new());
        let first = Pending::new(&data.0);
        let op = first.open_local(vec![d.0.clone()]).unwrap();
        let f = d.0.join(format!("x.{}.parziale", op.id()));
        fs::write(&f, "x").unwrap();
        let second = Pending::new(&data.0);
        second.clean_here();
        assert!(f.exists() && second.open_local(vec![d.0.clone()]).is_err());
        drop((op, second));
        let second = Pending::new(&data.0);
        assert!(second.open_local(vec![]).is_err(), "la prima c'è ancora");
        // The first one ends: from now on the second one is alone, and knows what is on the disk.
        drop(first);
        second.clean_here();
        assert!(!f.exists() && second.open_local(vec![]).is_ok())
    }
    #[tokio::test]
    async fn only_the_right_session_and_key() {
        let data = Dir::new();
        let pending = Pending::new(&data.0);
        let f = Fake::new(world(&["/", "/a b/", "/a b/x=x"]), ALL);
        let books = |s: &str| Books { pending: &pending, session: s.into(), key: &key, pass: None };
        let place = || Place { folders: vec!["/a b".into()], ..Place::default() };
        let id = books("la mia").open(&*f, Step::Copy, place()).await.unwrap().id().to_string();
        books("di altri").open(&*f, Step::Copy, place()).await.unwrap();
        books("sparita").open(&*f, Step::Copy, place()).await.unwrap();
        // Neither server nor file can be read from the disk.
        let t = fs::read_to_string(data.0.join("in-corso.json")).unwrap();
        assert!(!t.contains("a b") && !t.contains("la mia") && !t.contains("di altri"));
        f.put(&format!("/a b/x.{id}.parziale"), &mut &b"mezzo"[..], 5, true, None).await.unwrap();
        let other = Unlocked::from_raw(&[9; 32], Kdf { salt: "BBBB".into(), ..key().unwrap().kdf.clone() });
        let exists = |s: &str| s != "sparita";
        let (told, gone) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let tell = |t: String| {
            told.fetch_add(1, SeqCst);
            gone.fetch_add(t.contains("la sua sessione non c'è più").into(), SeqCst);
        };
        pending.clean_there(&*f, &other, "la mia", exists, tell).await;
        assert_eq!((told.load(SeqCst), pending.count()), (0, 3));
        // After a change of the password the new key opens them.
        pending.reseal(&key().unwrap(), &other);
        pending.clean_there(&*f, &other, "la mia", exists, tell).await;
        // Its own one waits for the second look. Nobody will open the session that has gone: that is said, once.
        assert_eq!((told.load(SeqCst), gone.load(SeqCst), pending.count()), (2, 1, 2));
        pending.later();
        pending.clean_there(&*f, &other, "la mia", exists, tell).await;
        assert_eq!((told.load(SeqCst), pending.count()), (2, 1));
        assert_eq!(f.world(), world(&["/", "/a b/", "/a b/x=x"]));
        // The tab that has tried once doesn't do it again, another one does.
        let (one, two) = (Mutex::default(), Mutex::default());
        assert!(pending.turn("la mia", &one).is_some());
        pending.tried(&one);
        assert!(pending.turn("la mia", &one).is_none() && pending.turn("la mia", &two).is_some());
        // Nor while somebody is at work there, and nobody begins to work while it is under way.
        let work = pending.work("la mia").await;
        assert!(pending.turn("la mia", &two).is_none() && pending.turn("di altri", &two).is_some());
        assert!(pending.alone().is_none());
        drop(work);
        let turn = pending.turn("la mia", &two);
        assert!(timeout(Duration::from_millis(50), pending.work("la mia")).await.is_err());
        drop(turn);
        assert!(timeout(Duration::from_millis(50), pending.work("la mia")).await.is_ok() && pending.alone().is_some());
        let nobody = Books { pending: &pending, session: "la mia".into(), key: &|| None, pass: None };
        assert!(nobody.open(&*f, Step::Copy, place()).await.is_err(), "bloccata")
    }
    /// The password changes, and Plancia ends somewhere in the middle.
    #[tokio::test]
    async fn a_new_password_halfway() {
        let new = "una password nuova";
        for (changed, resealed) in [(false, false), (true, false), (true, true), (false, true)] {
            let data = Dir::new();
            let f = Fake::new(world(&["/", "/a/", "/a/x=x"]), ALL);
            let pending = Pending::new(&data.0);
            let place = || Place { folders: vec!["/a".into()], ..Place::default() };
            // One of them belongs to a file dragged into the window: that one has a key of its own.
            let pass = Pass::new(&key().unwrap()).unwrap();
            for pass in [None, Some(&pass)] {
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass };
                let id = books.open(&*f, Step::Copy, place()).await.unwrap().id().to_string();
                f.put(&format!("/a/y.{id}.parziale"), &mut &b"mezzo"[..], 5, true, None).await.unwrap()
            }
            pending.foresee(&key().unwrap(), new).unwrap();
            let next = vault::derive(new, &vault::new_kdf().unwrap()).unwrap();
            let now = if changed { next } else { key().unwrap() };
            if resealed {
                pending.reseal(&key().unwrap(), &now)
            }
            drop(pending);
            let pending = Pending::new(&data.0);
            pending.catch_up(new, &now);
            assert!(!fs::read_to_string(data.0.join("in-corso.json")).unwrap().contains("\"next\":\""));
            for _ in 0..2 {
                pending.clean_there(&*f, &now, "s", |_| true, |_| {}).await;
                pending.later()
            }
            assert_eq!((pending.count(), f.world()), (0, world(&["/", "/a/", "/a/x=x"])), "{changed} {resealed}")
        }
    }
    /// The states a file moved aside can be found in. `#` stands for the number of the operation.
    #[tokio::test]
    async fn the_earlier_file_comes_back() {
        for (there, want, told) in [
            (&["/a/x.#.prima=vecchio", "/a/x.#.parziale=nuovo"][..], &["/a/x=vecchio"][..], false),
            (&["/a/x=nuovo", "/a/x.#.prima=vecchio"], &["/a/x=nuovo"], false),
            // Somebody has put another file there. What is only temporary goes in any case.
            (
                &["/a/x=altrui", "/a/x.#.prima=vecchio", "/a/x.#.parziale=nuovo", "/a/y.#.parziale=z"],
                &["/a/x=altrui", "/a/x.#.prima=vecchio"],
                true,
            ),
            // A folder was moved aside: nobody has agreed to lose that.
            (
                &["/a/x=nuovo", "/a/x.#.prima/", "/a/x.#.prima/tesi=anni"],
                &["/a/x=nuovo", "/a/x.#.prima/tesi=anni"],
                true,
            ),
            // Two operations were at it: either of them can be the only one with its content.
            (
                &["/a/x.#.prima=vecchio", "/a/x.fedcba98.prima=altro", "/a/x.y.fedcba98.prima=y"],
                &["/a/x.#.prima=vecchio", "/a/x.fedcba98.prima=altro", "/a/x.y.fedcba98.prima=y"],
                true,
            ),
        ] {
            let data = Dir::new();
            let pending = Pending::new(&data.0);
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let place = Place { folders: vec!["/a".into()], ..Place::default() };
            let f = Fake::new(world(&["/", "/a/"]), ALL);
            let id = books.open(&*f, Step::Copy, place).await.unwrap().id().to_string();
            let real = |l: &[&str]| {
                let l: Vec<String> = ["/", "/a/"].iter().chain(l).map(|t| t.replace('#', &id)).collect();
                world(&l.iter().map(|t| &**t).collect::<Vec<_>>())
            };
            f.set(real(there));
            let news = opened(&pending, &*f).await;
            assert_eq!(files(&f.world()), files(&real(want)));
            assert_eq!((news.contains(".prima"), pending.count()), (told, 0), "{news}")
        }
        // A server that renames by linking and unlinking stops in between: both names are the same file.
        for (twins, want) in [(["x", "x.#.prima"], "vecchio"), (["x", "x.#.parziale"], "nuovo")] {
            let data = Dir::new();
            let pending = Pending::new(&data.0);
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let f = Fake::new(world(&["/", "/a/"]), ALL);
            let place = Place { folders: vec!["/a".into()], ..Place::default() };
            let id = books.open(&*f, Step::Copy, place).await.unwrap().id().to_string();
            let at = |n: &str| format!("/a/{}", n.replace('#', &id));
            let mut w = world(&["/", "/a/", "/a/1=vecchio", "/a/2=nuovo"]);
            w.insert(at("x.#.prima"), w["/a/1"].clone());
            w.insert(at("x.#.parziale"), w["/a/2"].clone());
            w.insert(at("x"), w[&at(twins[1])].clone());
            w.retain(|p, _| p != "/a/1" && p != "/a/2");
            f.set(w);
            let news = opened(&pending, &*f).await;
            assert_eq!(files(&f.world()), [("/a/x".to_string(), want.to_string())]);
            assert!(!news.contains(".prima") && pending.count() == 0, "{news}")
        }
    }
    /// Windows opens the folder a session starts in only for itself. Every operation there ends with a file of its own, and
    /// only the last one has to look whether it is really gone: a drag is as many operations as it has files.
    #[tokio::test]
    async fn a_folder_somebody_has_open() {
        let data = Dir::new();
        let pending = Pending::new(&data.0);
        let f = Fake::new(world(&["/", "/a/", "/c/"]), Can { watched: true, ..ALL });
        let go = async |session: &str, folders: &[&str]| {
            let books = Books { pending: &pending, session: session.into(), key: &key, pass: None };
            let place = Place { folders: folders.iter().map(|d| d.to_string()).collect(), ..Place::default() };
            let op = books.open(&*f, Step::Copy, place).await.unwrap();
            let id = op.id().to_string();
            op.close(&*f, folders).await;
            id
        };
        for _ in 0..3 {
            go("s", &["/a"]).await;
        }
        assert_eq!(pending.count(), 1);
        // Another folder, another customer, and two at once: each of them waits for itself.
        go("s", &["/c"]).await;
        go("t", &["/a"]).await;
        let last = go("s", &["/a", "/c"]).await;
        assert_eq!((pending.count(), f.world().len()), (4, 3));
        // As long as it is too early nobody looks, except once in a new tab: the server may have been down meanwhile.
        assert_eq!((looked(&pending, &*f).await, pending.count()), (String::new(), 4));
        let tab = Mutex::default();
        f.w.lock().unwrap().extend(world(&[&format!("/c/{MARKER}0123abcd.{last}{PARTIAL}=plancia")]));
        assert!(pending.turn("s", &tab).is_some());
        assert_eq!((looked(&pending, &*f).await, pending.count(), f.world().len()), (String::new(), 4, 3));
        pending.tried(&tab);
        go("s", &["/a", "/c"]).await;
        assert!(pending.turn("s", &tab).is_none());
        drop(pending);
        // The server has lost its power: its file is there again, and nobody has to know. What was a copy is another matter.
        for (name, told) in [("plancia-prova-0123abcd", false), ("0123abcd", true)] {
            let back = format!("/c/{name}.{last}{PARTIAL}");
            f.w.lock().unwrap().extend(world(&[&format!("{back}=plancia")]));
            let pending = Pending::new(&data.0);
            let news = looked(&pending, &*f).await;
            assert_eq!((news.contains("si era interrotta"), f.world().len()), (told, 3), "{news}");
        }
        let pending = Pending::new(&data.0);
        assert_eq!(opened(&pending, &*f).await, "");
        // The one of the other customer waits for him.
        assert_eq!(pending.count(), 1)
    }
    /// An entry that only waits goes in any case: also if its folder has gone meanwhile, or the session leads elsewhere.
    /// And of many folders only the one that somebody had open is looked at.
    #[tokio::test]
    async fn an_entry_that_only_waits_goes() {
        for what in ["resta", "cartella", "altrove"] {
            let data = Dir::new();
            let pending = Pending::new(&data.0);
            let f = Fake::new(world(&["/", "/a/", "/a/1/", "/a/2/", "/c/"]), Can { watched: true, ..ALL });
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let folders = ["/a", "/a/1", "/a/2", "/c"].map(String::from).into();
            let op = books.open(&*f, Step::Copy, Place { folders, ..Place::default() }).await.unwrap();
            op.close(&*f, &["/a/1"]).await;
            match what {
                "cartella" => drop(f.w.lock().unwrap().remove("/a/1")),
                "altrove" => *f.place.lock().unwrap() = "altrove".into(),
                _ => {}
            }
            pending.later();
            let was = f.steps();
            assert_eq!((looked(&pending, &*f).await, pending.count()), (String::new(), 0), "{what}");
            assert_eq!(f.steps() - was, usize::from(what != "altrove") + usize::from(what == "cartella"), "{what}")
        }
    }
    /// The server has been down, and what had gone is there again. A new tab connects while somebody is at work and can't
    /// look: then the next operation must not say that the last one is over.
    #[tokio::test]
    async fn a_look_that_has_to_wait() {
        let data = Dir::new();
        let pending = Pending::new(&data.0);
        let f = Fake::new(world(&["/", "/a/"]), Can { watched: true, ..ALL });
        let go = async || {
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let place = Place { folders: vec!["/a".into()], ..Place::default() };
            let op = books.open(&*f, Step::Copy, place).await.unwrap();
            let id = op.id().to_string();
            op.close(&*f, &["/a"]).await;
            id
        };
        let back = world(&[&format!("/a/{MARKER}01234567.{}{PARTIAL}=plancia", go().await)]);
        f.w.lock().unwrap().extend(back);
        let busy = pending.work("s").await;
        assert!(pending.turn("s", &Mutex::default()).is_none());
        go().await;
        drop(busy);
        assert_eq!((opened(&pending, &*f).await, f.world().len(), pending.count()), (String::new(), 2, 0))
    }
    /// Two PCs at the same server. One of them has left a second name for a file in use, the other one has stopped after
    /// having moved it aside: then both are the only file, and it gets its name back, whoever comes first.
    #[tokio::test]
    async fn two_second_names_and_no_first() {
        for (order, other) in [([0, 1], false), ([1, 0], false), ([0, 1], true)] {
            let desks = [Dir::new(), Dir::new()];
            let f = Fake::new(world(&["/", "/a/", "/a/1=vecchio", "/a/2=altro"]), ALL);
            let mut w = f.world();
            for (d, from) in desks.iter().zip(["/a/1", if other { "/a/2" } else { "/a/1" }]) {
                let pending = Pending::new(&d.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let place = Place { folders: vec!["/a".into()], ..Place::default() };
                let id = books.open(&*f, Step::Copy, place).await.unwrap().id().to_string();
                w.insert(format!("/a/x.{id}{BEFORE}"), w[from].clone());
            }
            w.retain(|p, _| p != "/a/1" && p != "/a/2");
            f.set(w);
            let mut told = String::new();
            for i in order {
                told += &opened(&Pending::new(&desks[i].0), &*f).await;
                // The other PC may never open this session again.
                assert!(other || f.world().contains_key("/a/x"), "{told}")
            }
            if other {
                // Two different files, and nobody knows which one counts: both stay, and both are named.
                assert_eq!((files(&f.world()).len(), told.matches(BEFORE).count() >= 2), (2, true), "{told}");
                continue;
            }
            assert_eq!(files(&f.world()), [("/a/x".to_string(), "vecchio".to_string())], "{told}")
        }
    }
    /// A move to another disk was over, and that disk has forgotten it all the same: the copy has its temporary name again,
    /// and it is the only one. However it is called, and however much had been settled by then.
    #[tokio::test]
    async fn a_copy_that_loses_its_name() {
        for (name, quiet) in ["sito", "20261231"].iter().flat_map(|n| [(n, false), (n, true)]) {
            let data = Dir::new();
            let (from, to) = (format!("/a/{name}"), format!("/b/{name}"));
            let f = Fake::new(world(&["/", "/a/", "/b/"]), Can { watched: quiet, ..ALL });
            let id = {
                let pending = Pending::new(&data.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let pair = Some((from.clone(), to.clone()));
                let place = Place { folders: vec!["/b".into()], pair, ..Place::default() };
                let op = books.open(&*f, Step::Copy, place).await.unwrap();
                op.step(Step::Delete, 0).unwrap();
                let id = op.id().to_string();
                if quiet {
                    op.close(&*f, &["/a"]).await;
                }
                id
            };
            let draft = partial(&to, &id);
            let marker = |d: &str| format!("{d}/{MARKER}01234567.{id}{PARTIAL}=plancia");
            let l = [format!("{draft}/"), format!("{draft}/tesi=anni"), marker("/a"), marker("/b")];
            f.w.lock().unwrap().extend(world(&l.each_ref().map(|t| &**t)));
            let told = opened(&Pending::new(&data.0), &*f).await;
            assert_eq!(files(&f.world()), [(format!("{to}/tesi"), "anni".to_string())], "{name} {quiet}: {told}");
            assert!(!data.0.join(LIST).exists() && (!quiet || told.is_empty()), "{told}")
        }
    }
    /// All went well, and later the user goes on with what he has moved. The second look has nothing to say about that.
    #[tokio::test]
    async fn a_move_looked_at_twice() {
        let data = Dir::new();
        let pending = Pending::new(&data.0);
        let f = Fake::new(world(&["/", "/a/", "/b/", "/b/sito=copia"]), ALL);
        {
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let pair = Some(("/a/sito".to_string(), "/b/sito".to_string()));
            let place = Place { folders: vec!["/b".into()], pair, ..Place::default() };
            books.open(&*f, Step::Copy, place).await.unwrap().step(Step::Delete, 0).unwrap();
        }
        assert_eq!((looked(&pending, &*f).await, pending.count()), (String::new(), 1));
        f.set(world(&["/", "/a/", "/a/sito=un altro", "/b/", "/b/sito-2026=copia"]));
        pending.later();
        assert_eq!((looked(&pending, &*f).await, pending.count(), f.world().len()), (String::new(), 0, 5))
    }
    /// Which of two files counts is up to the user. If the clean-up stops right after having removed what was only
    /// temporary, the next one must not take what is left for the usual case.
    #[tokio::test]
    async fn an_earlier_file_that_is_up_to_the_user() {
        // With the second name what is temporary has a shorter one, or it would be longer than names can be.
        for (name, n) in ["x", &"n".repeat(239)].iter().flat_map(|name| (1..16).map(move |n| (name, n))) {
            let data = Dir::new();
            let f = Fake::new(world(&["/", "/a/", &format!("/a/{name}=altrui")]), ALL);
            let id = {
                let pending = Pending::new(&data.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let place = Place { folders: vec!["/a".into()], ..Place::default() };
                books.open(&*f, Step::Copy, place).await.unwrap().id().to_string()
            };
            let before = format!("/a/{name}.{id}.prima");
            let left = [format!("{before}=vecchio"), format!("{}=nuovo", partial(&format!("/a/{name}"), &id))];
            f.w.lock().unwrap().extend(world(&left.each_ref().map(|t| &**t)));
            f.break_at(n, Way::CrashAfter);
            let mut told = {
                let (pending, said, k) = (Pending::new(&data.0), Mutex::new(String::new()), key().unwrap());
                tokio::select! {
                    () = pending.clean_there(&*f, &k, "s", |_| true, |m| *said.lock().unwrap() += &m) => {}
                    () = f.crash() => {}
                }
                said.into_inner().unwrap()
            };
            f.repair();
            told += &opened(&Pending::new(&data.0), &*f).await;
            assert!(told.contains(&before), "{n}: {told}");
            assert_eq!(f.world().keys().collect::<Vec<_>>(), ["/", "/a", &format!("/a/{name}"), &before], "{n}")
        }
    }
    /// Folders shared by a virtual machine and some network disks don't know that. /proc stands for them.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_that_can_not_be_settled() {
        assert!(fs::File::open("/proc/self").unwrap().sync_all().is_err(), "la prova non dice niente");
        settle_folder(Path::new("/proc/self")).unwrap();
        assert!(settle_folder(Path::new("/manca")).is_err())
    }
    /// After its power cut the server comes back without the second disk, and later the disk is there again. The folder
    /// where it belongs is missing meanwhile, or empty.
    #[tokio::test]
    async fn a_disk_of_the_server_that_comes_back_later() {
        for empty in [false, true] {
            let data = Dir::new();
            let f = Fake::new(world(&["/", "/b/", "/a/", "/b/conf=mio"]), Can { replace: false, ..ALL });
            let pending = Pending::new(&data.0);
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let place = Place { folders: vec!["/b".into(), "/a".into()], ..Place::default() };
            let id = books.open(&*f, Step::Copy, place).await.unwrap().id().to_string();
            let (left, back) = (format!("/a/y.{id}.parziale"), format!("/b/conf.{id}.prima"));
            f.set(world(if empty { &["/", "/a/", "/b/"][..] } else { &["/", "/a/"] }));
            f.w.lock().unwrap().extend(world(&[&format!("{left}=mezzo")]));
            // A folder that is missing says enough, an empty one is on another disk than before.
            f.elsewhere.store(empty, SeqCst);
            // What is reachable is put in order all the same, and the user is told once.
            assert!(opened(&pending, &*f).await.contains("si era interrotta"));
            assert_eq!((pending.count(), f.world().contains_key(&left)), (1, false));
            assert_eq!(opened(&pending, &*f).await, "");
            f.set(world(&["/", "/a/", "/b/", &format!("{back}=mio")]));
            f.elsewhere.store(false, SeqCst);
            opened(&pending, &*f).await;
            assert_eq!((pending.count(), files(&f.world())), (0, files(&world(&["/b/conf=mio"]))))
        }
    }
    /// Plancia ends during the clean-up: whatever it had to say is said now or the next time.
    #[tokio::test]
    async fn news_of_a_clean_up_that_is_stopped() {
        for n in 1.. {
            let data = Dir::new();
            let f = Fake::new(world(&["/", "/a/", "/a/conf=mez", "/a/conf.bak-1=vecchio testo"]), ALL);
            let id = {
                let pending = Pending::new(&data.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let (was, now) = (vec![digest(b"vecchio testo")], digest(b"nuovo testo"));
                let files = vec!["/a/conf".into(), "/a/conf.bak-1".into()];
                let edit = Place { files, was, now, ..Place::default() };
                drop(books.open(&*f, Step::Edit, edit).await.unwrap());
                let place = Place { folders: vec!["/a".into()], ..Place::default() };
                books.open(&*f, Step::Copy, place).await.unwrap().id().to_string()
            };
            f.w.lock()
                .unwrap()
                .extend(world(&[&format!("/a/film.{id}.parziale/"), &format!("/a/film.{id}.parziale/1=1")]));
            let base = f.steps();
            f.break_at(base + n, Way::Crash);
            let (said, k) = (Mutex::new(String::new()), key().unwrap());
            {
                let pending = Pending::new(&data.0);
                tokio::select! {
                    () = pending.clean_there(&*f, &k, "s", |_| true, |m| *said.lock().unwrap() += &m) => {}
                    () = f.crash() => {}
                }
            }
            let over = f.repair() < base + n;
            let told = said.into_inner().unwrap() + &opened(&Pending::new(&data.0), &*f).await;
            assert!(told.contains("conf.bak-1") && told.contains("si era interrotta"), "{n}: {told}");
            if over {
                break;
            }
        }
    }
    #[tokio::test]
    async fn the_editor_stopped_anywhere() {
        let l = ["/", "/a/", "/a/conf=vecchio testo@640"];
        for keep in [true, false] {
            for can in [ALL, Can { watched: true, ..ALL }, Can { settle: false, ..ALL }] {
                let go = work(move |_, books, r| {
                    Box::pin(async move {
                        let m = r.stat("/a/conf").await?.map_or(0, |e| e.mtime);
                        write_text(&**r, books, "/a/conf", "nuovo", m, keep).await.map(|v| v.to_string())
                    })
                });
                let make = || Fake::new(world(&l), can);
                let f = make();
                let told = once(&f, &Yes::default(), &go).await.unwrap();
                let w = files(&f.world());
                assert_eq!((w.len(), told.contains(".bak-")), if keep { (2, true) } else { (1, false) });
                assert!(w.contains(&("/a/conf".into(), "nuovo".into())));
                // The earlier content is in the file or in the copy, and the user knows where the copy is.
                let check = |a: &World, b: &World, told: &str| {
                    let now = files(b);
                    let main = &now.iter().find(|f| f.0 == "/a/conf").ok_or("sparito")?.1;
                    let copies: Vec<_> = now.iter().filter(|f| f.0 != "/a/conf").collect();
                    if main != "nuovo" && main != "vecchio testo" {
                        let ok = copies.iter().any(|c| c.1 == "vecchio testo" && told.contains(&c.0));
                        return if ok { Ok(()) } else { Err("perso".into()) };
                    }
                    let known = copies.iter().all(|c| c.1 == "vecchio testo" && (keep || told.contains(&c.0)));
                    if copies.len() > 1 || !known {
                        return Err(format!("copie: {copies:?}"));
                    }
                    sound(a, a, told, &[])
                };
                every_stop(make, &WAYS, &go, check).await.unwrap();
                if !can.settle {
                    every_stop(make, &[Way::Late], &go, check).await.unwrap();
                }
            }
        }
    }
    /// A server that promises nothing.
    const POOR: Can = Can { settle: false, ..ALL };
    async fn save(pending: &Arc<Pending>, f: &Fake, file: &str, text: &str, keep: bool) {
        let books = Books { pending, session: "s".into(), key: &key, pass: None };
        let m = f.stat(file).await.unwrap().unwrap().mtime;
        write_text(f, &books, file, text, m, keep).await.unwrap();
    }
    fn put(w: &mut World, path: &str, text: &str, mtime: i64) {
        let t = w.get_mut(path).unwrap();
        (t.what, t.mtime) = (What::File(text.into()), mtime)
    }
    /// The save went well. Whatever somebody has done with the file afterwards, nothing is written and nobody is told that
    /// something was interrupted.
    #[tokio::test]
    async fn after_a_good_save() {
        let acts: [(&str, fn(&mut World)); 7] = [
            ("due", |_| {}),
            // Typed, undone and saved.
            ("uno", |_| {}),
            ("due", |w| put(w, "/a/conf", "uno", 5000)),
            ("due", |w| put(w, "/a/conf", "tre", 5000)),
            ("due", |w| put(w, "/a/conf", "versione di git", 1)),
            ("due", |w| drop(w.remove("/a/conf"))),
            ("due", |w| {
                w.insert("/a/conf".into(), Thing { what: What::Pipe, mtime: 5000, ..w["/a/conf"].clone() });
            }),
        ];
        for (i, (text, act)) in acts.into_iter().enumerate() {
            for (keep, file) in [(false, "/a/conf"), (true, "/a/conf"), (false, "/l")] {
                let (data, f) = (Dir::new(), Fake::new(world(&["/", "/l>/a/conf", "/a/", "/a/conf=uno"]), POOR));
                save(&Pending::new(&data.0), &f, file, text, keep).await;
                act(&mut f.w.lock().unwrap());
                let was = f.world();
                let told = opened(&Pending::new(&data.0), &*f).await;
                assert_eq!((&*told, f.world(), names(&data.0)), ("", was, vec![]), "{i}, {file}")
            }
        }
        // It can't be read just now: that isn't damage either.
        for n in 1.. {
            let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/conf=uno"]), POOR));
            save(&Pending::new(&data.0), &f, "/a/conf", "due", false).await;
            let (was, base) = (f.world(), f.steps());
            f.break_at(base + n, Way::Error);
            let pending = Pending::new(&data.0);
            assert_eq!((&*looked(&pending, &*f).await, f.world(), pending.count()), ("", was, 1), "{n}");
            if f.repair() < base + n {
                break;
            }
        }
    }
    /// A power cut of the server after the save: only this PC still has the earlier text. Plancia can end during this too.
    #[tokio::test]
    async fn a_save_that_the_server_has_lost() {
        for (keep, n) in [false, true].into_iter().flat_map(|keep| (1..20).map(move |n| (keep, n))) {
            let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/conf=uno"]), POOR));
            save(&Pending::new(&data.0), &f, "/a/conf", "due", keep).await;
            for t in f.w.lock().unwrap().values_mut().filter(|t| t.what != What::Folder) {
                t.what = What::File(b"\0".into())
            }
            f.break_at(f.steps() + n, Way::CrashAfter);
            let mut told = String::new();
            {
                let pending = Pending::new(&data.0);
                tokio::select! { t = looked(&pending, &*f) => told = t, () = f.crash() => {} }
            }
            f.repair();
            told += &opened(&Pending::new(&data.0), &*f).await;
            let now = files(&f.world());
            let back: Vec<_> = now.iter().filter(|f| f.1 == "uno").collect();
            assert!(back.len() == 1 && told.contains(&back[0].0), "{n}: {told} {now:?}");
            assert_eq!((now.len(), names(&data.0)), (if keep { 3 } else { 2 }, vec![]), "{n}")
        }
    }
    /// Two saves within a minute, and the server has lost both: what was saved first is nowhere else.
    #[tokio::test]
    async fn two_saves_that_the_server_has_lost() {
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/conf=uno", "/a/altro=x"]), POOR));
        let pending = Pending::new(&data.0);
        for (file, text) in [("/a/conf", "due"), ("/a/altro", "y"), ("/a/conf", "tre")] {
            save(&pending, &f, file, text, false).await
        }
        // One entry for each file, and its text.
        assert_eq!((pending.count(), names(&data.0).len()), (2, 3));
        drop(pending);
        put(&mut f.w.lock().unwrap(), "/a/conf", "uno", 1);
        let told = opened(&Pending::new(&data.0), &*f).await;
        let now = files(&f.world());
        assert!(now.iter().any(|f| f.1 == "due" && told.contains(&f.0)), "{told} {now:?}")
    }
    /// As long as the server may still lose the new text, the earlier one stays here.
    #[tokio::test]
    async fn a_save_is_kept_for_a_while() {
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/conf=uno"]), POOR));
        let pending = Pending::new(&data.0);
        save(&pending, &f, "/a/conf", "due", false).await;
        for _ in 0..2 {
            assert_eq!((&*looked(&pending, &*f).await, pending.count()), ("", 1))
        }
        pending.later();
        assert_eq!((&*looked(&pending, &*f).await, pending.count()), ("", 0))
    }
    /// The earlier text can be large: it is written once, and not again with every step of every operation. It goes with its
    /// entry, and also if Plancia has ended between the two.
    #[tokio::test]
    async fn the_earlier_text_has_a_file_of_its_own() {
        let text = "segreto ".repeat(100_000);
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", &format!("/a/conf={text}")]), POOR));
        let pending = Pending::new(&data.0);
        save(&pending, &f, "/a/conf", "due", false).await;
        let list = data.0.join(LIST);
        assert!(fs::metadata(&list).unwrap().len() < 4000);
        let own = names(&data.0).into_iter().find(|n| n != LIST).unwrap();
        let sealed = fs::read_to_string(data.0.join(&own)).unwrap();
        assert!(!sealed.contains("segreto") && !sealed.contains(&B64.encode("segreto segreto ")[..16]));
        // A new password doesn't concern it.
        let other = Unlocked::from_raw(&[9; 32], Kdf { salt: "BBBB".into(), ..key().unwrap().kdf.clone() });
        pending.reseal(&key().unwrap(), &other);
        drop(pending);
        for n in [".in-corso.json.77.tmp", &format!(".{own}.77.tmp"), "in-corso.json.0123abcd"] {
            fs::write(data.0.join(n), "x").unwrap()
        }
        let pending = Pending::new(&data.0);
        assert_eq!(names(&data.0), [LIST, &own]);
        put(&mut f.w.lock().unwrap(), "/a/conf", "d", 1002);
        pending.clean_there(&*f, &other, "s", |_| true, |_| {}).await;
        assert!(files(&f.world()).iter().any(|f| f.1 == text) && names(&data.0).is_empty());
        // That of an entry from a newer version isn't ours to remove.
        drop(pending);
        fs::write(&list, json!([{ "id": "0123abcd", "step": "stream" }]).to_string()).unwrap();
        fs::write(data.0.join("in-corso.json.0123abcd"), "x").unwrap();
        drop(Pending::new(&data.0));
        assert_eq!(names(&data.0).len(), 2)
    }
    /// The session leads to another server by now: there the same paths belong to others.
    #[tokio::test]
    async fn the_same_session_on_another_server() {
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/conf=uno"]), POOR));
        {
            let pending = Pending::new(&data.0);
            save(&pending, &f, "/a/conf", "due", false).await;
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let place = Place { folders: vec!["/a".into()], ..Place::default() };
            let id = books.open(&*f, Step::Copy, place).await.unwrap().id().to_string();
            f.w.lock().unwrap().extend(world(&[&format!("/a/x.{id}.parziale=mezzo")]))
        }
        put(&mut f.w.lock().unwrap(), "/a/conf", "d", 1002);
        let was = f.world();
        *f.place.lock().unwrap() = "altrove".into();
        let pending = Pending::new(&data.0);
        let told = opened(&pending, &*f).await;
        // Nothing was left by a save that went well.
        assert!(told.contains("/a si era interrotta") && !told.contains("conf"), "{told}");
        assert_eq!((&*opened(&pending, &*f).await, f.world(), pending.count()), ("", was, 2));
        *f.place.lock().unwrap() = String::new();
        let told = opened(&pending, &*f).await;
        assert!(told.contains(".bak-") && files(&f.world()).len() == 2 && pending.count() == 0, "{told}")
    }
    /// Two customers can have a server at the same address. What was left at one of them isn't looked for at the other,
    /// where the same path is another file, and it isn't forgotten there either.
    #[tokio::test]
    async fn the_same_address_at_another_customer() {
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/x=altrui"]), ALL));
        *f.place.lock().unwrap() = "qui".into();
        let pending = Pending::new(&data.0);
        {
            let books = Books { pending: &pending, session: "cliente A".into(), key: &key, pass: None };
            for step in [Step::Copy, Step::Edit] {
                let place = Place {
                    folders: vec!["/a".into()],
                    files: vec!["/a/x".into(), "/a/x.bak-1".into()],
                    was: vec!["prima".into()],
                    ..Place::default()
                };
                books.open(&*f, step, place).await.unwrap();
            }
        }
        let was = f.world();
        for _ in 0..2 {
            pending.clean_there(&*f, &key().unwrap(), "cliente B", |_| true, |t| panic!("{t}")).await;
            pending.later()
        }
        assert_eq!((f.world(), pending.count()), (was, 2))
    }
    /// A folder that will never come back keeps the entry, and with it an earlier file that is up to the user.
    #[tokio::test]
    async fn no_notice_comes_twice() {
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/x=altrui"]), ALL));
        {
            let pending = Pending::new(&data.0);
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let place = Place { folders: vec!["/a".into(), "/tolta".into()], ..Place::default() };
            let id = books.open(&*f, Step::Copy, place).await.unwrap().id().to_string();
            let left = [format!("/a/x.{id}.prima=vecchio"), format!("/a/x.{id}.parziale=nuovo")];
            f.w.lock().unwrap().extend(world(&left.each_ref().map(|t| &**t)))
        }
        let told = looked(&Pending::new(&data.0), &*f).await;
        assert!(told.contains(".prima") && told.contains("si era interrotta"), "{told}");
        for _ in 0..2 {
            assert_eq!(opened(&Pending::new(&data.0), &*f).await, "")
        }
        // Nor can one find out from the digests what it was about.
        let t = fs::read_to_string(data.0.join(LIST)).unwrap();
        assert!(t.contains("\"said\":[\"") && told.lines().all(|l| !t.contains(&digest(l.as_bytes()))))
    }
    /// What the server still owes would appear after the clean-up: until that is over nobody looks.
    #[tokio::test]
    async fn an_entry_whose_server_still_owes_an_answer() {
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/"]), POOR));
        let pending = Pending::new(&data.0);
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let place = Place { folders: vec!["/a".into()], ..Place::default() };
        let op = books.open(&*f, Step::Copy, place).await.unwrap();
        f.break_at(1, Way::Late);
        f.put(&format!("/a/x.{}.parziale", op.id()), &mut &b"mezzo"[..], 5, true, None).await.unwrap_err();
        op.close(&*f, &[]).await;
        assert_eq!((&*looked(&pending, &*f).await, f.steps(), pending.count()), ("", 1, 1));
        f.repair();
        pending.later();
        assert!(looked(&pending, &*f).await.contains("si era interrotta"));
        assert_eq!((f.world(), pending.count()), (world(&["/", "/a/"]), 0))
    }
    /// The editor was stopped halfway, and the disk with the file isn't there yet.
    #[tokio::test]
    async fn a_file_of_the_editor_that_comes_back_later() {
        let (data, f) = (Dir::new(), Fake::new(world(&["/", "/a/", "/a/conf=mez", "/a/conf.bak-1=vecchio"]), ALL));
        let w = f.world();
        let pending = Pending::new(&data.0);
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let (was, now) = (vec![digest(b"vecchio")], digest(b"nuovo"));
        let place = Place { files: vec!["/a/conf".into(), "/a/conf.bak-1".into()], was, now, ..Place::default() };
        drop(books.open(&*f, Step::Edit, place).await.unwrap());
        f.set(world(&["/"]));
        assert_eq!((&*opened(&pending, &*f).await, pending.count()), ("", 1));
        f.set(w);
        assert!(opened(&pending, &*f).await.contains("/a/conf.bak-1") && pending.count() == 0)
    }
    /// An upload in place had written down which folders it would make, and was stopped. Those it has made go again. If it
    /// didn't get that far and the user makes one himself, that one stays.
    #[tokio::test]
    async fn a_folder_of_the_user() {
        let pc = Dir::new();
        fs::create_dir_all(pc.0.join("log/app")).unwrap();
        fs::write(pc.0.join("log/app/1"), "1").unwrap();
        let mut met = [0, 0];
        for n in 1.. {
            let (data, f) = (Dir::new(), Fake::new(world(&["/", "/c/"]), Can { drafts: false, ..ALL }));
            f.break_at(n, Way::Crash);
            {
                let (pending, yes) = (Pending::new(&data.0), Yes::default());
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let job = crate::transfer::Job { front: &yes, stop: f.stop.clone() };
                let l = vec![pc.0.join("log")];
                tokio::select! {
                    _ = crate::transfer::upload(&job, &books, &*f, l, "/c") => {}
                    () = f.crash() => {}
                }
            }
            if f.repair() < n {
                break;
            }
            if !data.0.join(LIST).exists() || !files(&f.world()).is_empty() {
                continue;
            }
            let ours = f.world().contains_key("/c/log");
            if !ours {
                f.w.lock().unwrap().extend(world(&["/c/log/"]))
            }
            let pending = Pending::new(&data.0);
            let told = opened(&pending, &*f).await;
            assert_eq!((f.world().contains_key("/c/log"), pending.count()), (!ours, 0), "{n}");
            assert!(!ours || !told.contains("La cartella"), "{n}: {told}");
            met[usize::from(ours)] += 1
        }
        assert!(met[0] > 1 && met[1] > 1, "{met:?}")
    }
    #[tokio::test]
    async fn a_name_too_long_to_move_aside() {
        let data = Dir::new();
        let pending = Pending::new(&data.0);
        let op = pending.open_local(vec![]).unwrap();
        let long = format!("/a/{}=x", "l".repeat(250));
        let f = Fake::new(world(&["/", "/a/", &long, "/a/n=n"]), ALL);
        let to = long.trim_end_matches("=x");
        assert!(matches!(
            crate::files::swap(&*f, &op, "/a/n", to, &Entry::default()).await,
            Err(Stuck::Refused { .. })
        ));
        assert_eq!(f.world(), world(&["/", "/a/", &long, "/a/n=n"]))
    }
}
