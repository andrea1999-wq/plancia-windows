# Ospitare Plancia da sé

[English](SELFHOSTING.md)

Gli installer si compilano su un PC Linux, si firmano con le proprie chiavi e, se si vogliono gli aggiornamenti automatici, si pubblicano in un proprio repository GitHub. Le copie installate leggono solo quello e accettano solo file firmati con la tua chiave.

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

## 3. Da dove si aggiorna (facoltativo)
Serve un repository GitHub **pubblico** con almeno un commit, per esempio `plancia-download`: le copie installate leggono le sue release senza accesso. Può anche contenere il codice, ma **mai una chiave**.

Scrivilo in `src/shared/canale.json`, e svuota `chiave`: la riempie il passo 4.
```json
{
  "pc": "https://github.com/tu/plancia-download",
  "android": "https://github.com/tu/plancia-download",
  "chiave": ""
}
```
Senza aggiornamenti lascia vuoti tutti e tre. Se non cambi niente, la tua copia si aggiorna alle versioni pubblicate qui.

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

Scrive anche la chiave pubblica in `src/shared/canale.json`. **Copia `firma/` e `android/firma/` in un posto sicuro, per esempio un gestore di password.** Git le ignora: non vanno mai salvate nel repository. Chi le ha può firmare programmi e aggiornamenti che i tuoi dispositivi accettano.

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
`pubblica` usa [gh](https://cli.github.com) già collegato (`gh auth login`), vuole il codice salvato in git e tutti i pacchetti della versione in `uscita/`: Windows, Linux e Android.
```sh
git add src/shared/canale.json && git commit -m "Il mio canale"

echo "Prima versione" > uscita/note.md
npm run pubblica -- uscita/note.md
```
Firma le schede degli aggiornamenti, carica i pacchetti in una bozza, li riscarica per confrontarli e apre la release. Da quel momento le copie installate propongono l'aggiornamento.

## 7. Versioni nuove
```sh
git pull upstream main
npm ci && npm test
```
Poi i passi 5 e 6. Sul telefono: Impostazioni → Cerca aggiornamenti; Android chiede conferma.

## Sicurezza in breve
- Chi entra nel tuo GitHub non può distribuire un aggiornamento falso: gli manca `firma/aggiornamenti.pem`, che non lascia mai il tuo PC.
- Archivi, password e profili VPN non passano mai dal server degli aggiornamenti.
