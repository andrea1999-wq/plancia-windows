//! Import from MobaXterm (.mxtsessions or MobaXterm.ini). The passwords aren't there: Moba doesn't export them.
use crate::{app::App, ssh::s, tr};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

pub struct Row {
    pub kind: &'static str,
    pub name: String,
    pub folder: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key: Option<String>,
    pub gateways: Vec<(String, u16, String)>,
    pub extra: Value,
}
/// MobaXterm's kinds of session Plancia knows, with their usual port.
const KINDS: [(&str, &str, u16); 9] = [
    ("0", "ssh", 22),
    ("1", "telnet", 23),
    ("2", "rsh", 513),
    ("3", "xdmcp", 177),
    ("4", "rdp", 3389),
    ("5", "vnc", 5900),
    ("6", "ftp", 21),
    ("7", "sftp", 22),
    ("8", "seriale", 1),
];
pub fn parse(text: &str) -> (Vec<Row>, Vec<String>) {
    let (mut out, mut skipped, mut folder, mut inside) = (vec![], vec![], String::new(), false);
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line.to_lowercase().starts_with("[bookmarks");
            folder.clear();
            continue;
        }
        if !inside {
            continue;
        }
        let Some((k, v)) = line.split_once('=').filter(|x| !x.0.is_empty()) else { continue };
        if k == "SubRep" {
            folder = v.trim().replace('\\', "/");
            continue;
        }
        if k == "ImgNum" {
            continue;
        }
        // The name can contain "=": the definition always starts with #icon#type%
        let hit = line.match_indices('=').find_map(|(i, _)| {
            let mut p = line[i + 1..].trim_start().strip_prefix('#')?.splitn(2, '#');
            if !p.next()?.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let (t, r) = p.next()?.split_once('%')?;
            Some((&line[..i], t, r))
        });
        let Some((name, t, rest)) = hit else {
            skipped.push(k.into());
            continue;
        };
        let f: Vec<&str> = rest.split('%').collect();
        let g = |i: usize| f.get(i).copied().unwrap_or("");
        let Some(&(_, kind, port)) = KINDS.iter().find(|x| x.0 == t).filter(|x| {
            !g(0).is_empty() && x.1 != "seriale" || g(0).to_uppercase().starts_with("COM") || g(0).starts_with("/dev/")
        }) else {
            skipped.push(name.into());
            continue;
        };
        let raw = if matches!(kind, "ssh" | "rdp" | "telnet" | "rsh" | "ftp" | "sftp") { g(2) } else { "" };
        let user = if raw.starts_with('[') && raw.ends_with(']') || raw.starts_with('<') && raw.ends_with('>') {
            ""
        } else {
            raw
        };
        let gateways = if kind == "ssh" {
            let (p, u): (Vec<_>, Vec<_>) = (g(8).split("__PIPE__").collect(), g(9).split("__PIPE__").collect());
            g(7).split("__PIPE__")
                .enumerate()
                .filter(|x| !x.1.is_empty())
                .map(|(i, h)| {
                    (
                        h.into(),
                        p.get(i).and_then(|x| x.parse().ok()).filter(|n| *n > 0).unwrap_or(22),
                        u.get(i).copied().unwrap_or("").into(),
                    )
                })
                .collect()
        } else {
            vec![]
        };
        out.push(Row {
            kind,
            name: name.trim().into(),
            folder: folder.clone(),
            host: g(0).into(),
            port: if kind == "seriale" { 1 } else { g(1).parse().ok().filter(|n| *n > 0).unwrap_or(port) },
            user: user.into(),
            key: (kind == "ssh" && !g(13).is_empty()).then(|| g(13).into()),
            gateways,
            extra: if kind == "seriale" {
                json!({ "baud": g(1).parse::<u32>().ok().filter(|n| *n >= 50).unwrap_or(115200) })
            } else {
                json!({})
            },
        })
    }
    (out, skipped)
}
/// Network path: opening it would make Windows send the user's sign-in to a computer chosen by whoever wrote the file.
/// On Windows only paths that start with a disk's letter get through: there are too many ways to say "network computer"
/// (`\\srv`, `\??\UNC`, `\\?\`, `\\.\`).
fn remote(p: &str) -> bool {
    foreign(p, cfg!(windows))
}
fn foreign(p: &str, windows: bool) -> bool {
    let b = p.as_bytes();
    let slash = |i: usize| matches!(b.get(i), Some(b'\\' | b'/'));
    if windows {
        return !(b.first().is_some_and(u8::is_ascii_alphabetic) && b.get(1) == Some(&b':') && slash(2));
    }
    p.trim_start().starts_with('\\') || p.trim_start().starts_with("//") || p.trim_start().starts_with("/\\")
}
pub fn import(app: &App, file: &Path) -> Result<Value, String> {
    let raw = std::fs::read(file).map_err(|e| e.to_string())?;
    let text = String::from_utf8(raw).unwrap_or_else(|e| e.as_bytes().iter().map(|&b| latin(b)).collect());
    let (rows, skipped) = parse(&text);
    let have = app.store.items("session");
    let mut add: Vec<Value> = vec![];
    let home = crate::term::home();
    let (mut keys, mut done, mut missing) = (HashMap::<String, String>::new(), 0, 0);
    let total = rows.len();
    let new = || uuid::Uuid::new_v4().to_string();
    for r in rows {
        let all = || have.iter().chain(add.iter().filter(|x| x["type"] == "session"));
        if all().any(|x| {
            s(x, "name") == r.name
                && s(x, "folder") == r.folder
                && s(x, "host") == r.host
                && x["kind"] == r.kind
                && s(x, "user") == r.user
        }) {
            continue;
        }
        let mut found = vec![];
        let (mut key, mut notes, mut jump) = (None, Value::Null, Value::Null);
        for (h, p, u) in &r.gateways {
            let is = |x: &Value| x["kind"] == "ssh" && s(x, "host") == h && x["port"] == *p && s(x, "user") == u;
            let old = all()
                .find(|x| is(x))
                .map(|x| x["id"].clone())
                .or_else(|| found.iter().find(|x| is(x)).map(|x| x["id"].clone()));
            jump = if let Some(o) = old {
                o
            } else {
                let id = json!(new());
                found.push(crate::app::clean(json!({
                    "id": id,
                    "type": "session",
                    "updatedAt": 0,
                    "kind": "ssh",
                    "name": tr!("Ponte {0}", h),
                    "folder": r.folder,
                    "host": h,
                    "port": p,
                    "user": u,
                    "auth": "password",
                    "jumpId": jump,
                })));
                id
            }
        }
        if let Some(k) = &r.key {
            let mut p = k
                .replace("_ProfileDir_", &home)
                .replace("_DocumentsDir_", &Path::new(&home).join("Documents").to_string_lossy())
                .replace("_DesktopDir_", &Path::new(&home).join("Desktop").to_string_lossy());
            if let Some(x) = p.strip_prefix("_CurrentDrive_") {
                p = format!("C:{}", x.trim_start_matches(':'))
            }
            key = keys.get(&p).cloned();
            if key.is_none() {
                match if remote(&p) { Err(String::new()) } else { crate::commands::sessions::read_key(Path::new(&p)) } {
                    Ok(k) => {
                        let id = s(&k, "id").to_string();
                        found.push(k);
                        keys.insert(p, id.clone());
                        key = Some(id)
                    }
                    Err(_) => {
                        missing += 1;
                        notes = json!(tr!("Chiave da reimportare: {0}", k))
                    }
                }
            }
        }
        let mut x = json!({
            "id": new(),
            "type": "session",
            "updatedAt": 0,
            "kind": r.kind,
            "name": r.name,
            "folder": r.folder,
            "host": r.host,
            "port": r.port,
            "user": r.user,
            "auth": if key.is_some() { "key" } else { "password" },
            "keyId": key,
            "jumpId": jump,
            "notes": notes,
        });
        for (k, v) in r.extra.as_object().unwrap() {
            x[k] = v.clone()
        }
        add.extend(found);
        add.push(crate::app::clean(x));
        done += 1
    }
    if !add.is_empty() {
        app.put(add)?
    }
    Ok(json!({ "done": done, "skipped": skipped.len(), "already": total - done, "missingKeys": missing }))
}
/// Windows-1252: old exports aren't in UTF-8.
fn latin(b: u8) -> char {
    const H: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    if (0x80..0xa0).contains(&b) { H[b as usize - 0x80] } else { b as char }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_paths() {
        for p in ["\\\\srv\\x\\k.pem", "//srv/x", "/\\srv/x"] {
            assert!(remote(p), "{p}")
        }
        for p in ["C:\\k.pem", "/home/a/k", "k"] {
            assert!(!foreign(p, false), "{p}")
        }
        for p in [
            "\\??\\UNC\\srv\\x\\k.pem",
            "\\\\?\\UNC\\srv\\x",
            "\\\\.\\UNC\\srv",
            "\\\\srv\\x",
            "//srv/x",
            "/\\srv/x",
            " \\\\srv\\x",
            "\\k",
            "/k",
            "k",
            "C:k",
            "",
            "UNC:\\x",
        ] {
            assert!(foreign(p, true), "{p}")
        }
        for p in ["C:\\k.pem", "d:/chiavi/k"] {
            assert!(!foreign(p, true), "{p}")
        }
    }
    #[test]
    fn export() {
        let (r, k) = parse(
            "[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\npve=#109#0%10.0.0.1%22%root%%-1%-1%%jump.it%2222%bob%0%0%0%_ProfileDir_\\k.pem%%-1#MobaFont%10\r\n[Bookmarks_1]\r\nSubRep=Clienti\\Rossi\r\nsrv=a b=#91#4%win.local%3389%[adm]%0#x\r\nvnc=#128#5%1.1.1.1%5901%#x\r\nboh=#1#99%x\r\n",
        );
        assert_eq!((r.len(), k), (3, vec!["boh".to_string()]));
        assert_eq!(r[0].gateways, [("jump.it".into(), 2222, "bob".into())]);
        assert_eq!(r[0].key.as_deref(), Some("_ProfileDir_\\k.pem"));
        assert_eq!((&*r[1].name, &*r[1].folder, &*r[1].user, r[1].kind), ("srv=a b", "Clienti/Rossi", "", "rdp"));
        assert_eq!((r[2].kind, r[2].port), ("vnc", 5901));
        assert_eq!(latin(0x80), '€')
    }
}
