//! The files on a server, seen from the panel next to the terminal.

use super::{
    Answer, Call, NOTHING, R,
    dialogs::{pick, pick_many, save_as},
    tab,
};
use crate::{
    app,
    app::{Q, heavy, invalid, test},
    clip::{self, Pasted},
    download::{self, download},
    explorer::{self, Behind},
    files::{self, Remote},
    jobs::Held,
    neighbour::{self, Offer, Say},
    pending::{Books, lines, shown, some},
    relocate::relocate,
    store::Store,
    term::Tab,
    tr, transfer,
    transfer::{Coming, Dropped, Front, Item, Job, Node, Outcome, Question, Window},
    vaults,
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

pub async fn run(call: &Call<'_>) -> Answer {
    let Some(name) = call.name.strip_prefix("sftp") else { return Ok(None) };
    let (app, id, path) = (app(), call.text(0), call.text(1));
    // These say something about Plancia, not about the server: they work without a connection too.
    match name {
        "Held" => return Ok(Some(app.held())),
        "Unhold" => {
            app.hold(None);
            return NOTHING;
        }
        "Stop" => {
            app.jobs.stop_in(id);
            app.drops.stop(id);
            return NOTHING;
        }
        // Asked every few seconds as long as the folder is on the screen.
        "Touched" => {
            let tab = tab(id).ok_or_else(|| tr!("Sessione disconnessa"))?;
            return Ok(Some(json!(tab.remote().await?.touched(path).await?)));
        }
        // The button is being held down: no time for a clean-up first.
        "Drag" => {
            let tab = tab(id).ok_or_else(|| tr!("Sessione disconnessa"))?;
            let (from, items) = (tab.remote().await?, items(call.value(1))?);
            let picture = B64.decode(call.text(2)).ok().filter(|p| !p.is_empty());
            let held = Held { tab: id.into(), from, items, cut: false, text: None, at: Instant::now() };
            return Ok(Some(json!(explorer::drag(held, picture).await)));
        }
        _ => {}
    }
    let changes = !matches!(
        name,
        "Home" | "List" | "Read" | "Download" | "DownloadMany" | "Land" | "Copy" | "DropAsk" | "DropEnd" | "DropCancel"
    );
    let ready = async {
        let (here, arc) = open(id, changes).await?;
        let busy = if changes { Some(app.pending.work(&here.session).await) } else { None };
        Ok::<_, String>((here, arc, busy))
    };
    // A clean-up can take long.
    let (here, arc, mut busy) = if changes { app.jobs.before(id, ready).await? } else { ready.await? };
    let remote = &*arc;
    let front = Window { app, tab: id.into() };
    let key = || app.store.key();
    let books = Books { pending: &app.pending, session: here.session.clone(), key: &key, pass: None };
    Ok(Some(match name {
        "Home" => json!(remote.home().await?),
        "List" => json!(files::list(remote, path).await?),
        "Read" => files::read_text(remote, path).await?,
        "Mkdir" => {
            // For a name that is taken the server only answers "Failure".
            if remote.lstat(path).await?.is_some() {
                return Err(files::exists());
            }
            remote.mkdir(path).await?;
            Value::Null
        }
        "Rename" => {
            files::rename(remote, path, call.text(2)).await?;
            Value::Null
        }
        "Write" => {
            let saved = files::write_text(
                remote,
                &books,
                path,
                call.text(2),
                call.args.get(3).and_then(Value::as_i64).unwrap_or(-1),
                app.settings()["backupOnEdit"] != false,
            )
            .await?;
            // On some servers the entry of a save stays for a while. That is for the next opening: this tab has just read
            // the file and needn't do it again.
            app.pending.tried(&here.tidy);
            saved
        }
        "Remove" => {
            let q = transfer::one_deleted(path, &here.name);
            let home = files::Home::of(remote, files::up(path)).await;
            if !front.ask(q).await? {
                return Ok(Some(json!(false)));
            }
            // As for many: while the question was open the folder may have become a link.
            home.check(remote, files::up(path)).await?;
            remote.remove(path, call.flag(2)).await?;
            json!(true)
        }
        "Upload" => {
            // From the first moment, so that it can be stopped also while the system or the server takes its time.
            let turn = app.jobs.start(&[id]);
            let job = turn.job(&front);
            let l = match test("PLANCIA_CARICA") {
                Some(file) => vec![file.into()],
                None => pick_many().await,
            };
            still_open()?;
            if l.is_empty() {
                return Ok(Some(json!(0)));
            }
            count(job.end(transfer::upload(&job, &books, remote, l, path).await)?)?
        }
        "Download" => {
            let turn = app.jobs.start(&[id]);
            let job = turn.job(&front);
            let e = remote.stat(path).await?.ok_or_else(files::missing)?;
            let Some(to) = save_as(files::safe_name(files::base(path)), app.h.path().download_dir().ok()).await else {
                return Ok(Some(json!(0)));
            };
            still_open()?;
            let (Some(folder), Some(name)) = (to.parent(), to.file_name()) else { return Err(invalid()) };
            let top = Node { from: transfer::trim(path).into(), rel: String::new(), e };
            let names = [name.to_string_lossy().into_owned()];
            // The window of the system has already asked about the name chosen there.
            let done = download(&job, &app.pending, remote, vec![top], folder, &names, true).await;
            let n = count(job.end(done)?)?;
            if n != 0 {
                reveal(&to)
            }
            n
        }
        "DownloadMany" => {
            let turn = app.jobs.start(&[id]);
            let job = turn.job(&front);
            let Some((done, folder)) = bring(&job, remote, &items(call.value(1))?, None).await? else {
                return NOTHING;
            };
            if let Some(first) = done.names.first() {
                reveal(&folder.join(first))
            }
            json!(done)
        }
        // Pasted or dropped in Explorer, which has shown us the folder.
        "Land" => {
            let front = Behind(front);
            let landed = async {
                let landing = explorer::take(path).ok_or_else(invalid)?;
                let held = landing.held;
                // The tab may have connected again in the meantime, and the same path would be on another server.
                if !Arc::ptr_eq(&held.from, &arc) {
                    return Err(tr!("La sessione da cui hai copiato non è più aperta: copia di nuovo"));
                }
                let turn = app.jobs.start(&[id]);
                let job = turn.job(&front);
                let Some((done, _)) = bring(&job, remote, &held.items, Some(landing.folder)).await? else {
                    return Ok(None);
                };
                if !held.cut {
                    return Ok(Some(done));
                }
                // As with another server, one paste uses up what was cut.
                let same = |h: &Held| h.tab == held.tab && h.text == held.text && h.cut;
                if app.held.lock().unwrap().as_ref().is_some_and(same) {
                    app.hold(None)
                }
                Ok(Some(originals_stay(done, id)))
            };
            let done: Result<Option<Outcome>, String> = landed.await;
            if done.as_ref().map_or(true, |o| o.as_ref().is_some_and(|o| !o.skipped.is_empty() || o.note.is_some())) {
                front.call_over()
            }
            json!(done?)
        }
        "DeleteMany" => {
            let turn = app.jobs.start(&[id]);
            let job = turn.job(&front);
            json!(job.end(transfer::delete(&job, remote, &items(call.value(1))?).await)?)
        }
        "Copy" => {
            let items = items(call.value(1))?;
            // As text somebody may paste them into a shell: a line break in a name would run what follows it.
            let plain = |i: &Item| i.path.replace(|c: char| c.is_control(), "\u{fffd}");
            let text = items.iter().map(plain).collect::<Vec<_>>().join("\n");
            let t = text.clone();
            let mut held = Held {
                tab: id.into(),
                from: arc.clone(),
                items,
                cut: call.flag(2),
                text: Some(text),
                at: Instant::now(),
            };
            if !explorer::put(held.clone()).await && heavy(move || clip::with(|c| c.set_text(t))).await.is_none() {
                // What was copied before is still there, and it would be pasted instead of this.
                if !matches!(heavy(clip::pasted).await, Pasted::Closed) {
                    app.hold(None);
                    return Err(tr!("Gli appunti sono occupati da un altro programma: copia di nuovo"));
                }
                held.text = None
            }
            app.hold(Some(held));
            Value::Null
        }
        "Paste" => paste(&front, &books, &arc, path).await?,
        "Send" => {
            let (from, items) = (call.text(2), items(call.value(3))?);
            let (_, src) = open(from, false).await?;
            let turn = app.jobs.start(&[id, from]);
            let job = turn.job(&front);
            if call.flag(4) && Arc::ptr_eq(&src, &arc) {
                json!(job.end(relocate(&job, &books, &arc, &items, path, true, &mut vec![]).await)?)
            } else {
                let done = turn.end(&job, transfer::copy(&job, &books, &src, &items, &arc, path).await)?;
                json!(done.map(|o| if call.flag(4) { originals_stay(o, from) } else { o }))
            }
        }
        // Files dragged into the window: first it asks, then the folders are created, then the content arrives in
        // pieces.
        "DropAsk" => {
            let coming: Vec<Coming> = serde_json::from_value(call.value(2).clone()).map_err(|_| invalid())?;
            let job = Job { front: &front, stop: tokio_util::sync::CancellationToken::new() };
            let mut agreed = transfer::may_overwrite(&job, remote, path, &coming).await?;
            app.drops.agreed(id, agreed.as_mut().map(|a| std::mem::take(&mut a.there)).unwrap_or_default());
            json!(agreed)
        }
        "DropDir" => {
            if remote.stat(path).await?.is_none() {
                if let Some(why) = transfer::refused(remote, files::up(path), files::base(path)).await? {
                    return Err(why);
                }
                remote.mkdir(path).await?
            }
            Value::Null
        }
        "DropStart" => {
            let seen = app.drops.was_there(id, path);
            let file = Dropped {
                to: path.into(),
                size: call.number(2).unwrap_or(0),
                // What wasn't in the question isn't replaced, also if the window believes that it was. Without an answer
                // of the window it is a test that drops.
                replace: call.args.get(3).and_then(Value::as_bool).is_none_or(|yes| yes && seen.is_some()),
                seen,
                mtime: call.args.get(4).and_then(Value::as_f64).map(|t| (t / 1000.).floor() as i64),
            };
            json!(app.drops.start(front, here.session.clone(), arc.clone(), file, busy.take())?)
        }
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

fn items(v: &Value) -> Result<Vec<Item>, String> {
    let l: Vec<Item> = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    if l.is_empty() || l.iter().any(|i| !i.path.starts_with('/') || i.path == "/") { Err(invalid()) } else { Ok(l) }
}

/// The files dragged into the window go on arriving after Plancia has been locked: these commands belong to them.
pub fn goes_on(call: &Call<'_>) -> bool {
    matches!(call.name, "sftpDropStart" | "sftpDropDir" | "sftpDropEnd" | "sftpDropCancel")
        && app().drops.goes_on(call.text(0))
}
/// A window of the system stays open after Plancia has been locked, and whoever sits down there could choose a USB stick.
fn still_open() -> Result<(), String> {
    if app().store.status() == "aperto" { Ok(()) } else { Err(tr!("Plancia è bloccata")) }
}

/// A tab with its files. What an interruption has left on that server goes away first. Whoever changes something there
/// waits for that: the two could get in each other's way. A list waits only for a moment, so that the first one is
/// already clean.
async fn open(id: &str, changes: bool) -> Result<(Arc<Tab>, Arc<dyn Remote>), String> {
    let app = app();
    let tab = tab(id).ok_or_else(|| tr!("Sessione disconnessa"))?;
    let remote = tab.remote().await?;
    if let Some(key) = app.store.key()
        && let Some(turn) = app.pending.turn(&tab.session, &tab.tidy)
    {
        let (t, r) = (tab.clone(), remote.clone());
        let tidy = tokio::spawn(async move {
            app.pending.clean_there(&*r, &key, &t.session, |s| !deleted(&app.store, s), |m| app.notice(&m, true)).await;
            app.pending.tried(&t.tidy);
            drop(turn)
        });
        let wait = if changes { Duration::MAX } else { Duration::from_secs(2) };
        let _ = tokio::time::timeout(wait, tidy).await;
    }
    Ok((tab, remote))
}

/// Locked in this very moment the archive shows no session at all: that doesn't mean that there are none.
fn deleted(store: &Store, session: &str) -> bool {
    store.get_as(session, "session").is_none() && store.status() == "aperto"
}

/// Downloads what was chosen into a folder, or asks for one. Returns where it is now too; `None` = the user has changed his
/// mind.
async fn bring(
    job: &Job<'_>,
    remote: &dyn Remote,
    items: &[Item],
    folder: Option<PathBuf>,
) -> Result<Option<(Outcome, PathBuf)>, String> {
    let mut skipped = vec![];
    let tops = match transfer::chosen(job, remote, items, &mut skipped).await {
        Err(_) if job.stop.is_cancelled() => return Ok(None),
        tops => tops?,
    };
    let folder = match folder {
        Some(f) => f,
        None => match target_folder().await {
            Some(f) => f,
            None => return Ok(None),
        },
    };
    still_open()?;
    let names = download::called(&tops);
    let done = download(job, &app().pending, remote, tops, &folder, &names, false).await;
    let Some(mut done) = job.end(done)? else { return Ok(None) };
    done.skipped.splice(0..0, skipped);
    Ok(Some((done, folder)))
}

/// For the commands that only say how many: the rest is told on its own, and if nothing worked that is an error.
fn count(o: Option<Outcome>) -> R {
    let Some(o) = o else { return Ok(json!(0)) };
    let why: Vec<String> = o.skipped.iter().map(|(p, w)| format!("{p}: {w}")).chain(o.note).chain(o.hint).collect();
    if o.done == 0 && o.names.is_empty() && !why.is_empty() {
        return Err(if let [(_, w)] = &o.skipped[..] { w.clone() } else { why.join("\n") });
    }
    if !why.is_empty() {
        app().notice(&lines(&why, 15), true)
    }
    Ok(json!(o.done))
}
fn originals_stay(mut o: Outcome, from: &str) -> Outcome {
    let name = tab(from).map(|t| t.name.clone()).unwrap_or_default();
    o.hint.get_or_insert(tr!("Copiato, non spostato: gli originali sono ancora in «{0}»", name));
    o
}
fn reveal(f: &Path) {
    if test("PLANCIA_TEST").is_none() {
        let _ = app().h.opener().reveal_item_in_dir(f);
    }
}
async fn target_folder() -> Option<PathBuf> {
    match test("PLANCIA_SALVA") {
        Some(d) => Some(d.into()),
        None => pick(tr!("Scegli dove salvare"), true, None).await,
    }
}

/// What was copied in another vault. Only its name and the files themselves come here, and only after a yes.
async fn paste_from(front: &Window, books: &Books<'_>, to: &Arc<dyn Remote>, dir: &str, o: Offer) -> R {
    let app = front.app;
    let Say::Held { items, .. } = o.say else { return Err(invalid()) };
    if app.settings()["pasteFromVaults"] != true {
        let me = vaults::list(app).into_iter().find(|v| v["me"] == true).unwrap_or_default();
        let (here, there) = (me["name"].as_str().unwrap_or(""), (shown(dir), front.server()));
        let q = Q {
            title: tr!("Copiare da un altro archivio?"),
            text: Some(match items {
                1 => tr!("1 elemento va in {0} su «{1}».", there.0, there.1),
                n => tr!("{0} elementi vanno in {1} su «{2}».", n, there.0, there.1),
            }),
            ok: tr!("Copia"),
            vaults: Some(json!([o.vault, me])),
            check: Some(tr!("Non chiederlo più quando si incolla in «{0}»", here)),
            ..Q::default()
        };
        let Ok(answer) = app.ask_within("main", q, Duration::MAX).await else {
            return Err(tr!("Nessuno ha risposto alla domanda: non è stato fatto niente"));
        };
        let Some(answer) = answer else { return Ok(Value::Null) };
        if answer.first().is_some_and(|a| a == "1") {
            app.set(|o| drop(o.insert("pasteFromVaults".into(), json!(true))))?;
            app.push()
        }
    }
    let turn = app.jobs.start(&[&front.tab]);
    let job = turn.job(front);
    let copy = async {
        let (l, items, failed) = job.unless_stopped(o.take()).await?;
        let from: Arc<dyn Remote> = Arc::new(l);
        let mut done = transfer::copy(&job, books, &from, &items, to, dir).await?;
        if let Some(o) = &mut done {
            o.skipped.extend(failed)
        }
        Ok(done)
    };
    Ok(json!(job.end(copy.await)?))
}

/// What was copied last: files of this PC, or files of a panel.
async fn paste(front: &Window, books: &Books<'_>, to: &Arc<dyn Remote>, dir: &str) -> R {
    let app = front.app;
    let text = match heavy(clip::pasted).await {
        Pasted::Files(l) if l.is_empty() => {
            return Err(tr!("Negli appunti non ci sono file che Plancia può leggere: salvali prima in una cartella"));
        }
        Pasted::Files(l) => {
            // Something else has taken the place of what was copied here. Mostly that was the user, but any program can
            // do it, and then the files would go to a server without his having chosen them.
            if app.held.lock().unwrap().is_some() {
                let names: Vec<String> = l.iter().map(|f| f.display().to_string()).collect();
                let q = Question {
                    title: match &names[..] {
                        [_] => tr!("Caricare un elemento da questo PC?"),
                        l => tr!("Caricare {0} elementi da questo PC?", l.len()),
                    },
                    text: tr!(
                        "Negli appunti ci sono adesso questi, e non più quello che hai copiato in Plancia:\n{0}",
                        some(&names, 15)
                    ),
                    ok: tr!("Carica"),
                    danger: false,
                };
                if !front.ask(q).await? {
                    return Ok(Value::Null);
                }
                app.hold(None)
            }
            let turn = app.jobs.start(&[&front.tab]);
            let job = turn.job(front);
            return Ok(json!(job.end(transfer::upload(&job, books, &**to, l, dir).await)?));
        }
        Pasted::Text(t) => Some(t.replace("\r\n", "\n")),
        Pasted::Other => Some(String::new()),
        Pasted::Closed => None,
    };
    // Paths that another vault may have copied: the same one can be another file there, and the last copy counts.
    let paths = text.as_deref().filter(|t| t.starts_with('/'));
    let near = match paths {
        Some(t) => neighbour::look(app, t).await,
        None => vec![],
    };
    let mine = |h: &Held| match (&h.text, &text) {
        (Some(ours), Some(now)) => ours.replace("\r\n", "\n") == *now,
        _ => true,
    };
    let age = app.held.lock().unwrap().as_ref().filter(|h| mine(h)).map(|h| h.at.elapsed().as_millis() as u64);
    let (mut best, mut shut) = (None, None);
    for o in near {
        match o.say {
            Say::Held { age: a, .. } if best.as_ref().is_none_or(|(b, _)| a < *b) => best = Some((a, o)),
            Say::Locked => shut = Some(tr!("«{0}» è bloccato. Sbloccalo e copia di nuovo", o.name())),
            Say::Version(_) => {
                shut = Some(tr!("«{0}» usa un'altra versione di Plancia. Riavvia tutte e due", o.name()))
            }
            _ => {}
        }
    }
    if let Some((_, o)) = best.take_if(|(a, _)| age.is_none_or(|mine| *a < mine)) {
        return paste_from(front, books, to, dir, o).await;
    }
    let taken = paths.is_some() && age.is_some() && heavy(explorer::taken).await;
    let nothing = || shut.clone().unwrap_or_else(|| tr!("Non c'è niente da incollare"));
    let held = {
        let mut held = app.held.lock().unwrap();
        // `taken`: a vault that has gone since may have had the same path.
        if !held.as_ref().is_some_and(mine) || taken {
            return Err(nothing());
        }
        let copy = held.clone().ok_or_else(nothing)?;
        // What was cut is used up by the first paste: a second one would find something else under the same path.
        if copy.cut {
            *held = None
        }
        copy
    };
    // The tab may have connected again in the meantime, and the same path would be on another server.
    let now = match tab(&held.tab) {
        Some(t) => t.remote().await.ok(),
        None => None,
    };
    if !now.is_some_and(|r| Arc::ptr_eq(&r, &held.from)) {
        app.hold(None);
        return Err(tr!("La sessione da cui hai copiato non è più aperta: copia di nuovo"));
    }
    let turn = app.jobs.start(&[&front.tab, &held.tab]);
    let job = turn.job(front);
    if !held.cut {
        return Ok(json!(turn.end(&job, transfer::copy(&job, books, &held.from, &held.items, to, dir).await)?));
    }
    let mut left: Vec<String> = held.items.iter().map(|i| i.path.clone()).collect();
    let done = if Arc::ptr_eq(&held.from, to) {
        relocate(&job, books, to, &held.items, dir, false, &mut left).await
    } else {
        let done = transfer::copy(&job, books, &held.from, &held.items, to, dir).await;
        if matches!(done, Ok(Some(_))) {
            left.clear()
        }
        done.map(|o| o.map(|o| originals_stay(o, &held.tab)))
    };
    // What is still where it was stays cut, unless Plancia has been locked or something else has been copied meanwhile.
    let items: Vec<Item> = held.items.iter().filter(|i| left.contains(&i.path)).cloned().collect();
    if app.store.status() == "aperto" && app.held.lock().unwrap().is_none() {
        app.hold((!items.is_empty()).then_some(Held { items, ..held }))
    }
    Ok(json!(turn.end(&job, done)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// What was left on a server goes only with its session, and a locked archive shows none.
    #[test]
    fn a_session_of_a_locked_archive() {
        let dir = crate::fake::Dir::new();
        let store = Store::new(&dir.0).unwrap();
        store.create("una frase lunga per la prova").unwrap();
        store.put(vec![json!({ "id": "a", "type": "session", "updatedAt": 0 })]).unwrap();
        assert!(!deleted(&store, "a") && deleted(&store, "b"));
        store.lock();
        assert!(!deleted(&store, "a") && !deleted(&store, "b"))
    }
}
