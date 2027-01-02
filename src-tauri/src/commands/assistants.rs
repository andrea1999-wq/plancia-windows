//! The assistants: what they may do, and the log of what they did.

use super::{
    Answer, Call,
    dialogs::{pick, save_as},
    tab,
};
use crate::{ai, app, app::invalid, mcp, store, tr, vault};
use serde_json::{Value, json};
use std::sync::atomic::Ordering::SeqCst;

pub async fn run(call: &Call<'_>) -> Answer {
    let app = app();
    let id = call.text(0);
    Ok(Some(match call.name {
        "mcpSet" => {
            let on = call.flag(0);
            if on
                && !app
                    .confirm(
                        tr!("Aprire Plancia ad altri programmi AI?"),
                        tr!("I programmi collegati potranno usare i permessi che imposti qui, senza altre conferme. L’accesso è limitato alle sessioni SSH con AI attiva; il terminale può contenere testo già presente."),
                        tr!("Apri"),
                        false,
                    )
                    .await
            {
                return Ok(Some(json!(false)));
            }
            app.set(|o| {
                o.insert("mcp".into(), json!(on));
            })?;
            mcp::apply(app).await?;
            app.audit
                .add(json!({ "client": "utente", "host": "", "action": if on { "MCP acceso" } else { "MCP spento" } }));
            app.push();
            json!(on)
        }
        "mcpPermission" => {
            let name = call.text(0);
            if call.window != "main" || !matches!(name, "list" | "terminal" | "status") {
                return Err(invalid());
            }
            let on = call.args.get(1).and_then(Value::as_bool).ok_or_else(invalid)?;
            app.set(|o| {
                let set = o.entry("mcpPermissions".to_owned()).or_insert(Value::Null);
                let mut perms = mcp::Permissions::from_settings(&json!({ "mcpPermissions": set })).json();
                perms[name] = json!(on);
                *set = perms;
            })?;
            app.audit.add(
                json!({ "client": "utente", "host": "", "action": "permesso MCP", "outcome": format!("{name}: {on}") }),
            );
            app.push();
            json!(on)
        }
        "mcpSetup" => mcp::setup(app),
        "aiDirPick" => {
            if let Some(f) = pick(String::new(), true, None).await {
                app.set(|o| {
                    o.insert("aiDir".into(), json!(f));
                })?;
                app.push()
            }
            Value::Null
        }
        "openAgent" => {
            let (c, r) = call.size(2);
            ai::open(app, id.to_string(), call.text(1), c, r).await?;
            Value::Null
        }
        "ai" => {
            let on = call.flag(1);
            let Some(t) = tab(id).filter(|t| t.kind == "ssh") else { return Ok(Some(json!(false))) };
            let was = t.ai.load(SeqCst);
            let log = |x: &str| app.audit.add(json!({ "client": "utente", "host": t.host, "action": x }));
            if on && !was {
                if !app
                    .confirm(
                        tr!("Accendere l'AI su {0}?", t.name),
                        tr!("L'AI (Claude Code, Codex o un programma collegato con MCP) potrà leggere questo terminale, compreso quello che è già scritto sopra. Il testo letto viene inviato a chi fornisce l'AI, per esempio Anthropic o OpenAI.\n\nOgni comando dovrai comunque approvarlo tu."),
                        tr!("Accendi AI"),
                        false,
                    )
                    .await
                {
                    return Ok(Some(json!(false)));
                }
                log("AI accesa")
            } else if !on && was {
                log("AI spenta");
                ai::drop_tab(app, id)
            }
            t.used.store(vault::now(), SeqCst);
            t.ai.store(on, SeqCst);
            json!(on)
        }
        "decide" => {
            ai::decide(app, id, call.value(1)).await?;
            Value::Null
        }
        "audit" => {
            let mut l = app.audit.rows();
            l.reverse();
            l.truncate(1000);
            json!({ "rows": l, "broken": app.audit.verify(), "lost": app.audit.lost(), "waiting": app.audit.waiting() })
        }
        "auditExport" => {
            let Some(f) = save_as(format!("registro-ai-{}.csv", store::day(vault::now())), None).await else {
                return Ok(Some(json!(false)));
            };
            store::write_private(&f, app.audit.csv().as_bytes()).map_err(|e| e.to_string())?;
            json!(true)
        }
        _ => return Ok(None),
    }))
}
