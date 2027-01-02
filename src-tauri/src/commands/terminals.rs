//! The tabs: terminals, panels of a server, the same command on more servers, the clipboard.

use super::{Answer, Call, R, new_id, tab};
use crate::{
    ai, app,
    app::{heavy, invalid},
    clip, exec, ext, lines, mirror, mon,
    risk::{self, classify, hidden},
    ssh::s,
    term::{self, Op},
    tr,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::atomic::Ordering::SeqCst, time::Duration};
use tauri_plugin_opener::OpenerExt;

pub async fn run(call: &Call<'_>) -> Answer {
    let app = app();
    let id = call.text(0);
    Ok(Some(match call.name {
        "openSsh" => {
            let (c, r) = call.size(2);
            let i = call.args.get(4).filter(|x| x.is_object()).map(|x| (s(x, "run"), s(x, "name")));
            if i.is_some_and(|i| i.0.is_empty() || i.1.is_empty() || hidden(i.1)) {
                return Err(invalid());
            }
            term::open_ssh(app, id.to_string(), call.text(1), c, r, i)
                .await
                .inspect_err(|e| ai::not_opened(app, id, e))?;
            Value::Null
        }
        // Server status: the second one asks for the processes too (dashboard open).
        "monStart" => {
            if let Some(t) = tab(id) {
                if t.kind == "ssh" {
                    mon::start(app, &t, if call.flag(1) { mon::What::Detail } else { mon::What::Base })
                }
            }
            Value::Null
        }
        "monStop" => {
            if let Some(t) = tab(id) {
                t.mons.stop(if call.flag(1) { mon::What::Detail } else { mon::What::Base })
            }
            Value::Null
        }
        // A server's panels: reads and actions, in the tab's connection. "wake" turns on a machine that is off.
        "peek" => {
            let t = tab(id).ok_or_else(|| tr!("Sessione disconnessa"))?;
            exec::read(&t, call.text(1), call.number(2).unwrap_or(60)).await?
        }
        "act" => {
            let t = tab(id).ok_or_else(|| tr!("Sessione disconnessa"))?;
            exec::run_action(app, &t, call.value(1)).await?
        }
        "wake" => {
            exec::wake(app, id).await?;
            Value::Null
        }
        "openLocal" => {
            let (c, r) = call.size(1);
            term::open_local(app, id.to_string(), c, r, call.text(3))?;
            Value::Null
        }
        "write" => {
            if let Some(t) = tab(id)
                && !t.send(Op::Write(call.text(1).into()))
                && t.alive.load(SeqCst)
            {
                app.send(
                    "main",
                    "notice",
                    json!({
                        "message": tr!("{0} non sta ricevendo: il testo incollato non è partito", t.name),
                        "bad": true,
                    }),
                )
            }
            Value::Null
        }
        "resize" => {
            let (c, r) = call.size(1);
            if let Some(t) = tab(id) {
                t.send(Op::Resize(c, r));
            }
            Value::Null
        }
        "close" => {
            ai::not_opened(app, id, "scheda chiusa");
            app.screens.lock().unwrap().remove(id);
            app.unhold_tab(id);
            tokio::join!(app.drops.finish(Some(id)), app.jobs.finish(Some(id)));
            let t = app.tabs.lock().unwrap().remove(id);
            if let Some(t) = t {
                ai::drop_tab(app, id);
                t.close().await
            }
            Value::Null
        }
        "openSession" => {
            let (c, r) = call.size(2);
            lines::open(app, id.to_string(), call.text(1), c, r).await?;
            Value::Null
        }
        "openFiles" => {
            term::open_files(app, id.to_string(), call.text(1)).await?;
            Value::Null
        }
        "openExternal" => {
            ext::open(app, id).await?;
            Value::Null
        }
        "serialPorts" => json!(heavy(lines::ports).await),
        "wslList" => json!(lines::distros().await),
        "copy" => {
            let text = call.text(0);
            if text.len() >= 5 << 20 {
                return Err(tr!("È troppo testo per gli appunti: il massimo è {0} MB", 5));
            }
            let text = text.to_string();
            json!(heavy(move || clip::with(|c| c.set_text(text))).await.is_some())
        }
        // Linux has a second clipboard with what was marked last, for the middle button.
        "marked" => {
            let text = call.text(0).to_string();
            if text.len() < 5 << 20 {
                heavy(move || clip::mark(text)).await
            }
            Value::Null
        }
        // With a second value: what was marked last in this window, unless the system knows better.
        "paste" => {
            let text = match call.value(1).as_str().map(String::from) {
                Some(here) => heavy(move || clip::marked().unwrap_or(here)).await,
                None => heavy(|| clip::with(|c| c.get_text())).await.unwrap_or_default(),
            };
            paste(text, call.flag(0)).await?
        }
        "openUrl" => {
            let url = call.text(0);
            if url.starts_with("https://") || url.starts_with("http://") {
                app.h.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())?
            }
            Value::Null
        }
        "multi" => multi(call.value(0), call.text(1), call.flag(2), call.text(3))?,
        _ => return Ok(None),
    }))
}

/// The same command on several open sessions. It runs only where the terminal is idle at an empty prompt. `run`: name
/// of this send, given by the window: this way it recognises the results that arrive before the answer.
fn multi(ids: &Value, command: &str, backup: bool, run: &str) -> R {
    let a = app();
    let command = command.trim().to_string();
    if command.is_empty() || command.chars().count() > 8000 || hidden(&command) {
        return Err(tr!("Il comando è vuoto o contiene caratteri invisibili"));
    }
    let risk = classify(&command);
    if risk == "pericoloso" && !backup {
        return Err(tr!("Comando rischioso: conferma prima di avere un backup o uno snapshot"));
    }
    let ids: BTreeSet<&str> = ids.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let list: Vec<_> = ids.into_iter().filter_map(tab).filter(|t| t.kind == "ssh" && t.alive.load(SeqCst)).collect();
    if list.is_empty() {
        return Err(tr!("Scegli almeno un server"));
    }
    let run = if (1..=64).contains(&run.len()) { run.into() } else { new_id() };
    let n = list.len();
    for t in list {
        a.audit.add(json!({
            "client": "utente",
            "host": t.host,
            "action": format!("invio a {n} server"),
            "command": risk::logged(&command),
            "risk": risk,
        }));
        let (run, id) = (run.clone(), t.id.clone());
        let tell = move |state: &str, out: &str| {
            a.send("main", "multi", json!({ "run": run, "tabId": id, "state": state, "output": out }))
        };
        tell("corso", "");
        let command = command.clone();
        tokio::spawn(async move {
            if let Err(e) = mirror::fresh(&t).await {
                return tell("errore", &e);
            }
            match mirror::begin(&t, &command) {
                Err(e) => tell("errore", &e),
                Ok(p) => {
                    let (o, end) = mirror::finish(&t, p, Duration::from_secs(300)).await;
                    let o = o.split_once('\n').map_or("", |x| x.1);
                    let cut = o.char_indices().rev().nth(19999).map_or(0, |x| x.0);
                    tell(if end { "fatto" } else { "lungo" }, &o[cut..])
                }
            }
        });
    }
    Ok(json!(run))
}

async fn paste(text: String, bracketed: bool) -> R {
    let t: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| matches!(c, '\t' | '\n') || !c.is_control())
        .collect();
    let l: Vec<&str> = t.trim_end().split('\n').collect();
    let n = l.len();
    if !bracketed && (n > 1 || t.ends_with('\n')) {
        let first: String = l.iter().take(12).copied().collect::<Vec<_>>().join("\n").chars().take(1200).collect();
        let more = if n > 12 { tr!("\n… altre {0} righe", n - 12) } else { String::new() };
        if !app()
            .confirm(
                if n > 1 { tr!("Incollare {0} righe?", n) } else { tr!("Incollare anche l'Invio?") },
                tr!("Il server le eseguirà subito.\n\n{0}{1}", first, more),
                tr!("Incolla"),
                false,
            )
            .await
        {
            return Ok(json!(""));
        }
    }
    Ok(json!(t))
}
