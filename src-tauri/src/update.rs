//! New versions from GitHub's releases. Only what is signed with Plancia's key counts.
use crate::{
    app::{App, test},
    places::Places,
    ssh::s,
    tr, vault, vaults,
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use reqwest::{Client, Response, redirect::Policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::io::AsyncWriteExt;

/// Where this copy updates from. `pc`: the project's page on GitHub, empty = no updates. `chiave`: the public key of
/// whoever signs the versions.
static CHANNEL: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../src/shared/channel.json")).expect("channel.json")
});
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Exe,
    AppImage,
    Deb,
}
impl Kind {
    /// Each kind of installation has its own signed card: the file name keeps them from being swapped.
    fn card(self) -> &'static str {
        match self {
            Kind::Exe => "aggiornamento.json",
            Kind::AppImage => "aggiornamento-appimage.json",
            Kind::Deb => "aggiornamento-deb.json",
        }
    }
    fn file(self, v: &str) -> String {
        match self {
            Kind::Exe => format!("Plancia-Installa-{v}.exe"),
            Kind::AppImage => format!("Plancia-{v}.AppImage"),
            Kind::Deb => format!("plancia_{v}_amd64.deb"),
        }
    }
}
/// How this copy is installed. None = it can't update itself (folder copied by hand, development).
fn installed() -> Option<Kind> {
    if let Some(k) = setup("kind") {
        return Some(match &*k {
            "appimage" => Kind::AppImage,
            "deb" => Kind::Deb,
            _ => Kind::Exe,
        });
    }
    if cfg!(debug_assertions) {
        return None;
    }
    if cfg!(windows) {
        return Some(Kind::Exe);
    }
    if std::env::var_os("APPIMAGE").is_some() {
        return Some(Kind::AppImage);
    }
    (std::env::current_exe().is_ok_and(|p| p.starts_with("/usr/bin"))
        && Path::new("/var/lib/dpkg/info/plancia.list").exists())
    .then_some(Kind::Deb)
}
/// Only for the tests: a fake GitHub on this PC.
fn setup(k: &str) -> Option<String> {
    serde_json::from_str::<Value>(&test("PLANCIA_UPDATE")?).ok()?[k].as_str().map(String::from)
}
#[derive(Clone)]
struct Found {
    version: String,
    file: String,
    size: u64,
    sha: String,
    notes: String,
    url: String,
    day: String,
}
pub struct Updater {
    state: Mutex<Value>,
    found: Mutex<Option<Found>>,
    busy: AtomicBool,
    /** From the download on: until it is over no other vault is opened, the program is about to be replaced. */
    installing: AtomicBool,
    last: AtomicI64,
}
impl Default for Updater {
    fn default() -> Self {
        Self {
            state: Mutex::new(json!({ "state": "spento" })),
            found: Mutex::new(None),
            busy: false.into(),
            installing: false.into(),
            last: 0.into(),
        }
    }
}
fn number(v: &str) -> Option<[u32; 3]> {
    let mut p = v.split('.').map(|x| x.parse().ok());
    let r = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(r)
}
/// A test version ("0.5.0-prova.1") comes before 0.5.0.
fn newer(a: &str, b: &str) -> bool {
    let (n, pre) = b.split_once('-').map_or((b, false), |x| (x.0, true));
    match (number(a), number(n)) {
        (Some(a), Some(b)) => a > b || a == b && pre,
        _ => false,
    }
}
/// The signed text is checked before being interpreted.
fn manifest(raw: &str, key: &str, kind: Kind) -> Result<Found, String> {
    let f = || {
        let v: Value = serde_json::from_str(raw).ok()?;
        let (d, sig) = (v["dati"].as_str()?, B64.decode(v["firma"].as_str()?).ok()?);
        let k = B64.decode(key).ok()?;
        let k = k.strip_prefix(&[0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0][..])?;
        aws_lc_rs::signature::UnparsedPublicKey::new(&aws_lc_rs::signature::ED25519, k)
            .verify(format!("plancia-aggiornamento-1\n{d}").as_bytes(), &sig)
            .ok()?;
        let m: Value = serde_json::from_str(d).ok()?;
        let r = Found {
            version: s(&m, "versione").into(),
            file: s(&m, "file").into(),
            size: m["byte"].as_u64()?,
            sha: s(&m, "sha256").into(),
            notes: s(&m, "note").chars().take(4000).collect(),
            url: String::new(),
            day: s(&m, "del").chars().take(10).collect(),
        };
        (number(&r.version).is_some()
            && r.file == kind.file(&r.version)
            && r.sha.len() == 64
            && r.sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            && (1..400 << 20).contains(&r.size))
        .then_some(r)
    };
    f().ok_or_else(|| tr!("Aggiornamento rifiutato: la firma non è valida"))
}
/// Address of the releases. Empty = this copy doesn't update.
fn base() -> String {
    setup("base").unwrap_or_else(|| {
        Some(s(&CHANNEL, "pc")).filter(|x| !x.is_empty()).map(|x| format!("{x}/releases")).unwrap_or_default()
    })
}
/// GitHub keeps the files at other addresses and sends us there with a redirect: it is followed only if it stays
/// encrypted. Whoever answers isn't trusted anyway: the signature is what counts.
async fn get(url: &str) -> Result<Response, String> {
    if !url.starts_with(&(base() + "/")) {
        return Err(tr!("Indirizzo inatteso da GitHub"));
    }
    let prova = setup("base").is_some();
    let go = Policy::custom(move |a| {
        if a.previous().len() > 5 || a.url().scheme() != "https" && !prova {
            a.error("rinvio rifiutato")
        } else {
            a.follow()
        }
    });
    let c = Client::builder()
        .redirect(go)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60))
        .user_agent("Plancia")
        .build()
        .map_err(|e| e.to_string())?;
    let r = c.get(url).send().await.map_err(silent)?;
    match r.status().as_u16() {
        200..=299 => Ok(r),
        429 => Err(tr!("GitHub ha ricevuto troppe richieste da questa rete: riprova tra un'ora")),
        n => Err(tr!("GitHub ha risposto con errore {0}", n)),
    }
}
fn silent(_: reqwest::Error) -> String {
    tr!("GitHub non risponde: controlla la rete")
}
/// The latest version's card and, if it is newer than `me`, the file to download.
#[cfg(test)]
async fn latest(kind: Kind, me: &str) -> Result<Option<Found>, String> {
    Ok(card(kind, me).await?.0)
}
/// The day it came out too: if someone keeps serving an old card to hide the new ones, it shows from there.
async fn card(kind: Kind, me: &str) -> Result<(Option<Found>, String), String> {
    let mut r = get(&format!("{}/latest/download/{}", base(), kind.card())).await?;
    let mut raw = Vec::new();
    while let Some(b) = r.chunk().await.map_err(silent)? {
        raw.extend_from_slice(&b);
        if raw.len() > 20000 {
            return Err(tr!("Aggiornamento rifiutato: la firma non è valida"));
        }
    }
    let mut m =
        manifest(&String::from_utf8_lossy(&raw), &setup("key").unwrap_or_else(|| s(&CHANNEL, "chiave").into()), kind)?;
    // `manifest` has already checked the version and the file name: there are no slashes in here.
    m.url = format!("{}/download/v{}/{}", base(), m.version, m.file);
    let day = m.day.clone();
    Ok((newer(&m.version, me).then_some(m), day))
}
impl Updater {
    pub fn installing(&self) -> bool {
        self.installing.load(SeqCst)
    }
    pub fn state(&self) -> Value {
        self.state.lock().unwrap().clone()
    }
    fn set(&self, a: &'static App, v: Value) {
        *self.state.lock().unwrap() = v;
        a.push_soon()
    }
    async fn look(&self) -> Result<(Option<Found>, String), String> {
        if base().is_empty() {
            return Err(tr!("Questa copia non ha un server degli aggiornamenti"));
        }
        card(installed().unwrap_or(if cfg!(windows) { Kind::Exe } else { Kind::AppImage }), env!("CARGO_PKG_VERSION"))
            .await
    }
    /// `auto`: once an hour at most and without showing errors.
    pub async fn check(&self, a: &'static App, auto: bool) {
        if auto && vault::now() - self.last.load(SeqCst) < 3_600_000 || self.busy.swap(true, SeqCst) {
            return;
        }
        self.last.store(vault::now(), SeqCst);
        if !auto {
            self.set(a, json!({ "state": "cerca" }))
        }
        let r = self.look().await;
        *self.found.lock().unwrap() = r.as_ref().ok().and_then(|r| r.0.clone());
        self.busy.store(false, SeqCst);
        self.set(
            a,
            match r {
                Ok((Some(f), _)) => ready(&f),
                Ok((None, day)) => json!({ "state": "aggiornata", "at": vault::now(), "day": day }),
                Err(_) if auto => json!({ "state": "spento" }),
                Err(e) => json!({ "state": "errore", "message": e }),
            },
        )
    }
    /// Downloads and checks. Returns the path only if the file is identical to the signed one.
    async fn download(&self, a: &'static App, f: &Found) -> Result<PathBuf, String> {
        let e = |e: std::io::Error| e.to_string();
        let dir = a.places.updates();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(e)?;
        let to = dir.join(&f.file);
        let mut w = tokio::fs::File::create(&to).await.map_err(e)?;
        let (mut n, mut shown, mut h) = (0u64, 101, Sha256::new());
        let mut r = get(&f.url).await?;
        while let Some(b) = r.chunk().await.map_err(silent)? {
            n += b.len() as u64;
            if n > f.size {
                break;
            }
            h.update(&b);
            w.write_all(&b).await.map_err(e)?;
            let p = n * 100 / f.size;
            if p != shown {
                shown = p;
                self.set(a, json!({ "state": "scarica", "version": f.version, "notes": f.notes, "percent": p }))
            }
        }
        w.sync_all().await.map_err(e)?;
        drop(w);
        let sha: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if n != f.size || sha != f.sha {
            let _ = std::fs::remove_file(&to);
            return Err(tr!("Aggiornamento rifiutato: il file scaricato non è quello firmato"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o700)).map_err(e)?;
        }
        Ok(to)
    }
    pub async fn install(&self, a: &'static App) -> Result<(), String> {
        let kind = installed().ok_or_else(|| {
            tr!("Questa copia non si aggiorna da sola: scarica la versione nuova dalla pagina di Plancia")
        })?;
        let f = self.found.lock().unwrap().clone().ok_or_else(|| tr!("Nessun aggiornamento da installare"))?;
        alone(a)?;
        if self.busy.swap(true, SeqCst) {
            return Err(tr!("Nessun aggiornamento da installare"));
        }
        self.installing.store(true, SeqCst);
        let note = a.places.expected_update();
        let r = async {
            let file = self.download(a, &f).await?;
            // One may have been opened during the download.
            alone(a)?;
            for p in vaults::all(&a.places) {
                keep(&p)?
            }
            // The new version opens this vault again.
            vaults::last(a);
            std::fs::write(&note, &f.version).map_err(|e| e.to_string())?;
            // The Windows installer closes Plancia by itself: the VPNs must be turned off first.
            if kind == Kind::Exe {
                a.vpns.stop_all();
                a.vpns.wait_all_closed().await
            }
            apply(kind, file, &f.sha, a.places.id()).await
        }
        .await;
        self.busy.store(false, SeqCst);
        if let Err(e) = &r {
            self.installing.store(false, SeqCst);
            let _ = std::fs::remove_file(&note);
            let mut v = ready(&f);
            v["message"] = json!(e);
            self.set(a, v)
        }
        r
    }
}
/// The program is replaced for every vault, and the Windows installer closes them all: the others are closed by the user,
/// who knows what is running in them.
fn alone(a: &App) -> Result<(), String> {
    match &vaults::also_open(a)[..] {
        [] => Ok(()),
        l => Err(tr!("Prima chiudi gli altri archivi aperti: {0}", l.join(", "))),
    }
}
/// A copy of the vault to go back to, read again and compared. Without the copy nothing is installed.
fn keep(places: &Places) -> Result<(), String> {
    let (from, to, tmp) = (places.vault_file(), places.before_update(), places.before_update_tmp());
    if !from.exists() {
        return Ok(());
    }
    let r = || -> std::io::Result<()> {
        let now = std::fs::read(&from)?;
        {
            use std::io::Write;
            let mut f = crate::store::open_private(&tmp, false)?;
            f.write_all(&now)?;
            f.sync_all()?;
        }
        if std::fs::read(&tmp)? != now {
            return Err(std::io::Error::other(tr!("la copia è diversa dall'originale")));
        }
        std::fs::rename(&tmp, &to)
    };
    r().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        tr!("Aggiornamento fermato: non riesco a fare la copia dell'archivio ({0})", e)
    })
}
fn ready(f: &Found) -> Value {
    json!({ "state": "disponibile", "version": f.version, "notes": f.notes })
}
/// Run by root: copies the package where the user can't get to, checks the fingerprint again and installs that copy.
/// Nobody can swap it between the check and the installation.
const DEB: &str = "set -e; umask 077; d=$(mktemp -d /var/tmp/plancia.XXXXXXXX); trap 'rm -rf \"$d\"' EXIT; cat -- \"$1\" > \"$d/plancia.deb\"; echo \"$2  $d/plancia.deb\" | sha256sum -c --status; umask 022; dpkg -i \"$d/plancia.deb\"";
/// Windows: silent installer, which then reopens Plancia. Linux: the file is replaced, or the package is installed with
/// the administrator's password.
async fn apply(kind: Kind, file: PathBuf, sha: &str, vault: &str) -> Result<(), String> {
    match kind {
        Kind::Exe => {
            std::process::Command::new(file).args(["/S", "/R", "/UPDATE"]).spawn().map_err(|e| e.to_string())?;
        }
        Kind::AppImage => {
            let at = PathBuf::from(std::env::var_os("APPIMAGE").unwrap_or_default());
            let next = PathBuf::from(format!("{}.nuovo", at.display()));
            if let Err(e) = std::fs::copy(&file, &next).and_then(|_| std::fs::rename(&next, &at)) {
                let _ = std::fs::remove_file(&next);
                let _ = e;
                return Err(tr!("Non posso sostituire {0}: controlla i permessi della cartella", at.display()));
            }
            again(&at, vault)
        }
        Kind::Deb => {
            let c = tokio::process::Command::new("pkexec")
                .args(["/bin/sh", "-c", DEB, "plancia"])
                .arg(&file)
                .arg(sha)
                .status()
                .await
                .map_err(|e| e.to_string())?
                .code()
                .unwrap_or(1);
            if c == 126 {
                return Err(tr!("Annullato"));
            }
            if c != 0 {
                return Err(tr!("Installazione non riuscita (codice {0})", c));
            }
            again(Path::new("/usr/bin/plancia"), vault)
        }
    }
    Ok(())
}
/// Reopens Plancia on the same vault after this copy has closed: turning off a VPN may take a few seconds.
fn again(p: &Path, vault: &str) {
    let _ = std::process::Command::new("/bin/sh")
        .args(["-c", "n=0; while kill -0 \"$1\" 2>/dev/null && [ $n -lt 150 ]; do sleep 0.1; n=$((n+1)); done; sleep 1; exec \"$0\" \"$2\" \"$3\""])
        .arg(p)
        .arg(std::process::id().to_string())
        .args([vaults::ARG, vaults::outside(vault)])
        .spawn();
}
/// After the restart: the outcome, and the downloaded file is removed.
pub fn outcome(a: &'static App) {
    let f = a.places.expected_update();
    let v = std::fs::read_to_string(&f).ok();
    let _ = std::fs::remove_file(f);
    let me = env!("CARGO_PKG_VERSION");
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        if let Some(v) = v {
            a.send(
                "main",
                "notice",
                if v == me {
                    json!({ "message": tr!("Plancia aggiornata alla {0}", v) })
                } else {
                    json!({
                        "message": tr!("Aggiornamento alla {0} non riuscito: sei ancora alla {1}", v, me),
                        "bad": true,
                    })
                },
            )
        }
        tokio::time::sleep(Duration::from_secs(56)).await;
        if !a.updater.busy.load(SeqCst) {
            let _ = std::fs::remove_dir_all(a.places.updates());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
    #[test]
    fn copy_before_installing() {
        let d = std::env::temp_dir().join(format!("plancia-copia-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let p = Places::new(d.clone());
        let to = p.before_update();
        assert!(keep(&p).is_ok() && !to.exists());
        std::fs::write(p.vault_file(), "uno").unwrap();
        keep(&p).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"uno");
        std::fs::remove_file(&to).unwrap();
        std::fs::create_dir(&to).unwrap();
        std::fs::write(to.join("x"), "").unwrap();
        assert!(keep(&p).is_err());
        std::fs::remove_dir_all(d).unwrap()
    }
    #[test]
    fn versions_and_signature() {
        assert!(
            newer("0.5.0", "0.5.0-prova.1")
                && newer("0.10.0", "0.9.9")
                && !newer("0.4.0", "0.4.0")
                && !newer("x", "0.1.0")
                && !newer("0.4.9", "0.5.0-prova.1")
        );
        let k = Ed25519KeyPair::from_seed_unchecked(&[5; 32]).unwrap();
        let mut der = vec![0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0];
        der.extend(k.public_key().as_ref());
        let key = B64.encode(der);
        let card = |file: &str| {
            let d = json!({ "versione": "0.6.0", "file": file, "byte": 9, "sha256": "a".repeat(64), "note": "x" })
                .to_string();
            json!({ "dati": d, "firma": B64.encode(k.sign(format!("plancia-aggiornamento-1\n{d}").as_bytes())) })
                .to_string()
        };
        let ok = card("Plancia-Installa-0.6.0.exe");
        assert_eq!(manifest(&ok, &key, Kind::Exe).unwrap().version, "0.6.0");
        assert!(
            manifest(&ok, &key, Kind::Deb).is_err()
                && manifest(&ok, s(&CHANNEL, "chiave"), Kind::Exe).is_err()
                && manifest(&ok.replace("0.6.0", "0.7.0"), &key, Kind::Exe).is_err()
                && manifest(&card("../x.exe"), &key, Kind::Exe).is_err()
        );
    }
    /// Against the real release, after publishing it: cargo test -- --ignored canale_vero
    #[tokio::test]
    #[ignore]
    async fn real_channel() {
        let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
        for k in [Kind::Exe, Kind::AppImage, Kind::Deb] {
            let f = latest(k, "0.0.1").await.unwrap().expect("nessuna versione");
            let b = get(&f.url).await.unwrap().bytes().await.unwrap();
            let h: String = Sha256::digest(&b).iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!((b.len() as u64, h), (f.size, f.sha.clone()));
            println!("{} {} byte: ok", f.file, f.size);
            assert!(latest(k, &f.version).await.unwrap().is_none());
        }
    }
}
