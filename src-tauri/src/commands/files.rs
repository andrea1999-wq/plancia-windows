//! The files on a server, seen from the panel next to the terminal.

use super::{
    Answer, Call,
    dialogs::{pick_many, save_as},
    tab,
};
use crate::{
    app,
    app::{invalid, test},
    files, tr,
};
use serde_json::{Value, json};
use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

pub async fn run(call: &Call<'_>) -> Answer {
    let Some(name) = call.name.strip_prefix("sftp") else { return Ok(None) };
    let (app, id, path) = (app(), call.text(0), call.text(1));
    let remote = tab(id).ok_or_else(|| tr!("Sessione disconnessa"))?.remote().await?;
    let remote = &*remote;
    Ok(Some(match name {
        "Home" => json!(remote.home().await?),
        "List" => json!(files::list(remote, path).await?),
        "Read" => files::read_text(remote, path).await?,
        "Mkdir" => {
            remote.mkdir(path).await?;
            Value::Null
        }
        "Rename" => {
            files::rename(remote, path, call.text(2)).await?;
            Value::Null
        }
        "Write" => {
            files::write_text(
                remote,
                path,
                call.text(2),
                call.args.get(3).and_then(Value::as_i64).unwrap_or(-1),
                app.settings()["backupOnEdit"] != false,
            )
            .await?
        }
        "Remove" => {
            if !app
                .confirm(
                    tr!("Eliminare {0}?", files::base(path)),
                    tr!("{0}\n\nSul server non c'è un cestino.", path),
                    tr!("Elimina"),
                    true,
                )
                .await
            {
                return Ok(Some(json!(false)));
            }
            remote.remove(path, call.flag(2)).await?;
            json!(true)
        }
        "Upload" => {
            let l = match test("PLANCIA_CARICA") {
                Some(file) => vec![file.into()],
                None => pick_many().await,
            };
            if l.is_empty() {
                return Ok(Some(json!(0)));
            }
            json!(files::upload(app, id, remote, l, path).await?)
        }
        "Download" => {
            let Some(to) = save_as(files::safe_name(files::base(path)), app.h.path().download_dir().ok()).await else {
                return Ok(Some(json!(0)));
            };
            let n = files::download(app, id, remote, path, to.clone()).await?;
            if n > 0 && test("PLANCIA_TEST").is_none() {
                let _ = app.h.opener().reveal_item_in_dir(to);
            }
            json!(n)
        }
        // Files dragged into the window: first it asks, then the folders are created, then the content arrives in
        // pieces.
        "DropAsk" => json!(
            files::may_overwrite(
                app,
                remote,
                path,
                &serde_json::from_value::<Vec<String>>(call.args.get(2).cloned().unwrap_or_default())
                    .map_err(|_| invalid())?
            )
            .await?
        ),
        "DropDir" => {
            if remote.stat(path).await?.is_none() {
                remote.mkdir(path).await?
            }
            Value::Null
        }
        "DropStart" => json!(app.drops.start(
            app,
            id.into(),
            tab(id).ok_or_else(invalid)?.remote().await?,
            path.into(),
            call.number(2).unwrap_or(0)
        )),
        "DropEnd" => {
            app.drops.end(path).await?;
            Value::Null
        }
        "DropCancel" => {
            app.drops.cancel(path);
            Value::Null
        }
        _ => return Err(tr!("Comando sconosciuto")),
    }))
}
