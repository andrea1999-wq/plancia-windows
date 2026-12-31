//! Tunnels with a life of their own: they don't need an open tab and they reconnect by themselves.
use crate::{
    app::App,
    peer,
    ssh::{Boxed, Link, Way, s},
    tr,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::Ipv6Addr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::{AbortHandle, JoinSet},
    time::sleep,
};

struct Live {
    state: &'static str,
    message: Option<String>,
    connections: usize,
    task: Option<AbortHandle>,
}
#[derive(Default)]
pub struct Tunnels(Mutex<HashMap<String, Live>>);
impl Tunnels {
    pub fn state(&self, id: &str) -> Value {
        match self.0.lock().unwrap().get(id) {
            Some(l) => {
                let mut v = json!({ "state": l.state, "connections": l.connections });
                if let Some(m) = &l.message {
                    v["message"] = json!(m)
                }
                v
            }
            None => json!({ "state": "spento", "connections": 0 }),
        }
    }
    pub fn active(&self) -> usize {
        self.0.lock().unwrap().values().filter(|l| l.task.is_some()).count()
    }
    fn set(&self, app: &'static App, id: &str, f: impl FnOnce(&mut Live)) {
        if let Some(l) = self.0.lock().unwrap().get_mut(id) {
            f(l)
        }
        app.push_soon()
    }
    pub fn stop(&self, app: &'static App, id: &str) {
        if let Some(t) = self.0.lock().unwrap().remove(id).and_then(|l| l.task) {
            t.abort()
        }
        app.push_soon()
    }
    pub fn stop_all(&self) {
        for (_, l) in self.0.lock().unwrap().drain() {
            if let Some(t) = l.task {
                t.abort()
            }
        }
    }
}
pub fn autostart(app: &'static App) {
    for t in app.store.items("tunnel") {
        if t["auto"] == true {
            tokio::spawn(async move {
                let _ = start(app, s(&t, "id")).await;
            });
        }
    }
}
pub async fn start(app: &'static App, id: &str) -> Result<(), String> {
    let (tx, rx) = oneshot::channel();
    let me = id.to_string();
    {
        let mut m = app.tunnels.0.lock().unwrap();
        if m.get(id).is_some_and(|l| l.task.is_some()) {
            return Ok(());
        }
        let task = tokio::spawn(async move {
            keep(app, &me, tx).await;
            app.tunnels.set(app, &me, |l| {
                l.task = None;
                l.connections = 0
            })
        })
        .abort_handle();
        m.insert(id.into(), Live { state: "apre", message: None, connections: 0, task: Some(task) });
    }
    app.push_soon();
    rx.await.unwrap_or(Ok(()))
}
async fn keep(app: &'static App, id: &str, first: oneshot::Sender<Result<(), String>>) {
    let (mut first, mut tries, mut why) = (Some(first), 0, String::new());
    let fail = |m: String| {
        app.tunnels.set(app, id, |l| {
            l.state = "errore";
            l.message = Some(m)
        })
    };
    loop {
        match open(app, id).await {
            Ok(up) => {
                tries = 0;
                app.tunnels.set(app, id, |l| {
                    l.state = "attivo";
                    l.message = None
                });
                if let Some(f) = first.take() {
                    let _ = f.send(Ok(()));
                }
                up.serve(app, id).await;
                why = tr!("Connessione caduta")
            }
            Err(e) => {
                if let Some(f) = first.take() {
                    fail(e.clone());
                    let _ = f.send(Err(e));
                    return;
                }
                if e == tr!("Annullato") {
                    return fail(why);
                }
                why = e
            }
        }
        loop {
            let wait = (3u64 << tries.min(5)).min(60);
            tries += 1;
            app.tunnels.set(app, id, |l| {
                l.state = "apre";
                l.connections = 0;
                l.message = Some(tr!("{0}: riprovo tra {1} s", why, wait))
            });
            sleep(Duration::from_secs(wait)).await;
            if app.store.status() == "aperto" {
                break;
            }
            why = tr!("Plancia è bloccata")
        }
    }
}
struct Up {
    t: Value,
    link: Arc<Link>,
    listen: Option<TcpListener>,
    back: mpsc::UnboundedReceiver<Boxed>,
}
async fn open(app: &'static App, id: &str) -> Result<Up, String> {
    let t = app.store.get_as(id, "tunnel").ok_or_else(|| tr!("Tunnel non trovato"))?;
    let x = app
        .store
        .get_as(s(&t, "sessionId"), "session")
        .filter(|x| x["kind"] == "ssh")
        .ok_or_else(|| tr!("Il server del tunnel non esiste più"))?;
    let port = t["listenPort"].as_u64().unwrap_or(0) as u16;
    let far = t["kind"] == "remoto";
    // The port first: if it is taken it is known at once. Only 127.0.0.1: nobody gets in from the network.
    let listen = if far {
        None
    } else {
        Some(TcpListener::bind(("127.0.0.1", port)).await.map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => tr!("La porta {0} è già occupata su questo PC", port),
            std::io::ErrorKind::PermissionDenied => tr!("La porta {0} non è permessa: usane una sopra 1024", port),
            _ => e.to_string(),
        })?)
    };
    let link = Link::open(app, "main", x, None).await?;
    let (tx, back) = mpsc::unbounded_channel();
    if far {
        *link.hooks.back.lock().unwrap() = Some(tx);
        link.h
            .tcpip_forward("127.0.0.1", port as u32)
            .await
            .map_err(|_| tr!("Il server non apre la porta {0}: occupata o tunnel non permessi", port))?;
    }
    Ok(Up { t, link, listen, back })
}
impl Up {
    async fn serve(mut self, app: &'static App, id: &str) {
        let (mut all, mut gone, host, port) = (
            JoinSet::new(),
            self.link.gone.clone(),
            s(&self.t, "host").to_string(),
            self.t["port"].as_u64().unwrap_or(0) as u16,
        );
        let dynamic = self.t["kind"] == "dinamico";
        loop {
            tokio::select! {
                _ = gone.changed() => return,
                Some(_) = all.join_next() => {}
                c = async {
                    match &self.listen {
                        Some(l) => l.accept().await,
                        None => std::future::pending().await
                    }
                } => {
                    let Ok((mut k, _)) = c else {
                        sleep(Duration::from_millis(100)).await;
                        continue
                    };
                    let _ = k.set_nodelay(true);
                    let (link, host, me) = (self.link.clone(), host.clone(), id.to_string());
                    all.spawn(async move {
                        if dynamic {
                            let _ = socks(&mut k, |h, p| async move { link.forward(&h, p).await }).await;
                        } else {
                            match link.forward(&host, port).await {
                                Ok(mut c) => {
                                    let _ = copy_bidirectional(&mut k, &mut c).await;
                                }
                                Err(e) => app.tunnels.set(app, &me, |l| l.message = Some(e))
                            }
                        }
                    });
                }
                Some(mut c) = self.back.recv() => {
                    let (host, me) = (host.clone(), id.to_string());
                    all.spawn(async move {
                        match TcpStream::connect((&*host, port)).await {
                            Ok(mut k) => {
                                let _ = k.set_nodelay(true);
                                let _ = copy_bidirectional(&mut c, &mut k).await;
                            }
                            Err(_) => app
                                .tunnels
                                .set(app, &me, |l| l.message = Some(tr!("{0}:{1} non risponde", host, port)))
                        }
                    });
                }
            }
            let n = all.len();
            app.tunnels.set(app, id, |l| l.connections = n)
        }
    }
}

/// Temporary SOCKS5 proxy that goes out through a session's way (browser and S3 behind a bridge or a VPN). It closes
/// when it is dropped. Browsers can't give a password to a SOCKS proxy: instead, it looks at whose program is calling.
/// The other users of the same computer stay out.
pub struct Proxy {
    pub port: u16,
    task: AbortHandle,
}
impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort()
    }
}
pub async fn proxy(way: Arc<Way>) -> Result<Proxy, String> {
    let l = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let task = tokio::spawn(async move {
        let mut all = JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = all.join_next() => {}
                c = l.accept() => {
                    let Ok((mut k, _)) = c else {
                        sleep(Duration::from_millis(100)).await;
                        continue
                    };
                    if !peer::mine(&k) {
                        continue
                    }
                    let _ = k.set_nodelay(true);
                    let way = way.clone();
                    all.spawn(async move {
                        let _ = socks(&mut k, |h, p| async move { way.dial(&h, p).await }).await;
                    });
                }
            }
        }
    })
    .abort_handle();
    Ok(Proxy { port, task })
}
/// Only CONNECT, without a password: it listens only on 127.0.0.1. The tunnels created by the user can be used by all
/// the programs on this computer, as with "ssh -D".
pub async fn socks<S: AsyncRead + AsyncWrite + Unpin, F: Future<Output = Result<Boxed, String>>>(
    k: &mut S,
    dial: impl FnOnce(String, u16) -> F,
) -> std::io::Result<()> {
    let hello = async {
        let n = [k.read_u8().await?, k.read_u8().await?];
        if n[0] != 5 {
            return Ok(None);
        }
        let mut m = vec![0; n[1] as usize];
        k.read_exact(&mut m).await?;
        if !m.contains(&0) {
            k.write_all(&[5, 0xff]).await?;
            return Ok(None);
        }
        k.write_all(&[5, 0]).await?;
        let mut q = [0; 4];
        k.read_exact(&mut q).await?;
        let no = |c: u8| [5, c, 0, 1, 0, 0, 0, 0, 0, 0];
        if q[0] != 5 || q[1] != 1 {
            k.write_all(&no(7)).await?;
            return Ok(None);
        }
        let host = match q[3] {
            1 => {
                let mut b = [0; 4];
                k.read_exact(&mut b).await?;
                std::net::Ipv4Addr::from(b).to_string()
            }
            4 => {
                let mut b = [0; 16];
                k.read_exact(&mut b).await?;
                Ipv6Addr::from(b).to_string()
            }
            3 => {
                let mut b = vec![0; k.read_u8().await? as usize];
                k.read_exact(&mut b).await?;
                b.iter().map(|&c| c as char).collect()
            }
            _ => {
                k.write_all(&no(8)).await?;
                return Ok(None);
            }
        };
        Ok::<_, std::io::Error>(Some((host, k.read_u16().await?)))
    };
    let Some((host, port)) = tokio::time::timeout(Duration::from_secs(20), hello).await.unwrap_or(Ok(None))? else {
        return Ok(());
    };
    match dial(host, port).await {
        Ok(mut c) => {
            k.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            copy_bidirectional(k, &mut c).await.map(|_| ())
        }
        Err(_) => k.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn socks5() {
        let (mut a, mut b) = tokio::io::duplex(999);
        let (c, mut far) = tokio::io::duplex(999);
        let j = tokio::spawn(async move {
            socks(&mut b, |h, p| async move {
                assert_eq!((&*h, p), ("pve.lan", 8006));
                Ok(Box::new(c) as Boxed)
            })
            .await
        });
        a.write_all(b"\x05\x01\x00\x05\x01\x00\x03\x07pve.lan\x1f\x46ciao").await.unwrap();
        let mut r = [0; 12];
        a.read_exact(&mut r).await.unwrap();
        assert_eq!(r[..4], [5, 0, 5, 0]);
        let mut t = [0; 4];
        far.read_exact(&mut t).await.unwrap();
        assert_eq!(&t, b"ciao");
        drop(a);
        drop(far);
        let _ = j.await;
        let (mut a, mut b) = tokio::io::duplex(99);
        a.write_all(&[5, 1, 2]).await.unwrap();
        socks(&mut b, |_, _| async { Err(String::new()) }).await.unwrap();
        let mut r = [0; 2];
        a.read_exact(&mut r).await.unwrap();
        assert_eq!(r, [5, 0xff]);
    }
}
