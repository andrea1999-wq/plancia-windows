//! Stesso dizionario dell'interfaccia (src/shared/testi.ts): il testo italiano fa da chiave.
use std::{collections::HashMap, sync::{LazyLock, RwLock}};

static TESTI: LazyLock<HashMap<String, [String; 2]>> = LazyLock::new(|| serde_json::from_str(include_str!("../gen/testi.json")).expect("dizionario"));
static LANG: RwLock<&'static str> = RwLock::new("it");

pub fn set(code: &str) { *LANG.write().unwrap() = match code.get(..2).unwrap_or("").to_lowercase().as_str() { "it" => "it", "de" => "de", _ => "en" } }
pub fn get() -> &'static str { *LANG.read().unwrap() }
pub fn tr(key: &str, v: &[&dyn std::fmt::Display]) -> String {
    let t = match get() { "it" => key, l => TESTI.get(key).map_or(key, |x| x[(l == "de") as usize].as_str()) };
    let mut out = String::with_capacity(t.len()); let mut rest = t;
    // I valori non vengono riletti: un nome che contiene "{0}" resta com'è.
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]); let b = rest[i..].as_bytes();
        if b.len() > 2 && b[1].is_ascii_digit() && b[2] == b'}' && let Some(x) = v.get((b[1] - b'0') as usize) { out.push_str(&x.to_string()); rest = &rest[i + 3..] } else { out.push('{'); rest = &rest[i + 1..] }
    }
    out + rest
}
#[macro_export]
macro_rules! tr { ($k:literal $(, $v:expr)* $(,)?) => {{ let t = $crate::i18n::tr($k, &[$(&$v),*]); t }} }
