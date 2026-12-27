# Plancia for Windows and Linux

**English** · [Italiano](README.it.md)

A modern remote client for Windows and Linux, in the spirit of MobaXterm, written in Rust. Interface in English, German and Italian.

| Repository | What it holds |
|---|---|
| **plancia-windows** (this one) | the program for Windows and Linux |
| [plancia-android](https://github.com/andrea1999-wq/plancia-android) | the native Android app, on the same vault |
| [plancia-api](https://github.com/andrea1999-wq/plancia-api) | the shared engine: encrypted vault, sync, VPN profiles, command risk rules |

- **Sessions**: SSH, SFTP, RDP, VNC, FTP/FTPS, S3, Telnet, Mosh, RSH, XDMCP, serial, WSL and web pages, sorted in groups, each with its own colour
- **Built-in VPN**: WireGuard and OpenVPN profiles per session, switched on only when the server does not answer directly
- **RDP** in its own window, across several monitors, with the clipboard shared only where you want
- **Server dashboard**: CPU, memory, temperatures, disks, network and services over the SSH connection you already have, nothing to install on the server
- **AI panel**: Claude Code and Codex with your own account; they see only the sessions you allow and every command needs your approval
- **MCP server**: use the same sessions from Claude Code, Claude Desktop, Codex or any other MCP client ([how](MCP.md))
- **Tunnels, X11 windows, saved commands**, also on several servers at once
- **Encrypted vault** (scrypt + AES-256-GCM), synced between PC and phone through the drive you already use: Google Drive, OneDrive, Dropbox, iCloud Drive, Nextcloud, kDrive and others, or any folder. There is no Plancia server
- **Signed updates** from GitHub releases: no account, no telemetry

## Download
**[Latest version](https://github.com/andrea1999-wq/plancia-windows/releases/latest)**: installer for Windows, AppImage and `.deb` for Linux. They update themselves from this page. The Android app has [its own page](https://github.com/andrea1999-wq/plancia-android/releases/latest).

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

## Security
How Plancia protects your servers, and how to report a problem: [SECURITY.md](SECURITY.md).

## Good to know
- Code comments and script messages are in Italian.
- On Windows the installer is signed with a self-made certificate, so SmartScreen warns on first start.
- The AI risk rating and secret masking help, but they are no guarantee: always read the command.

## Licence
[PolyForm Noncommercial 1.0.0](LICENSE): source-available, **not** open source. Free to read, build, modify, share and use for any noncommercial purpose; commercial use isn't allowed.
