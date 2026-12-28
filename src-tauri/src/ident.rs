//! Di quale server è un'identità già accettata. Ogni sessione ha la sua: due clienti possono avere un server allo stesso indirizzo.
//! Stesse regole di src/shared/identita.ts.
use crate::{app::App, ssh::s};
use serde_json::Value;

fn family(x: &Value) -> &str { match s(x, "kind") { "ssh" | "sftp" | "mosh" => "hk", k => k } }
/// Fino alla 0.5.8 contava solo l'indirizzo.
fn old_id(x: &Value) -> String { format!("{}:{}:{}", family(x), s(x, "host"), x["port"]) }
pub fn own_id(x: &Value) -> String { format!("{}#{}", old_id(x), s(x, "id")) }
/// Stesso gruppo e stessa strada: è lo stesso server salvato due volte (per esempio SSH e SFTP).
fn together(a: &Value, b: &Value) -> bool { ["folder", "vpnId", "jumpId"].iter().all(|k| s(a, k) == s(b, k)) }
fn same_address<'a>(all: &'a [Value], x: &'a Value) -> impl Iterator<Item = &'a Value> { all.iter().filter(move |y| y["id"] != x["id"] && old_id(y) == old_id(x)) }
/// Impronta già accettata per questa sessione. Quella vecchia, legata al solo indirizzo, vale se nessun altro server salvato ce l'ha uguale.
fn find(all: &[Value], print: impl Fn(&str) -> Option<String>, x: &Value) -> Option<String> {
    print(&own_id(x)).or_else(|| same_address(all, x).filter(|y| together(x, y)).find_map(|y| print(&own_id(y)))).or_else(|| if same_address(all, x).all(|y| together(x, y)) { print(&old_id(x)) } else { None })
}
/// Un altro server salvato, allo stesso indirizzo ma altrove, che ha proprio questa identità.
fn double(all: &[Value], print: impl Fn(&str) -> Option<String>, x: &Value, fp: &str) -> Option<String> {
    same_address(all, x).find(|y| !together(x, y) && print(&own_id(y)).as_deref() == Some(fp)).map(|y| if s(y, "folder").is_empty() { s(y, "name").into() } else { format!("{} / {}", s(y, "folder").replace('/', " / "), s(y, "name")) })
}
fn print(app: &App) -> impl Fn(&str) -> Option<String> + '_ { |id| app.store.get_as(id, "hostkey").map(|k| s(&k, "fingerprint").to_string()) }
/// Che protezione ha già usato questo server: "nla" = la password non arriva mai in chiaro, "tls" o "chiaro" = l'utente ha accettato di farne a meno. Le versioni vecchie di Plancia ignorano questa voce.
fn level_id(x: &Value) -> String { format!("sicurezza:{}", own_id(x)) }
pub fn level(app: &App, x: &Value) -> Option<String> { app.store.get_as(&level_id(x), "sicurezza").map(|k| s(&k, "level").to_string()) }
pub fn set_level(app: &App, x: &Value, l: &str) { if app.store.status() == "aperto" && level(app, x).as_deref() != Some(l) { let _ = app.put(vec![serde_json::json!({ "id": level_id(x), "type": "sicurezza", "updatedAt": 0, "level": l })]); } }
pub fn known(app: &App, x: &Value) -> Option<String> { find(&app.store.items("session"), print(app), x) }
pub fn twin(app: &App, x: &Value, fp: &str) -> Option<String> { double(&app.store.items("session"), print(app), x, fp) }

#[cfg(test)]
mod tests { use super::*; use serde_json::json; use std::collections::HashMap;
    #[test] fn clienti_con_lo_stesso_indirizzo() {
        let x = |id: &str, kind: &str, folder: &str, vpn: &str| { let mut v = json!({ "id": id, "name": format!("DC-{id}"), "kind": kind, "host": "192.168.1.10", "port": if kind == "rdp" { 3389 } else { 22 }, "folder": folder }); if !vpn.is_empty() { v["vpnId"] = json!(vpn) } v };
        let (a, b, files, desk) = (x("a", "ssh", "A", "va"), x("b", "ssh", "B", "vb"), x("c", "sftp", "A", "va"), x("d", "rdp", "B", "vb")); let mut m: HashMap<String, String> = HashMap::from([("hk:192.168.1.10:22".into(), "vecchia".into())]);
        let get = |m: &HashMap<String, String>, all: &[Value], x: &Value| find(all, |k| m.get(k).cloned(), x);
        // Da solo a quell'indirizzo: vale l'identità salvata dalle versioni vecchie. Con un altro cliente no: non si sa di chi sia.
        assert_eq!(get(&m, &[a.clone(), files.clone(), desk.clone()], &a).as_deref(), Some("vecchia")); let all = [a.clone(), b.clone(), files.clone(), desk]; assert_eq!(get(&m, &all, &a), None); assert_eq!(get(&m, &all, &b), None);
        m.insert(own_id(&a), "di-a".into()); assert_eq!(get(&m, &all, &a).as_deref(), Some("di-a")); assert_eq!(get(&m, &all, &files).as_deref(), Some("di-a")); assert_eq!(get(&m, &all, &b), None);
        let d = |x: &Value, fp: &str| double(&all, |k| m.get(k).cloned(), x, fp); assert_eq!(d(&b, "di-a").as_deref(), Some("A / DC-a")); assert_eq!(d(&b, "altra"), None); assert_eq!(d(&files, "di-a"), None);
        // Anche senza VPN salvata (per esempio con un programma VPN esterno) bastano gruppi diversi.
        let (e, f) = (x("e", "ssh", "E", ""), x("f", "ssh", "F", "")); m.insert(own_id(&e), "di-e".into()); assert_eq!(get(&m, &[e.clone(), f.clone()], &f), None)
    }
}
