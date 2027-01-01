//! The vaults of this PC, for example "Work" and "Private". Each is open in a Plancia of its own, with its own window,
//! memory and folder: two vaults can be open together and never mix.
//! The first one is where it has always been; the others are in `archivi/<id>`. `archivi.json` holds their names and the
//! few settings they have in common. It appears with the second vault.
use crate::{
    app::{App, test},
    places::{Places, VAULT},
    store::write_atomic,
    tr, vault,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tauri::Manager;

/// Settings that are the same in every vault.
const SHARED: [&str; 3] = ["lang", "theme", "fontSize"];
/// `plancia --vault <id>`. The first vault has no id of its own: from outside it is called `0`.
pub const ARG: &str = "--vault";
const FIRST: &str = "0";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /** Empty = the first one. */
    id: String,
    name: String,
    #[serde(default)]
    color: String,
    /** Taken off the list. Its folder stays: adding a vault with the same name brings it back. */
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
    /** What a later version wrote and this one doesn't know. */
    #[serde(flatten)]
    more: Map<String, Value>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    vaults: Vec<Entry>,
    /** The one opened last, which opens when none is asked for. */
    #[serde(default)]
    last: String,
    #[serde(default)]
    shared: Map<String, Value>,
    #[serde(flatten)]
    more: Map<String, Value>,
}
/// This vault is ours as long as the program runs: the others notice, and whoever cleans up at the start knows that
/// nobody else is at work in the folder. To be taken before anything in it is touched.
pub struct Hold {
    file: PathBuf,
    lock: Mutex<Option<File>>,
}
impl Hold {
    pub fn take(p: &Places) -> Arc<Self> {
        let me = Self { file: p.in_use(), lock: Mutex::default() };
        // Another Plancia may be looking right now, or be about to end: it takes a moment.
        for _ in 0..20 {
            if me.mine() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50))
        }
        Arc::new(me)
    }
    /// False = the same vault is open in another Plancia, which happens only without the desktop's message bus. Whoever
    /// was there may have ended since: it is tried again.
    pub fn mine(&self) -> bool {
        let mut lock = self.lock.lock().unwrap();
        if lock.is_none() {
            let Ok(f) = File::options().create(true).truncate(false).write(true).open(&self.file) else { return false };
            // Some network disks know no locks: there nobody can be recognised.
            if !matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)) {
                *lock = Some(f)
            }
        }
        lock.is_some()
    }
}
/// What this Plancia knows about the others.
#[derive(Default)]
pub struct Vaults {
    seen: Mutex<(Option<SystemTime>, Vec<Value>)>,
}

/// An id ends up in a path: nothing but what `add` makes.
fn good(id: &str) -> bool {
    id.len() == 12 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn entry(id: &str, name: String) -> Entry {
    Entry { id: id.into(), name, color: String::new(), hidden: false, more: Map::new() }
}
impl Book {
    /// The first vault is always there, and no id is twice or invented.
    fn tidy(mut self) -> Self {
        let mut ids: Vec<String> = vec![];
        self.vaults.retain(|e| {
            let fine = (e.id.is_empty() || good(&e.id)) && !ids.contains(&e.id);
            ids.push(e.id.clone());
            fine
        });
        if !self.vaults.iter().any(|e| e.id.is_empty()) {
            self.vaults.insert(0, entry("", tr!("Principale")))
        }
        self
    }
    fn of(&self, id: &str) -> Option<&Entry> {
        self.vaults.iter().find(|e| e.id == id)
    }
    fn shown(&self) -> impl Iterator<Item = &Entry> {
        self.vaults.iter().filter(|e| !e.hidden)
    }
}
enum Bad {
    Disk(String),
    /** The list can't be read: the folders say which vaults there are. */
    Broken,
}
fn read(p: &Places) -> Result<Book, Bad> {
    match fs::read_to_string(p.registry()) {
        Ok(t) => serde_json::from_str(&t).map(Book::tidy).map_err(|_| Bad::Broken),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Book::default().tidy()),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(Bad::Broken),
        Err(e) => Err(Bad::Disk(e.to_string())),
    }
}
fn recovered(p: &Places) -> Book {
    let mut ids: Vec<String> = fs::read_dir(p.others())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| good(id) && p.beside(id).vault_file().is_file())
        .collect();
    ids.sort();
    let vaults = ids.iter().zip(2..).map(|(id, n)| entry(id, tr!("Archivio {0}", n))).collect();
    Book { vaults, ..Book::default() }.tidy()
}
fn load(p: &Places) -> Book {
    read(p).unwrap_or_else(|_| recovered(p))
}
/// Changes the list, one Plancia at a time: what another has just written is read again first.
fn change<T>(p: &Places, f: impl FnOnce(&mut Book) -> Result<T, String>) -> Result<T, String> {
    let e = |e: std::io::Error| e.to_string();
    let turn = File::options().create(true).truncate(false).write(true).open(p.registry_lock()).map_err(e)?;
    turn.lock().map_err(e)?;
    let mut b = match read(p) {
        Ok(b) => b,
        Err(Bad::Disk(m)) => return Err(m),
        Err(Bad::Broken) => {
            fs::rename(p.registry(), p.registry().with_extension("rovinato.json")).map_err(e)?;
            recovered(p)
        }
    };
    let was = b.clone();
    let r = f(&mut b)?;
    if b != was {
        write_atomic(&p.registry(), &serde_json::to_string_pretty(&b).unwrap()).map_err(e)?
    }
    Ok(r)
}

/// Which vault this Plancia is for: the one asked for, otherwise the last one used.
pub fn chosen(first: &Places, args: impl IntoIterator<Item = String>) -> Places {
    let mut args = args.into_iter();
    let asked = args.by_ref().find(|a| a == ARG).and_then(|_| args.next());
    let b = load(first);
    let id = match asked.as_deref() {
        Some(FIRST) => "",
        Some(id) if good(id) && b.of(id).is_some_and(|e| !e.hidden) => id,
        _ if b.of(&b.last).is_some_and(|e| !e.hidden) && first.beside(&b.last).vault_file().is_file() => &b.last,
        _ => "",
    };
    first.beside(id)
}
/// The same for `plancia mcp [id]`, which never guesses: a program allowed into one vault must not reach another.
pub fn named(first: &Places, id: Option<&str>) -> Option<Places> {
    match id {
        None | Some(FIRST) => Some(first.beside("")),
        Some(id) => load(first).of(id).filter(|e| good(&e.id)).map(|e| first.beside(&e.id)),
    }
}
/// How a vault is called on the command line.
pub fn outside(id: &str) -> &str {
    if id.is_empty() { FIRST } else { id }
}

fn in_use(p: &Places) -> bool {
    let Ok(f) = File::options().write(true).open(p.in_use()) else { return false };
    matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock))
}
/// To be called at the start: this vault is the last one used.
pub fn begin(app: &App) {
    last(app);
    refresh(app);
}
/// A PC with one vault doesn't need the list.
pub fn last(app: &App) {
    let id = app.places.id();
    if app.places.registry().exists() {
        let _ = change(&app.places, |b| {
            b.last = id.into();
            Ok(())
        });
    }
}
fn common(set: &Value) -> Map<String, Value> {
    SHARED.iter().map(|k| (k.to_string(), set[*k].clone())).collect()
}
/// After a change here: the other vaults take over what they have in common.
pub fn share(app: &App) {
    if app.places.registry().exists() {
        let now = common(&app.settings());
        let _ = change(&app.places, |b| {
            b.shared = now;
            Ok(())
        });
        refresh(app);
    }
}
/// Looks at the list and at which vaults are open. True = something has changed.
pub fn refresh(app: &App) -> bool {
    let at = fs::metadata(app.places.registry()).and_then(|m| m.modified()).ok();
    let b = load(&app.places);
    let now: Vec<Value> = b
        .shown()
        .map(|e| {
            let me = e.id == app.places.id();
            let open = me || in_use(&app.places.beside(&e.id));
            json!({ "id": e.id, "name": e.name, "color": e.color, "me": me, "open": open })
        })
        .collect();
    let (was, before) = std::mem::replace(&mut *app.vaults.seen.lock().unwrap(), (at, now.clone()));
    let set = common(&app.settings());
    let new = b.shared.iter().filter(|(k, v)| set.get(*k).is_some_and(|x| x != *v));
    let new: Vec<_> = new.map(|(k, v)| (k.clone(), v.clone())).collect();
    if was != at && !new.is_empty() {
        let d = crate::app::defaults();
        // A value of another kind comes from a damaged list.
        let fits =
            |k: &str, v: &Value| d.get(k).is_some_and(|y| std::mem::discriminant(y) == std::mem::discriminant(v));
        let _ = app.set(|o| o.extend(new.into_iter().filter(|(k, v)| fits(k, v))));
        app.apply_lang();
    } else if before == now {
        return false;
    }
    if let Some(w) = app.h.get_webview_window("main") {
        let _ = w.set_title(&title(app));
    }
    true
}
/// Every vault on the list, this one included.
pub fn list(app: &App) -> Vec<Value> {
    app.vaults.seen.lock().unwrap().1.clone()
}
/// The name tells two windows apart. With one vault there is nothing to tell apart.
pub fn title(app: &App) -> String {
    let l = list(app);
    match l.iter().find(|v| v["me"] == true) {
        Some(v) if l.len() > 1 => format!("{} – Plancia", v["name"].as_str().unwrap_or("")),
        _ => "Plancia".into(),
    }
}
/// The other vaults in use now, by name.
pub fn also_open(app: &App) -> Vec<String> {
    if refresh(app) {
        app.push()
    }
    let l = list(app);
    l.iter().filter(|v| v["open"] == true && v["me"] != true).map(|v| v["name"].as_str().unwrap_or("").into()).collect()
}
/// Every vault's folder, also of those taken off the list.
pub fn all(p: &Places) -> Vec<Places> {
    load(p).vaults.iter().map(|e| p.beside(&e.id)).collect()
}

/// This program, as it has to be started again.
pub fn program(app: &App) -> PathBuf {
    tauri::process::current_binary(&app.h.env()).unwrap_or_default()
}
/// Opens a vault in a Plancia of its own. If it is open already its window comes to the front.
pub fn open(app: &App, id: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};
    if load(&app.places).of(id).is_none_or(|e| e.hidden) {
        return Err(tr!("Questo archivio non è più nell'elenco"));
    }
    let mut c = Command::new(program(app));
    c.args([ARG, outside(id)]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut kid = c.spawn().map_err(|e| e.to_string())?;
    // On Linux whoever started it has to collect it at the end.
    std::thread::spawn(move || kid.wait());
    Ok(())
}
fn good_name(b: &Book, id: &str, name: &str) -> Result<String, String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() || n.chars().count() > 40 || n.chars().any(char::is_control) {
        return Err(tr!("Scrivi un nome per l'archivio, fino a 40 caratteri"));
    }
    if b.shown().any(|e| e.id != id && e.name.to_lowercase() == n.to_lowercase()) {
        return Err(tr!("C'è già un archivio che si chiama così"));
    }
    Ok(n)
}
/// A new vault, still empty: its window asks whether to create it or to open the file of one that exists.
pub fn add(app: &App, name: &str, color: &str) -> Result<String, String> {
    let (p, set) = (&app.places, app.settings());
    let id = change(p, |b| {
        let name = good_name(b, FIRST, name)?;
        if let Some(e) = b.vaults.iter_mut().find(|e| e.hidden && e.name.to_lowercase() == name.to_lowercase()) {
            (e.hidden, e.color) = (false, color.into());
            return Ok(e.id.clone());
        }
        let id = vault::hex::<6>()?;
        let to = p.beside(&id);
        to.create().map_err(|e| e.to_string())?;
        // It starts with this PC's habits, not with what this vault allows.
        let like: Map<_, _> =
            ["lang", "theme", "fontSize", "shell"].iter().map(|k| (k.to_string(), set[*k].clone())).collect();
        write_atomic(&to.settings(), &serde_json::to_string_pretty(&like).unwrap()).map_err(|e| e.to_string())?;
        b.vaults.push(Entry { color: color.into(), ..entry(&id, name) });
        b.shared = common(&set);
        Ok(id)
    })?;
    refresh(app);
    Ok(id)
}
pub fn edit(app: &App, id: &str, name: &str, color: &str) -> Result<(), String> {
    change(&app.places, |b| {
        let name = good_name(b, id, name)?;
        let e = b.vaults.iter_mut().find(|e| e.id == id && !e.hidden);
        let e = e.ok_or_else(|| tr!("Questo archivio non è più nell'elenco"))?;
        (e.name, e.color) = (name, color.into());
        Ok(())
    })?;
    refresh(app);
    Ok(())
}
/// Takes a vault off the list. Its folder stays, except when nothing was ever created in it.
pub fn remove(app: &App, id: &str) -> Result<(), String> {
    let p = app.places.beside(id);
    change(&app.places, |b| {
        if id.is_empty() || id == app.places.id() || in_use(&p) {
            return Err(tr!("Prima chiudi questo archivio"));
        }
        let Some(e) = b.vaults.iter_mut().find(|e| e.id == id) else { return Ok(()) };
        if p.vault_file().exists() {
            // Its file on the drive is free again, for example for a vault with another name.
            set_sync(&p, "")?;
            e.hidden = true
        } else {
            b.vaults.retain(|e| e.id != id);
            fs::remove_dir_all(p.vault_dir()).map_err(|e| e.to_string())?
        }
        Ok(())
    })?;
    refresh(app);
    Ok(())
}

// ---------- each vault its own file on the drive ----------
fn settings(p: &Places) -> Map<String, Value> {
    fs::read_to_string(p.settings()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn set_sync(p: &Places, f: &str) -> Result<(), String> {
    let mut o = settings(p);
    o.insert("syncFile".into(), json!(f));
    write_atomic(&p.settings(), &serde_json::to_string_pretty(&o).unwrap()).map_err(|e| e.to_string())
}
/// The same file by another road is the same file, even if it isn't there yet.
fn real(f: &Path) -> PathBuf {
    let up = || Some(f.parent()?.canonicalize().ok()?.join(f.file_name()?));
    f.canonicalize().ok().or_else(up).unwrap_or_else(|| f.into())
}
/// The vault, other than this one, that already uses this file.
fn owner(p: &Places, b: &Book, file: &Path) -> Option<String> {
    let file = real(file);
    b.shown().filter(|e| e.id != p.id()).find_map(|e| {
        let o = p.beside(&e.id);
        let far = settings(&o).get("syncFile").and_then(Value::as_str).unwrap_or("").to_string();
        (real(&o.vault_file()) == file || !far.is_empty() && real(Path::new(&far)) == file).then(|| e.name.clone())
    })
}
fn taken(name: &str) -> String {
    tr!("Questo file è già dell'archivio \"{0}\": due archivi nello stesso file si mescolerebbero", name)
}
/// Before reading a file as this vault's.
pub fn free(p: &Places, file: &Path) -> Result<(), String> {
    owner(p, &load(p), file).map_or(Ok(()), |n| Err(taken(&n)))
}
/// From now on this vault is synced with this file. Two vaults can't take the same one, not even at the same moment.
pub fn claim(app: &App, file: &str) -> Result<(), String> {
    let put = || {
        app.set(|o| {
            o.insert("syncFile".into(), json!(file));
        })
    };
    if file.is_empty() || !app.places.registry().exists() {
        return put();
    }
    change(&app.places, |b| owner(&app.places, b, Path::new(file)).map_or_else(put, |n| Err(taken(&n))))
}
/// A folder's name that every system and every drive accepts.
fn folder(name: &str, id: &str) -> String {
    let n: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    let n = n.trim();
    let device = ["con", "prn", "aux", "nul"].contains(&&*n.to_lowercase())
        || n.len() == 4 && ["com", "lpt"].iter().any(|d| n.to_lowercase().starts_with(d));
    if n.is_empty() || device { outside(id).into() } else { n.into() }
}
/// Where this vault is, or will be, on a drive: if another one has the usual place, in a folder with its name.
pub fn on_drive(p: &Places, usual: PathBuf) -> PathBuf {
    let b = load(p);
    if owner(p, &b, &usual).is_none() {
        return usual;
    }
    let name = b.of(p.id()).map(|e| folder(&e.name, &e.id)).unwrap_or_else(|| outside(p.id()).into());
    usual.with_file_name(name).join(VAULT)
}

/// Only in the tests: the list is looked at often, so that they don't have to wait.
pub fn pause() -> Duration {
    Duration::from_millis(if test("PLANCIA_TEST").is_some() { 300 } else { 2000 })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn here() -> Places {
        let p = Places::new(std::env::temp_dir().join(format!("plancia-archivi-{}", uuid::Uuid::new_v4())));
        p.create().unwrap();
        p
    }
    const A: &str = "0123456789ab";
    const B: &str = "ba9876543210";
    fn with(p: &Places, l: &[(&str, &str)]) {
        for (id, name) in l {
            p.beside(id).create().unwrap();
            fs::write(p.beside(id).vault_file(), "x").unwrap();
            change(p, |b| {
                b.vaults.push(entry(id, name.to_string()));
                Ok(())
            })
            .unwrap()
        }
    }
    fn args(l: &[&str]) -> Vec<String> {
        l.iter().map(|x| x.to_string()).collect()
    }
    #[test]
    fn which_one_opens() {
        let p = here();
        let id = |p: &Places, l: &[&str]| chosen(p, args(l)).id().to_string();
        // One vault: no list, and whatever is asked for it is that one.
        assert_eq!((id(&p, &["plancia"]), id(&p, &["plancia", ARG, A])), ("".into(), "".into()));
        assert!(!p.registry().exists());
        with(&p, &[(A, "Lavoro"), (B, "Privato")]);
        assert_eq!(id(&p, &["plancia", ARG, A]), A);
        change(&p, |b| Ok(b.last = B.into())).unwrap();
        assert_eq!((id(&p, &["plancia", "--avvio"]), id(&p, &["plancia", ARG, FIRST])), (B.into(), "".into()));
        // Paths, missing values and vaults that aren't there any more lead to the last one, never elsewhere.
        for bad in ["../..", "", "0123456789AB", "0123456789ac"] {
            assert_eq!(id(&p, &["plancia", ARG, bad]), B, "{bad}")
        }
        assert_eq!(id(&p, &["plancia", ARG]), B);
        fs::remove_file(p.beside(B).vault_file()).unwrap();
        assert_eq!(id(&p, &["plancia"]), "");
        // A program outside gets the vault it was given, or none.
        assert_eq!(named(&p, None).unwrap().id(), "");
        assert_eq!(named(&p, Some(A)).unwrap().id(), A);
        assert!(
            named(&p, Some("../..")).is_none()
                && named(&p, Some("")).is_none()
                && named(&p, Some("0123456789ac")).is_none()
        );
        fs::remove_dir_all(p.program_dir()).unwrap()
    }
    #[test]
    fn damaged_list() {
        let p = here();
        with(&p, &[(A, "Lavoro")]);
        fs::create_dir_all(p.others().join("altro")).unwrap();
        for broken in ["", "{", "[]", "\u{0}\u{0}"] {
            fs::write(p.registry(), broken).unwrap();
            let l: Vec<String> = load(&p).vaults.iter().map(|e| e.id.clone()).collect();
            assert_eq!(l, ["", A], "{broken:?}")
        }
        change(&p, |b| Ok(b.last = A.into())).unwrap();
        assert_eq!(load(&p).last, A);
        assert!(p.registry().with_extension("rovinato.json").exists());
        // Ids made by hand don't become paths, and what a later version adds stays.
        fs::write(
            p.registry(),
            json!({ "vaults": [
                { "id": "../x", "name": "a" }, { "id": A, "name": "b", "new": 1 }, { "id": A, "name": "c" },
            ], "other": 2 })
            .to_string(),
        )
        .unwrap();
        change(&p, |b| Ok(b.last = String::new())).unwrap();
        change(&p, |b| Ok(b.last = A.into())).unwrap();
        let t: Value = serde_json::from_str(&fs::read_to_string(p.registry()).unwrap()).unwrap();
        assert_eq!(
            (t["vaults"].as_array().unwrap().len(), &t["vaults"][1]["new"], &t["other"]),
            (2, &json!(1), &json!(2))
        );
        fs::remove_dir_all(p.program_dir()).unwrap()
    }
    #[test]
    fn one_file_each() {
        let p = here();
        with(&p, &[(A, "Lavoro"), (B, "Con:")]);
        let d = p.program_dir().join("drive/Plancia");
        fs::create_dir_all(&d).unwrap();
        let (a, usual) = (p.beside(A), d.join(VAULT));
        assert_eq!(on_drive(&a, usual.clone()), usual);
        set_sync(&p, &usual.to_string_lossy()).unwrap();
        // Also when the file isn't there yet, and by another road.
        for f in [usual.clone(), d.join("../Plancia").join(VAULT), p.vault_file()] {
            assert!(free(&a, &f).unwrap_err().contains("Principale"), "{f:?}");
            assert!(free(&p, &f).is_ok())
        }
        assert_eq!(on_drive(&p, usual.clone()), usual);
        assert_eq!(on_drive(&a, usual.clone()), d.join("Lavoro").join(VAULT));
        // "Con" is a device on Windows.
        assert_eq!(on_drive(&p.beside(B), usual.clone()), d.join(B).join(VAULT));
        // Whoever is off the list doesn't hold a file.
        set_sync(&a, &d.join("x.plancia").to_string_lossy()).unwrap();
        assert!(free(&p, &d.join("x.plancia")).is_err());
        change(&p, |b| Ok(b.vaults.iter_mut().for_each(|e| e.hidden = e.id == A))).unwrap();
        assert!(free(&p, &d.join("x.plancia")).is_ok());
        fs::remove_dir_all(p.program_dir()).unwrap()
    }
    #[test]
    fn names() {
        let b = Book { vaults: vec![entry(A, "Lavoro".into())], ..Book::default() }.tidy();
        assert_eq!(good_name(&b, FIRST, "  Casa   mia ").unwrap(), "Casa mia");
        assert!(good_name(&b, FIRST, "LAVORO").is_err() && good_name(&b, A, "LAVORO").is_ok());
        for bad in ["", "  ", &"x".repeat(41), "a\u{7}b"] {
            assert!(good_name(&b, FIRST, bad).is_err(), "{bad:?}")
        }
        for (n, is) in
            [("Büro 1", "Büro 1"), ("../..", A), ("a/b\\c:", "abc"), ("NUL", A), ("com1", A), ("casa.", "casa")]
        {
            assert_eq!(folder(n, A), is, "{n}")
        }
    }
    #[test]
    fn open_elsewhere() {
        let p = here();
        assert!(!in_use(&p));
        let a = Hold::take(&p);
        assert!(in_use(&p) && a.mine());
        // The second one waits a second, then knows that it isn't alone, until the first ends.
        let b = Hold::take(&p);
        assert!(!b.mine() && a.mine());
        drop(a);
        assert!(!in_use(&p) && b.mine() && in_use(&p));
        drop(b);
        // The file stays, and says nothing by itself.
        assert!(p.in_use().exists() && !in_use(&p));
        fs::remove_dir_all(p.program_dir()).unwrap()
    }
    /// Two at once: nobody's change gets lost.
    #[test]
    fn one_at_a_time() {
        let p = here();
        std::thread::scope(|s| {
            for n in 0..8 {
                let p = &p;
                s.spawn(move || {
                    for m in 0..10 {
                        let add = |b: &mut Book| {
                            Ok(b.vaults.push(entry(&format!("{:012x}", n * 100 + m), format!("{n} {m}"))))
                        };
                        change(p, add).unwrap()
                    }
                });
            }
        });
        assert_eq!(load(&p).vaults.len(), 81);
        fs::remove_dir_all(p.program_dir()).unwrap()
    }
}
