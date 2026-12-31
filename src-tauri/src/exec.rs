//! One-off commands in a tab's connection, outside the terminal: used by the panels for Proxmox, containers and disks.
//! Nothing is left on the server.
use crate::{
    app::App,
    mon::Shut,
    risk::{classify, hidden, redact},
    ssh::{Link, s},
    term::Tab,
    tr,
};
use fancy_regex::Regex;
use russh::ChannelMsg;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, LazyLock, atomic::Ordering::SeqCst},
    time::Duration,
};
use tokio::{net::UdpSocket, time::timeout};

/// The most a command can answer: the rest is discarded.
const ROOM: usize = 4 << 20;
pub struct Out {
    code: Option<u32>,
    out: Vec<u8>,
    err: Vec<u8>,
}
impl Out {
    /// Did the job fail? Proxmox's end well even when they don't succeed: the script writes the real outcome in the
    /// "@@esito" line.
    fn failed(&self) -> bool {
        self.code != Some(0)
            || String::from_utf8_lossy(&self.out).lines().filter_map(|l| l.strip_prefix("@@esito ")).any(|l| {
                serde_json::from_str::<Value>(l)
                    .is_ok_and(|v| v["exitstatus"].as_str().is_some_and(|x| x != "OK" && !x.starts_with("WARNINGS")))
            })
    }
    fn json(&self) -> Value {
        json!({
            "code": self.code,
            "out": String::from_utf8_lossy(&self.out),
            "err": String::from_utf8_lossy(&self.err),
        })
    }
}
/// The script goes in through the standard input of `sh`: it works with any login shell, without quotes to protect.
pub async fn run(link: &Link, script: String, secs: u64) -> Result<Out, String> {
    let go = async {
        let e = |_| tr!("Il server non accetta altri comandi in questa connessione");
        let ch = timeout(Duration::from_secs(20), link.h.channel_open_session())
            .await
            .map_err(|_| tr!("Il server non risponde"))?
            .map_err(e)?;
        let (mut r, w) = ch.split();
        let w = Shut(Some(w));
        let c = w.0.as_ref().unwrap();
        c.exec(false, "sh").await.map_err(e)?;
        c.data_bytes(script.into_bytes()).await.map_err(e)?;
        let _ = c.eof().await;
        let mut o = Out { code: None, out: vec![], err: vec![] };
        while let Some(m) = r.wait().await {
            match m {
                ChannelMsg::Data { data } => {
                    let n = data.len().min(ROOM - o.out.len());
                    o.out.extend_from_slice(&data[..n])
                }
                ChannelMsg::ExtendedData { data, .. } => {
                    let n = data.len().min(ROOM - o.err.len());
                    o.err.extend_from_slice(&data[..n])
                }
                ChannelMsg::ExitStatus { exit_status } => o.code = Some(exit_status),
                ChannelMsg::Failure => return Err(tr!("Il server non accetta altri comandi in questa connessione")),
                ChannelMsg::Close => break,
                _ => {}
            }
        }
        Ok(o)
    };
    timeout(Duration::from_secs(secs.clamp(5, 1800)), go).await.unwrap_or_else(|_| {
        Err(tr!("Il server non ha ancora risposto: il lavoro può essere ancora in corso, ricontrolla fra poco"))
    })
}
fn link(t: &Tab) -> Result<Arc<Link>, String> {
    t.link.clone().filter(|_| t.kind == "ssh" && t.alive.load(SeqCst)).ok_or_else(|| tr!("Sessione disconnessa"))
}
/// Only reads: no questions and no log.
pub async fn read(t: &Tab, script: &str, secs: u64) -> Result<Value, String> {
    Ok(run(&*link(t)?, script.into(), secs).await?.json())
}
static MODELS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../engine/data/panels.json")).expect("modelli"));
fn fill_template(k: &str, x: &str) -> String {
    s(&MODELS, k).replace("@@QUI@@", x)
}
/// The panels' only actions. Says which template is needed and whether it can be done without asking (turning on and
/// taking a snapshot).
fn action_template(cmd: &str) -> Option<(&'static str, bool)> {
    static R: LazyLock<[(Regex, &str, bool); 4]> = LazyLock::new(|| {
        let c = |t: &str| Regex::new(t).expect("azione");
        let g = r"/nodes/[A-Za-z0-9_.-]+/(qemu|lxc)/[0-9]+";
        let w = r"'([^']|'\\'')*'";
        [
            (c(r"^docker start [A-Za-z0-9_][A-Za-z0-9_.-]*\z"), "docker", true),
            (c(r"^docker (stop|restart) [A-Za-z0-9_][A-Za-z0-9_.-]*\z"), "docker", false),
            (
                c(&format!(r"^pvesh create {g}/(status/start|snapshot --snapname {w}( --description {w})?)\z")),
                "task",
                true,
            ),
            (
                c(&format!(
                    r"^pvesh (create {g}/(status/(shutdown|reboot|stop)|snapshot/[A-Za-z][A-Za-z0-9_-]*/rollback)|delete {g}/snapshot/[A-Za-z][A-Za-z0-9_-]*)\z"
                )),
                "task",
                false,
            ),
        ]
    });
    R.iter().find(|(r, _, _)| r.is_match(cmd).unwrap_or(false)).map(|(_, k, free)| (*k, *free))
}
/// Changes something: if there is a title it asks first, then writes it in the log, then runs it. Empty = the user said
/// no.
pub async fn run_action(app: &'static App, t: &Tab, v: &Value) -> Result<Value, String> {
    let (cmd, log) = (s(v, "cmd"), s(v, "log"));
    let l = link(t)?;
    // What is approved and logged must be what runs: the script is built here, from the command alone.
    let (kind, free) =
        action_template(cmd).filter(|_| !log.is_empty() && !hidden(cmd)).ok_or_else(crate::app::invalid)?;
    if !free && !v["title"].is_string() {
        return Err(crate::app::invalid());
    }
    let script = fill_template(kind, cmd);
    if let Some(title) = v["title"].as_str()
        && !app
            .confirm(
                title.into(),
                format!("{}\n\n{}\n{cmd}", s(v, "text"), t.host),
                s(v, "ok").into(),
                v["danger"] == true,
            )
            .await
    {
        return Ok(Value::Null);
    }
    let row = |x: String| {
        app.audit.add(
            json!({ "client": "utente", "host": t.host, "action": x, "command": redact(cmd), "risk": classify(cmd) }),
        )
    };
    row(log.into());
    let r = run(&l, script, v["secs"].as_u64().unwrap_or(120)).await;
    if r.as_ref().map_or(true, Out::failed) {
        row(format!("{log}: non riuscito"))
    }
    Ok(r?.json())
}

// ---------- turning on from the network ----------
/// "aa:bb:cc:dd:ee:ff", with or without separators. Empty, or all 00 or ff, isn't a network card.
pub fn mac(t: &str) -> Option<[u8; 6]> {
    let h: String = t.chars().filter(|c| !matches!(c, ':' | '-' | '.' | ' ')).collect();
    if h.len() != 12 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut m = [0; 6];
    for (i, b) in m.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()?
    }
    (m != [0; 6] && m != [255; 6]).then_some(m)
}
pub fn mac_text(m: [u8; 6]) -> String {
    m.map(|b| format!("{b:02x}")).join(":")
}
fn magic_packet(m: [u8; 6]) -> Vec<u8> {
    let mut p = vec![255; 6];
    for _ in 0..16 {
        p.extend(m)
    }
    p
}
/// Turns on a machine that is off. The signal doesn't leave its network: with a bridge server, that one sends it.
pub async fn wake(app: &'static App, id: &str) -> Result<(), String> {
    let x = app.store.get_as(id, "session").ok_or_else(|| tr!("Sessione non trovata"))?;
    let m = mac(s(&x, "mac")).ok_or_else(|| tr!("Scrivi l'indirizzo MAC nella sessione"))?;
    if let Some(j) = x["jumpId"].as_str() {
        let j = app.store.get_as(j, "session").ok_or_else(|| tr!("Il server ponte non esiste più"))?;
        let l = Link::open(app, "main", j.clone(), x["vpnId"].as_str()).await?;
        let o = run(&l, fill_template("wake", &mac_text(m)), 30).await;
        l.close().await;
        let o = o?;
        if !o.failed() {
            return Ok(());
        }
        let e = String::from_utf8_lossy(&o.err);
        return Err(tr!(
            "{0} non è riuscito a mandare il segnale: {1}",
            s(&j, "name"),
            e.lines().find(|l| !l.trim().is_empty()).unwrap_or("?")
        ));
    }
    let host = timeout(Duration::from_secs(5), tokio::net::lookup_host((s(&x, "host"), 9)))
        .await
        .ok()
        .and_then(Result::ok)
        .and_then(|l| {
            l.filter_map(|a| match a.ip() {
                IpAddr::V4(v) => Some(v),
                IpAddr::V6(_) => None,
            })
            .next()
        });
    broadcast(&magic_packet(m), host, 9).await.map_err(|e| tr!("Il segnale non è partito: {0}", e))
}
/// To the whole network of this PC and to the server's. The right network card is the one the server is reached from:
/// otherwise Windows uses only the main one.
async fn broadcast(p: &[u8], host: Option<Ipv4Addr>, port: u16) -> std::io::Result<()> {
    let mut from = Ipv4Addr::UNSPECIFIED;
    let mut to = vec![Ipv4Addr::BROADCAST];
    if let Some(h) = host {
        let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        if probe.connect((h, 9)).await.is_ok()
            && let Ok(SocketAddr::V4(a)) = probe.local_addr()
        {
            from = *a.ip()
        }
        let [a, b, c, _] = h.octets();
        to.push(Ipv4Addr::new(a, b, c, 255))
    }
    let k = UdpSocket::bind((from, 0)).await?;
    k.set_broadcast(true)?;
    let mut sent = Err(std::io::ErrorKind::NetworkUnreachable.into());
    // A UDP packet can get lost: three are sent.
    for i in 0..3 {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(120)).await
        }
        for t in &to {
            let r = k.send_to(p, (*t, port)).await.map(|_| ());
            if sent.is_err() {
                sent = r
            }
        }
    }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_actions() {
        for (c, x) in [
            ("docker start web", ("docker", true)),
            ("docker stop web-1.a", ("docker", false)),
            ("pvesh create /nodes/pve/lxc/101/status/start", ("task", true)),
            ("pvesh create /nodes/pve/qemu/9/status/stop", ("task", false)),
            ("pvesh create /nodes/pve/lxc/1/snapshot --snapname 'a' --description 'l'\\''altro; x'", ("task", true)),
            ("pvesh create /nodes/pve/lxc/1/snapshot/a-1/rollback", ("task", false)),
            ("pvesh delete /nodes/pve/lxc/1/snapshot/a", ("task", false)),
        ] {
            assert_eq!(action_template(c), Some(x), "{c}")
        }
        for c in [
            "",
            "ls",
            "docker rm web",
            "docker start web; ls",
            "docker start web\nls",
            "docker start web\n",
            "docker start $(x)",
            "pvesh delete /nodes/pve/lxc/1",
            "pvesh create /nodes/pve/lxc/1/snapshot --snapname 'a'; ls",
            "pvesh create /nodes/pve/lxc/1/snapshot --snapname 'a'x'b'",
            "pvesh create /nodes/p v/lxc/1/status/start",
        ] {
            assert_eq!(action_template(c), None, "{c}")
        }
        assert!(
            fill_template("docker", "docker start web").contains("\ndocker start web\n")
                && fill_template("task", "pvesh x").contains("$R pvesh x 2>&1")
                && fill_template("wake", "aa:bb").contains("m='aa:bb'\n")
        );
    }
    #[test]
    fn mac_addresses() {
        let m = mac("AA-bb:cc.dd ee0f").unwrap();
        assert_eq!(mac_text(m), "aa:bb:cc:dd:ee:0f");
        for t in [
            "",
            "aa:bb",
            "gg:bb:cc:dd:ee:ff",
            "00:00:00:00:00:00",
            "ff-ff-ff-ff-ff-ff",
            "aa:bb:cc:dd:ee:ff:00",
            "èèèèèè",
        ] {
            assert!(mac(t).is_none(), "{t}")
        }
        let p = magic_packet(m);
        assert_eq!((p.len(), &p[..8], &p[96..]), (102, &[255, 255, 255, 255, 255, 255, 0xaa, 0xbb][..], &m[..]));
    }
    #[test]
    fn job_results() {
        let o = |code, t: &str| Out { code, out: t.into(), err: vec![] };
        assert!(!o(Some(0), "ciao").failed() && o(Some(1), "").failed() && o(None, "").failed());
        assert!(
            !o(Some(0), "x\n@@esito {\"exitstatus\":\"OK\"}\n").failed()
                && !o(Some(0), "@@esito {\"exitstatus\":\"WARNINGS: 1\"}").failed()
                && o(Some(0), "x\n@@esito {\"exitstatus\":\"can't lock file\"}").failed()
        );
    }
    #[tokio::test]
    async fn signal_on_the_network() {
        let r = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.unwrap();
        let port = r.local_addr().unwrap().port();
        if broadcast(&magic_packet([1, 2, 3, 4, 5, 6]), Some(Ipv4Addr::LOCALHOST), port).await.is_err() {
            return;
        }
        let mut b = [0; 200];
        let n = timeout(Duration::from_secs(3), r.recv(&mut b)).await.unwrap().unwrap();
        assert_eq!((n, &b[..12]), (102, &[255, 255, 255, 255, 255, 255, 1, 2, 3, 4, 5, 6][..]))
    }
}
