//! Log for finding faults: it stays on this PC, without passwords, keys or the terminals' content.
use crate::{app::App, places::Places, ssh::s, store};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const FULL: u64 = 1 << 20;
static FILE: OnceLock<Mutex<PathBuf>> = OnceLock::new();
fn old(f: &Path) -> PathBuf {
    f.with_file_name("log-prima.txt")
}
/// To be called at the start, before everything else.
pub fn start(places: &Places) {
    let _ = FILE.set(Mutex::new(places.log()));
    note(
        "avvio",
        &format!("Plancia {} su {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH),
    );
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        note("guasto", &p.to_string());
        before(p)
    }));
}
/// One line: no recognisable secrets, no line breaks, limited length.
fn line(area: &str, text: &str) -> String {
    let t: String = text.trim().chars().take(2000).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let t = crate::risk::redact(&t);
    // Tokens an OpenVPN server can send in place of the password.
    let t = ["auth-token", "SESS_ID", "CRV1:", "SCRV1:"]
        .iter()
        .filter_map(|k| t.find(k))
        .min()
        .map_or(t.clone(), |i| format!("{}[tolto]", &t[..i]));
    format!("{} {area}: {t}\n", jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.3f"))
}
pub fn note(area: &str, text: &str) {
    let Some(f) = FILE.get() else { return };
    let l = line(area, text);
    let f = f.lock().unwrap_or_else(|e| e.into_inner());
    if fs::metadata(&*f).is_ok_and(|m| m.len() > FULL) {
        let _ = fs::rename(&*f, old(&f));
    }
    if let Ok(mut w) = store::open_private(&f, true) {
        let _ = w.write_all(l.as_bytes());
    }
}
/// Everything needed to understand a problem, in a single text.
pub fn collect(app: &App) -> String {
    let set = app.settings();
    let mut t = format!(
        "Plancia {} · {} {} · {}\nLingua {} · aggiornamenti: {}\nIl file contiene nomi e indirizzi dei server, non password né chiavi.\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        system(),
        s(&set, "lang"),
        s(&app.updater.state(), "state")
    );
    t += &format!(
        "Programma OpenVPN: {}\n",
        crate::vpn::program().map_or("assente".into(), |p| p.display().to_string())
    );
    if app.store.status() == "aperto" {
        for v in app.store.items("vpn") {
            t += &format!("VPN {} ({}): {}\n", s(&v, "name"), s(&v, "kind"), app.vpns.state(s(&v, "id")))
        }
    }
    let routes = if cfg!(windows) { run("route", &["print", "-4"]) } else { run("ip", &["route"]) };
    t += &format!("\n--- rotte adesso ---\n{}\n", routes.trim());
    let f = FILE.get().map(|f| f.lock().unwrap_or_else(|e| e.into_inner()).clone()).unwrap_or_default();
    t += "\n--- registro ---\n";
    for f in [old(&f), f] {
        t += &String::from_utf8_lossy(&fs::read(f).unwrap_or_default())
    }
    t
}
fn run(p: &str, a: &[&str]) -> String {
    let mut c = std::process::Command::new(p);
    c.args(a).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}
fn system() -> String {
    if cfg!(windows) {
        run("cmd", &["/c", "ver"]).trim().into()
    } else {
        fs::read_to_string("/etc/os-release")
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))
            .unwrap_or("Linux")
            .trim_matches('"')
            .into()
    }
}
/// Suggested name for the file.
pub fn name() -> String {
    format!("plancia-log-{}.txt", store::day(crate::vault::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_secrets() {
        let l = line("vpn", "PUSH_REPLY,route 10.0.0.0,auth-token,abcDEF123\nseconda");
        assert!(l.contains("route 10.0.0.0") && !l.contains("abcDEF123") && l.matches('\n').count() == 1, "{l}");
        assert!(!line("x", "mysql --password=Segreta99 -h srv").contains("Segreta99"));
        assert!(line("x", &"a".repeat(9000)).len() < 2100);
    }
}
