# Ospitare Plancia da sé

[English](SELFHOSTING.md)

Gli installer si compilano su un PC Linux, si firmano con le proprie chiavi e, se si vogliono gli aggiornamenti automatici, si pubblicano sul proprio GitLab. Le copie installate chiedono solo a quel server e accettano solo file firmati con la tua chiave.

Vuoi solo usarla, senza aggiornamenti? Fai i passi 1, 2, 4 e 5.

## 1. Cosa serve
Un PC Linux a 64 bit (Debian o Ubuntu) con circa 15 GB liberi, Node.js 22 o più recente e [Rust](https://rustup.rs).

```sh
sudo apt install build-essential curl file unzip binutils xz-utils libssl-dev libwebkit2gtk-4.1-dev libxdo-dev librsvg2-dev
# solo per l'installer Windows (NSIS 3.11 o più recente)
sudo apt install nsis mingw-w64 default-jre-headless
rustup target add x86_64-pc-windows-gnu
```

## 2. Prendere il codice
```sh
git clone https://github.com/andrea1999-wq/plancia-selfhost.git
cd plancia-selfhost
npm ci
npm run strumenti -- linux windows firma    # strumenti esterni, controllati con l'impronta
npm test
```

## 3. Il server degli aggiornamenti (facoltativo)
Serve un GitLab ospitato da te, raggiungibile in **HTTPS**. gitlab.com non va: Plancia non segue i rinvii, e gitlab.com li usa per i file da scaricare. Va bene anche se il server risponde solo in casa o con la VPN.

1. Crea un progetto solo per gli installer, per esempio `plancia/download`, con un README, così ha un ramo predefinito. **Mai metterci il codice o una chiave.**
2. Le copie installate lo leggono senza accesso: metti il progetto **Pubblico** e lascia *Release* e *Registro dei pacchetti* aperti a tutti. Chi raggiunge il server può scaricare gli installer.
3. In quel progetto crea un token (*Impostazioni → Token di accesso*) con ruolo **Maintainer** e ambito `api`. Salvalo, da solo, in `firma/gitlab-download.txt`:
   ```sh
   mkdir -p -m 700 firma
   nano firma/gitlab-download.txt && chmod 600 firma/gitlab-download.txt
   ```
4. Compila `casa/server.json`. In `api` la barra nel percorso del progetto si scrive `%2F`:
   ```json
   {
     "privato": false,
     "api": "https://gitlab.example.com/api/v4/projects/plancia%2Fdownload",
     "pagina": "https://gitlab.example.com/plancia/download",
     "chiave": ""
   }
   ```
   Lascia vuota `chiave`: la scrive il passo 4. Con `"privato": true` la pubblicazione si ferma se il tuo repository del codice su GitHub non è privato (serve `gh`).
5. Il certificato è fatto in casa? Mettilo (PEM, solo il certificato, **non** la sua chiave) in `casa/server.pem`: Plancia accetterà quello e nessun altro. Se viene da un'autorità pubblica come Let's Encrypt, lascia il file vuoto.

> Il certificato in `casa/server.pem` finisce dentro il programma. Se cambia, le copie installate non si aggiornano più e vanno reinstallate a mano: fallo durare a lungo.

## 4. Le chiavi
```sh
npm run chiavi
```
Crea solo quello che manca e non sostituisce mai una chiave:

| File | A cosa serve | Se si perde |
|---|---|---|
| `firma/aggiornamenti.pem` | firma gli aggiornamenti | le copie installate non si aggiornano più |
| `firma/plancia-windows.p12`, `firma/password.txt` | firmano l'installer Windows | serve un certificato nuovo |
| `android/firma/` (creata dalla prima compilazione Android) | firma l'APK | l'app va disinstallata e reinstallata |

Scrive anche la chiave pubblica in `casa/server.json`. **Copia `firma/` e `android/firma/` in un posto sicuro, per esempio un gestore di password.** Git le ignora: non vanno mai salvate nel repository. Chi le ha può firmare programmi e aggiornamenti che i tuoi dispositivi accettano.

Con un certificato comprato scrivi in `firma/jsign.txt` le opzioni di [jsign](https://ebourg.github.io/jsign/), una per riga, e metti il certificato pubblico in `uscita/Plancia.cer`.

## 5. Compilare
```sh
npm run rust:pacchetti                        # Linux: AppImage e deb
npm run rust:pacchetti -- windows             # Windows, da Linux
npm run firma -- uscita/Plancia-Installa-*.exe
```
Android, facoltativo. La prima volta compila anche i motori VPN e ci mette un po':
```sh
sudo apt install perl pkg-config python3
npm run strumenti -- android
npm run android
```
Tutto finisce in `uscita/`. Prova i pacchetti prima di pubblicarli. Per non avere l'avviso di SmartScreen sui tuoi PC, importa `uscita/Plancia.cer` nelle autorità attendibili, solo sui PC che gestisci tu.

## 6. Pubblicare
`pubblica` vuole un repository pulito e già spinto: tieni la tua copia in un repository **privato** tuo.
```sh
git remote rename origin upstream
git remote add origin git@gitlab.example.com:tu/plancia.git
git add casa && git commit -m "Il mio server" && git push -u origin main

echo "Prima versione" > uscita/note.md
npm run pubblica -- uscita/note.md
```
Firma le schede degli aggiornamenti, carica i pacchetti, li riscarica per confrontarli e crea la release. Da quel momento le copie installate propongono l'aggiornamento. Rilanciato, aggiunge i pacchetti che mancavano. I file già usciti non cambiano mai.

Se il certificato è fatto in casa, Plancia e `pubblica` se la cavano da soli; per git serve `git config http.sslCAInfo "$PWD/casa/server.pem"`, oppure usa SSH.

## 7. Versioni nuove
```sh
git pull upstream main
npm ci && npm test
```
Poi i passi 5 e 6. L'app Android non si aggiorna da sola: installa il nuovo APK sopra il vecchio.

## Sicurezza in breve
- Chi entra nel tuo GitLab non può distribuire un aggiornamento falso: gli manca `firma/aggiornamenti.pem`, che non lascia mai il tuo PC.
- Il token può toccare solo il progetto degli installer. Dagli una scadenza.
- Archivi, password e profili VPN non passano mai dal server degli aggiornamenti.
