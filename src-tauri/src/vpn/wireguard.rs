//! WireGuard: runs in wireproxy, next to Plancia, and nobody else on the PC sees it.

use super::{Alive, Over, Route, free_port, note, write_temp};
use crate::{
    app::{App, test},
    ssh::{Boxed, s},
    tr, vault,
    vpnconf::{self, Wg},
};
use serde_json::Value;
use std::{
    net::IpAddr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    process::Command,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;

// ---------- WireGuard ----------
pub struct Proxy {
    wg: Wg,
    port: u16,
    /** The server has answered at least once. */
    linked: Arc<AtomicBool>,
    user: String,
    password: String,
}
fn wireproxy() -> PathBuf {
    let n = if cfg!(windows) { "wireproxy.exe" } else { "wireproxy" };
    if let Some(p) = test("WIREPROXY") {
        return p.into();
    }
    if cfg!(debug_assertions) {
        return Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/wireproxy").join(n);
    }
    use tauri::Manager;
    crate::app().h.path().resource_dir().unwrap_or_default().join(n)
}
pub async fn wireguard(app: &'static App, v: &Value, stop: &CancellationToken, over: Over) -> Result<Route, String> {
    let wg = vpnconf::parse_wg(s(v, "config"))?;
    let p = Proxy {
        wg,
        port: free_port().await?,
        linked: Arc::default(),
        user: vault::hex::<9>()?,
        password: vault::hex::<24>()?,
    };
    let conf = write_temp(app, &vpnconf::wireproxy(&p.wg, p.port, &p.user, &p.password))?;
    let mut c = Command::new(wireproxy());
    c.arg("-c").arg(&conf.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let mut kid = c.spawn().map_err(|e| tr!("wireproxy non parte ({0})", e))?;
    let (mark, alive) = (kid.id().map(|i| note(app, i)), Alive::new(app, false));
    let log = Arc::new(Mutex::new(String::new()));
    let (mut err, l) = (kid.stderr.take().unwrap(), log.clone());
    tokio::spawn(async move {
        let mut b = [0; 4096];
        while let Ok(n) = err.read(&mut b).await {
            if n == 0 {
                break;
            }
            let mut l = l.lock().unwrap();
            if l.len() < 65536 {
                l.push_str(&String::from_utf8_lossy(&b[..n]))
            }
        }
    });
    // Anyone on this computer could read wireproxy's status page (-i): whether the server answers is understood from
    // its messages.
    let (out, seen) = (kid.stdout.take().unwrap(), p.linked.clone());
    tokio::spawn(async move {
        use tokio::io::AsyncBufReadExt;
        let mut l = tokio::io::BufReader::new(out).split(b'\n');
        while let Ok(Some(l)) = l.next_segment().await {
            if !seen.load(SeqCst) && String::from_utf8_lossy(&l).contains("Received handshake response") {
                seen.store(true, SeqCst)
            }
        }
    });
    let mut up = false;
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", p.port)).await.is_ok() {
            up = true;
            break;
        }
        if let Ok(Some(_)) = kid.try_wait() {
            sleep(Duration::from_millis(100)).await;
            let l = log.lock().unwrap().to_lowercase();
            return Err(if l.contains("lookup") || l.contains("no such host") {
                tr!("nome del server non trovato")
            } else {
                tr!("configurazione rifiutata")
            });
        }
        sleep(Duration::from_millis(100)).await
    }
    if !up {
        return Err(tr!("non parte"));
    }
    drop(conf);
    let stop = stop.clone();
    tokio::spawn(async move {
        let (_mark, _alive) = (mark, alive);
        tokio::select! {
            _ = kid.wait() => {
                over.send_replace(Some(tr!("si è chiusa da sola")));
            }
            () = stop.cancelled() => {
                let _ = kid.kill().await;
                over.send_replace(Some(String::new()));
            }
        }
    });
    Ok(Route::Proxy(Box::new(p)))
}
impl Proxy {
    pub async fn dial(&self, host: &str, port: u16) -> Result<Boxed, String> {
        let mut to = host.trim_matches(['[', ']']).to_string();
        // Without a DNS in the profile the names are resolved from the PC.
        if to.parse::<IpAddr>().is_err() && self.wg.dns.is_empty() {
            to = tokio::net::lookup_host((&*to, port))
                .await
                .ok()
                .and_then(|mut l| l.next())
                .map(|a| a.ip().to_string())
                .ok_or_else(|| tr!("Nome non trovato: {0}", host))?
        }
        match timeout(Duration::from_secs(20), socks(self, &to, port)).await {
            Ok(Ok(c)) => Ok(Box::new(c)),
            _ => Err(if self.linked.load(SeqCst) {
                tr!("{0}:{1} non risponde attraverso la VPN", host, port)
            } else {
                tr!(
                    "La VPN non si collega: controlla che il server WireGuard sia raggiungibile e che il profilo sia ancora valido"
                )
            }),
        }
    }
}
/// SOCKS5 client with user name and password: returns the channel already connected to its destination.
async fn socks(p: &Proxy, host: &str, port: u16) -> std::io::Result<TcpStream> {
    let no = || std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    let mut c = TcpStream::connect(("127.0.0.1", p.port)).await?;
    c.set_nodelay(true)?;
    c.write_all(&[5, 1, 2]).await?;
    let mut r = [0; 2];
    c.read_exact(&mut r).await?;
    if r != [5, 2] {
        return Err(no());
    }
    let mut m = vec![1, p.user.len() as u8];
    m.extend(p.user.bytes());
    m.push(p.password.len() as u8);
    m.extend(p.password.bytes());
    c.write_all(&m).await?;
    c.read_exact(&mut r).await?;
    if r[1] != 0 {
        return Err(no());
    }
    let mut m = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => {
            m.push(1);
            m.extend(a.octets())
        }
        Ok(IpAddr::V6(a)) => {
            m.push(4);
            m.extend(a.octets())
        }
        Err(_) => {
            if host.len() > 255 {
                return Err(no());
            }
            m.extend([3, host.len() as u8]);
            m.extend(host.bytes())
        }
    }
    m.extend(port.to_be_bytes());
    c.write_all(&m).await?;
    let mut h = [0; 4];
    c.read_exact(&mut h).await?;
    if h[1] != 0 {
        return Err(no());
    }
    let n = match h[3] {
        1 => 6,
        4 => 18,
        _ => c.read_u8().await? as usize + 2,
    };
    c.read_exact(&mut vec![0; n]).await?;
    Ok(c)
}
