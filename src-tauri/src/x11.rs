//! Graphical windows of the servers (X11). The server gets a fake token: the real one doesn't leave the PC.
use crate::{
    app::{App, test},
    ssh::Boxed,
    tr, vault,
};
use serde_json::json;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::TcpStream,
    sync::Mutex as Wait,
    time::{sleep, timeout},
};

pub const NAME: &str = "MIT-MAGIC-COOKIE-1";
type Cookie = [u8; 16];
#[derive(Debug, PartialEq, Clone)]
enum At {
    Tcp(String, u16),
    #[cfg_attr(windows, allow(dead_code))]
    Unix(String),
}

/// On Linux the X11 (or XWayland) display is already there: address and token are read as other programs do.
fn parse_display(d: &str) -> Option<(At, String)> {
    let (h, n) = d.rsplit_once(':')?;
    let n = n.split('.').next()?;
    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let h = h.strip_suffix("/unix").unwrap_or(h);
    if h.contains(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c))) {
        return None;
    }
    Some((
        if h.is_empty() || h == "unix" {
            At::Unix(format!("/tmp/.X11-unix/X{n}"))
        } else {
            At::Tcp(h.into(), 6000u16.checked_add(n.parse().ok()?)?)
        },
        n.into(),
    ))
}
fn find_cookie(b: &[u8], host: &str, display: &str) -> Option<Cookie> {
    let mut o = 0;
    let mut best = (0, None);
    let mut take = |n: usize| {
        let r = b.get(o..o + n);
        o += n;
        r
    };
    while let Some(f) = take(2) {
        let mut part = || {
            let n = take(2)?;
            take(u16::from_be_bytes([n[0], n[1]]) as usize)
        };
        let (Some(addr), Some(num), Some(name), Some(data)) = (part(), part(), part(), part()) else { break };
        // 256 = this computer, 65535 = any. The most precise line wins.
        let score = if name != NAME.as_bytes() || data.len() != 16 || !num.is_empty() && num != display.as_bytes() {
            0
        } else {
            match u16::from_be_bytes([f[0], f[1]]) {
                256 if addr == host.as_bytes() => 3,
                65535 => 2,
                _ => 1,
            }
        };
        if score > best.0 {
            best = (score, data.try_into().ok())
        }
    }
    best.1
}
fn local() -> Option<(At, Option<Cookie>)> {
    if cfg!(windows) {
        return None;
    }
    let (at, n) = parse_display(&std::env::var("DISPLAY").ok()?)?;
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let f = std::env::var_os("XAUTHORITY")
        .filter(|x| !x.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(&crate::term::home()).join(".Xauthority"));
    Some((at, std::fs::read(f).ok().and_then(|b| find_cookie(&b, host.trim(), &n))))
}
/// The program that draws Linux windows on Windows (VcXsrv). PLANCIA_XSERVER is used by the tests on Linux.
pub fn xserver() -> Option<PathBuf> {
    if !cfg!(windows) {
        return test("PLANCIA_XSERVER").map(Into::into);
    }
    let v = |k| std::env::var_os(k).map(PathBuf::from);
    [v("ProgramFiles"), v("ProgramFiles(x86)"), v("LOCALAPPDATA"), v("LOCALAPPDATA").map(|p| p.join("Programs"))]
        .into_iter()
        .flatten()
        .map(|d| d.join("VcXsrv").join("vcxsrv.exe"))
        .find(|f| f.is_file())
}
pub fn available() -> bool {
    xserver().is_some() || local().is_some()
}
/// X authorisation file: one line valid for every address (family 0xffff).
fn auth_file(display: u16, cookie: &Cookie) -> Vec<u8> {
    let mut o = vec![0xff, 0xff];
    for p in [&b""[..], display.to_string().as_bytes(), NAME.as_bytes(), cookie] {
        o.extend((p.len() as u16).to_be_bytes());
        o.extend(p)
    }
    o
}

/// First message of an X program. If the token is the one given to the server, it is replaced with the real one.
/// Without a real token the request leaves without. None = more bytes are needed; error = unauthorised program.
fn swap_cookie(b: &[u8], fake: &Cookie, real: Option<&Cookie>) -> Result<Option<Vec<u8>>, String> {
    if b.len() < 12 {
        return Ok(None);
    }
    let bad = || tr!("Richiesta X11 non valida");
    let le = b[0] == 0x6c;
    if !le && b[0] != 0x42 {
        return Err(bad());
    }
    let u = |o: usize| {
        let x = [b[o], b[o + 1]];
        (if le { u16::from_le_bytes(x) } else { u16::from_be_bytes(x) }) as usize
    };
    let (n, d) = (u(6), u(8));
    if n > 64 || d > 64 {
        return Err(bad());
    }
    let at = 12 + n.next_multiple_of(4);
    let end = at + d.next_multiple_of(4);
    if b.len() < end {
        return Ok(None);
    }
    if &b[12..12 + n] != NAME.as_bytes()
        || d != 16
        || b[at..at + 16].iter().zip(fake).fold(0, |a, (x, y)| a | (x ^ y)) != 0
    {
        return Err(tr!("Rifiutato un programma grafico senza autorizzazione"));
    }
    Ok(Some(match real {
        Some(r) => {
            let mut o = b.to_vec();
            o[at..at + 16].copy_from_slice(r);
            o
        }
        None => {
            let mut o = b[..12].to_vec();
            o[6..10].fill(0);
            o.extend(&b[end..]);
            o
        }
    }))
}

static TAKEN: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
/// A separate display for each tab: this way a server doesn't see the others' windows.
struct Server {
    child: Child,
    file: PathBuf,
    display: u16,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.file);
        TAKEN.lock().unwrap().remove(&self.display);
    }
}
pub struct X11 {
    app: &'static App,
    fake: Cookie,
    real: Cookie,
    clipboard: bool,
    server: Wait<Option<Server>>,
    closed: AtomicBool,
}
impl X11 {
    pub fn new(app: &'static App, clipboard: bool) -> Result<Arc<Self>, String> {
        Ok(Arc::new(Self {
            app,
            fake: vault::random()?,
            real: vault::random()?,
            clipboard,
            server: Wait::new(None),
            closed: false.into(),
        }))
    }
    pub fn cookie(&self) -> String {
        self.fake.iter().map(|b| format!("{b:02x}")).collect()
    }
    pub fn close(self: &Arc<Self>) {
        self.closed.store(true, SeqCst);
        let me = self.clone();
        tokio::spawn(async move { me.server.lock().await.take() });
    }
    pub async fn serve(self: Arc<Self>, ch: Boxed) {
        if let Err(m) = self.link(ch).await
            && !self.closed.load(SeqCst)
        {
            self.app.send("main", "notice", json!({ "message": m, "bad": true }))
        }
    }
    async fn link(&self, mut ch: Boxed) -> Result<(), String> {
        let here = if xserver().is_some() { None } else { local() };
        let real = match &here {
            Some(l) => l.1,
            None => Some(self.real),
        };
        let first = timeout(Duration::from_secs(15), async {
            let mut b = vec![];
            loop {
                if ch.read_buf(&mut b).await.unwrap_or(0) == 0 {
                    return Err(tr!("Il programma grafico si è chiuso subito"));
                }
                if let Some(v) = swap_cookie(&b, &self.fake, real.as_ref())? {
                    return Ok(v);
                }
            }
        })
        .await
        .unwrap_or_else(|_| Err(tr!("Il programma grafico non ha risposto")))?;
        let to = match here {
            Some(l) => l.0,
            None => At::Tcp("127.0.0.1".into(), self.port().await?),
        };
        let e = |e: std::io::Error| e.to_string();
        let mut s: Boxed = match to {
            At::Tcp(h, p) => {
                let c = TcpStream::connect((h, p)).await.map_err(e)?;
                let _ = c.set_nodelay(true);
                Box::new(c)
            }
            #[cfg(unix)]
            At::Unix(p) => Box::new(tokio::net::UnixStream::connect(p).await.map_err(e)?),
            #[cfg(not(unix))]
            At::Unix(_) => return Err(String::new()),
        };
        s.write_all(&first).await.map_err(e)?;
        let _ = copy_bidirectional(&mut ch, &mut s).await;
        Ok(())
    }
    async fn port(&self) -> Result<u16, String> {
        let mut g = self.server.lock().await;
        if let Some(s) = g.as_mut() {
            if matches!(s.child.try_wait(), Ok(None)) {
                return Ok(6000 + s.display);
            }
            g.take();
        }
        let exe = xserver()
            .ok_or_else(|| tr!("Per le finestre grafiche serve VcXsrv: si installa dalla scheda della sessione"))?;
        let mark = vault::hex::<6>()?;
        let display = {
            let mut t = TAKEN.lock().unwrap();
            let d = (60..100)
                .find(|d| !t.contains(d) && std::net::TcpListener::bind(("127.0.0.1", 6000 + d)).is_ok())
                .ok_or_else(|| tr!("Nessuno schermo X11 libero"))?;
            t.insert(d);
            d
        };
        let file = self.app.dir.join(format!("x11-{mark}"));
        let mut c = Command::new(exe);
        c.arg(format!(":{display}"))
            .arg("-auth")
            .arg(&file)
            .args(["-listen", "tcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if cfg!(windows) {
            c.args([
                "-multiwindow",
                if self.clipboard { "-clipboard" } else { "-noclipboard" },
                "-silent-dup-error",
                "-notrayicon",
                "-wgl",
            ]);
        } else {
            c.args(["-screen", "0", "1024x700x24"]);
        }
        let no = |m: String| tr!("VcXsrv non si avvia ({0})", m);
        let child = crate::store::write_private(&file, &auth_file(display, &self.real)).and_then(|()| c.spawn());
        let child = match child {
            Ok(c) => c,
            Err(e) => {
                TAKEN.lock().unwrap().remove(&display);
                let _ = std::fs::remove_file(&file);
                return Err(no(e.to_string()));
            }
        };
        let mut s = Server { child, file, display };
        for _ in 0..150 {
            if let Ok(Some(x)) = s.child.try_wait() {
                return Err(no(tr!("codice {0}", x.code().unwrap_or(-1))));
            }
            if self.closed.load(SeqCst) {
                return Err(tr!("Sessione chiusa"));
            }
            if TcpStream::connect(("127.0.0.1", 6000 + display)).await.is_ok() {
                // It answers a moment before the part that draws the windows on the desktop is ready: one opened right then could stay invisible.
                if cfg!(windows) {
                    sleep(Duration::from_millis(600)).await
                }
                *g = Some(s);
                return Ok(6000 + display);
            }
            sleep(Duration::from_millis(100)).await
        }
        Err(tr!("VcXsrv non risponde"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens() {
        let (f, r) = ([1; 16], [2; 16]);
        let msg = |c: &Cookie| {
            let mut b = vec![0x6c, 0, 11, 0, 0, 0, 18, 0, 16, 0, 0, 0];
            b.extend(NAME.as_bytes());
            b.extend([0, 0]);
            b.extend(c);
            b
        };
        assert_eq!(swap_cookie(&msg(&f)[..30], &f, Some(&r)), Ok(None));
        assert_eq!(swap_cookie(&msg(&f), &f, Some(&r)), Ok(Some(msg(&r))));
        assert!(swap_cookie(&msg(&r), &f, Some(&r)).is_err());
        assert!(swap_cookie(&[0; 12], &f, None).is_err());
        assert_eq!(swap_cookie(&msg(&f), &f, None).unwrap().unwrap(), [0x6c, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(find_cookie(&auth_file(3, &r), "pc", "3"), Some(r));
        assert_eq!(find_cookie(&auth_file(3, &r), "pc", "4"), None);
        assert_eq!(parse_display(":0"), Some((At::Unix("/tmp/.X11-unix/X0".into()), "0".into())));
        assert_eq!(parse_display("localhost:10.0"), Some((At::Tcp("localhost".into(), 6010), "10".into())));
        assert_eq!(parse_display("boh"), None);
        assert_eq!(parse_display("a/b:1"), None);
    }
}
