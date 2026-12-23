# Self-hosting Plancia

[Italiano](SELFHOSTING.it.md)

You build the installers on a Linux PC, sign them with your own keys and, if you want automatic updates, publish them on your own GitLab. Installed copies ask only that server, and only accept files signed with your key.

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

## 3. Your update server (optional)
You need a GitLab you host yourself, reachable over **HTTPS**. gitlab.com does not work: Plancia follows no redirects, and gitlab.com uses them for downloads. It is fine if the server answers only at home or over VPN.

1. Create a project just for the installers, for example `plancia/download`, with a README so that it has a default branch. **Never put the code or any key in it.**
2. Installed copies read it without logging in, so set the project to **Public** and leave *Releases* and *Package registry* open to everyone. Anyone who can reach the server can download the installers.
3. In that project create an access token (*Settings → Access tokens*) with role **Maintainer** and scope `api`. Save it, alone, in `firma/gitlab-download.txt`:
   ```sh
   mkdir -p -m 700 firma
   nano firma/gitlab-download.txt && chmod 600 firma/gitlab-download.txt
   ```
4. Fill in `casa/server.json`. In `api` the slash in the project path is written `%2F`:
   ```json
   {
     "privato": false,
     "api": "https://gitlab.example.com/api/v4/projects/plancia%2Fdownload",
     "pagina": "https://gitlab.example.com/plancia/download",
     "chiave": ""
   }
   ```
   Leave `chiave` empty, step 4 fills it in. With `"privato": true` publishing stops unless your code repository on GitHub is private (needs `gh`).
5. Self-signed certificate? Put it (PEM, the certificate only, **not** its key) in `casa/server.pem`: Plancia will then trust that one and no other. If the certificate comes from a public authority such as Let's Encrypt, leave the file empty.

> A certificate in `casa/server.pem` is built into the program. If it changes, installed copies stop updating and must be reinstalled by hand, so give it a long life.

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

It also writes your public key to `casa/server.json`. **Copy `firma/` and `android/firma/` somewhere safe, such as a password manager.** Git ignores them: never commit them. Whoever has them can sign programs and updates your devices accept.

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
`pubblica` wants a clean, pushed repository, so keep your copy in a **private** repository of your own:
```sh
git remote rename origin upstream
git remote add origin git@gitlab.example.com:you/plancia.git
git add casa && git commit -m "My server" && git push -u origin main

echo "First version" > uscita/note.md
npm run pubblica -- uscita/note.md
```
It signs the update cards, uploads the packages, downloads them again to compare them and creates the release. From then on installed copies offer the update. Run it again to add packages that were missing. Files already published never change.

If your certificate is self-signed, Plancia and `pubblica` handle it by themselves; git needs `git config http.sslCAInfo "$PWD/casa/server.pem"`, or use SSH.

## 7. New versions
```sh
git pull upstream main
npm ci && npm test
```
Then steps 5 and 6. The Android app does not update itself: install the new APK over the old one.

## Security in short
- Someone who breaks into your GitLab cannot push a fake update: they lack `firma/aggiornamenti.pem`, which never leaves your PC.
- The token can only touch the download project. Give it an expiry date.
- Vaults, passwords and VPN profiles never pass through the update server.
