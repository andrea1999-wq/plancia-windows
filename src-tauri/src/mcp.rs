//! MCP access for the programs outside Plancia (Claude Code, Claude Desktop, Codex…). Read only, off until the user
//! turns it on.
//! The external program starts `plancia mcp`: a bridge between stdin/stdout and the open window's MCP server. Port and
//! token are in `mcp.json`, readable only by this user and new at every start.
use crate::{
    ai,
    app::{self, App},
    i18n,
    risk::hidden,
    ssh::s,
    store::write_atomic,
    vault,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const FILE: &str = "mcp.json";
pub const NAME: &str = "MCP";
#[derive(Clone, Copy)]
pub struct Permissions {
    pub list: bool,
    pub terminal: bool,
    pub status: bool,
}
impl Permissions {
    pub fn from_settings(set: &Value) -> Self {
        let p = &set["mcpPermissions"];
        let flag = |name: &str, default| p.get(name).map_or(default, |v| v == true);
        Self { list: flag("list", true), terminal: flag("terminal", true), status: flag("status", false) }
    }
    pub fn json(self) -> Value {
        json!({ "list": self.list, "terminal": self.terminal, "status": self.status })
    }
}
fn read_settings(dir: &Path) -> Value {
    std::fs::read_to_string(dir.join("impostazioni.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}
/// Turns on or off according to the settings.
pub async fn apply(app: &'static App) -> Result<(), String> {
    ai::forget(app, NAME);
    let f = app.dir.join(FILE);
    let _ = std::fs::remove_file(&f);
    if app.settings()["mcp"] != true {
        return Ok(());
    }
    let port = ai::port(app).await?;
    let token = vault::hex::<32>()?;
    write_atomic(&f, &json!({ "port": port, "token": token }).to_string()).map_err(|e| e.to_string())?;
    ai::admit(app, token, NAME, ai::Source::External);
    Ok(())
}
pub fn stop(app: &App) {
    let _ = std::fs::remove_file(app.dir.join(FILE));
}
/// The program declares its own name: it only serves to recognise it in the proposals and in the log.
pub fn label(given: &str) -> String {
    let n: String = given.chars().filter(|c| c.is_ascii_alphanumeric() || " .-_".contains(*c)).take(40).collect();
    if n.trim().is_empty() || hidden(&n) { NAME.into() } else { format!("{NAME} · {}", n.trim()) }
}

/// What the user has to paste into the other programs.
pub fn setup() -> Value {
    let me = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    json!({
        "claude": format!("claude mcp add --scope user plancia \"{me}\" mcp"),
        "codex": format!("[mcp_servers.plancia]\ncommand = {}\nargs = [\"mcp\"]\ntool_timeout_sec = 120\n", json!(me)),
        "json": serde_json::to_string_pretty(&json!({
            "mcpServers": { "plancia": { "command": me, "args": ["mcp"] } },
        })).unwrap(),
    })
}

async fn forward(dir: &Path, http: &reqwest::Client, name: &str, m: &Value) -> Option<Value> {
    // Read again every time: if Plancia is reopened, port and token change.
    let c: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(FILE)).ok()?).ok()?;
    let r = http
        .post(format!("http://127.0.0.1:{}/mcp", c["port"].as_u64()?))
        .bearer_auth(s(&c, "token"))
        .header("x-plancia-client", name)
        .json(m)
        .send()
        .await
        .ok()?;
    if r.status() != 200 {
        return None;
    }
    r.json().await.ok()
}

const NO_ANSWER: &str = "Plancia non risponde. Chiedi all'utente di aprirla e di accendere Impostazioni → AI → \"Altri programmi (MCP)\", poi riprova.";
/// The answer of a tool that could not work, with the reason for the assistant.
fn refusal(id: &Value, reason: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "isError": true, "content": [{ "type": "text", "text": reason }] },
    })
}
/// `plancia mcp`: no window, one JSON message per line. It answers even with Plancia closed, so the external program
/// doesn't discard it at the start.
pub fn bridge() {
    let dir = app::test("PLANCIA_DATA")
        .map(PathBuf::from)
        .or_else(|| dirs::config_dir().map(|d| d.join("it.plancia.app")))
        .unwrap_or_default();
    i18n::set(&app::language(&read_settings(&dir)));
    // If the system lacks something it says why and leaves, without giving an internal error to whoever started us.
    let stop = |e: String| -> ! {
        eprintln!("plancia mcp: {e}");
        std::process::exit(1)
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap_or_else(|e| stop(e.to_string()));
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(100))
        .build()
        .unwrap_or_else(|e| stop(e.to_string()));
    rt.block_on(async move {
        let mut name = String::new();
        let mut l = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(t)) = l.next_line().await {
            if t.trim().is_empty() {
                continue;
            }
            let Ok(m) = serde_json::from_str::<Value>(&t) else {
                let error = json!({ "code": -32700, "message": "Parse error" });
                println!("{}", json!({ "jsonrpc": "2.0", "id": null, "error": error }));
                continue;
            };
            if m["id"].is_null() || m["method"].is_null() {
                continue;
            }
            if m["method"] == "initialize" {
                name = label(s(&m["params"]["clientInfo"], "name"))
                    .trim_start_matches(NAME)
                    .trim_start_matches(" · ")
                    .into()
            }
            let access = ai::Access::External(Permissions::from_settings(&read_settings(&dir)));
            if let Some(r) = ai::common(&m, access) {
                println!("{r}");
                continue;
            }
            if let Some(reason) = access.denial(s(&m["params"], "name")) {
                println!("{}", refusal(&m["id"], &reason));
                continue;
            }
            let (dir, http, name) = (dir.clone(), http.clone(), name.clone());
            tokio::spawn(async move {
                let r = forward(&dir, &http, &name, &m).await;
                println!("{}", r.unwrap_or_else(|| refusal(&m["id"], NO_ANSWER)))
            });
        }
    });
    // The external program has closed: the pending requests are no longer needed.
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(label("claude-code"), "MCP · claude-code");
        assert_eq!(label("<b>\u{202e}\n"), "MCP · b");
        assert_eq!(label("\n"), "MCP");
        assert!(label(&"x".repeat(99)).chars().count() < 50)
    }
}
