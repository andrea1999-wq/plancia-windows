//! Archivio cifrato: scrypt + AES-256-GCM. Stesso formato della versione Electron e dell'app Android.
use crate::tr;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::{Aead, Payload}};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use rand::TryRngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, time::{SystemTime, UNIX_EPOCH}};
use unicode_normalization::UnicodeNormalization;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Kdf { pub name: String, #[serde(rename = "N")] pub n: u32, pub r: u32, pub p: u32, pub salt: String }
#[derive(Serialize, Deserialize)]
pub struct Envelope { app: String, v: u32, pub kdf: Kdf, iv: String, data: String }
#[derive(Clone)]
pub struct Unlocked { key: [u8; 32], pub kdf: Kdf }
impl Drop for Unlocked { fn drop(&mut self) { self.key.zeroize() } }
impl Unlocked { pub fn raw(&self) -> &[u8; 32] { &self.key } pub fn from_raw(key: &[u8; 32], kdf: Kdf) -> Self { Self { key: *key, kdf } } }
#[derive(Debug, PartialEq)]
pub enum Fail { Password, Other(String) }
impl From<Fail> for String { fn from(f: Fail) -> String { match f { Fail::Password => tr!("Password principale errata"), Fail::Other(m) => m } } }
type Doc = Vec<Value>;

/// Senza numeri casuali veri non si cifra e non si scrive niente.
pub fn random<const N: usize>() -> Result<[u8; N], Fail> { let mut b = [0; N]; rand::rngs::OsRng.try_fill_bytes(&mut b).map_err(|_| Fail::Other(tr!("Il sistema non fornisce numeri casuali: non ho scritto niente, riprova")))?; Ok(b) }
pub fn hex<const N: usize>() -> Result<String, Fail> { Ok(random::<N>()?.iter().map(|b| format!("{b:02x}")).collect()) }
/// Ora locale per i nomi delle copie: 20261222-153000
pub fn stamp() -> String { jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string() }
pub fn iso() -> String { jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string() }
pub fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64 }
pub fn new_kdf() -> Result<Kdf, Fail> { Ok(Kdf { name: "scrypt".into(), n: 131072, r: 8, p: 1, salt: B64.encode(random::<16>()?) }) }
fn aad(k: &Kdf) -> String { format!("plancia|1|{}|{}|{}|{}|{}", k.name, k.n, k.r, k.p, k.salt) }

pub fn derive(password: &str, k: &Kdf) -> Result<Unlocked, Fail> {
    let bad = || Fail::Other(tr!("Parametri di cifratura non validi"));
    // Un file manomesso non deve poter indebolire la chiave né esaurire la memoria.
    if k.name != "scrypt" || !(65536..=1048576).contains(&k.n) || !k.n.is_power_of_two() || k.r != 8 || !(1..=4).contains(&k.p) { return Err(bad()) }
    let mut key = [0; 32]; let pw: Zeroizing<String> = Zeroizing::new(password.nfkc().collect());
    scrypt::scrypt(pw.as_bytes(), &B64.decode(&k.salt).map_err(|_| bad())?, &scrypt::Params::new(k.n.ilog2() as u8, k.r, k.p, 32).map_err(|_| bad())?, &mut key).map_err(|_| bad())?;
    Ok(Unlocked { key, kdf: k.clone() })
}
pub fn parse(text: &str) -> Result<Envelope, Fail> {
    let v: Value = serde_json::from_str(text).map_err(|_| Fail::Other(tr!("Il file non è un archivio Plancia (o è incompleto)")))?;
    if v["app"] == "plancia" && v["v"].is_number() && v["v"] != 1 { return Err(Fail::Other(tr!("Archivio creato con una versione più nuova di Plancia"))) }
    serde_json::from_value::<Envelope>(v).ok().filter(|e| e.app == "plancia").ok_or_else(|| Fail::Other(tr!("Il file non è un archivio Plancia")))
}
pub fn seal(items: &Doc, u: &Unlocked) -> Result<String, Fail> {
    let iv = random::<12>()?; let plain = Zeroizing::new(json!({ "items": items }).to_string());
    let data = Aes256Gcm::new(&u.key.into()).encrypt(Nonce::from_slice(&iv), Payload { msg: plain.as_bytes(), aad: aad(&u.kdf).as_bytes() }).map_err(|_| Fail::Other(tr!("Cifratura non riuscita: non ho scritto niente")))?;
    serde_json::to_string(&Envelope { app: "plancia".into(), v: 1, kdf: u.kdf.clone(), iv: B64.encode(iv), data: B64.encode(data) }).map_err(|e| Fail::Other(e.to_string()))
}
pub fn unseal(e: &Envelope, u: &Unlocked) -> Result<Doc, Fail> {
    let (iv, data) = (B64.decode(&e.iv).unwrap_or_default(), B64.decode(&e.data).unwrap_or_default()); if iv.len() != 12 { return Err(Fail::Password) }
    let plain = Aes256Gcm::new(&u.key.into()).decrypt(Nonce::from_slice(&iv), Payload { msg: &data, aad: aad(&e.kdf).as_bytes() }).map(Zeroizing::new).map_err(|_| Fail::Password)?;
    match serde_json::from_slice::<Value>(&plain) { Ok(Value::Object(mut o)) if o["items"].is_array() => Ok(serde_json::from_value(o["items"].take()).unwrap()), _ => Err(Fail::Other(tr!("Contenuto dell'archivio non valido"))) }
}

/// Sovrascrive i testi prima di liberarli: dopo il blocco non devono restare in memoria.
pub fn wipe(v: &mut Value) { match v { Value::String(t) => t.zeroize(), Value::Array(l) => l.iter_mut().for_each(wipe), Value::Object(o) => o.values_mut().for_each(wipe), _ => {} } }
/// Password che chiunque proverebbe per prime: poche lettere diverse, sequenze, parole ovvie con numeri attorno.
pub fn weak(pw: &str) -> bool {
    let t = pw.to_lowercase(); let c: Vec<u32> = t.chars().map(|c| c as u32).collect(); if c.iter().collect::<std::collections::HashSet<_>>().len() < 5 { return true }
    let steps = c.windows(2).filter(|w| w[0].abs_diff(w[1]) <= 1).count(); if steps * 4 >= (c.len() - 1) * 3 { return true }
    let word = t.trim_matches(|c: char| !c.is_alphabetic()); ["password", "passwort", "passw0rd", "plancia", "qwerty", "qwertz", "qwertyuiop", "qwertzuiop", "asdfghjkl", "administrator", "amministratore", "benvenuto", "willkommen", "welcome"].contains(&word) || ["1q2w3e4r5t", "qwerty1234", "1234qwer"].iter().any(|x| t.starts_with(x))
}

pub fn id(i: &Value) -> &str { i["id"].as_str().unwrap_or("") }
pub fn at(i: &Value) -> i64 { i["updatedAt"].as_i64().or_else(|| i["updatedAt"].as_f64().map(|f| f as i64)).unwrap_or(0) }
pub fn alive(i: &Value) -> bool { i["deleted"] != true }
/// Unione per elemento: vince la modifica più recente, anche se è una cancellazione.
pub fn merge(docs: &[&Doc]) -> Doc {
    let mut m: HashMap<&str, &Value> = HashMap::new();
    for it in docs.iter().flat_map(|d| d.iter()) { match m.get(id(it)) { Some(o) if at(it) < at(o) || at(it) == at(o) && it.to_string() <= o.to_string() => {} _ => { m.insert(id(it), it); } } }
    let limit = now() - 180 * 86_400_000; let mut l: Doc = m.into_values().filter(|i| alive(i) || at(i) > limit).cloned().collect();
    l.sort_by(|a, b| id(a).encode_utf16().cmp(id(b).encode_utf16())); l
}
pub fn same(a: &Doc, b: &Doc) -> bool { merge(&[a]) == merge(&[b]) }
pub fn tombstone(i: &Value) -> Value { json!({ "id": i["id"], "type": i["type"], "updatedAt": now().max(at(i) + 1), "deleted": true }) }
