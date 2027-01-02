//! Tunnels and VPNs.

use super::{Answer, Call, R, bad_host, dialogs::pick, new_id, port, text};
use crate::{
    app,
    app::{clean, invalid, test},
    ssh::s,
    tr, tunnels, vault, vpn, vpnconf,
};
use serde_json::{Value, json};
use std::path::Path;
use tauri_plugin_opener::OpenerExt;

pub async fn run(call: &Call<'_>) -> Answer {
    let app = app();
    let id = call.text(0);
    let data = call.value(0);
    Ok(Some(match call.name {
        "tunnelSave" => tunnel_save(data)?,
        "tunnelDelete" => {
            app.tunnels.stop(app, id);
            app.remove(id)?;
            Value::Null
        }
        "tunnelStart" => {
            tunnels::start(app, id).await?;
            Value::Null
        }
        "tunnelStop" => {
            app.tunnels.stop(app, id);
            Value::Null
        }
        "tunnelOpen" => {
            if let Some(t) = app.store.get_as(id, "tunnel").filter(|t| t["kind"] == "locale") {
                let web = if [443, 4443, 8006, 8443, 9443, 10443].contains(&t["port"].as_u64().unwrap_or(0)) {
                    "https"
                } else {
                    "http"
                };
                app.h
                    .opener()
                    .open_url(format!("{web}://127.0.0.1:{}/", t["listenPort"]), None::<&str>)
                    .map_err(|e| e.to_string())?
            }
            Value::Null
        }
        "vpnImport" => {
            match pick(tr!("Scegli il profilo VPN"), false, Some((tr!("WireGuard o OpenVPN"), &["conf", "ovpn"]))).await
            {
                Some(f) => vpn_import(&f)?,
                None => Value::Null,
            }
        }
        "vpnHeadscale" => {
            let (server, key, name) = (
                vpnconf::headscale_url(&text(&data["server"], 300)?)?,
                text(&data["password"], 300)?,
                text(&data["name"], 500)?,
            );
            let secret = vault::hex::<32>()?;
            vpnconf::headscale(&server, &secret, &key, "")?;
            let show = server.strip_prefix("https://").unwrap_or(&server);
            let id = new_id();
            app.put(vec![clean(json!({
                "id": id,
                "type": "vpn",
                "updatedAt": 0,
                "kind": "headscale",
                "name": if name.is_empty() { show } else { &name },
                "server": show,
                "config": secret,
                "password": if key.is_empty() { Value::Null } else { json!(key) },
            }))])?;
            json!(id)
        }
        "vpnSave" => {
            let old = app.store.get_as(s(data, "id"), "vpn").ok_or_else(|| tr!("VPN non trovata"))?;
            let mut n = old.clone();
            let (name, user) = (text(&data["name"], 500)?, text(&data["user"], 500)?);
            let opt = |t: String| if t.is_empty() { Value::Null } else { json!(t) };
            if !name.is_empty() {
                n["name"] = json!(name)
            }
            n["user"] = if old["login"] == true { opt(user) } else { Value::Null };
            if let Some(password) = data["password"].as_str() {
                if password.chars().count() > 500 {
                    return Err(invalid());
                }
                if old["kind"] == "headscale" {
                    vpnconf::headscale(s(&old, "server"), s(&old, "config"), password.trim(), "")?;
                }
                n["password"] = opt(if old["kind"] == "headscale" { password.trim() } else { password }.into())
            }
            n["split"] = if old["kind"] == "openvpn" && data["split"] == true { json!(true) } else { Value::Null };
            n["always"] = if data["always"] == true { json!(true) } else { Value::Null };
            if ["user", "password", "split"].iter().any(|k| n[*k] != old[*k]) {
                app.vpns.stop(app, s(&old, "id"))
            }
            app.put(vec![clean(n)])?;
            Value::Null
        }
        "vpnDelete" => {
            if let Some(x) = app.store.items("session").iter().find(|x| x["vpnId"] == id) {
                return Err(tr!("Usata dalla sessione \"{0}\": toglila prima da lì", s(x, "name")));
            }
            let mesh = app.store.get_as(id, "vpn").is_some_and(|x| x["kind"] == "headscale");
            app.vpns.stop(app, id);
            app.remove(id)?;
            if mesh {
                app.vpns.wait_all_closed().await;
                let _ = std::fs::remove_dir_all(app.places.headscale(id));
            }
            Value::Null
        }
        "vpnStart" => {
            vpn::start(app, id).await?;
            Value::Null
        }
        "vpnStop" => {
            app.vpns.stop(app, id);
            Value::Null
        }
        "testVpn" if test("PLANCIA_TEST").is_some() => vpn_import(Path::new(call.text(0)))?,
        _ => return Ok(None),
    }))
}

fn tunnel_save(v: &Value) -> R {
    let a = app();
    let (kind, dynamic) = (s(v, "kind"), s(v, "kind") == "dinamico");
    if !["locale", "remoto", "dinamico"].contains(&kind) {
        return Err(tr!("Tipo di tunnel non valido"));
    }
    if a.store.get_as(s(v, "sessionId"), "session").is_none_or(|x| x["kind"] != "ssh") {
        return Err(tr!("Scegli il server SSH da cui passare"));
    }
    let host = if dynamic { String::new() } else { text(&v["host"], 500)? };
    if !dynamic && bad_host(&host) {
        return Err(tr!("Indirizzo di destinazione non valido"));
    }
    let num = |k: &str, what: String| port(&v[k]).ok_or_else(|| tr!("{0} non valida", what));
    let listen = num("listenPort", if kind == "remoto" { tr!("Porta sul server") } else { tr!("Porta su questo PC") })?;
    let to = if dynamic { 0 } else { num("port", tr!("Porta di destinazione"))? };
    let id = a.store.get_as(s(v, "id"), "tunnel").map_or_else(new_id, |o| s(&o, "id").into());
    let name = text(&v["name"], 500)?;
    let name = if !name.is_empty() {
        name
    } else if dynamic {
        tr!("Proxy")
    } else {
        format!("{host}:{to}")
    };
    a.tunnels.stop(a, &id);
    a.put(vec![json!({
        "id": id,
        "type": "tunnel",
        "updatedAt": 0,
        "kind": kind,
        "sessionId": v["sessionId"],
        "listenPort": listen,
        "host": host,
        "port": to,
        "name": name,
        "auto": v["auto"] == true,
    })])?;
    Ok(json!(id))
}

/// Reads a profile: WireGuard is recognised by [Interface]. The files mentioned by an .ovpn are taken only from its own
/// folder.
fn vpn_import(f: &Path) -> R {
    let small = |f: &Path| -> Result<Vec<u8>, String> {
        let e = |e: std::io::Error| e.to_string();
        if std::fs::metadata(f).map_err(e)?.len() > 512 << 10 {
            return Err(tr!("File troppo grande per un profilo VPN"));
        }
        std::fs::read(f).map_err(e)
    };
    let t = String::from_utf8_lossy(&small(f)?).into_owned();
    let (id, dir) = (new_id(), f.parent().unwrap_or(Path::new("")).to_path_buf());
    let file = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name =
        file.rsplit_once('.').filter(|x| ["conf", "ovpn"].contains(&&*x.1.to_lowercase())).map_or(&*file, |x| x.0);
    let mut v = json!({ "id": id, "type": "vpn", "updatedAt": 0, "name": name });
    let mut removed = vec![];
    if t.lines().any(|l| l.trim().eq_ignore_ascii_case("[interface]")) {
        let w = vpnconf::parse_wg(&t)?;
        let script = |l: &str| {
            let k = l.split('=').next().unwrap().trim().to_lowercase();
            ["preup", "predown", "postup", "postdown"].contains(&&*k)
        };
        v["kind"] = json!("wireguard");
        v["server"] = json!(w.peers.iter().find_map(|p| p.endpoint.clone()));
        v["config"] = json!(t.lines().filter(|l| !script(l)).collect::<Vec<_>>().join("\n"))
    } else {
        let o = vpnconf::clean_ovpn(&t, |n| {
            let n = Path::new(n);
            let q = if n.is_absolute() { n.to_path_buf() } else { dir.join(n) };
            let base = q.file_name().unwrap_or_default().to_os_string();
            if q.parent() != Some(&*dir) || base.is_empty() {
                return Err(tr!(
                    "Il profilo usa un file di un'altra cartella: {0}. Copialo accanto al profilo",
                    n.display()
                ));
            }
            if !q.is_file() {
                return Err(tr!("Manca il file {0}: mettilo accanto al profilo", base.to_string_lossy()));
            }
            small(&q)
        })?;
        for (k, x) in [
            ("kind", json!("openvpn")),
            ("server", json!(o.server)),
            ("config", json!(o.config)),
            ("login", if o.login { json!(true) } else { Value::Null }),
            ("user", json!(o.user)),
            ("password", json!(o.password)),
        ] {
            v[k] = x
        }
        removed = o.removed
    }
    app().put(vec![clean(v)])?;
    Ok(json!({ "id": id, "removed": removed }))
}
