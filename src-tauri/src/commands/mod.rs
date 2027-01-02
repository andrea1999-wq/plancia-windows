//! The commands of the interface: each one by name, in the file of its subject.
//!
//! A new command goes in the `match` of its file. The window of a remote desktop can't use it until it is added to
//! `allowed`, and a test makes sure that nobody forgets.

mod assistants;
mod desktops;
mod dialogs;
mod files;
mod network;
mod program;
pub mod sessions;
mod terminals;

use crate::{
    app,
    app::{heavy, invalid, test},
    audit, drive, store, term, tr, trace, tunnels, vaults,
};
use dialogs::{pick, save_as};
use program::{first_from, home};
pub use program::{quit, running};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

/// A command that arrived from a window, with its values.
pub struct Call<'a> {
    /// `main`, or `desk-` and the id of the remote desktop.
    pub window: &'a str,
    pub name: &'a str,
    pub args: &'a [Value],
}
impl<'a> Call<'a> {
    fn text(&self, i: usize) -> &'a str {
        term::arg(self.args, i)
    }
    fn value(&self, i: usize) -> &'a Value {
        self.args.get(i).unwrap_or(&Value::Null)
    }
    fn number(&self, i: usize) -> Option<u64> {
        self.args.get(i).and_then(Value::as_u64)
    }
    fn flag(&self, i: usize) -> bool {
        self.value(i) == true
    }
    /// Columns and rows of a terminal.
    fn size(&self, i: usize) -> (u16, u16) {
        let n = |i: usize, usual: u64| self.number(i).unwrap_or(usual).clamp(2, 2000) as u16;
        (n(i, 80), n(i + 1, 24))
    }
}

type R = Result<Value, String>;
/// `None`: the command belongs to another file.
type Answer = Result<Option<Value>, String>;
const NOTHING: Answer = Ok(Some(Value::Null));

pub async fn run(call: &Call<'_>) -> R {
    if let Some(v) = locked(call).await? {
        return Ok(v);
    }
    if app().store.status() != "aperto" && !files::goes_on(call) {
        return Err(tr!("Plancia è bloccata"));
    }
    // The terminals first: every key pressed passes from here.
    if let Some(v) = terminals::run(call).await? {
        return Ok(v);
    }
    if let Some(v) = files::run(call).await? {
        return Ok(v);
    }
    if let Some(v) = desktops::run(call).await? {
        return Ok(v);
    }
    if let Some(v) = sessions::run(call).await? {
        return Ok(v);
    }
    if let Some(v) = network::run(call).await? {
        return Ok(v);
    }
    if let Some(v) = assistants::run(call).await? {
        return Ok(v);
    }
    program::run(call).await?.ok_or_else(|| tr!("Comando sconosciuto"))
}

/// The few commands that work with the archive still closed.
async fn locked(call: &Call<'_>) -> Answer {
    let app = app();
    Ok(Some(match call.name {
        "testOut" if test("PLANCIA_TEST").is_some() => {
            println!("@@{}", json!([call.text(0), call.text(1)]));
            Value::Null
        }
        "note" => {
            trace::note("finestra", call.text(0));
            Value::Null
        }
        "logExport" => {
            let Some(f) = save_as(trace::name(), app.h.path().download_dir().ok()).await else {
                return Ok(Some(json!(false)));
            };
            let t = heavy(|| trace::collect(app)).await;
            store::write_private(&f, t.as_bytes()).map_err(|e| e.to_string())?;
            if test("PLANCIA_TEST").is_none() {
                let _ = app.h.opener().reveal_item_in_dir(f);
            }
            json!(true)
        }
        "state" => app.snapshot(),
        "activity" => {
            app.touch();
            Value::Null
        }
        // The language can be chosen even before opening the vault; the rest of the settings can't.
        "lang" => {
            let language = call.text(0);
            if !["auto", "it", "en", "de"].contains(&language) {
                return Err(invalid());
            }
            app.set(|settings| {
                settings.insert("lang".into(), json!(language));
            })?;
            app.apply_lang();
            heavy(|| vaults::share(app, &["lang".into()])).await;
            app.push();
            Value::Null
        }
        "vaultOpen" => {
            let id = call.text(0).to_string();
            heavy(move || vaults::open(app, &id)).await?;
            Value::Null
        }
        // Also from the lock screen: what is made is empty, and the others stay as they are. Only the one that was alone
        // until now gets a name.
        "vaultAdd" => {
            let t = |i: usize| call.text(i).to_string();
            let (name, color, first) = (t(0), t(1), (t(2), t(3)));
            heavy(move || {
                let first = (!first.0.is_empty()).then_some((&*first.0, &*first.1));
                vaults::open(app, &vaults::add(app, &name, &color, first)?)
            })
            .await?;
            app.push();
            Value::Null
        }
        // How much text of a terminal has been drawn since the last time.
        "drawn" => {
            if let Some(t) = tab(call.text(0)) {
                t.unseen.drawn(call.number(1).unwrap_or(0) as usize)
            }
            Value::Null
        }
        "create" => {
            let password = call.text(0).to_string();
            heavy(move || app.store.create(&password)).await?;
            opened().await?
        }
        "unlock" => {
            let password = call.text(0).to_string();
            heavy(move || {
                app.store.unlock(&password).inspect(|()| app.hello.typed())?;
                if let Some(key) = app.store.key() {
                    app.pending.catch_up(&password, &key)
                }
                Ok::<_, String>(())
            })
            .await?;
            opened().await?
        }
        "helloUnlock" => {
            heavy(|| app.store.unlock_with(|k| app.hello.key(k))).await.inspect_err(|_| app.push())?;
            opened().await?
        }
        "drives" => {
            let l = heavy(|| {
                let l = drive::find(&home());
                let empty = app.store.status() == "nuovo";
                let spots = vaults::on_drives(&app.places, l.iter().map(|d| d.file()).collect(), empty);
                l.iter()
                    .zip(spots)
                    .map(|(d, s)| {
                        let more: Vec<Value> =
                            s.more.iter().map(|(n, f)| json!({ "name": n, "file": f.to_string_lossy() })).collect();
                        let here = s.file.is_file();
                        json!({ "name": d.name, "file": s.file.to_string_lossy(), "here": here, "more": more })
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            json!(l)
        }
        "adopt" => {
            let f = if call.text(1).is_empty() {
                pick(
                    tr!("Scegli il file archivio.plancia nel tuo drive"),
                    false,
                    Some((tr!("Archivio Plancia"), &["plancia"])),
                )
                .await
            } else {
                Some(first_from(call.text(1).to_string()).await?)
            };
            let Some(f) = f else { return NOTHING };
            let password = call.text(0).to_string();
            heavy(move || {
                let g = f.to_string_lossy();
                if !vaults::free(&app.places, &f)? {
                    app.store.adopt(&f, &password)?;
                    // A vault of its own from now on, not the one the copy is of. If it fails it is only a little harder
                    // to tell the two apart.
                    let _ = app.store.change_password(&password, &password);
                    return Ok(());
                }
                // First the place: if another window takes it, nothing was created here yet.
                vaults::claim(app, &g)?;
                if let Err(e) = app.store.adopt(&f, &password) {
                    let _ = vaults::back(app);
                    return Err(e.into());
                }
                app.store.set_sync_file(&g);
                vaults::settle(app)?;
                Ok::<_, String>(())
            })
            .await?;
            opened().await?
        }
        _ => return Ok(None),
    }))
}

async fn opened() -> R {
    app().touch();
    app().push();
    app().tell_news();
    // If the drive doesn't answer this PC's vault can be used all the same: the read finishes on its own.
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::spawn(heavy(|| {
            audit::seal(app(), true);
            if vaults::sync(app()) {
                app().push()
            }
        })),
    )
    .await;
    tunnels::autostart(app());
    tokio::spawn(app().updater.check(app(), true));
    Ok(Value::Null)
}

/// Which commands a window can give. That of a remote desktop can only unlock Plancia and deal with its own session.
pub fn allowed(win: &str, method: &str, first: &str) -> bool {
    let Some(id) = win.strip_prefix("desk-") else { return win == "main" };
    ["state", "unlock", "helloUnlock", "activity", "answer", "note", "logExport"].contains(&method)
        || [
            "rdp",
            "rdpSize",
            "vnc",
            "vncLogin",
            "vncTrust",
            "vncCopy",
            "vncPaste",
            "clipGet",
            "clipSet",
            "deskInfo",
            "deskFull",
            "deskCommand",
        ]
        .contains(&method)
            && first == id
}

fn text(v: &Value, max: usize) -> Result<String, String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::String(t) if t.chars().count() <= max => Ok(t.trim().into()),
        _ => Err(invalid()),
    }
}

fn port(v: &Value) -> Option<u16> {
    v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0)
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn bad_host(h: &str) -> bool {
    h.is_empty() || h.contains(|c: char| c.is_whitespace() || c == '/')
}

pub fn tab(id: &str) -> Option<Arc<term::Tab>> {
    app().tabs.lock().unwrap().get(id).cloned()
}

#[cfg(test)]
mod tests {
    use super::{
        desktops::good_size,
        sessions::{group_path, inside},
        *,
    };
    use crate::i18n;
    use std::collections::BTreeSet;

    /// The names in the `match` of a file: what comes before `=>` in the function that receives the commands.
    fn commands_in(source: &str, function: &str) -> Vec<String> {
        // Git on Windows may have checked the files out with its own line endings.
        let source = source.replace("\r\n", "\n");
        let start = source.find(function).unwrap();
        let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
        let arms = body.lines().filter(|l| l.starts_with("        \"")).filter_map(|l| l.split_once("=>"));
        arms.flat_map(|(names, _)| names.split(" if ").next().unwrap().split('|'))
            .map(|n| n.trim().trim_matches('"').to_string())
            .collect()
    }
    /// Every command, read from these files: a new one stays out of the desktops' windows until someone adds it here.
    #[test]
    fn window_permissions() {
        let mut all = BTreeSet::new();
        for source in [
            include_str!("assistants.rs"),
            include_str!("desktops.rs"),
            include_str!("network.rs"),
            include_str!("program.rs"),
            include_str!("sessions.rs"),
            include_str!("terminals.rs"),
        ] {
            all.extend(commands_in(source, "pub async fn run("))
        }
        all.extend(commands_in(include_str!("mod.rs"), "async fn locked("));
        all.extend(commands_in(include_str!("files.rs"), "pub async fn run(").iter().map(|n| format!("sftp{n}")));
        assert!(all.len() > 100, "trovati solo {}", all.len());
        // Those that change files on a server must not be missed because they are written in another way.
        for m in ["Stop", "Unhold", "Held", "Copy", "Paste", "Send", "DeleteMany", "DownloadMany"] {
            assert!(all.contains(&format!("sftp{m}")), "{m}")
        }
        let free = ["activity", "answer", "helloUnlock", "logExport", "note", "state", "unlock"];
        let own = [
            "clipGet",
            "clipSet",
            "deskCommand",
            "deskFull",
            "deskInfo",
            "rdp",
            "rdpSize",
            "vnc",
            "vncCopy",
            "vncLogin",
            "vncPaste",
            "vncTrust",
        ];
        for m in &all {
            let m = &**m;
            assert!(allowed("main", m, "x"), "{m}");
            assert_eq!(allowed("desk-1", m, "1"), free.contains(&m) || own.contains(&m), "{m}, propria");
            assert_eq!(allowed("desk-1", m, "2"), free.contains(&m), "{m}, altrui");
            assert!(!allowed("altra", m, "1"), "{m}, finestra sconosciuta")
        }
        for m in free.iter().chain(&own) {
            assert!(all.contains(*m), "{m} non esiste più")
        }
    }
    #[test]
    fn small_rules() {
        assert_eq!(group_path(" Lavoro / Italia/ "), "Lavoro/Italia");
        assert!(inside("a/b", "a") && inside("a", "a") && !inside("ab", "a"));
        assert_eq!(good_size(&json!("1920x1080")), json!("1920x1080"));
        assert!(good_size(&json!("0x10")).is_null());
        assert_eq!(port(&json!("22")), Some(22));
        assert_eq!(port(&json!(70000)), None);
        assert!(bad_host("a b") && bad_host("") && !bad_host("srv"));
    }
    /// The language is one for the whole process, and the other tests run at the same time and compare Italian texts: so this
    /// one has a process of its own.
    #[test]
    fn another_language() {
        const ALONE: &str = "PLANCIA_TEST_LINGUA";
        if std::env::var_os(ALONE).is_none() {
            let mut me = std::process::Command::new(std::env::current_exe().unwrap());
            me.args(["--exact", "commands::tests::another_language"]).env(ALONE, "1");
            let out = me.output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
            return assert_eq!(i18n::get(), "it");
        }
        i18n::set("de-CH");
        assert_eq!(tr!("Modifica {0}", "{0}"), "{0} bearbeiten")
    }
}
