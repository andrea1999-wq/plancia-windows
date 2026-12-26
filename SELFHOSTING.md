# Self-hosting Plancia

[Italiano](SELFHOSTING.it.md)

You build the installers on a Linux PC, sign them with your own keys and, if you want automatic updates, publish them in your own GitHub repository. Installed copies read only that one, and only accept files signed with your key.

Only want to use it, without updates? Do steps 1, 2, 4 and 5.

## 1. What you need
A 64-bit Linux PC (Debian or Ubuntu) with about 15 GB free, Node.js 22 or newer and [Rust](https://rustup.rs).

```sh
sudo apt install build-essential curl file unzip binutils xz-utils libssl-dev libwebkit2gtk-4.1-dev libxdo-dev librsvg2-dev
# only for the Windows installer (NSIS 3.11 or newer)
sudo apt install nsis mingw-w64 default-jre-headless
rustup target add x86_64-pc-windows-gnu
```

## 2. Get the code
```sh
git clone https://github.com/andrea1999-wq/plancia-selfhost.git
cd plancia-selfhost
npm ci
npm run strumenti -- linux windows firma    # external tools, checked by hash
npm test
```

## 3. Where it updates from (optional)
You need a **public** GitHub repository with at least one commit, for example `plancia-download`: installed copies read its releases without signing in. It may also hold the code, but **never a key**.

Write it in `src/shared/canale.json` and empty `chiave`: step 4 fills it in.
```json
{
  "pc": "https://github.com/you/plancia-download",
  "android": "https://github.com/you/plancia-download",
  "chiave": ""
}
```
For no updates, leave all three empty. If you change nothing, your copy updates to the versions published here.

## 4. Your keys
```sh
npm run chiavi
```
This creates only what is missing and never replaces a key:

| File | Purpose | If you lose it |
|---|---|---|
| `firma/aggiornamenti.pem` | signs updates | installed copies stop updating |
| `firma/plancia-windows.p12`, `firma/password.txt` | sign the Windows installer | you need a new certificate |
| `android/firma/` (created by the first Android build) | signs the APK | the app must be uninstalled and reinstalled |

It also writes your public key to `src/shared/canale.json`. **Copy `firma/` and `android/firma/` somewhere safe, such as a password manager.** Git ignores them: never commit them. Whoever has them can sign programs and updates your devices accept.

If you have a purchased certificate, write its [jsign](https://ebourg.github.io/jsign/) options in `firma/jsign.txt`, one per line, and put the public certificate in `uscita/Plancia.cer`.

## 5. Build
```sh
npm run rust:pacchetti                        # Linux: AppImage and deb
npm run rust:pacchetti -- windows             # Windows, from Linux
npm run firma -- uscita/Plancia-Installa-*.exe
```
Android, optional. The first run also compiles the VPN engines and takes a while:
```sh
sudo apt install perl pkg-config python3
npm run strumenti -- android
npm run android
```
Everything ends up in `uscita/`. Try the packages before publishing them. To avoid the SmartScreen warning on your own PCs, import `uscita/Plancia.cer` into the trusted authorities; do it only on PCs you manage.

## 6. Publish
`pubblica` uses [gh](https://cli.github.com), already signed in (`gh auth login`). It wants the code committed to git and every package of the version in `uscita/`: Windows, Linux and Android.
```sh
git add src/shared/canale.json && git commit -m "My channel"

echo "First version" > uscita/note.md
npm run pubblica -- uscita/note.md
```
It signs the update cards, uploads the packages to a draft, downloads them again to compare, then opens the release. From then on installed copies offer the update.

## 7. New versions
```sh
git pull upstream main
npm ci && npm test
```
Then steps 5 and 6. On the phone: Settings → Check for updates; Android asks you to confirm.

## Security in short
- Someone who breaks into your GitHub cannot push a fake update: they lack `firma/aggiornamenti.pem`, which never leaves your PC.
- Vaults, passwords and VPN profiles never pass through the update server.
