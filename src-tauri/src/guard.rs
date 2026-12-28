//! Il PC è bloccato? Serve per bloccare anche Plancia.
#[cfg(target_os = "linux")]
pub fn locked() -> bool {
    use std::sync::Mutex; use zbus::{Connection, Proxy, proxy::{Builder, CacheProperties}}; static P: Mutex<Option<Proxy<'static>>> = Mutex::new(None);
    // Si chiede ogni volta al sistema e, se il collegamento è caduto, la volta dopo se ne apre uno nuovo: un valore vecchio lascerebbe Plancia aperta a PC bloccato.
    let mut p = P.lock().unwrap(); let r = zbus::block_on(async {
        if p.is_none() { *p = Some(Builder::<Proxy>::new(&Connection::system().await?).destination("org.freedesktop.login1").path("/org/freedesktop/login1/session/auto").interface("org.freedesktop.login1.Session").cache_properties(CacheProperties::No).build().await?) }
        p.as_ref().unwrap().get_property::<bool>("LockedHint").await
    });
    r.unwrap_or_else(|_| { *p = None; false })
}
#[cfg(windows)]
pub fn locked() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::{WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx}; let (mut p, mut n) = (std::ptr::null_mut(), 0);
    // SAFETY: Windows alloca il blocco e ne dice la lunghezza; si legge solo se contiene l'intera struttura, poi si libera.
    unsafe { if WTSQuerySessionInformationW(std::ptr::null_mut(), WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut p, &mut n) == 0 || p.is_null() { return false } let r = n as usize >= size_of::<WTSINFOEXW>() && { let i = &*(p as *const WTSINFOEXW); i.Level == 1 && i.Data.WTSInfoExLevel1.SessionFlags == 0 }; WTSFreeMemory(p as _); r }
}
