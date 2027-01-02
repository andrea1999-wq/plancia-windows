//! From a server to this PC. A file gets its name only when it is complete and on the disk: a power cut never leaves an
//! empty or short one, least of all in place of a good one.
use crate::{
    app::heavy,
    clash::{Clash, Names, Side, Want, other_kind},
    files::{Remote, base, exists, full_here, safe_name, up, written},
    pending::{Op, PARTIAL, Pending, nowhere, settle_folder, settle_name},
    steady::Steady,
    tr,
    transfer::{Job, Node, Outcome, Tree, WEIGHING, free_name, heap, inside, readable, walk},
};
use futures_util::future::BoxFuture;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use tokio::io::AsyncWriteExt;

type E<T> = Result<T, String>;

/// Where a file goes on this PC.
#[derive(Clone)]
struct Way {
    to: PathBuf,
    /// The closest folder that was there before. Temporary names appear only in here.
    near: PathBuf,
    /// The folders below it that aren't there yet, from above.
    missing: Vec<PathBuf>,
    replace: bool,
    /// On the server only its owner may read it. Windows decides by the folder who may.
    #[cfg_attr(windows, allow(dead_code))]
    private: bool,
}
impl Way {
    /// What gets its final name at the end: a new folder appears together with its first file.
    fn top(&self) -> &Path {
        self.missing.first().unwrap_or(&self.to)
    }
    fn draft(&self, id: &str) -> PathBuf {
        let end = format!(".{id}{PARTIAL}");
        let name = self.top().file_name().unwrap_or_default().to_string_lossy();
        self.near.join(format!("{}{end}", &name[..name.floor_char_boundary(255 - end.len())]))
    }
    /// The same path below the temporary name.
    fn inside(&self, root: &Path, path: &Path) -> PathBuf {
        match path.strip_prefix(self.top()) {
            Ok(rest) if !rest.as_os_str().is_empty() => root.join(rest),
            _ => root.into(),
        }
    }
    fn folders(&self, root: &Path) -> io::Result<()> {
        self.missing.iter().try_for_each(|d| fs::create_dir(self.inside(root, d)))
    }
}

/// On Linux a file can do without a name until it is complete: if Plancia or the PC stops, the system removes it by
/// itself. `None`: this disk doesn't know that.
#[cfg(target_os = "linux")]
fn nameless(dir: &Path) -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(test)]
    if tests::NAMED.lock().unwrap().as_ref().is_some_and(|d| dir.starts_with(d)) {
        return None;
    }
    // It gets its name through /proc.
    if !Path::new("/proc/self/fd").exists() {
        return None;
    }
    fs::OpenOptions::new().write(true).custom_flags(libc::O_TMPFILE).open(dir).ok()
}
#[cfg(target_os = "linux")]
fn name_it(f: &File, to: &Path) -> io::Result<()> {
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
    let from = std::ffi::CString::new(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: two texts that end with a zero and outlive the call.
    let done =
        unsafe { libc::linkat(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::AT_SYMLINK_FOLLOW) };
    if done == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}
#[cfg(not(target_os = "linux"))]
fn nameless(_: &Path) -> Option<File> {
    None
}
#[cfg(not(target_os = "linux"))]
fn name_it(_: &File, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Opens the file to write in. The second part: does it already have a name, a temporary one?
fn open(way: &Way, id: &str) -> io::Result<(File, bool)> {
    if let Some(f) = nameless(&way.near) {
        return Ok((f, false));
    }
    let draft = way.draft(id);
    way.folders(&draft)?;
    Ok((File::create_new(way.inside(&draft, &way.to))?, true))
}
/// False = it is still there.
fn remove(root: &Path) -> bool {
    match root.symlink_metadata() {
        Ok(m) if m.is_dir() => fs::remove_dir_all(root).is_ok(),
        Ok(_) => fs::remove_file(root).is_ok(),
        Err(_) => nowhere(root),
    }
}
/// A name nobody has yet. Renaming would replace a file without a word; a second name for the same file can't.
fn rename_new(a: &Path, b: &Path) -> io::Result<()> {
    if a.is_file() {
        match fs::hard_link(a, b) {
            Ok(()) => return fs::remove_file(a),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
            // Disks without second names, like those of USB sticks.
            Err(_) => {}
        }
    }
    if b.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(a, b)
}
/// The file is complete: it goes on the disk, and only then does it get its name.
fn publish(f: File, named: bool, way: &Way, id: &str) -> io::Result<()> {
    // USB sticks know no permissions, and some systems then refuse to change them.
    let _ = permissions(&f, way);
    f.sync_all()?;
    let (top, draft) = (way.top(), way.draft(id));
    if !named {
        if way.missing.is_empty() && !way.replace {
            name_it(&f, &way.to)?;
            return settle_name(&way.to);
        }
        way.folders(&draft)?;
        name_it(&f, &way.inside(&draft, &way.to))?
    }
    // Windows doesn't rename what is still open.
    drop(f);
    for d in &way.missing {
        settle_folder(&way.inside(&draft, d))?
    }
    if way.replace && way.missing.is_empty() { fs::rename(&draft, top) } else { rename_new(&draft, top) }?;
    settle_folder(&way.near)?;
    // On Windows the file itself is asked, and it isn't always the one that has just been renamed: maybe its folder was.
    settle_name(if cfg!(windows) { &way.to } else { top })
}
/// What only its owner could read, here or there, stays like that.
#[cfg(unix)]
fn permissions(f: &File, way: &Way) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let old = if way.replace { fs::metadata(&way.to).ok().map(|m| m.permissions().mode() & 0o777) } else { None };
    match old.or(way.private.then_some(0o600)) {
        Some(mode) => f.set_permissions(PermissionsExt::from_mode(mode)),
        None => Ok(()),
    }
}
#[cfg(not(unix))]
fn permissions(_: &File, _: &Way) -> io::Result<()> {
    Ok(())
}
fn why(e: io::Error) -> String {
    if e.kind() == io::ErrorKind::AlreadyExists { exists() } else { written(e) }
}

/// The target folder and what is there.
#[derive(Default)]
struct Yard {
    old: HashSet<PathBuf>,
    made: HashSet<PathBuf>,
}
impl Yard {
    fn way(&self, to: PathBuf, replace: bool, private: bool) -> Way {
        let up: Vec<&Path> = to.ancestors().skip(1).collect();
        let there = up.iter().position(|d| self.old.contains(*d) || self.made.contains(*d)).unwrap_or(0);
        let near = up.iter().find(|d| self.old.contains(**d)).unwrap_or(&up[0]).to_path_buf();
        let missing = up[..there].iter().rev().map(|d| d.to_path_buf()).collect();
        Way { to, near, missing, replace, private }
    }
}

/// The names for this PC: cleaned, and numbered where two of them would then be the same.
fn names_here(tops: &[(String, String)], folders: &[Node<String>], files: &[Node<String>]) -> HashMap<String, PathBuf> {
    let same = |n: &str| if cfg!(windows) { n.to_lowercase() } else { n.to_string() };
    let mut out: HashMap<String, PathBuf> = tops.iter().map(|(rel, name)| (rel.clone(), name.into())).collect();
    let mut used: HashMap<&str, HashSet<String>> = HashMap::new();
    let all = folders.iter().map(|n| (n, true)).chain(files.iter().map(|n| (n, false)));
    for (n, dir) in all.filter(|(n, _)| n.rel.contains('/')) {
        let parent = up(&n.rel);
        let Some(at) = out.get(parent).cloned() else { continue };
        let used = used.entry(parent).or_default();
        let mut name = safe_name(&n.e.name);
        if used.contains(&same(&name)) {
            name = free_name(&name, dir, |x| used.contains(&same(x)))
        }
        used.insert(same(&name));
        out.insert(n.rel.clone(), at.join(name));
    }
    out
}

fn there(p: &Path) -> Option<fs::Metadata> {
    // A link that leads nowhere is something too.
    fs::metadata(p).or_else(|_| p.symlink_metadata()).ok()
}
fn side(m: &fs::Metadata) -> Side {
    let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|t| t.as_secs() as i64);
    if m.is_dir() { Side { time, ..Side::default() } } else { Side::file(m.len(), time.unwrap_or(0)) }
}
/// How much there is in a folder of this PC. Links aren't followed.
fn weigh_here(dir: &Path, until: Instant) -> Side {
    let (mut todo, mut sizes) = (vec![dir.to_path_buf()], vec![]);
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if Instant::now() > until {
                return Side::default();
            }
            match e.metadata() {
                Ok(m) if m.is_dir() => todo.push(e.path()),
                Ok(m) => sizes.push(m.len()),
                Err(_) => {}
            }
        }
    }
    heap(sizes.into_iter())
}
/// The names in a folder of this PC.
fn taken(names: &mut Names, key: &str, dir: &Path) {
    let l: Vec<String> =
        fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into()).collect();
    names.take(key, l.iter().map(|n| &**n))
}

/// Downloads what was chosen into `folder`. `names`: how the chosen things are called there. `agreed`: the window of the
/// system has already asked about replacing them. `None` = the user said no.
pub async fn download(
    job: &Job<'_>,
    pending: &Arc<Pending>,
    r: &dyn Remote,
    mut tops: Vec<Node<String>>,
    folder: &Path,
    names: &[String],
    agreed: bool,
) -> E<Option<Outcome>> {
    let mut out = Outcome::default();
    // Two things chosen in one folder can't have the same name, except on S3: the number keeps them apart.
    let mut called = vec![];
    for (i, (n, name)) in tops.iter_mut().zip(names).enumerate() {
        n.rel = i.to_string();
        // What was chosen directly is followed.
        n.e.link &= !n.e.dir;
        called.push((n.rel.clone(), name.clone()))
    }
    let tree: Tree<String> = walk(r, job, tops).await?;
    let (mut folders, mut files) = readable(tree, &mut out.skipped);
    let mut names = Names::default();
    names.take("", called.iter().map(|c| &*c.1));
    taken(&mut names, "", folder);
    let at = folder.display().to_string();
    // First the folders: what is in them depends on it. What is on this PC is counted in no time, unless it is very much.
    let (mut of, mut clash, until) = (vec![], vec![], Instant::now() + WEIGHING);
    for (i, (rel, name)) in called.iter().enumerate() {
        let to = folder.join(name);
        let Some(m) = there(&to) else { continue };
        if agreed || !folders.iter().any(|f| f.rel == *rel) {
            continue;
        }
        let new = heap(files.iter().filter(|n| inside(&n.rel, rel)).map(|n| n.e.size));
        let old = if m.is_dir() {
            let at = to.clone();
            heavy(move || weigh_here(&at, until)).await
        } else {
            side(&m)
        };
        let no = (!m.is_dir()).then(|| other_kind(true));
        clash.push(Clash::new(name.clone(), true, [new, old], names.next("", name, true), no));
        of.push(i)
    }
    let Some(wants) = job.choose(&at, &clash).await? else { return Ok(None) };
    for ((i, c), want) in of.into_iter().zip(clash).zip(wants) {
        match want {
            Want::Replace => {}
            Want::Both => called[i].1 = c.next,
            Want::Skip => {
                out.left += 1;
                folders.retain(|n| !inside(&n.rel, &called[i].0));
                files.retain(|n| !inside(&n.rel, &called[i].0))
            }
        }
    }
    let here = names_here(&called, &folders, &files);
    let mut yard = Yard::default();
    yard.old.insert(folder.into());
    let mut closed = vec![];
    let show = |p: &Path| p.strip_prefix(folder).unwrap_or(p).display().to_string();
    for f in &folders {
        let to = folder.join(&here[&f.rel]);
        if !to.parent().is_some_and(|p| yard.old.contains(p)) {
            continue;
        }
        match fs::metadata(&to) {
            Ok(m) if m.is_dir() => {
                yard.old.insert(to);
            }
            Err(_) if to.symlink_metadata().is_err() => {}
            _ => {
                out.skipped.push((f.from.clone(), other_kind(true)));
                closed.push(to)
            }
        }
    }
    let (mut spots, mut of, mut clash) = (vec![], vec![], vec![]);
    for n in &files {
        let to = folder.join(&here[&n.rel]);
        if closed.iter().any(|d| to.starts_with(d)) {
            continue;
        }
        let old = if to.parent().is_some_and(|p| yard.old.contains(p)) { there(&to) } else { None };
        if let Some(m) = &old
            && (m.is_dir() || !(agreed && !n.rel.contains('/')))
        {
            let (dir, name) = (to.parent().unwrap_or(folder), to.file_name().unwrap_or_default().to_string_lossy());
            let key = show(dir);
            taken(&mut names, &key, dir);
            names.take(
                &key,
                files
                    .iter()
                    .map(|f| &here[&f.rel])
                    .filter(|p| folder.join(p).parent() == Some(dir))
                    .filter_map(|p| p.file_name()?.to_str()),
            );
            let sides = [Side::file(n.e.size, n.e.mtime), side(m)];
            let no = m.is_dir().then(|| other_kind(false));
            clash.push(Clash::new(show(&to), false, sides, names.next(&key, &name, false), no));
            of.push(spots.len())
        }
        spots.push((n, to, old.is_some(), false))
    }
    let Some(wants) = job.choose(&at, &clash).await? else { return Ok(None) };
    for ((i, c), want) in of.into_iter().zip(clash).zip(wants) {
        let (_, to, replace, left) = &mut spots[i];
        match want {
            Want::Replace => {}
            Want::Both => {
                to.set_file_name(c.next);
                *replace = false
            }
            Want::Skip => {
                out.left += 1;
                *left = true
            }
        }
    }
    spots.retain(|s| !s.3);
    let others = yard.old.iter().filter(|d| *d != folder).cloned();
    let op = pending.open_local([folder.to_path_buf()].into_iter().chain(others).collect())?;
    let first = |to: &Path| -> String {
        let below = to.strip_prefix(folder).unwrap_or(to);
        below.iter().next().unwrap_or_default().to_string_lossy().into_owned()
    };
    let (mut broken, mut lost) = (None, vec![]);
    let of = spots.len();
    let all: Vec<String> = spots.iter().map(|s| s.0.from.clone()).collect();
    for (i, (n, to, replace, _)) in spots.into_iter().enumerate() {
        let way = yard.way(to.clone(), replace, n.e.mode != 0 && n.e.mode & 0o077 == 0);
        let (missing, name) = (way.missing.clone(), first(&way.to));
        let Err(e) = one(job, &op, r, n, way, (i + 1, of)).await else {
            yard.made.extend(missing);
            out.done += 1;
            out.named(&name);
            continue;
        };
        let full = e == full_here();
        if full || job.stop.is_cancelled() || !r.alive().await {
            broken = Some(e);
            if !job.stop.is_cancelled() {
                out.missing(all[i..].iter().cloned())
            }
            break;
        }
        out.skipped.push((n.from.clone(), e));
        lost.push(to)
    }
    // Folders without files. Those of the files that didn't arrive would now appear empty, as if nothing had been in them.
    for f in folders.iter().filter(|_| broken.is_none()) {
        let to = folder.join(&here[&f.rel]);
        if yard.old.contains(&to)
            || yard.made.contains(&to)
            || closed.iter().any(|d| to.starts_with(d))
            || lost.iter().any(|f| f.starts_with(&to))
        {
            continue;
        }
        let mut way = yard.way(to.clone(), false, false);
        way.missing.push(to.clone());
        // With those below it, all at once.
        way.missing
            .extend(folders.iter().map(|x| folder.join(&here[&x.rel])).filter(|x| *x != to && x.starts_with(&to)));
        let draft = way.draft(op.id());
        let made = way.folders(&draft).and_then(|()| rename_new(&draft, way.top()));
        match made.and_then(|()| settle_folder(&way.near)) {
            Ok(()) => {
                yard.made.extend(way.missing);
                out.named(&first(&to))
            }
            Err(e) => {
                if !remove(&draft) {
                    op.leave()
                }
                out.skipped.push((f.from.clone(), why(e)))
            }
        }
    }
    op.finish();
    match broken {
        Some(why) => out.halfway(job, why, of),
        None => Ok(Some(out)),
    }
}
async fn one(job: &Job<'_>, op: &Op, r: &dyn Remote, n: &Node<String>, way: Way, (i, of): (usize, usize)) -> E<()> {
    job.check()?;
    // The list gives the length of the link and not of the file.
    let size = if n.e.link { r.size(&n.from).await?.unwrap_or(0) } else { n.e.size };
    let name = way.to.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let gauge = job.gauge(&name, size, i, of);
    let done = async {
        let (w, id) = (way.clone(), op.id().to_string());
        let (f, named) = heavy(move || open(&w, &id)).await.map_err(why)?;
        let twin = f.try_clone().map(Arc::new).ok();
        let settle = || -> BoxFuture<bool> {
            let twin = twin.clone();
            Box::pin(heavy(move || twin.is_some_and(|f| f.sync_data().is_ok())))
        };
        let mut f = tokio::fs::File::from_std(f);
        let get = async {
            let mut f = Steady::new(&mut f, settle);
            r.get(&n.from, Some(&n.e), &mut gauge.through(&mut f)).await?;
            f.flush().await.map_err(why)
        };
        job.unless_stopped(get).await?;
        // Windows doesn't rename what is still open.
        drop(twin);
        // A channel cut halfway must not look like a complete file. A file that grows in the meantime is fine.
        if gauge.seen() < size {
            return Err(tr!("{0} è arrivato incompleto: riprova", name));
        }
        let (f, w, id) = (f.into_std().await, way.clone(), op.id().to_string());
        heavy(move || publish(f, named, &w, &id)).await.map_err(why)
    }
    .await;
    if done.is_err() && !remove(&way.draft(op.id())) {
        op.leave()
    }
    done
}
/// The names of the chosen things on this PC.
pub fn called(tops: &[Node<String>]) -> Vec<String> {
    let mut used = HashSet::new();
    tops.iter()
        .map(|n| {
            let mut name = safe_name(base(&n.from));
            if used.contains(&name.to_lowercase()) {
                name = free_name(&name, n.e.dir, |x| used.contains(&x.to_lowercase()))
            }
            used.insert(name.to_lowercase());
            name
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fake::{ALL, Dir, Fake, WAYS, Wish, World, Yes, every_stop, litter, once, work, world},
        transfer::{Item, chosen},
    };
    use std::sync::Mutex;
    /// As if the disk of this folder didn't know files without a name. Only there: other tests run at the same time.
    pub static NAMED: Mutex<Option<PathBuf>> = Mutex::new(None);

    const THERE: [&str; 9] = [
        "/",
        "/a/",
        "/a/sito/",
        "/a/sito/index=<html>",
        "/a/sito/dentro/",
        "/a/sito/dentro/con:due=c1",
        "/a/sito/dentro/con?due=c2",
        "/a/sito/vuota/",
        "/a/uno=1111",
    ];
    /// Every file of a folder of this PC, and the folders without files.
    fn found(d: &Path) -> Vec<(String, String)> {
        let mut out = vec![];
        let mut todo = vec![d.to_path_buf()];
        while let Some(x) = todo.pop() {
            let l: Vec<_> = fs::read_dir(&x).unwrap().map(|e| e.unwrap().path()).collect();
            let name = |p: &Path| p.strip_prefix(d).unwrap().to_string_lossy().replace('\\', "/");
            if l.is_empty() && x != d {
                out.push((name(&x) + "/", String::new()))
            }
            for f in l {
                if f.is_dir() { todo.push(f) } else { out.push((name(&f), fs::read_to_string(&f).unwrap())) }
            }
        }
        out.sort();
        out
    }
    #[tokio::test]
    async fn stopped_anywhere() {
        let dir = Dir::new();
        let here = dir.0.join("qui");
        let fresh = || {
            let _ = fs::remove_dir_all(&here);
            fs::create_dir_all(here.join("sito")).unwrap();
            fs::write(here.join("sito/index"), "vecchio").unwrap();
            fs::write(here.join("mio"), "resta").unwrap();
            Fake::new(world(&THERE), ALL)
        };
        let go = work(|job, books, r| {
            let here = here.clone();
            Box::pin(async move {
                let mut skipped = vec![];
                let l = [("/a/sito", true), ("/a/uno", false)].map(|(p, dir)| Item { path: p.into(), dir });
                let tops = chosen(job, &**r, &l, &mut skipped).await?;
                let names = called(&tops);
                let o = download(job, books.pending, &**r, tops, &here, &names, false).await?;
                Ok(format!("{o:?}"))
            })
        });
        let end = [
            ("mio", "resta"),
            ("sito/dentro/con_due", "c1"),
            ("sito/dentro/con_due (2)", "c2"),
            ("sito/index", "<html>"),
            ("sito/vuota/", ""),
            ("uno", "1111"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()));
        for named in [false, true] {
            *NAMED.lock().unwrap() = named.then(|| here.clone());
            let (f, yes) = (fresh(), Yes::default());
            once(&f, &yes, &go).await.unwrap();
            assert_eq!(found(&here), end);
            let q = yes.0.lock().unwrap().join("").replace('\\', "/");
            assert!(q.contains("sito/index") && !q.contains("uno"), "{q}");
            // Whatever happens: complete files, the earlier one or the new one, no temporary name and no empty folder.
            let check = |_: &World, _: &World, told: &str| {
                let now = found(&here);
                let good = |f: &(String, String)| end.contains(f) || *f == ("sito/index".into(), "vecchio".into());
                match now.iter().find(|f| litter(&f.0) || !good(f)) {
                    Some(f) => Err(format!("{f:?}")),
                    None if !now.iter().any(|f| f.0 == "mio") || !now.iter().any(|f| f.0 == "sito/index") => {
                        Err(format!("perso {told}"))
                    }
                    None => Ok(()),
                }
            };
            every_stop(fresh, &WAYS[..7], &go, check).await.unwrap();
        }
        *NAMED.lock().unwrap() = None
    }
    /// What is there is replaced, or both stay, or nothing is done; and where there is a folder no file takes its place.
    #[tokio::test]
    async fn every_answer() {
        let dir = Dir::new();
        let here = dir.0.join("qui");
        let start = [("sito/index", "vecchio"), ("uno/dentro", "resta"), ("mio", "resta"), ("mio (2)", "resta")];
        let fresh = |wish: Wish| {
            let _ = fs::remove_dir_all(&here);
            for (p, t) in start {
                fs::create_dir_all(here.join(p).parent().unwrap()).unwrap();
                fs::write(here.join(p), t).unwrap()
            }
            let f =
                Fake::new(world(&["/", "/a/", "/a/sito/", "/a/sito/index=<html>", "/a/uno=1111", "/a/mio=2222"]), ALL);
            *f.wish.lock().unwrap() = Some(wish);
            f
        };
        let go = work(|job, books, r| {
            let here = here.clone();
            Box::pin(async move {
                let l = [("/a/sito", true), ("/a/uno", false), ("/a/mio", false)];
                let tops = chosen(job, &**r, &l.map(|(p, dir)| Item { path: p.into(), dir }), &mut vec![]).await?;
                let names = called(&tops);
                download(job, books.pending, &**r, tops, &here, &names, false).await.map(|o| format!("{o:?}"))
            })
        });
        let rest: Wish = |c| if c.no.is_some() { Want::Skip } else { Want::Replace };
        let mixed: Wish = |c| if c.dir { Want::Replace } else { Want::Both };
        for (wish, new, gone) in [
            (rest, &[("mio", "2222"), ("sito/index", "<html>")][..], 2),
            (|_| Want::Both, &[("mio (3)", "2222"), ("sito (2)/index", "<html>"), ("uno (2)", "1111")], 0),
            (mixed, &[("mio (3)", "2222"), ("sito/index (2)", "<html>"), ("uno (2)", "1111")], 0),
            (|_| Want::Skip, &[], 0),
        ] {
            let f = fresh(wish);
            let told = once(&f, &Yes(Default::default(), Some(wish)), &go).await.unwrap();
            let now = found(&here);
            let was = |x: &(String, String)| start.contains(&(&x.0, &x.1));
            let (old, arrived): (Vec<_>, Vec<_>) = now.into_iter().partition(was);
            let arrived: Vec<_> = arrived.iter().map(|(a, b)| (&**a, &**b)).collect();
            assert_eq!((&*arrived, start.len() - old.len()), (new, gone), "{told}");
            // However it stops: what was there, what was to arrive, and nothing else.
            let check = |_: &World, _: &World, told: &str| {
                let now = found(&here);
                let odd = now.iter().find(|x| !was(x) && !new.contains(&(&x.0, &x.1)));
                let lost = start.iter().filter(|s| !now.iter().any(|x| x.0 == s.0)).count();
                if odd.is_some() || lost > 0 { Err(format!("{odd:?} {lost} {told}")) } else { Ok(()) }
            };
            every_stop(|| fresh(wish), &WAYS[..7], &go, check).await.unwrap();
        }
    }
    #[test]
    fn a_new_name_never_replaces() {
        let d = Dir::new();
        let p = |n: &str| d.0.join(n);
        fs::write(p("a"), "a").unwrap();
        fs::write(p("b"), "b").unwrap();
        assert_eq!(rename_new(&p("a"), &p("b")).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        rename_new(&p("a"), &p("c")).unwrap();
        assert_eq!(found(&d.0), [("b", "b"), ("c", "a")].map(|(a, b)| (a.to_string(), b.to_string())));
        fs::create_dir(p("x")).unwrap();
        fs::create_dir(p("y")).unwrap();
        assert!(rename_new(&p("x"), &p("y")).is_err())
    }
    /// What only its owner can read stays like that: here, if it was, and otherwise as on the server.
    #[cfg(unix)]
    #[tokio::test]
    async fn private_files_stay_private() {
        use std::os::unix::fs::PermissionsExt;
        let (d, data) = (Dir::new(), Dir::new());
        let f =
            Fake::new(world(&["/", "/a/", "/a/chiave=nuova@600", "/a/mio=nuovo", "/a/altro=x", "/a/id=id@600"]), ALL);
        for (n, mode) in [("chiave", 0o640), ("mio", 0o600)] {
            fs::write(d.0.join(n), "vecchio").unwrap();
            fs::set_permissions(d.0.join(n), PermissionsExt::from_mode(mode)).unwrap()
        }
        let (yes, pending) = (Yes::default(), Pending::new(&data.0));
        let job = Job { front: &yes, stop: f.stop.clone() };
        let l = ["chiave", "mio", "altro", "id"].map(|n| Item { path: format!("/a/{n}"), dir: false });
        let tops = chosen(&job, &*f, &l, &mut vec![]).await.unwrap();
        let names = called(&tops);
        assert_eq!(download(&job, &pending, &*f, tops, &d.0, &names, false).await.unwrap().unwrap().done, 4);
        let mode = |n: &str| d.0.join(n).metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!([mode("chiave"), mode("mio"), mode("id")], [0o640, 0o600, 0o600]);
        assert_ne!(mode("altro"), 0o600)
    }
    /// A folder whose files didn't arrive isn't an empty folder.
    #[tokio::test]
    async fn files_that_do_not_arrive() {
        for n in 1.. {
            let (d, data) = (Dir::new(), Dir::new());
            let f = Fake::new(world(&["/", "/a/", "/a/d/", "/a/d/x=x"]), ALL);
            f.break_at(n, crate::fake::Way::Error);
            let (yes, pending) = (Yes::default(), Pending::new(&data.0));
            let job = Job { front: &yes, stop: f.stop.clone() };
            let l = [Item { path: "/a/d".into(), dir: true }];
            if let Ok(tops) = chosen(&job, &*f, &l, &mut vec![]).await {
                let names = called(&tops);
                let _ = download(&job, &pending, &*f, tops, &d.0, &names, false).await;
            }
            assert!(!found(&d.0).iter().any(|f| f.0 == "d/"), "{n}");
            if f.repair() < n {
                break;
            }
        }
    }
    /// The USB stick is pulled out in the middle and comes back later.
    #[tokio::test]
    async fn a_stick_pulled_out() {
        let (pc, data) = (Dir::new(), Dir::new());
        let usb = pc.0.join("usb");
        fs::create_dir(&usb).unwrap();
        let pending = Pending::new(&data.0);
        let op = pending.open_local(vec![usb.clone()]).unwrap();
        let way = Way { to: usb.join("film"), near: usb.clone(), missing: vec![], replace: false, private: false };
        let draft = way.draft(op.id());
        fs::write(&draft, "mezzo").unwrap();
        fs::rename(&usb, pc.0.join("fuori")).unwrap();
        assert!(!remove(&draft), "non si sa se c'è ancora");
        drop(op);
        fs::rename(pc.0.join("fuori"), &usb).unwrap();
        pending.clean_here();
        assert!(found(&usb).is_empty() && remove(&draft))
    }
    /// On Linux there is nothing to clean up, because until it is complete the file has no name.
    #[cfg(target_os = "linux")]
    #[test]
    fn without_a_name() {
        use std::io::Write;
        let d = Dir::new();
        let way =
            |n: &str, replace| Way { to: d.0.join(n), near: d.0.clone(), missing: vec![], replace, private: false };
        let names = || found(&d.0).into_iter().map(|f| f.0).collect::<Vec<_>>();
        let w = way("nuovo", false);
        let mut f = nameless(&w.near).expect("questo disco non conosce O_TMPFILE: la prova non dice niente");
        f.write_all(b"testo").unwrap();
        assert!(names().is_empty());
        publish(f, false, &w, "12345678").unwrap();
        assert_eq!(found(&d.0), [("nuovo".to_string(), "testo".to_string())]);
        // Somebody was faster: his file stays.
        let f = nameless(&w.near).unwrap();
        assert_eq!(publish(f, false, &w, "12345678").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        let mut f = nameless(&w.near).unwrap();
        f.write_all(b"altro").unwrap();
        publish(f, false, &way("nuovo", true), "12345678").unwrap();
        assert_eq!(found(&d.0), [("nuovo".to_string(), "altro".to_string())]);
    }
    #[test]
    fn names_on_this_pc() {
        let n = |p: &str, dir| Node {
            from: p.into(),
            rel: String::new(),
            e: crate::files::Entry { dir, ..Default::default() },
        };
        let l = [
            n("/a/x:y.txt", false),
            n("/b/x?y.txt", false),
            n("/a/con", false),
            n("/a/v1.2", true),
            n("/b/v1.2", true),
        ];
        assert_eq!(called(&l), ["x_y.txt", "x_y (2).txt", "_con", "v1.2", "v1.2 (2)"]);
    }
}
