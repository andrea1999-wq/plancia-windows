//! OpenVPN: the program of the system, guided through its management port. It holds for the whole PC.

use super::{Alive, Over, Route, Temp, cancelled, free_port, kill, note, write_temp};
use crate::{
    app::{App, Q, test},
    ssh::s,
    tr, trace, vault, vpnconf,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::Value;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::watch,
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_util::sync::CancellationToken;

// ---------- OpenVPN ----------
pub fn program() -> Option<PathBuf> {
    if cfg!(windows) {
        let f = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into()))
            .join("OpenVPN")
            .join("bin")
            .join("openvpn.exe");
        f.is_file().then_some(f)
    } else {
        ["/usr/sbin/openvpn", "/usr/bin/openvpn", "/usr/local/sbin/openvpn"]
            .iter()
            .map(PathBuf::from)
            .find(|f| f.is_file())
    }
}
struct Running {
    ended: watch::Receiver<Option<String>>,
    pid: Option<u32>,
    _files: Option<Temp>,
}
/// Answer expected from the command in progress: (command, can be repeated, deadline).
type Turn = Option<(String, bool, Instant)>;
struct Mgmt {
    k: TcpStream,
    buf: Vec<u8>,
    line: VecDeque<String>,
    turn: Turn,
    proc: Running,
    over: String,
    _mark: Option<Temp>,
    stop: CancellationToken,
    _alive: Alive,
}
fn quote(t: &str) -> Result<String, String> {
    if t.contains(['\r', '\n']) {
        return Err(tr!("Password con caratteri non validi"));
    }
    Ok(format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")))
}

pub async fn openvpn(
    app: &'static App,
    win: &str,
    v: &Value,
    stop: &CancellationToken,
    over: Over,
) -> Result<Route, String> {
    if program().is_none() && test("PLANCIA_OPENVPN").is_none() {
        return Err(tr!("manca il programma OpenVPN: installalo dalla finestra VPN"));
    }
    // The profile is cleaned at every start, not only when it is added: it may have come from a shared vault, and on
    // Linux OpenVPN runs as root.
    let clean = vpnconf::clean_ovpn(s(v, "config"), |n| {
        Err(tr!("Il profilo usa un file di un'altra cartella: {0}. Copialo accanto al profilo", n))
    })?;
    // On Linux it is OpenVPN that calls Plancia, on a port that is already its own: nobody can take it first, and if
    // Plancia stops OpenVPN closes. On Windows OpenVPN's service wants the opposite.
    let door =
        if cfg!(windows) { None } else { Some(TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?) };
    let port = match &door {
        Some(l) => l.local_addr().map_err(|e| e.to_string())?.port(),
        None => free_port().await?,
    };
    let (secret, conf) = (vault::hex::<24>()?, write_temp(app, &clean.config)?);
    let mut args: Vec<String> = [
        "--config",
        &conf.0.to_string_lossy(),
        "--script-security",
        "1",
        "--auth-retry",
        "interact",
        "--management",
        "127.0.0.1",
        &port.to_string(),
        "stdin",
        "--management-query-passwords",
        "--management-hold",
        "--management-signal",
        "--verb",
        "3",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    if door.is_some() {
        args.push("--management-client".into())
    }
    if v["split"] == true {
        args.extend(["--pull-filter", "ignore", "redirect-gateway"].map(String::from))
    }
    let direct = test("PLANCIA_OPENVPN");
    let quick = cfg!(windows) || direct.is_some();
    let mut proc = launch(app, &conf.0, args, &format!("{secret}\n"), direct).await?;
    let mut k = None;
    let alive = Alive::new(app, true);
    for _ in 0..if quick { 100 } else { 1800 } {
        if stop.is_cancelled() {
            if let Some(p) = proc.pid {
                kill(p)
            }
            return Err(cancelled());
        }
        match &door {
            Some(l) => {
                if let Ok(Ok((c, _))) = timeout(Duration::from_millis(50), l.accept()).await {
                    if is_our_openvpn(&c, &proc) {
                        k = Some(c);
                        break;
                    }
                    trace::note("openvpn", "collegamento di un altro programma: rifiutato")
                }
            }
            None => {
                if let Ok(c) = TcpStream::connect(("127.0.0.1", port)).await {
                    k = Some(c);
                    break;
                }
            }
        }
        if let Some(m) = proc.ended.borrow().clone() {
            return Err(if m.is_empty() { tr!("OpenVPN rifiuta il profilo") } else { m });
        }
        sleep(Duration::from_millis(100)).await
    }
    let Some(k) = k else {
        if let Some(p) = proc.pid {
            kill(p)
        }
        return Err(tr!("OpenVPN non risponde"));
    };
    drop(conf);
    proc._files = None;
    let mut m = Mgmt {
        k,
        buf: vec![],
        line: VecDeque::new(),
        turn: None,
        proc,
        over: String::new(),
        _mark: None,
        stop: stop.clone(),
        _alive: alive,
    };
    let r = tokio::select! { r = m.drive(app, win, v, &secret, false) => r, () = stop.cancelled() => Err(cancelled()) };
    if let Err(e) = r {
        tokio::spawn(async move { m.end().await });
        return Err(e);
    }
    let (w, v) = (win.to_string(), v.clone());
    tokio::spawn(async move {
        let r = m.drive(app, &w, &v, &secret, true).await.err().unwrap_or_default();
        m.end().await;
        over.send_replace(Some(if r == cancelled() { String::new() } else { r }))
    });
    Ok(Route::System(Instant::now()))
}
impl Mgmt {
    /// One command at a time, waiting for the answer: on Windows two lines in a row sometimes reach OpenVPN as the
    /// first one repeated. Without an answer it is repeated once.
    async fn write(&mut self, c: String, again: bool) {
        let _ = self.k.write_all(format!("{c}\n").as_bytes()).await;
        self.turn = Some((c, again, Instant::now() + Duration::from_millis(1500)))
    }
    async fn next(&mut self) {
        if self.turn.is_none()
            && let Some(c) = self.line.pop_front()
        {
            self.write(c, true).await
        }
    }
    /// The release is already queued or waiting for an answer. A second one would do harm: when it receives a command
    /// OpenVPN throws away the messages not sent yet, and on Windows the password question got lost.
    fn is_releasing(&self) -> bool {
        self.line.iter().chain(self.turn.iter().map(|t| &t.0)).any(|c| c == "hold release")
    }
    async fn say(&mut self, c: &str) {
        self.line.push_back(c.into());
        self.next().await
    }
    async fn reply(&mut self, l: &str) {
        let Some((c, ..)) = &self.turn else { return };
        let what = ["username", "password"].into_iter().find(|w| c.starts_with(&format!("{w} ")));
        if l.starts_with("SUCCESS:") && what.is_some_and(|w| !l.contains(&format!("{w} entered"))) {
            return;
        }
        self.turn = None;
        self.next().await
    }
    async fn end(&mut self) {
        let _ = self.k.write_all(b"signal SIGTERM\n").await;
        let mut b = [0; 1024];
        let closed = timeout(Duration::from_secs(3), async { while self.k.read(&mut b).await.unwrap_or(0) > 0 {} })
            .await
            .is_ok();
        if !closed && let Some(p) = self.proc.pid {
            kill(p)
        }
    }
    /// Follows OpenVPN until it is connected (`up` = false) or until the end (`up` = true).
    async fn drive(&mut self, app: &'static App, win: &str, v: &Value, secret: &str, up: bool) -> Result<(), String> {
        let patience = Duration::from_secs(45);
        let mut slow = Instant::now() + patience;
        let mut challenge: Option<(String, String, String)> = None;
        let alone = || tr!("si è chiusa da sola");
        let denied = || tr!("utente o password errati");
        loop {
            let far = Instant::now() + Duration::from_secs(86400);
            let due = self.turn.as_ref().map_or(far, |t| t.2);
            let mut chunk = [0; 4096];
            let n = tokio::select! {
                n = self.k.read(&mut chunk) => n.unwrap_or(0),
                () = sleep_until(due) => {
                    let (c, again, _) = self.turn.take().unwrap();
                    if again {
                        self.write(c, false).await
                    } else {
                        self.next().await
                    }
                    continue
                }
                () = sleep_until(if up { far } else { slow }) => return Err(tr!("il server OpenVPN non risponde")),
                () = self.stop.cancelled() => return Err(cancelled())
            };
            if n == 0 {
                let said = timeout(Duration::from_secs(1), self.proc.ended.wait_for(Option::is_some))
                    .await
                    .ok()
                    .and_then(|r| r.ok().and_then(|x| x.clone()))
                    .unwrap_or_default();
                return Err([std::mem::take(&mut self.over), said]
                    .into_iter()
                    .find(|x| !x.is_empty())
                    .unwrap_or_else(alone));
            }
            self.buf.extend(&chunk[..n]);
            if self.buf.starts_with(b"ENTER PASSWORD:") {
                // Before saying anything: is the OpenVPN just started really at the other end?
                if !is_our_openvpn(&self.k, &self.proc) {
                    return Err(tr!(
                        "un altro programma di questo computer risponde al posto di OpenVPN: non ho mandato la password"
                    ));
                }
                self.buf.drain(..15);
                for c in [secret, "state on", "log on", "pid", "hold release"] {
                    self.say(c).await
                }
            }
            while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let l = String::from_utf8_lossy(&self.buf.drain(..=i).collect::<Vec<_>>()).trim().to_string();
                if l.starts_with("SUCCESS:") || l.starts_with("ERROR:") {
                    self.reply(&l).await
                }
                if let Some(p) = l.strip_prefix("SUCCESS: pid=") {
                    if let Ok(p) = p.trim().parse() {
                        self._mark = Some(note(app, p))
                    }
                } else if l.starts_with(">HOLD:") {
                    if !self.is_releasing() {
                        self.say("hold release").await
                    }
                } else if let Some(m) = l.strip_prefix(">LOG:") {
                    trace::note("openvpn", m.splitn(3, ',').nth(2).unwrap_or(""))
                } else if let Some(m) = l.strip_prefix(">FATAL:") {
                    return Err(m.chars().take(200).collect());
                } else if let Some(p) = l.strip_prefix(">PASSWORD:") {
                    trace::note(
                        "openvpn",
                        if p.starts_with("Need") { "chiede una password" } else { "password rifiutata" },
                    );
                    if p.starts_with("Verification Failed") {
                        match parse_challenge(p) {
                            Some(c) => {
                                challenge = Some(c);
                                continue;
                            }
                            None => {
                                return Err(if p.contains("Private Key") {
                                    tr!("password della chiave errata")
                                } else {
                                    denied()
                                });
                            }
                        }
                    }
                    // While the user is typing the time isn't counted.
                    if let Some(need) = Need::parse(p) {
                        for c in answer(app, win, v, need, challenge.take()).await? {
                            self.say(&c).await
                        }
                        slow = Instant::now() + patience
                    }
                } else if let Some(t) = l.strip_prefix(">STATE:") {
                    trace::note("openvpn", &format!("stato {}", t.split_once(',').map_or(t, |x| x.1)));
                    let f: Vec<&str> = t.split(',').collect();
                    let (st, why) = (f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or(""));
                    let auth = why.to_lowercase().contains("auth");
                    match st {
                        "CONNECTED" if why == "ERROR" => {
                            return Err(tr!("collegata, ma il PC non ha accettato le rotte"));
                        }
                        "CONNECTED" if !up => return Ok(()),
                        "EXITING" if auth && self.over.is_empty() => self.over = denied(),
                        "RECONNECTING" if auth && challenge.is_none() => return Err(denied()),
                        _ => {}
                    }
                }
            }
        }
    }
}
/// Is the other end the OpenVPN we started? On Linux it runs as root (in the tests, as this user); on Windows the
/// service tells its number.
#[cfg(target_os = "linux")]
fn is_our_openvpn(k: &TcpStream, p: &Running) -> bool {
    let u = crate::peer::owner(k);
    if p.pid.is_some() { crate::peer::mine(k) } else { u == Some(0) }
}
#[cfg(windows)]
fn is_our_openvpn(k: &TcpStream, p: &Running) -> bool {
    p.pid.is_none_or(|n| crate::peer::process(k) == Some(n))
}
struct Need {
    what: String,
    login: bool,
    sc: Option<String>,
}
impl Need {
    fn parse(l: &str) -> Option<Self> {
        let (what, r) = l.strip_prefix("Need '")?.split_once("' ")?;
        let login = r.starts_with("username/password");
        if !login && !r.starts_with("password") {
            return None;
        }
        Some(Self {
            what: what.into(),
            login,
            sc: r.split_once(" SC:").and_then(|x| x.1.split_once(',')).map(|x| x.1.to_string()),
        })
    }
}
/// Second question from the server (e.g. a code): (user, state, text).
fn parse_challenge(l: &str) -> Option<(String, String, String)> {
    let mut p = l.split_once("CRV1:")?.1.splitn(4, ':');
    let (_, state, user, text) = (p.next()?, p.next()?, p.next()?, p.next()?);
    Some((String::from_utf8(B64.decode(user).ok()?).ok()?, state.into(), text.trim_end_matches([']', '\'']).into()))
}
async fn answer(
    app: &'static App,
    win: &str,
    v: &Value,
    n: Need,
    c: Option<(String, String, String)>,
) -> Result<Vec<String>, String> {
    let (name, w) = (s(v, "name"), quote(&n.what)?);
    let ask = |title: String, text: Option<String>, fields: Vec<(String, bool)>, ok: String| async move {
        app.ask(win, Q { title, text, fields, ok, ..Q::default() }).await.map(|a| a.into_iter()).ok_or_else(cancelled)
    };
    if !n.login {
        let a = ask(tr!("VPN {0}: password della chiave", name), None, vec![(tr!("Password"), true)], tr!("Continua"))
            .await?
            .next()
            .unwrap_or_default();
        return Ok(vec![format!("password {w} {}", quote(&a)?)]);
    }
    let pair = |u: &str, p: &str| -> Result<Vec<String>, String> {
        Ok(vec![format!("username {w} {}", quote(u)?), format!("password {w} {}", quote(p)?)])
    };
    if let Some((user, state, text)) = c {
        let a = ask(format!("VPN {name}"), Some(text), vec![(tr!("Risposta"), false)], tr!("Continua"))
            .await?
            .next()
            .unwrap_or_default();
        return pair(&user, &format!("CRV1::{state}::{a}"));
    }
    let (user, password) =
        (v["user"].as_str().filter(|x| !x.is_empty()), v["password"].as_str().filter(|x| !x.is_empty()));
    let mut f = vec![];
    if user.is_none() {
        f.push((tr!("Utente"), false))
    }
    if password.is_none() {
        f.push((tr!("Password"), true))
    }
    if let Some(t) = &n.sc {
        f.push((t.clone(), false))
    }
    let mut a = if f.is_empty() {
        vec![].into_iter()
    } else {
        ask(tr!("Accesso alla VPN {0}", name), None, f, tr!("Collegati")).await?
    };
    let mut pick = |x: Option<&str>| x.map_or_else(|| a.next().unwrap_or_default(), String::from);
    let (u, p) = (pick(user), pick(password));
    let p = if n.sc.is_some() { format!("SCRV1:{}:{}", B64.encode(&p), B64.encode(pick(None))) } else { p };
    pair(&u, &p)
}

/// Linux: OpenVPN asks for permissions with the system's window (pkexec). Without a terminal it doesn't read the
/// management password from stdin: it goes through a file that disappears as soon as it has started.
#[cfg(not(windows))]
async fn launch(
    _: &App,
    conf: &Path,
    args: Vec<String>,
    stdin: &str,
    direct: Option<String>,
) -> Result<Running, String> {
    let f = Temp(conf.with_extension("gestione"));
    crate::store::write_private(&f.0, stdin.as_bytes()).map_err(|e| e.to_string())?;
    let p = program().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut c = match &direct {
        Some(p) => Command::new(p),
        None => {
            let mut c = Command::new("pkexec");
            c.arg(p);
            c
        }
    };
    c.args([
        "--ignore-unknown-option",
        "ip-win32",
        "dhcp-renew",
        "dhcp-release",
        "register-dns",
        "block-outside-dns",
        "windows-driver",
    ])
    .args(args.into_iter().map(|a| if a == "stdin" { f.0.to_string_lossy().into_owned() } else { a }))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    let mut kid = c.spawn().map_err(|_| tr!("manca pkexec: serve per dare a OpenVPN i permessi di amministratore"))?;
    let (tx, ended) = watch::channel(None);
    let pid = direct.and(kid.id()); // with pkexec the process belongs to root: it is closed with the management command, not from here
    tokio::spawn(async move {
        let c = kid.wait().await.ok().and_then(|s| s.code()).unwrap_or(1);
        let _ = tx.send(Some(match c {
            0 => String::new(),
            126 => cancelled(),
            127 => tr!("permesso di amministratore non concesso"),
            _ => tr!("OpenVPN si è fermato: controlla il profilo"),
        }));
    });
    Ok(Running { ended, pid, _files: Some(f) })
}
/// The service starts OpenVPN on the user's behalf: with the level tokio uses by default (identification only) it stops
/// at "SetEntriesInAcl".
#[cfg(windows)]
const SECURITY_IMPERSONATION: u32 = 0x0002_0000;
/// Windows: starts OpenVPN from its service. Plancia doesn't need administrator rights.
#[cfg(windows)]
async fn launch(_: &App, conf: &Path, args: Vec<String>, stdin: &str, _: Option<String>) -> Result<Running, String> {
    let q = |a: &String| {
        if a.chars().all(|c| c.is_ascii_alphanumeric() || "_.:\\-".contains(c)) {
            a.clone()
        } else {
            format!("\"{a}\"")
        }
    };
    let mut pipe = tokio::net::windows::named_pipe::ClientOptions::new()
        .security_qos_flags(SECURITY_IMPERSONATION)
        .open(r"\\.\pipe\openvpn\service")
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                tr!("il servizio \"OpenVPN Interactive Service\" non è attivo")
            } else {
                tr!("servizio OpenVPN: {0}", e)
            }
        })?;
    let text = [
        conf.parent().unwrap().to_string_lossy().into_owned(),
        args.iter().map(q).collect::<Vec<_>>().join(" "),
        stdin.into(),
    ]
    .join("\0")
        + "\0";
    pipe.write_all(&text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>())
        .await
        .map_err(|e| e.to_string())?;
    let mut b = vec![0; 8192];
    let n = timeout(Duration::from_secs(15), pipe.read(&mut b))
        .await
        .map_err(|_| tr!("il servizio OpenVPN non risponde"))?
        .map_err(|e| e.to_string())?;
    let t =
        String::from_utf16_lossy(&b[..n].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
            .trim_end_matches('\0')
            .to_string();
    let l: Vec<&str> = t.split('\n').collect();
    let num = |i: usize| l.get(i).and_then(|x| u32::from_str_radix(x.trim().trim_start_matches("0x"), 16).ok());
    if num(0) != Some(0) {
        return Err(if t.contains("OpenVPN Administrators") || t.to_lowercase().contains("admin approval") {
            tr!(
                "il tuo utente Windows non può usare profili suoi: aggiungilo al gruppo \"OpenVPN Administrators\", poi esci e rientra in Windows"
            )
        } else {
            tr!("servizio OpenVPN: {0}", l[1..].join(" "))
        });
    }
    let (tx, ended) = watch::channel(None);
    tokio::spawn(async move {
        let mut b = [0; 1024];
        let n = pipe.read(&mut b).await.unwrap_or(0);
        let _ = tx.send(Some(if n > 0 { tr!("OpenVPN si è fermato: controlla il profilo") } else { String::new() }));
    });
    Ok(Running { ended, pid: num(1), _files: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests() {
        let n = Need::parse("Need 'Auth' username/password SC:1,Codice, prego").unwrap();
        assert_eq!((&*n.what, n.login, n.sc.as_deref()), ("Auth", true, Some("Codice, prego")));
        let n = Need::parse("Need 'Private Key' password").unwrap();
        assert!(!n.login && n.sc.is_none());
        assert_eq!(
            parse_challenge("Verification Failed: 'Auth' ['CRV1:R,E:abc:bWFyaW8=:Scrivi: il codice']"),
            Some(("mario".into(), "abc".into(), "Scrivi: il codice".into()))
        );
        assert_eq!(parse_challenge("Verification Failed: 'Auth'"), None);
        assert_eq!(quote("a\"\\").unwrap(), "\"a\\\"\\\\\"");
        assert!(quote("a\nb").is_err())
    }
}
