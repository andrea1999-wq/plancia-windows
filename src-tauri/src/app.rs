//! The program's only state, questions to the user and settings.
use crate::{
    ai::Assistant,
    audit::Audit,
    desk::Desks,
    explorer,
    hello::Hello,
    i18n,
    jobs::{Held, Jobs},
    pending::Pending,
    places::Places,
    rdp::Bridge,
    ssh::s,
    stepca,
    store::{Store, write_atomic},
    term::Tab,
    tr,
    transfer::Drops,
    tunnels::Tunnels,
    update::Updater,
    vault,
    vaults::{self, Vaults},
    vpn::{self, Vpns},
    x11,
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicI64, Ordering::SeqCst},
    },
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;
use tokio::sync::oneshot;

#[derive(Default)]
pub struct Q {
    pub title: String,
    pub text: Option<String>,
    pub danger: bool,
    pub fields: Vec<(String, bool)>,
    /// The names that are already there, one to be decided after the other.
    pub clash: Option<Value>,
    /// From one vault to another: both are shown with their colours.
    pub vaults: Option<Value>,
    /// A box to tick. The answer is then "1" or nothing.
    pub check: Option<String>,
    pub ok: String,
    /// A second way of doing it: whoever chooses this one answers with a word.
    pub other: Option<String>,
}
type Asks = HashMap<String, (oneshot::Sender<Option<Vec<String>>>, String)>;
pub struct App {
    pub h: AppHandle,
    pub places: Places,
    /** See `vaults::take`: nobody else is at work in the vault's folder until the end of the program. */
    _hold: Option<std::fs::File>,
    pub vaults: Vaults,
    pub store: Store,
    settings: RwLock<Map<String, Value>>,
    asks: Mutex<Asks>,
    pub tabs: Mutex<HashMap<String, Arc<Tab>>>,
    /** Where the text of a terminal about to open goes. */
    pub screens: Mutex<HashMap<String, tauri::ipc::Channel>>,
    pub rdp: Bridge,
    pub last: AtomicI64,
    pub tunnels: Tunnels,
    pub vpns: Vpns,
    pub ai: Assistant,
    pub audit: Audit,
    pub drops: Drops,
    /** What is under way with the files, on disk: for the clean-up after a crash. */
    pub pending: Arc<Pending>,
    pub jobs: Jobs,
    pub held: Mutex<Option<Held>>,
    pub desks: Desks,
    pub updater: Updater,
    pub hello: Hello,
    pub stepca: stepca::Certs,
    soon: AtomicBool,
}

pub fn defaults() -> Map<String, Value> {
    let shell = if cfg!(windows) {
        "powershell.exe".into()
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into())
    };
    json!({
        "lang": "auto",
        "syncFile": "",
        "lockMinutes": 15,
        "theme": "scuro",
        "fontSize": 14,
        "terminalKeys": "mobaxterm",
        "claudeCmd": "claude",
        "codexCmd": "codex",
        "aiDir": "",
        "shell": shell,
        "backupOnEdit": true,
        "rdpTabs": false,
        "monitor": true,
        "pqc": false,
        "mcp": false,
        "pasteFromVaults": false,
        "desks": {},
        "certFiles": {},
    })
    .as_object()
    .unwrap()
    .clone()
}
/// How long an unanswered question stays open.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(600);
/// A pending question. If whoever asked it gives up, it disappears from the window too: an answer given later would no
/// longer count.
struct Asked<'a>(&'a App, &'a str, &'a str);
impl Drop for Asked<'_> {
    fn drop(&mut self) {
        if self.0.asks.lock().unwrap().remove(self.2).is_some() {
            self.0.send(self.1, "ask-gone", json!(self.2))
        }
    }
}
impl App {
    /// `hold` comes from `vaults::take`.
    pub fn new(h: AppHandle, places: Places, hold: Option<std::fs::File>) -> Result<Self, String> {
        vpn::clean(places.vault_dir());
        let audit = Audit::new(&places);
        let pending = Pending::new(places.vault_dir());
        let store = Store::new(places.vault_dir()).map_err(|e| e.to_string())?;
        let mut set = defaults();
        if let Some(Value::Object(o)) =
            std::fs::read_to_string(places.settings()).ok().and_then(|t| serde_json::from_str(&t).ok())
        {
            set.extend(o)
        }
        store.set_sync_file(set["syncFile"].as_str().unwrap_or(""));
        let hello = Hello::new(&places);
        let a = Self {
            h,
            places,
            _hold: hold,
            vaults: Default::default(),
            store,
            hello,
            settings: RwLock::new(set),
            asks: Default::default(),
            tabs: Default::default(),
            screens: Default::default(),
            rdp: Default::default(),
            last: vault::now().into(),
            tunnels: Default::default(),
            vpns: Default::default(),
            ai: Default::default(),
            audit,
            drops: Default::default(),
            pending,
            jobs: Default::default(),
            held: Default::default(),
            desks: Default::default(),
            updater: Default::default(),
            stepca: Default::default(),
            soon: false.into(),
        };
        a.apply_lang();
        Ok(a)
    }
    /// Experimental post-quantum methods, from the advanced settings. The established ones are always on.
    pub fn pqc(&self) -> bool {
        self.settings.read().unwrap().get("pqc") == Some(&Value::Bool(true))
    }
    pub fn settings(&self) -> Value {
        Value::Object(self.settings.read().unwrap().clone())
    }
    pub fn set(&self, f: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
        let mut w = self.settings.write().unwrap();
        f(&mut w);
        write_atomic(&self.places.settings(), &serde_json::to_string_pretty(&*w).unwrap()).map_err(|e| e.to_string())
    }
    pub fn apply_lang(&self) {
        i18n::set(&language(&self.settings()))
    }

    pub fn send(&self, win: &str, event: &str, data: Value) {
        let _ = self.h.emit_to(win, "plancia", json!([event, data]));
    }
    pub fn all(&self, event: &str, data: Value) {
        for w in self.h.webview_windows().into_keys() {
            self.send(&w, event, data.clone())
        }
    }
    pub fn window_of(&self, session: &str) -> String {
        let w = format!("desk-{session}");
        if self.h.get_webview_window(&w).is_some() { w } else { "main".into() }
    }

    /// The question appears in the window that caused it; if that window closes or doesn't answer, or nobody decides
    /// within ten minutes, it counts as cancelled.
    pub async fn ask(&self, win: &str, q: Q) -> Option<Vec<String>> {
        self.ask_within(win, q, PATIENCE).await.ok().flatten()
    }
    /// `Err` = nobody has answered: Plancia was locked, or the time is over. That isn't a no.
    pub async fn ask_within(&self, win: &str, q: Q, patience: std::time::Duration) -> Result<Option<Vec<String>>, ()> {
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.asks.lock().unwrap().insert(id.clone(), (tx, win.into()));
        let _asked = Asked(self, win, &id);
        let mut v = json!({ "id": id, "title": q.title, "ok": q.ok, "danger": q.danger });
        if let Some(t) = q.text {
            v["text"] = json!(t)
        }
        if !q.fields.is_empty() {
            v["fields"] = q.fields.into_iter().map(|(l, x)| json!({ "label": l, "secret": x })).collect()
        }
        for (k, x) in [("clash", q.clash), ("vaults", q.vaults), ("check", q.check.map(Value::from))] {
            if let Some(x) = x {
                v[k] = x
            }
        }
        if let Some(t) = q.other {
            v["other"] = json!(t)
        }
        if self.h.get_webview_window(win).is_none() || self.h.emit_to(win, "plancia", json!(["ask", v])).is_err() {
            return Err(());
        }
        tokio::time::timeout(patience, rx).await.map_err(|_| ())?.map_err(|_| ())
    }
    /// For a "no" with consequences: None = nobody has answered.
    pub async fn decide(&self, title: String, text: String, ok: String) -> Option<bool> {
        let q = Q { title, text: Some(text), ok, danger: true, ..Q::default() };
        self.ask_within("main", q, PATIENCE).await.ok().map(|a| a.is_some())
    }
    pub async fn confirm(&self, title: String, text: String, ok: String, danger: bool) -> bool {
        self.confirm_in("main", title, text, ok, danger).await
    }
    pub async fn confirm_in(&self, win: &str, title: String, text: String, ok: String, danger: bool) -> bool {
        self.ask(win, Q { title, text: Some(text), ok, danger, ..Q::default() }).await.is_some()
    }
    pub fn answer(&self, win: &str, id: &str, v: Option<Vec<String>>) {
        let mut a = self.asks.lock().unwrap();
        if a.get(id).is_some_and(|x| x.1 == win) {
            let _ = a.remove(id).unwrap().0.send(v);
        }
    }
    pub fn drop_asks(&self, win: Option<&str>) {
        self.asks.lock().unwrap().retain(|_, x| win.is_some_and(|w| w != x.1))
    }

    pub fn snapshot(&self) -> Value {
        // Whether Plancia starts with the PC is up to the system, not to a setting of ours: it can be turned off from
        // Task Manager too.
        let autostart = self.h.autolaunch().is_enabled().unwrap_or(false);
        let l = |k| self.store.items(k);
        let desks: Vec<String> =
            self.h.webview_windows().into_keys().filter_map(|k| k.strip_prefix("desk-").map(String::from)).collect();
        let sessions: Vec<Value> = l("session")
            .into_iter()
            .map(|mut x| {
                let p = x.as_object_mut().unwrap().shift_remove("password").is_some();
                x["hasPassword"] = json!(p);
                x
            })
            .collect();
        json!({
            "status": self.store.status(),
            "sync": self.store.sync_state(),
            "groups": l("gruppo").iter().map(|g| g["path"].clone()).collect::<Vec<_>>(),
            "colors": l("gruppo")
                .iter()
                .filter(|g| g["color"].is_string())
                .map(|g| (s(g, "path").to_string(), g["color"].clone()))
                .collect::<Map<_, _>>(),
            "settings": self.settings(),
            "platform": if cfg!(windows) { "win32" } else { "linux" },
            "explorer": explorer::ready(),
            "lang": i18n::get(),
            "version": env!("CARGO_PKG_VERSION"),
            "vaults": vaults::list(self),
            "hello": self.hello.state(),
            "autostart": autostart,
            "quiet": crate::quiet(),
            "sessions": sessions,
            "keys": l("key")
                .iter()
                .map(|k| {
                    let (c, p) = (k["certificate"].is_string(), k["password"].is_string());
                    json!({ "id": k["id"], "name": k["name"], "certificate": c, "stepCa": k["stepCa"], "hasPassword": p })
                })
                .collect::<Vec<_>>(),
            "hostCas": l("hostca"),
            "tunnels": l("tunnel")
                .into_iter()
                .map(|mut t| {
                    t["live"] = self.tunnels.state(s(&t, "id"));
                    t
                })
                .collect::<Vec<_>>(),
            "snippets": l("snippet"),
            "x11": x11::available(),
            "auditWaiting": self.audit.waiting(),
            "openvpn": vpn::program().is_some(),
            "vpns": l("vpn")
                .into_iter()
                .map(|mut v| {
                    let o = v.as_object_mut().unwrap();
                    o.shift_remove("config");
                    let p = o.shift_remove("password").is_some();
                    v["hasPassword"] = json!(p);
                    v["live"] = self.vpns.state(s(&v, "id"));
                    v
                })
                .collect::<Vec<_>>(),
            "desks": desks,
            "update": if self.store.status() == "aperto" { self.updater.state() } else { json!({ "state": "spento" }) },
        })
    }
    pub fn push(&self) {
        self.all("state", self.snapshot())
    }
    /// Like push, but groups changes close together (tunnels and VPNs make many).
    pub fn push_soon(&'static self) {
        if !self.soon.swap(true, SeqCst) {
            tauri::async_runtime::spawn(async {
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                self.soon.store(false, SeqCst);
                self.push()
            });
        }
    }
    pub fn put(&self, v: Vec<Value>) -> Result<(), String> {
        self.store.put(v)?;
        self.push();
        Ok(())
    }
    pub fn remove(&self, id: &str) -> Result<(), String> {
        self.store.remove(id)?;
        self.push();
        Ok(())
    }
    pub fn lock(&self) {
        if self.store.status() == "aperto" {
            self.store.lock();
            // What is running goes on, files dragged into the window too: a long copy would never end otherwise.
            self.hold(None);
            self.stepca.clear();
            self.drop_asks(None);
            self.all("ask-clear", Value::Null);
            self.push()
        }
    }
    /// A sentence for the user that isn't the answer to a command.
    pub fn notice(&self, message: &str, bad: bool) {
        // It stays until it is read: what was left out or found after a crash isn't told a second time.
        self.send("main", "notice", json!({ "message": message, "bad": bad, "keep": true }))
    }
    /// What the clean-up at start has found, as soon as somebody is there to read it.
    pub fn tell_news(&self) {
        if self.store.status() == "aperto" {
            self.pending.news().iter().for_each(|m| self.notice(m, true))
        }
    }
    /// A request is waiting for the user: it flashes in the taskbar, without stealing the keyboard from what is being
    /// typed.
    pub fn call_user(&self) {
        if let Some(w) = self.h.get_webview_window("main")
            && !w.is_focused().unwrap_or(true)
        {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Critical));
        }
    }
    pub fn touch(&self) {
        self.last.store(vault::now(), SeqCst)
    }
}
/// What a window shows before its page is there: the page's own background, see `--bg` in src/ui/styles/base.css.
pub fn paper(set: &Value) -> tauri::window::Color {
    if s(set, "theme") == "chiaro" {
        tauri::window::Color(0xf4, 0xf5, 0xf8, 255)
    } else {
        tauri::window::Color(0x0c, 0x0e, 0x14, 255)
    }
}
pub fn language(set: &Value) -> String {
    let l = s(set, "lang");
    if !l.is_empty() && l != "auto" {
        l.into()
    } else {
        test("PLANCIA_LANG").or_else(sys_locale::get_locale).unwrap_or_else(|| "en".into())
    }
}
/// Variables used only by the tests: in the distributed program they don't exist.
pub fn test(k: &str) -> Option<String> {
    if cfg!(debug_assertions) { std::env::var(k).ok() } else { None }
}
pub fn invalid() -> String {
    tr!("Valore non valido")
}

/// Empty fields aren't written, as in the Electron version: the merge between devices compares whole entries.
pub fn clean(mut v: Value) -> Value {
    v.as_object_mut().unwrap().retain(|_, x| !x.is_null());
    v
}

/// Work that keeps a processor or a disk busy: away from the threads that answer to the windows.
pub async fn heavy<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.expect("operazione interrotta")
}

/// User name and password of a session, asked for if they aren't saved.
pub async fn login(app: &App, x: &Value, anonymous: bool) -> Result<(String, String), String> {
    let (mut user, mut password) = (s(x, "user").to_string(), x["password"].as_str().map(String::from));
    if anonymous && user.is_empty() {
        return Ok(("anonymous".into(), "anonymous@".into()));
    }
    if user.is_empty() || password.is_none() {
        let s3 = x["kind"] == "s3";
        let mut fields = vec![(if s3 { tr!("Chiave segreta") } else { tr!("Password") }, true)];
        if user.is_empty() {
            fields.insert(0, (if s3 { tr!("Chiave di accesso") } else { tr!("Utente") }, false))
        }
        let mut r = app
            .ask("main", Q { title: tr!("Accesso a {0}", s(x, "name")), fields, ok: tr!("Collegati"), ..Q::default() })
            .await
            .ok_or_else(|| tr!("Annullato"))?;
        password = r.pop();
        if let Some(u) = r.pop() {
            user = u
        }
    }
    Ok((user, password.unwrap_or_default()))
}
