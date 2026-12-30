//! Accesso MCP per i programmi fuori da Plancia (Claude Code, Claude Desktop, Codex…). Solo lettura, spento finché l'utente non lo accende.
//! Il programma esterno avvia `plancia mcp`: un ponte fra stdin/stdout e il server MCP della finestra aperta. Porta e gettone stanno in `mcp.json`, leggibile solo da questo utente e nuovo a ogni avvio.
use crate::{ai, app::{self, App}, i18n, risk::hidden, ssh::s, store::write_atomic, vault};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};

const FILE: &str = "mcp.json";
pub const NAME: &str = "MCP";
#[derive(Clone, Copy)]
pub struct Permissions { pub list: bool, pub terminal: bool, pub status: bool }
impl Permissions {
    pub fn from_settings(set: &Value) -> Self {
        let p = &set["mcpPermissions"];
        let flag = |name: &str, default| p.get(name).map_or(default, |v| v == true);
        Self { list: flag("list", true), terminal: flag("terminal", true), status: flag("status", false) }
    }
    pub fn json(self) -> Value { json!({ "list": self.list, "terminal": self.terminal, "status": self.status }) }
}
fn read_settings(dir: &Path) -> Value {
    std::fs::read_to_string(dir.join("impostazioni.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
/// Accende o spegne secondo le impostazioni.
pub async fn apply(app: &'static App) -> Result<(), String> {
    ai::forget(app, NAME); let f = app.dir.join(FILE); let _ = std::fs::remove_file(&f); if app.settings()["mcp"] != true { return Ok(()) }
    let port = ai::port(app).await?; let token = vault::hex::<32>()?; write_atomic(&f, &json!({ "port": port, "token": token }).to_string()).map_err(|e| e.to_string())?; ai::admit(app, token, NAME, ai::Source::External); Ok(())
}
pub fn stop(app: &App) { let _ = std::fs::remove_file(app.dir.join(FILE)); }
/// Il nome lo dichiara il programma: serve solo a riconoscerlo nelle proposte e nel registro.
pub fn label(given: &str) -> String { let n: String = given.chars().filter(|c| c.is_ascii_alphanumeric() || " .-_".contains(*c)).take(40).collect(); if n.trim().is_empty() || hidden(&n) { NAME.into() } else { format!("{NAME} · {}", n.trim()) } }

/// Quello che l'utente deve incollare negli altri programmi.
pub fn setup() -> Value {
    let me = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok()).unwrap_or_default().to_string_lossy().into_owned();
    json!({ "claude": format!("claude mcp add --scope user plancia \"{me}\" mcp"),
        "codex": format!("[mcp_servers.plancia]\ncommand = {}\nargs = [\"mcp\"]\ntool_timeout_sec = 120\n", json!(me)),
        "json": serde_json::to_string_pretty(&json!({ "mcpServers": { "plancia": { "command": me, "args": ["mcp"] } } })).unwrap() })
}

async fn forward(dir: &Path, http: &reqwest::Client, name: &str, m: &Value) -> Option<Value> {
    // Si rilegge ogni volta: se Plancia viene riaperta, porta e gettone cambiano.
    let c: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(FILE)).ok()?).ok()?;
    let r = http.post(format!("http://127.0.0.1:{}/mcp", c["port"].as_u64()?)).bearer_auth(s(&c, "token")).header("x-plancia-client", name).json(m).send().await.ok()?; if r.status() != 200 { return None } r.json().await.ok()
}
/// `plancia mcp`: niente finestra, un messaggio JSON per riga. Risponde anche con Plancia chiusa, così il programma esterno non lo scarta all'avvio.
pub fn bridge() {
    let dir = app::test("PLANCIA_DATA").map(PathBuf::from).or_else(|| dirs::config_dir().map(|d| d.join("it.plancia.app"))).unwrap_or_default();
    i18n::set(&app::language(&read_settings(&dir)));
    // Se manca qualcosa al sistema si dice perché e si esce, senza lasciare un errore interno a chi ci ha avviato.
    let stop = |e: String| -> ! { eprintln!("plancia mcp: {e}"); std::process::exit(1) };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap_or_else(|e| stop(e.to_string())); let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(100)).build().unwrap_or_else(|e| stop(e.to_string()));
    rt.block_on(async move {
        let mut name = String::new(); let mut l = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(t)) = l.next_line().await {
            if t.trim().is_empty() { continue } let Ok(m) = serde_json::from_str::<Value>(&t) else { println!("{}", json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } })); continue }; if m["id"].is_null() || m["method"].is_null() { continue }
            if m["method"] == "initialize" { name = label(s(&m["params"]["clientInfo"], "name")).trim_start_matches(NAME).trim_start_matches(" · ").into() }
            let access = ai::Access::External(Permissions::from_settings(&read_settings(&dir)));
            if let Some(r) = ai::common(&m, access) { println!("{r}"); continue }
            if let Some(reason) = access.denial(s(&m["params"], "name")) {
                println!("{}", json!({ "jsonrpc": "2.0", "id": m["id"], "result": { "isError": true, "content": [{ "type": "text", "text": reason }] } }));
                continue
            }
            let (dir, http, name) = (dir.clone(), http.clone(), name.clone());
            tokio::spawn(async move { println!("{}", forward(&dir, &http, &name, &m).await.unwrap_or_else(|| json!({ "jsonrpc": "2.0", "id": m["id"], "result": { "isError": true, "content": [{ "type": "text", "text": "Plancia non risponde. Chiedi all'utente di aprirla e di accendere Impostazioni → AI → \"Altri programmi (MCP)\", poi riprova." }] } }))) });
        }
    });
    // Il programma esterno ha chiuso: le richieste in attesa non servono più.
    std::process::exit(0)
}

#[cfg(test)]
mod tests { use super::*; #[test] fn nomi() { assert_eq!(label("claude-code"), "MCP · claude-code"); assert_eq!(label("<b>\u{202e}\n"), "MCP · b"); assert_eq!(label("\n"), "MCP"); assert!(label(&"x".repeat(99)).chars().count() < 50) } }
