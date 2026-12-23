//! Il PC è bloccato? Serve per bloccare anche Plancia.
#[cfg(target_os = "linux")]
pub fn locked() -> bool {
    use std::sync::OnceLock; use zbus::blocking::{Connection, Proxy}; static P: OnceLock<Option<Proxy<'static>>> = OnceLock::new();
    P.get_or_init(|| Proxy::new(&Connection::system().ok()?, "org.freedesktop.login1", "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session").ok()).as_ref().is_some_and(|p| p.get_property::<bool>("LockedHint").unwrap_or(false))
}
#[cfg(windows)]
pub fn locked() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::{WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx}; let (mut p, mut n) = (std::ptr::null_mut(), 0);
    // SAFETY: Windows alloca il blocco e ne dice la lunghezza; si legge solo se contiene l'intera struttura, poi si libera.
    unsafe { if WTSQuerySessionInformationW(std::ptr::null_mut(), WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut p, &mut n) == 0 || p.is_null() { return false } let r = n as usize >= size_of::<WTSINFOEXW>() && { let i = &*(p as *const WTSINFOEXW); i.Level == 1 && i.Data.WTSInfoExLevel1.SessionFlags == 0 }; WTSFreeMemory(p as _); r }
}
