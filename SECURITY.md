# Security

[Italiano](#italiano)

## Reporting a problem
Please do not open a public issue. Use **Security → Report a vulnerability** on this repository: only the owner sees it. Say what you did, what happened and which version you used. Remove real server names, passwords and keys first.

Only the latest version gets fixes. This is a personal project: there is no guaranteed response time and no reward.

## How it works
- **Vault**: servers, passwords and keys are in one file encrypted with scrypt (N=131072) and AES-256-GCM. Without the main password nobody can open it, and nobody can recover it. After a password change the local backup copies move to the new password too.
- **Server identity**: SSH keys and RDP, VNC and FTPS certificates are confirmed on first use, or for SSH by a CA you added for certain addresses, for all groups or one. A change is always flagged, with two exceptions: an FTPS certificate that any browser would accept, renewed by another one just as valid, and an SSH server your CA vouches for. A key you confirmed yourself is never replaced by a CA without asking once. If a server covered by a CA shows no valid certificate, Plancia warns you, unless its key is the one you confirmed. Dialogs name the saved session and its address. Each saved session keeps its own identity, so two networks can use the same address. Plancia warns you if the server that answers is one you saved elsewhere.
- **Certificates from step-ca**: Plancia keeps the opened provisioner key and the certificates in memory only and forgets them when it locks. The CA never gets the provisioner's password. You can save it: then it is in the vault, like the other passwords. It checks the CA by the fingerprint you entered or, without one, like a browser. Before a browser sign-in it shows which session and CA want it and where you sign in, and warns you if other addresses are involved (except Google's own). On the phone, other apps can reach the address where the browser's answer arrives, but without the random value of that sign-in it counts for nothing. If Plancia locks there during a browser sign-in, only the connection being opened still gets its certificate; none is kept. The PC cancels the sign-in.
- **Passwords on the way**: Plancia, not the server, picks the safest VNC sign-in on offer. It asks before it sends a password unprotected (VNC in plain text, VNC sign-ins that do not prove who answers, RDP without NLA, FTP without TLS), and stops if a server that used to protect it no longer does.
- **Recorded today, decrypted tomorrow**: if the server knows it, the key exchange is hybrid, a post-quantum method together with a classic one, so both would have to be broken. SSH and SFTP offer ML-KEM and sntrup761 first, like OpenSSH; the PC also accepts OpenSSH's new hybrid ML-DSA keys. On the PC, RDP, S3, step-ca and updates offer ML-KEM too; on the phone, S3, step-ca and updates follow Android. Headscale and OpenVPN do it when both ends are recent enough. Any other server is reached the classic way, without a warning. For SSH, SFTP and RDP, outdated methods are offered only if you allow them for that session, and only as a last resort. Settings → Advanced adds newer combinations: on the PC also TLS 1.3 for FTPS, on the phone ML-KEM for RDP. Still classic: VNC, FTPS (except on the PC with that option), WireGuard without a preshared key, and nearly all signatures.
- **AI**: it sees only the sessions you share and every command needs your approval. Risky commands also ask for a way back. A command starts only on a fresh, empty prompt, and commands that shells read in different ways are refused. AI panes cannot run programs, read or change files on your PC, reach other AI sessions or use your other MCP servers. The log is chained and signed, so changes show.
- **Clipboard**: it is shared only with the remote desktop you are using, and you can turn it off per session. VNC gets it only when you paste.
- **Local services** (MCP, remote desktop bridge) listen on `127.0.0.1` only and need a random token. The proxy for internal web pages and S3 only answers programs of your own user.
- **Updates** are installed only if signed with the key of whoever built your copy.
- **Interface**: it loads no external content, and its window cannot open other pages.

## What it does not protect from
- Malware running as your own user: it can read the memory of open programs and what you type.
- A tunnel you create yourself: while it is on, every program and user of the PC can use that port.
- Graphical programs from a server (X11) on Windows: VcXsrv, if you install it, listens on a network port, protected by a random key.
- Windows Hello and fingerprint make unlocking easier; they are not a second barrier. A program running as you can bring up the same Windows Hello prompt: confirm only when you are unlocking Plancia. The 30-day reminder to type the password is a convenience, not a protection.
- The AI log's seal lives on the same PC and in the vault: it shows changes made by others, not by someone who has your unlocked vault.
- On the phone, the main password and the vault key are wiped from memory after use and on lock. The saved servers themselves are ordinary Java text: Android frees them, but nobody can force it to overwrite them.
- A short provisioner password: step-ca gives the encrypted key to anyone who can reach it, so it can be guessed at leisure. Use a long random one. With a browser sign-in, a CA you should not trust could use the sign-in at another CA that has the same client ID.
- A command you approve. The risk labels and the masking of secrets help, but they miss things.
- What the AI reads is sent to its provider.
- OpenVPN works for the whole PC, not just for Plancia. On Windows it runs through OpenVPN's own service, which takes full profiles only from administrators and members of "OpenVPN Administrators": programs running as such a user can use it too. With two active at once, equal addresses can lead to the wrong network: Plancia asks first.
- Copies of the vault kept elsewhere, for example in your cloud's version history, still open with the password they had then.

---

## Italiano

### Segnalare un problema
Non aprire una segnalazione pubblica. Usa **Security → Report a vulnerability** in questo repository: la vede solo il proprietario. Scrivi cosa hai fatto, cosa è successo e con quale versione. Togli prima nomi veri di server, password e chiavi.

Si corregge solo l'ultima versione. È un progetto personale: nessun tempo di risposta garantito e nessun premio.

### Come funziona
- **Archivio**: server, password e chiavi stanno in un solo file cifrato con scrypt (N=131072) e AES-256-GCM. Senza la password principale nessuno lo apre, e nessuno può recuperarla. Quando cambi password passano a quella nuova anche le copie locali.
- **Identità dei server**: chiavi SSH e certificati RDP, VNC e FTPS si confermano al primo accesso; per SSH può garantire anche una CA che hai aggiunto per certi indirizzi, per tutti i gruppi o per uno solo. Se cambiano arriva sempre un avviso, con due eccezioni: un certificato FTPS valido per qualunque browser, rinnovato con un altro altrettanto valido, e un server SSH per cui garantisce la tua CA. Una CA non prende mai il posto di una chiave confermata da te senza chiederlo una volta. Se un server coperto da una CA non mostra un certificato valido, Plancia ti avvisa, a meno che la sua chiave sia quella che hai confermato. Le finestre dicono il nome della sessione salvata e il suo indirizzo. Ogni sessione salvata ha la sua identità, quindi due reti possono usare lo stesso indirizzo. Se risponde un server che hai salvato altrove, Plancia ti avvisa.
- **Certificati da step-ca**: Plancia tiene la chiave aperta del provisioner e i certificati solo in memoria e li dimentica quando si blocca. La password del provisioner non arriva mai alla CA. Se vuoi puoi salvarla: allora sta nell'archivio, come le altre. Riconosce la CA dall'impronta che hai scritto oppure, se manca, come fa un browser. Prima di un accesso nel browser dice quale sessione e quale CA lo chiedono e dove accedi, e ti avvisa se passa anche da altri indirizzi (tranne quelli di Google). Sul telefono anche altre app possono raggiungere l'indirizzo dove arriva la risposta del browser, ma senza il valore casuale di quell'accesso non conta niente. Se lì Plancia si blocca durante un accesso nel browser, solo la connessione che si sta aprendo riceve ancora il suo certificato; non ne resta nessuno. Il PC annulla l'accesso.
- **Password in viaggio**: l'accesso VNC più sicuro lo sceglie Plancia, non il server. Prima di mandare una password senza protezione (VNC in chiaro, accessi VNC che non dimostrano chi risponde, RDP senza NLA, FTP senza TLS) chiede, e si ferma se un server che la proteggeva non lo fa più.
- **Registrato oggi, decifrato domani**: se il server lo sa fare, lo scambio delle chiavi è ibrido, un metodo post-quantistico insieme a uno classico: andrebbero violati tutti e due. SSH e SFTP propongono per primi ML-KEM e sntrup761, come OpenSSH; il PC accetta anche le nuove chiavi ibride ML-DSA di OpenSSH. Sul PC anche RDP, S3, step-ca e aggiornamenti propongono ML-KEM; sul telefono S3, step-ca e aggiornamenti seguono Android. Headscale e OpenVPN lo fanno se i due capi sono abbastanza recenti. Con gli altri server ci si collega nel modo classico, senza avvisi. Per SSH, SFTP e RDP i metodi superati si propongono solo se li permetti per quella sessione, e solo come ultima possibilità. Impostazioni → Avanzate aggiunge combinazioni più nuove: sul PC anche TLS 1.3 per FTPS, sul telefono ML-KEM per RDP. Restano classici VNC, FTPS (tranne sul PC con quell'opzione), WireGuard senza chiave condivisa e quasi tutte le firme.
- **AI**: vede solo le sessioni che condividi e ogni comando va approvato. Per quelli rischiosi serve anche il modo di tornare indietro. Un comando parte solo su un prompt nuovo e vuoto, e quelli che le shell leggono in modi diversi vengono rifiutati. Dai riquadri AI non si avviano programmi, non si leggono né si cambiano file del tuo PC, non si raggiungono altre sessioni AI e non si usano gli altri tuoi server MCP. Il registro è concatenato e firmato: le modifiche si vedono.
- **Appunti**: si condividono solo con il desktop remoto che stai usando e si spengono per singola sessione. Con VNC partono solo quando incolli.
- **Servizi locali** (MCP, ponte dei desktop remoti): ascoltano solo su `127.0.0.1` e vogliono un gettone casuale. Il passaggio per le pagine interne e S3 risponde solo ai programmi del tuo utente.
- **Aggiornamenti**: si installano solo se firmati con la chiave di chi ha compilato la tua copia.
- **Interfaccia**: non carica niente da fuori e la sua finestra non può aprire altre pagine.

### Da cosa non protegge
- Programmi malevoli che girano con il tuo utente: possono leggere la memoria dei programmi aperti e quello che scrivi.
- Un tunnel che crei tu: finché è acceso, quella porta la possono usare tutti i programmi e gli utenti del PC.
- Programmi grafici di un server (X11) su Windows: VcXsrv, se lo installi, ascolta su una porta di rete, protetta da una chiave casuale.
- Windows Hello e impronta rendono più comodo lo sblocco, non sono una seconda barriera. Un programma che gira con il tuo utente può far comparire la stessa richiesta di Windows Hello: conferma solo quando stai sbloccando Plancia. I 30 giorni dopo cui si riscrive la password sono un promemoria, non una protezione.
- Il sigillo del registro AI sta sullo stesso PC e nell'archivio: fa vedere le modifiche di altri, non di chi ha il tuo archivio sbloccato.
- Sul telefono la password principale e la chiave dell'archivio si cancellano dalla memoria dopo l'uso e al blocco. I server salvati sono normale testo Java: Android lo libera, ma nessuno può obbligarlo a sovrascriverlo.
- Una password corta del provisioner: step-ca dà la chiave cifrata a chiunque la raggiunga, che può provare a indovinarla con calma. Usane una lunga e casuale. Con l'accesso nel browser, una CA di cui non dovresti fidarti può usare quell'accesso presso un'altra CA con lo stesso client ID.
- Un comando che approvi tu. Etichette di rischio e segreti nascosti aiutano, ma qualcosa sfugge.
- Quello che l'AI legge viene inviato al suo fornitore.
- OpenVPN vale per tutto il PC, non solo per Plancia. Su Windows passa dal servizio di OpenVPN, che accetta profili completi solo da amministratori e membri di "OpenVPN Administrators": anche i programmi di un utente così possono usarlo. Con due accese insieme, indirizzi uguali possono portare alla rete sbagliata: Plancia chiede prima.
- Le copie dell'archivio che stanno altrove, per esempio nella cronologia del tuo cloud: si aprono ancora con la password di allora.
