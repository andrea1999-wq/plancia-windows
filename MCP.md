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
3. Open an SSH session and turn on its **AI** switch, or let the AI ask you to open a saved server. Sessions without the switch stay invisible.

| Tool | What it does |
|---|---|
| `list_sessions` | lists the open sessions you have shared |
| `read_terminal` | reads the last lines, with recognisable secrets hidden |
| `open_session` | asks you to open a saved server by its exact name; nothing opens without your yes |
| `propose_command` | proposes a command; it runs only if you approve it |
| `wait_command` | waits for your decision or for the command to finish |

Plancia must be open and unlocked. The server listens on `127.0.0.1` only, refuses web pages and uses a new token at every start, kept in a file only your user can read. What the AI reads is sent to its provider. Everything is written to the AI log.

The approval card shows the prompt the command will run at, so you notice a `su` or a nested `ssh`. If the terminal changes while you read, you have to confirm again. Commands with invisible characters, tabs or shell history expansion (`!`) are refused, because they could run something other than what you read. The AI switch turns itself off after an hour without use.

Programs you connect here keep their own abilities: if one can run commands on this PC, that is outside Plancia's approval. The AI panes inside Plancia start Claude Code and Codex without a local shell, file editing or web access. They get the token through an environment variable, so whatever they start themselves (hooks, other MCP servers) could use it too, but still needs your approval for every command.

---

## Italiano

I programmi AI sullo stesso PC possono lavorare nelle sessioni SSH aperte in Plancia. Ogni comando lo approvi tu nella finestra di Plancia.

1. In Plancia apri **Impostazioni → AI → Altri programmi (MCP)** e accendilo. All'inizio è spento.
2. Collega il programma con il testo che Plancia mostra lì, già pronto con il percorso giusto: un comando per Claude Code, un pezzo di configurazione per Claude Desktop e Codex (gli esempi sono qui sopra).
3. Apri una sessione SSH e accendi il suo interruttore **AI**, oppure lascia che l'AI ti chieda di aprire un server salvato. Le sessioni senza interruttore restano invisibili.

| Strumento | Cosa fa |
|---|---|
| `list_sessions` | elenca le sessioni aperte che hai condiviso |
| `read_terminal` | legge le ultime righe, con i segreti riconoscibili nascosti |
| `open_session` | chiede di aprire un server salvato, con il nome esatto: senza il tuo sì non si apre |
| `propose_command` | propone un comando: gira solo se lo approvi |
| `wait_command` | aspetta la tua decisione o la fine del comando |

Plancia deve essere aperta e sbloccata. Il server ascolta solo su `127.0.0.1`, rifiuta le pagine web e usa un gettone nuovo a ogni avvio, in un file che solo il tuo utente può leggere. Quello che l'AI legge viene inviato al suo fornitore. Tutto finisce nel registro AI.

La scheda di approvazione mostra il prompt su cui partirà il comando, così ti accorgi di un `su` o di un `ssh` dentro la sessione. Se il terminale cambia mentre leggi, devi confermare di nuovo. I comandi con caratteri invisibili, tabulazioni o richiami alla cronologia (`!`) vengono rifiutati: potrebbero eseguire altro rispetto a quello che leggi. L'interruttore AI si spegne da solo dopo un'ora senza uso.

I programmi che colleghi qui mantengono quello che sanno già fare: se uno può eseguire comandi su questo PC, Plancia non c'entra e non chiede. I riquadri AI dentro Plancia avviano Claude Code e Codex senza comandi locali, modifiche ai file né web. Il gettone arriva loro in una variabile d'ambiente: anche quello che avviano da soli (hook, altri server MCP) potrebbe usarlo, ma ogni comando vuole comunque la tua approvazione.
