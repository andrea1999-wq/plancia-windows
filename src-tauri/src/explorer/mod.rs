//! Files for a folder of this PC that is on the screen in Explorer: pasted there, or dragged in.
//!
//! Explorer could write them by itself, reading them from us. But it empties a file that is already there before it has
//! the new one, and deletes it if the user stops halfway. After a power cut a file can have its full length and only
//! zeros inside. So Explorer gets only a marker: a file of one byte, with a name nobody else uses. Where that appears is
//! the folder. Explorer is then told that the user has given up, which makes it remove the marker without a word, and
//! the files are downloaded there like all others.
#![cfg_attr(not(windows), allow(dead_code))]
use crate::{
    app::{App, heavy},
    clash::{Clash, Want},
    jobs::Held,
    pending::{Op, PARTIAL, Pending, nowhere},
    transfer::{Front, Progress, Question, Window},
    vault,
};
use async_trait::async_trait;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tauri::{
    Manager, UserAttentionType,
    window::{ProgressBarState, ProgressBarStatus},
};

#[cfg(windows)]
mod drag;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod watch;
#[cfg(windows)]
pub use shell::{drag, offer, ready, start, taken, withdraw};

#[cfg(not(windows))]
mod nothing {
    use super::Held;
    pub fn start() {}
    pub fn ready() -> bool {
        false
    }
    /// False: the text has to go to the clipboard in the usual way.
    pub fn offer(_: Held) -> bool {
        false
    }
    pub fn taken() -> bool {
        false
    }
    pub fn withdraw() -> std::thread::JoinHandle<bool> {
        std::thread::spawn(|| true)
    }
    pub async fn drag(_: Held, _: Option<Vec<u8>>) -> Option<&'static str> {
        None
    }
}
#[cfg(not(windows))]
pub use nothing::*;

/// Files that have found their folder. The page takes them up from here, so that they run like everything else in their
/// tab: with its progress, its button to stop and its messages.
pub struct Landing {
    pub held: Held,
    pub folder: PathBuf,
}
static LANDED: Mutex<Vec<(String, Landing)>> = Mutex::new(vec![]);
pub fn take(id: &str) -> Option<Landing> {
    let mut l = LANDED.lock().unwrap();
    let i = l.iter().position(|x| x.0 == id)?;
    Some(l.remove(i).1)
}
fn land(app: &App, held: Held, folder: PathBuf) {
    let id = uuid::Uuid::new_v4().to_string();
    let told = serde_json::json!({ "id": id, "tab": held.tab, "folder": folder.display().to_string() });
    let mut l = LANDED.lock().unwrap();
    // A tab closed before its turn came never fetches them.
    let (stay, gone) = l.drain(..).partition(|x| app.tabs.lock().unwrap().contains_key(&x.1.held.tab));
    *l = stay;
    let gone: Vec<(String, Landing)> = gone;
    gone.into_iter().for_each(|x| drop(Kept::new(x.1.held)));
    l.push((id, Landing { held, folder }));
    drop(l);
    app.send("main", "landed", told)
}

/// Explorer's window is in front of ours, and nobody would see a question or that something is going on.
pub struct Behind(pub Window);
impl Behind {
    fn main(&self) -> Option<tauri::WebviewWindow> {
        self.0.app.h.get_webview_window("main")
    }
    /// Somebody has to answer.
    fn come(&self) {
        if let Some(w) = self.main() {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }
    /// The button in the taskbar asks for attention: something has gone wrong.
    pub fn call_over(&self) {
        if let Some(w) = self.main() {
            let _ = w.request_user_attention(Some(UserAttentionType::Informational));
        }
    }
}
#[async_trait]
impl Front for Behind {
    async fn ask(&self, q: Question) -> Result<bool, String> {
        self.come();
        self.0.ask(q).await
    }
    async fn choose(&self, at: &str, l: &[Clash]) -> Result<Option<Vec<Want>>, String> {
        self.come();
        self.0.choose(at, l).await
    }
    fn server(&self) -> String {
        self.0.server()
    }
    fn show(&self, p: Progress<'_>) {
        if let Some(w) = self.main() {
            let _ = w.set_progress_bar(ProgressBarState {
                status: Some(ProgressBarStatus::Normal),
                progress: Some(share(&p)),
            });
        }
        self.0.show(p)
    }
}
impl Drop for Behind {
    fn drop(&mut self) {
        if let Some(w) = self.main() {
            let _ = w.set_progress_bar(ProgressBarState { status: Some(ProgressBarStatus::None), progress: None });
        }
    }
}
/// How much of the whole is done, out of a hundred: every file counts the same.
fn share(p: &Progress<'_>) -> u64 {
    let (n, of) = (p.n.max(1) as f64, p.of.max(1) as f64);
    let here = if p.total == 0 { 0. } else { (p.done as f64 / p.total as f64).min(1.) };
    ((n - 1. + here) / of * 100.).clamp(0., 100.) as u64
}

/// A marker that hasn't appeared this long after its name was given away won't any more.
const LIFE: Duration = Duration::from_secs(60);
/// Explorer removes it at most this long after it has been told to give up. After that it is up to us.
const REMOVED: Duration = Duration::from_secs(3);
/// How long we go on trying, if its disk has gone or nobody lets us. Then the next start goes on.
const PATIENCE: Duration = Duration::from_secs(600);
/// Plancia is about to end: what hasn't appeared by now isn't waited for.
static ENDING: AtomicBool = AtomicBool::new(false);
static EXPECTED: AtomicUsize = AtomicUsize::new(0);

/// The file that Explorer creates for us.
struct Marker {
    id: String,
    name: String,
    pending: Arc<Pending>,
    /// When its name was given away last.
    given: Mutex<Instant>,
    /// As long as the button is held down it can still be dropped.
    dragged: Arc<AtomicBool>,
    /// Where it has appeared.
    spot: Mutex<Option<PathBuf>>,
    /// The files are on their way to that place: no second answer may send them there again.
    taken: AtomicBool,
    /// Written down from before its name is given away until it is certainly gone: a crash leaves it to the next start.
    /// Without it nobody looks for the marker any more.
    op: Mutex<Option<Op>>,
    /// The folders that were on the screen when it was written down. The marker is nearly always in one of them.
    open: Mutex<Vec<PathBuf>>,
}
impl Marker {
    fn new(pending: &Arc<Pending>, dragged: &Arc<AtomicBool>) -> Result<Arc<Self>, String> {
        let id = vault::hex::<4>()?;
        Ok(Arc::new(Self {
            name: format!("Plancia.{id}{PARTIAL}"),
            id,
            pending: pending.clone(),
            given: Mutex::new(Instant::now()),
            dragged: dragged.clone(),
            spot: Mutex::default(),
            taken: false.into(),
            op: Mutex::default(),
            open: Mutex::default(),
        }))
    }
    fn expected(&self) -> bool {
        self.op.lock().unwrap().is_some()
    }
    /// It has been found, or nobody looks for it any more.
    fn settled(&self) -> bool {
        !self.expected() || self.spot.lock().unwrap().is_some()
    }
    /// Before its name is given away, and once more if it turns up when nobody expected it any longer.
    fn write_down(self: &Arc<Self>, open: Vec<PathBuf>) -> Result<(), String> {
        *self.given.lock().unwrap() = Instant::now();
        let mut op = self.op.lock().unwrap();
        if op.is_none() {
            *op = Some(self.pending.open_marker(self.id.clone(), open.clone())?);
            *self.open.lock().unwrap() = open;
            let me = self.clone();
            EXPECTED.fetch_add(1, SeqCst);
            std::thread::spawn(move || {
                me.tend(LIFE, REMOVED, PATIENCE);
                EXPECTED.fetch_sub(1, SeqCst)
            });
        }
        Ok(())
    }
    fn found(&self, file: PathBuf) {
        let mut spot = self.spot.lock().unwrap();
        // The same folder can be seen in two ways, for example as a shared one: the first is good enough.
        if spot.is_some() {
            return;
        }
        if let (Some(op), Some(folder)) = (&*self.op.lock().unwrap(), file.parent()) {
            // If the disk refuses, only a crash in the next moment would leave something.
            let _ = op.seen(folder);
        }
        *spot = Some(file)
    }
    /// The folder it has appeared in, for the first who asks.
    fn take(&self) -> Option<PathBuf> {
        let folder = self.spot.lock().unwrap().as_ref()?.parent()?.to_path_buf();
        (!self.taken.swap(true, SeqCst)).then_some(folder)
    }
    /// Follows it to its end, and removes it if Explorer hasn't.
    fn tend(&self, life: Duration, removed: Duration, patience: Duration) {
        let waits = || {
            !self.taken.load(SeqCst)
                && (self.dragged.load(SeqCst) || self.given.lock().unwrap().elapsed() < life)
                && !ENDING.load(SeqCst)
        };
        while waits() {
            std::thread::sleep(Duration::from_millis(50))
        }
        let (told, mut refused) = (Instant::now(), false);
        loop {
            std::thread::sleep(if told.elapsed() < removed * 5 { Duration::from_millis(100) } else { removed });
            // Where it has certainly been, a disk that doesn't answer may still have it. Elsewhere it was only possible.
            let spot = self.spot.lock().unwrap().clone();
            let here: Vec<PathBuf> = self.open.lock().unwrap().iter().map(|d| d.join(&self.name)).collect();
            let there: Vec<&PathBuf> = spot.iter().chain(&here).filter(|f| f.symlink_metadata().is_ok()).collect();
            // Its folder may have been deleted since.
            let gone = |f: &PathBuf| nowhere(f) || f.parent().is_some_and(nowhere);
            if there.is_empty() && spot.as_ref().is_none_or(gone) {
                break;
            }
            if told.elapsed() > removed {
                // Explorer has crashed or has been ended, or it isn't allowed to.
                for f in there {
                    if let Err(e) = std::fs::remove_file(f)
                        && e.kind() == std::io::ErrorKind::PermissionDenied
                    {
                        refused = true
                    }
                }
            }
            if told.elapsed() > patience
                || refused && told.elapsed() > removed * 5
                || ENDING.load(SeqCst) && told.elapsed() > removed
            {
                if let (true, Some(f)) = (refused, spot) {
                    self.complain(&f)
                }
                // The entry stays, and the next start looks again.
                if let Some(op) = self.op.lock().unwrap().take() {
                    op.leave();
                    op.finish()
                }
                return;
            }
        }
        if let Some(op) = self.op.lock().unwrap().take() {
            op.finish()
        }
    }
    /// Into some folders everybody may put files, and nobody may take them out again.
    fn complain(&self, file: &Path) {
        #[cfg(not(test))]
        crate::app().notice(
            &crate::tr!(
                "In questa cartella è rimasto un file di Plancia che non si può togliere, puoi ignorarlo: {0}",
                file.display()
            ),
            true,
        );
        #[cfg(test)]
        let _ = file;
    }
}
/// The markers of one copy, or of one drag. Explorer never says about which of them it is asking. It doesn't matter
/// either: all of them stand for the same files, and each place gets these once.
#[derive(Default)]
struct Markers {
    all: Mutex<Vec<Arc<Marker>>>,
    dragged: Arc<AtomicBool>,
}
impl Markers {
    /// For every paste one of its own: two in the same folder would be the same file, and Explorer would ask what to do. In a
    /// drag there is only one place to drop something.
    fn next(
        &self,
        pending: &Arc<Pending>,
        arm: impl FnOnce(&Arc<Marker>) -> Result<(), String>,
    ) -> Result<Arc<Marker>, String> {
        let mut all = self.all.lock().unwrap();
        if let Some(m) = all.last().filter(|m| self.dragged.load(SeqCst) && m.expected()) {
            return Ok(m.clone());
        }
        let m = Marker::new(pending, &self.dragged)?;
        arm(&m)?;
        // Only the last ones can still turn up.
        let n = all.len().saturating_sub(7);
        all.drain(..n);
        all.push(m.clone());
        Ok(m)
    }
    /// The folder that is waiting for the files.
    fn folder(&self, patience: Duration) -> Option<(Arc<Marker>, PathBuf)> {
        let until = Instant::now() + patience;
        loop {
            let all = self.all.lock().unwrap().clone();
            if let Some(x) = all.into_iter().find_map(|m| m.take().map(|f| (m, f))) {
                return Some(x);
            }
            if Instant::now() > until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10))
        }
    }
}
/// Plancia ends: nothing that is waiting for its marker to be removed is left half done.
pub fn finish() {
    // The text can still be pasted afterwards.
    let _ = withdraw().join();
    ENDING.store(true, SeqCst);
    let until = Instant::now() + REMOVED + Duration::from_secs(1);
    while EXPECTED.load(SeqCst) > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50))
    }
}

/// Files to be handed over, on threads of Windows too. Giving up a connection wants to be done where the others live.
#[derive(Clone)]
pub struct Kept(Option<Held>);
impl Kept {
    fn new(held: Held) -> Self {
        Self(Some(held))
    }
    fn get(&self) -> Held {
        self.0.clone().expect("solo alla fine")
    }
}
impl Drop for Kept {
    fn drop(&mut self) {
        if let Some(held) = self.0.take() {
            tauri::async_runtime::spawn(async move { drop(held) });
        }
    }
}

/// Programs that aren't Explorer put what they get in a temporary folder first, and so does Explorer itself for what goes
/// into a ZIP file. Nobody would ever see what we put there. Unless that folder is the one on the screen.
fn reachable(folder: &Path, open: &[PathBuf], temporary: &[PathBuf]) -> bool {
    let plain = |p: &Path| p.canonicalize().unwrap_or(p.into()).to_string_lossy().to_lowercase();
    let here = PathBuf::from(plain(folder));
    !temporary.iter().any(|t| here.starts_with(plain(t))) || open.iter().any(|o| here == Path::new(&plain(o)))
}

/// What can take long is done elsewhere, also where there is no Explorer.
pub async fn put(held: Held) -> bool {
    heavy(move || offer(held)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Dir;
    const SOON: Duration = Duration::from_millis(150);
    const LONG: Duration = Duration::from_secs(20);

    /// As `write_down`, without the thread.
    fn prepared(dir: &Path, open: &[&Path]) -> (Arc<Pending>, Arc<Marker>) {
        let pending = Pending::new(dir);
        let m = Marker::new(&pending, &Arc::default()).unwrap();
        let open: Vec<PathBuf> = open.iter().map(|d| d.to_path_buf()).collect();
        *m.op.lock().unwrap() = Some(pending.open_marker(m.id.clone(), open.clone()).unwrap());
        *m.open.lock().unwrap() = open;
        (pending, m)
    }
    fn create(m: &Marker, folder: &Path) -> PathBuf {
        let file = folder.join(&m.name);
        std::fs::write(&file, "x").unwrap();
        file
    }

    /// Explorer removes its marker: nothing is left, neither there nor in the list.
    #[test]
    fn explorer_does_its_part() {
        let (dir, there) = (Dir::new(), Dir::new());
        let (pending, m) = prepared(&dir.0, &[]);
        let file = create(&m, &there.0);
        m.found(file.clone());
        assert_eq!((m.take().as_deref(), m.take()), (Some(&*there.0), None));
        let f = file.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(SOON);
            std::fs::remove_file(f).unwrap()
        });
        m.tend(LONG, LONG, LONG);
        t.join().unwrap();
        assert!(!m.expected() && !file.exists() && pending.count() == 0)
    }
    /// Explorer has crashed: the marker is removed by us, found or not.
    #[test]
    fn explorer_has_gone() {
        for found in [true, false] {
            let (dir, there) = (Dir::new(), Dir::new());
            let (pending, m) = prepared(&dir.0, &[&there.0]);
            let file = create(&m, &there.0);
            if found {
                m.found(file.clone());
                m.take().unwrap();
            }
            m.tend(Duration::ZERO, SOON, LONG);
            assert!(!file.exists() && pending.count() == 0, "{found}")
        }
    }
    /// Plancia or the PC stops while the marker is there: the next start removes it, also from a folder that wasn't on the
    /// screen, and says nothing about a download that had never begun.
    #[test]
    fn we_have_gone() {
        let (dir, open, other, gone) = (Dir::new(), Dir::new(), Dir::new(), Dir::new());
        for there in [&open.0, &other.0] {
            let (pending, m) = prepared(&dir.0, &[&open.0, &gone.0.join("staccata")]);
            let file = create(&m, there);
            std::fs::write(there.join("mio"), "x").unwrap();
            m.found(file.clone());
            drop((pending, m));
            let again = Pending::new(&dir.0);
            assert_eq!(again.count(), 1);
            again.clean_here();
            assert!(!file.exists() && there.join("mio").exists());
            assert_eq!((again.count(), again.news().len()), (0, 0))
        }
    }
    /// Its disk has gone with it, a stick or a shared folder: that isn't the same as being removed.
    #[test]
    fn its_disk_has_gone() {
        let (dir, disk) = (Dir::new(), Dir::new());
        let (mounted, away) = (disk.0.join("disco"), disk.0.join("altrove"));
        std::fs::create_dir_all(mounted.join("cartella")).unwrap();
        let (pending, m) = prepared(&dir.0, &[]);
        let file = create(&m, &mounted.join("cartella"));
        m.found(file.clone());
        m.take().unwrap();
        std::fs::rename(&mounted, &away).unwrap();
        m.tend(LONG, Duration::from_millis(20), SOON);
        assert_eq!(pending.count(), 1);
        drop((m, pending));
        // At the next start it isn't there yet, and later it is.
        let again = Pending::new(&dir.0);
        again.clean_here();
        assert_eq!(again.count(), 1);
        std::fs::rename(&away, &mounted).unwrap();
        again.clean_here();
        assert!(!file.exists() && again.count() == 0)
    }
    /// It cannot be removed now: the entry stays.
    #[cfg(unix)]
    #[test]
    fn nobody_may_remove_it() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, there) = (Dir::new(), Dir::new());
        let (pending, m) = prepared(&dir.0, &[&there.0]);
        let file = create(&m, &there.0);
        m.found(file.clone());
        let mode = |n| std::fs::set_permissions(&there.0, std::fs::Permissions::from_mode(n)).unwrap();
        mode(0o555);
        let locked = std::fs::write(there.0.join("prova"), "x").is_err();
        m.tend(Duration::ZERO, Duration::from_millis(20), LONG);
        mode(0o755);
        // Root may do everything.
        assert!(!locked || file.exists() && pending.count() == 1)
    }
    /// Two pastes one right after the other: each place gets the files once, whoever is asked first.
    #[test]
    fn two_at_once() {
        let (dir, a, b) = (Dir::new(), Dir::new(), Dir::new());
        let (pending, l) = (Pending::new(&dir.0), Markers::default());
        let none = |_: &Arc<Marker>| Ok(());
        let (m, n) = (l.next(&pending, none).unwrap(), l.next(&pending, none).unwrap());
        assert_ne!(m.name, n.name);
        n.found(create(&n, &b.0));
        assert_eq!(l.folder(SOON).unwrap().1, b.0);
        m.found(create(&m, &a.0));
        assert_eq!(l.folder(SOON).unwrap().1, a.0);
        assert!(l.folder(SOON).is_none())
    }
    /// In one drag the name stays the same however often it is asked, and nobody gives up while the button is down.
    #[test]
    fn one_for_a_drag() {
        let (dir, l) = (Dir::new(), Markers::default());
        let pending = Pending::new(&dir.0);
        l.dragged.store(true, SeqCst);
        let arm = |m: &Arc<Marker>| {
            *m.op.lock().unwrap() = Some(pending.open_marker(m.id.clone(), vec![])?);
            Ok(())
        };
        let (m, n) = (l.next(&pending, arm).unwrap(), l.next(&pending, arm).unwrap());
        assert_eq!(m.name, n.name);
        let t = std::thread::spawn(move || m.tend(Duration::ZERO, SOON, LONG));
        std::thread::sleep(SOON * 2);
        assert!(!t.is_finished() && n.expected());
        l.dragged.store(false, SeqCst);
        t.join().unwrap();
        assert!(!n.expected() && pending.count() == 0)
    }
    #[test]
    fn temporary_folders() {
        let temp = Dir::new();
        let (zip, home) = (temp.0.join("zip"), Dir::new());
        std::fs::create_dir(&zip).unwrap();
        let t = [temp.0.clone()];
        assert!(!reachable(&zip, &[], &t) && !reachable(&temp.0, &[home.0.clone()], &t));
        assert!(reachable(&zip, &[zip.clone()], &t) && reachable(&home.0, &[], &t));
    }
    #[test]
    fn how_much_is_done() {
        let p = |done, total, n, of| share(&Progress { name: "", done, total, n, of });
        assert_eq!([p(0, 10, 1, 4), p(5, 10, 1, 1), p(10, 10, 4, 4), p(0, 0, 3, 4), p(7, 0, 0, 0)], [0, 50, 100, 50, 0])
    }
}
