# Security

[Italiano](#italiano)

## Reporting a problem
Please do not open a public issue. Use **Security → Report a vulnerability** on this repository: only the owner sees it. Say what you did, what happened and which version you used. Remove real server names, passwords and keys first.

Only the latest version gets fixes. This is a personal project: there is no guaranteed response time and no reward.

## How it works
- **Vault**: servers, passwords and keys are in one file encrypted with scrypt (N=131072) and AES-256-GCM. Without the main password nobody can open it, and nobody can recover it. After a password change the local backup copies move to the new password too.
- **Server identity**: SSH keys and RDP, VNC and FTPS certificates are confirmed on first use. A change is always flagged. Each saved session keeps its own identity, so two networks can use the same address. Plancia warns you if the server that answers is one you saved elsewhere.
- **AI**: it sees only the sessions you share and every command needs your approval. Risky commands also ask for a way back. The log is chained and signed, so changes show.
- **Clipboard**: it is shared only with the remote desktop you are using, and you can turn it off per session. VNC gets it only when you paste.
- **Local services** (MCP, remote desktop bridge) listen on `127.0.0.1` only and need a random token.
- **Updates** are installed only if signed with the key of whoever built your copy.
- **Interface**: it loads no external content, and its window cannot open other pages.

## What it does not protect from
- Malware running as your own user: it can read the memory of open programs and what you type.
- A command you approve. The risk labels and the masking of secrets help, but they miss things.
- What the AI reads is sent to its provider.
- OpenVPN works for the whole PC, not just for Plancia. With two active at once, equal addresses can lead to the wrong network: Plancia asks first.
- Copies of the vault kept elsewhere, for example in your cloud's version history, still open with the password they had then.

---

## Italiano

### Segnalare un problema
Non aprire una segnalazione pubblica. Usa **Security → Report a vulnerability** in questo repository: la vede solo il proprietario. Scrivi cosa hai fatto, cosa è successo e con quale versione. Togli prima nomi veri di server, password e chiavi.

Si corregge solo l'ultima versione. È un progetto personale: nessun tempo di risposta garantito e nessun premio.

### Come funziona
- **Archivio**: server, password e chiavi stanno in un solo file cifrato con scrypt (N=131072) e AES-256-GCM. Senza la password principale nessuno lo apre, e nessuno può recuperarla. Quando cambi password passano a quella nuova anche le copie locali.
- **Identità dei server**: chiavi SSH e certificati RDP, VNC e FTPS si confermano al primo accesso. Se cambiano arriva sempre un avviso. Ogni sessione salvata ha la sua identità, quindi due reti possono usare lo stesso indirizzo. Se risponde un server che hai salvato altrove, Plancia ti avvisa.
- **AI**: vede solo le sessioni che condividi e ogni comando va approvato. Per quelli rischiosi serve anche il modo di tornare indietro. Il registro è concatenato e firmato: le modifiche si vedono.
- **Appunti**: si condividono solo con il desktop remoto che stai usando e si spengono per singola sessione. Con VNC partono solo quando incolli.
- **Servizi locali** (MCP, ponte dei desktop remoti): ascoltano solo su `127.0.0.1` e vogliono un gettone casuale.
- **Aggiornamenti**: si installano solo se firmati con la chiave di chi ha compilato la tua copia.
- **Interfaccia**: non carica niente da fuori e la sua finestra non può aprire altre pagine.

### Da cosa non protegge
- Programmi malevoli che girano con il tuo utente: possono leggere la memoria dei programmi aperti e quello che scrivi.
- Un comando che approvi tu. Etichette di rischio e segreti nascosti aiutano, ma qualcosa sfugge.
- Quello che l'AI legge viene inviato al suo fornitore.
- OpenVPN vale per tutto il PC, non solo per Plancia. Con due accese insieme, indirizzi uguali possono portare alla rete sbagliata: Plancia chiede prima.
- Le copie dell'archivio che stanno altrove, per esempio nella cronologia del tuo cloud: si aprono ancora con la password di allora.
