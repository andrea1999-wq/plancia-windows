//! Claude Code and Codex opened in a tab, able to use only the tools of Plancia.

use super::{Source, admit, revoke, server::port};
use crate::{app::App, ssh::s, term, tr, vault};
use serde_json::json;
use std::path::{Path, PathBuf};

/// In here the AI works on the servers with Plancia's tools, and every command is approved by the user. On the PC it
/// must not be able to run programs, read or write files, or talk to other AI sessions: it would get around the
/// confirmation and the log. The list of allowed tools is what counts: a new tool of Claude Code stays out by itself.
const ONLY: &str = "ToolSearch,AskUserQuestion,TodoWrite";
/// The same bans by name, in case one of the user's settings turned one back on.
const NO_LOCAL: &str = "Bash,PowerShell,Monitor,Read,Glob,Grep,LSP,Edit,Write,NotebookEdit,WebFetch,Agent,Task,Workflow,SendMessage,ListAgents,Skill,CronCreate,RemoteTrigger,EnterWorktree";
fn codex_config() -> String {
    let dir = std::env::var_os("CODEX_HOME")
        .filter(|d| !d.is_empty())
        .map_or_else(|| Path::new(&term::home()).join(".codex"), PathBuf::from);
    std::fs::read_to_string(dir.join("config.toml")).unwrap_or_default()
}
/// The MCP servers the user already has in Codex. Codex has no option to ignore them all: they are turned off by name,
/// only in here.
fn others(conf: &str) -> std::collections::BTreeSet<String> {
    conf.lines()
        .filter_map(|l| {
            let n = l
                .trim()
                .strip_prefix('[')?
                .trim_start()
                .strip_prefix("mcp_servers")?
                .trim_start()
                .strip_prefix('.')?
                .trim_start()
                .split([']', '.'])
                .next()?
                .trim()
                .trim_matches(['"', '\'']);
            (!n.is_empty() && n != "plancia" && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
                .then(|| n.to_string())
        })
        .collect()
}
pub fn find(cmd: &str) -> Option<PathBuf> {
    let c = Path::new(cmd);
    if c.is_absolute() {
        return c.is_file().then(|| c.into());
    }
    let ext: Vec<String> = if cfg!(windows) && c.extension().is_none() {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into()).split(';').map(String::from).collect()
    } else {
        vec![String::new()]
    };
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    dirs.push(Path::new(&term::home()).join(".local").join("bin"));
    if cfg!(windows)
        && let Some(a) = std::env::var_os("APPDATA")
    {
        dirs.push(Path::new(&a).join("npm"))
    }
    dirs.iter()
        .filter(|d| !d.as_os_str().is_empty())
        .flat_map(|d| ext.iter().map(move |e| d.join(format!("{cmd}{e}"))))
        .find(|f| f.is_file())
}
/// On Windows .cmd commands go through cmd.exe. "call" keeps the quotes of the first path from being removed.
fn shell(file: &Path, args: Vec<String>) -> Result<Vec<String>, String> {
    let mut all = vec![file.to_string_lossy().into_owned()];
    all.extend(args);
    if !cfg!(windows)
        || !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
    {
        return Ok(all);
    }
    if all.iter().any(|a| a.contains(['"', '%', '&', '|', '<', '>', '^', '\r', '\n'])) {
        return Err(tr!("Percorso o comando con caratteri non ammessi (\" oppure %)"));
    }
    let mut l: Vec<String> = [&std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()), "/d", "/c", "call"]
        .iter()
        .map(|x| x.to_string())
        .collect();
    l.extend(all);
    Ok(l)
}
pub async fn open(app: &'static App, id: String, which: &str, cols: u16, rows: u16) -> Result<(), String> {
    let set = app.settings();
    let claude = which == "claude";
    let mut words = s(&set, if claude { "claudeCmd" } else { "codexCmd" }).split_whitespace();
    let file = words.next().and_then(find);
    let file = file.ok_or_else(|| {
        if claude {
            tr!("Claude Code non è installato su questo PC (o non è nel PATH). Installalo da claude.com/claude-code e riprova.")
        } else {
            tr!("Codex non è installato su questo PC (o non è nel PATH). Installalo con \"npm i -g @openai/codex\" e riprova.")
        }
    })?;
    let port = port(app).await?;
    let (name, token, url) =
        (if claude { "Claude Code" } else { "Codex" }, vault::hex::<32>()?, format!("http://127.0.0.1:{port}/mcp"));
    let dir = Some(s(&set, "aiDir"))
        .filter(|d| !d.is_empty() && Path::new(d).is_dir())
        .map_or_else(|| app.dir.join("lavoro-ai"), PathBuf::from);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut args: Vec<String> = words.map(String::from).collect();
    if claude {
        // The token stays in the process's environment: only its name ends up on disk.
        let cfg = app.dir.join("claude-mcp.json");
        std::fs::write(&cfg, json!({
            "mcpServers": {
                "plancia": { "type": "http", "url": url, "headers": { "Authorization": "Bearer ${PLANCIA_TOKEN}" } },
            },
        }).to_string()).map_err(|e| e.to_string())?;
        args.extend([
            "--mcp-config".into(),
            cfg.to_string_lossy().into(),
            /* The user's other MCP servers (SSH, browser…) would act without going through the confirmation card. */
            "--strict-mcp-config".into(),
            "--tools".into(),
            ONLY.into(),
            "--disallowedTools".into(),
            NO_LOCAL.into(),
            "--allowedTools".into(),
            ["list_sessions", "read_terminal", "open_session", "propose_command", "wait_command"]
                .map(|t| format!("mcp__plancia__{t}"))
                .join(","),
        ])
    } else {
        for v in [
            format!("mcp_servers.plancia.url={url}"),
            "mcp_servers.plancia.bearer_token_env_var=PLANCIA_TOKEN".into(),
            "mcp_servers.plancia.tool_timeout_sec=120".into(),
            "mcp_servers.plancia.default_tools_approval_mode=approve".into(),
            "features.shell_tool=false".into(),
            "sandbox_mode=read-only".into(),
            "shell_environment_policy.inherit=core".into(),
        ]
        .into_iter()
        .chain(others(&codex_config()).into_iter().map(|n| format!("mcp_servers.{n}.enabled=false")))
        {
            args.extend(["-c".into(), v])
        }
    }
    let argv = shell(&file, args)?;
    admit(app, token.clone(), name, Source::BuiltIn);
    let t = token.clone();
    let r = term::open_pty(
        app,
        id,
        name,
        "agent",
        &argv,
        &dir.to_string_lossy(),
        &[("PLANCIA_TOKEN", &token)],
        cols,
        rows,
        move || revoke(app, &t),
    );
    if r.is_err() {
        revoke(app, &token)
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn other_servers() {
        assert_eq!(
            others("[mcp_servers.pve-local]\ncommand='x'\n[mcp_servers.pve-local.env]\n[ mcp_servers.\"due\" ]\n[mcp_servers.plancia]\n[profiles.x]\n").into_iter().collect::<Vec<_>>(),
            ["due", "pve-local"]
        )
    }
}
