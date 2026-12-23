# Plancia as an MCP server

[Italiano](#italiano)

AI programs on the same PC can work in the SSH sessions you have open in Plancia. You approve every command in the Plancia window.

1. In Plancia open **Settings → AI → Other programs (MCP)** and turn it on. It is off by default.
2. Connect your program with the text Plancia shows there, already filled in with the right path:

   **Claude Code**
   ```sh
   claude mcp add --scope user plancia "/path/to/plancia" mcp
   ```
   **Claude Desktop** and most other clients (`claude_desktop_config.json`)
   ```json
   { "mcpServers": { "plancia": { "command": "/path/to/plancia", "args": ["mcp"] } } }
   ```
   **Codex** (`~/.codex/config.toml`)
   ```toml
   [mcp_servers.plancia]
   command = "/path/to/plancia"
   args = ["mcp"]
   tool_timeout_sec = 120
   ```
   On Windows the path is that of `plancia.exe`; in JSON and TOML each `\` is written `\\`.
3. Open an SSH session and turn on its **AI** switch. Sessions without it stay invisible.

| Tool | What it does |
|---|---|
| `list_sessions` | lists the open sessions you have shared |
| `read_terminal` | reads the last lines, with recognisable secrets hidden |
| `propose_command` | proposes a command; it runs only if you approve it |
| `wait_command` | waits for your decision or for the command to finish |

Plancia must be open and unlocked. The server listens on `127.0.0.1` only, refuses web pages and uses a new token at every start, kept in a file only your user can read. What the AI reads is sent to its provider. Everything is written to the AI log.

---

## Italiano

I programmi AI sullo stesso PC possono lavorare nelle sessioni SSH aperte in Plancia. Ogni comando lo approvi tu nella finestra di Plancia.

1. In Plancia apri **Impostazioni → AI → Altri programmi (MCP)** e accendilo. All'inizio è spento.
2. Collega il programma con il testo che Plancia mostra lì, già pronto con il percorso giusto: un comando per Claude Code, un pezzo di configurazione per Claude Desktop e Codex (gli esempi sono qui sopra).
3. Apri una sessione SSH e accendi il suo interruttore **AI**. Le altre restano invisibili.

| Strumento | Cosa fa |
|---|---|
| `list_sessions` | elenca le sessioni aperte che hai condiviso |
| `read_terminal` | legge le ultime righe, con i segreti riconoscibili nascosti |
| `propose_command` | propone un comando: gira solo se lo approvi |
| `wait_command` | aspetta la tua decisione o la fine del comando |

Plancia deve essere aperta e sbloccata. Il server ascolta solo su `127.0.0.1`, rifiuta le pagine web e usa un gettone nuovo a ogni avvio, in un file che solo il tuo utente può leggere. Quello che l'AI legge viene inviato al suo fornitore. Tutto finisce nel registro AI.
