# Plancia

[English](README.md) · **[Guida per ospitarla da sé](SELFHOSTING.it.md)**

Client moderno per collegarsi ai server da Windows e Linux, sulla scia di MobaXterm, con un'app Android. Interfaccia in italiano, inglese e tedesco.

- **Sessioni**: SSH, SFTP, RDP, VNC, FTP/FTPS, S3, Telnet, Mosh, RSH, XDMCP, seriale, WSL e pagine web, divise in gruppi, ognuno col suo colore
- **VPN inclusa**: profili WireGuard e OpenVPN per sessione, accesi solo se il server non risponde direttamente
- **RDP** in una finestra sua, su più schermi, con gli appunti condivisi solo dove vuoi
- **Dashboard dei server**: processore, memoria, temperature, dischi, rete e servizi dalla connessione SSH già aperta, senza installare niente sul server
- **Pannello AI**: Claude Code e Codex con il tuo account; vedono solo le sessioni che permetti e ogni comando va approvato
- **Server MCP**: le stesse sessioni da Claude Code, Claude Desktop, Codex o un altro programma MCP ([come si fa](MCP.md#italiano))
- **Tunnel, finestre X11, comandi salvati**, anche su più server insieme
- **Archivio cifrato** (scrypt + AES-256-GCM), sincronizzato fra PC e telefono con una cartella a tua scelta
- **Aggiornamenti firmati** dal tuo GitLab: nessun servizio cloud, nessun account, nessuna telemetria

Qui non ci sono installer pronti: ognuno compila i suoi, con le proprie chiavi. La [guida](SELFHOSTING.it.md) spiega come.

## Sicurezza
Come Plancia protegge i tuoi server e come segnalare un problema: [SECURITY.md](SECURITY.md#italiano).

## Da sapere
- Su Windows l'installer è firmato con il tuo certificato, quindi SmartScreen avvisa al primo avvio.
- L'app Android va solo su telefoni ARM a 64 bit.
- La valutazione del rischio dell'AI e l'oscuramento dei segreti aiutano, ma non sono una garanzia: leggi sempre il comando.

## Licenza
Il codice si può leggere, compilare, modificare, condividere e usare gratis, anche per lavoro. Non si può rivendere. Vedi [LICENSE](LICENSE).
