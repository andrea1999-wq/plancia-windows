//! Registro in sola aggiunta: ogni riga contiene l'impronta della precedente e una firma con una chiave
//! che sta solo nell'archivio cifrato. Chi modifica il file non può rifare le firme.
use crate::{app::App, ssh::s, store, vault};
use hmac::{Hmac, Mac};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{io::Write, path::{Path, PathBuf}, sync::Mutex};

struct Inner { last: String, count: usize, key: Option<Vec<u8>>, mark: Option<(usize, String)>, fresh: bool, /** Righe che il disco non ha ancora accettato: restano qui e si riprova. */ waiting: Vec<String> }
impl Inner {
    /// Aggiunge al file le righe in attesa. Una scritta a metà si toglie, così il file resta leggibile.
    fn flush(&mut self, file: &Path) -> bool {
        if self.waiting.is_empty() { return true } let before = std::fs::metadata(file).map_or(0, |m| m.len());
        let r = store::open_private(file, true).and_then(|mut f| f.write_all(self.waiting.concat().as_bytes())).inspect_err(|_| { let _ = std::fs::OpenOptions::new().write(true).open(file).and_then(|f| f.set_len(before)); }); if r.is_ok() { self.waiting.clear() } r.is_ok()
    }
}
pub struct Audit { file: PathBuf, i: Mutex<Inner> }
fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
fn unhex(t: &str) -> Vec<u8> { (0..t.len() / 2).filter_map(|i| u8::from_str_radix(t.get(i * 2..i * 2 + 2)?, 16).ok()).collect() }
/// Stesso testo di JSON.stringify della versione Electron: le righe vecchie restano verificabili.
fn digest(r: &Map<String, Value>) -> String { hex(&Sha256::digest(serde_json::to_string(r).unwrap())) }
fn sign(key: &[u8], hash: &str) -> String { let mut m = Hmac::<Sha256>::new_from_slice(key).unwrap(); m.update(hash.as_bytes()); hex(&m.finalize().into_bytes()) }
fn zero() -> String { "0".repeat(64) }
fn read(f: &Path) -> Vec<Value> { std::fs::read_to_string(f).unwrap_or_default().split('\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_str(l).ok().filter(Value::is_object).unwrap_or_else(|| json!({ "at": "", "client": "", "host": "", "action": "riga illeggibile", "prev": "", "hash": "" }))).collect() }
impl Audit {
    pub fn new(dir: &Path) -> Self { let file = dir.join("registro-ai.jsonl"); let r = read(&file); Self { i: Mutex::new(Inner { last: r.last().map_or_else(zero, |x| s(x, "hash").into()), count: r.len(), key: None, mark: None, fresh: false, waiting: vec![] }), file } }
    /// Tutte le righe, comprese quelle non ancora su disco.
    pub fn rows(&self) -> Vec<Value> { let i = self.i.lock().unwrap(); self.all(&i) }
    fn all(&self, i: &Inner) -> Vec<Value> { let mut l = read(&self.file); l.extend(i.waiting.iter().filter_map(|x| serde_json::from_str(x).ok())); l }
    /// Righe non ancora scritte: più di zero vuol dire che il disco non le accetta.
    pub fn waiting(&self) -> usize { self.i.lock().unwrap().waiting.len() }
    pub fn retry(&self) -> bool { self.i.lock().unwrap().flush(&self.file) }
    /// I campi vuoti (null) non si scrivono.
    pub fn add(&self, row: Value) {
        let mut i = self.i.lock().unwrap(); let mut r = Map::new(); r.insert("at".into(), json!(vault::iso())); if let Value::Object(o) = row { r.extend(o.into_iter().filter(|(_, v)| !v.is_null())) } r.insert("prev".into(), json!(i.last));
        let hash = digest(&r); let mac = i.key.as_ref().map(|k| sign(k, &hash)); r.insert("hash".into(), json!(hash)); if let Some(m) = mac { r.insert("mac".into(), json!(m)); }
        i.waiting.push(serde_json::to_string(&r).unwrap() + "\n"); i.last = hash; i.count += 1; i.fresh = true; i.flush(&self.file);
    }
    /// Indice della prima riga alterata o mancante, -1 se il registro è integro.
    pub fn verify(&self) -> i64 {
        let i = self.i.lock().unwrap(); let rows = self.all(&i); let (mut prev, mut signed) = (zero(), false);
        for (n, r) in rows.iter().enumerate() {
            let mut b = r.as_object().unwrap().clone(); let hash = b.shift_remove("hash").and_then(|x| x.as_str().map(String::from)).unwrap_or_default(); let mac = b.shift_remove("mac").and_then(|x| x.as_str().map(String::from));
            let ok = s(r, "prev") == prev && digest(&b) == hash && match &mac { Some(m) => i.key.as_ref().is_none_or(|k| *m == sign(k, &hash)), None => !signed }; if !ok { return n as i64 } signed |= mac.is_some(); prev = hash
        }
        // Righe tolte in fondo: la catena resta valida, ma non arriva più al punto salvato nell'archivio.
        match &i.mark { Some((c, _)) if rows.len() < *c => rows.len() as i64, Some((c, l)) if *c > 0 && s(&rows[c - 1], "hash") != l => *c as i64 - 1, _ => -1 }
    }
    pub fn csv(&self) -> String {
        const COLS: [&str; 9] = ["at", "client", "host", "action", "risk", "command", "reason", "rollback", "outcome"];
        // Il prefisso ' evita che Excel esegua come formula un comando che comincia con = + - @
        let cell = |v: &str| format!("\"{}{}\"", if v.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" }, v.replace('"', "\"\""));
        let mut l = vec![COLS.join(";")]; l.extend(self.rows().iter().map(|r| COLS.map(|c| cell(s(r, c))).join(";"))); format!("\u{feff}{}", l.join("\r\n"))
    }
}
/// Tiene nell'archivio cifrato la chiave del registro e il punto a cui è arrivato.
pub fn seal(app: &App, force: bool) {
    if app.store.status() != "aperto" || !force && !app.audit.i.lock().unwrap().fresh || !app.audit.retry() { return } let pc = app.dir.join("pc-id"); if !pc.exists() { let _ = std::fs::write(&pc, uuid::Uuid::new_v4().to_string()); }
    let id = format!("sigillo:{}", std::fs::read_to_string(pc).unwrap_or_default().trim()); let old = app.store.get_as(&id, "sigillo");
    if let Some(o) = &old { let mut i = app.audit.i.lock().unwrap(); i.key = Some(unhex(s(o, "key"))); i.mark = Some((o["count"].as_u64().unwrap_or(0) as usize, s(o, "last").into())) }
    let (count, last) = { let mut i = app.audit.i.lock().unwrap(); i.fresh = false; (i.count, i.last.clone()) }; if let Some(o) = &old && (s(o, "last") == last || app.audit.verify() >= 0) { return }
    let key = match &old { Some(o) => s(o, "key").to_string(), None => match vault::hex::<32>() { Ok(k) => k, Err(_) => return } }; { let mut i = app.audit.i.lock().unwrap(); i.key = Some(unhex(&key)); i.mark = Some((count, last.clone())) }
    let _ = app.store.put(vec![json!({ "id": id, "type": "sigillo", "updatedAt": 0, "key": key, "count": count, "last": last })]);
}

#[cfg(test)]
mod tests { use super::*;
    /// Finché il disco non accetta righe si vedono lo stesso, la catena resta giusta e poi arrivano tutte.
    #[test] fn disco_che_non_scrive() {
        let d = std::env::temp_dir().join(format!("plancia-registro-{}", uuid::Uuid::new_v4())); std::fs::create_dir_all(&d).unwrap(); let a = Audit::new(&d); let f = d.join("registro-ai.jsonl"); a.add(json!({ "action": "uno" })); let old = std::fs::read(&f).unwrap();
        std::fs::rename(&f, d.join("via")).unwrap(); std::fs::create_dir(&f).unwrap(); a.add(json!({ "action": "due" })); a.add(json!({ "action": "tre" })); assert_eq!((a.waiting(), a.retry()), (2, false));
        std::fs::remove_dir(&f).unwrap(); std::fs::write(&f, old).unwrap(); assert_eq!(a.rows().len(), 3); assert_eq!(a.verify(), -1); assert!(a.retry()); assert_eq!((a.waiting(), a.verify(), read(&f).len()), (0, -1, 3)); assert_eq!(Audit::new(&d).verify(), -1); std::fs::remove_dir_all(d).unwrap()
    }
    #[test] fn catena() {
        let d = std::env::temp_dir().join(format!("plancia-registro-{}", std::process::id())); std::fs::create_dir_all(&d).unwrap(); let _ = std::fs::remove_file(d.join("registro-ai.jsonl")); let a = Audit::new(&d);
        a.add(json!({ "client": "x", "host": "h", "action": "uno", "command": "=1+1 \"è\"\n", "risk": null })); a.i.lock().unwrap().key = Some(vec![7; 32]); a.add(json!({ "client": "x", "host": "h", "action": "due" })); assert_eq!(a.verify(), -1); assert!(a.csv().contains("\"'=1+1 \"\"è\"\"\n\""));
        // Riga scritta dalla versione Electron.
        assert_eq!(digest(json!({ "at": "2026-01-01T00:00:00.000Z", "client": "é", "prev": "0" }).as_object().unwrap()), hex(&Sha256::digest("{\"at\":\"2026-01-01T00:00:00.000Z\",\"client\":\"é\",\"prev\":\"0\"}")));
        let t = std::fs::read_to_string(&a.file).unwrap(); std::fs::write(&a.file, t.replace("due", "tre")).unwrap(); assert_eq!(a.verify(), 1); std::fs::write(&a.file, t.lines().next().unwrap().to_string() + "\n").unwrap(); a.i.lock().unwrap().mark = Some((2, "x".into())); assert_eq!(a.verify(), 1); std::fs::remove_dir_all(d).unwrap()
    }
}
