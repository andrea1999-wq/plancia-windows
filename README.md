# Plancia

[Italiano](README.it.md) · **[Self-hosting guide](SELFHOSTING.md)**

A modern remote client for Windows and Linux, in the spirit of MobaXterm, with an Android companion app. Interface in English, German and Italian.

- **Sessions**: SSH, SFTP, RDP, VNC, FTP/FTPS, S3, Telnet, Mosh, RSH, XDMCP, serial, WSL and web pages, sorted in groups, each with its own colour
- **Built-in VPN**: WireGuard and OpenVPN profiles per session, switched on only when the server does not answer directly
- **RDP** in its own window, across several monitors, with the clipboard shared only where you want
- **Server dashboard**: CPU, memory, temperatures, disks, network and services over the SSH connection you already have, nothing to install on the server
- **AI panel**: Claude Code and Codex with your own account; they see only the sessions you allow and every command needs your approval
- **MCP server**: use the same sessions from Claude Code, Claude Desktop, Codex or any other MCP client ([how](MCP.md))
- **Tunnels, X11 windows, saved commands**, also on several servers at once
- **Encrypted vault** (scrypt + AES-256-GCM), synced between PC and phone through a folder of your choice
- **Signed updates** from GitHub releases, on the PC and on the phone: no account, no telemetry

## Download
**[Latest version](https://github.com/andrea1999-wq/plancia-selfhost/releases/latest)**: installer for Windows, AppImage and `.deb` for Linux, APK for Android. All come out together, and update themselves from this page.

Prefer your own build, with your own keys? The [guide](SELFHOSTING.md) takes you through it.

## Security
How Plancia protects your servers, and how to report a problem: [SECURITY.md](SECURITY.md).

## Good to know
- Code comments and script messages are in Italian.
- On Windows the installer is signed with a self-made certificate, so SmartScreen warns on first start.
- The Android app runs on 64-bit ARM phones only.
- The AI risk rating and secret masking help, but they are no guarantee: always read the command.

## Licence
Source-available, **not** open source: free to read, build, modify, share and use, also at work. No reselling. See [LICENSE](LICENSE).
