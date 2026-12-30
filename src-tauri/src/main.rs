#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Plancia: comandi dell'interfaccia e finestre.
mod ai; mod app; mod audit; mod clip; mod desk; mod exec; mod ext; mod files; mod ftp; mod guard; mod hello; mod ident; mod keyboard; mod lines; mod mcp; mod mirror; mod moba; mod mon; #[cfg(any(windows, target_os = "linux"))] mod peer; mod rdp; mod s3; mod ssh; mod term; mod trace; mod tunnels; mod update; mod vpn; mod x11;
use plancia_motore::{drive, i18n, risk, store, tr, vault, vpnconf};
use app::{App, Q, defaults, invalid, test};
use serde_json::{Value, json};
use tokio_rustls::rustls;
use risk::{classify, hidden};
use ssh::s;
use std::{collections::BTreeSet, path::{Path, PathBuf}, sync::{OnceLock, atomic::{AtomicBool, Ordering::SeqCst}}, time::Duration};
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use term::{Op, arg};

static APP: OnceLock<App> = OnceLock::new();
pub fn app() -> &'static App { APP.get().expect("avvio") }
type R = Result<Value, String>;
const OK: R = Ok(Value::Null);

fn text(v: &Value, max: usize) -> Result<String, String> { match v { Value::Null => Ok(String::new()), Value::String(t) if t.chars().count() <= max => Ok(t.trim().into()), _ => Err(invalid()) } }
fn port(v: &Value) -> Option<u16> { v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0) }
fn new_id() -> String { uuid::Uuid::new_v4().to_string() }
fn bad_host(h: &str) -> bool { h.is_empty() || h.contains(|c: char| c.is_whitespace() || c == '/') }
fn good_size(v: &Value) -> Value { let ok = v.as_str().and_then(|t| t.split_once('x')).is_some_and(|(a, b)| [a, b].iter().all(|n| (3..=4).contains(&n.len()) && !n.starts_with('0') && n.bytes().all(|c| c.is_ascii_digit()))); if ok { v.clone() } else { Value::Null } }
/// I campi vuoti non si scrivono, come nella versione Electron: l'unione fra dispositivi confronta gli elementi per intero.
pub fn clean(mut v: Value) -> Value { v.as_object_mut().unwrap().retain(|_, x| !x.is_null()); v }
async fn heavy<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T { tokio::task::spawn_blocking(f).await.expect("operazione interrotta") }

// ---------- gruppi ----------
/// "Lavoro / Italia/" → "Lavoro/Italia"
fn group_path(v: &str) -> String { v.split('/').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("/") }
fn inside(p: &str, g: &str) -> bool { p == g || p.strip_prefix(g).is_some_and(|r| r.starts_with('/')) }
fn group_items(paths: impl IntoIterator<Item = String>) -> Vec<Value> { paths.into_iter().collect::<BTreeSet<_>>().into_iter().filter(|p| !p.is_empty() && app().store.get(&format!("gruppo:{p}")).is_none()).map(|p| json!({ "id": format!("gruppo:{p}"), "type": "gruppo", "updatedAt": 0, "path": p })).collect() }
/// Sposta tutto ciò che sta in un gruppo: serve per rinominarlo e per eliminarlo (i server non si cancellano mai).
fn regroup(from: &str, to: &str, keep: bool) -> Result<(), String> {
    let mv = |p: &str| format!("{to}{}", &p[from.len()..]).trim_start_matches('/').to_string(); let old: Vec<Value> = app().store.items("gruppo").into_iter().filter(|g| inside(s(g, "path"), from)).collect();
    let mut now: Vec<Value> = app().store.items("session").into_iter().filter(|x| inside(s(x, "folder"), from)).collect(); for x in &mut now { x["folder"] = json!(mv(s(x, "folder"))) }
    let mut next: BTreeSet<String> = old.iter().map(|g| mv(s(g, "path"))).chain(now.iter().map(|x| s(x, "folder").to_string())).collect(); if keep { next.insert(to.into()); }
    let mut new = group_items(next.clone()); for n in &mut new { if let Some(g) = old.iter().find(|g| (keep || s(g, "path") != from) && mv(s(g, "path")) == s(n, "path") && g["color"].is_string()) { n["color"] = g["color"].clone() } }
    now.extend(new); if !now.is_empty() { app().put(now)? }
    for g in old { if !next.contains(s(&g, "path")) { app().remove(s(&g, "id"))? } } Ok(())
}

/// Nomi dei colori: le tinte stanno in src/shared/colors.ts.
const COLOURS: [&str; 8] = ["rosso", "arancio", "giallo", "verde", "acqua", "blu", "viola", "rosa"];
/// Vuoto = nessun colore suo: prende quello del gruppo che lo contiene.
fn colour(path: &str, c: &str) -> Result<(), String> {
    if !c.is_empty() && !COLOURS.contains(&c) { return Err(invalid()) } let Some(mut g) = app().store.get_as(&format!("gruppo:{path}"), "gruppo") else { return Ok(()) };
    if s(&g, "color") == c { return Ok(()) } if c.is_empty() { g.as_object_mut().unwrap().shift_remove("color"); } else { g["color"] = json!(c) } app().put(vec![g])
}

// ---------- sessioni e chiavi ----------
/// Tipi di sessione con la porta di norma.
const KINDS: [(&str, u16); 14] = [("ssh", 22), ("sftp", 22), ("mosh", 22), ("rdp", 3389), ("vnc", 5900), ("xdmcp", 177), ("telnet", 23), ("rsh", 513), ("seriale", 1), ("wsl", 1), ("ftp", 21), ("s3", 443), ("browser", 443), ("", 0)];
/// Campi propri di ogni tipo, controllati: quello che non serve non si salva.
fn extras(kind: &str, v: &Value) -> R {
    let one = |k: &str, l: &[&str]| { let x = s(v, k); if l.contains(&x) { json!(x) } else { Value::Null } }; let word = |k: &str| text(&v[k], 500).map(|t| if t.is_empty() { Value::Null } else { json!(t) });
    let baud = match &v["baud"] { Value::Null => Some(115200), x => x.as_u64().or_else(|| x.as_str()?.trim().parse().ok()).filter(|n| (50..=4_000_000).contains(n)) }; if kind == "seriale" && baud.is_none() { return Err(tr!("Velocità non valida")) }
    let line = s(v, "line"); let b = line.as_bytes(); let line = b.len() == 3 && (b'5'..=b'8').contains(&b[0]) && b"NEO".contains(&b[1]) && b"12".contains(&b[2]);
    Ok(json!({ "baud": if kind == "seriale" { json!(baud) } else { Value::Null }, "line": if kind == "seriale" && line { v["line"].clone() } else { Value::Null }, "flow": if kind == "seriale" { one("flow", &["rts", "xon"]) } else { Value::Null },
        "tls": match kind { "ftp" => one("tls", &["implicit", "none"]), "s3" => one("tls", &["none"]), _ => Value::Null }, "region": if kind == "s3" { word("region")? } else { Value::Null }, "bucket": if kind == "s3" { word("bucket")? } else { Value::Null }, "url": Value::Null }))
}
fn session_save(v: &Value) -> R {
    let a = app(); let old = a.store.get_as(s(v, "id"), "session"); let kind = KINDS.iter().find(|k| k.0 == s(v, "kind") && k.1 > 0).map_or("ssh", |k| k.0); let (rdp, ssh) = (kind == "rdp", matches!(kind, "ssh" | "sftp" | "mosh")); let mut more = extras(kind, v)?; let (mut host, mut port) = (text(&v["host"], 500)?, port(&v["port"]));
    match kind {
        "browser" => { let t = text(&v["url"], 2000)?; let u = reqwest::Url::parse(&if t.contains("://") { t } else { format!("https://{t}") }).ok().filter(|u| ["http", "https"].contains(&u.scheme()) && u.host_str().is_some()).ok_or_else(|| tr!("Indirizzo della pagina non valido"))?; host = u.host_str().unwrap().into(); port = u.port_or_known_default(); more["url"] = json!(u.as_str()) }
        "seriale" => { port = Some(1); if host.is_empty() || host.contains(char::is_whitespace) { return Err(tr!("Scegli la porta seriale")) } } "wsl" => { port = Some(1); if host.is_empty() { host = "wsl".into() } if host.starts_with('-') || hidden(&host) { return Err(invalid()) } }
        _ => if bad_host(&host) { return Err(tr!("Indirizzo del server non valido")) }
    }
    let port = port.ok_or_else(|| tr!("Porta non valida"))?; let id = old.as_ref().map_or_else(new_id, |o| s(o, "id").into()); let folder = group_path(&text(&v["folder"], 500)?); let name = text(&v["name"], 500)?;
    let opt = |t: String| if t.is_empty() { Value::Null } else { json!(t) }; let flag = |on: bool| if on { json!(true) } else { Value::Null };
    let password = match &v["password"] { Value::Null => old.as_ref().map_or(Value::Null, |o| o["password"].clone()), Value::String(p) if p.is_empty() => Value::Null, Value::String(p) if p.chars().count() <= 500 => json!(p), _ => return Err(invalid()) };
    let mac = match text(&v["mac"], 40)? { t if t.is_empty() => Value::Null, t => json!(exec::mac_text(exec::mac(&t).ok_or_else(|| tr!("Indirizzo MAC non valido: per esempio aa:bb:cc:dd:ee:ff"))?)) };
    // Si parte dall'elemento di prima: i campi di versioni più nuove non si perdono.
    let mut n = old.unwrap_or_else(|| json!({ "id": id, "type": "session" }));
    for (k, x) in json!({ "updatedAt": 0, "kind": kind, "name": if name.is_empty() { host.clone() } else { name }, "folder": folder, "host": host, "port": port, "user": text(&v["user"], 500)?, "domain": opt(text(&v["domain"], 500)?),
        "auth": if ssh && ["key", "agent"].contains(&s(v, "auth")) { s(v, "auth") } else { "password" }, "keyId": opt(text(&v["keyId"], 500)?), "jumpId": if s(v, "jumpId") == id || matches!(kind, "mosh" | "xdmcp" | "wsl" | "seriale") { Value::Null } else { opt(text(&v["jumpId"], 500)?) }, "vpnId": if !matches!(kind, "wsl" | "seriale") && a.store.get_as(s(v, "vpnId"), "vpn").is_some() { v["vpnId"].clone() } else { Value::Null },
        "notes": opt(text(&v["notes"], 5000)?), "password": password, "legacy": flag(v["legacy"] == true), "tmux": flag(kind == "ssh" && v["tmux"] == true), "mac": mac, "x11": flag(kind == "ssh" && v["x11"] == true), "x11Clipboard": flag(kind == "ssh" && v["x11"] == true && v["x11Clipboard"] == true), "size": if rdp { good_size(&v["size"]) } else { Value::Null } }).as_object().unwrap().iter().chain(more.as_object().unwrap()) { n[k] = x.clone() }
    n["noClip"] = flag(matches!(kind, "rdp" | "vnc") && v["noClip"] == true); let mut all = vec![clean(n)]; all.extend(group_items([folder])); a.put(all)?; Ok(json!(id))
}
pub fn read_key(f: &Path) -> Result<Value, String> {
    if std::fs::metadata(f).map_err(|e| e.to_string())?.len() > 65536 { return Err(tr!("Il file non sembra una chiave SSH")) }
    let t = std::fs::read_to_string(f).map_err(|_| tr!("Il file non sembra una chiave SSH"))?; if ["ssh-", "ecdsa-", "---- BEGIN SSH2 PUBLIC"].iter().any(|p| t.trim_start().starts_with(p)) { return Err(tr!("Questa è la chiave pubblica: serve quella privata")) }
    if !ssh::locked(&t) { ssh::load_key(&t, None).map_err(|_| tr!("Il file non è una chiave privata SSH riconosciuta"))?; }
    Ok(json!({ "id": new_id(), "type": "key", "updatedAt": 0, "name": f.file_name().unwrap_or_default().to_string_lossy(), "privateKey": t }))
}
async fn pick(title: String, folder: bool, filter: Option<(String, &'static [&'static str])>) -> Option<PathBuf> {
    heavy(move || { let mut d = app().h.dialog().file().set_title(title); if let Some(w) = app().h.get_webview_window("main") { d = d.set_parent(&w) } if let Some((n, x)) = filter { d = d.add_filter(n, x) } if folder { d.blocking_pick_folder() } else { d.blocking_pick_file() } }).await?.into_path().ok()
}

// ---------- appunti ----------
/// Vero se questa sessione può leggere e cambiare gli appunti del PC.
fn shares(id: &str) -> bool { app().store.get_as(id, "session").is_none_or(|x| x["noClip"] != true) }
async fn paste(bracketed: bool) -> R {
    let t: String = heavy(|| clip::with(|c| c.get_text())).await.unwrap_or_default().replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| matches!(c, '\t' | '\n') || !c.is_control()).collect(); let l: Vec<&str> = t.trim_end().split('\n').collect(); let n = l.len();
    if !bracketed && (n > 1 || t.ends_with('\n')) {
        let first: String = l.iter().take(12).copied().collect::<Vec<_>>().join("\n").chars().take(1200).collect(); let more = if n > 12 { tr!("\n… altre {0} righe", n - 12) } else { String::new() };
        if !app().confirm(if n > 1 { tr!("Incollare {0} righe?", n) } else { tr!("Incollare anche l'Invio?") }, tr!("Il server le eseguirà subito.\n\n{0}{1}", first, more), tr!("Incolla"), false).await { return Ok(json!("")) }
    }
    Ok(json!(t))
}

// ---------- desktop remoti ----------
/// Utente e password di una sessione, chiesti se non sono salvati.
pub async fn login(a: &App, x: &Value, anonymous: bool) -> Result<(String, String), String> {
    let (mut user, mut password) = (s(x, "user").to_string(), x["password"].as_str().map(String::from)); if anonymous && user.is_empty() { return Ok(("anonymous".into(), "anonymous@".into())) }
    if user.is_empty() || password.is_none() {
        let s3 = x["kind"] == "s3"; let mut fields = vec![(if s3 { tr!("Chiave segreta") } else { tr!("Password") }, true)]; if user.is_empty() { fields.insert(0, (if s3 { tr!("Chiave di accesso") } else { tr!("Utente") }, false)) }
        let mut r = a.ask("main", Q { title: tr!("Accesso a {0}", s(x, "name")), fields, ok: tr!("Collegati"), ..Q::default() }).await.ok_or_else(|| tr!("Annullato"))?; password = r.pop(); if let Some(u) = r.pop() { user = u }
    }
    Ok((user, password.unwrap_or_default()))
}
async fn vnc_login(win: &str, id: &str, user: bool) -> R {
    let a = app(); let x = a.store.get_as(id, "session").filter(|x| x["kind"] == "vnc").ok_or_else(|| tr!("Sessione non trovata"))?; 
    // La password salvata esce solo adesso: il ponte ha già controllato il tipo di sicurezza e, se c'è, l'identità del server.
    if x["password"].is_string() && (!user || !s(&x, "user").is_empty()) { return Ok(json!({ "password": x["password"], "username": x["user"] })) } let mut fields = vec![(tr!("Password"), true)]; if user { fields.insert(0, (tr!("Utente"), false)) }
    let mut r = a.ask(win, Q { title: tr!("Accesso a {0}", s(&x, "name")), fields, ok: tr!("Collegati"), ..Q::default() }).await.ok_or_else(|| tr!("Annullato"))?; let password = r.pop(); Ok(json!({ "password": password, "username": r.pop() }))
}
async fn rdp_start(win: &str, id: &str) -> R {
    let a = app(); let x = a.store.get_as(id, "session").filter(|x| x["kind"] == "rdp").ok_or_else(|| tr!("Sessione non trovata"))?; let (mut user, mut domain, mut password) = (s(&x, "user").to_string(), s(&x, "domain").to_string(), x["password"].as_str().map(String::from));
    if let Some((d, u)) = user.clone().split_once('\\') && !d.is_empty() && !u.is_empty() { if domain.is_empty() && d != "." { domain = d.into() } user = u.into() }
    if user.is_empty() || password.is_none() {
        let mut fields = vec![(tr!("Password"), true)]; if user.is_empty() { fields.insert(0, (tr!("Utente"), false)) }
        let mut r = a.ask(win, Q { title: tr!("Accesso a {0}", s(&x, "name")), fields, ok: tr!("Collegati"), ..Q::default() }).await.ok_or_else(|| tr!("Annullato"))?; password = r.pop(); if let Some(u) = r.pop() { user = u }
    }
    let host = format!("{}:{}", s(&x, "host"), x["port"]); let (url, token) = rdp::ticket(a, x).await?; let layout = heavy(keyboard::layout).await; Ok(json!({ "url": url, "token": token, "user": user, "domain": domain, "password": password, "host": host, "layout": layout }))
}

// ---------- comandi dell'interfaccia ----------
async fn opened() -> R { app().touch(); app().push();
    // Se il drive non risponde l'archivio di questo PC si usa lo stesso: la lettura finisce per conto suo.
    let _ = tokio::time::timeout(Duration::from_secs(10), tokio::spawn(heavy(|| { audit::seal(app(), true); if app().store.sync() { app().push() } }))).await; tunnels::autostart(app()); tokio::spawn(app().updater.check(app(), true)); OK }
/// Chiude tunnel e VPN prima di uscire, e aspetta che i programmi delle VPN abbiano rimesso a posto le rotte.
fn quit() {
    static GOING: AtomicBool = AtomicBool::new(false); if GOING.swap(true, SeqCst) { return } let p = app(); for w in p.h.webview_windows().values() { let _ = w.hide(); } mcp::stop(p); p.drops.clear(); p.tunnels.stop_all(); p.vpns.stop_all();
    tauri::async_runtime::spawn(async move { p.vpns.quiet().await; let _ = tokio::time::timeout(Duration::from_secs(2), tokio::spawn(heavy(|| app().audit.retry()))).await; p.h.exit(0) });
}
/// Quello che si interrompe chiudendo Plancia, in parole.
fn running() -> Vec<String> {
    let p = app(); let n = p.tabs.lock().unwrap().values().filter(|t| t.alive.load(SeqCst)).count(); let k = p.h.webview_windows().keys().filter(|k| k.starts_with("desk-")).count().max(p.rdp.live.load(SeqCst)); let m = p.tunnels.active(); let mut l = vec![];
    match n { 0 => {} 1 => l.push(tr!("1 sessione")), n => l.push(tr!("{0} sessioni", n)) } match k { 0 => {} 1 => l.push(tr!("1 desktop remoto")), k => l.push(tr!("{0} desktop remoti", k)) } if m > 0 { l.push(tr!("{0} tunnel", m)) } l
}
async fn run(win: &str, m: &str, a: &[Value]) -> R {
    let p = app(); let (a0, a1) = (arg(a, 0).to_string(), arg(a, 1).to_string()); let v = a.first().unwrap_or(&Value::Null);
    if m == "testOut" && test("PLANCIA_TEST").is_some() { println!("@@{}", json!([a0, a1])); return OK }
    match m {
        "note" => { trace::note("finestra", &a0); return OK }
        "logExport" => { let Some(f) = save_as(trace::name(), p.h.path().download_dir().ok()).await else { return Ok(json!(false)) }; let t = heavy(|| trace::collect(app())).await; store::write_private(&f, t.as_bytes()).map_err(|e| e.to_string())?; if test("PLANCIA_TEST").is_none() { let _ = p.h.opener().reveal_item_in_dir(f); } return Ok(json!(true)) }
        "state" => return Ok(p.snapshot()), "activity" => { p.touch(); return OK }
        // La lingua si sceglie anche prima di aprire l'archivio; il resto delle impostazioni no.
        "lang" => { if !["auto", "it", "en", "de"].contains(&a0.as_str()) { return Err(invalid()) } p.set(|o| { o.insert("lang".into(), json!(a0)); })?; p.apply_lang(); p.push(); return OK }
        "create" => { heavy(move || p.store.create(&a0)).await?; return opened().await }
        "unlock" => { heavy(move || p.store.unlock(&a0).inspect(|()| p.hello.typed())).await?; return opened().await } "helloUnlock" => { heavy(|| p.store.unlock_with(|k| p.hello.key(k))).await.inspect_err(|_| p.push())?; return opened().await }
        "drives" => { let l = heavy(|| drive::find(&home()).into_iter().map(|d| { let f = d.file(); json!({ "name": d.name, "file": f.to_string_lossy(), "here": f.is_file() }) }).collect::<Vec<_>>()).await; return Ok(json!(l)) }
        "adopt" => { let f = if a1.is_empty() { pick(tr!("Scegli il file archivio.plancia nel tuo drive"), false, Some((tr!("Archivio Plancia"), &["plancia"]))).await } else { Some(on_drive(a1).await?) }; let Some(f) = f else { return OK }; let g = f.to_string_lossy().into_owned(); heavy(move || p.store.adopt(&f, &a0)).await?; p.set(|o| { o.insert("syncFile".into(), json!(g)); })?; p.store.set_sync_file(&g); return opened().await }
        _ if p.store.status() != "aperto" => return Err(tr!("Plancia è bloccata")), _ => {}
    }
    Ok(match m {
        "lock" => { p.lock(); Value::Null }
        "password" => { let n = heavy(move || p.store.change_password(&a0, &a1)).await?;
            // La chiave è nuova: anche lo sblocco con Windows Hello va rifatto. Se non riesce si spegne.
            if p.hello.on() && heavy(|| p.store.key().is_none_or(|u| p.hello.set(&u).is_err())).await { p.hello.off(); p.send("main", "notice", json!({ "message": tr!("Password cambiata. Windows Hello è spento: riaccendilo nelle Impostazioni") })) } p.push();
            if n > 0 { p.send("main", "notice", json!({ "message": tr!("Password cambiata. {0} copie di backup però non si leggono o hanno ancora la password di prima", n), "bad": true })) } Value::Null }
        "answer" => { p.answer(win, &a0, a.get(1).and_then(|x| serde_json::from_value(x.clone()).ok())); Value::Null }
        "helloSet" => { if a.first() == Some(&json!(true)) { heavy(|| p.store.key().ok_or_else(|| tr!("Plancia è bloccata")).and_then(|u| p.hello.set(&u).map_err(String::from))).await? } else { p.hello.off() } p.push(); Value::Null }
        "autostartSet" => { let l = p.h.autolaunch(); if a.first() == Some(&json!(true)) { l.enable() } else { l.disable() }.map_err(|e| e.to_string())?; p.push(); Value::Null }
        "settings" => { let d = defaults(); p.set(|o| for (k, x) in v.as_object().into_iter().flatten() { if k != "syncFile" && k != "desks" && k != "mcp" && d.get(k).is_some_and(|y| std::mem::discriminant(y) == std::mem::discriminant(x)) { o.insert(k.clone(), x.clone()); } })?; p.apply_lang(); p.push(); Value::Null }
        "syncPick" => { if let Some(f) = pick(tr!("Scegli una cartella dentro il tuo drive"), true, None).await { sync_to(f.join("archivio.plancia").to_string_lossy().into_owned()).await? } Value::Null }
        "syncDrive" => { let f = on_drive(a0).await?; let g = f.clone(); heavy(move || std::fs::create_dir_all(g.parent().unwrap())).await.map_err(|e| e.to_string())?; sync_to(f.to_string_lossy().into_owned()).await?; Value::Null }
        "syncOff" => { sync_to(String::new()).await?; Value::Null }
        "syncNow" => { heavy(|| p.store.sync()).await; p.push(); Value::Null }
        "mcpSet" => {
            let on = a.first() == Some(&json!(true)); if on && !p.confirm(tr!("Aprire Plancia ad altri programmi AI?"), tr!("I programmi collegati potranno usare i permessi che imposti qui, senza altre conferme. L’accesso è limitato alle sessioni SSH con AI attiva; il terminale può contenere testo già presente."), tr!("Apri"), false).await { return Ok(json!(false)) }
            p.set(|o| { o.insert("mcp".into(), json!(on)); })?; mcp::apply(p).await?; p.audit.add(json!({ "client": "utente", "host": "", "action": if on { "MCP acceso" } else { "MCP spento" } })); p.push(); json!(on)
        }
        "mcpPermission" => {
            if win != "main" || !matches!(a0.as_str(), "list" | "terminal" | "status") { return Err(invalid()) }
            let on = a.get(1).and_then(Value::as_bool).ok_or_else(invalid)?;
            p.set(|o| {
                let set = o.entry("mcpPermissions".to_owned()).or_insert(Value::Null);
                let mut perms = mcp::Permissions::from_settings(&json!({ "mcpPermissions": set })).json();
                perms[a0.as_str()] = json!(on);
                *set = perms;
            })?;
            p.audit.add(json!({ "client": "utente", "host": "", "action": "permesso MCP", "outcome": format!("{a0}: {on}") }));
            p.push(); json!(on)
        }
        "mcpSetup" => mcp::setup(),
        "aiDirPick" => { if let Some(f) = pick(String::new(), true, None).await { p.set(|o| { o.insert("aiDir".into(), json!(f)); })?; p.push() } Value::Null }
        "sessionSave" => session_save(v)?,
        "sessionMove" => { let mut x = p.store.get_as(&a0, "session").ok_or_else(|| tr!("Sessione non trovata"))?; let (to, from) = (group_path(&a1), s(&x, "folder").to_string()); if to != from { x["folder"] = json!(to); let mut l = vec![x]; l.extend(group_items([to, from])); p.put(l)? } Value::Null }
        // Primo valore vuoto = gruppo nuovo.
        "groupSave" => { let (from, to) = (group_path(&a0), group_path(&a1)); if to.is_empty() { return Err(tr!("Scrivi il nome del gruppo")) } if from != to { if from.is_empty() { let l = group_items([to.clone()]); if !l.is_empty() { p.put(l)? } } else if inside(&to, &from) { return Err(tr!("Un gruppo non può stare dentro se stesso")) } else { regroup(&from, &to, true)? } } if let Some(c) = a.get(2).and_then(Value::as_str) { colour(&to, c)? } Value::Null }
        "groupDelete" => { let g = group_path(&a0); if g.is_empty() || !p.confirm(tr!("Eliminare il gruppo {0}?", g), tr!("I server non si cancellano: passano al gruppo superiore."), tr!("Elimina"), true).await { return Ok(json!(false)) } regroup(&g, g.rsplit_once('/').map_or("", |x| x.0), false)?; json!(true) }
        "sessionDelete" => { if let Some(t) = p.store.items("tunnel").iter().find(|t| t["sessionId"] == a0) { return Err(tr!("Usata dal tunnel \"{0}\": elimina prima quello", s(t, "name"))) } p.remove(&a0)?; Value::Null }
        "keyImport" => { let Some(f) = pick(tr!("Scegli la chiave privata"), false, None).await else { return OK }; let k = read_key(&f)?; let id = k["id"].clone(); p.put(vec![k])?; id }
        "keyDelete" => { if p.store.items("session").iter().any(|x| x["keyId"] == a0 && x["auth"] == "key") { return Err(tr!("La chiave è usata da almeno una sessione")) } p.remove(&a0)?; Value::Null }
        "snippetSave" => { let command = text(&v["command"], 8000)?.replace("\r\n", "\n").replace('\r', "\n"); if command.is_empty() { return Err(tr!("Scrivi il comando")) } if hidden(&command) { return Err(tr!("Il comando contiene caratteri invisibili")) }
            let id = p.store.get_as(s(v, "id"), "snippet").map_or_else(new_id, |o| s(&o, "id").into()); let name = text(&v["name"], 500)?; let name = if name.is_empty() { command.lines().next().unwrap().chars().take(60).collect() } else { name }; p.put(vec![json!({ "id": id, "type": "snippet", "updatedAt": 0, "name": name, "folder": text(&v["folder"], 500)?, "command": command })])?; json!(id) }
        "snippetDelete" => { p.remove(&a0)?; Value::Null }
        "openSsh" => { let (c, r) = size(a, 2); let i = a.get(4).filter(|x| x.is_object()).map(|x| (s(x, "run"), s(x, "name"))); if i.is_some_and(|i| i.0.is_empty() || i.1.is_empty() || hidden(i.1)) { return Err(invalid()) } term::open_ssh(p, a0.clone(), &a1, c, r, i).await.inspect_err(|e| ai::not_opened(p, &a0, e))?; Value::Null }
        // Stato del server: la seconda voce chiede anche i processi (dashboard aperta).
        "monStart" => { if let Some(t) = tab(&a0) { if t.kind == "ssh" { mon::start(p, &t, if a.get(1) == Some(&json!(true)) { mon::What::Detail } else { mon::What::Base }) } } Value::Null }
        "monStop" => { if let Some(t) = tab(&a0) { t.mons.stop(if a.get(1) == Some(&json!(true)) { mon::What::Detail } else { mon::What::Base }) } Value::Null }
        // Pannelli di un server: lettura e azioni, nella connessione della scheda. "wake" accende una macchina spenta.
        "peek" => { let t = tab(&a0).ok_or_else(|| tr!("Sessione disconnessa"))?; exec::read(&t, &a1, a.get(2).and_then(Value::as_u64).unwrap_or(60)).await? }
        "act" => { let t = tab(&a0).ok_or_else(|| tr!("Sessione disconnessa"))?; exec::act(p, &t, a.get(1).unwrap_or(&Value::Null)).await? }
        "wake" => { exec::wake(p, &a0).await?; Value::Null }
        "openLocal" => { let (c, r) = size(a, 1); term::open_local(p, a0, c, r, arg(a, 3))?; Value::Null }
        "openAgent" => { let (c, r) = size(a, 2); ai::open(p, a0, &a1, c, r).await?; Value::Null }
        "write" => { if let Some(t) = tab(&a0) && !t.send(Op::Write(a1.into_bytes())) && t.alive.load(SeqCst) { p.send("main", "notice", json!({ "message": tr!("{0} non sta ricevendo: il testo incollato non è partito", t.name), "bad": true })) } Value::Null }
        "resize" => { let (c, r) = size(a, 1); if let Some(t) = tab(&a0) { t.send(Op::Resize(c, r)); } Value::Null }
        "close" => { ai::not_opened(p, &a0, "scheda chiusa"); p.drops.drop_tab(&a0).await; let t = p.tabs.lock().unwrap().remove(&a0); if let Some(t) = t { ai::drop_tab(p, &a0); t.close().await } Value::Null }
        "openSession" => { let (c, r) = size(a, 2); lines::open(p, a0, &a1, c, r).await?; Value::Null } "openFiles" => { term::open_files(p, a0, &a1).await?; Value::Null } "openExternal" => { ext::open(p, &a0).await?; Value::Null }
        "serialPorts" => json!(heavy(lines::ports).await), "wslList" => json!(lines::distros().await),
        "rdp" => rdp_start(win, &a0).await?,
        "vnc" => { let x = p.store.get_as(&a0, "session").filter(|x| x["kind"] == "vnc").ok_or_else(|| tr!("Sessione non trovata"))?; let (url, token) = rdp::ticket(p, x).await?; json!({ "url": format!("{url}vnc/{token}") }) }
        "vncTrust" => { let x = p.store.get_as(&a0, "session").ok_or_else(|| tr!("Sessione non trovata"))?; json!(ssh::trust(p, win, &x, &rdp::fingerprint(a1.as_bytes()), &tr!("la chiave del server VNC")).await) }
        "vncCopy" => { if shares(&a0) && a1.len() < 5 << 20 { heavy(move || clip::with(|c| c.set_text(a1))).await; } Value::Null } "vncPaste" => if !shares(&a0) { Value::Null } else { json!(heavy(|| clip::with(|c| c.get_text())).await.filter(|t| t.len() < 1 << 20)) },
        "clipGet" | "clipSet" if !shares(&a0) => Value::Null,
        "clipGet" => heavy(move || clip::read(&a1)).await, "clipSet" => { let v = a.get(1).cloned().unwrap_or(Value::Null); heavy(move || clip::write(&v)).await; Value::Null }
        "vncLogin" => vnc_login(win, &a0, a.get(1) == Some(&json!(true))).await?,
        "rdpSize" => { if let Some(mut x) = p.store.get_as(&a0, "session").filter(|x| x["kind"] == "rdp") { x["size"] = good_size(a.get(1).unwrap_or(&Value::Null)); p.put(vec![clean(x)])? } Value::Null }
        "deskOpen" => { desk::open(p, &a0)?; Value::Null } "deskInfo" => desk::info(p, &a0)?, "deskFull" => desk::full(p, &a0, a.get(1).unwrap_or(&Value::Null)).await?,
        "updateCheck" => { p.updater.check(p, false).await; Value::Null }
        "updateInstall" => { let l = running();
            if !l.is_empty() && !p.confirm(tr!("Aggiornare adesso?"), tr!("Plancia si chiude e si riapre da sola. Sono ancora aperti: {0}.", l.join(", ")), tr!("Aggiorna"), false).await { return OK } p.updater.install(p).await?; quit(); Value::Null }
        "deskCommand" => { desk::command(&a0, &a1)?; Value::Null }
        "copy" => { if a0.len() < 5 << 20 { heavy(move || clip::with(|c| c.set_text(a0))).await; } Value::Null }
        "paste" => paste(v == true).await?,
        "openUrl" => { if a0.starts_with("https://") || a0.starts_with("http://") { p.h.opener().open_url(a0, None::<&str>).map_err(|e| e.to_string())? } Value::Null }
        "tunnelSave" => tunnel_save(v)?, "tunnelDelete" => { p.tunnels.stop(p, &a0); p.remove(&a0)?; Value::Null }
        "tunnelStart" => { tunnels::start(p, &a0).await?; Value::Null } "tunnelStop" => { p.tunnels.stop(p, &a0); Value::Null }
        "tunnelOpen" => { if let Some(t) = p.store.get_as(&a0, "tunnel").filter(|t| t["kind"] == "locale") { let web = if [443, 4443, 8006, 8443, 9443, 10443].contains(&t["port"].as_u64().unwrap_or(0)) { "https" } else { "http" }; p.h.opener().open_url(format!("{web}://127.0.0.1:{}/", t["listenPort"]), None::<&str>).map_err(|e| e.to_string())? } Value::Null }
        "vpnImport" => match pick(tr!("Scegli il profilo VPN"), false, Some((tr!("WireGuard o OpenVPN"), &["conf", "ovpn"]))).await { Some(f) => vpn_import(&f)?, None => Value::Null },
        "vpnHeadscale" => {
            let (server, key, name) = (vpnconf::headscale_url(&text(&v["server"], 300)?)?, text(&v["password"], 300)?, text(&v["name"], 500)?); let secret = vault::hex::<32>()?; vpnconf::headscale(&server, &secret, &key, "")?; let show = server.strip_prefix("https://").unwrap_or(&server); let id = new_id();
            p.put(vec![clean(json!({ "id": id, "type": "vpn", "updatedAt": 0, "kind": "headscale", "name": if name.is_empty() { show } else { &name }, "server": show, "config": secret, "password": if key.is_empty() { Value::Null } else { json!(key) } }))])?; json!(id) }
        "vpnSave" => { let old = p.store.get_as(s(v, "id"), "vpn").ok_or_else(|| tr!("VPN non trovata"))?; let mut n = old.clone(); let (name, user) = (text(&v["name"], 500)?, text(&v["user"], 500)?); let opt = |t: String| if t.is_empty() { Value::Null } else { json!(t) };
            if !name.is_empty() { n["name"] = json!(name) } n["user"] = if old["login"] == true { opt(user) } else { Value::Null }; if let Some(p) = v["password"].as_str() { if p.chars().count() > 500 { return Err(invalid()) } if old["kind"] == "headscale" { vpnconf::headscale(s(&old, "server"), s(&old, "config"), p.trim(), "")?; } n["password"] = opt(if old["kind"] == "headscale" { p.trim() } else { p }.into()) } n["split"] = if old["kind"] == "openvpn" && v["split"] == true { json!(true) } else { Value::Null }; n["always"] = if v["always"] == true { json!(true) } else { Value::Null };
            if ["user", "password", "split"].iter().any(|k| n[*k] != old[*k]) { p.vpns.stop(p, s(&old, "id")) } p.put(vec![clean(n)])?; Value::Null }
        "vpnDelete" => { if let Some(x) = p.store.items("session").iter().find(|x| x["vpnId"] == a0) { return Err(tr!("Usata dalla sessione \"{0}\": toglila prima da lì", s(x, "name"))) } let mesh = p.store.get_as(&a0, "vpn").is_some_and(|x| x["kind"] == "headscale"); p.vpns.stop(p, &a0); p.remove(&a0)?; if mesh { p.vpns.quiet().await; let _ = std::fs::remove_dir_all(vpn::mesh_dir(p, &a0)); } Value::Null }
        "vpnStart" => { vpn::start(p, &a0).await?; Value::Null } "vpnStop" => { p.vpns.stop(p, &a0); Value::Null }
        "multi" => multi(v, &a1, a.get(2) == Some(&json!(true)), arg(a, 3))?,
        "importMoba" => match pick(tr!("Scegli l'export di MobaXterm"), false, Some(("MobaXterm".into(), &["mxtsessions", "ini", "moba"]))).await { Some(f) => moba::import(p, &f)?, None => Value::Null },
        "ai" => { let on = a.get(1) == Some(&json!(true)); let Some(t) = tab(&a0).filter(|t| t.kind == "ssh") else { return Ok(json!(false)) }; let was = t.ai.load(SeqCst); let log = |x: &str| p.audit.add(json!({ "client": "utente", "host": t.host, "action": x }));
            if on && !was { if !p.confirm(tr!("Accendere l'AI su {0}?", t.name), tr!("L'AI (Claude Code, Codex o un programma collegato con MCP) potrà leggere questo terminale, compreso quello che è già scritto sopra. Il testo letto viene inviato a chi fornisce l'AI, per esempio Anthropic o OpenAI.\n\nOgni comando dovrai comunque approvarlo tu."), tr!("Accendi AI"), false).await { return Ok(json!(false)) } log("AI accesa") } else if !on && was { log("AI spenta"); ai::drop_tab(p, &a0) }
            t.used.store(vault::now(), SeqCst); t.ai.store(on, SeqCst); json!(on) }
        "decide" => { ai::decide(p, &a0, a.get(1).unwrap_or(&Value::Null)).await?; Value::Null }
        "licenses" => { use tauri::Manager; let f = p.h.path().resource_dir().unwrap_or_default().join("LICENZE.txt"); json!(std::fs::read_to_string(f).map_err(|_| tr!("Il file delle licenze non c'è in questa installazione"))?) }
        "audit" => { let mut l = p.audit.rows(); l.reverse(); l.truncate(1000); json!({ "rows": l, "broken": p.audit.verify(), "lost": p.audit.lost(), "waiting": p.audit.waiting() }) }
        "auditExport" => { let Some(f) = save_as(format!("registro-ai-{}.csv", store::day(vault::now())), None).await else { return Ok(json!(false)) }; store::write_private(&f, p.audit.csv().as_bytes()).map_err(|e| e.to_string())?; json!(true) }
        _ if m.starts_with("sftp") => sftp(&m[4..], &a0, &a1, a).await?,
        "testImport" if test("PLANCIA_TEST").is_some() => moba::import(p, Path::new(&a0))?, "testVpn" if test("PLANCIA_TEST").is_some() => vpn_import(Path::new(&a0))?,
        "testSync" if test("PLANCIA_TEST").is_some() => { sync_to(a0).await?; Value::Null }
        _ => return Err(tr!("Comando sconosciuto")),
    })
}
async fn save_as(name: String, dir: Option<PathBuf>) -> Option<PathBuf> { if let Some(d) = test("PLANCIA_SALVA") { return Some(Path::new(&d).join(name)) } heavy(move || { let mut d = app().h.dialog().file().set_file_name(name); if let Some(w) = app().h.get_webview_window("main") { d = d.set_parent(&w) } if let Some(x) = dir { d = d.set_directory(x) } d.blocking_save_file() }).await?.into_path().ok() }

// ---------- tunnel, VPN, più server, file ----------
fn tunnel_save(v: &Value) -> R {
    let a = app(); let (kind, dynamic) = (s(v, "kind"), s(v, "kind") == "dinamico"); if !["locale", "remoto", "dinamico"].contains(&kind) { return Err(tr!("Tipo di tunnel non valido")) } if a.store.get_as(s(v, "sessionId"), "session").is_none_or(|x| x["kind"] != "ssh") { return Err(tr!("Scegli il server SSH da cui passare")) }
    let host = if dynamic { String::new() } else { text(&v["host"], 500)? }; if !dynamic && bad_host(&host) { return Err(tr!("Indirizzo di destinazione non valido")) } let num = |k: &str, what: String| port(&v[k]).ok_or_else(|| tr!("{0} non valida", what)); let listen = num("listenPort", if kind == "remoto" { tr!("Porta sul server") } else { tr!("Porta su questo PC") })?; let to = if dynamic { 0 } else { num("port", tr!("Porta di destinazione"))? };
    let id = a.store.get_as(s(v, "id"), "tunnel").map_or_else(new_id, |o| s(&o, "id").into()); let name = text(&v["name"], 500)?; let name = if !name.is_empty() { name } else if dynamic { tr!("Proxy") } else { format!("{host}:{to}") };
    a.tunnels.stop(a, &id); a.put(vec![json!({ "id": id, "type": "tunnel", "updatedAt": 0, "kind": kind, "sessionId": v["sessionId"], "listenPort": listen, "host": host, "port": to, "name": name, "auto": v["auto"] == true })])?; Ok(json!(id))
}
/// Legge un profilo: WireGuard si riconosce da [Interface]. I file citati da un .ovpn si prendono solo dalla sua cartella.
fn vpn_import(f: &Path) -> R {
    let small = |f: &Path| -> Result<Vec<u8>, String> { let e = |e: std::io::Error| e.to_string(); if std::fs::metadata(f).map_err(e)?.len() > 512 << 10 { return Err(tr!("File troppo grande per un profilo VPN")) } std::fs::read(f).map_err(e) };
    let t = String::from_utf8_lossy(&small(f)?).into_owned(); let (id, dir) = (new_id(), f.parent().unwrap_or(Path::new("")).to_path_buf()); let file = f.file_name().unwrap_or_default().to_string_lossy().into_owned(); let name = file.rsplit_once('.').filter(|x| ["conf", "ovpn"].contains(&&*x.1.to_lowercase())).map_or(&*file, |x| x.0);
    let mut v = json!({ "id": id, "type": "vpn", "updatedAt": 0, "name": name }); let mut removed = vec![];
    if t.lines().any(|l| l.trim().eq_ignore_ascii_case("[interface]")) {
        let w = vpnconf::parse_wg(&t)?; let script = |l: &str| { let k = l.split('=').next().unwrap().trim().to_lowercase(); ["preup", "predown", "postup", "postdown"].contains(&&*k) }; v["kind"] = json!("wireguard"); v["server"] = json!(w.peers.iter().find_map(|p| p.endpoint.clone())); v["config"] = json!(t.lines().filter(|l| !script(l)).collect::<Vec<_>>().join("\n"))
    } else {
        let o = vpnconf::clean_ovpn(&t, |n| { let n = Path::new(n); let q = if n.is_absolute() { n.to_path_buf() } else { dir.join(n) }; let base = q.file_name().unwrap_or_default().to_os_string(); if q.parent() != Some(&*dir) || base.is_empty() { return Err(tr!("Il profilo usa un file di un'altra cartella: {0}. Copialo accanto al profilo", n.display())) } if !q.is_file() { return Err(tr!("Manca il file {0}: mettilo accanto al profilo", base.to_string_lossy())) } small(&q) })?;
        for (k, x) in [("kind", json!("openvpn")), ("server", json!(o.server)), ("config", json!(o.config)), ("login", if o.login { json!(true) } else { Value::Null }), ("user", json!(o.user)), ("password", json!(o.password))] { v[k] = x } removed = o.removed
    }
    app().put(vec![clean(v)])?; Ok(json!({ "id": id, "removed": removed }))
}
/// Stesso comando su più sessioni aperte. Parte solo dove il terminale è fermo a un prompt vuoto.
/// `run`: nome di questo invio, dato dalla finestra: così riconosce i risultati che arrivano prima della risposta.
fn multi(ids: &Value, command: &str, backup: bool, run: &str) -> R {
    let a = app(); let command = command.trim().to_string(); if command.is_empty() || command.chars().count() > 8000 || hidden(&command) { return Err(tr!("Il comando è vuoto o contiene caratteri invisibili")) } let risk = classify(&command); if risk == "pericoloso" && !backup { return Err(tr!("Comando rischioso: conferma prima di avere un backup o uno snapshot")) }
    let ids: BTreeSet<&str> = ids.as_array().into_iter().flatten().filter_map(Value::as_str).collect(); let list: Vec<_> = ids.into_iter().filter_map(tab).filter(|t| t.kind == "ssh" && t.alive.load(SeqCst)).collect(); if list.is_empty() { return Err(tr!("Scegli almeno un server")) }
    let run = if (1..=64).contains(&run.len()) { run.into() } else { new_id() }; let n = list.len();
    for t in list {
        a.audit.add(json!({ "client": "utente", "host": t.host, "action": format!("invio a {n} server"), "command": risk::logged(&command), "risk": risk })); let (run, id) = (run.clone(), t.id.clone()); let tell = move |state: &str, out: &str| a.send("main", "multi", json!({ "run": run, "tabId": id, "state": state, "output": out })); tell("corso", "");
        let command = command.clone(); tokio::spawn(async move { if let Err(e) = mirror::fresh(&t).await { return tell("errore", &e) } match mirror::begin(&t, &command) { Err(e) => tell("errore", &e), Ok(p) => { let (o, end) = mirror::finish(&t, p, Duration::from_secs(300)).await; let o = o.split_once('\n').map_or("", |x| x.1); let cut = o.char_indices().rev().nth(19999).map_or(0, |x| x.0); tell(if end { "fatto" } else { "lungo" }, &o[cut..]) } } });
    }
    Ok(json!(run))
}
async fn sftp(m: &str, id: &str, f: &str, a: &[Value]) -> R {
    let p = app(); let r = tab(id).ok_or_else(|| tr!("Sessione disconnessa"))?.remote().await?; let r = &*r; let n = arg(a, 2);
    Ok(match m {
        "Home" => json!(r.home().await?), "List" => json!(files::list(r, f).await?), "Read" => files::read_text(r, f).await?, "Mkdir" => { r.mkdir(f).await?; Value::Null } "Rename" => { files::rename(r, f, n).await?; Value::Null }
        "Write" => files::write_text(r, f, n, a.get(3).and_then(Value::as_i64).unwrap_or(-1), p.settings()["backupOnEdit"] != false).await?,
        "Remove" => { if !p.confirm(tr!("Eliminare {0}?", files::base(f)), tr!("{0}\n\nSul server non c'è un cestino.", f), tr!("Elimina"), true).await { return Ok(json!(false)) } r.remove(f, a.get(2) == Some(&json!(true))).await?; json!(true) }
        "Upload" => { let l = match test("PLANCIA_CARICA") { Some(f) => vec![f.into()], None => pick_many().await }; if l.is_empty() { return Ok(json!(0)) } json!(files::upload(p, id, r, l, f).await?) }
        "Download" => { let Some(to) = save_as(files::safe_name(files::base(f)), p.h.path().download_dir().ok()).await else { return Ok(json!(0)) }; let n = files::download(p, id, r, f, to.clone()).await?; if n > 0 && test("PLANCIA_TEST").is_none() { let _ = p.h.opener().reveal_item_in_dir(to); } json!(n) }
        // File trascinati nella finestra: prima si chiede, poi si creano le cartelle, poi arriva il contenuto a pezzi.
        "DropAsk" => json!(files::may_overwrite(p, r, f, &serde_json::from_value::<Vec<String>>(a.get(2).cloned().unwrap_or_default()).map_err(|_| invalid())?).await?),
        "DropDir" => { if r.stat(f).await?.is_none() { r.mkdir(f).await? } Value::Null }
        "DropStart" => json!(p.drops.start(p, id.into(), tab(id).ok_or_else(invalid)?.remote().await?, f.into(), a.get(2).and_then(Value::as_u64).unwrap_or(0))), "DropEnd" => { p.drops.end(f).await?; Value::Null } "DropCancel" => { p.drops.cancel(f); Value::Null }
        _ => return Err(tr!("Comando sconosciuto"))
    })
}
async fn pick_many() -> Vec<PathBuf> { heavy(|| { let mut d = app().h.dialog().file(); if let Some(w) = app().h.get_webview_window("main") { d = d.set_parent(&w) } d.blocking_pick_files() }).await.unwrap_or_default().into_iter().filter_map(|f| f.into_path().ok()).collect() }
/// Un pezzo di un file trascinato: byte grezzi, senza passare dal testo.
#[tauri::command]
async fn piece(window: WebviewWindow, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let id = request.headers().get("x-id").and_then(|v| v.to_str().ok()).unwrap_or("").to_string(); let tauri::ipc::InvokeBody::Raw(b) = request.body() else { return Err(invalid()) }; if window.label() != "main" || app().store.status() != "aperto" { return Err(tr!("Non consentito")) } app().drops.chunk(&id, b).await
}
fn size(a: &[Value], i: usize) -> (u16, u16) { let n = |i: usize, d: u64| a.get(i).and_then(Value::as_u64).unwrap_or(d).clamp(2, 2000) as u16; (n(i, 80), n(i + 1, 24)) }
fn tab(id: &str) -> Option<std::sync::Arc<term::Tab>> { app().tabs.lock().unwrap().get(id).cloned() }
fn home() -> PathBuf { dirs::home_dir().unwrap_or_default() }
/// L'interfaccia può indicare solo un file dentro uno dei drive trovati, mai un percorso qualunque.
async fn on_drive(f: String) -> Result<PathBuf, String> { heavy(move || drive::find(&home()).into_iter().map(|d| d.file()).find(|x| x.to_string_lossy() == f)).await.ok_or_else(|| tr!("Questo drive non c'è più")) }
async fn sync_to(f: String) -> Result<(), String> { app().set(|o| { o.insert("syncFile".into(), json!(f)); })?; app().store.set_sync_file(&f); heavy(|| app().store.sync()).await; app().push(); Ok(()) }

/// Quali comandi può dare una finestra. Quella di un desktop remoto può solo sbloccare Plancia e occuparsi della propria sessione.
fn allowed(win: &str, method: &str, first: &str) -> bool {
    let Some(id) = win.strip_prefix("desk-") else { return win == "main" };
    ["state", "unlock", "helloUnlock", "activity", "answer", "note", "logExport"].contains(&method) || ["rdp", "rdpSize", "vnc", "vncLogin", "vncTrust", "vncCopy", "vncPaste", "clipGet", "clipSet", "deskInfo", "deskFull", "deskCommand"].contains(&method) && first == id
}
#[tauri::command]
async fn call(window: WebviewWindow, method: String, args: Vec<Value>) -> Value {
    let win = window.label();
    if !(method == "testOut" && test("PLANCIA_TEST").is_some()) && !allowed(win, &method, arg(&args, 0)) { return json!({ "error": tr!("Non consentito") }) }
    match run(win, &method, &args).await { Ok(value) => json!({ "value": value }), Err(error) => { trace::note("comando", &format!("{method}: {error}")); json!({ "error": error }) } }
}

/// Prima apertura: parte da una copia dell'archivio della versione Electron, che resta intatto. La sincronizzazione si accende a mano.
fn bring(dir: &Path) {
    if dir.join("archivio.plancia").exists() || test("PLANCIA_DATA").is_some() { return } let Some(base) = dir.parent() else { return };
    for n in ["Plancia", "plancia"] { let f = base.join(n).join("archivio.plancia"); if f.is_file() { let _ = std::fs::copy(f, dir.join("archivio.plancia")); return } }
}
/// Partita insieme al PC: resta ridotta a icona e non chiede Windows Hello finché non la si apre.
const QUIET: &str = "--avvio";
pub fn quiet() -> bool { std::env::args().nth(1).as_deref() == Some(QUIET) }
/// La finestra mostra solo l'interfaccia di Plancia: un link trascinato sopra o una pagina esterna non si aprono mai qui dentro, dove si potrebbero dare comandi.
pub fn at_home(u: &tauri::Url) -> bool { u.scheme() == "tauri" || matches!(u.scheme(), "http" | "https") && u.host_str() == Some("tauri.localhost") || u.as_str() == "about:blank" }
/// Se Plancia va in errore, il sistema non deve salvare su disco la sua memoria: con l'archivio aperto contiene password e chiavi.
fn no_dumps() {
    // SAFETY: chiamate di sistema senza puntatori conservati; un rifiuto lascia le cose come stanno.
    #[cfg(target_os = "linux")] unsafe { let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 }; if libc::getrlimit(libc::RLIMIT_CORE, &mut l) == 0 { l.rlim_cur = 0; libc::setrlimit(libc::RLIMIT_CORE, &l); } }
    #[cfg(windows)] unsafe { windows_sys::Win32::System::ErrorReporting::WerSetFlags(windows_sys::Win32::System::ErrorReporting::WER_FAULT_REPORTING_FLAG_NOHEAP); }
}
#[allow(deprecated)] // ring basta per HTTPS e RDP
fn main() {
    no_dumps();
    let _ = rustls::crypto::ring::default_provider().install_default(); if std::env::args().nth(1).as_deref() == Some("mcp") { return mcp::bridge() }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|h, _, _| if let Some(w) = h.get_webview_window("main") { let _ = w.unminimize(); let _ = w.set_focus(); }))
        .plugin(tauri_plugin_autostart::Builder::new().arg(QUIET).build())
        .plugin(tauri_plugin_dialog::init()).plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![call, piece])
        .setup(|t| {
            let dir = match test("PLANCIA_DATA") { Some(d) => d.into(), None => t.path().app_config_dir()? }; std::fs::create_dir_all(&dir)?; trace::start(&dir); bring(&dir);
            let _ = APP.set(App::new(t.handle().clone(), dir)?);
            let w = WebviewWindowBuilder::new(t, "main", WebviewUrl::App("index.html".into())).title("Plancia").inner_size(1440., 900.).min_inner_size(820., 520.).disable_drag_drop_handler().on_navigation(at_home).focused(!quiet()).build()?; if quiet() { let _ = w.minimize(); }
            let me = w.clone(); let low = AtomicBool::new(false);
            w.on_window_event(move |e| match e {
                WindowEvent::CloseRequested { api, .. } => {
                    let what = running(); if what.is_empty() || test("PLANCIA_TEST").is_some() { return }
                    api.prevent_close(); let me = me.clone(); let what = what.join(", ");
                    app().h.dialog().message(tr!("Ancora aperti: {0}. Chiudere Plancia?", what)).title("Plancia").buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom(tr!("Chiudi Plancia"), tr!("Annulla"))).show(move |ok| if ok { let _ = me.destroy(); })
                }
                WindowEvent::Resized(_) => desk::lowered(app(), &me, &low), WindowEvent::Destroyed => quit(), _ => {}
            });
            tauri::async_runtime::spawn(async { if heavy(|| app().hello.look()).await { app().push() } }); update::outcome(app()); tauri::async_runtime::spawn(async { let _ = mcp::apply(app()).await; });
            // Ognuno per conto suo: se il drive o il disco si fermano, il blocco per inattività scatta lo stesso.
            let nap = || tokio::time::sleep(Duration::from_secs(5));
            tauri::async_runtime::spawn(async move { let (mut tick, mut looked) = (vault::now(), vault::now()); loop {
                nap().await; let a = app(); let t = vault::now(); let min = a.settings()["lockMinutes"].as_f64().unwrap_or(15.);
                // Un salto nell'orologio vuol dire che il PC è stato sospeso.
                if t - tick > 60_000 || min > 0. && (t - a.last.load(SeqCst)) as f64 > min * 60000. { a.lock() } tick = t; ai::rest(a); a.drops.sweep(); if t - looked > 6 * 3_600_000 && a.store.status() == "aperto" { looked = t; tokio::spawn(a.updater.check(a, true)); }
            } });
            tauri::async_runtime::spawn(async move { loop { nap().await; if heavy(guard::locked).await { app().lock() } } });
            tauri::async_runtime::spawn(async move { loop { nap().await; if heavy(|| { audit::seal(app(), false); app().store.sync() }).await { app().push() } } });
            tauri::async_runtime::spawn(async move { let mut stuck = false; loop {
                nap().await; let a = app(); let n = heavy(|| { app().audit.retry(); app().audit.waiting() }).await; if stuck == (n > 0) { continue } stuck = n > 0; a.push();
                if stuck { a.send("main", "notice", json!({ "message": tr!("Il registro AI non si riesce a scrivere sul disco: le ultime righe sono solo in memoria. Controlla lo spazio libero e i permessi"), "bad": true })) }
            } });
            // Solo nelle prove: comandi JavaScript da eseguire nella finestra, una riga per volta.
            if test("PLANCIA_TEST").is_some() { std::thread::spawn(|| for l in std::io::stdin().lines().map_while(Result::ok) { let Ok(v) = serde_json::from_str::<Value>(&l) else { continue }; match app().h.get_webview_window(s(&v, "win")) { Some(w) => { let _ = w.eval(s(&v, "js")); } None => println!("@@{}", json!([v["id"], "{\"e\":\"finestra assente\"}"])) } }); }
            Ok(())
        })
        .build(tauri::generate_context!()).expect("Plancia non si avvia")
        // Chiusa l'ultima finestra Tauri uscirebbe subito: prima `quit` finisce di spegnere le VPN.
        .run(|_, e| if let tauri::RunEvent::ExitRequested { api, code: None, .. } = e { api.prevent_exit() })
}

#[cfg(test)]
mod tests { use super::*;
    /// Ogni comando di `run` e `sftp`, letto da questo file: uno nuovo resta fuori dalle finestre dei desktop finché qualcuno non lo aggiunge qui.
    #[test] fn permessi_delle_finestre() {
        let src = include_str!("main.rs"); let (a, b) = (src.find("async fn run(").unwrap(), src.find("async fn save_as(").unwrap()); let mut all = BTreeSet::new();
        for l in src[a..b].lines() { for p in l.split("=> ") { let h = p.rsplit(['}', ',', '{']).next().unwrap_or(""); for w in h.split('|') { let w = w.trim().split(" if ").next().unwrap(); if let Some(w) = w.strip_prefix('"').and_then(|w| w.strip_suffix('"')) && w.bytes().all(|c| c.is_ascii_alphabetic()) { all.insert(w.to_string()); } } } }
        for m in ["Home", "List", "Read", "Mkdir", "Rename", "Write", "Remove", "Upload", "Download", "DropAsk", "DropDir", "DropStart", "DropEnd", "DropCancel"] { all.insert(format!("sftp{m}")); } assert!(all.len() > 75, "trovati solo {}", all.len());
        let free = ["activity", "answer", "helloUnlock", "logExport", "note", "state", "unlock"]; let own = ["clipGet", "clipSet", "deskCommand", "deskFull", "deskInfo", "rdp", "rdpSize", "vnc", "vncCopy", "vncLogin", "vncPaste", "vncTrust"];
        for m in &all { let m = &**m; assert!(allowed("main", m, "x"), "{m}"); assert_eq!(allowed("desk-1", m, "1"), free.contains(&m) || own.contains(&m), "{m}, propria"); assert_eq!(allowed("desk-1", m, "2"), free.contains(&m), "{m}, altrui"); assert!(!allowed("altra", m, "1"), "{m}, finestra sconosciuta") }
        for m in free.iter().chain(&own) { assert!(all.contains(*m), "{m} non esiste più") }
    }
    #[test] fn solo_la_propria_pagina() { let u = |t: &str| at_home(&tauri::Url::parse(t).unwrap()); assert!(u("tauri://localhost/index.html") && u("http://tauri.localhost/index.html#desktop=1")); for t in ["https://male.it/", "http://tauri.localhost.male.it/", "file:///etc/passwd", "data:text/html,x", "http://127.0.0.1:8006/"] { assert!(!u(t), "{t}") } }
    #[test] fn piccole_regole() {
        assert_eq!(group_path(" Lavoro / Italia/ "), "Lavoro/Italia"); assert!(inside("a/b", "a") && inside("a", "a") && !inside("ab", "a")); assert_eq!(good_size(&json!("1920x1080")), json!("1920x1080")); assert!(good_size(&json!("0x10")).is_null());
        assert_eq!(port(&json!("22")), Some(22)); assert_eq!(port(&json!(70000)), None); assert!(bad_host("a b") && bad_host("") && !bad_host("srv"));
        i18n::set("de-CH"); assert_eq!(tr!("Modifica {0}", "{0}"), "{0} bearbeiten"); i18n::set("it")
    }
}
