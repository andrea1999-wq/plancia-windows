//! Copia locale sempre utilizzabile + file condiviso (kDrive) unito elemento per elemento.
use crate::{tr, vault::{self, Fail, Unlocked, alive, at, id}};
use serde_json::{Value, json};
use std::{fs, io::Write, path::{Path, PathBuf}, sync::Mutex, time::UNIX_EPOCH};
use zeroize::Zeroizing;

struct Open { u: Unlocked, password: Zeroizing<String> }
#[derive(Default)]
struct Inner { doc: Vec<Value>, open: Option<Open>, sync_file: String, seen: String, synced: Option<Vec<Value>>, sync: Value }
pub struct Store { pub file: PathBuf, backups: PathBuf, i: Mutex<Inner> }

/// File leggibile solo dall'utente.
pub fn open_private(f: &Path, append: bool) -> std::io::Result<fs::File> {
    let mut o = fs::OpenOptions::new(); o.create(true); if append { o.append(true); } else { o.write(true).truncate(true); }
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); } o.open(f)
}
pub fn write_private(f: &Path, b: &[u8]) -> std::io::Result<()> { open_private(f, false)?.write_all(b) }
pub fn write_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    let tmp = file.with_file_name(format!(".{}.{}.tmp", file.file_name().unwrap().to_string_lossy(), std::process::id()));
    let mut f = open_private(&tmp, false)?; f.write_all(text.as_bytes())?; f.sync_all()?; drop(f); fs::rename(&tmp, file)
}
/// Giorno UTC "AAAA-MM-GG" (calendario civile, algoritmo di Hinnant).
pub fn day(ms: i64) -> String {
    let z = ms.div_euclid(86_400_000) + 719468; let era = z.div_euclid(146097); let doe = z.rem_euclid(146097); let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); let mp = (5 * doy + 2) / 153; let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}
fn stamp(f: &str) -> String { fs::metadata(f).ok().and_then(|m| Some(format!("{}:{}", m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos(), m.len()))).unwrap_or_default() }
fn good(pw: &str) -> Result<(), Fail> { if pw.chars().count() < 10 { Err(Fail::Other(tr!("Usa almeno 10 caratteri"))) } else if vault::weak(pw) { Err(Fail::Other(tr!("Troppo facile da indovinare: usa una frase o più parole"))) } else { Ok(()) } }
fn io(e: std::io::Error) -> Fail { Fail::Other(e.to_string()) }

impl Inner {
    fn unlocked(&self) -> Result<&Open, Fail> { self.open.as_ref().ok_or_else(|| Fail::Other(tr!("Archivio bloccato"))) }
    fn save(&self, s: &Store) -> Result<(), Fail> {
        let text = vault::seal(&self.doc, &self.unlocked()?.u);
        // Una copia al giorno, ultime 14: si può sempre tornare indietro.
        let copy = s.backups.join(format!("archivio-{}.plancia", day(vault::now())));
        if s.file.exists() && !copy.exists() {
            fs::copy(&s.file, &copy).map_err(io)?;
            let mut l: Vec<_> = fs::read_dir(&s.backups).map_err(io)?.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with("archivio-") && n.as_bytes().get(9).is_some_and(u8::is_ascii_digit) })).collect();
            l.sort(); for f in l.iter().rev().skip(14) { let _ = fs::remove_file(f); }
        }
        write_atomic(&s.file, &text).map_err(io)
    }
    fn shared(&self, f: &Path) -> Result<Vec<Value>, Fail> {
        let e = vault::parse(&fs::read_to_string(f).map_err(io)?)?; let o = self.unlocked()?;
        // Creato da un altro dispositivo con un altro "sale": la password è la stessa, la chiave no.
        if e.kdf == o.u.kdf { vault::unseal(&e, &o.u) } else { vault::unseal(&e, &vault::derive(&o.password, &e.kdf)?) }
    }
    /// Dopo un cambio di password anche le copie di prima passano a quella nuova: chi conosceva la vecchia non deve poterle aprire. Quelle che non si aprono non si toccano.
    fn rekey(&self, s: &Store, was: &Open) {
        let Ok(new) = self.unlocked() else { return };
        for f in fs::read_dir(&s.backups).into_iter().flatten().flatten().map(|e| e.path()).chain([s.file.with_file_name("archivio.prima-dell-aggiornamento.plancia")]).filter(|p| p.extension().is_some_and(|x| x == "plancia")) {
            let doc = || -> Result<Vec<Value>, Fail> { let e = vault::parse(&fs::read_to_string(&f).map_err(io)?)?; if e.kdf == was.u.kdf { vault::unseal(&e, &was.u) } else { vault::unseal(&e, &vault::derive(&was.password, &e.kdf)?) } };
            if let Ok(d) = doc() { let _ = write_atomic(&f, &vault::seal(&d, &new.u)); }
        }
    }
    fn write_sync(&mut self) -> Result<(), Fail> {
        if self.sync_file.is_empty() { return Ok(()) }
        write_atomic(Path::new(&self.sync_file), &vault::seal(&self.doc, &self.unlocked()?.u)).map_err(io)?; self.seen = stamp(&self.sync_file); Ok(())
    }
    /// Restituisce true se i dati locali sono cambiati.
    fn do_sync(&mut self, s: &Store) -> Result<bool, Fail> {
        let f = PathBuf::from(&self.sync_file); let dir = f.parent().unwrap_or(Path::new("")).to_path_buf();
        if !dir.is_dir() { return Err(Fail::Other(tr!("Cartella di sincronizzazione non trovata"))) }
        let (name, stem, ext) = (f.file_name().unwrap_or_default().to_string_lossy().into_owned(), f.file_stem().unwrap_or_default().to_string_lossy().into_owned(), format!(".{}", f.extension().unwrap_or_default().to_string_lossy()));
        let now = stamp(&self.sync_file);
        let conflicts: Vec<PathBuf> = fs::read_dir(&dir).map_err(io)?.flatten().filter(|e| { let n = e.file_name().to_string_lossy().into_owned(); n != name && n.starts_with(&stem) && n.ends_with(&ext) && { let t = n[stem.len()..].to_lowercase(); ["conflict", "conflitto", "konflikt"].iter().any(|x| t.contains(x)) } }).map(|e| e.path()).collect();
        if !now.is_empty() && now == self.seen && conflicts.is_empty() && self.synced.as_ref() == Some(&self.doc) { return Ok(false) }
        let shared = if now.is_empty() { vec![] } else { self.shared(&f)? };
        // Una copia che non si apre non è nostra: non si tocca.
        let extra: Vec<(PathBuf, Vec<Value>)> = conflicts.into_iter().filter_map(|c| { let d = self.shared(&c).ok()?; Some((c, d)) }).collect();
        let mut all = vec![&self.doc, &shared]; all.extend(extra.iter().map(|x| &x.1)); let merged = vault::merge(&all);
        let changed = !vault::same(&merged, &self.doc); self.doc = merged; if changed { self.save(s)? }
        if now.is_empty() || !vault::same(&self.doc, &shared) { self.write_sync()? } else { self.seen = now }
        // Le copie in conflitto già unite si spostano nel backup locale, non si perdono.
        for (c, _) in extra { fs::copy(&c, s.backups.join(format!("conflitto-{}-{}", vault::now(), c.file_name().unwrap().to_string_lossy()))).map_err(io)?; fs::remove_file(&c).map_err(io)? }
        self.synced = Some(self.doc.clone()); Ok(changed)
    }
}

impl Store {
    pub fn new(dir: &Path) -> std::io::Result<Self> { let backups = dir.join("backup"); fs::create_dir_all(&backups)?; Ok(Self { file: dir.join("archivio.plancia"), backups, i: Mutex::new(Inner { sync: json!({ "state": "off" }), ..Default::default() }) }) }
    fn l(&self) -> std::sync::MutexGuard<'_, Inner> { self.i.lock().unwrap() }
    pub fn status(&self) -> &'static str { if self.l().open.is_some() { "aperto" } else if self.file.exists() { "bloccato" } else { "nuovo" } }
    pub fn sync_state(&self) -> Value { self.l().sync.clone() }
    pub fn set_sync_file(&self, f: &str) { let mut i = self.l(); i.sync_file = f.into(); i.seen.clear(); i.synced = None }

    fn open(&self, password: &str, u: Unlocked, doc: Vec<Value>) { let mut i = self.l(); i.open = Some(Open { u, password: Zeroizing::new(password.into()) }); i.doc = doc; i.seen.clear(); i.synced = None }
    fn fresh(&self) -> Result<(), Fail> { if self.status() == "nuovo" { Ok(()) } else { Err(Fail::Other(tr!("Esiste già un archivio su questo PC"))) } }
    pub fn create(&self, pw: &str) -> Result<(), Fail> {
        self.fresh()?; good(pw)?;
        self.open(pw, vault::derive(pw, &vault::new_kdf())?, vec![]); self.l().save(self)
    }
    /// Primo avvio su un altro PC: parte dal file già presente su kDrive.
    pub fn adopt(&self, file: &Path, pw: &str) -> Result<(), Fail> { self.fresh()?; self.load(file, pw)?; self.l().save(self) }
    pub fn unlock(&self, pw: &str) -> Result<(), Fail> { self.load(&self.file, pw) }
    fn load(&self, f: &Path, pw: &str) -> Result<(), Fail> { let e = vault::parse(&fs::read_to_string(f).map_err(io)?)?; let u = vault::derive(pw, &e.kdf)?; let d = vault::unseal(&e, &u)?; self.open(pw, u, d); Ok(()) }
    pub fn lock(&self) { let mut i = self.l(); i.open = None; i.doc.iter_mut().for_each(vault::wipe); i.doc.clear(); if let Some(mut l) = i.synced.take() { l.iter_mut().for_each(vault::wipe) } }
    pub fn change_password(&self, old: &str, new: &str) -> Result<(), Fail> {
        if self.l().open.as_ref().is_none_or(|o| *o.password != old) { return Err(Fail::Password) }
        good(new)?;
        self.sync(); let u = vault::derive(new, &vault::new_kdf())?; let mut i = self.l(); let was = i.open.replace(Open { u, password: Zeroizing::new(new.into()) });
        let r = i.save(self).and_then(|()| i.write_sync()); if r.is_err() { i.open = was; i.save(self)? } else if let Some(w) = &was { i.rekey(self, w) } r
    }

    pub fn items(&self, kind: &str) -> Vec<Value> { self.l().doc.iter().filter(|i| i["type"] == kind && alive(i)).cloned().collect() }
    pub fn get(&self, key: &str) -> Option<Value> { self.l().doc.iter().find(|i| id(i) == key && alive(i)).cloned() }
    pub fn get_as(&self, key: &str, kind: &str) -> Option<Value> { self.get(key).filter(|i| i["type"] == kind) }
    pub fn put(&self, items: Vec<Value>) -> Result<(), Fail> {
        let mut i = self.l(); i.unlocked()?; let before = i.doc.clone();
        for mut it in items { let old = i.doc.iter().position(|x| id(x) == id(&it)).map(|p| i.doc.remove(p)); it["updatedAt"] = json!(vault::now().max(old.map_or(0, |o| at(&o) + 1))); i.doc.push(it) }
        i.save(self).inspect_err(|_| i.doc = before)
    }
    pub fn remove(&self, key: &str) -> Result<(), Fail> {
        let mut i = self.l(); i.unlocked()?; let before = i.doc.clone();
        if let Some(p) = i.doc.iter().position(|x| id(x) == key && alive(x)) { let t = vault::tombstone(&i.doc[p]); i.doc.remove(p); i.doc.push(t); return i.save(self).inspect_err(|_| i.doc = before) } Ok(())
    }
    /// true se l'interfaccia va aggiornata.
    pub fn sync(&self) -> bool {
        let mut i = self.l(); if i.open.is_none() { return false }
        let (changed, state) = if i.sync_file.is_empty() { (false, json!({ "state": "off" })) } else { match i.do_sync(self) {
            Ok(c) => (c, json!({ "state": "ok" })), Err(Fail::Password) => (false, json!({ "state": "password", "message": tr!("Il file su kDrive usa una password principale diversa") })), Err(Fail::Other(m)) => (false, json!({ "state": "errore", "message": m })) } };
        let new = i.sync != state; i.sync = state; changed || new
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("plancia-rs-{n}-{}", uuid::Uuid::new_v4())); fs::create_dir_all(&d).unwrap(); d }
    #[test]
    fn giorno() { assert_eq!(day(0), "1970-01-01"); assert_eq!(day(1_798_000_000_000), "2026-12-23"); assert_eq!(day(1_709_164_800_000), "2024-02-29") }
    #[test]
    fn due_pc_e_conflitto() {
        let (d, a, b) = (dir("k"), Store::new(&dir("a")).unwrap(), Store::new(&dir("b")).unwrap()); let f = d.join("archivio.plancia"); let fs_ = f.to_string_lossy().into_owned();
        a.create("password-di-prova").unwrap(); a.set_sync_file(&fs_); a.put(vec![json!({ "id": "1", "type": "session", "name": "uno", "nuovo": { "campo": 1 } })]).unwrap(); a.sync(); assert_eq!(a.sync_state()["state"], "ok");
        b.adopt(&f, "password-di-prova").unwrap(); b.set_sync_file(&fs_); assert_eq!(b.get("1").unwrap()["nuovo"]["campo"], 1);
        b.remove("1").unwrap(); b.put(vec![json!({ "id": "2", "type": "session" })]).unwrap(); b.sync(); assert!(a.sync()); assert!(a.get("1").is_none() && a.get("2").is_some());
        fs::copy(&f, d.join("archivio (conflitto PC).plancia")).unwrap(); a.sync(); assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        assert_eq!(b.unlock("sbagliata-sbagliata"), Err(Fail::Password)); a.change_password("password-di-prova", "un'altra password").unwrap(); b.sync(); assert_eq!(b.sync_state()["state"], "password");
        a.lock(); assert_eq!(a.status(), "bloccato"); assert!(a.items("session").is_empty()); a.unlock("un'altra password").unwrap(); assert_eq!(a.items("session").len(), 1)
    }
    #[test]
    fn password_nuova_anche_per_le_copie() {
        let d = dir("copie"); let a = Store::new(&d).unwrap(); for p in ["corta", "1234567890", "aaaaaaaaaaaa", "Password2026!", "abcdefghijkl", "qwertyuiop12"] { assert!(a.create(p).is_err(), "{p}") } a.create("cavallo blu tranquillo").unwrap();
        a.put(vec![json!({ "id": "1", "type": "session", "name": "uno" })]).unwrap(); let copy = d.join("backup/archivio-2026-01-01.plancia"); fs::copy(&a.file, &copy).unwrap(); let odd = d.join("backup/conflitto-rotto.plancia"); fs::write(&odd, "x").unwrap();
        a.change_password("cavallo blu tranquillo", "tavolo verde rumoroso").unwrap(); let e = vault::parse(&fs::read_to_string(&copy).unwrap()).unwrap();
        assert!(vault::unseal(&e, &vault::derive("cavallo blu tranquillo", &e.kdf).unwrap()).is_err()); assert_eq!(vault::unseal(&e, &vault::derive("tavolo verde rumoroso", &e.kdf).unwrap()).unwrap()[0]["name"], "uno"); assert_eq!(fs::read_to_string(odd).unwrap(), "x"); fs::remove_dir_all(d).unwrap()
    }
    /// Archivi scritti dalla versione Electron: li crea test/scambio.mjs, che poi rilegge quello scritto qui.
    #[test]
    fn scambio_con_electron() {
        let Ok(d) = std::env::var("PLANCIA_SCAMBIO") else { return }; let d = PathBuf::from(d);
        let e = vault::parse(&fs::read_to_string(d.join("da-electron.plancia")).unwrap()).unwrap(); let u = vault::derive("Pässword è ﬁnta", &e.kdf).unwrap(); let items = vault::unseal(&e, &u).unwrap();
        assert_eq!(items[0]["name"], "Città 日本 \"x\""); fs::write(d.join("da-rust.plancia"), vault::seal(&items, &u)).unwrap()
    }
}
