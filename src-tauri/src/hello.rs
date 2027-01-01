//! Unlocking with Windows Hello: face, fingerprint or PIN in place of the master password.
//! The password is never saved. The file only holds the vault's key, closed with a signature Windows grants after
//! recognising the user: without it the file is of no use.
use crate::{
    app::test,
    places::Places,
    store::write_atomic,
    tr,
    vault::{self, Fail, Kdf, Unlocked},
};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::OnceLock};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
struct Saved {
    v: u32,
    kdf: Kdf,
    question: String,
    iv: String,
    data: String,
    /** Last time the password was typed. */
    at: i64,
}
/// Now and then the password is needed all the same: whoever never types it forgets it, and without it the vault can't
/// be opened on another device.
const EVERY: i64 = 30 * 86_400_000;
pub struct Hello {
    file: PathBuf,
    can: OnceLock<bool>,
}
/// How a request to Windows can end: `Lost` = the key is gone, for example after setting a new PIN.
#[derive(Debug)]
pub enum No {
    Cancelled,
    Lost,
    Other(String),
}
impl From<No> for Fail {
    fn from(n: No) -> Fail {
        Fail::Other(match n {
            No::Cancelled => tr!("Annullato"),
            No::Lost => tr!("Windows Hello è cambiato: entra con la password e riattivalo nelle Impostazioni"),
            No::Other(e) => tr!("Windows Hello non è riuscito ({0}): usa la password", e),
        })
    }
}

fn cipher(sign: &[u8]) -> Aes256Gcm {
    let mut h = Sha256::new();
    h.update(b"plancia-hello|1|");
    h.update(sign);
    Aes256Gcm::new(&h.finalize())
}
fn aad(k: &Kdf) -> String {
    serde_json::to_string(k).unwrap()
}
impl Hello {
    pub fn new(places: &Places) -> Self {
        Self { file: places.hello(), can: OnceLock::new() }
    }
    /// Asks Windows whether Hello is ready. It may take a moment: it is done only once, away from the window.
    pub fn look(&self) -> bool {
        *self.can.get_or_init(sys::is_supported)
    }
    fn saved(&self) -> Option<Saved> {
        serde_json::from_str::<Saved>(&std::fs::read_to_string(&self.file).ok()?).ok().filter(|s| s.v == 1)
    }
    /// "no" = this PC doesn't have it; "scaduto" = this time the password is needed.
    pub fn state(&self) -> &'static str {
        if self.can.get() != Some(&true) {
            return "no";
        }
        match self.saved() {
            None => "spento",
            Some(s) => {
                if (0..EVERY).contains(&(vault::now() - s.at)) {
                    "acceso"
                } else {
                    "scaduto"
                }
            }
        }
    }
    pub fn is_on(&self) -> bool {
        self.file.exists()
    }
    pub fn set(&self, u: &Unlocked) -> Result<(), Fail> {
        let (q, iv) = (vault::random::<32>()?, vault::random::<12>()?);
        let sign = Zeroizing::new(sys::sign(&q, true)?);
        let data = cipher(&sign)
            .encrypt(Nonce::from_slice(&iv), Payload { msg: u.raw(), aad: aad(&u.kdf).as_bytes() })
            .map_err(|_| Fail::Other(tr!("Cifratura non riuscita: non ho scritto niente")))?;
        write_atomic(
            &self.file,
            &serde_json::to_string(&Saved {
                v: 1,
                kdf: u.kdf.clone(),
                question: B64.encode(q),
                iv: B64.encode(iv),
                data: B64.encode(data),
                at: vault::now(),
            })
            .unwrap(),
        )
        .map_err(|e| Fail::Other(e.to_string()))
    }
    /// The key for a vault with these parameters. What is no longer needed is removed by itself.
    pub fn key(&self, kdf: &Kdf) -> Result<Unlocked, Fail> {
        let lost = || {
            self.turn_off();
            Fail::from(No::Lost)
        };
        if self.state() == "scaduto" {
            return Err(Fail::Other(tr!(
                "Questa volta serve la password: te la chiedo ogni 30 giorni, così non la dimentichi"
            )));
        }
        let s = self.saved().filter(|s| s.kdf == *kdf).ok_or_else(lost)?;
        let (q, iv, data) = (
            B64.decode(&s.question).unwrap_or_default(),
            B64.decode(&s.iv).unwrap_or_default(),
            B64.decode(&s.data).unwrap_or_default(),
        );
        if iv.len() != 12 {
            return Err(lost());
        }
        let sign =
            Zeroizing::new(sys::sign(&q, false).map_err(|e| if matches!(e, No::Lost) { lost() } else { e.into() })?);
        let raw = cipher(&sign)
            .decrypt(Nonce::from_slice(&iv), Payload { msg: &data, aad: aad(kdf).as_bytes() })
            .map(Zeroizing::new)
            .ok();
        let raw = raw.as_ref().and_then(|r| <&[u8; 32]>::try_from(&r[..]).ok()).ok_or_else(lost)?;
        Ok(Unlocked::from_raw(raw, kdf.clone()))
    }
    /// The password has just been typed: the 30 days start again.
    pub fn typed(&self) {
        if let Some(mut s) = self.saved() {
            s.at = vault::now();
            let _ = write_atomic(&self.file, &serde_json::to_string(&s).unwrap());
        }
    }
    pub fn turn_off(&self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

#[cfg(windows)]
mod sys {
    use super::No;
    use windows::{
        Security::{
            Credentials::{KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus},
            Cryptography::CryptographicBuffer,
        },
        core::HSTRING,
    };
    pub fn is_supported() -> bool {
        super::test("PLANCIA_HELLO").is_some()
            || KeyCredentialManager::IsSupportedAsync().and_then(|o| o.get()).unwrap_or(false)
    }
    fn end(s: KeyCredentialStatus) -> Result<(), No> {
        match s {
            KeyCredentialStatus::Success => Ok(()),
            KeyCredentialStatus::UserCanceled | KeyCredentialStatus::UserPrefersPassword => Err(No::Cancelled),
            KeyCredentialStatus::NotFound => Err(No::Lost),
            s => Err(No::Other(s.0.to_string())),
        }
    }
    /// The same question always gives the same signature (RSA with PKCS#1 v1.5): that is why it can close and reopen
    /// the key.
    pub fn sign(q: &[u8], new: bool) -> Result<Vec<u8>, No> {
        if let Some(f) = super::test("PLANCIA_HELLO") {
            return super::fake(&f, q);
        }
        let e = |e: windows::core::Error| No::Other(format!("{:#010x}", e.code().0));
        let name = HSTRING::from("Plancia");
        let _front = Front::start();
        let mut r = KeyCredentialManager::OpenAsync(&name).and_then(|o| o.get()).map_err(e)?;
        if new && r.Status().map_err(e)? != KeyCredentialStatus::Success {
            r = KeyCredentialManager::RequestCreateAsync(&name, KeyCredentialCreationOption::ReplaceExisting)
                .and_then(|o| o.get())
                .map_err(e)?
        }
        end(r.Status().map_err(e)?)?;
        let s = r
            .Credential()
            .and_then(|c| c.RequestSignAsync(&CryptographicBuffer::CreateFromByteArray(q)?))
            .and_then(|o| o.get())
            .map_err(e)?;
        end(s.Status().map_err(e)?)?;
        let mut out = windows::core::Array::<u8>::new();
        CryptographicBuffer::CopyToByteArray(&s.Result().map_err(e)?, &mut out).map_err(e)?;
        if out.is_empty() {
            return Err(No::Other("0".into()));
        }
        Ok(out.to_vec())
    }
    /// Windows' request may open behind Plancia: while it is in progress it is brought to the front, once.
    struct Front(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Front {
        fn start() -> Self {
            use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
            let over = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stop = over.clone();
            let class: Vec<u16> = "Credential Dialog Xaml Host\0".encode_utf16().collect();
            std::thread::spawn(move || {
                for _ in 0..50 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    // SAFETY: the class name ends with a zero and lives until the end of the thread; a window already
                    // closed only makes the call fail.
                    unsafe {
                        let w = FindWindowW(class.as_ptr(), std::ptr::null());
                        if !w.is_null() {
                            SetForegroundWindow(w);
                            return;
                        }
                    }
                }
            });
            Self(over)
        }
    }
    impl Drop for Front {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst)
        }
    }
}
#[cfg(not(windows))]
mod sys {
    use super::No;
    pub fn is_supported() -> bool {
        super::test("PLANCIA_HELLO").is_some()
    }
    pub fn sign(q: &[u8], _: bool) -> Result<Vec<u8>, No> {
        super::test("PLANCIA_HELLO").map_or(Err(No::Lost), |f| super::fake(&f, q))
    }
}
/// Only in the tests: a file in place of Windows says how it ends. A different line counts as a key made again.
fn fake(f: &str, q: &[u8]) -> Result<Vec<u8>, No> {
    match std::fs::read_to_string(f).unwrap_or_default().trim() {
        "annulla" => Err(No::Cancelled),
        "persa" => Err(No::Lost),
        "" => Err(No::Other("7".into())),
        k => Ok(Sha256::digest([k.as_bytes(), q].concat()).to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use serde_json::json;
    #[test]
    fn unlock_without_password() {
        let d = std::env::temp_dir().join(format!("plancia-rs-hello-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let say = |t: &str| std::fs::write(d.join("windows"), t).unwrap();
        // SAFETY: no other test reads or writes this variable.
        unsafe { std::env::set_var("PLANCIA_HELLO", d.join("windows")) }
        say("uno");
        let (h, a) = (Hello::new(&Places::new(d.clone())), Store::new(&d).unwrap());
        assert_eq!(h.state(), "no");
        assert!(h.look());
        assert_eq!(h.state(), "spento");
        a.create("cavallo blu tranquillo").unwrap();
        a.put(vec![json!({ "id": "1", "type": "session" })]).unwrap();
        let open = || a.unlock_with(|k| h.key(k));
        let shared = d.join("k");
        std::fs::create_dir(&shared).unwrap();
        let f = shared.join("archivio.plancia");
        a.set_sync_file(&f.to_string_lossy());
        a.sync();
        h.set(&a.key().unwrap()).unwrap();
        let text = std::fs::read_to_string(&h.file).unwrap();
        assert!(!text.contains("cavallo") && !text.contains(&B64.encode(a.key().unwrap().raw())));
        a.lock();
        assert!(a.key().is_none());
        say("annulla");
        assert!(open().is_err() && h.is_on() && a.status() == "bloccato");
        say("uno");
        open().unwrap();
        assert_eq!(a.items("session").len(), 1);
        a.put(vec![json!({ "id": "2", "type": "session" })]).unwrap();
        a.sync();
        assert_eq!(a.sync_state()["state"], "ok");
        // A file on kDrive with the same vault but another salt: without typing the password it can't be read, and this is said.
        let other = Store::new(&{
            let o = d.join("altro");
            std::fs::create_dir(&o).unwrap();
            o
        })
        .unwrap();
        other.create("cavallo blu tranquillo").unwrap();
        other.put(a.items("session")).unwrap();
        let mine = std::fs::read(&f).unwrap();
        std::fs::copy(&other.file, &f).unwrap();
        a.sync();
        assert_eq!(a.sync_state()["state"], "errore");
        a.lock();
        a.unlock("cavallo blu tranquillo").unwrap();
        a.sync();
        assert_eq!(a.sync_state()["state"], "ok");
        std::fs::write(&f, mine).unwrap();
        // The password can be changed from here too, by typing the earlier one; afterwards the old unlock is no longer
        // valid.
        a.lock();
        open().unwrap();
        a.set_sync_file("");
        assert_eq!(a.change_password("sbagliata sbagliata", "tavolo verde rumoroso"), Err(Fail::Password));
        a.change_password("cavallo blu tranquillo", "tavolo verde rumoroso").unwrap();
        a.lock();
        assert!(open().is_err() && !h.is_on());
        a.unlock("tavolo verde rumoroso").unwrap();
        // New PIN, damaged file, thirty days.
        h.set(&a.key().unwrap()).unwrap();
        a.lock();
        say("due");
        assert!(open().is_err() && !h.is_on());
        a.unlock("tavolo verde rumoroso").unwrap();
        h.set(&a.key().unwrap()).unwrap();
        say("persa");
        a.lock();
        assert!(open().is_err() && !h.is_on());
        say("due");
        a.unlock("tavolo verde rumoroso").unwrap();
        h.set(&a.key().unwrap()).unwrap();
        let mut s = h.saved().unwrap();
        s.at -= EVERY;
        std::fs::write(&h.file, serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(h.state(), "scaduto");
        a.lock();
        assert!(open().is_err() && h.is_on());
        a.unlock("tavolo verde rumoroso").unwrap();
        h.typed();
        assert_eq!(h.state(), "acceso");
        a.lock();
        open().unwrap();
        std::fs::remove_dir_all(d).unwrap()
    }
}
