//! The program itself: the lock, the password, the settings, the archive on a drive, the updates.

use super::{Answer, Call, NOTHING, dialogs::pick};
use crate::{
    app,
    app::{defaults, heavy, test},
    drive, explorer, mcp, tr, vaults,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering::SeqCst},
    time::Duration,
};
use tauri::Manager;
use tauri_plugin_autostart::ManagerExt;

pub async fn run(call: &Call<'_>) -> Answer {
    let app = app();
    let id = call.text(0);
    Ok(Some(match call.name {
        "lock" => {
            app.lock();
            Value::Null
        }
        "password" => {
            let (old, new) = (call.text(0).to_string(), call.text(1).to_string());
            // What is under way with the files is written down with the key of the vault.
            let alone = app.pending.alone().filter(|_| app.jobs.count() + app.drops.count() == 0);
            let Some(_alone) = alone else {
                return Err(tr!("Aspetta che finiscano i trasferimenti di file, poi cambia la password"));
            };
            let was = app.store.key().ok_or_else(|| tr!("Plancia è bloccata"))?;
            let n = heavy(move || {
                app.pending.foresee(&was, &new)?;
                let done = app.store.change_password(&old, &new);
                match (&done, app.store.key()) {
                    (Ok(_), Some(now)) => app.pending.reseal(&was, &now),
                    // Locked in this very moment: the next unlocking finds the version for the new password.
                    (Ok(_), None) => {}
                    (Err(_), _) => app.pending.reseal(&was, &was),
                }
                Ok::<_, String>(done?)
            })
            .await?;
            // The key is new: unlocking with Windows Hello has to be set up again too. If that fails it is turned off.
            if app.hello.is_on() && heavy(|| app.store.key().is_none_or(|u| app.hello.set(&u).is_err())).await {
                app.hello.turn_off();
                app.send(
                    "main",
                    "notice",
                    json!({
                        "message": tr!("Password cambiata. Windows Hello è spento: riaccendilo nelle Impostazioni"),
                    }),
                )
            }
            app.push();
            if n > 0 {
                app.send(
                    "main",
                    "notice",
                    json!({
                        "message": tr!("Password cambiata. {0} copie di backup però non si leggono o hanno ancora la password di prima", n),
                        "bad": true,
                    }),
                )
            }
            Value::Null
        }
        "answer" => {
            app.answer(call.window, id, call.args.get(1).and_then(|x| serde_json::from_value(x.clone()).ok()));
            Value::Null
        }
        "helloSet" => {
            if call.flag(0) {
                heavy(|| {
                    app.store
                        .key()
                        .ok_or_else(|| tr!("Plancia è bloccata"))
                        .and_then(|u| app.hello.set(&u).map_err(String::from))
                })
                .await?
            } else {
                app.hello.turn_off()
            }
            app.push();
            Value::Null
        }
        "autostartSet" => {
            let l = app.h.autolaunch();
            if call.flag(0) { l.enable() } else { l.disable() }.map_err(|e| e.to_string())?;
            app.push();
            Value::Null
        }
        "settings" => {
            let d = defaults();
            app.set(|o| {
                for (k, x) in call.value(0).as_object().into_iter().flatten() {
                    if !["syncFile", "desks", "certFiles", "mcp"].contains(&&**k)
                        && d.get(k).is_some_and(|y| std::mem::discriminant(y) == std::mem::discriminant(x))
                    {
                        o.insert(k.clone(), x.clone());
                    }
                }
            })?;
            app.apply_lang();
            let keys: Vec<String> = call.value(0).as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect();
            heavy(move || vaults::share(app, &keys)).await;
            app.push();
            Value::Null
        }
        "vaultEdit" => {
            let (id, name, color) = (id.to_string(), call.text(1).to_string(), call.text(2).to_string());
            heavy(move || vaults::edit(app, &id, &name, &color)).await?;
            app.push();
            Value::Null
        }
        "vaultRemove" => {
            let l = vaults::list(app);
            let Some(v) = l.iter().find(|v| v["id"] == id) else { return NOTHING };
            let name = v["name"].as_str().unwrap_or("");
            if v["open"] == true {
                return Err(tr!("Prima chiudi questo archivio"));
            }
            // The id comes from the list. If nothing was ever created there is nothing to explain.
            if !vaults::untouched(&app.places.beside(id))
                && !app
                .confirm(
                    tr!("Togliere {0} dall'elenco?", name),
                    tr!("Il file sul drive e la copia su questo PC restano. Per riaverlo aggiungi un archivio con lo stesso nome, poi ricollega il drive."),
                    tr!("Togli"),
                    false,
                )
                .await
            {
                return NOTHING;
            }
            let id = id.to_string();
            heavy(move || vaults::remove(app, &id)).await?;
            app.push();
            Value::Null
        }
        "syncPick" => {
            if let Some(f) = pick(tr!("Scegli una cartella dentro il tuo drive"), true, None).await {
                sync_to(f.join(crate::places::VAULT).to_string_lossy().into_owned()).await?
            }
            Value::Null
        }
        "syncDrive" => {
            let f = offered(call.text(0).to_string(), false).await?;
            let g = f.clone();
            heavy(move || std::fs::create_dir_all(g.parent().unwrap())).await.map_err(|e| e.to_string())?;
            sync_to(f.to_string_lossy().into_owned()).await?;
            Value::Null
        }
        "syncOff" => {
            sync_to(String::new()).await?;
            Value::Null
        }
        "syncNow" => {
            heavy(|| vaults::sync(app)).await;
            app.push();
            Value::Null
        }
        "updateCheck" => {
            app.updater.check(app, false).await;
            Value::Null
        }
        "updateInstall" => {
            let l = running();
            if !l.is_empty()
                && !app
                    .confirm(
                        tr!("Aggiornare adesso?"),
                        tr!("Plancia si chiude e si riapre da sola. Sono ancora aperti: {0}.", l.join(", ")),
                        tr!("Aggiorna"),
                        false,
                    )
                    .await
            {
                return NOTHING;
            }
            app.updater.install(app).await?;
            quit();
            Value::Null
        }
        "licenses" => {
            use tauri::Manager;
            let f = app.h.path().resource_dir().unwrap_or_default().join("LICENZE.txt");
            json!(std::fs::read_to_string(f).map_err(|_| tr!("Il file delle licenze non c'è in questa installazione"))?)
        }
        "testSync" if test("PLANCIA_TEST").is_some() => {
            sync_to(call.text(0).to_string()).await?;
            Value::Null
        }
        _ => return Ok(None),
    }))
}

/// The interface can only point to a file inside one of the drives found, never to an arbitrary path. `empty`: to start
/// from a vault that another PC has put there.
async fn offered(f: String, empty: bool) -> Result<PathBuf, String> {
    heavy(move || {
        let usual = drive::find(&home()).iter().map(|d| d.file()).collect();
        let l = vaults::on_drives(&app().places, usual, empty).into_iter();
        l.flat_map(|s| s.more.into_iter().map(|m| m.1).chain([s.file])).find(|x| x.to_string_lossy() == f)
    })
    .await
    .ok_or_else(|| tr!("Questo drive non c'è più"))
}
pub async fn first_from(f: String) -> Result<PathBuf, String> {
    offered(f, true).await
}

async fn connect(f: String) {
    app().store.set_sync_file(&f);
    heavy(|| app().store.sync()).await;
}
/// The earlier place stays. `refused`: from now on another one is offered instead of this.
async fn stay(f: String, refused: bool) -> Result<(), String> {
    let before = heavy(move || {
        if refused {
            vaults::decline(app(), &f)?
        }
        vaults::back(app())
    })
    .await?;
    connect(before).await;
    app().push();
    Ok(())
}
async fn sync_to(f: String) -> Result<(), String> {
    // A double click: the first one is already at it, and may be asking.
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Ok(_one) = ONE.try_lock() else { return Ok(()) };
    let g = f.clone();
    heavy(move || vaults::claim(app(), &g)).await?;
    connect(f.clone()).await;
    let state = || app().store.sync_state()["state"].clone();
    let place = PathBuf::from(&f).parent().unwrap_or(Path::new("")).display().to_string();
    // A drive may put yet another one there while the user is thinking: then it is asked again.
    while state() == "estraneo"
        && let Some(who) = app().store.stranger()
    {
        let what = tr!(
            "In questo file c'è un archivio che non ha niente in comune con quello aperto: sembra un altro. Se unisci, i contenuti si mescolano qui e nel file."
        );
        let other = tr!("Se annulli, Plancia propone un posto solo per questo archivio.");
        let text = format!("{place}\n\n{what}\n\n{other}");
        let says = app().decide(tr!("Unire con questo file?"), text, tr!("Unisci")).await;
        // Locked in the meantime: that is no answer, and nobody has refused this place.
        if says != Some(true) || app().store.status() != "aperto" {
            return stay(f, says == Some(false)).await;
        }
        app().store.welcome(who);
        heavy(|| app().store.sync()).await;
        // Locked just now: nobody knows how far it got. The earlier place stays, and if the two are already one, this
        // one can be chosen again without a question.
        if app().store.status() != "aperto" {
            return stay(f, false).await;
        }
    }
    // Nobody has looked into the file yet, because Plancia was locked at this very moment.
    if state() == "off" && !f.is_empty() {
        return stay(f, false).await;
    }
    // Somebody else's vault, most likely: each has a password of its own. Staying here would lead nowhere.
    let g = f.clone();
    if state() == "password" && !heavy(move || vaults::known(app(), &g)).await {
        stay(f, true).await?;
        return Err(tr!(
            "In {0} c'è un archivio con un'altra password principale: non l'ho collegato. Plancia ora propone un posto solo per questo archivio",
            place
        ));
    }
    vaults::settle(app())?;
    app().push();
    Ok(())
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_default()
}

/// Closes tunnels and VPNs before leaving, and waits for the VPN programs to put the routes back in place.
pub fn quit() {
    static GOING: AtomicBool = AtomicBool::new(false);
    if GOING.swap(true, SeqCst) {
        return;
    }
    let p = app();
    for w in p.h.webview_windows().values() {
        let _ = w.hide();
    }
    mcp::stop(p);
    tauri::async_runtime::spawn(async move {
        // First the files: removing what is temporary needs the connections, and those may need a VPN.
        tokio::join!(p.drops.finish(None), p.jobs.finish(None), heavy(explorer::finish));
        p.tunnels.stop_all();
        p.vpns.stop_all();
        p.vpns.wait_all_closed().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), tokio::spawn(heavy(|| app().audit.retry()))).await;
        p.h.exit(0)
    });
}

/// What is interrupted by closing Plancia, in words.
pub fn running() -> Vec<String> {
    let p = app();
    let n = p.tabs.lock().unwrap().values().filter(|t| t.alive.load(SeqCst)).count();
    let k = p.h.webview_windows().keys().filter(|k| k.starts_with("desk-")).count().max(p.rdp.live.load(SeqCst));
    let m = p.tunnels.active();
    let mut l = vec![];
    match n {
        0 => {}
        1 => l.push(tr!("1 sessione")),
        n => l.push(tr!("{0} sessioni", n)),
    }
    match k {
        0 => {}
        1 => l.push(tr!("1 desktop remoto")),
        k => l.push(tr!("{0} desktop remoti", k)),
    }
    if m > 0 {
        l.push(tr!("{0} tunnel", m))
    }
    match p.jobs.count() + p.drops.count() {
        0 => {}
        1 => l.push(tr!("1 trasferimento di file")),
        n => l.push(tr!("{0} trasferimenti di file", n)),
    }
    l
}
