//! Terminals that don't go through SSH: Telnet, RSH (rlogin), serial, WSL and Mosh.
use crate::{
    ai,
    app::{App, Q},
    ssh::{Boxed, Link, Way, s},
    term::{self, Op, Tab, add, ended, open_pty, pump, queue},
    tr,
};
use russh::ChannelMsg;
use serde_json::Value;
use std::{
    io::{Read, Write},
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
    time::timeout,
};

/// Translates between the protocol's bytes and the terminal's.
trait Codec: Send {
    fn start(&mut self) -> Vec<u8> {
        vec![]
    }
    /// (text for the terminal, answer for the server)
    fn input(&mut self, b: &[u8]) -> (Vec<u8>, Vec<u8>);
    /// (bytes for the server, local echo)
    fn output(&mut self, b: &[u8]) -> (Vec<u8>, Vec<u8>);
    fn resize(&mut self, c: u16, r: u16) -> Vec<u8>;
}

// ---------- Telnet ----------
const SE: u8 = 240;
const SB: u8 = 250;
const WILL: u8 = 251;
const WONT: u8 = 252;
const DO: u8 = 253;
const DONT: u8 = 254;
const IAC: u8 = 255;
const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;
const ENVIRON: u8 = 39;
#[derive(Clone, Copy, PartialEq)]
enum At {
    Text,
    Cr,
    Iac,
    Option(u8),
    Sub,
    SubIac,
}
struct Telnet {
    at: At,
    sub: Vec<u8>,
    mine: [Option<bool>; 256],
    theirs: [Option<bool>; 256],
    size: (u16, u16),
    user: String,
    line: Vec<u8>,
}
impl Telnet {
    fn new(c: u16, r: u16, user: &str) -> Self {
        Self {
            at: At::Text,
            sub: vec![],
            mine: [None; 256],
            theirs: [None; 256],
            size: (c, r),
            user: user.into(),
            line: vec![],
        }
    }
    fn on(l: &[Option<bool>; 256], o: u8) -> bool {
        l[o as usize] == Some(true)
    }
    fn sub(o: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![IAC, SB, o];
        for &b in body {
            v.push(b);
            if b == IAC {
                v.push(IAC)
            }
        }
        v.extend([IAC, SE]);
        v
    }
    fn naws(&self) -> Vec<u8> {
        let (c, r) = self.size;
        Self::sub(NAWS, &[c.to_be_bytes(), r.to_be_bytes()].concat())
    }
    /// It answers only when something changes: this way two programs don't bounce the same answer back and forth
    /// forever.
    fn option(&mut self, cmd: u8, o: u8, out: &mut Vec<u8>) {
        let i = o as usize;
        let (ask, list) = match cmd {
            DO | DONT => (matches!(o, BINARY | SGA | TTYPE | NAWS | ENVIRON), &mut self.mine),
            _ => (matches!(o, BINARY | ECHO | SGA), &mut self.theirs),
        };
        let (yes, no) = if matches!(cmd, DO | DONT) { (WILL, WONT) } else { (DO, DONT) };
        if matches!(cmd, DO | WILL) {
            if list[i] != Some(ask) {
                list[i] = Some(ask);
                out.extend([IAC, if ask { yes } else { no }, o]);
                if cmd == DO && o == NAWS {
                    out.extend(self.naws())
                }
            }
        } else if list[i] == Some(true) {
            list[i] = Some(false);
            out.extend([IAC, no, o])
        }
    }
    fn asked(&self, out: &mut Vec<u8>) {
        match self.sub[..] {
            [TTYPE, 1, ..] => out.extend(Self::sub(TTYPE, b"\0xterm-256color")),
            [ENVIRON, 1, ..] => {
                let mut b = vec![0];
                if !self.user.is_empty() {
                    b.extend(b"\0USER\x01");
                    b.extend(self.user.bytes().filter(|c| *c > 3))
                }
                out.extend(Self::sub(ENVIRON, &b))
            }
            _ => {}
        }
    }
}
impl Codec for Telnet {
    fn input(&mut self, b: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (mut text, mut out) = (vec![], vec![]);
        for &c in b {
            self.at = match self.at {
                At::Cr if c == 0 => At::Text,
                At::Text | At::Cr => match c {
                    IAC => At::Iac,
                    b'\r' => {
                        text.push(c);
                        At::Cr
                    }
                    _ => {
                        text.push(c);
                        At::Text
                    }
                },
                At::Iac => match c {
                    IAC => {
                        text.push(IAC);
                        At::Text
                    }
                    SB => {
                        self.sub.clear();
                        At::Sub
                    }
                    WILL..=DONT => At::Option(c),
                    _ => At::Text,
                },
                At::Option(cmd) => {
                    self.option(cmd, c, &mut out);
                    At::Text
                }
                At::Sub => {
                    if c == IAC {
                        At::SubIac
                    } else {
                        if self.sub.len() < 4096 {
                            self.sub.push(c)
                        }
                        At::Sub
                    }
                }
                At::SubIac => {
                    if c == SE {
                        self.asked(&mut out);
                        At::Text
                    } else {
                        if self.sub.len() < 4096 {
                            self.sub.push(c)
                        }
                        At::Sub
                    }
                }
            }
        }
        (text, out)
    }
    fn output(&mut self, b: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (echo, mut wire, mut shown) = (Self::on(&self.theirs, ECHO), vec![], vec![]);
        if echo || Self::on(&self.theirs, SGA) {
            for &c in b {
                match c {
                    IAC => wire.extend([IAC, IAC]),
                    b'\r' if !Self::on(&self.mine, BINARY) => wire.extend(b"\r\0"),
                    _ => wire.push(c),
                }
                if !echo {
                    match c {
                        b'\r' => shown.extend(b"\r\n"),
                        0x7f => shown.extend(b"\x08 \x08"),
                        32.. => shown.push(c),
                        _ => {}
                    }
                }
            }
            return (wire, shown);
        }
        // The server doesn't echo (e.g. any port tried by hand): the line is written here and leaves with Enter.
        if b.first() == Some(&0x1b) {
            return (wire, shown);
        }
        for &c in b {
            match c {
                b'\r' => {
                    wire.extend(
                        std::mem::take(&mut self.line)
                            .into_iter()
                            .flat_map(|c| if c == IAC { vec![IAC, IAC] } else { vec![c] }),
                    );
                    wire.extend(b"\r\n");
                    shown.extend(b"\r\n")
                }
                8 | 0x7f => {
                    if !self.line.is_empty() {
                        while self.line.pop().is_some_and(|x| x & 0xc0 == 0x80) {}
                        shown.extend(b"\x08 \x08")
                    }
                }
                3 | 4 | 26 => {
                    self.line.clear();
                    wire.push(c)
                }
                _ => {
                    self.line.push(c);
                    if c >= 32 || c == b'\t' {
                        shown.push(c)
                    }
                }
            }
        }
        (wire, shown)
    }
    fn resize(&mut self, c: u16, r: u16) -> Vec<u8> {
        self.size = (c, r);
        if Self::on(&self.mine, NAWS) { self.naws() } else { vec![] }
    }
}

// ---------- RSH / rlogin (RFC 1282) ----------
struct Rlogin {
    user: String,
    size: (u16, u16),
    open: bool,
}
impl Rlogin {
    fn window(&self) -> Vec<u8> {
        let (c, r) = self.size;
        let mut v = vec![0xff, 0xff, b's', b's'];
        for n in [r, c, 0, 0] {
            v.extend(n.to_be_bytes())
        }
        v
    }
}
impl Codec for Rlogin {
    fn start(&mut self) -> Vec<u8> {
        let me = std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_else(|_| self.user.clone());
        format!("\0{me}\0{}\0xterm-256color/38400\0", self.user).into_bytes()
    }
    fn input(&mut self, b: &[u8]) -> (Vec<u8>, Vec<u8>) {
        if self.open || b.is_empty() {
            return (b.to_vec(), vec![]);
        }
        self.open = true;
        if b[0] == 0 { (b[1..].to_vec(), self.window()) } else { (b.to_vec(), vec![]) }
    }
    fn output(&mut self, b: &[u8]) -> (Vec<u8>, Vec<u8>) {
        (b.to_vec(), vec![])
    }
    fn resize(&mut self, c: u16, r: u16) -> Vec<u8> {
        self.size = (c, r);
        if self.open { self.window() } else { vec![] }
    }
}

/// In the first minute it answers the questions "login:" and "password:" only once, with what is saved in the session.
struct Login {
    user: Option<String>,
    password: Option<String>,
    tail: String,
    until: Instant,
}
impl Login {
    fn see(&mut self, b: &[u8]) -> Option<Vec<u8>> {
        if self.user.is_none() && self.password.is_none() || Instant::now() > self.until {
            return None;
        }
        self.tail.push_str(&String::from_utf8_lossy(b));
        let n = self.tail.chars().count();
        if n > 200 {
            self.tail = self.tail.chars().skip(n - 200).collect()
        }
        let l = self.tail.trim_end().to_lowercase();
        let ends = |w: &[&str]| w.iter().any(|x| l.ends_with(x));
        let a = if ends(&["password:", "passwort:", "kennwort:"]) {
            self.user = None;
            self.password.take()
        } else if ends(&["login:", "username:", "user name:", "user:", "utente:", "benutzername:"])
            && !l.ends_with("last login:")
        {
            self.user.take()
        } else {
            None
        }?;
        self.tail.clear();
        Some(format!("{a}\r").into_bytes())
    }
}

pub async fn open(app: &'static App, id: String, session: &str, c: u16, r: u16) -> Result<(), String> {
    let x = app.store.get_as(session, "session").ok_or_else(|| tr!("Sessione non trovata"))?;
    match s(&x, "kind") {
        "telnet" | "rsh" => net(app, id, x, c, r).await,
        "seriale" => serial(app, id, x, c, r).await,
        "wsl" => wsl(app, id, x, c, r),
        "mosh" => mosh(app, id, x, c, r).await,
        _ => Err(tr!("Sessione non trovata")),
    }
}
async fn net(app: &'static App, id: String, x: Value, c: u16, r: u16) -> Result<(), String> {
    let (name, host, rsh) = (s(&x, "name"), s(&x, "host"), x["kind"] == "rsh");
    let mut user = s(&x, "user").to_string();
    if rsh && user.is_empty() {
        user = app
            .ask(
                "main",
                Q {
                    title: tr!("Utente per {0}", name),
                    fields: vec![(tr!("Utente"), false)],
                    ok: tr!("Continua"),
                    ..Q::default()
                },
            )
            .await
            .and_then(|a| a.into_iter().next())
            .filter(|u| !u.is_empty())
            .ok_or_else(|| tr!("Annullato"))?
    }
    let way = Way::open(app, "main", &x).await?;
    let port = x["port"].as_u64().unwrap_or(23) as u16;
    let io = if rsh && way.is_direct() { low_port(host, port).await? } else { way.dial(host, port).await? };
    let mut login = Login {
        user: Some(user.clone()).filter(|u| !rsh && !u.is_empty()),
        password: x["password"].as_str().map(String::from),
        tail: String::new(),
        until: Instant::now() + Duration::from_secs(60),
    };
    let mut codec: Box<dyn Codec> = if rsh {
        Box::new(Rlogin { user: user.clone(), size: (c, r), open: false })
    } else {
        Box::new(Telnet::new(c, r, &user))
    };
    let (tx, ops) = queue();
    let stop = ops.stop();
    let tab = add(app, Tab::new(id, name, host, if rsh { "rsh" } else { "telnet" }, tx));
    tokio::spawn(async move {
        let (mut rd, mut wr) = tokio::io::split(io);
        let (out, rx) = mpsc::channel(64);
        let work = async move {
            let mut b = vec![0; 16384];
            let mut send = codec.start();
            loop {
                if !send.is_empty() {
                    tokio::select! {
                        r = async {
                            wr.write_all(&send).await?;
                            wr.flush().await
                        } => if r.is_err() {
                            return false
                        },
                        () = stop.cancelled() => return true
                    }
                }
                tokio::select! {
                    n = rd.read(&mut b) => match n {
                        Ok(0) => return true,
                        Err(_) => return false,
                        Ok(n) => {
                            let (text, reply) = codec.input(&b[..n]);
                            send = reply;
                            if let Some(a) = login.see(&text) {
                                send.extend(codec.output(&a).0)
                            }
                            if !text.is_empty() {
                                let _ = out.send(text).await;
                            }
                        }
                    },
                    o = ops.recv() => match o {
                        Some(Op::Write(d)) => {
                            let (wire, echo) = codec.output(&d);
                            send = wire;
                            if !echo.is_empty() {
                                let _ = out.send(echo).await;
                            }
                        }
                        Some(Op::Resize(c, r)) => send = codec.resize(c, r),
                        _ => return true
                    }
                }
            }
        };
        let (clean, ()) = tokio::join!(work, pump(app, &tab, rx));
        drop(way);
        ended(app, &tab, if clean { tr!("Sessione terminata") } else { tr!("Connessione interrotta") })
    });
    Ok(())
}
/// rlogin servers trust only whoever starts from a port below 1024. On Linux a permission is needed: without it, any
/// port is tried.
async fn low_port(host: &str, port: u16) -> Result<Boxed, String> {
    let to = tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
        .await
        .ok()
        .and_then(|mut l| l.next())
        .ok_or_else(|| tr!("Nome non trovato: {0}", host))?;
    for p in (900..1023).rev() {
        let k = if to.is_ipv4() { tokio::net::TcpSocket::new_v4() } else { tokio::net::TcpSocket::new_v6() }
            .map_err(|e| e.to_string())?;
        let me: std::net::SocketAddr = if to.is_ipv4() { ([0, 0, 0, 0], p).into() } else { ([0u16; 8], p).into() };
        match k.bind(me) {
            Ok(()) => {
                if let Ok(Ok(c)) = timeout(Duration::from_secs(15), k.connect(to)).await {
                    let _ = c.set_nodelay(true);
                    return Ok(Box::new(c));
                } else {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
            Err(_) => break,
        }
    }
    Ok(Box::new(crate::ssh::tcp(host, port).await?))
}

// ---------- serial ----------
pub fn ports() -> Vec<String> {
    serialport::available_ports().unwrap_or_default().into_iter().map(|p| p.port_name).collect()
}
async fn serial(app: &'static App, id: String, x: Value, _: u16, _: u16) -> Result<(), String> {
    use serialport::{DataBits, FlowControl, Parity, StopBits};
    let (dev, line) = (s(&x, "host").to_string(), s(&x, "line").to_string());
    let f = line.as_bytes().to_vec();
    let at = |i: usize, d: u8| f.get(i).copied().unwrap_or(d);
    let b = serialport::new(&dev, x["baud"].as_u64().unwrap_or(115200) as u32)
        .timeout(Duration::from_millis(100))
        .data_bits(match at(0, b'8') {
            b'5' => DataBits::Five,
            b'6' => DataBits::Six,
            b'7' => DataBits::Seven,
            _ => DataBits::Eight,
        })
        .parity(match at(1, b'N') {
            b'E' => Parity::Even,
            b'O' => Parity::Odd,
            _ => Parity::None,
        })
        .stop_bits(if at(2, b'1') == b'2' { StopBits::Two } else { StopBits::One })
        .flow_control(match s(&x, "flow") {
            "rts" => FlowControl::Hardware,
            "xon" => FlowControl::Software,
            _ => FlowControl::None,
        });
    let (mut rd, mut wr) = tokio::task::spawn_blocking(move || {
        let mut p = b.open()?;
        let _ = p.write_data_terminal_ready(true);
        let r = p.try_clone()?;
        Ok((r, p))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e: serialport::Error| match e.kind() {
        serialport::ErrorKind::NoDevice | serialport::ErrorKind::Io(std::io::ErrorKind::NotFound) => {
            tr!("La porta {0} non c'è: controlla che il cavo sia collegato", dev)
        }
        serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied) if cfg!(windows) => {
            tr!("La porta {0} è già usata da un altro programma", dev)
        }
        serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied) => {
            tr!("Non hai il permesso di usare {0}: aggiungi il tuo utente al gruppo dialout e rientra", dev)
        }
        _ => e.to_string(),
    })?;
    let (tx, ops) = queue();
    let (out, rx) = mpsc::channel::<Vec<u8>>(64);
    let tab = add(app, Tab::new(id, s(&x, "name"), &dev, "seriale", tx));
    let (stop, rt) = (ops.stop(), tokio::runtime::Handle::current());
    std::thread::spawn(move || {
        while let Some(o) = rt.block_on(ops.recv()) {
            let Op::Write(d) = o else { continue };
            let (mut left, end) = (&d[..], ops.stop());
            // The other end may say to wait: it is tried again as long as the tab is open.
            while !left.is_empty() && !end.is_cancelled() {
                match wr.write(left) {
                    Ok(0) => std::thread::sleep(Duration::from_millis(20)),
                    Ok(n) => left = &left[n..],
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                                | std::io::ErrorKind::WouldBlock
                        ) => {}
                    Err(_) => return,
                }
            }
        }
    });
    std::thread::spawn(move || {
        let mut b = [0; 4096];
        while !stop.is_cancelled() {
            match rd.read(&mut b) {
                Ok(n) if n > 0 => {
                    if out.blocking_send(b[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() != std::io::ErrorKind::TimedOut && e.kind() != std::io::ErrorKind::Interrupted => {
                    break;
                }
                _ => {}
            }
        }
    });
    tokio::spawn(async move {
        pump(app, &tab, rx).await;
        ended(app, &tab, tr!("Porta seriale chiusa"))
    });
    Ok(())
}

// ---------- WSL ----------
fn quiet(p: &str) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut c = tokio::process::Command::new(p);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c
}
pub async fn distros() -> Vec<String> {
    if !cfg!(windows) {
        return vec![];
    }
    let Ok(o) = quiet("wsl.exe").args(["-l", "-q"]).output().await else { return vec![] };
    utf16(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}
/// wsl.exe writes in UTF-16 even when nobody asked it to.
fn utf16(b: &[u8]) -> String {
    if b.contains(&0) {
        String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
            .trim_start_matches('\u{feff}')
            .into()
    } else {
        String::from_utf8_lossy(b).into()
    }
}
fn wsl(app: &'static App, id: String, x: Value, c: u16, r: u16) -> Result<(), String> {
    if !cfg!(windows) {
        return Err(tr!("WSL esiste solo su Windows"));
    }
    let mut v = vec!["wsl.exe".to_string()];
    if s(&x, "host") != "wsl" {
        v.extend(["-d".into(), s(&x, "host").into()])
    }
    if !s(&x, "user").is_empty() {
        v.extend(["-u".into(), s(&x, "user").into()])
    }
    v.extend(["--cd".into(), "~".into()]);
    open_pty(app, id, s(&x, "name"), "wsl", &v, &term::home(), &[], c, r, || ())
}

// ---------- Mosh ----------
/// Port and key printed by mosh-server.
fn connect_line(t: &str) -> Option<(u16, String)> {
    let l = t.lines().find_map(|l| l.trim().strip_prefix("MOSH CONNECT "))?;
    let (p, k) = l.split_once(' ')?;
    let k = k.trim();
    (k.len() == 22 && k.bytes().all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c)))
        .then_some((p.parse().ok()?, k.into()))
}
async fn mosh(app: &'static App, id: String, x: Value, c: u16, r: u16) -> Result<(), String> {
    // First the program on this PC: without it there is no point asking for a password.
    let mut argv: Vec<String> = if cfg!(windows) {
        let here =
            quiet("wsl.exe").args(["-e", "which", "mosh-client"]).output().await.is_ok_and(|o| o.status.success());
        if !here {
            return Err(tr!("Su Windows Mosh gira dentro WSL: apri WSL e installa il pacchetto \"mosh\""));
        }
        ["wsl.exe", "-e", "mosh-client"].map(String::from).into()
    } else {
        vec![
            ai::find("mosh-client")
                .ok_or_else(|| tr!("Manca il programma \"mosh\" su questo PC"))?
                .to_string_lossy()
                .into_owned(),
        ]
    };
    let link = Link::open(app, "main", x.clone(), None).await?;
    if !link.system() {
        return Err(tr!("Mosh usa UDP: non passa da un server ponte né da WireGuard. Usa SSH"));
    }
    let err = |e: russh::Error| e.to_string();
    let mut ch = link.h.channel_open_session().await.map_err(err)?;
    ch.request_pty(false, "xterm-256color", c as u32, r as u32, 0, 0, &[]).await.map_err(err)?;
    ch.exec(false, "mosh-server new -s -c 256 -l LANG=C.UTF-8").await.map_err(err)?;
    let mut out = vec![];
    let _ = timeout(Duration::from_secs(20), async {
        while let Some(m) = ch.wait().await {
            if let ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } = m {
                if out.len() < 65536 {
                    out.extend_from_slice(&data)
                }
                if connect_line(&String::from_utf8_lossy(&out)).is_some_and(|_| out.ends_with(b"\n")) {
                    break;
                }
            }
        }
    })
    .await;
    let t = String::from_utf8_lossy(&out).into_owned();
    let (port, key) = connect_line(&t).ok_or_else(|| {
        if t.contains("not found") || t.trim().is_empty() {
            tr!("Sul server manca \"mosh-server\": installa il pacchetto mosh")
        } else {
            tr!(
                "mosh-server non parte: {0}",
                t.trim().lines().last().unwrap_or("").chars().take(200).collect::<String>()
            )
        }
    })?;
    let host = s(&x, "host");
    let ip = tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
        .await
        .ok()
        .and_then(|mut l| l.next())
        .ok_or_else(|| tr!("Nome non trovato: {0}", host))?
        .ip();
    argv.extend([ip.to_string(), port.to_string()]);
    // The key goes through the environment: in the arguments the PC's other users would see it. The SSH connection
    // stays open only if it keeps a VPN on.
    let hold = Mutex::new(Some(link).filter(|l| l.has_vpn()));
    open_pty(
        app,
        id,
        s(&x, "name"),
        "mosh",
        &argv,
        &term::home(),
        &[("MOSH_KEY", &key), ("LANG", "C.UTF-8"), ("WSLENV", "MOSH_KEY/u:TERM/u:LANG/u")],
        c,
        r,
        move || {
            hold.lock().unwrap().take();
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn telnet() {
        let mut t = Telnet::new(80, 24, "bob");
        let (x, o) =
            t.input(&[IAC, DO, NAWS, b'c', b'i', b'\r', 0, b'o', IAC, IAC, IAC, WILL, ECHO, IAC, DO, 99, IAC, WILL]);
        assert_eq!(x, b"ci\ro\xff");
        assert_eq!(
            o,
            [&[IAC, WILL, NAWS, IAC, SB, NAWS, 0, 80, 0, 24, IAC, SE, IAC, DO, ECHO, IAC, WONT, 99][..]].concat()
        );
        assert_eq!(t.input(&[SGA, IAC, DO, NAWS, IAC, WILL, ECHO]).1, [IAC, DO, SGA]); // the rest is already decided: nothing bounces back
        assert_eq!(
            t.input(&[IAC, SB, TTYPE, 1, IAC, SE]).1,
            [&[IAC, SB, TTYPE, 0][..], b"xterm-256color", &[IAC, SE]].concat()
        );
        assert_eq!(
            t.input(&[IAC, SB, ENVIRON, 1, IAC, SE]).1,
            [&[IAC, SB, ENVIRON, 0][..], b"\0USER\x01bob", &[IAC, SE]].concat()
        );
        assert_eq!(t.output(b"a\r\xff"), (b"a\r\0\xff\xff".to_vec(), vec![]));
        assert_eq!(t.resize(255, 9), [IAC, SB, NAWS, 0, 255, 255, 0, 9, IAC, SE]);
        let mut raw = Telnet::new(80, 24, "");
        assert_eq!(raw.output("ciò".as_bytes()).0, b"");
        assert_eq!(raw.output(&[0x7f]).1, b"\x08 \x08");
        assert_eq!(raw.output(b"\r"), (b"ci\r\n".to_vec(), b"\r\n".to_vec()))
    }
    #[test]
    fn sign_in() {
        let mut l = Login {
            user: Some("bob".into()),
            password: Some("p".into()),
            tail: String::new(),
            until: Instant::now() + Duration::from_secs(60),
        };
        assert_eq!(l.see(b"Debian\r\nsrv log"), None);
        assert_eq!(l.see(b"in: "), Some(b"bob\r".to_vec()));
        assert_eq!(l.see(b"bob\r\nPassword: "), Some(b"p\r".to_vec()));
        assert_eq!(l.see(b"\r\nPassword: "), None);
        assert_eq!(l.see(b"login: "), None);
        let mut r = Rlogin { user: "bob".into(), size: (80, 24), open: false };
        assert_eq!(r.input(b"\0ciao"), (b"ciao".to_vec(), vec![255, 255, b's', b's', 0, 24, 0, 80, 0, 0, 0, 0]));
        assert_eq!(
            connect_line("x\r\n\r\nMOSH CONNECT 60001 4NeCCgvZFe2RnPgrcU1PQw\r\n"),
            Some((60001, "4NeCCgvZFe2RnPgrcU1PQw".into()))
        );
        assert_eq!(connect_line("MOSH CONNECT 60001 $(rm)"), None);
        assert_eq!(utf16(&[b'D', 0, b'e', 0, b'\r', 0, b'\n', 0]), "De\r\n")
    }
}
