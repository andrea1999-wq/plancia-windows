//! Which server an identity already accepted belongs to. Each session has its own: two customers can have a server at
//! the same address.
//! The same rules as android/kotlin/it/plancia/app/ServerPath.kt.
use crate::{app::App, cert::bare, ssh::s};
use serde_json::Value;

fn family(x: &Value) -> &str {
    match s(x, "kind") {
        "ssh" | "sftp" | "mosh" => "hk",
        k => k,
    }
}
/// Up to 0.5.8 only the address counted.
fn old_id(x: &Value) -> String {
    format!("{}:{}:{}", family(x), s(x, "host"), x["port"])
}
pub fn own_id(x: &Value) -> String {
    format!("{}#{}", old_id(x), s(x, "id"))
}
/// Where a session leads, as a digest: whoever has written down something about its server sees later whether it is still
/// the same one. Behind another bridge the same address is another server, and another user may see other files.
pub fn target(x: &Value) -> String {
    let way = ["user", "vpnId", "jumpId"].map(|k| s(x, k));
    crate::pending::digest(format!("{}\n{}", old_id(x), way.join("\n")).as_bytes())
}
/// Same group and same way: it is the same server saved twice (for example SSH and SFTP).
fn together(a: &Value, b: &Value) -> bool {
    ["folder", "vpnId", "jumpId"].iter().all(|k| s(a, k) == s(b, k))
}
fn same_address<'a>(all: &'a [Value], x: &'a Value) -> impl Iterator<Item = &'a Value> {
    all.iter().filter(move |y| y["id"] != x["id"] && old_id(y) == old_id(x))
}
/// Fingerprint already accepted for this session. The old one, tied to the address alone, is valid if no other saved
/// server has the same one.
fn find(all: &[Value], saved: impl Fn(&str) -> Option<String>, x: &Value) -> Option<String> {
    saved(&own_id(x))
        .or_else(|| same_address(all, x).filter(|y| together(x, y)).find_map(|y| saved(&own_id(y))))
        .or_else(|| if same_address(all, x).all(|y| together(x, y)) { saved(&old_id(x)) } else { None })
}
/// Another saved server, at the same address but elsewhere, that has exactly this identity.
fn server_with_same_identity(
    all: &[Value],
    saved: impl Fn(&str) -> Option<String>,
    x: &Value,
    fp: &str,
) -> Option<String> {
    same_address(all, x).find(|y| !together(x, y) && saved(&own_id(y)).as_deref() == Some(fp)).map(place)
}
/// Group and name of a session, for the questions.
pub fn place(x: &Value) -> String {
    if s(x, "folder").is_empty() {
        s(x, "name").into()
    } else {
        format!("{} / {}", s(x, "folder").replace('/', " / "), s(x, "name"))
    }
}
/// Another saved server at this address, but elsewhere, among those that count: nobody knows which of the two answers.
/// Capitals and brackets make no difference here, because they don't for a CA either.
pub fn rival(all: &[Value], x: &Value, counts: impl Fn(&Value) -> bool) -> Option<String> {
    let address = |y: &Value| (family(y).to_string(), bare(s(y, "host")).to_lowercase(), y["port"].clone());
    let same = |y: &&Value| y["id"] != x["id"] && address(y) == address(x);
    all.iter().filter(same).find(|y| !together(x, y) && counts(y)).map(place)
}
fn saved_fingerprints(app: &App) -> impl Fn(&str) -> Option<String> + '_ {
    |id| app.store.get_as(id, "hostkey").map(|k| s(&k, "fingerprint").to_string())
}
/// Which protection this server has already used: "nla" = the password never arrives in the clear, "tls" or "chiaro" =
/// the user agreed to do without, "ca" = SSH, it had a valid certificate, "a mano" = SSH, after that the user
/// confirmed a key by hand. Old versions of Plancia ignore this entry.
fn level_id(x: &Value) -> String {
    format!("sicurezza:{}", own_id(x))
}
pub fn level(app: &App, x: &Value) -> Option<String> {
    app.store.get_as(&level_id(x), "sicurezza").map(|k| s(&k, "level").to_string())
}
pub fn set_level(app: &App, x: &Value, l: &str) {
    if app.store.status() == "aperto" && level(app, x).as_deref() != Some(l) {
        let _ =
            app.put(vec![serde_json::json!({ "id": level_id(x), "type": "sicurezza", "updatedAt": 0, "level": l })]);
    }
}
pub fn known(app: &App, x: &Value) -> Option<String> {
    find(&app.store.items("session"), saved_fingerprints(app), x)
}
/// A CA answers for this key: from now on any other raises the alarm again, here and in the sessions that share the
/// fingerprint.
pub fn only(app: &App, x: &Value, fp: &str) {
    for id in others(&app.store.items("session"), saved_fingerprints(app), x, fp) {
        let _ = app.remove(&id);
    }
}
/// The entries that would still let another key in.
fn others(all: &[Value], saved: impl Fn(&str) -> Option<String>, x: &Value, fp: &str) -> Vec<String> {
    let shared = same_address(all, x).filter(|y| together(x, y)).map(own_id);
    shared.chain([own_id(x), old_id(x)]).filter(|id| saved(id).is_some_and(|k| k != fp)).collect()
}
pub fn twin(app: &App, x: &Value, fp: &str) -> Option<String> {
    server_with_same_identity(&app.store.items("session"), saved_fingerprints(app), x, fp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    /// Whatever decides which files one sees counts, and nothing else.
    #[test]
    fn where_a_session_leads() {
        let x =
            json!({ "id": "a", "kind": "ssh", "host": "srv", "port": 22, "user": "u", "name": "Uno", "folder": "A" });
        for (key, value, other) in [
            ("kind", json!("sftp"), false),
            ("name", json!("Due"), false),
            ("folder", json!("B"), false),
            ("kind", json!("ftp"), true),
            ("host", json!("srv2"), true),
            ("port", json!(2222), true),
            ("user", json!("v"), true),
            ("jumpId", json!("ponte"), true),
            ("vpnId", json!("vpn"), true),
        ] {
            let mut y = x.clone();
            y[key] = value;
            assert_eq!(target(&x) != target(&y), other, "{key}")
        }
        assert!(!target(&x).contains("srv"))
    }
    #[test]
    fn customers_with_the_same_address() {
        let x = |id: &str, kind: &str, folder: &str, vpn: &str| {
            let mut v = json!({
                "id": id,
                "name": format!("DC-{id}"),
                "kind": kind,
                "host": "192.168.1.10",
                "port": if kind == "rdp" { 3389 } else { 22 },
                "folder": folder,
            });
            if !vpn.is_empty() {
                v["vpnId"] = json!(vpn)
            }
            v
        };
        let (a, b, files, desk) =
            (x("a", "ssh", "A", "va"), x("b", "ssh", "B", "vb"), x("c", "sftp", "A", "va"), x("d", "rdp", "B", "vb"));
        let mut m: HashMap<String, String> = HashMap::from([("hk:192.168.1.10:22".into(), "vecchia".into())]);
        let get = |m: &HashMap<String, String>, all: &[Value], x: &Value| find(all, |k| m.get(k).cloned(), x);
        // Alone at that address: the identity saved by old versions is valid. With another customer it isn't: nobody
        // knows whose it is.
        assert_eq!(get(&m, &[a.clone(), files.clone(), desk.clone()], &a).as_deref(), Some("vecchia"));
        let all = [a.clone(), b.clone(), files.clone(), desk];
        assert_eq!(get(&m, &all, &a), None);
        assert_eq!(get(&m, &all, &b), None);
        m.insert(own_id(&a), "di-a".into());
        assert_eq!(get(&m, &all, &a).as_deref(), Some("di-a"));
        assert_eq!(get(&m, &all, &files).as_deref(), Some("di-a"));
        assert_eq!(get(&m, &all, &b), None);
        // A CA answers for another key: the old ones go, also from the session that shares it, but not the other customer's.
        m.insert(own_id(&files), "di-c".into());
        let o = |fp: &str| others(&all, |k| m.get(k).cloned(), &a, fp);
        assert_eq!(o("nuova"), [own_id(&files), own_id(&a), old_id(&a)]);
        assert_eq!(o("di-a"), [own_id(&files), old_id(&a)]);
        m.remove(&own_id(&files));
        let d = |x: &Value, fp: &str| server_with_same_identity(&all, |k| m.get(k).cloned(), x, fp);
        assert_eq!(d(&b, "di-a").as_deref(), Some("A / DC-a"));
        assert_eq!(d(&b, "altra"), None);
        assert_eq!(d(&files, "di-a"), None);
        // Even without a saved VPN (for example with an external VPN program) different groups are enough.
        let (e, f) = (x("e", "ssh", "E", ""), x("f", "ssh", "F", ""));
        m.insert(own_id(&e), "di-e".into());
        assert_eq!(get(&m, &[e.clone(), f.clone()], &f), None);
        // Which server answers is unclear only among those that count.
        assert_eq!(rival(&all, &a, |_| true).as_deref(), Some("B / DC-b"));
        assert_eq!(rival(&all, &a, |y| s(y, "folder") == "A"), None);
        assert_eq!(rival(&all[..1], &files, |_| true), None);
        let (mut g, mut h) = (e, f);
        (g["host"], h["host"]) = (json!("DC01"), json!("dc01"));
        assert_eq!(rival(&[g.clone(), h.clone()], &h, |_| true).as_deref(), Some("E / DC-e"));
        (g["host"], h["host"]) = (json!("fd00::1"), json!("[FD00::1]"));
        assert_eq!(rival(&[g, h.clone()], &h, |_| true).as_deref(), Some("E / DC-e"))
    }
}
