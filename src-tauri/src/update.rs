//! Versioni nuove dalle release di GitHub. Vale solo ciò che è firmato con la chiave di Plancia.
use crate::{app::{App, test}, ssh::s, tr, vault};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use reqwest::{Client, Response, redirect::Policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicBool, AtomicI64, Ordering::SeqCst}}, time::Duration};
use tokio::io::AsyncWriteExt;

/// Da dove si aggiorna questa copia. `pc`: pagina del progetto su GitHub, vuota = nessun aggiornamento. `chiave`: quella pubblica di chi firma le versioni.
static CANALE: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::from_str(include_str!("../../src/shared/channel.json")).expect("channel.json"));
#[derive(Clone, Copy, PartialEq, Debug)] enum Kind { Exe, AppImage, Deb }
impl Kind {
    /// Ogni tipo di installazione ha la sua scheda firmata: il nome del file impedisce di scambiarle.
    fn card(self) -> &'static str { match self { Kind::Exe => "aggiornamento.json", Kind::AppImage => "aggiornamento-appimage.json", Kind::Deb => "aggiornamento-deb.json" } }
    fn file(self, v: &str) -> String { match self { Kind::Exe => format!("Plancia-Installa-{v}.exe"), Kind::AppImage => format!("Plancia-{v}.AppImage"), Kind::Deb => format!("plancia_{v}_amd64.deb") } }
}
/// Come è installata questa copia. None = non sa aggiornarsi (cartella copiata a mano, sviluppo).
fn installed() -> Option<Kind> {
    if let Some(k) = setup("kind") { return Some(match &*k { "appimage" => Kind::AppImage, "deb" => Kind::Deb, _ => Kind::Exe }) } if cfg!(debug_assertions) { return None } if cfg!(windows) { return Some(Kind::Exe) } if std::env::var_os("APPIMAGE").is_some() { return Some(Kind::AppImage) }
    (std::env::current_exe().is_ok_and(|p| p.starts_with("/usr/bin")) && Path::new("/var/lib/dpkg/info/plancia.list").exists()).then_some(Kind::Deb)
}
/// Solo per le prove: un finto GitHub su questo PC.
fn setup(k: &str) -> Option<String> { serde_json::from_str::<Value>(&test("PLANCIA_UPDATE")?).ok()?[k].as_str().map(String::from) }
#[derive(Clone)] struct Found { version: String, file: String, size: u64, sha: String, notes: String, url: String, day: String }
pub struct Updater { state: Mutex<Value>, found: Mutex<Option<Found>>, busy: AtomicBool, last: AtomicI64 }
impl Default for Updater { fn default() -> Self { Self { state: Mutex::new(json!({ "state": "spento" })), found: Mutex::new(None), busy: false.into(), last: 0.into() } } }
fn number(v: &str) -> Option<[u32; 3]> { let mut p = v.split('.').map(|x| x.parse().ok()); let r = [p.next()??, p.next()??, p.next()??]; p.next().is_none().then_some(r) }
/// Una versione di prova ("0.5.0-prova.1") viene prima della 0.5.0.
fn newer(a: &str, b: &str) -> bool { let (n, pre) = b.split_once('-').map_or((b, false), |x| (x.0, true)); match (number(a), number(n)) { (Some(a), Some(b)) => a > b || a == b && pre, _ => false } }
/// Il testo firmato si controlla prima di interpretarlo.
fn manifest(raw: &str, key: &str, kind: Kind) -> Result<Found, String> {
    let f = || { let v: Value = serde_json::from_str(raw).ok()?; let (d, sig) = (v["dati"].as_str()?, B64.decode(v["firma"].as_str()?).ok()?); let k = B64.decode(key).ok()?; let k = k.strip_prefix(&[0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0][..])?;
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, k).verify(format!("plancia-aggiornamento-1\n{d}").as_bytes(), &sig).ok()?; let m: Value = serde_json::from_str(d).ok()?;
        let r = Found { version: s(&m, "versione").into(), file: s(&m, "file").into(), size: m["byte"].as_u64()?, sha: s(&m, "sha256").into(), notes: s(&m, "note").chars().take(4000).collect(), url: String::new(), day: s(&m, "del").chars().take(10).collect() };
        (number(&r.version).is_some() && r.file == kind.file(&r.version) && r.sha.len() == 64 && r.sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) && (1..400 << 20).contains(&r.size)).then_some(r) };
    f().ok_or_else(|| tr!("Aggiornamento rifiutato: la firma non è valida"))
}
/// Indirizzo delle release. Vuoto = questa copia non si aggiorna.
fn base() -> String { setup("base").unwrap_or_else(|| Some(s(&CANALE, "pc")).filter(|x| !x.is_empty()).map(|x| format!("{x}/releases")).unwrap_or_default()) }
/// GitHub tiene i file su altri indirizzi e ci manda con un rinvio: si segue solo se resta cifrato. Di chi risponde non ci si fida comunque: conta la firma.
async fn get(url: &str) -> Result<Response, String> {
    if !url.starts_with(&(base() + "/")) { return Err(tr!("Indirizzo inatteso da GitHub")) } let prova = setup("base").is_some();
    let go = Policy::custom(move |a| if a.previous().len() > 5 || a.url().scheme() != "https" && !prova { a.error("rinvio rifiutato") } else { a.follow() });
    let c = Client::builder().redirect(go).connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(60)).user_agent("Plancia").build().map_err(|e| e.to_string())?;
    let r = c.get(url).send().await.map_err(silent)?; match r.status().as_u16() { 200..=299 => Ok(r), 429 => Err(tr!("GitHub ha ricevuto troppe richieste da questa rete: riprova tra un'ora")), n => Err(tr!("GitHub ha risposto con errore {0}", n)) }
}
fn silent(_: reqwest::Error) -> String { tr!("GitHub non risponde: controlla la rete") }
/// Scheda dell'ultima versione e, se è più recente di `me`, il file da scaricare.
#[cfg(test)] async fn latest(kind: Kind, me: &str) -> Result<Option<Found>, String> { Ok(card(kind, me).await?.0) }
/// Anche il giorno in cui è uscita: chi rimandasse sempre una scheda vecchia per nascondere quelle nuove si vede da lì.
async fn card(kind: Kind, me: &str) -> Result<(Option<Found>, String), String> {
    let mut r = get(&format!("{}/latest/download/{}", base(), kind.card())).await?; let mut raw = Vec::new();
    while let Some(b) = r.chunk().await.map_err(silent)? { raw.extend_from_slice(&b); if raw.len() > 20000 { return Err(tr!("Aggiornamento rifiutato: la firma non è valida")) } }
    let mut m = manifest(&String::from_utf8_lossy(&raw), &setup("key").unwrap_or_else(|| s(&CANALE, "chiave").into()), kind)?;
    // `manifest` ha già controllato versione e nome del file: qui dentro non ci sono barre.
    m.url = format!("{}/download/v{}/{}", base(), m.version, m.file); let day = m.day.clone(); Ok((newer(&m.version, me).then_some(m), day))
}
impl Updater {
    pub fn state(&self) -> Value { self.state.lock().unwrap().clone() }
    fn set(&self, a: &'static App, v: Value) { *self.state.lock().unwrap() = v; a.push_soon() }
    async fn look(&self) -> Result<(Option<Found>, String), String> {
        if base().is_empty() { return Err(tr!("Questa copia non ha un server degli aggiornamenti")) }
        card(installed().unwrap_or(if cfg!(windows) { Kind::Exe } else { Kind::AppImage }), env!("CARGO_PKG_VERSION")).await
    }
    /// `auto`: al massimo una volta l'ora e senza mostrare errori.
    pub async fn check(&self, a: &'static App, auto: bool) {
        if auto && vault::now() - self.last.load(SeqCst) < 3_600_000 || self.busy.swap(true, SeqCst) { return } self.last.store(vault::now(), SeqCst); if !auto { self.set(a, json!({ "state": "cerca" })) }
        let r = self.look().await; *self.found.lock().unwrap() = r.as_ref().ok().and_then(|r| r.0.clone()); self.busy.store(false, SeqCst);
        self.set(a, match r { Ok((Some(f), _)) => ready(&f), Ok((None, day)) => json!({ "state": "aggiornata", "at": vault::now(), "day": day }), Err(_) if auto => json!({ "state": "spento" }), Err(e) => json!({ "state": "errore", "message": e }) })
    }
    /// Scarica e controlla. Restituisce il percorso solo se il file è identico a quello firmato.
    async fn download(&self, a: &'static App, f: &Found) -> Result<PathBuf, String> {
        let e = |e: std::io::Error| e.to_string(); let dir = a.dir.join("aggiornamenti"); let _ = std::fs::remove_dir_all(&dir); std::fs::create_dir_all(&dir).map_err(e)?; let to = dir.join(&f.file); let mut w = tokio::fs::File::create(&to).await.map_err(e)?; let (mut n, mut shown, mut h) = (0u64, 101, Sha256::new());
        let mut r = get(&f.url).await?; while let Some(b) = r.chunk().await.map_err(silent)? { n += b.len() as u64; if n > f.size { break } h.update(&b); w.write_all(&b).await.map_err(e)?; let p = n * 100 / f.size; if p != shown { shown = p; self.set(a, json!({ "state": "scarica", "version": f.version, "notes": f.notes, "percent": p })) } }
        w.sync_all().await.map_err(e)?; drop(w); let sha: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect(); if n != f.size || sha != f.sha { let _ = std::fs::remove_file(&to); return Err(tr!("Aggiornamento rifiutato: il file scaricato non è quello firmato")) }
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o700)).map_err(e)?; } Ok(to)
    }
    pub async fn install(&self, a: &'static App) -> Result<(), String> {
        let kind = installed().ok_or_else(|| tr!("Questa copia non si aggiorna da sola: scarica la versione nuova dalla pagina di Plancia"))?; let f = self.found.lock().unwrap().clone().ok_or_else(|| tr!("Nessun aggiornamento da installare"))?; if self.busy.swap(true, SeqCst) { return Err(tr!("Nessun aggiornamento da installare")) }
        let note = a.dir.join("aggiornamento-atteso"); let r = async { let file = self.download(a, &f).await?; keep(&a.dir)?; std::fs::write(&note, &f.version).map_err(|e| e.to_string())?;
            // L'installer di Windows chiude Plancia da sé: le VPN vanno spente prima.
            if kind == Kind::Exe { a.vpns.stop_all(); a.vpns.quiet().await } apply(kind, file, &f.sha).await }.await; self.busy.store(false, SeqCst);
        if let Err(e) = &r { let _ = std::fs::remove_file(&note); let mut v = ready(&f); v["message"] = json!(e); self.set(a, v) } r
    }
}
/// Copia dell'archivio da cui tornare indietro, riletta e confrontata. Senza copia non si installa niente.
fn keep(dir: &Path) -> Result<(), String> {
    let (from, to, tmp) = (dir.join("archivio.plancia"), dir.join("archivio.prima-dell-aggiornamento.plancia"), dir.join("archivio.prima-dell-aggiornamento.tmp")); if !from.exists() { return Ok(()) }
    let r = || -> std::io::Result<()> { let now = std::fs::read(&from)?; { use std::io::Write; let mut f = crate::store::open_private(&tmp, false)?; f.write_all(&now)?; f.sync_all()?; } if std::fs::read(&tmp)? != now { return Err(std::io::Error::other(tr!("la copia è diversa dall'originale"))) } std::fs::rename(&tmp, &to) };
    r().map_err(|e| { let _ = std::fs::remove_file(&tmp); tr!("Aggiornamento fermato: non riesco a fare la copia dell'archivio ({0})", e) })
}
fn ready(f: &Found) -> Value { json!({ "state": "disponibile", "version": f.version, "notes": f.notes }) }
/// Eseguito da root: copia il pacchetto dove l'utente non arriva, ricontrolla l'impronta e installa quella copia. Fra il controllo e l'installazione nessuno può scambiarlo.
const DEB: &str = "set -e; umask 077; d=$(mktemp -d /var/tmp/plancia.XXXXXXXX); trap 'rm -rf \"$d\"' EXIT; cat -- \"$1\" > \"$d/plancia.deb\"; echo \"$2  $d/plancia.deb\" | sha256sum -c --status; umask 022; dpkg -i \"$d/plancia.deb\"";
/// Windows: installer in silenzio, che poi riapre Plancia. Linux: si sostituisce il file, o si installa il pacchetto con la password di amministratore.
async fn apply(kind: Kind, file: PathBuf, sha: &str) -> Result<(), String> {
    match kind {
        Kind::Exe => { std::process::Command::new(file).args(["/S", "/R", "/UPDATE"]).spawn().map_err(|e| e.to_string())?; }
        Kind::AppImage => { let at = PathBuf::from(std::env::var_os("APPIMAGE").unwrap_or_default()); let next = PathBuf::from(format!("{}.nuovo", at.display())); if let Err(e) = std::fs::copy(&file, &next).and_then(|_| std::fs::rename(&next, &at)) { let _ = std::fs::remove_file(&next); let _ = e; return Err(tr!("Non posso sostituire {0}: controlla i permessi della cartella", at.display())) } again(&at) }
        Kind::Deb => { let c = tokio::process::Command::new("pkexec").args(["/bin/sh", "-c", DEB, "plancia"]).arg(&file).arg(sha).status().await.map_err(|e| e.to_string())?.code().unwrap_or(1); if c == 126 { return Err(tr!("Annullato")) } if c != 0 { return Err(tr!("Installazione non riuscita (codice {0})", c)) } again(Path::new("/usr/bin/plancia")) }
    } Ok(())
}
/// Riapre Plancia dopo che questa copia si è chiusa: spegnere una VPN può richiedere qualche secondo.
fn again(p: &Path) { let _ = std::process::Command::new("/bin/sh").args(["-c", "n=0; while kill -0 \"$1\" 2>/dev/null && [ $n -lt 150 ]; do sleep 0.1; n=$((n+1)); done; sleep 1; exec \"$0\""]).arg(p).arg(std::process::id().to_string()).spawn(); }
/// Dopo il riavvio: esito, e via il file scaricato.
pub fn outcome(a: &'static App) {
    let f = a.dir.join("aggiornamento-atteso"); let v = std::fs::read_to_string(&f).ok(); let _ = std::fs::remove_file(f); let me = env!("CARGO_PKG_VERSION");
    tauri::async_runtime::spawn(async move { tokio::time::sleep(Duration::from_secs(4)).await; if let Some(v) = v { a.send("main", "notice", if v == me { json!({ "message": tr!("Plancia aggiornata alla {0}", v) }) } else { json!({ "message": tr!("Aggiornamento alla {0} non riuscito: sei ancora alla {1}", v, me), "bad": true }) }) } tokio::time::sleep(Duration::from_secs(56)).await; if !a.updater.busy.load(SeqCst) { let _ = std::fs::remove_dir_all(a.dir.join("aggiornamenti")); } });
}

#[cfg(test)]
mod tests { use super::*; use ring::signature::{Ed25519KeyPair, KeyPair};
    #[test] fn copia_prima_di_installare() {
        let d = std::env::temp_dir().join(format!("plancia-copia-{}", uuid::Uuid::new_v4())); std::fs::create_dir_all(&d).unwrap(); let to = d.join("archivio.prima-dell-aggiornamento.plancia"); assert!(keep(&d).is_ok() && !to.exists());
        std::fs::write(d.join("archivio.plancia"), "uno").unwrap(); keep(&d).unwrap(); assert_eq!(std::fs::read(&to).unwrap(), b"uno"); std::fs::remove_file(&to).unwrap(); std::fs::create_dir(&to).unwrap(); std::fs::write(to.join("x"), "").unwrap(); assert!(keep(&d).is_err()); std::fs::remove_dir_all(d).unwrap()
    }
    #[test] fn versioni_e_firma() {
        assert!(newer("0.5.0", "0.5.0-prova.1") && newer("0.10.0", "0.9.9") && !newer("0.4.0", "0.4.0") && !newer("x", "0.1.0") && !newer("0.4.9", "0.5.0-prova.1"));
        let k = Ed25519KeyPair::from_seed_unchecked(&[5; 32]).unwrap(); let mut der = vec![0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0]; der.extend(k.public_key().as_ref()); let key = B64.encode(der);
        let card = |file: &str| { let d = json!({ "versione": "0.6.0", "file": file, "byte": 9, "sha256": "a".repeat(64), "note": "x" }).to_string(); json!({ "dati": d, "firma": B64.encode(k.sign(format!("plancia-aggiornamento-1\n{d}").as_bytes())) }).to_string() }; let ok = card("Plancia-Installa-0.6.0.exe");
        assert_eq!(manifest(&ok, &key, Kind::Exe).unwrap().version, "0.6.0"); assert!(manifest(&ok, &key, Kind::Deb).is_err() && manifest(&ok, s(&CANALE, "chiave"), Kind::Exe).is_err() && manifest(&ok.replace("0.6.0", "0.7.0"), &key, Kind::Exe).is_err() && manifest(&card("../x.exe"), &key, Kind::Exe).is_err());
    }
    /// Contro la release vera, dopo averla pubblicata: cargo test -- --ignored canale_vero
    #[tokio::test] #[ignore] async fn canale_vero() {
        let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
        for k in [Kind::Exe, Kind::AppImage, Kind::Deb] {
            let f = latest(k, "0.0.1").await.unwrap().expect("nessuna versione"); let b = get(&f.url).await.unwrap().bytes().await.unwrap(); let h: String = Sha256::digest(&b).iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!((b.len() as u64, h), (f.size, f.sha.clone())); println!("{} {} byte: ok", f.file, f.size); assert!(latest(k, &f.version).await.unwrap().is_none());
        }
    }
}
