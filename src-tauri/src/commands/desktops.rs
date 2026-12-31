//! The remote desktops, their windows and their clipboard.

use super::{Answer, Call, R};
use crate::{
    app,
    app::{Q, clean, heavy},
    clip, desk, keyboard, rdp,
    ssh::{self, s},
    tr,
};
use serde_json::{Value, json};

pub async fn run(call: &Call<'_>) -> Answer {
    let app = app();
    let id = call.text(0);
    Ok(Some(match call.name {
        "rdp" => rdp_start(call.window, id).await?,
        "vnc" => {
            let x = app
                .store
                .get_as(id, "session")
                .filter(|x| x["kind"] == "vnc")
                .ok_or_else(|| tr!("Sessione non trovata"))?;
            let (url, token) = rdp::ticket(app, x).await?;
            json!({ "url": format!("{url}vnc/{token}") })
        }
        "vncTrust" => {
            let x = app.store.get_as(id, "session").ok_or_else(|| tr!("Sessione non trovata"))?;
            json!(
                ssh::trust(
                    app,
                    call.window,
                    &x,
                    &rdp::fingerprint(call.text(1).as_bytes()),
                    &tr!("la chiave del server VNC")
                )
                .await
            )
        }
        "vncCopy" => {
            let text = call.text(1);
            if shares(id) && text.len() < 5 << 20 {
                let text = text.to_string();
                heavy(move || clip::with(|c| c.set_text(text))).await;
            }
            Value::Null
        }
        "vncPaste" => {
            if !shares(id) {
                Value::Null
            } else {
                json!(heavy(|| clip::with(|c| c.get_text())).await.filter(|t| t.len() < 1 << 20))
            }
        }
        "clipGet" | "clipSet" if !shares(id) => Value::Null,
        "clipGet" => {
            let kind = call.text(1).to_string();
            heavy(move || clip::read(&kind)).await
        }
        "clipSet" => {
            let content = call.value(1).clone();
            heavy(move || clip::write(&content)).await;
            Value::Null
        }
        "vncLogin" => vnc_login(call.window, id, call.flag(1)).await?,
        "rdpSize" => {
            if let Some(mut x) = app.store.get_as(id, "session").filter(|x| x["kind"] == "rdp") {
                x["size"] = good_size(call.value(1));
                app.put(vec![clean(x)])?
            }
            Value::Null
        }
        "deskOpen" => {
            desk::open(app, id)?;
            Value::Null
        }
        "deskInfo" => desk::info(app, id)?,
        "deskFull" => desk::full(app, id, call.value(1)).await?,
        "deskCommand" => {
            desk::command(id, call.text(1))?;
            Value::Null
        }
        _ => return Ok(None),
    }))
}

pub fn good_size(v: &Value) -> Value {
    let ok = v.as_str().and_then(|t| t.split_once('x')).is_some_and(|(a, b)| {
        [a, b]
            .iter()
            .all(|n| (3..=4).contains(&n.len()) && !n.starts_with('0') && n.bytes().all(|c| c.is_ascii_digit()))
    });
    if ok { v.clone() } else { Value::Null }
}

/// True if this session may read and change the PC's clipboard.
fn shares(id: &str) -> bool {
    app().store.get_as(id, "session").is_none_or(|x| x["noClip"] != true)
}

async fn vnc_login(win: &str, id: &str, user: bool) -> R {
    let a = app();
    let x = a.store.get_as(id, "session").filter(|x| x["kind"] == "vnc").ok_or_else(|| tr!("Sessione non trovata"))?;
    // The saved password comes out only now: the bridge has already checked the type of security and, if there is one,
    // the server's identity.
    if x["password"].is_string() && (!user || !s(&x, "user").is_empty()) {
        return Ok(json!({ "password": x["password"], "username": x["user"] }));
    }
    let mut fields = vec![(tr!("Password"), true)];
    if user {
        fields.insert(0, (tr!("Utente"), false))
    }
    let mut r = a
        .ask(win, Q { title: tr!("Accesso a {0}", s(&x, "name")), fields, ok: tr!("Collegati"), ..Q::default() })
        .await
        .ok_or_else(|| tr!("Annullato"))?;
    let password = r.pop();
    Ok(json!({ "password": password, "username": r.pop() }))
}

async fn rdp_start(win: &str, id: &str) -> R {
    let a = app();
    let x = a.store.get_as(id, "session").filter(|x| x["kind"] == "rdp").ok_or_else(|| tr!("Sessione non trovata"))?;
    let (mut user, mut domain, mut password) =
        (s(&x, "user").to_string(), s(&x, "domain").to_string(), x["password"].as_str().map(String::from));
    if let Some((d, u)) = user.clone().split_once('\\')
        && !d.is_empty()
        && !u.is_empty()
    {
        if domain.is_empty() && d != "." {
            domain = d.into()
        }
        user = u.into()
    }
    if user.is_empty() || password.is_none() {
        let mut fields = vec![(tr!("Password"), true)];
        if user.is_empty() {
            fields.insert(0, (tr!("Utente"), false))
        }
        let mut r = a
            .ask(win, Q { title: tr!("Accesso a {0}", s(&x, "name")), fields, ok: tr!("Collegati"), ..Q::default() })
            .await
            .ok_or_else(|| tr!("Annullato"))?;
        password = r.pop();
        if let Some(u) = r.pop() {
            user = u
        }
    }
    let host = format!("{}:{}", s(&x, "host"), x["port"]);
    let (url, token) = rdp::ticket(a, x).await?;
    let layout = heavy(keyboard::layout).await;
    Ok(json!({
        "url": url,
        "token": token,
        "user": user,
        "domain": domain,
        "password": password,
        "host": host,
        "layout": layout,
    }))
}
