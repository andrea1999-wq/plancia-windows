//! Sblocco con Windows Hello: viso, impronta o PIN al posto della password principale.
//! La password non si salva mai. Nel file c'è solo la chiave dell'archivio, chiusa con una firma che Windows concede dopo il riconoscimento: senza quella il file non serve a niente.
use crate::{app::test, store::write_atomic, tr, vault::{self, Fail, Kdf, Unlocked}};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::{Aead, Payload}};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::{Path, PathBuf}, sync::OnceLock};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)] struct Saved { v: u32, kdf: Kdf, question: String, iv: String, data: String, /** Ultima volta che è stata scritta la password. */ at: i64 }
/// Ogni tanto la password serve lo stesso: chi non la scrive mai la dimentica, e senza non si apre l'archivio su un altro dispositivo.
const EVERY: i64 = 30 * 86_400_000;
pub struct Hello { file: PathBuf, can: OnceLock<bool> }
/// Come può finire una richiesta a Windows: `Lost` = la chiave non c'è più, per esempio dopo aver rifatto il PIN.
#[derive(Debug)] pub enum No { Cancelled, Lost, Other(String) }
impl From<No> for Fail { fn from(n: No) -> Fail { Fail::Other(match n { No::Cancelled => tr!("Annullato"), No::Lost => tr!("Windows Hello è cambiato: entra con la password e riattivalo nelle Impostazioni"), No::Other(e) => tr!("Windows Hello non è riuscito ({0}): usa la password", e) }) } }

fn cipher(sign: &[u8]) -> Aes256Gcm { let mut h = Sha256::new(); h.update(b"plancia-hello|1|"); h.update(sign); Aes256Gcm::new(&h.finalize()) }
fn aad(k: &Kdf) -> String { serde_json::to_string(k).unwrap() }
impl Hello {
    pub fn new(dir: &Path) -> Self { Self { file: dir.join("sblocco-hello.json"), can: OnceLock::new() } }
    /// Chiede a Windows se Hello è pronto. Può metterci un attimo: si fa una volta sola, fuori dalla finestra.
    pub fn look(&self) -> bool { *self.can.get_or_init(sys::can) }
    fn saved(&self) -> Option<Saved> { serde_json::from_str::<Saved>(&std::fs::read_to_string(&self.file).ok()?).ok().filter(|s| s.v == 1) }
    /// "no" = questo PC non ce l'ha; "scaduto" = questa volta serve la password.
    pub fn state(&self) -> &'static str { if self.can.get() != Some(&true) { return "no" } match self.saved() { None => "spento", Some(s) => if (0..EVERY).contains(&(vault::now() - s.at)) { "acceso" } else { "scaduto" } } }
    pub fn on(&self) -> bool { self.file.exists() }
    pub fn set(&self, u: &Unlocked) -> Result<(), Fail> {
        let (q, iv) = (vault::random::<32>()?, vault::random::<12>()?); let sign = Zeroizing::new(sys::sign(&q, true)?);
        let data = cipher(&sign).encrypt(Nonce::from_slice(&iv), Payload { msg: u.raw(), aad: aad(&u.kdf).as_bytes() }).map_err(|_| Fail::Other(tr!("Cifratura non riuscita: non ho scritto niente")))?;
        write_atomic(&self.file, &serde_json::to_string(&Saved { v: 1, kdf: u.kdf.clone(), question: B64.encode(q), iv: B64.encode(iv), data: B64.encode(data), at: vault::now() }).unwrap()).map_err(|e| Fail::Other(e.to_string()))
    }
    /// La chiave per un archivio con questi parametri. Quello che non serve più si toglie da solo.
    pub fn key(&self, kdf: &Kdf) -> Result<Unlocked, Fail> {
        let lost = || { self.off(); Fail::from(No::Lost) }; if self.state() == "scaduto" { return Err(Fail::Other(tr!("Questa volta serve la password: te la chiedo ogni 30 giorni, così non la dimentichi"))) } let s = self.saved().filter(|s| s.kdf == *kdf).ok_or_else(lost)?;
        let (q, iv, data) = (B64.decode(&s.question).unwrap_or_default(), B64.decode(&s.iv).unwrap_or_default(), B64.decode(&s.data).unwrap_or_default()); if iv.len() != 12 { return Err(lost()) }
        let sign = Zeroizing::new(sys::sign(&q, false).map_err(|e| if matches!(e, No::Lost) { lost() } else { e.into() })?);
        let raw = cipher(&sign).decrypt(Nonce::from_slice(&iv), Payload { msg: &data, aad: aad(kdf).as_bytes() }).map(Zeroizing::new).ok(); let raw = raw.as_ref().and_then(|r| <&[u8; 32]>::try_from(&r[..]).ok()).ok_or_else(lost)?; Ok(Unlocked::from_raw(raw, kdf.clone()))
    }
    /// La password è appena stata scritta: i 30 giorni ripartono.
    pub fn typed(&self) { if let Some(mut s) = self.saved() { s.at = vault::now(); let _ = write_atomic(&self.file, &serde_json::to_string(&s).unwrap()); } }
    pub fn off(&self) { let _ = std::fs::remove_file(&self.file); }
}

#[cfg(windows)]
mod sys {
    use super::No; use windows::{Security::{Credentials::{KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus}, Cryptography::CryptographicBuffer}, core::HSTRING};
    pub fn can() -> bool { super::test("PLANCIA_HELLO").is_some() || KeyCredentialManager::IsSupportedAsync().and_then(|o| o.get()).unwrap_or(false) }
    fn end(s: KeyCredentialStatus) -> Result<(), No> { match s { KeyCredentialStatus::Success => Ok(()), KeyCredentialStatus::UserCanceled | KeyCredentialStatus::UserPrefersPassword => Err(No::Cancelled), KeyCredentialStatus::NotFound => Err(No::Lost), s => Err(No::Other(s.0.to_string())) } }
    /// La stessa domanda dà sempre la stessa firma (RSA con PKCS#1 v1.5): per questo può chiudere e riaprire la chiave.
    pub fn sign(q: &[u8], new: bool) -> Result<Vec<u8>, No> {
        if let Some(f) = super::test("PLANCIA_HELLO") { return super::fake(&f, q) } let e = |e: windows::core::Error| No::Other(format!("{:#010x}", e.code().0)); let name = HSTRING::from("Plancia"); let _front = Front::start();
        let mut r = KeyCredentialManager::OpenAsync(&name).and_then(|o| o.get()).map_err(e)?; if new && r.Status().map_err(e)? != KeyCredentialStatus::Success { r = KeyCredentialManager::RequestCreateAsync(&name, KeyCredentialCreationOption::ReplaceExisting).and_then(|o| o.get()).map_err(e)? } end(r.Status().map_err(e)?)?;
        let s = r.Credential().and_then(|c| c.RequestSignAsync(&CryptographicBuffer::CreateFromByteArray(q)?)).and_then(|o| o.get()).map_err(e)?; end(s.Status().map_err(e)?)?;
        let mut out = windows::core::Array::<u8>::new(); CryptographicBuffer::CopyToByteArray(&s.Result().map_err(e)?, &mut out).map_err(e)?; if out.is_empty() { return Err(No::Other("0".into())) } Ok(out.to_vec())
    }
    /// La richiesta di Windows può aprirsi dietro a Plancia: finché è in corso la si porta davanti, una volta.
    struct Front(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Front {
        fn start() -> Self {
            use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow}; let over = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)); let stop = over.clone(); let class: Vec<u16> = "Credential Dialog Xaml Host\0".encode_utf16().collect();
            std::thread::spawn(move || for _ in 0..50 {
                std::thread::sleep(std::time::Duration::from_millis(100)); if stop.load(std::sync::atomic::Ordering::SeqCst) { return }
                // SAFETY: il nome della classe è terminato da zero e vive fino alla fine del thread; una finestra già chiusa fa solo fallire la chiamata.
                unsafe { let w = FindWindowW(class.as_ptr(), std::ptr::null()); if !w.is_null() { SetForegroundWindow(w); return } }
            }); Self(over)
        }
    }
    impl Drop for Front { fn drop(&mut self) { self.0.store(true, std::sync::atomic::Ordering::SeqCst) } }
}
#[cfg(not(windows))]
mod sys { use super::No; pub fn can() -> bool { super::test("PLANCIA_HELLO").is_some() } pub fn sign(q: &[u8], _: bool) -> Result<Vec<u8>, No> { super::test("PLANCIA_HELLO").map_or(Err(No::Lost), |f| super::fake(&f, q)) } }
/// Solo nelle prove: un file al posto di Windows dice come va a finire. Una riga diversa vale come una chiave rifatta.
fn fake(f: &str, q: &[u8]) -> Result<Vec<u8>, No> { match std::fs::read_to_string(f).unwrap_or_default().trim() { "annulla" => Err(No::Cancelled), "persa" => Err(No::Lost), "" => Err(No::Other("7".into())), k => Ok(Sha256::digest([k.as_bytes(), q].concat()).to_vec()) } }

#[cfg(test)]
mod tests { use super::*; use crate::store::Store; use serde_json::json;
    #[test] fn sblocco_senza_password() {
        let d = std::env::temp_dir().join(format!("plancia-rs-hello-{}", uuid::Uuid::new_v4())); std::fs::create_dir_all(&d).unwrap(); let say = |t: &str| std::fs::write(d.join("windows"), t).unwrap();
        // SAFETY: nessun'altra prova legge o scrive questa variabile.
        unsafe { std::env::set_var("PLANCIA_HELLO", d.join("windows")) } say("uno"); let (h, a) = (Hello::new(&d), Store::new(&d).unwrap()); assert_eq!(h.state(), "no"); assert!(h.look()); assert_eq!(h.state(), "spento");
        a.create("cavallo blu tranquillo").unwrap(); a.put(vec![json!({ "id": "1", "type": "session" })]).unwrap(); let open = || a.unlock_with(|k| h.key(k)); let shared = d.join("k"); std::fs::create_dir(&shared).unwrap(); let f = shared.join("archivio.plancia"); a.set_sync_file(&f.to_string_lossy()); a.sync();
        h.set(&a.key().unwrap()).unwrap(); let text = std::fs::read_to_string(&h.file).unwrap(); assert!(!text.contains("cavallo") && !text.contains(&B64.encode(a.key().unwrap().raw())));
        a.lock(); assert!(a.key().is_none()); say("annulla"); assert!(open().is_err() && h.on() && a.status() == "bloccato"); say("uno"); open().unwrap(); assert_eq!(a.items("session").len(), 1); a.put(vec![json!({ "id": "2", "type": "session" })]).unwrap(); a.sync(); assert_eq!(a.sync_state()["state"], "ok");
        // Un file su kDrive nato con un altro "sale": senza la password scritta non si può leggere, e lo si dice.
        let other = Store::new(&{ let o = d.join("altro"); std::fs::create_dir(&o).unwrap(); o }).unwrap(); other.create("cavallo blu tranquillo").unwrap(); let mine = std::fs::read(&f).unwrap(); std::fs::copy(&other.file, &f).unwrap(); a.sync(); assert_eq!(a.sync_state()["state"], "errore"); a.lock(); a.unlock("cavallo blu tranquillo").unwrap(); a.sync(); assert_eq!(a.sync_state()["state"], "ok"); std::fs::write(&f, mine).unwrap();
        // La password si cambia anche da qui, scrivendo quella di prima; dopo, lo sblocco vecchio non vale più.
        a.lock(); open().unwrap(); a.set_sync_file(""); assert_eq!(a.change_password("sbagliata sbagliata", "tavolo verde rumoroso"), Err(Fail::Password)); a.change_password("cavallo blu tranquillo", "tavolo verde rumoroso").unwrap(); a.lock(); assert!(open().is_err() && !h.on()); a.unlock("tavolo verde rumoroso").unwrap();
        // PIN rifatto, file rovinato, trenta giorni.
        h.set(&a.key().unwrap()).unwrap(); a.lock(); say("due"); assert!(open().is_err() && !h.on()); a.unlock("tavolo verde rumoroso").unwrap(); h.set(&a.key().unwrap()).unwrap(); say("persa"); a.lock(); assert!(open().is_err() && !h.on()); say("due"); a.unlock("tavolo verde rumoroso").unwrap(); h.set(&a.key().unwrap()).unwrap();
        let mut s = h.saved().unwrap(); s.at -= EVERY; std::fs::write(&h.file, serde_json::to_string(&s).unwrap()).unwrap(); assert_eq!(h.state(), "scaduto"); a.lock(); assert!(open().is_err() && h.on()); a.unlock("tavolo verde rumoroso").unwrap(); h.typed(); assert_eq!(h.state(), "acceso"); a.lock(); open().unwrap();
        std::fs::remove_dir_all(d).unwrap()
    }
}
