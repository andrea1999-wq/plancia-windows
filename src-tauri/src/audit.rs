//! Append-only log: each line contains the fingerprint of the previous one and a signature made with a key that is only
//! in the encrypted vault.
//! The vault also holds the point the log has reached and the line from which the signature is mandatory: without the
//! password, lines can't be changed, removed or added without it showing.
//! Limit: if the seal is gone (the `pc-id` file deleted or changed) the earlier lines can no longer be guaranteed. This
//! isn't passed over in silence: a notice, a line in the log and the log's window all say it.
use crate::{app::App, drive, places::Places, ssh::s, store, tr, vault, vaults};
use hmac::{Hmac, Mac};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

struct Inner {
    last: String,
    count: usize,
    key: Option<Vec<u8>>,
    mark: Option<(usize, String)>,
    /** From this line on the signature is mandatory. */
    from: Option<usize>,
    /**
     * The file didn't reach the saved point: that point doesn't move any more, or the next line would make everything
     * look in order.
     */
    cut: bool,
    /** How many lines at the beginning nobody can guarantee: their seal is gone. */
    lost: usize,
    /** Lines created before having the key (vault still locked): they wait for the signature. */
    early: Vec<Map<String, Value>>,
    fresh: bool,
    /** Lines the disk hasn't accepted yet: they stay here and it is tried again. */
    waiting: Vec<String>,
}
impl Inner {
    /// Adds the waiting lines to the file. A half-written one is removed, so the file stays readable.
    fn flush(&mut self, file: &Path) -> bool {
        if self.waiting.is_empty() {
            return true;
        }
        let before = std::fs::metadata(file).map_or(0, |m| m.len());
        let r = store::open_private(file, true)
            .and_then(|mut f| f.write_all(self.waiting.concat().as_bytes()))
            .inspect_err(|_| {
                let _ = std::fs::OpenOptions::new().write(true).open(file).and_then(|f| f.set_len(before));
            });
        if r.is_ok() {
            self.waiting.clear()
        }
        r.is_ok()
    }
    /// Signs the line and puts it in the chain. The fingerprint covers the signature too: removing it breaks the chain.
    fn push(&mut self, mut r: Map<String, Value>, file: &Path) {
        let Some(key) = &self.key else {
            self.early.push(r);
            self.fresh = true;
            return;
        };
        r.insert("v".into(), json!(2));
        r.insert("prev".into(), json!(self.last));
        let mac = sign(key, &digest(&r));
        r.insert("mac".into(), json!(mac));
        let hash = digest(&r);
        r.insert("hash".into(), json!(hash));
        self.waiting.push(serde_json::to_string(&r).unwrap() + "\n");
        self.last = hash;
        self.count += 1;
        if !self.cut {
            self.mark = Some((self.count, self.last.clone()))
        }
        self.fresh = true;
        self.flush(file);
    }
}
pub struct Audit {
    file: PathBuf,
    i: Mutex<Inner>,
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(t: &str) -> Vec<u8> {
    (0..t.len() / 2).filter_map(|i| u8::from_str_radix(t.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}
/// The same text as the Electron version's JSON.stringify: old lines can still be checked.
fn digest(r: &Map<String, Value>) -> String {
    hex(&Sha256::digest(serde_json::to_string(r).unwrap()))
}
fn sign(key: &[u8], hash: &str) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(key).unwrap();
    m.update(hash.as_bytes());
    hex(&m.finalize().into_bytes())
}
fn zero() -> String {
    "0".repeat(64)
}
fn read(f: &Path) -> Vec<Value> {
    std::fs::read_to_string(f)
        .unwrap_or_default()
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| {
            serde_json::from_str(l).ok().filter(Value::is_object).unwrap_or_else(
                || json!({ "at": "", "client": "", "host": "", "action": "riga illeggibile", "prev": "", "hash": "" }),
            )
        })
        .collect()
}
/// Is the log this seal speaks of in this folder, as far as the seal goes? The name alone proves nothing: whoever has
/// deleted the log could put that there.
fn keeps(p: &Places, seal: &Value) -> bool {
    let id = s(seal, "id").strip_prefix("sigillo:");
    let (n, last) = (seal["count"].as_u64().unwrap_or(0) as usize, s(seal, "last"));
    std::fs::read_to_string(p.pc_id()).is_ok_and(|t| Some(t.trim()) == id)
        && (n == 0 || read(&p.audit()).get(n - 1).is_some_and(|r| s(r, "hash") == last))
}
impl Audit {
    pub fn new(places: &Places) -> Self {
        let file = places.audit();
        let r = read(&file);
        Self {
            i: Mutex::new(Inner {
                last: r.last().map_or_else(zero, |x| s(x, "hash").into()),
                count: r.len(),
                key: None,
                mark: None,
                from: None,
                cut: false,
                lost: 0,
                early: vec![],
                fresh: false,
                waiting: vec![],
            }),
            file,
        }
    }
    /// All the lines, including those not on disk yet.
    pub fn rows(&self) -> Vec<Value> {
        let i = self.i.lock().unwrap();
        let mut l = self.all(&i);
        l.extend(i.early.iter().cloned().map(Value::Object));
        l
    }
    fn all(&self, i: &Inner) -> Vec<Value> {
        let mut l = read(&self.file);
        l.extend(i.waiting.iter().filter_map(|x| serde_json::from_str(x).ok()));
        l
    }
    pub fn lost(&self) -> usize {
        self.i.lock().unwrap().lost
    }
    /// Lines not written yet: more than zero means the disk isn't accepting them.
    pub fn waiting(&self) -> usize {
        self.i.lock().unwrap().waiting.len()
    }
    pub fn retry(&self) -> bool {
        self.i.lock().unwrap().flush(&self.file)
    }
    /// Empty fields (null) aren't written.
    pub fn add(&self, row: Value) {
        let mut r = Map::new();
        r.insert("at".into(), json!(vault::iso()));
        if let Value::Object(o) = row {
            r.extend(o.into_iter().filter(|(_, v)| !v.is_null()))
        }
        self.i.lock().unwrap().push(r, &self.file);
    }
    /// The key has arrived: from now on the lines are signed, including the waiting ones.
    fn adopt(&self, key: Vec<u8>, mark: (usize, String), from: usize, lost: usize) {
        let mut i = self.i.lock().unwrap();
        if i.key.as_ref() == Some(&key) {
            return;
        }
        let rows = self.all(&i);
        i.cut = mark.0 > rows.len() || mark.0 > 0 && s(&rows[mark.0 - 1], "hash") != mark.1;
        i.key = Some(key);
        i.mark = Some(mark);
        i.from = Some(from);
        i.lost = lost;
        for r in std::mem::take(&mut i.early) {
            i.push(r, &self.file)
        }
    }
    /// Index of the first altered or missing line, -1 if the log is intact.
    pub fn verify(&self) -> i64 {
        let i = self.i.lock().unwrap();
        let rows = self.all(&i);
        let (mut prev, mut signed) = (zero(), false);
        for (n, r) in rows.iter().enumerate() {
            let mut b = r.as_object().unwrap().clone();
            let take =
                |b: &mut Map<String, Value>, k: &str| b.shift_remove(k).and_then(|x| x.as_str().map(String::from));
            let hash = take(&mut b, "hash").unwrap_or_default();
            // Up to 0.7.2 the fingerprint didn't cover the signature: those lines are checked as they were then.
            let whole = (b.get("v") == Some(&json!(2))).then(|| digest(&b));
            let mac = take(&mut b, "mac");
            let bare = digest(&b);
            let ok = s(r, "prev") == prev
                && *whole.as_ref().unwrap_or(&bare) == hash
                && match &mac {
                    Some(m) => n < i.lost || i.key.as_ref().is_none_or(|k| *m == sign(k, &bare)),
                    None => whole.is_none() && if n < i.lost { true } else { !signed && i.from.is_none_or(|f| n < f) },
                };
            if !ok {
                return n as i64;
            }
            signed |= mac.is_some() && n >= i.lost;
            prev = hash
        }
        // Lines removed at the end: the chain stays valid, but no longer reaches the point saved in the vault.
        match &i.mark {
            Some((c, _)) if rows.len() < *c => rows.len() as i64,
            Some((c, l)) if *c > 0 && s(&rows[c - 1], "hash") != l => *c as i64 - 1,
            _ => -1,
        }
    }
    pub fn csv(&self) -> String {
        const COLS: [&str; 9] = ["at", "client", "host", "action", "risk", "command", "reason", "rollback", "outcome"];
        // The ' prefix keeps Excel from running as a formula a command that starts with = + - @
        let cell = |v: &str| {
            format!(
                "\"{}{}\"",
                if v.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" },
                v.replace('"', "\"\"")
            )
        };
        let mut l = vec![COLS.join(";")];
        l.extend(self.rows().iter().map(|r| COLS.map(|c| cell(s(r, c))).join(";")));
        format!("\u{feff}{}", l.join("\r\n"))
    }
}
/// This PC's name.
fn host() -> String {
    let n = drive::pc();
    if !n.is_empty() {
        return n;
    }
    std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().into()
}
/// From which line the log is signed, for the seals that don't say it yet.
fn first_signed(l: &[Value]) -> usize {
    l.iter().position(|r| r["mac"].is_string()).unwrap_or(l.len())
}
/// Keeps in the encrypted vault the log's key, the point it has reached and where the signature becomes mandatory.
pub fn seal(app: &App, force: bool) {
    if app.store.status() != "aperto" || !force && !app.audit.i.lock().unwrap().fresh || !app.audit.retry() {
        return;
    }
    let (pc, host) = (app.places.pc_id(), host());
    if !pc.exists() {
        let _ = std::fs::write(&pc, uuid::Uuid::new_v4().to_string());
    }
    let id = format!("sigillo:{}", std::fs::read_to_string(pc).unwrap_or_default().trim());
    let old = app.store.get_as(&id, "sigillo");
    let num = |o: &Value, k: &str| o[k].as_u64().map(|n| n as usize);
    let (key, from, lost) = match &old {
        Some(o) => {
            let from = num(o, "from").unwrap_or_else(|| first_signed(&app.audit.rows()));
            app.audit.adopt(
                unhex(s(o, "key")),
                (num(o, "count").unwrap_or(0), s(o, "last").into()),
                from,
                num(o, "lost").unwrap_or(0),
            );
            (s(o, "key").to_string(), from, num(o, "lost").unwrap_or(0))
        }
        None => {
            // A log that is already full but has no seal, or a seal of this same PC under another name: someone touched
            // the files, or they were lost.
            let Ok(key) = vault::hex::<32>() else { return };
            let (count, last) = {
                let i = app.audit.i.lock().unwrap();
                (i.count, i.last.clone())
            };
            // The same vault may have been here under another name: then its log is in that folder, and isn't missing.
            let others: Vec<Places> =
                vaults::all(&app.places).into_iter().filter(|p| p.id() != app.places.id()).collect();
            let elsewhere = |x: &Value| others.iter().any(|p| keeps(p, x));
            let seals = app.store.items("sigillo");
            let gone = count > 0 || !host.is_empty() && seals.iter().any(|x| s(x, "pc") == host && !elsewhere(x));
            app.audit.i.lock().unwrap().key = None;
            if gone {
                app.audit.add(json!({
                    "client": "Plancia",
                    "host": "",
                    "action": "sigillo del registro mancante",
                    "outcome": format!("{count} righe non verificabili"),
                }));
                app.send(
                    "main",
                    "notice",
                    json!({
                        "bad": true,
                        "message": tr!("Il sigillo del registro AI non c'è più: le righe di prima ({0}) non si possono verificare. Se non hai spostato o ripristinato tu i dati di Plancia, qualcuno può averle cambiate", count),
                    }),
                )
            }
            app.audit.adopt(unhex(&key), (count, last), count, count);
            (key, count, count)
        }
    };
    let (count, last) = {
        let mut i = app.audit.i.lock().unwrap();
        i.fresh = false;
        (i.count, i.last.clone())
    };
    if let Some(o) = &old
        && (s(o, "last") == last && o["from"].is_number() && s(o, "pc") == host || app.audit.verify() >= 0)
    {
        return;
    }
    let _ = app.store.put(vec![json!({
        "id": id,
        "type": "sigillo",
        "updatedAt": 0,
        "key": key,
        "count": count,
        "last": last,
        "from": from,
        "lost": lost,
        "pc": host,
    })]);
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A vault that was here under another name has its log in that folder. A moved name alone is no log.
    #[test]
    fn log_in_another_folder() {
        let d = std::env::temp_dir().join(format!("plancia-sigillo-{}", uuid::Uuid::new_v4()));
        let p = Places::new(d.clone());
        p.create().unwrap();
        std::fs::write(p.pc_id(), "pc-1").unwrap();
        let seal = |n: u64, last: &str| json!({ "id": "sigillo:pc-1", "count": n, "last": last });
        assert!(keeps(&p, &seal(0, "")) && !keeps(&p, &seal(1, "h1")));
        std::fs::write(p.audit(), "{\"hash\":\"h1\"}\n{\"hash\":\"h2\"}\n").unwrap();
        assert!(keeps(&p, &seal(1, "h1")) && keeps(&p, &seal(2, "h2")));
        assert!(!keeps(&p, &seal(2, "h1")) && !keeps(&p, &seal(3, "h2")));
        std::fs::write(p.pc_id(), "pc-2").unwrap();
        assert!(!keeps(&p, &seal(1, "h1")));
        std::fs::remove_dir_all(d).unwrap()
    }
    /// As long as the disk doesn't accept lines they are visible all the same, the chain stays right and then they all
    /// arrive.
    #[test]
    fn disk_that_does_not_write() {
        let d = std::env::temp_dir().join(format!("plancia-registro-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let a = Audit::new(&Places::new(d.clone()));
        a.adopt(vec![7; 32], (0, zero()), 0, 0);
        let f = d.join("registro-ai.jsonl");
        a.add(json!({ "action": "uno" }));
        let old = std::fs::read(&f).unwrap();
        std::fs::rename(&f, d.join("via")).unwrap();
        std::fs::create_dir(&f).unwrap();
        a.add(json!({ "action": "due" }));
        a.add(json!({ "action": "tre" }));
        assert_eq!((a.waiting(), a.retry()), (2, false));
        std::fs::remove_dir(&f).unwrap();
        std::fs::write(&f, old).unwrap();
        assert_eq!(a.rows().len(), 3);
        assert_eq!(a.verify(), -1);
        assert!(a.retry());
        assert_eq!((a.waiting(), a.verify(), read(&f).len()), (0, -1, 3));
        assert_eq!(Audit::new(&Places::new(d.clone())).verify(), -1);
        std::fs::remove_dir_all(d).unwrap()
    }
    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("plancia-registro-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn put(f: &Path, l: &[Map<String, Value>]) {
        std::fs::write(f, l.iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect::<String>()).unwrap()
    }
    /// Remakes the chain without knowing the key, as someone who wants to forge the file would. `v2`: with the new
    /// format.
    fn forge(f: &Path, v2: bool, change: impl Fn(usize, &mut Map<String, Value>)) {
        let mut prev = zero();
        let l: Vec<_> = read(f)
            .into_iter()
            .enumerate()
            .map(|(n, r)| {
                let mut r = r.as_object().unwrap().clone();
                for k in ["hash", "mac", "v"] {
                    r.shift_remove(k);
                }
                if v2 {
                    r.insert("v".into(), json!(2));
                }
                r.insert("prev".into(), json!(prev));
                change(n, &mut r);
                prev = digest(&r);
                r.insert("hash".into(), json!(prev));
                r
            })
            .collect();
        put(f, &l)
    }
    #[test]
    fn no_forging_without_the_key() {
        let d = dir();
        let a = Audit::new(&Places::new(d.clone()));
        a.adopt(vec![7; 32], (0, zero()), 0, 0);
        for x in ["uno", "due", "tre"] {
            a.add(json!({ "action": x }))
        }
        assert_eq!(a.verify(), -1);
        let good = std::fs::read(&a.file).unwrap();
        // On reopening: key, point and start of the signatures come from the vault. The point may be a few lines
        // behind.
        let again = |count: usize| {
            let b = Audit::new(&Places::new(d.clone()));
            b.adopt(
                vec![7; 32],
                (
                    count,
                    if count == 0 {
                        zero()
                    } else {
                        s(
                            &serde_json::from_slice::<Value>(good.split(|b| *b == b'\n').nth(count - 1).unwrap())
                                .unwrap(),
                            "hash",
                        )
                        .into()
                    },
                ),
                0,
                0,
            );
            b.verify()
        };
        assert_eq!((again(3), again(1), again(0)), (-1, -1, -1));
        for v2 in [false, true] {
            for count in [3, 1, 0] {
                forge(&a.file, v2, |n, r| {
                    if n == 2 {
                        r.insert("action".into(), json!("altro"));
                    }
                });
                assert!(again(count) >= 0, "{v2} {count}");
                std::fs::write(&a.file, &good).unwrap()
            }
        }
        // Only the signature removed, or the last line removed.
        let mut l: Vec<_> = read(&a.file).into_iter().map(|r| r.as_object().unwrap().clone()).collect();
        l[2].shift_remove("mac");
        put(&a.file, &l);
        assert_eq!(again(0), 2);
        l.pop();
        put(&a.file, &l);
        assert_eq!((again(3), a.verify()), (2, 2));
        // Even after other lines, or with the file gone, the cut must keep showing.
        let last = s(&serde_json::from_slice::<Value>(good.split(|b| *b == b'\n').nth(2).unwrap()).unwrap(), "hash")
            .to_string();
        for gone in [false, true] {
            if gone {
                std::fs::remove_file(&a.file).unwrap()
            }
            let b = Audit::new(&Places::new(d.clone()));
            b.adopt(vec![7; 32], (3, last.clone()), 0, 0);
            for x in ["q", "r", "t", "u"] {
                b.add(json!({ "action": x }));
                assert!(b.verify() >= 0, "{gone} {x}")
            }
        }
        std::fs::remove_dir_all(d).unwrap()
    }
    /// A log written by 0.7.2: lines without a signature, then signed the old way, then new ones.
    #[test]
    fn earlier_lines() {
        let d = dir();
        let f = d.join("registro-ai.jsonl");
        let k = [7u8; 32];
        let mut prev = zero();
        let mut l = vec![];
        for (n, x) in ["uno", "due", "tre"].iter().enumerate() {
            let mut r = Map::new();
            r.insert("action".into(), json!(x));
            r.insert("prev".into(), json!(prev));
            prev = digest(&r);
            r.insert("hash".into(), json!(prev));
            if n > 0 {
                r.insert("mac".into(), json!(sign(&k, &prev)));
            }
            l.push(r)
        }
        put(&f, &l);
        assert_eq!(first_signed(&read(&f)), 1);
        let open = |lost: usize, key: Vec<u8>| {
            let a = Audit::new(&Places::new(d.clone()));
            a.adopt(key, (3, prev.clone()), if lost > 0 { lost } else { 1 }, lost);
            a
        };
        let a = open(0, k.to_vec());
        assert_eq!(a.verify(), -1);
        a.add(json!({ "action": "nuova" }));
        assert_eq!(a.verify(), -1);
        // The old signatures weren't in the chain: removing them now shows all the same.
        for r in &mut l {
            r.shift_remove("mac");
        }
        put(&f, &l);
        assert_eq!(open(0, k.to_vec()).verify(), 1);
        // Seal lost: the three lines aren't guaranteed, but the later ones are.
        let b = open(3, vec![9; 32]);
        b.add(json!({ "action": "dopo" }));
        assert_eq!((b.verify(), b.lost()), (-1, 3));
        forge(&f, false, |_, _| ());
        assert_eq!(open(3, vec![9; 32]).verify(), 3);
        std::fs::remove_dir_all(d).unwrap()
    }
    #[test]
    fn chain() {
        let d = std::env::temp_dir().join(format!("plancia-registro-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let _ = std::fs::remove_file(d.join("registro-ai.jsonl"));
        let a = Audit::new(&Places::new(d.clone()));
        // Before the key the line is visible but not on disk yet: it arrives signed.
        a.add(json!({ "client": "x", "host": "h", "action": "uno", "command": "=1+1 \"è\"\n", "risk": null }));
        assert_eq!((a.rows().len(), read(&a.file).len()), (1, 0));
        a.adopt(vec![7; 32], (0, zero()), 0, 0);
        assert!(read(&a.file)[0]["mac"].is_string());
        a.add(json!({ "client": "x", "host": "h", "action": "due" }));
        assert_eq!(a.verify(), -1);
        assert!(a.csv().contains("\"'=1+1 \"\"è\"\"\n\""));
        // A line written by the Electron version.
        assert_eq!(
            digest(json!({ "at": "2026-01-01T00:00:00.000Z", "client": "é", "prev": "0" }).as_object().unwrap()),
            hex(&Sha256::digest("{\"at\":\"2026-01-01T00:00:00.000Z\",\"client\":\"é\",\"prev\":\"0\"}"))
        );
        let t = std::fs::read_to_string(&a.file).unwrap();
        std::fs::write(&a.file, t.replace("due", "tre")).unwrap();
        assert_eq!(a.verify(), 1);
        std::fs::write(&a.file, t.lines().next().unwrap().to_string() + "\n").unwrap();
        a.i.lock().unwrap().mark = Some((2, "x".into()));
        assert_eq!(a.verify(), 1);
        std::fs::remove_dir_all(d).unwrap()
    }
}
