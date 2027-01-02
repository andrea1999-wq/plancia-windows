<div align="center">

<img src="docs/icon.png" width="96" alt="">

# Plancia for Windows and Linux

**Your servers in one window: terminal, files, remote desktop and VPN.**

[![Latest release](https://img.shields.io/github/v/release/andrea1999-wq/plancia-windows?label=release&color=0a64f0)](https://github.com/andrea1999-wq/plancia-windows/releases/latest)
[![Tests](https://github.com/andrea1999-wq/plancia-windows/actions/workflows/tests.yml/badge.svg)](https://github.com/andrea1999-wq/plancia-windows/actions/workflows/tests.yml)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%C2%B7%2011-0078d4)
![Linux](https://img.shields.io/badge/Linux-AppImage%20%C2%B7%20deb-f2b705)
![Rust](https://img.shields.io/badge/app-Rust%20%C2%B7%20Tauri-b7410e)
![English, German, Italian](https://img.shields.io/badge/languages-EN%20%C2%B7%20DE%20%C2%B7%20IT-2e7d32)
[![PolyForm Noncommercial 1.0.0](https://img.shields.io/badge/license-PolyForm%20Noncommercial-lightgrey)](LICENSE)

**English** · [Italiano](#plancia-per-windows-e-linux)

<img src="docs/desktop.png" width="840" alt="Servers in coloured groups and an open terminal">

<img src="docs/dashboard.png" width="415" alt="The dashboard of a server"> <img src="docs/proxmox.png" width="415" alt="The Proxmox panel in the light look">

<sub>The servers in the pictures are invented.</sub>

</div>

A remote client in the spirit of MobaXterm. There is no Plancia server and no account: your data stays in one encrypted file, on the drive you already use.

## Install

64-bit PCs. Everything is on the **[download page](https://github.com/andrea1999-wq/plancia-windows/releases/latest)**.

- **Windows**: download `Plancia-Installa-….exe` and open it. The signature is self-made, so SmartScreen warns the first time.
- **Linux**: download the `.AppImage`, make it executable (`chmod +x Plancia-*.AppImage`) and open it; or install the `.deb` on Debian and Ubuntu.

Releases built on GitHub carry a proof that each file comes from this public code. To check one, use the [GitHub CLI](https://cli.github.com): `gh attestation verify FILE -R andrea1999-wq/plancia-windows`. If it finds nothing, that release was built on the author's PC.

At the first start choose a main password. Nobody can recover it, so keep it safe.

| The family | |
|---|---|
| **plancia-windows** | the program for Windows and Linux (this one) · [download](https://github.com/andrea1999-wq/plancia-windows/releases/latest) |
| [plancia-android](https://github.com/andrea1999-wq/plancia-android) | the app for Android, on the same vault · [download](https://github.com/andrea1999-wq/plancia-android/releases/latest) |
| [plancia-api](https://github.com/andrea1999-wq/plancia-api) | the shared engine: a library, there is no server |

## What it does

| | |
|---|---|
| 🖥️ **Every kind of session** | SSH, SFTP, RDP, VNC, FTP/FTPS, S3, Telnet, Mosh, RSH, XDMCP, serial, WSL (on Windows) and web pages, in coloured groups |
| 📁 **Files** | mark, copy, cut, paste and drag as in your file manager, on one server, between two, or from the PC, and on Windows also out to File Explorer and the desktop; nothing half-done takes the place of a good file, not even after a crash |
| 🪟 **Remote desktop** | RDP in its own window, across several monitors, with the clipboard shared only where you want |
| 🔀 **Built-in VPN** | WireGuard, Headscale and OpenVPN per session, switched on only when the server does not answer directly |
| 📊 **Dashboard** | CPU, memory, temperatures, disks, network and services over the SSH connection you already have: nothing to install on the server |
| 📦 **Panels** | Proxmox machines and snapshots, Docker and Podman containers, disk health |
| 🤖 **AI, if you want it** | Claude Code and Codex with your own account; they see only the sessions you allow and every command needs your approval |
| 🔌 **MCP server** | read-only access to shared SSH terminals from local MCP clients ([how](MCP.md)) |
| ⚡ **Everyday tools** | tunnels, Linux windows (X11), Wake-on-LAN, saved commands, also on several servers at once; copy and paste in the terminal as in MobaXterm, Windows or Linux; import from MobaXterm |
| 🔄 **PC and phone** | one vault synced through Google Drive, OneDrive, Dropbox, iCloud Drive, Nextcloud, kDrive and others, or any folder |
| 🗂️ **Several vaults** | for example Work and Private, each with its own password, window and file on the drive, open side by side (Settings → Vaults) |

- **Encrypted**: servers, passwords and keys are in one file (scrypt + AES-256-GCM), with a daily copy kept for the last 14 days of use.
- **Private**: no account and no telemetry.
- **Up to date**: it updates itself from this page and installs only what is signed with this project's key.

## Good to know

- The AI risk rating and the masking of secrets help, but they are no guarantee: always read the command.
- When you paste or drop files from Plancia in File Explorer, Explorer never writes them itself: for a moment it creates an empty-looking file called `Plancia.….parziale`, which shows Plancia the folder and goes away at once. The download then runs in Plancia, so stopping it or a crash can't cost you the file that was there before.
- While files are on their way, `in-corso.json` in the program's folder notes what isn't finished yet. After a crash Plancia removes exactly that: on the PC at the next start, on a server when you open its files again, and once more ten minutes later. What a server can't promise to have on its disk (FTP) waits next to it for as long: the earlier text of a file you have edited. That text is encrypted, and so are the names of servers and their folders.
- OpenVPN works for the whole PC, WireGuard and Headscale only for Plancia.
- Headscale: VPN → "Add Headscale", then your server's `https` address and an optional access key. The engine is Tailscale's own open source library, without logging or telemetry; it only talks to the server you choose and to the relays that server lists.
- Several vaults: if the usual place on your drive is taken, the next vault gets a folder with its name. Updates are installed when the other vaults are closed. Removing a vault from the list deletes nothing you created. **Before creating a second vault, update Plancia on every PC and phone that uses the same drive**: earlier versions only open the first one, and can merge two vaults that have the same main password.
- How Plancia protects your servers, and what it does not protect from: [SECURITY.md](SECURITY.md).

## Building your own

On 64-bit Linux (Debian or Ubuntu), with Node.js 22 or newer and [Rust](https://rustup.rs):

```sh
sudo apt install build-essential curl file unzip binutils xz-utils libssl-dev libwebkit2gtk-4.1-dev libxdo-dev librsvg2-dev
git clone --recurse-submodules https://github.com/andrea1999-wq/plancia-windows.git && cd plancia-windows
npm ci && npm run strumenti -- linux windows firma     # external tools, checked by hash
npm test && npm start                                  # tests, then the app from source
npm run rust:pacchetti                                 # AppImage and deb, in uscita/
```
The Windows installer can be built on Windows with the same command, or on Linux:

```sh
sudo apt install nsis mingw-w64 default-jre-headless && rustup target add x86_64-pc-windows-gnu   # NSIS 3.11 or newer
npm run rust:pacchetti -- windows
```
**With your own updates.** Write your public repository in `pc` inside `src/shared/channel.json`, empty `chiave`, and run `npm run chiavi`: it creates your keys in `firma/`, which git ignores, and writes the public one there. For no updates leave `pc` empty. Keep `firma/` somewhere safe: whoever has it can sign updates your PCs accept, and without it installed copies stop updating. `npm run firma -- FILE.exe` signs the installer, `scripts/schede.mjs` writes the signed update cards to put in the release next to the packages.

Where things are:

| Folder | What it holds |
|---|---|
| `src/ui/` | the interface (Preact), one screen per file; its styles are in `src/ui/styles/` |
| `src/shared/` | types, texts, risk rules and how a server's status is read |
| `src-tauri/src/commands/` | what the interface can ask of the program, by subject |
| `src-tauri/src/vpn/`, `src-tauri/src/ai/` | the VPNs, Claude Code and Codex |
| `src-tauri/src/` | terminals, files, remote desktops, tunnels, updates |
| `engine/` | the vault and the rules shared with the phone: [plancia-api](https://github.com/andrea1999-wq/plancia-api) |
| `test/` | tests that drive the real program |

Names and comments in the code are in English; script messages are in Italian.

## License

[PolyForm Noncommercial 1.0.0](LICENSE): source-available, **not** open source. Free to read, build, modify, share and use for any noncommercial purpose; commercial use isn't allowed.
Found a security problem? [Report it privately](https://github.com/andrea1999-wq/plancia-windows/security/advisories/new).

---

<div align="center">

<img src="docs/icon.png" width="96" alt="">

# Plancia per Windows e Linux

**I tuoi server in una finestra: terminale, file, desktop remoto e VPN.**

[![Latest release](https://img.shields.io/github/v/release/andrea1999-wq/plancia-windows?label=release&color=0a64f0)](https://github.com/andrea1999-wq/plancia-windows/releases/latest)
[![Tests](https://github.com/andrea1999-wq/plancia-windows/actions/workflows/tests.yml/badge.svg)](https://github.com/andrea1999-wq/plancia-windows/actions/workflows/tests.yml)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%C2%B7%2011-0078d4)
![Linux](https://img.shields.io/badge/Linux-AppImage%20%C2%B7%20deb-f2b705)
![Rust](https://img.shields.io/badge/app-Rust%20%C2%B7%20Tauri-b7410e)
![English, German, Italian](https://img.shields.io/badge/languages-EN%20%C2%B7%20DE%20%C2%B7%20IT-2e7d32)
[![PolyForm Noncommercial 1.0.0](https://img.shields.io/badge/license-PolyForm%20Noncommercial-lightgrey)](LICENSE)

[English](#plancia-for-windows-and-linux) · **Italiano**

<img src="docs/desktop.png" width="840" alt="I server in gruppi colorati e un terminale aperto">

<img src="docs/dashboard.png" width="415" alt="La dashboard di un server"> <img src="docs/proxmox.png" width="415" alt="Il pannello Proxmox con l’aspetto chiaro">

<sub>I server nelle immagini sono inventati.</sub>

</div>

Un client per collegarsi ai server, sulla scia di MobaXterm. Non esiste un server di Plancia e non serve un account: i dati stanno in un solo file cifrato, sul drive che usi già.

## Installazione

Per PC a 64 bit. Tutto si trova nella **[pagina di scaricamento](https://github.com/andrea1999-wq/plancia-windows/releases/latest)**.

- **Windows**: scarica `Plancia-Installa-….exe` e aprilo. La firma è fatta in casa, quindi SmartScreen avvisa la prima volta.
- **Linux**: scarica l'`.AppImage`, rendila eseguibile (`chmod +x Plancia-*.AppImage`) e aprila; oppure installa il `.deb` su Debian e Ubuntu.

Le versioni compilate su GitHub portano la prova che ogni file viene da questo codice pubblico. Per controllarne uno c'è la [GitHub CLI](https://cli.github.com): `gh attestation verify FILE -R andrea1999-wq/plancia-windows`. Se non trova niente, quella versione è stata compilata sul PC dell'autore.

Al primo avvio si sceglie una password principale. Nessuno può recuperarla: conservala bene.

| La famiglia | |
|---|---|
| **plancia-windows** | il programma per Windows e Linux (questo) · [scarica](https://github.com/andrea1999-wq/plancia-windows/releases/latest) |
| [plancia-android](https://github.com/andrea1999-wq/plancia-android) | l’app per Android, sullo stesso archivio · [scarica](https://github.com/andrea1999-wq/plancia-android/releases/latest) |
| [plancia-api](https://github.com/andrea1999-wq/plancia-api) | il motore comune: una libreria, non c’è un server |

## Che cosa fa

| | |
|---|---|
| 🖥️ **Ogni tipo di sessione** | SSH, SFTP, RDP, VNC, FTP/FTPS, S3, Telnet, Mosh, RSH, XDMCP, seriale, WSL (su Windows) e pagine web, in gruppi colorati |
| 📁 **File** | selezionare, copiare, tagliare, incollare e trascinare come nel gestore file, su un server, fra due o dal PC, e su Windows anche verso Esplora file e il desktop; niente di incompleto prende il posto di un file buono, nemmeno dopo un blocco del PC |
| 🪟 **Desktop remoto** | RDP in una finestra sua, su più schermi, con gli appunti condivisi solo dove vuoi |
| 🔀 **VPN inclusa** | WireGuard, Headscale e OpenVPN per sessione, accesi solo se il server non risponde direttamente |
| 📊 **Dashboard** | processore, memoria, temperature, dischi, rete e servizi dalla connessione SSH già aperta: sul server non si installa niente |
| 📦 **Pannelli** | macchine e snapshot di Proxmox, container Docker e Podman, salute dei dischi |
| 🤖 **AI, se la vuoi** | Claude Code e Codex con il tuo account; vedono solo le sessioni che permetti e ogni comando va approvato |
| 🔌 **Server MCP** | accesso in sola lettura ai terminali SSH condivisi, da client MCP locali ([come si fa](MCP.md#italiano)) |
| ⚡ **Strumenti di ogni giorno** | tunnel, finestre Linux (X11), accensione dalla rete, comandi salvati, anche su più server insieme; copia e incolla nel terminale come in MobaXterm, Windows o Linux; importa da MobaXterm |
| 🔄 **PC e telefono** | un solo archivio, sincronizzato con Google Drive, OneDrive, Dropbox, iCloud Drive, Nextcloud, kDrive e altri, o con una cartella qualsiasi |
| 🗂️ **Più archivi** | per esempio Lavoro e Privato, ognuno con la sua password, la sua finestra e il suo file sul drive, aperti fianco a fianco (Impostazioni → Archivi) |

- **Cifrata**: server, password e chiavi stanno in un solo file (scrypt + AES-256-GCM), con una copia al giorno per gli ultimi 14 giorni d'uso.
- **Privata**: nessun account e nessuna telemetria.
- **Aggiornata**: si aggiorna da questa pagina e installa solo ciò che è firmato con la chiave di questo progetto.

## Da sapere

- La valutazione del rischio dell'AI e l'oscuramento dei segreti aiutano, ma non sono una garanzia: leggi sempre il comando.
- Quando incolli o rilasci in Esplora file dei file presi da Plancia, non è mai Esplora file a scriverli: crea per un attimo un file quasi vuoto, `Plancia.….parziale`, che mostra a Plancia la cartella e sparisce subito. Lo scaricamento avviene poi in Plancia, così né un'interruzione né un blocco ti costano il file che c'era prima.
- Mentre i file sono in viaggio, `in-corso.json` nella cartella del programma tiene nota di ciò che non è finito. Dopo un blocco Plancia toglie proprio quello: sul PC al prossimo avvio, su un server quando ne riapri i file, e ancora una volta dieci minuti dopo. Quello che un server non sa garantire di avere sul disco (FTP) aspetta lì accanto altrettanto: il testo di prima di un file che hai modificato. Quel testo è cifrato, e così i nomi dei server e delle loro cartelle.
- OpenVPN vale per tutto il PC, WireGuard e Headscale solo per Plancia.
- Headscale: VPN → "Aggiungi Headscale", poi l'indirizzo `https` del tuo server e, se vuoi, una chiave di accesso. Il motore è la libreria open source di Tailscale, senza registri né telemetria; parla solo con il server che scegli e con i ponti che quel server elenca.
- Più archivi: se il posto solito sul drive è occupato, il prossimo archivio ha una cartella con il suo nome. Gli aggiornamenti si installano quando gli altri archivi sono chiusi. Togliere un archivio dall'elenco non cancella niente di quello che hai creato. **Prima di creare un secondo archivio aggiorna Plancia su tutti i PC e i telefoni che usano lo stesso drive**: le versioni precedenti aprono solo il primo, e possono unire due archivi che hanno la stessa password principale.
- Come Plancia protegge i tuoi server, e da che cosa non protegge: [SECURITY.md](SECURITY.md#italiano).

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

Dove si trova che cosa:

| Cartella | Che cosa contiene |
|---|---|
| `src/ui/` | l'interfaccia (Preact), una schermata per file; gli stili sono in `src/ui/styles/` |
| `src/shared/` | tipi, testi, regole sui rischi e lettura dello stato dei server |
| `src-tauri/src/commands/` | quello che l'interfaccia può chiedere al programma, per argomento |
| `src-tauri/src/vpn/`, `src-tauri/src/ai/` | le VPN, Claude Code e Codex |
| `src-tauri/src/` | terminali, file, desktop remoti, tunnel, aggiornamenti |
| `engine/` | l'archivio e le regole in comune con il telefono: [plancia-api](https://github.com/andrea1999-wq/plancia-api) |
| `test/` | prove che usano il programma vero |

Nel codice nomi e commenti sono in inglese; i messaggi degli script sono in italiano.

## Licenza

[PolyForm Noncommercial 1.0.0](LICENSE): il codice si può leggere, compilare, modificare, condividere e usare gratis, ma non per scopi commerciali.
Un problema di sicurezza? [Segnalazione privata](https://github.com/andrea1999-wq/plancia-windows/security/advisories/new).
