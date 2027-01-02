# Plancia as an MCP server

[Italiano](#italiano)

External MCP clients on the same PC have **read-only** access to SSH terminals that you explicitly share. MCP cannot open connections, execute commands (including root or sudo), write files, or change server settings. There is no full-access mode for external clients.

1. In Plancia open **Settings → AI → Other programs (MCP)** and choose the permissions, then turn it on. It is off by default. Enabled operations run directly without an approval for each call.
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

   With several vaults each one is a server of its own: turn MCP on in every vault that needs it. Plancia shows the right text there, for example `plancia-3f0a` with the arguments `mcp 3f0af773d1bf`. Without the second argument it is the first vault.
3. Open an SSH session yourself and turn on its **AI** switch. Sessions without the switch stay invisible.

| Tool | What it does |
|---|---|
| `list_sessions` | lists the open sessions you have shared |
| `read_terminal` | reads the last lines, with recognisable secrets hidden |
| `read_status` | reads recent CPU, memory and uptime already collected by the monitor; off by default |

Plancia must be open and unlocked. The server listens on `127.0.0.1` only, refuses web pages and uses a new token at every start, kept in a file only your user can read. What the AI reads is sent to its provider. Everything is written to the AI log.

Read-only access still includes existing terminal output. Avoid sharing privileged terminals or sensitive output: redaction is not exhaustive. Sharing expires after an hour without use. Plancia records access in its local audit log.

Each permission is independent and revocation takes effect on new requests. A client with a cached tool list may need to refresh it. This restriction is enforced by Plancia's MCP server. It does not sandbox external programs or change the approval workflow of Plancia's built-in AI panes.

---

## Italiano

I client MCP esterni sullo stesso PC hanno accesso **in sola lettura** ai terminali SSH che condividi. Via MCP non si possono aprire connessioni, eseguire comandi (neanche come root o con sudo), scrivere file o cambiare configurazioni. Non esiste un profilo di accesso completo per i client esterni.

1. In Plancia apri **Impostazioni → AI → Altri programmi (MCP)** e scegli i permessi, poi accendilo. All'inizio è spento. Le operazioni abilitate partono senza conferme per ogni chiamata.
2. Collega il programma con il testo che Plancia mostra lì, già pronto con il percorso giusto: un comando per Claude Code, un pezzo di configurazione per Claude Desktop e Codex (gli esempi sono qui sopra). Con più archivi ognuno è un server a sé: accendi MCP in quelli che servono e usa il testo che mostra ciascuno.
3. Apri tu una sessione SSH e accendi il suo interruttore **AI**. Le sessioni senza interruttore restano invisibili.

| Strumento | Cosa fa |
|---|---|
| `list_sessions` | elenca le sessioni aperte che hai condiviso |
| `read_terminal` | legge le ultime righe, con i segreti riconoscibili nascosti |
| `read_status` | legge CPU, memoria e uptime già raccolti dal monitor; spento di default |

Plancia deve essere aperta e sbloccata. Il server ascolta solo su `127.0.0.1`, rifiuta le pagine web e usa un gettone nuovo a ogni avvio, in un file che solo il tuo utente può leggere. Quello che l'AI legge viene inviato al suo fornitore. Tutto finisce nel registro AI.

La sola lettura comprende anche quello che era già nel terminale. Evita di condividere terminali privilegiati o contenuti sensibili: il filtro non nasconde tutti i segreti. La condivisione si spegne dopo un'ora senza uso. Plancia registra gli accessi nel registro locale.

Ogni permesso è indipendente; le modifiche valgono dalle richieste successive. Se il client conserva l’elenco degli strumenti, potrebbe doverlo aggiornare. Il limite è applicato dal server MCP di Plancia. Non limita i permessi propri dei programmi esterni e non cambia le approvazioni dei pannelli AI integrati.
