//! What is kept in the archive: sessions, groups, keys and commands to reuse.

use super::{Answer, Call, NOTHING, R, bad_host, desktops::good_size, dialogs::pick, new_id, port, text};
use crate::{
    app,
    app::{clean, invalid, test},
    exec, moba,
    risk::hidden,
    ssh::{self, s},
    tr,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

pub async fn run(call: &Call<'_>) -> Answer {
    let app = app();
    let id = call.text(0);
    let data = call.value(0);
    Ok(Some(match call.name {
        "sessionSave" => session_save(data)?,
        "sessionMove" => {
            let mut x = app.store.get_as(id, "session").ok_or_else(|| tr!("Sessione non trovata"))?;
            let (to, from) = (group_path(call.text(1)), s(&x, "folder").to_string());
            if to != from {
                x["folder"] = json!(to);
                let mut l = vec![x];
                l.extend(group_items([to, from]));
                app.put(l)?
            }
            Value::Null
        }
        // First value empty = new group.
        "groupSave" => {
            let (from, to) = (group_path(call.text(0)), group_path(call.text(1)));
            if to.is_empty() {
                return Err(tr!("Scrivi il nome del gruppo"));
            }
            if from != to {
                if from.is_empty() {
                    let l = group_items([to.clone()]);
                    if !l.is_empty() {
                        app.put(l)?
                    }
                } else if inside(&to, &from) {
                    return Err(tr!("Un gruppo non può stare dentro se stesso"));
                } else {
                    regroup(&from, &to, true)?
                }
            }
            if let Some(c) = call.args.get(2).and_then(Value::as_str) {
                colour(&to, c)?
            }
            Value::Null
        }
        "groupDelete" => {
            let g = group_path(call.text(0));
            if g.is_empty()
                || !app
                    .confirm(
                        tr!("Eliminare il gruppo {0}?", g),
                        tr!("I server non si cancellano: passano al gruppo superiore."),
                        tr!("Elimina"),
                        true,
                    )
                    .await
            {
                return Ok(Some(json!(false)));
            }
            regroup(&g, g.rsplit_once('/').map_or("", |x| x.0), false)?;
            json!(true)
        }
        "sessionDelete" => {
            if let Some(t) = app.store.items("tunnel").iter().find(|t| t["sessionId"] == id) {
                return Err(tr!("Usata dal tunnel \"{0}\": elimina prima quello", s(t, "name")));
            }
            app.remove(id)?;
            Value::Null
        }
        "keyImport" => {
            let Some(f) = pick(tr!("Scegli la chiave privata"), false, None).await else { return NOTHING };
            let k = read_key(&f)?;
            let id = k["id"].clone();
            app.put(vec![k])?;
            id
        }
        "keyDelete" => {
            if app.store.items("session").iter().any(|x| x["keyId"] == id && x["auth"] == "key") {
                return Err(tr!("La chiave è usata da almeno una sessione"));
            }
            app.remove(id)?;
            Value::Null
        }
        "snippetSave" => {
            let command = text(&data["command"], 8000)?.replace("\r\n", "\n").replace('\r', "\n");
            if command.is_empty() {
                return Err(tr!("Scrivi il comando"));
            }
            if hidden(&command) {
                return Err(tr!("Il comando contiene caratteri invisibili"));
            }
            let id = app.store.get_as(s(data, "id"), "snippet").map_or_else(new_id, |o| s(&o, "id").into());
            let name = text(&data["name"], 500)?;
            let name = if name.is_empty() { command.lines().next().unwrap().chars().take(60).collect() } else { name };
            app.put(vec![json!({
                "id": id,
                "type": "snippet",
                "updatedAt": 0,
                "name": name,
                "folder": text(&data["folder"], 500)?,
                "command": command,
            })])?;
            json!(id)
        }
        "snippetDelete" => {
            app.remove(id)?;
            Value::Null
        }
        "importMoba" => match pick(
            tr!("Scegli l'export di MobaXterm"),
            false,
            Some(("MobaXterm".into(), &["mxtsessions", "ini", "moba"])),
        )
        .await
        {
            Some(f) => moba::import(app, &f)?,
            None => Value::Null,
        },
        "testImport" if test("PLANCIA_TEST").is_some() => moba::import(app, Path::new(call.text(0)))?,
        _ => return Ok(None),
    }))
}

/// "Lavoro / Italia/" → "Lavoro/Italia"
pub fn group_path(v: &str) -> String {
    v.split('/').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("/")
}

pub fn inside(p: &str, g: &str) -> bool {
    p == g || p.strip_prefix(g).is_some_and(|r| r.starts_with('/'))
}

fn group_items(paths: impl IntoIterator<Item = String>) -> Vec<Value> {
    paths
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|p| !p.is_empty() && app().store.get(&format!("gruppo:{p}")).is_none())
        .map(|p| json!({ "id": format!("gruppo:{p}"), "type": "gruppo", "updatedAt": 0, "path": p }))
        .collect()
}

/// Moves everything in a group: used to rename it and to delete it (the servers are never deleted).
fn regroup(from: &str, to: &str, keep: bool) -> Result<(), String> {
    let mv = |p: &str| format!("{to}{}", &p[from.len()..]).trim_start_matches('/').to_string();
    let old: Vec<Value> = app().store.items("gruppo").into_iter().filter(|g| inside(s(g, "path"), from)).collect();
    let mut now: Vec<Value> =
        app().store.items("session").into_iter().filter(|x| inside(s(x, "folder"), from)).collect();
    for x in &mut now {
        x["folder"] = json!(mv(s(x, "folder")))
    }
    let mut next: BTreeSet<String> =
        old.iter().map(|g| mv(s(g, "path"))).chain(now.iter().map(|x| s(x, "folder").to_string())).collect();
    if keep {
        next.insert(to.into());
    }
    let mut new = group_items(next.clone());
    for n in &mut new {
        if let Some(g) = old
            .iter()
            .find(|g| (keep || s(g, "path") != from) && mv(s(g, "path")) == s(n, "path") && g["color"].is_string())
        {
            n["color"] = g["color"].clone()
        }
    }
    now.extend(new);
    if !now.is_empty() {
        app().put(now)?
    }
    for g in old {
        if !next.contains(s(&g, "path")) {
            app().remove(s(&g, "id"))?
        }
    }
    Ok(())
}

/// Names of the colours: the tints are in src/shared/colors.ts.
const COLOURS: [&str; 8] = ["rosso", "arancio", "giallo", "verde", "acqua", "blu", "viola", "rosa"];

/// Empty = no colour of its own: it takes that of the group that contains it.
fn colour(path: &str, c: &str) -> Result<(), String> {
    if !c.is_empty() && !COLOURS.contains(&c) {
        return Err(invalid());
    }
    let Some(mut g) = app().store.get_as(&format!("gruppo:{path}"), "gruppo") else { return Ok(()) };
    if s(&g, "color") == c {
        return Ok(());
    }
    if c.is_empty() {
        g.as_object_mut().unwrap().shift_remove("color");
    } else {
        g["color"] = json!(c)
    }
    app().put(vec![g])
}

/// Kinds of session with their usual port.
const KINDS: [(&str, u16); 14] = [
    ("ssh", 22),
    ("sftp", 22),
    ("mosh", 22),
    ("rdp", 3389),
    ("vnc", 5900),
    ("xdmcp", 177),
    ("telnet", 23),
    ("rsh", 513),
    ("seriale", 1),
    ("wsl", 1),
    ("ftp", 21),
    ("s3", 443),
    ("browser", 443),
    ("", 0),
];

/// The fields of each kind, checked: what isn't needed isn't saved.
fn extras(kind: &str, v: &Value) -> R {
    let one = |k: &str, l: &[&str]| {
        let x = s(v, k);
        if l.contains(&x) { json!(x) } else { Value::Null }
    };
    let word = |k: &str| text(&v[k], 500).map(|t| if t.is_empty() { Value::Null } else { json!(t) });
    let baud = match &v["baud"] {
        Value::Null => Some(115200),
        x => x.as_u64().or_else(|| x.as_str()?.trim().parse().ok()).filter(|n| (50..=4_000_000).contains(n)),
    };
    if kind == "seriale" && baud.is_none() {
        return Err(tr!("Velocità non valida"));
    }
    let line = s(v, "line");
    let b = line.as_bytes();
    let line = b.len() == 3 && (b'5'..=b'8').contains(&b[0]) && b"NEO".contains(&b[1]) && b"12".contains(&b[2]);
    Ok(json!({
        "baud": if kind == "seriale" { json!(baud) } else { Value::Null },
        "line": if kind == "seriale" && line { v["line"].clone() } else { Value::Null },
        "flow": if kind == "seriale" { one("flow", &["rts", "xon"]) } else { Value::Null },
        "tls": match kind { "ftp" => one("tls", &["implicit", "none"]), "s3" => one("tls", &["none"]), _ => Value::Null },
        "region": if kind == "s3" { word("region")? } else { Value::Null },
        "bucket": if kind == "s3" { word("bucket")? } else { Value::Null },
        "url": Value::Null,
    }))
}

fn session_save(v: &Value) -> R {
    let a = app();
    let old = a.store.get_as(s(v, "id"), "session");
    let kind = KINDS.iter().find(|k| k.0 == s(v, "kind") && k.1 > 0).map_or("ssh", |k| k.0);
    let (rdp, ssh) = (kind == "rdp", matches!(kind, "ssh" | "sftp" | "mosh"));
    let mut more = extras(kind, v)?;
    let (mut host, mut port) = (text(&v["host"], 500)?, port(&v["port"]));
    match kind {
        "browser" => {
            let t = text(&v["url"], 2000)?;
            let u = reqwest::Url::parse(&if t.contains("://") { t } else { format!("https://{t}") })
                .ok()
                .filter(|u| ["http", "https"].contains(&u.scheme()) && u.host_str().is_some())
                .ok_or_else(|| tr!("Indirizzo della pagina non valido"))?;
            host = u.host_str().unwrap().into();
            port = u.port_or_known_default();
            more["url"] = json!(u.as_str())
        }
        "seriale" => {
            port = Some(1);
            if host.is_empty() || host.contains(char::is_whitespace) {
                return Err(tr!("Scegli la porta seriale"));
            }
        }
        "wsl" => {
            port = Some(1);
            if host.is_empty() {
                host = "wsl".into()
            }
            if host.starts_with('-') || hidden(&host) {
                return Err(invalid());
            }
        }
        _ => {
            if bad_host(&host) {
                return Err(tr!("Indirizzo del server non valido"));
            }
        }
    }
    let port = port.ok_or_else(|| tr!("Porta non valida"))?;
    let id = old.as_ref().map_or_else(new_id, |o| s(o, "id").into());
    let folder = group_path(&text(&v["folder"], 500)?);
    let name = text(&v["name"], 500)?;
    let opt = |t: String| if t.is_empty() { Value::Null } else { json!(t) };
    let flag = |on: bool| if on { json!(true) } else { Value::Null };
    let password = match &v["password"] {
        Value::Null => old.as_ref().map_or(Value::Null, |o| o["password"].clone()),
        Value::String(p) if p.is_empty() => Value::Null,
        Value::String(p) if p.chars().count() <= 500 => json!(p),
        _ => return Err(invalid()),
    };
    let mac = match text(&v["mac"], 40)? {
        t if t.is_empty() => Value::Null,
        t => json!(exec::mac_text(
            exec::mac(&t).ok_or_else(|| tr!("Indirizzo MAC non valido: per esempio aa:bb:cc:dd:ee:ff"))?
        )),
    };
    // It starts from the earlier entry: the fields of newer versions aren't lost.
    let mut n = old.unwrap_or_else(|| json!({ "id": id, "type": "session" }));
    let auth = if ssh && ["key", "agent"].contains(&s(v, "auth")) { s(v, "auth") } else { "password" };
    let no_jump = s(v, "jumpId") == id || matches!(kind, "mosh" | "xdmcp" | "wsl" | "seriale");
    let with_vpn = !matches!(kind, "wsl" | "seriale") && a.store.get_as(s(v, "vpnId"), "vpn").is_some();
    let fields = json!({
        "updatedAt": 0,
        "kind": kind,
        "name": if name.is_empty() { host.clone() } else { name },
        "folder": folder,
        "host": host,
        "port": port,
        "user": text(&v["user"], 500)?,
        "domain": opt(text(&v["domain"], 500)?),
        "auth": auth,
        "keyId": opt(text(&v["keyId"], 500)?),
        "jumpId": if no_jump { Value::Null } else { opt(text(&v["jumpId"], 500)?) },
        "vpnId": if with_vpn { v["vpnId"].clone() } else { Value::Null },
        "notes": opt(text(&v["notes"], 5000)?),
        "password": password,
        "legacy": flag(v["legacy"] == true),
        "tmux": flag(kind == "ssh" && v["tmux"] == true),
        "mac": mac,
        "x11": flag(kind == "ssh" && v["x11"] == true),
        "x11Clipboard": flag(kind == "ssh" && v["x11"] == true && v["x11Clipboard"] == true),
        "size": if rdp { good_size(&v["size"]) } else { Value::Null },
    });
    for (k, x) in fields.as_object().unwrap().iter().chain(more.as_object().unwrap()) {
        n[k] = x.clone()
    }
    n["noClip"] = flag(matches!(kind, "rdp" | "vnc") && v["noClip"] == true);
    let mut all = vec![clean(n)];
    all.extend(group_items([folder]));
    a.put(all)?;
    Ok(json!(id))
}

pub fn read_key(f: &Path) -> Result<Value, String> {
    if std::fs::metadata(f).map_err(|e| e.to_string())?.len() > 65536 {
        return Err(tr!("Il file non sembra una chiave SSH"));
    }
    let t = std::fs::read_to_string(f).map_err(|_| tr!("Il file non sembra una chiave SSH"))?;
    if ["ssh-", "ecdsa-", "---- BEGIN SSH2 PUBLIC"].iter().any(|p| t.trim_start().starts_with(p)) {
        return Err(tr!("Questa è la chiave pubblica: serve quella privata"));
    }
    if !ssh::locked(&t) {
        ssh::load_key(&t, None).map_err(|_| tr!("Il file non è una chiave privata SSH riconosciuta"))?;
    }
    Ok(json!({
        "id": new_id(),
        "type": "key",
        "updatedAt": 0,
        "name": f.file_name().unwrap_or_default().to_string_lossy(),
        "privateKey": t,
    }))
}
