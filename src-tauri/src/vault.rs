//! Archivio cifrato: scrypt + AES-256-GCM. Stesso formato della versione Electron e dell'app Android.
use crate::tr;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::{Aead, Payload}};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use rand::TryRngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, time::{SystemTime, UNIX_EPOCH}};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Kdf { pub name: String, #[serde(rename = "N")] pub n: u32, pub r: u32, pub p: u32, pub salt: String }
#[derive(Serialize, Deserialize)]
pub struct Envelope { app: String, v: u32, pub kdf: Kdf, iv: String, data: String }
#[derive(Clone)]
pub struct Unlocked { key: [u8; 32], pub kdf: Kdf }
#[derive(Debug, PartialEq)]
pub enum Fail { Password, Other(String) }
impl From<Fail> for String { fn from(f: Fail) -> String { match f { Fail::Password => tr!("Password principale errata"), Fail::Other(m) => m } } }
type Doc = Vec<Value>;

pub fn random<const N: usize>() -> [u8; N] { let mut b = [0; N]; rand::rngs::OsRng.try_fill_bytes(&mut b).expect("numeri casuali del sistema"); b }
pub fn hex<const N: usize>() -> String { random::<N>().iter().map(|b| format!("{b:02x}")).collect() }
/// Ora locale per i nomi delle copie: 20261222-153000
pub fn stamp() -> String { jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string() }
pub fn iso() -> String { jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string() }
pub fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64 }
pub fn new_kdf() -> Kdf { Kdf { name: "scrypt".into(), n: 131072, r: 8, p: 1, salt: B64.encode(random::<16>()) } }
fn aad(k: &Kdf) -> String { format!("plancia|1|{}|{}|{}|{}|{}", k.name, k.n, k.r, k.p, k.salt) }

pub fn derive(password: &str, k: &Kdf) -> Result<Unlocked, Fail> {
    let bad = || Fail::Other(tr!("Parametri di cifratura non validi"));
    // Un file manomesso non deve poter indebolire la chiave né esaurire la memoria.
    if k.name != "scrypt" || !(65536..=1048576).contains(&k.n) || !k.n.is_power_of_two() || k.r != 8 || !(1..=4).contains(&k.p) { return Err(bad()) }
    let mut key = [0; 32]; let pw: String = password.nfkc().collect();
    scrypt::scrypt(pw.as_bytes(), &B64.decode(&k.salt).map_err(|_| bad())?, &scrypt::Params::new(k.n.ilog2() as u8, k.r, k.p, 32).map_err(|_| bad())?, &mut key).map_err(|_| bad())?;
    Ok(Unlocked { key, kdf: k.clone() })
}
pub fn parse(text: &str) -> Result<Envelope, Fail> {
    let v: Value = serde_json::from_str(text).map_err(|_| Fail::Other(tr!("Il file non è un archivio Plancia (o è incompleto)")))?;
    if v["app"] == "plancia" && v["v"].is_number() && v["v"] != 1 { return Err(Fail::Other(tr!("Archivio creato con una versione più nuova di Plancia"))) }
    serde_json::from_value::<Envelope>(v).ok().filter(|e| e.app == "plancia").ok_or_else(|| Fail::Other(tr!("Il file non è un archivio Plancia")))
}
pub fn seal(items: &Doc, u: &Unlocked) -> String {
    let iv = random::<12>(); let plain = json!({ "items": items }).to_string();
    let data = Aes256Gcm::new(&u.key.into()).encrypt(Nonce::from_slice(&iv), Payload { msg: plain.as_bytes(), aad: aad(&u.kdf).as_bytes() }).expect("cifratura");
    serde_json::to_string(&Envelope { app: "plancia".into(), v: 1, kdf: u.kdf.clone(), iv: B64.encode(iv), data: B64.encode(data) }).unwrap()
}
pub fn unseal(e: &Envelope, u: &Unlocked) -> Result<Doc, Fail> {
    let (iv, data) = (B64.decode(&e.iv).unwrap_or_default(), B64.decode(&e.data).unwrap_or_default()); if iv.len() != 12 { return Err(Fail::Password) }
    let plain = Aes256Gcm::new(&u.key.into()).decrypt(Nonce::from_slice(&iv), Payload { msg: &data, aad: aad(&e.kdf).as_bytes() }).map_err(|_| Fail::Password)?;
    match serde_json::from_slice::<Value>(&plain) { Ok(Value::Object(mut o)) if o["items"].is_array() => Ok(serde_json::from_value(o["items"].take()).unwrap()), _ => Err(Fail::Other(tr!("Contenuto dell'archivio non valido"))) }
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
