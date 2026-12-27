# Plancia per Windows e Linux

[English](README.md) · **Italiano**

Client moderno per collegarsi ai server da Windows e Linux, sulla scia di MobaXterm, scritto in Rust. Interfaccia in italiano, inglese e tedesco.

| Repository | Che cosa contiene |
|---|---|
| **plancia-windows** (questo) | il programma per Windows e Linux |
| [plancia-android](https://github.com/andrea1999-wq/plancia-android) | l'app Android nativa, sullo stesso archivio |
| [plancia-api](https://github.com/andrea1999-wq/plancia-api) | il motore comune: archivio cifrato, sincronizzazione, profili VPN, regole sui comandi rischiosi |

- **Sessioni**: SSH, SFTP, RDP, VNC, FTP/FTPS, S3, Telnet, Mosh, RSH, XDMCP, seriale, WSL e pagine web, divise in gruppi, ognuno col suo colore
- **VPN inclusa**: profili WireGuard e OpenVPN per sessione, accesi solo se il server non risponde direttamente
- **RDP** in una finestra sua, su più schermi, con gli appunti condivisi solo dove vuoi
- **Dashboard dei server**: processore, memoria, temperature, dischi, rete e servizi dalla connessione SSH già aperta, senza installare niente sul server
- **Pannello AI**: Claude Code e Codex con il tuo account; vedono solo le sessioni che permetti e ogni comando va approvato
- **Server MCP**: le stesse sessioni da Claude Code, Claude Desktop, Codex o un altro programma MCP ([come si fa](MCP.md#italiano))
- **Tunnel, finestre X11, comandi salvati**, anche su più server insieme
- **Archivio cifrato** (scrypt + AES-256-GCM), sincronizzato fra PC e telefono con il drive che usi già: Google Drive, OneDrive, Dropbox, iCloud Drive, Nextcloud, kDrive e altri, o una cartella qualsiasi. Non esiste un server di Plancia
- **Aggiornamenti firmati** dalle release di GitHub: nessun account, nessuna telemetria

## Scaricare
**[Ultima versione](https://github.com/andrea1999-wq/plancia-windows/releases/latest)**: installer per Windows, AppImage e `.deb` per Linux. Si aggiornano da questa pagina. L'app Android ha [la sua](https://github.com/andrea1999-wq/plancia-android/releases/latest).

## Compilarla da sé
Su Linux a 64 bit (Debian o Ubuntu), con Node.js 22 o più nuovo e [Rust](https://rustup.rs):

```sh
sudo apt install build-essential curl file unzip binutils xz-utils libssl-dev libwebkit2gtk-4.1-dev libxdo-dev librsvg2-dev
git clone --recurse-submodules https://github.com/andrea1999-wq/plancia-windows.git && cd plancia-windows
npm ci && npm run strumenti -- linux windows firma     # strumenti esterni, controllati con l'impronta
npm test && npm start                                  # prove, poi l'app dal codice
npm run rust:pacchetti                                 # AppImage e deb, in uscita/
```
L'installer per Windows si crea su Windows con lo stesso comando, oppure da Linux:

```sh
sudo apt install nsis mingw-w64 default-jre-headless && rustup target add x86_64-pc-windows-gnu   # NSIS 3.11 o più nuovo
npm run rust:pacchetti -- windows
```
**Con i propri aggiornamenti.** Scrivi il tuo repository pubblico in `pc`, dentro `src/shared/channel.json`, svuota `chiave` e lancia `npm run chiavi`: crea le tue chiavi in `firma/`, che git ignora, e scrive lì quella pubblica. Per non avere aggiornamenti lascia vuoto `pc`. Tieni `firma/` al sicuro: chi ce l'ha può firmare aggiornamenti che i tuoi PC accettano, e senza le copie installate non si aggiornano più. `npm run firma -- FILE.exe` firma l'installer, `scripts/schede.mjs` scrive le schede firmate da mettere nella release accanto ai pacchetti.

## Sicurezza
Come Plancia protegge i tuoi server e come segnalare un problema: [SECURITY.md](SECURITY.md#italiano).

## Da sapere
- Su Windows l'installer è firmato con un certificato fatto in casa, quindi SmartScreen avvisa al primo avvio.
- La valutazione del rischio dell'AI e l'oscuramento dei segreti aiutano, ma non sono una garanzia: leggi sempre il comando.

## Licenza
[PolyForm Noncommercial 1.0.0](LICENSE): il codice si può leggere, compilare, modificare, condividere e usare gratis, ma non per scopi commerciali.
