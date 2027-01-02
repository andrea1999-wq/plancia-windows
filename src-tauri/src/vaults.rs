//! The vaults of this PC, for example "Work" and "Private". Each is open in a Plancia of its own, with its own window,
//! memory and folder: two vaults can be open together and never mix.
//! The first one is where it has always been; the others are in `archivi/<id>`. `archivi.json` holds their names and the
//! few settings they have in common. It appears with the second vault.
use crate::{
    app::{App, test},
    badge, drive,
    places::{Places, REGISTRY, VAULT},
    store::{sweep, write_atomic},
    tr,
    vault::{self, Kdf},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
    time::{Duration, Instant, SystemTime},
};
use tauri::Manager;

/// Settings that are the same in every vault.
const SHARED: [&str; 4] = ["lang", "theme", "fontSize", "terminalKeys"];
/// In each vault's own settings: what they were the last time all agreed.
const COMMON: &str = "comuni";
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
    /** When name and colour were chosen: see `agree`. */
    #[serde(default = "provisional")]
    at: i64,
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
/// Somebody else holds it.
struct Taken;
/// A file that is locked as long as it stays open, for the other Plancias to see. They look by trying to lock it, so at
/// first it may seem taken: for `wait` it is tried again. None = this disk knows no locks, and nobody can be recognised.
fn lock(at: &Path, wait: Duration) -> Result<Option<File>, Taken> {
    let Ok(f) = File::options().create(true).truncate(false).write(true).open(at) else { return Ok(None) };
    let end = Instant::now() + wait;
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(Some(f)),
            Err(fs::TryLockError::Error(_)) => return Ok(None),
            Err(fs::TryLockError::WouldBlock) if Instant::now() > end => return Err(Taken),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}
fn locked(at: &Path) -> bool {
    let Ok(f) = File::options().write(true).open(at) else { return false };
    matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock))
}
/// Makes this vault ours until the end of the program: to be kept, and to be taken before anything in its folder is
/// touched. Err = it is open in another Plancia, which the system doesn't always prevent: without the desktop's message
/// bus on Linux, or with the same user signed in twice on Windows. Two on the same vault would overwrite each other.
pub fn take(p: &Places) -> Result<Option<File>, String> {
    let hold = lock(&p.in_use(), Duration::from_secs(5))
        .map_err(|_| tr!("Questo archivio è già aperto in un'altra Plancia"))?;
    // Nobody else writes here now, except for the list, which is in the first vault's folder and has its own lock.
    if hold.is_some() {
        sweep(p.vault_dir(), |n| n != REGISTRY, Duration::ZERO);
        sweep(&p.backups(), |_| true, Duration::ZERO)
    }
    Ok(hold)
}
/// What this Plancia knows about the others.
#[derive(Default)]
pub struct Vaults {
    /** The file about which the user has been told that it is another vault's. */
    told: Mutex<String>,
    seen: Mutex<(Option<SystemTime>, Vec<Value>)>,
}

/// An id ends up in a path: nothing but what `add` makes.
fn good(id: &str) -> bool {
    id.len() == 12 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
/// Only what it was called here when it was added: what the vault itself says counts more. 0 = nobody has named it.
fn provisional() -> i64 {
    1
}
fn entry(id: &str, name: String) -> Entry {
    Entry { id: id.into(), name, color: String::new(), at: 0, hidden: false, more: Map::new() }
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
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let b = recovered(p);
            if b.vaults.len() > 1 { Err(Bad::Broken) } else { Ok(b) }
        }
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
        .filter(|id| good(id) && !untouched(&p.beside(id)))
        .collect();
    ids.sort();
    let vaults = ids.iter().zip(2..).map(|(id, n)| entry(id, tr!("Archivio {0}", n))).collect();
    Book { vaults, ..Book::default() }.tidy()
}
fn load(p: &Places) -> Book {
    read(p).unwrap_or_else(|_| recovered(p))
}
/// Is there more than one vault? With one there is no list, and nothing to keep apart.
fn several(p: &Places) -> bool {
    p.registry().exists() || load(p).vaults.len() > 1
}
/// One Plancia at a time, but nobody waits forever: whoever holds it may be stuck on a drive that doesn't answer.
fn turn(at: &Path) -> Result<Option<File>, String> {
    lock(at, Duration::from_secs(3)).map_err(|_| tr!("Un'altra finestra di Plancia è occupata: riprova tra poco"))
}
/// Changes the list: what another Plancia has just written is read again first.
fn change<T>(p: &Places, f: impl FnOnce(&mut Book) -> Result<T, String>) -> Result<T, String> {
    let turn = turn(&p.registry_lock())?;
    if turn.is_some() {
        sweep(p.program_dir(), |n| n == REGISTRY, Duration::ZERO)
    }
    let put =
        |b: &Book| write_atomic(&p.registry(), &serde_json::to_string_pretty(b).unwrap()).map_err(|e| e.to_string());
    let mut b = match read(p) {
        Ok(b) => b,
        Err(Bad::Disk(m)) => return Err(m),
        Err(Bad::Broken) => {
            // At once, and whatever happens next: without a list the other vaults would be forgotten.
            let _ = fs::copy(p.registry(), p.registry().with_extension("rovinato.json"));
            let b = recovered(p);
            put(&b)?;
            b
        }
    };
    let was = b.clone();
    let r = f(&mut b)?;
    if b != was {
        put(&b)?
    }
    Ok(r)
}

/// Which vault this Plancia is for: the one asked for, otherwise the last one used. If that one is closed and only one
/// other is open, whoever clicks on Plancia's icon means the open one.
pub fn chosen(first: &Places, args: impl IntoIterator<Item = String>) -> Places {
    let mut args = args.into_iter();
    let asked = args.by_ref().find(|a| a == ARG).and_then(|_| args.next());
    let b = load(first);
    let shown = |id: &str| b.of(id).is_some_and(|e| !e.hidden);
    let id = match asked.as_deref() {
        Some(FIRST) => "",
        Some(id) if good(id) && shown(id) => id,
        _ => {
            let last = if shown(&b.last) && first.beside(&b.last).vault_file().is_file() { &*b.last } else { "" };
            let open: Vec<&str> = b.shown().map(|e| &*e.id).filter(|id| in_use(&first.beside(id))).collect();
            if let [one] = open[..] { one } else { last }
        }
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
    locked(&p.in_use())
}
/// As long as an OpenVPN of this vault is on: it changes the routes of the whole PC, for the other vaults too.
pub fn hold_openvpn(p: &Places) -> Option<File> {
    lock(&p.openvpn_on(), Duration::from_millis(500)).ok().flatten()
}
/// The other vaults that have an OpenVPN on, by name.
pub fn with_openvpn(p: &Places) -> Vec<String> {
    let b = load(p);
    b.vaults
        .iter()
        .filter(|e| e.id != p.id() && locked(&p.beside(&e.id).openvpn_on()))
        .map(|e| e.name.clone())
        .collect()
}
/// To be called at the start: this vault is the last one used.
pub fn begin(app: &App) {
    // Plancia has ended while the user was being asked: that is no yes.
    if app.settings().get(NEXT).is_some() {
        let _ = back(app);
    }
    last(app);
    // An earlier version, which doesn't know the list, may have changed what is in common: that is the newest.
    let set = app.settings();
    if let Some(was) = set[COMMON].as_object() {
        share(app, &changed(was, &common(&set)))
    }
    refresh(app);
}
pub fn last(app: &App) {
    let id = app.places.id();
    if several(&app.places) {
        let _ = change(&app.places, |b| {
            b.last = id.into();
            Ok(())
        });
    }
}
/// What an earlier version didn't know at all hasn't been changed there.
fn changed(was: &Map<String, Value>, now: &Map<String, Value>) -> Vec<String> {
    now.iter().filter(|(k, v)| was.get(*k).is_some_and(|w| w != *v)).map(|(k, _)| k.clone()).collect()
}
fn common(set: &Value) -> Map<String, Value> {
    SHARED.iter().map(|k| (k.to_string(), set[*k].clone())).collect()
}
/// After a change of these settings here: the other vaults take over what they have in common. Only what has changed: the
/// rest may be newer there.
pub fn share(app: &App, keys: &[String]) {
    if keys.iter().any(|k| SHARED.contains(&&**k)) && several(&app.places) {
        let _ = change(&app.places, |b| {
            b.shared.extend(common(&app.settings()).into_iter().filter(|(k, _)| keys.contains(k)));
            Ok(())
        });
        refresh(app);
    }
}
/// Name and colour travel with the vault, so that it is called the same on every device. The list has them too, for when
/// it is locked. The newer of the two counts.
fn agree(app: &App) -> Result<(), String> {
    let (p, id) = (&app.places, app.places.id());
    if app.store.status() != "aperto" || !several(p) {
        return Ok(());
    }
    let Some(here) = load(p).of(id).cloned() else { return Ok(()) };
    let there = || app.store.get_as(vault::LABEL, vault::LABEL);
    let mut own = there();
    if here.at > own.as_ref().map_or(0, vault::at) && here.name != tr!("Principale") {
        let item = json!({ "id": vault::LABEL, "type": vault::LABEL, "name": here.name, "color": here.color });
        app.store.put(vec![item])?;
        own = there()
    }
    let Some(own) = own.filter(|o| vault::at(o) > here.at) else { return Ok(()) };
    change(p, |b| {
        // Another vault may be called like that on this PC: then the name from here stays.
        let name = good_name(b, id, own["name"].as_str().unwrap_or("")).ok().filter(|n| !given_up(b, n));
        if let Some(e) = b.vaults.iter_mut().find(|e| e.id == id) {
            e.at = vault::at(&own);
            e.name = name.unwrap_or_else(|| e.name.clone());
            if let Some(c) = own["color"].as_str().filter(|c| badge::valid(c)) {
                e.color = c.into()
            }
        }
        Ok(())
    })
}
/// Looks at the list and at which vaults are open. True = something has changed.
pub fn refresh(app: &App) -> bool {
    // If the disk doesn't accept it now, it is tried again in a moment.
    let _ = agree(app);
    let at = fs::metadata(app.places.registry()).and_then(|m| m.modified()).ok();
    let b = load(&app.places);
    let mut now: Vec<Value> = b
        .shown()
        .map(|e| {
            let me = e.id == app.places.id();
            let open = me || in_use(&app.places.beside(&e.id));
            json!({ "id": e.id, "name": e.name, "color": e.color, "me": me, "open": open })
        })
        .collect();
    if let [one] = &mut now[..]
        && let Some(o) = app.store.get_as(vault::LABEL, vault::LABEL)
    {
        // With one vault nothing shows its name, but the second one brings it up.
        for k in ["name", "color"] {
            one[k] = o[k].clone()
        }
    }
    let (was, before) = std::mem::replace(&mut *app.vaults.seen.lock().unwrap(), (at, now.clone()));
    let set = common(&app.settings());
    let new = b.shared.iter().filter(|(k, v)| set.get(*k).is_some_and(|x| x != *v));
    let new: Vec<_> = new.map(|(k, v)| (k.clone(), v.clone())).collect();
    let new = if was != at { new } else { vec![] };
    if !new.is_empty() {
        let d = crate::app::defaults();
        // A value of another kind comes from a damaged list.
        let fits =
            |k: &str, v: &Value| d.get(k).is_some_and(|y| std::mem::discriminant(y) == std::mem::discriminant(v));
        let _ = app.set(|o| o.extend(new.iter().filter(|(k, v)| fits(k, v)).cloned()));
        app.apply_lang();
    }
    let all = Value::Object(common(&app.settings()));
    if b.vaults.len() > 1 && app.settings()[COMMON] != all {
        let _ = app.set(|o| drop(o.insert(COMMON.into(), all)));
    }
    if new.is_empty() && before == now {
        return false;
    }
    for (name, w) in app.h.webview_windows() {
        if name == "main" {
            let _ = w.set_title(&title(app));
        }
        mark(app, &w)
    }
    true
}
/// Every vault on the list, this one included.
pub fn list(app: &App) -> Vec<Value> {
    app.vaults.seen.lock().unwrap().1.clone()
}
fn called(name: &str) -> String {
    format!("{name} – Plancia")
}
/// The name tells two windows apart. With one vault there is nothing to tell apart.
pub fn title(app: &App) -> String {
    let l = list(app);
    match l.iter().find(|v| v["me"] == true) {
        Some(v) if l.len() > 1 => called(v["name"].as_str().unwrap_or("")),
        _ => "Plancia".into(),
    }
}
/// None = there is only one vault; empty = it has no colour.
fn color(app: &App) -> Option<String> {
    let l = list(app);
    let me = l.iter().find(|v| v["me"] == true).filter(|_| l.len() > 1)?;
    Some(me["color"].as_str().unwrap_or("").into())
}
/// The colour on the window's icon, and in the taskbar if no other vault's window is in front.
pub fn mark(app: &App, w: &tauri::WebviewWindow) {
    badge::show(w, color(app).as_deref());
    #[cfg(windows)]
    if badge::in_front(w) || !list(app).iter().any(|v| v["open"] == true && v["me"] != true) {
        badge::taskbar(w, color(app).as_deref())
    }
}
/// Keeps the taskbar right. A window that was made behind the others believes it has the keyboard already, and isn't told
/// when it really comes to the front.
#[cfg(windows)]
pub fn watch(app: &'static App) {
    std::thread::spawn(move || {
        let mut was = 0;
        loop {
            std::thread::sleep(Duration::from_millis(300));
            let now = badge::front();
            if now != was && now != 0 {
                app.h.webview_windows().values().for_each(|w| ahead(app, w))
            }
            was = now
        }
    });
}
/// This window has the keyboard.
pub fn ahead(_app: &App, _w: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if badge::in_front(_w) {
        badge::taskbar(_w, color(_app).as_deref())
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

/// This program, as it has to be started again. It is also shown to the user: on Windows without the `\\?\` that
/// other programs don't understand.
pub fn program() -> PathBuf {
    let me = std::env::current_exe().unwrap_or_default();
    let var = |k| std::env::var_os(k).map(PathBuf::from);
    appimage(&me, var("APPIMAGE"), var("APPDIR")).unwrap_or_else(|| replaced(me))
}
/// An AppImage leaves these names to whatever it starts, a terminal for example: they count only if this is the one.
fn appimage(me: &Path, file: Option<PathBuf>, dir: Option<PathBuf>) -> Option<PathBuf> {
    let dir = dir.filter(|d| !d.as_os_str().is_empty())?;
    file.filter(|_| me.starts_with(real(&dir)))
}
/// Linux adds this when a package was updated while Plancia is open.
fn replaced(me: PathBuf) -> PathBuf {
    match me.to_string_lossy().strip_suffix(" (deleted)") {
        Some(new) if Path::new(new).is_file() => new.into(),
        _ => me,
    }
}
/// Opens a vault in a Plancia of its own. If it is open already its window comes to the front.
pub fn open(app: &App, id: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};
    if app.updater.installing() {
        return Err(tr!("Plancia si sta aggiornando: riprova tra poco"));
    }
    let Some(_name) = load(&app.places).of(id).filter(|e| !e.hidden).map(|e| e.name.clone()) else {
        return Err(tr!("Questo archivio non è più nell'elenco"));
    };
    let mut c = Command::new(program());
    c.args([ARG, outside(id)]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut kid = c.spawn().map_err(|e| e.to_string())?;
    // On Linux whoever started it has to collect it at the end.
    std::thread::spawn(move || kid.wait());
    #[cfg(windows)]
    std::thread::spawn(move || badge::bring(&called(&_name)));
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
/// The name of a vault taken off the list: `add` would no longer find it.
fn given_up(b: &Book, name: &str) -> bool {
    b.vaults.iter().any(|e| e.hidden && e.name.to_lowercase() == name.to_lowercase())
}
/// A new vault, still empty: its window asks whether to create it or to open the file of one that exists. `first` = what
/// the one that was alone until now is called, which nobody had to ask before.
pub fn add(app: &App, name: &str, color: &str, first: Option<(&str, &str)>) -> Result<String, String> {
    let (p, set) = (&app.places, app.settings());
    let id = change(p, |b| {
        if let (Some((name, color)), [e]) = (first, &b.vaults[..]) {
            let (was, at) = (e.name.clone(), e.at);
            rename(b, "", name, color)?;
            // Only what was proposed: if this vault has a name of its own, that comes up with the next unlocking.
            if b.vaults[0].name == was {
                b.vaults[0].at = at
            }
        }
        let name = good_name(b, FIRST, name)?;
        if !badge::valid(color) {
            return Err(crate::app::invalid());
        }
        if let Some(e) = b.vaults.iter_mut().find(|e| e.hidden && e.name.to_lowercase() == name.to_lowercase()) {
            (e.hidden, e.color) = (false, color.into());
            return Ok(e.id.clone());
        }
        let id = vault::hex::<6>()?;
        let to = p.beside(&id);
        to.create().map_err(|e| e.to_string())?;
        // It starts with this PC's habits, not with what this vault allows.
        let like: Map<_, _> = SHARED.iter().chain(&["shell"]).map(|k| (k.to_string(), set[*k].clone())).collect();
        write_atomic(&to.settings(), &serde_json::to_string_pretty(&like).unwrap()).map_err(|e| e.to_string())?;
        b.vaults.push(Entry { color: color.into(), at: provisional(), ..entry(&id, name) });
        b.shared = common(&set);
        Ok(id)
    })?;
    refresh(app);
    Ok(id)
}
pub fn edit(app: &App, id: &str, name: &str, color: &str) -> Result<(), String> {
    change(&app.places, |b| rename(b, id, name, color))?;
    refresh(app);
    Ok(())
}
fn rename(b: &mut Book, id: &str, name: &str, color: &str) -> Result<(), String> {
    let name = good_name(b, id, name)?;
    if given_up(b, &name) {
        return Err(tr!("Questo nome è di un archivio tolto dall'elenco: scegline un altro"));
    }
    if !badge::valid(color) {
        return Err(crate::app::invalid());
    }
    let e = b.vaults.iter_mut().find(|e| e.id == id && !e.hidden);
    let e = e.ok_or_else(|| tr!("Questo archivio non è più nell'elenco"))?;
    (e.name, e.color, e.at) = (name, color.into(), vault::now().max(e.at + 1));
    Ok(())
}
/// Nothing was ever created in this vault. In doubt something was: without the vault's file the daily copies count most.
pub fn untouched(p: &Places) -> bool {
    let none = |f: PathBuf| matches!(f.try_exists(), Ok(false));
    let copies = match fs::read_dir(p.backups()) {
        Ok(mut l) => l.next().is_some(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    none(p.vault_file()) && none(p.before_update()) && !copies
}
/// Takes a vault off the list. Its folder stays, except when nothing was ever created in it.
pub fn remove(app: &App, id: &str) -> Result<(), String> {
    take_off(&app.places, id)?;
    refresh(app);
    Ok(())
}
fn take_off(here: &Places, id: &str) -> Result<(), String> {
    let p = here.beside(id);
    change(here, |b| {
        if id.is_empty() || id == here.id() || in_use(&p) {
            return Err(tr!("Prima chiudi questo archivio"));
        }
        let Some(e) = b.vaults.iter_mut().find(|e| e.id == id) else { return Ok(()) };
        if !untouched(&p) {
            // Its file on the drive is free again, for example for a vault with another name.
            let mut o = settings(&p);
            let f = o.insert("syncFile".into(), json!(""));
            if let Some(f) = f.filter(|f| *f != "") {
                o.insert(WAS.into(), f);
            }
            put_settings(&p, &o)?;
            e.hidden = true;
            return Ok(());
        }
        for d in [Some(p.vault_dir().to_path_buf()), p.webview()].into_iter().flatten() {
            match fs::remove_dir_all(d) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
        }
        b.vaults.retain(|e| e.id != id);
        Ok(())
    })
}

// ---------- each vault its own file on the drive ----------
/// Where this vault had its file before it was disconnected or taken off the list: that place is offered first.
const WAS: &str = "syncFileWas";
/// Files of other vaults that the user doesn't want to merge with this one: they aren't offered again.
const NO: &str = "syncNo";
/// A file this vault has asked for, as long as it isn't settled. The other vaults leave it alone.
const NEXT: &str = "syncNext";
fn settings(p: &Places) -> Map<String, Value> {
    fs::read_to_string(p.settings()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn put_settings(p: &Places, o: &Map<String, Value>) -> Result<(), String> {
    write_atomic(&p.settings(), &serde_json::to_string_pretty(o).unwrap()).map_err(|e| e.to_string())
}
fn setting(o: &Map<String, Value>, k: &str) -> Option<PathBuf> {
    o.get(k).and_then(Value::as_str).filter(|f| !f.is_empty()).map(PathBuf::from)
}
/// The same file by another road is the same file, even if it isn't there yet.
fn real(f: &Path) -> PathBuf {
    let up = || Some(f.parent()?.canonicalize().ok()?.join(f.file_name()?));
    f.canonicalize().ok().or_else(up).unwrap_or_else(|| f.into())
}
/// Which vault a file belongs to can be read without the password: each has a salt of its own. It changes with the
/// password.
fn origin(f: &Path) -> Option<Kdf> {
    vault::parse(&fs::read_to_string(f).ok()?).ok().map(|e| e.kdf)
}
/// One of the two would be taken for the copy a drive makes of a conflict, and merged into the other.
fn conflicting(a: &Path, b: &Path) -> bool {
    let (Some(x), Some(y)) = (a.file_stem().and_then(|n| n.to_str()), b.file_stem().and_then(|n| n.to_str())) else {
        return false;
    };
    let pc = drive::pc();
    a.parent() == b.parent()
        && a.extension() == b.extension()
        && [(x, y), (y, x)].iter().any(|(x, y)| x.strip_prefix(y).is_some_and(|rest| drive::is_conflict(rest, &pc)))
}
/// Another vault of this PC, with the file it has on a drive and the salts that lead to it.
struct Other {
    entry: Entry,
    local: PathBuf,
    far: Vec<PathBuf>,
    salts: Vec<Kdf>,
}
/// Their drives are asked all at once and not for long: one that doesn't answer must not stop this window. Then what the
/// settings say has to do.
fn others(p: &Places, b: &Book) -> Vec<Other> {
    let mut l: Vec<Other> = b
        .vaults
        .iter()
        .filter(|e| e.id != p.id())
        .map(|e| {
            let o = p.beside(&e.id);
            let set = settings(&o);
            let far = ["syncFile", NEXT].iter().filter(|_| !e.hidden).filter_map(|k| setting(&set, k)).collect();
            let salts = origin(&o.vault_file()).into_iter().collect();
            Other { entry: e.clone(), local: real(&o.vault_file()), far, salts }
        })
        .collect();
    let (tx, rx) = mpsc::channel();
    for (n, o) in l.iter().enumerate() {
        for (m, f) in o.far.iter().cloned().enumerate() {
            let tx = tx.clone();
            std::thread::spawn(move || tx.send((n, m, real(&f), origin(&f))));
        }
    }
    drop(tx);
    let end = Instant::now() + Duration::from_millis(1500);
    while let Ok((n, m, f, k)) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        l[n].far[m] = f;
        // Another device may have written it last, with a salt of its own.
        l[n].salts.extend(k)
    }
    l
}
/// Why this vault can't have this file: another one of this PC has it, by its place or by its content. Whether two vaults
/// have anything in common is the engine's business, which looks inside: see `strangers`.
fn refusal(p: &Places, l: &[Other], file: &Path) -> Option<String> {
    let at = real(file);
    for o in l.iter().filter(|o| !o.entry.hidden) {
        let name = &o.entry.name;
        if o.local == at || o.far.iter().any(|f| *f == at || f == file) {
            return Some(tr!(
                "Questo file è già dell'archivio \"{0}\": due archivi nello stesso file si mescolerebbero",
                name
            ));
        }
        if o.far.iter().any(|f| conflicting(f, &at)) {
            return Some(tr!(
                "Accanto al file dell'archivio \"{0}\" questo passerebbe per una sua copia in conflitto: spostalo in un'altra cartella",
                name
            ));
        }
    }
    // By another road, for example the name of a server, only the content says it.
    let (k, mine) = (origin(&at)?, origin(&p.vault_file()));
    if mine.as_ref() == Some(&k) {
        return None;
    }
    // A vault that is still empty may start from the file of one that was taken off the list: nothing gets mixed.
    let o = l.iter().filter(|o| !o.entry.hidden || mine.is_some()).find(|o| o.salts.contains(&k))?;
    Some(tr!(
        "In questo file c'è l'archivio \"{0}\", che hai già qui. Se ne vuoi una copia separata, cambia prima la password principale di uno dei due",
        o.entry.name
    ))
}
/// Before reading a file as this vault's. False = it is one of Plancia's own copies: what is in it may be taken over, but
/// it must not be written.
pub fn free(p: &Places, file: &Path) -> Result<bool, String> {
    let (l, at) = (others(p, &load(p)), real(file));
    if at.starts_with(real(p.program_dir())) && !l.iter().any(|o| o.local == at) {
        return Ok(false);
    }
    refusal(p, &l, file).map_or(Ok(true), Err)
}
/// This vault wants to be synced with this file. Two vaults can't take the same one, not even at the same moment. The
/// earlier place counts until `settle`: whatever happens in between, at the next start it is still the one.
pub fn claim(app: &App, file: &str) -> Result<(), String> {
    let put = || app.set(|o| drop(o.insert(NEXT.into(), json!(file))));
    if file.is_empty() {
        return put();
    }
    let (p, f) = (&app.places, Path::new(file));
    if real(f).starts_with(real(p.program_dir())) {
        return Err(tr!("Questa è la cartella di Plancia: scegline una dentro il tuo drive"));
    }
    if !several(p) {
        return put();
    }
    // Not the list's own turn: looking at the drives takes a while.
    let _turn = turn(&p.claim_lock())?;
    refusal(p, &others(p, &load(p)), f).map_or_else(put, Err)
}
/// The claimed file is this vault's from now on.
pub fn settle(app: &App) -> Result<(), String> {
    let works = app.store.sync_state()["state"] == "ok";
    app.set(|o| {
        let Some(next) = o.shift_remove(NEXT) else { return };
        let old = o.insert("syncFile".into(), next.clone()).filter(|f| *f != "" && *f != next);
        if works {
            // What the user didn't want before is now what the user wants.
            o.shift_remove(WAS);
            if let Some(l) = o.get_mut(NO).and_then(Value::as_array_mut) {
                l.retain(|x| x["file"] != next)
            }
        } else if let Some(f) = old {
            o.insert(WAS.into(), f);
        }
    })
}
/// Is this where the vault already is, or was? Then another password in it means that it was changed on another PC.
pub fn known(app: &App, file: &str) -> bool {
    let set = app.settings();
    ["syncFile", WAS].iter().any(|k| set[*k] == file)
}
/// It isn't: the earlier place stays. Returns it.
pub fn back(app: &App) -> Result<String, String> {
    app.set(|o| drop(o.shift_remove(NEXT)))?;
    Ok(app.settings()["syncFile"].as_str().unwrap_or("").into())
}
/// Another vault was in this file and the user didn't want it. That holds as long as it is there, also when the file has
/// gone for a moment; if it is this vault's own, or a third one's, it doesn't count.
fn declined(p: &Places, o: &Map<String, Value>, f: &Path) -> bool {
    let l = o.get(NO).and_then(Value::as_array).into_iter().flatten();
    let salts: Vec<&str> =
        l.filter(|x| x["file"].as_str().map(Path::new) == Some(f)).filter_map(|x| x["salt"].as_str()).collect();
    !salts.is_empty()
        && origin(f).is_none_or(|k| salts.contains(&&*k.salt) && origin(&p.vault_file()).as_ref() != Some(&k))
}
/// Another vault is in this file, and it stays there: for this one another place is offered.
pub fn decline(app: &App, file: &str) -> Result<(), String> {
    let salt = origin(Path::new(file)).map_or_else(String::new, |k| k.salt);
    app.set(|o| {
        let mut l = o.get(NO).and_then(Value::as_array).cloned().unwrap_or_default();
        l.retain(|x| x["file"] != file);
        l.push(json!({ "file": file, "salt": salt }));
        o.insert(NO.into(), json!(l));
    })
}
/// Syncs. If another vault's file has appeared in this one's place nothing is merged, and the user is told once.
pub fn sync(app: &App) -> bool {
    let new = app.store.sync();
    let set = app.settings();
    // While the user is being asked about a file there is nothing else to say.
    if set.get(NEXT).is_some() {
        return new;
    }
    let (state, f) = (app.store.sync_state(), set["syncFile"].as_str().unwrap_or("").to_string());
    let mut told = app.vaults.told.lock().unwrap();
    if state["state"] == "ok" {
        told.clear()
    } else if state["state"] == "estraneo" && *told != f {
        *told = f.clone();
        let _ = decline(app, &f);
        let what = tr!("Scegli un altro posto in Impostazioni → Sincronizzazione.");
        app.send("main", "notice", json!({ "message": format!("{}. {what}", vault::stranger()), "bad": true }));
        return true;
    }
    new
}
/// A folder's name that every system and every drive accepts.
fn folder(name: &str, id: &str) -> String {
    let n: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    let n = n.trim();
    let device = ["con", "prn", "aux", "nul"].contains(&&*n.to_lowercase())
        || n.len() == 4 && ["com", "lpt"].iter().any(|d| n.to_lowercase().starts_with(d));
    if n.is_empty() || device { outside(id).into() } else { n.into() }
}
/// A drive, as this vault sees it.
pub struct Spot {
    /** Where the vault is, or will be. */
    pub file: PathBuf,
    /** Other vaults that are there, by the name of their folder: for a PC that doesn't know them yet. */
    pub more: Vec<(String, PathBuf)>,
}
/// `usual` is where a vault is if nobody else has that place: see `drive::find`. `empty`: nothing was created here yet.
/// Only then others are offered, to start from one of them.
pub fn on_drives(p: &Places, usual: Vec<PathBuf>, empty: bool) -> Vec<Spot> {
    let (b, set) = (load(p), settings(p));
    let l = others(p, &b);
    let free = |f: &Path| !declined(p, &set, f) && refusal(p, &l, f).is_none();
    usual
        .into_iter()
        .map(|usual| {
            let file = spot(p, &b, &set, &usual, free);
            let more = if empty { also_there(&usual, &file, free) } else { vec![] };
            Spot { file, more }
        })
        .collect()
}
/// Where it is already, or was; otherwise the usual place; if another vault has that, a folder with this one's name.
fn spot(p: &Places, b: &Book, set: &Map<String, Value>, usual: &Path, free: impl Fn(&Path) -> bool) -> PathBuf {
    let inside = |f: &Path, d: Option<&Path>| d.is_some_and(|d| real(f).starts_with(real(d)));
    let plancia = usual.parent();
    if let Some(f) = setting(set, "syncFile").filter(|f| inside(f, plancia) && !declined(p, set, f)) {
        return f;
    }
    // Also in a folder the user had chosen, as long as it is on this drive.
    if let Some(f) = setting(set, WAS).filter(|f| inside(f, plancia.and_then(Path::parent)) && f.is_file() && free(f)) {
        return f;
    }
    if free(usual) {
        return usual.into();
    }
    let (id, name) = (outside(p.id()), b.of(p.id()).map_or("", |e| &e.name));
    let name = folder(name, id);
    let at = |n: &str| usual.with_file_name(n).join(VAULT);
    // Two names can give the same folder.
    Some(at(&name)).filter(|f| free(f)).unwrap_or_else(|| at(&format!("{name} {}", id.get(..4).unwrap_or(id))))
}
fn also_there(usual: &Path, mine: &Path, free: impl Fn(&Path) -> bool) -> Vec<(String, PathBuf)> {
    let mut l: Vec<(String, PathBuf)> = usual
        .parent()
        .and_then(|d| fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path().join(VAULT))))
        .filter(|(_, f)| f.is_file() && f != mine && free(f))
        .collect();
    l.sort();
    l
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
            change(p, |b| {
                b.vaults.push(entry(id, name.to_string()));
                Ok(())
            })
            .unwrap();
            p.beside(id).create().unwrap();
            fs::write(p.beside(id).vault_file(), "x").unwrap()
        }
    }
    fn set_sync(p: &Places, f: &Path) {
        let mut o = settings(p);
        o.insert("syncFile".into(), json!(f));
        put_settings(p, &o).unwrap()
    }
    fn on_drive(p: &Places, usual: PathBuf) -> PathBuf {
        on_drives(p, vec![usual], false).remove(0).file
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
        change(&p, |b| {
            b.last = B.into();
            Ok(())
        })
        .unwrap();
        assert_eq!((id(&p, &["plancia", "--avvio"]), id(&p, &["plancia", ARG, FIRST])), (B.into(), "".into()));
        // Paths, missing values and vaults that aren't there any more lead to the last one, never elsewhere.
        for bad in ["../..", "", "0123456789AB", "0123456789ac"] {
            assert_eq!(id(&p, &["plancia", ARG, bad]), B, "{bad}")
        }
        assert_eq!(id(&p, &["plancia", ARG]), B);
        // The last one is closed and only one other is open: that is the one meant. With two open nobody can tell.
        let a = take(&p.beside(A)).unwrap();
        assert_eq!((id(&p, &["plancia"]), id(&p, &["plancia", ARG, FIRST])), (A.into(), "".into()));
        let first = take(&p).unwrap();
        assert_eq!(id(&p, &["plancia"]), B);
        drop((a, first));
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
        // The list is written again at once: also when nothing changes, as at every start, and when the change fails.
        for (broken, fails) in [(Some("{"), false), (Some("{"), true), (None, false), (None, true)] {
            match broken {
                Some(t) => fs::write(p.registry(), t).unwrap(),
                None => fs::remove_file(p.registry()).unwrap(),
            }
            let r = change(&p, |_| if fails { Err("no".to_string()) } else { Ok(()) });
            assert_eq!(r.is_err(), fails);
            let l: Book = serde_json::from_str(&fs::read_to_string(p.registry()).unwrap()).unwrap();
            assert_eq!(l.vaults.len(), 2, "{broken:?} {fails}")
        }
        assert!(p.registry().with_extension("rovinato.json").exists());
        // Its own file is missing too, but there is a copy of it.
        let (gone, copy) = (p.beside(A).vault_file(), p.beside(A).backups().join("archivio-2027-01-01.plancia"));
        fs::create_dir_all(p.beside(A).backups()).unwrap();
        fs::rename(&gone, &copy).unwrap();
        fs::write(p.registry(), "{").unwrap();
        assert!(load(&p).of(A).is_some());
        fs::rename(&copy, &gone).unwrap();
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
        let d = p.program_dir().with_extension("drive").join("Plancia");
        fs::create_dir_all(&d).unwrap();
        let (a, usual) = (p.beside(A), d.join(VAULT));
        assert_eq!(on_drive(&a, usual.clone()), usual);
        set_sync(&p, &usual);
        // Also when the file isn't there yet, and by another road.
        for f in [usual.clone(), d.join("../Plancia").join(VAULT), p.vault_file()] {
            assert!(free(&a, &f).unwrap_err().contains("Principale"), "{f:?}");
            assert!(free(&p, &f).is_ok() || f == p.vault_file())
        }
        assert_eq!(on_drive(&p, usual.clone()), usual);
        assert_eq!(on_drive(&a, usual.clone()), d.join("Lavoro").join(VAULT));
        // "Con" is a device on Windows.
        assert_eq!(on_drive(&p.beside(B), usual.clone()), d.join(B).join(VAULT));
        // Next to it, under the name a drive gives to a conflict, it would be merged.
        assert!(free(&a, &d.join("archivio (1).plancia")).unwrap_err().contains("conflitto"));
        assert!(free(&a, &d.join("lavoro.plancia")).unwrap());
        // A daily copy of another vault can be looked at, but it isn't a file to write in.
        fs::create_dir_all(p.backups()).unwrap();
        fs::write(p.backups().join("archivio-2027-01-01.plancia"), "x").unwrap();
        assert!(!free(&a, &p.backups().join("archivio-2027-01-01.plancia")).unwrap());
        // Whoever is off the list doesn't hold a file.
        set_sync(&a, &d.join("x.plancia"));
        assert!(free(&p, &d.join("x.plancia")).is_err());
        change(&p, |b| Ok(b.vaults.iter_mut().for_each(|e| e.hidden = e.id == A))).unwrap();
        assert!(free(&p, &d.join("x.plancia")).is_ok());
        fs::remove_dir_all(d.parent().unwrap()).unwrap();
        fs::remove_dir_all(p.program_dir()).unwrap()
    }
    const PW: &str = "la-stessa-password";
    fn made(p: &Places) {
        p.create().unwrap();
        crate::store::Store::new(p.vault_dir()).unwrap().create(PW).unwrap()
    }
    /// The same password everywhere, and no vault says any more which file it had: the content does.
    #[test]
    fn by_its_content() {
        let p = here();
        with(&p, &[(A, "Lavoro"), (B, "Privato")]);
        let (a, b) = (p.beside(A), p.beside(B));
        for v in [&p, &a] {
            fs::remove_file(v.vault_file()).ok();
            made(v)
        }
        fs::remove_file(b.vault_file()).unwrap();
        let usual = p.program_dir().with_extension("drive").join("Plancia").join(VAULT);
        fs::create_dir_all(usual.parent().unwrap()).unwrap();
        fs::copy(p.vault_file(), &usual).unwrap();
        assert!(free(&a, &usual).unwrap_err().contains("Principale"));
        assert_eq!(on_drive(&a, usual.clone()), usual.with_file_name("Lavoro").join(VAULT));
        assert!(free(&b, &usual).is_err());
        assert!(free(&p, &usual).unwrap());
        // Another device has written the file last, with a salt of its own, and it is reached by another road.
        let far = Places::new(usual.with_file_name("altro"));
        made(&far);
        fs::copy(far.vault_file(), &usual).unwrap();
        set_sync(&p, &usual);
        let road = usual.with_file_name("strada");
        fs::create_dir_all(&road).unwrap();
        fs::copy(&usual, road.join(VAULT)).unwrap();
        assert!(free(&b, &road.join(VAULT)).unwrap_err().contains("Principale"));
        fs::remove_dir_all(road).unwrap();
        set_sync(&p, Path::new(""));
        // Off the list: a vault with content is still not merged with it, an empty one may start from it.
        change(&p, |l| Ok(l.vaults.iter_mut().for_each(|e| e.hidden = e.id == A))).unwrap();
        fs::copy(a.vault_file(), &usual).unwrap();
        assert!(free(&p, &usual).unwrap_err().contains("Lavoro") && free(&b, &usual).unwrap());
        // The others that are there, by their folder; those that belong to somebody here aren't offered.
        fs::copy(p.vault_file(), usual.with_file_name("x.plancia")).unwrap();
        for n in ["Casa", "Principale"] {
            fs::create_dir_all(usual.with_file_name(n)).unwrap()
        }
        fs::copy(far.vault_file(), usual.with_file_name("Casa").join(VAULT)).unwrap();
        fs::copy(p.vault_file(), usual.with_file_name("Principale").join(VAULT)).unwrap();
        let l: Vec<String> =
            on_drives(&b, vec![usual.clone()], true).remove(0).more.into_iter().map(|(n, _)| n).collect();
        assert_eq!(l, ["Casa", "altro"]);
        for d in [p.program_dir(), usual.parent().unwrap().parent().unwrap()] {
            fs::remove_dir_all(d).unwrap()
        }
    }
    /// A new name doesn't send a vault to a new folder, and whoever comes back finds the old one.
    #[test]
    fn stays_where_it_is() {
        let p = here();
        with(&p, &[(A, "Zwei"), (B, "Zwei!")]);
        let usual = p.program_dir().with_extension("drive").join("Plancia").join(VAULT);
        let (a, b, at) = (p.beside(A), p.beside(B), |n: &str| usual.with_file_name(n).join(VAULT));
        fs::create_dir_all(at("Zwei").parent().unwrap()).unwrap();
        fs::write(at("Zwei"), "x").unwrap();
        set_sync(&p, &usual);
        set_sync(&a, &at("Zwei"));
        // Two names, the same folder.
        assert_eq!(on_drive(&b, usual.clone()), at("Zwei ba98"));
        change(&p, |l| Ok(l.vaults.iter_mut().filter(|e| e.id == A).for_each(|e| e.name = "Casa".into()))).unwrap();
        assert_eq!(on_drive(&a, usual.clone()), at("Zwei"));
        take_off(&p, A).unwrap();
        assert_eq!(setting(&settings(&a), "syncFile"), None);
        change(&p, |l| Ok(l.vaults.iter_mut().for_each(|e| e.hidden = false))).unwrap();
        assert_eq!(on_drive(&a, usual.clone()), at("Zwei"));
        // In a folder of the user's own choice too.
        let own = usual.parent().unwrap().with_file_name("Team").join(VAULT);
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        fs::write(&own, "x").unwrap();
        let mut o = settings(&a);
        o.insert(WAS.into(), json!(own));
        put_settings(&a, &o).unwrap();
        assert_eq!(on_drive(&a, usual.clone()), own);
        // What the user didn't want isn't offered again, with one vault neither.
        o.insert(
            NO.into(),
            json!([own, usual.clone(), at("Casa")].map(|f: PathBuf| json!({ "file": f, "salt": "x" }))),
        );
        put_settings(&a, &o).unwrap();
        assert_eq!(on_drive(&a, usual.clone()), at("Casa 0123"));
        let one = here();
        assert_eq!(on_drive(&one, usual.clone()), usual);
        put_settings(&one, json!({ NO: [{ "file": usual, "salt": "x" }] }).as_object().unwrap()).unwrap();
        assert_eq!(on_drive(&one, usual.clone()), at("Principale"));
        // A third one's file is another matter, and this vault's own is always its own.
        fs::create_dir_all(usual.parent().unwrap()).unwrap();
        made(&one);
        let salt = origin(&one.vault_file()).unwrap().salt;
        fs::copy(one.vault_file(), &usual).unwrap();
        for s in ["x", &salt] {
            put_settings(&one, json!({ NO: [{ "file": usual, "salt": s }] }).as_object().unwrap()).unwrap();
            assert_eq!(on_drive(&one, usual.clone()), usual, "{s}")
        }
        let third = Places::new(one.program_dir().join("altro"));
        made(&third);
        fs::copy(third.vault_file(), &usual).unwrap();
        assert_eq!(on_drive(&one, usual.clone()), usual);
        let salt = origin(&usual).unwrap().salt;
        put_settings(&one, json!({ NO: [{ "file": usual, "salt": salt }] }).as_object().unwrap()).unwrap();
        assert_eq!(on_drive(&one, usual.clone()), at("Principale"));
        fs::remove_file(&usual).unwrap();
        fs::remove_dir_all(one.program_dir()).unwrap();
        // Another drive has nothing to do with it.
        let other = p.program_dir().join("altro/Plancia").join(VAULT);
        assert_eq!(on_drive(&a, other.clone()), other);
        for d in [p.program_dir(), usual.parent().unwrap().parent().unwrap()] {
            fs::remove_dir_all(d).unwrap()
        }
    }
    #[test]
    fn which_program() {
        let d = std::env::temp_dir().join(format!("plancia-programma-{}", uuid::Uuid::new_v4()));
        let (dir, file) = (d.join("mount"), d.join("Plancia.AppImage"));
        fs::create_dir_all(&dir).unwrap();
        let (here, there) = (real(&dir).join("usr/bin/plancia"), Path::new("/usr/bin/plancia"));
        let ask = |me: &Path, dir: &Path| appimage(me, Some(file.clone()), Some(dir.into()));
        assert_eq!(ask(&here, &dir), Some(file.clone()));
        // Started from another AppImage, and with the name left empty.
        assert!(ask(there, &dir).is_none() && ask(&here, Path::new("")).is_none());
        assert!(
            appimage(&here, Some(file.clone()), None).is_none() && appimage(&here, None, Some(dir.clone())).is_none()
        );
        let gone = d.join("plancia (deleted)");
        assert_eq!(replaced(gone.clone()), gone);
        fs::write(d.join("plancia"), "").unwrap();
        assert_eq!((replaced(gone), replaced(d.join("x"))), (d.join("plancia"), d.join("x")));
        fs::remove_dir_all(d).unwrap()
    }
    #[test]
    fn new_settings_are_no_change() {
        let m = |v: Value| v.as_object().unwrap().clone();
        let was = m(json!({ "lang": "it", "theme": "scuro" }));
        let now = m(json!({ "lang": "it", "theme": "chiaro", "terminalKeys": "mobaxterm" }));
        assert_eq!(changed(&was, &now), ["theme"])
    }
    #[test]
    fn taken_off() {
        let p = here();
        with(&p, &[(A, "Lavoro"), (B, "Vuoto")]);
        let (a, b) = (p.beside(A), p.beside(B));
        fs::remove_file(b.vault_file()).unwrap();
        fs::create_dir_all(b.backups()).unwrap();
        // Without its file, but with a copy of it: that copy is all there is.
        fs::remove_file(a.vault_file()).unwrap();
        fs::create_dir_all(a.backups()).unwrap();
        fs::write(a.backups().join("archivio-2027-01-01.plancia"), "x").unwrap();
        assert!(!untouched(&a) && untouched(&b));
        let open = take(&b).unwrap();
        assert!(take_off(&p, B).is_err() && take_off(&p, "").is_err() && take_off(&a, A).is_err());
        drop(open);
        take_off(&p, A).unwrap();
        assert!(a.backups().join("archivio-2027-01-01.plancia").exists() && load(&p).of(A).unwrap().hidden);
        // Also if somebody has already removed the folder.
        fs::remove_dir_all(b.vault_dir()).unwrap();
        take_off(&p, B).unwrap();
        assert!(load(&p).of(B).is_none());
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
        let soon = Duration::from_millis(50);
        assert!(!in_use(&p));
        let a = take(&p).unwrap().unwrap();
        assert!(in_use(&p) && lock(&p.in_use(), soon).is_err());
        // Whoever comes while the first is still closing waits for it.
        let b = std::thread::scope(|s| {
            let b = s.spawn(|| lock(&p.in_use(), Duration::from_secs(5)));
            std::thread::sleep(soon);
            drop(a);
            b.join().unwrap()
        });
        assert!(b.is_ok_and(|f| f.is_some()));
        // The file stays, and says nothing by itself.
        assert!(p.in_use().exists() && !in_use(&p));
        let a = p.beside(A);
        with(&p, &[(A, "Lavoro")]);
        assert!(with_openvpn(&p).is_empty());
        let on = hold_openvpn(&a);
        assert_eq!((with_openvpn(&p), with_openvpn(&a)), (vec!["Lavoro".into()], vec![]));
        drop(on);
        assert!(with_openvpn(&p).is_empty());
        fs::remove_dir_all(p.program_dir()).unwrap()
    }
    /// Plancia or the PC stopped in the middle of a write.
    #[test]
    fn leftovers() {
        let p = here();
        with(&p, &[(A, "Lavoro")]);
        let a = p.beside(A);
        let put = |p: &Places| {
            let l = [
                p.vault_dir().join(".archivio.plancia.4242.tmp"),
                p.vault_dir().join(".impostazioni.json.4242.tmp"),
                p.vault_dir().join(".mcp.json.4242.tmp"),
                p.backups().join(".archivio-2027-01-01.plancia.4242.tmp"),
            ];
            fs::create_dir_all(p.backups()).unwrap();
            l.iter().for_each(|f| fs::write(f, "x").unwrap());
            l
        };
        let list = p.program_dir().join(".archivi.json.4242.tmp");
        fs::write(&list, "x").unwrap();
        let (first, other) = (put(&p), put(&a));
        let gone = |l: &[PathBuf]| l.iter().all(|f| !f.exists());
        // Each only in its own folder: the other vault may be open and writing.
        let hold = take(&a).unwrap();
        assert!(hold.is_some() && gone(&other) && first.iter().all(|f| f.exists()));
        let hold = take(&p).unwrap();
        assert!(hold.is_some() && gone(&first) && list.exists());
        assert!(a.vault_file().exists() && p.registry().exists());
        // Taken: whoever comes second touches nothing.
        let first = put(&p);
        assert!(lock(&p.in_use(), Duration::ZERO).is_err() && take(&p).is_err());
        assert!(first.iter().all(|f| f.exists()));
        // The list's own goes with the next change of the list.
        change(&p, |_| Ok(())).unwrap();
        assert!(!list.exists() && first.iter().all(|f| f.exists()));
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
