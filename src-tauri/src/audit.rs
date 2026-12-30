//! Registro in sola aggiunta: ogni riga contiene l'impronta della precedente e una firma con una chiave che sta solo nell'archivio cifrato.
//! Lì stanno anche il punto a cui è arrivato il registro e da quale riga in poi la firma è obbligatoria: senza la password non si possono cambiare, togliere o aggiungere righe senza che si veda.
//! Limite: se sparisce il sigillo (file `pc-id` cancellato o cambiato) le righe di prima non si possono più garantire. Non si fa finta di niente: lo dicono un avviso, una riga nel registro e la finestra del registro.
use crate::{app::App, drive, ssh::s, store, tr, vault};
use hmac::{Hmac, Mac};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{io::Write, path::{Path, PathBuf}, sync::Mutex};

struct Inner { last: String, count: usize, key: Option<Vec<u8>>, mark: Option<(usize, String)>, /** Da questa riga in poi la firma è obbligatoria. */ from: Option<usize>, /** Il file non arrivava al punto salvato: quel punto non si sposta più, o la riga dopo farebbe sembrare tutto in ordine. */ cut: bool, /** Quante righe all'inizio nessuno può garantire: il loro sigillo è sparito. */ lost: usize, /** Righe nate prima di avere la chiave (archivio ancora bloccato): aspettano la firma. */ early: Vec<Map<String, Value>>, fresh: bool, /** Righe che il disco non ha ancora accettato: restano qui e si riprova. */ waiting: Vec<String> }
impl Inner {
    /// Aggiunge al file le righe in attesa. Una scritta a metà si toglie, così il file resta leggibile.
    fn flush(&mut self, file: &Path) -> bool {
        if self.waiting.is_empty() { return true } let before = std::fs::metadata(file).map_or(0, |m| m.len());
        let r = store::open_private(file, true).and_then(|mut f| f.write_all(self.waiting.concat().as_bytes())).inspect_err(|_| { let _ = std::fs::OpenOptions::new().write(true).open(file).and_then(|f| f.set_len(before)); }); if r.is_ok() { self.waiting.clear() } r.is_ok()
    }
    /// Firma la riga e la mette in catena. L'impronta copre anche la firma: toglierla rompe la catena.
    fn push(&mut self, mut r: Map<String, Value>, file: &Path) {
        let Some(key) = &self.key else { self.early.push(r); self.fresh = true; return }; r.insert("v".into(), json!(2)); r.insert("prev".into(), json!(self.last)); let mac = sign(key, &digest(&r)); r.insert("mac".into(), json!(mac)); let hash = digest(&r); r.insert("hash".into(), json!(hash));
        self.waiting.push(serde_json::to_string(&r).unwrap() + "\n"); self.last = hash; self.count += 1; if !self.cut { self.mark = Some((self.count, self.last.clone())) } self.fresh = true; self.flush(file);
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
    pub fn new(dir: &Path) -> Self { let file = dir.join("registro-ai.jsonl"); let r = read(&file); Self { i: Mutex::new(Inner { last: r.last().map_or_else(zero, |x| s(x, "hash").into()), count: r.len(), key: None, mark: None, from: None, cut: false, lost: 0, early: vec![], fresh: false, waiting: vec![] }), file } }
    /// Tutte le righe, comprese quelle non ancora su disco.
    pub fn rows(&self) -> Vec<Value> { let i = self.i.lock().unwrap(); let mut l = self.all(&i); l.extend(i.early.iter().cloned().map(Value::Object)); l }
    fn all(&self, i: &Inner) -> Vec<Value> { let mut l = read(&self.file); l.extend(i.waiting.iter().filter_map(|x| serde_json::from_str(x).ok())); l }
    pub fn lost(&self) -> usize { self.i.lock().unwrap().lost }
    /// Righe non ancora scritte: più di zero vuol dire che il disco non le accetta.
    pub fn waiting(&self) -> usize { self.i.lock().unwrap().waiting.len() }
    pub fn retry(&self) -> bool { self.i.lock().unwrap().flush(&self.file) }
    /// I campi vuoti (null) non si scrivono.
    pub fn add(&self, row: Value) {
        let mut r = Map::new(); r.insert("at".into(), json!(vault::iso())); if let Value::Object(o) = row { r.extend(o.into_iter().filter(|(_, v)| !v.is_null())) } self.i.lock().unwrap().push(r, &self.file);
    }
    /// La chiave è arrivata: da adesso le righe si firmano, comprese quelle in attesa.
    fn adopt(&self, key: Vec<u8>, mark: (usize, String), from: usize, lost: usize) {
        let mut i = self.i.lock().unwrap(); if i.key.as_ref() == Some(&key) { return } let rows = self.all(&i); i.cut = mark.0 > rows.len() || mark.0 > 0 && s(&rows[mark.0 - 1], "hash") != mark.1; i.key = Some(key); i.mark = Some(mark); i.from = Some(from); i.lost = lost; for r in std::mem::take(&mut i.early) { i.push(r, &self.file) }
    }
    /// Indice della prima riga alterata o mancante, -1 se il registro è integro.
    pub fn verify(&self) -> i64 {
        let i = self.i.lock().unwrap(); let rows = self.all(&i); let (mut prev, mut signed) = (zero(), false);
        for (n, r) in rows.iter().enumerate() {
            let mut b = r.as_object().unwrap().clone(); let take = |b: &mut Map<String, Value>, k: &str| b.shift_remove(k).and_then(|x| x.as_str().map(String::from)); let hash = take(&mut b, "hash").unwrap_or_default();
            // Fino alla 0.7.2 l'impronta non copriva la firma: quelle righe si controllano come allora.
            let whole = (b.get("v") == Some(&json!(2))).then(|| digest(&b)); let mac = take(&mut b, "mac"); let bare = digest(&b); let ok = s(r, "prev") == prev && *whole.as_ref().unwrap_or(&bare) == hash
                && match &mac { Some(m) => n < i.lost || i.key.as_ref().is_none_or(|k| *m == sign(k, &bare)), None => whole.is_none() && if n < i.lost { true } else { !signed && i.from.is_none_or(|f| n < f) } }; if !ok { return n as i64 } signed |= mac.is_some() && n >= i.lost; prev = hash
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
/// Il nome di questo PC.
fn host() -> String { let n = drive::pc(); if !n.is_empty() { return n } std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().into() }
/// Da quale riga il registro è firmato, per i sigilli che ancora non lo dicono.
fn first_signed(l: &[Value]) -> usize { l.iter().position(|r| r["mac"].is_string()).unwrap_or(l.len()) }
/// Tiene nell'archivio cifrato la chiave del registro, il punto a cui è arrivato e da dove la firma è obbligatoria.
pub fn seal(app: &App, force: bool) {
    if app.store.status() != "aperto" || !force && !app.audit.i.lock().unwrap().fresh || !app.audit.retry() { return } let (pc, host) = (app.dir.join("pc-id"), host()); if !pc.exists() { let _ = std::fs::write(&pc, uuid::Uuid::new_v4().to_string()); }
    let id = format!("sigillo:{}", std::fs::read_to_string(pc).unwrap_or_default().trim()); let old = app.store.get_as(&id, "sigillo"); let num = |o: &Value, k: &str| o[k].as_u64().map(|n| n as usize);
    let (key, from, lost) = match &old {
        Some(o) => { let from = num(o, "from").unwrap_or_else(|| first_signed(&app.audit.rows())); app.audit.adopt(unhex(s(o, "key")), (num(o, "count").unwrap_or(0), s(o, "last").into()), from, num(o, "lost").unwrap_or(0)); (s(o, "key").to_string(), from, num(o, "lost").unwrap_or(0)) }
        None => {
            // Un registro già pieno senza il suo sigillo, o un sigillo di questo stesso PC sotto un altro nome: qualcuno ha toccato i file, o sono stati persi.
            let Ok(key) = vault::hex::<32>() else { return }; let (count, last) = { let i = app.audit.i.lock().unwrap(); (i.count, i.last.clone()) }; let gone = count > 0 || !host.is_empty() && app.store.items("sigillo").iter().any(|x| s(x, "pc") == host); app.audit.i.lock().unwrap().key = None;
            if gone { app.audit.add(json!({ "client": "Plancia", "host": "", "action": "sigillo del registro mancante", "outcome": format!("{count} righe non verificabili") })); app.send("main", "notice", json!({ "bad": true, "message": tr!("Il sigillo del registro AI non c'è più: le righe di prima ({0}) non si possono verificare. Se non hai spostato o ripristinato tu i dati di Plancia, qualcuno può averle cambiate", count) })) }
            app.audit.adopt(unhex(&key), (count, last), count, count); (key, count, count)
        }
    };
    let (count, last) = { let mut i = app.audit.i.lock().unwrap(); i.fresh = false; (i.count, i.last.clone()) }; if let Some(o) = &old && (s(o, "last") == last && o["from"].is_number() && s(o, "pc") == host || app.audit.verify() >= 0) { return }
    let _ = app.store.put(vec![json!({ "id": id, "type": "sigillo", "updatedAt": 0, "key": key, "count": count, "last": last, "from": from, "lost": lost, "pc": host })]);
}

#[cfg(test)]
mod tests { use super::*;
    /// Finché il disco non accetta righe si vedono lo stesso, la catena resta giusta e poi arrivano tutte.
    #[test] fn disco_che_non_scrive() {
        let d = std::env::temp_dir().join(format!("plancia-registro-{}", uuid::Uuid::new_v4())); std::fs::create_dir_all(&d).unwrap(); let a = Audit::new(&d); a.adopt(vec![7; 32], (0, zero()), 0, 0); let f = d.join("registro-ai.jsonl"); a.add(json!({ "action": "uno" })); let old = std::fs::read(&f).unwrap();
        std::fs::rename(&f, d.join("via")).unwrap(); std::fs::create_dir(&f).unwrap(); a.add(json!({ "action": "due" })); a.add(json!({ "action": "tre" })); assert_eq!((a.waiting(), a.retry()), (2, false));
        std::fs::remove_dir(&f).unwrap(); std::fs::write(&f, old).unwrap(); assert_eq!(a.rows().len(), 3); assert_eq!(a.verify(), -1); assert!(a.retry()); assert_eq!((a.waiting(), a.verify(), read(&f).len()), (0, -1, 3)); assert_eq!(Audit::new(&d).verify(), -1); std::fs::remove_dir_all(d).unwrap()
    }
    fn dir() -> PathBuf { let d = std::env::temp_dir().join(format!("plancia-registro-{}", uuid::Uuid::new_v4())); std::fs::create_dir_all(&d).unwrap(); d }
    fn put(f: &Path, l: &[Map<String, Value>]) { std::fs::write(f, l.iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect::<String>()).unwrap() }
    /// Rifà la catena senza conoscere la chiave, come farebbe chi vuole falsificare il file. `v2`: con il formato nuovo.
    fn forge(f: &Path, v2: bool, change: impl Fn(usize, &mut Map<String, Value>)) { let mut prev = zero(); let l: Vec<_> = read(f).into_iter().enumerate().map(|(n, r)| { let mut r = r.as_object().unwrap().clone(); for k in ["hash", "mac", "v"] { r.shift_remove(k); } if v2 { r.insert("v".into(), json!(2)); } r.insert("prev".into(), json!(prev)); change(n, &mut r); prev = digest(&r); r.insert("hash".into(), json!(prev)); r }).collect(); put(f, &l) }
    #[test] fn senza_chiave_non_si_falsifica() {
        let d = dir(); let a = Audit::new(&d); a.adopt(vec![7; 32], (0, zero()), 0, 0); for x in ["uno", "due", "tre"] { a.add(json!({ "action": x })) } assert_eq!(a.verify(), -1); let good = std::fs::read(&a.file).unwrap();
        // Alla riapertura: chiave, punto e inizio delle firme arrivano dall'archivio. Il punto può essere indietro di qualche riga.
        let again = |count: usize| { let b = Audit::new(&d); b.adopt(vec![7; 32], (count, if count == 0 { zero() } else { s(&serde_json::from_slice::<Value>(good.split(|b| *b == b'\n').nth(count - 1).unwrap()).unwrap(), "hash").into() }), 0, 0); b.verify() };
        assert_eq!((again(3), again(1), again(0)), (-1, -1, -1));
        for v2 in [false, true] { for count in [3, 1, 0] { forge(&a.file, v2, |n, r| if n == 2 { r.insert("action".into(), json!("altro")); }); assert!(again(count) >= 0, "{v2} {count}"); std::fs::write(&a.file, &good).unwrap() } }
        // Solo la firma tolta, o l'ultima riga tolta.
        let mut l: Vec<_> = read(&a.file).into_iter().map(|r| r.as_object().unwrap().clone()).collect(); l[2].shift_remove("mac"); put(&a.file, &l); assert_eq!(again(0), 2); l.pop(); put(&a.file, &l); assert_eq!((again(3), a.verify()), (2, 2));
        // Anche dopo altre righe, o con il file sparito, il taglio si deve continuare a vedere.
        let last = s(&serde_json::from_slice::<Value>(good.split(|b| *b == b'\n').nth(2).unwrap()).unwrap(), "hash").to_string(); for gone in [false, true] { if gone { std::fs::remove_file(&a.file).unwrap() } let b = Audit::new(&d); b.adopt(vec![7; 32], (3, last.clone()), 0, 0); for x in ["q", "r", "t", "u"] { b.add(json!({ "action": x })); assert!(b.verify() >= 0, "{gone} {x}") } } std::fs::remove_dir_all(d).unwrap()
    }
    /// Un registro scritto dalla 0.7.2: righe senza firma, poi firmate alla vecchia maniera, poi nuove.
    #[test] fn righe_di_prima() {
        let d = dir(); let f = d.join("registro-ai.jsonl"); let k = [7u8; 32]; let mut prev = zero(); let mut l = vec![]; for (n, x) in ["uno", "due", "tre"].iter().enumerate() { let mut r = Map::new(); r.insert("action".into(), json!(x)); r.insert("prev".into(), json!(prev)); prev = digest(&r); r.insert("hash".into(), json!(prev)); if n > 0 { r.insert("mac".into(), json!(sign(&k, &prev))); } l.push(r) } put(&f, &l);
        assert_eq!(first_signed(&read(&f)), 1); let open = |lost: usize, key: Vec<u8>| { let a = Audit::new(&d); a.adopt(key, (3, prev.clone()), if lost > 0 { lost } else { 1 }, lost); a }; let a = open(0, k.to_vec()); assert_eq!(a.verify(), -1); a.add(json!({ "action": "nuova" })); assert_eq!(a.verify(), -1);
        // Le firme vecchie non erano nella catena: toglierle ora si vede lo stesso.
        for r in &mut l { r.shift_remove("mac"); } put(&f, &l); assert_eq!(open(0, k.to_vec()).verify(), 1);
        // Sigillo perso: le tre righe non sono garantite, ma quelle dopo sì.
        let b = open(3, vec![9; 32]); b.add(json!({ "action": "dopo" })); assert_eq!((b.verify(), b.lost()), (-1, 3)); forge(&f, false, |_, _| ()); assert_eq!(open(3, vec![9; 32]).verify(), 3); std::fs::remove_dir_all(d).unwrap()
    }
    #[test] fn catena() {
        let d = std::env::temp_dir().join(format!("plancia-registro-{}", std::process::id())); std::fs::create_dir_all(&d).unwrap(); let _ = std::fs::remove_file(d.join("registro-ai.jsonl")); let a = Audit::new(&d);
        // Prima della chiave la riga si vede ma non è ancora su disco: arriva firmata.
        a.add(json!({ "client": "x", "host": "h", "action": "uno", "command": "=1+1 \"è\"\n", "risk": null })); assert_eq!((a.rows().len(), read(&a.file).len()), (1, 0)); a.adopt(vec![7; 32], (0, zero()), 0, 0); assert!(read(&a.file)[0]["mac"].is_string()); a.add(json!({ "client": "x", "host": "h", "action": "due" })); assert_eq!(a.verify(), -1); assert!(a.csv().contains("\"'=1+1 \"\"è\"\"\n\""));
        // Riga scritta dalla versione Electron.
        assert_eq!(digest(json!({ "at": "2026-01-01T00:00:00.000Z", "client": "é", "prev": "0" }).as_object().unwrap()), hex(&Sha256::digest("{\"at\":\"2026-01-01T00:00:00.000Z\",\"client\":\"é\",\"prev\":\"0\"}")));
        let t = std::fs::read_to_string(&a.file).unwrap(); std::fs::write(&a.file, t.replace("due", "tre")).unwrap(); assert_eq!(a.verify(), 1); std::fs::write(&a.file, t.lines().next().unwrap().to_string() + "\n").unwrap(); a.i.lock().unwrap().mark = Some((2, "x".into())); assert_eq!(a.verify(), 1); std::fs::remove_dir_all(d).unwrap()
    }
}
