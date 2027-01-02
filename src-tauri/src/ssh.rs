//! SSH connections: server identity, sign-in, bridge servers.
use crate::{
    app::{App, Q},
    cert::{self, Cas},
    ident, stepca, tr, trace,
    vpn::{self, Route},
    x11::X11,
};
use russh::{
    AlgorithmKind, Channel, ChannelOpenFailure, MethodKind, MethodSet, Preferred, cipher,
    client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse as Kbd},
    kex,
    keys::{
        Algorithm, Certificate, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
        agent::{AgentIdentity, client::AgentClient},
        decode_secret_key,
        ssh_key::Fingerprint,
    },
    mac,
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::time::Instant;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::{mpsc, watch},
};

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
pub type Boxed = Box<dyn Stream>;

pub fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// Saves the accepted identity.
pub fn remember(app: &App, x: &Value, fp: &str) {
    if app.store.status() == "aperto"
        && let Err(e) =
            app.put(vec![json!({ "id": ident::own_id(x), "type": "hostkey", "updatedAt": 0, "fingerprint": fp })])
    {
        app.send(
            "main",
            "notice",
            json!({
                "message": tr!("L'identità di {0} non è stata salvata: la prossima volta sarà chiesta di nuovo. {1}", s(x, "name"), e),
                "bad": true,
            }),
        )
    }
}
/// Checks the server's identity at the first access and locks it for the next ones (SSH and RDP).
pub async fn trust(app: &App, win: &str, x: &Value, fp: &str, what: &str) -> bool {
    trust_but(app, win, x, fp, what, None).await
}
/// The same, with something to say first if there is a question; `true` = it is alarming.
async fn trust_but(app: &App, win: &str, x: &Value, fp: &str, what: &str, doubt: Option<(String, bool)>) -> bool {
    let id = ident::own_id(x);
    let save = || remember(app, x, fp);
    let known = ident::known(app, x);
    let old = known.as_deref();
    if old == Some(fp) {
        if app.store.get(&id).is_none() {
            save()
        }
        return true;
    }
    let label = &label(x);
    let mut c = what.chars();
    let up = c.next().map_or(String::new(), |x| x.to_uppercase().to_string()) + c.as_str();
    let q = match old {
        Some(old) => Q {
            title: tr!("ATTENZIONE: {0} di {1} è cambiata", what, label),
            danger: true,
            ok: tr!("Accetta la nuova identità"),
            text: Some(tr!(
                "Potrebbe rispondere qualcun altro al posto del server: se accetti, riceve la tua password.\n\nAccetta solo se sai perché è cambiata (server reinstallato o certificato rifatto da te o da chi lo gestisce). Se non lo sai, annulla e chiedi.\n\nPrima: {0}\nAdesso: {1}",
                old,
                fp
            )),
            ..Q::default()
        },
        None => Q {
            title: tr!("Prima connessione a {0}", label),
            ok: tr!("Mi fido, continua"),
            text: Some(tr!("{0}:\n{1}\n\nSe puoi, confrontala con quella del server.", up, fp)),
            ..Q::default()
        },
    };
    // Same address and same identity as a server saved elsewhere: usually it means that that one is answering, not this
    // one.
    let q = match ident::twin(app, x, fp) {
        Some(n) => Q {
            danger: true,
            text: Some(
                tr!(
                    "ATTENZIONE: sta rispondendo il server già salvato come \"{0}\". Se \"{1}\" è un altro server, annulla: sei nella rete sbagliata.",
                    n,
                    s(x, "name")
                ) + "\n\n"
                    + q.text.as_deref().unwrap_or(""),
            ),
            ..q
        },
        None => q,
    };
    let q = match doubt {
        Some((t, red)) => Q { danger: q.danger || red, text: Some(t + "\n\n" + q.text.as_deref().unwrap_or("")), ..q },
        None => q,
    };
    if app.ask(win, q).await.is_none() {
        return false;
    }
    save();
    // Confirmed by hand: a CA has to ask again before another key takes its place.
    if ident::level(app, x).as_deref() == Some("ca") {
        ident::set_level(app, x, "a mano")
    }
    true
}

/// Channels the server may open towards us: only those asked for (X11 windows, tunnels from the server).
#[derive(Default)]
pub struct Hooks {
    pub x11: Mutex<Option<Arc<X11>>>,
    pub back: Mutex<Option<mpsc::UnboundedSender<Boxed>>>,
}
pub struct Client {
    app: &'static App,
    win: String,
    x: Value,
    cas: Cas,
    /// What is wrong with the certificate the server sent.
    odd: Arc<Mutex<Option<String>>>,
    /// The server's identity got as far as here.
    seen: Arc<AtomicBool>,
    hooks: Arc<Hooks>,
    _alive: watch::Sender<()>,
}
impl Client {
    /// Once accepted through a CA, that is what counts for this server. The fingerprint isn't saved: versions without CAs
    /// may see another key of the same server and would raise a false alarm.
    async fn trust_ca(&self, fp: &str) -> bool {
        let (app, x) = (self.app, &self.x);
        // Two customers can have certificates from the same CA: if this is a server saved elsewhere, the question is the
        // usual one, and so is what is remembered.
        if ident::twin(app, x, fp).is_some() {
            if !trust_but(app, &self.win, x, fp, &tr!("la chiave SSH"), None).await {
                return false;
            }
        } else if let Some(old) = ident::known(app, x).filter(|k| k != fp) {
            if !self.had_certificate() {
                let q = Q {
                    title: tr!("La CA \"{0}\" garantisce per {1}, ma la chiave è cambiata", self.cas.names, label(x)),
                    danger: true,
                    ok: tr!("Mi fido, continua"),
                    text: Some(tr!(
                        "Se accetti, per questo server conta da ora in poi la CA. Se non ti aspettavi un certificato, annulla: potresti essere nella rete sbagliata.\n\nPrima: {0}\nAdesso: {1}",
                        old,
                        fp
                    )),
                    ..Q::default()
                };
                if app.ask(&self.win, q).await.is_none() {
                    return false;
                }
            }
            // Perhaps the key was changed because someone had stolen it.
            ident::only(app, x, fp);
        }
        ident::set_level(app, x, "ca");
        true
    }
    fn had_certificate(&self) -> bool {
        ident::level(self.app, &self.x).as_deref() == Some("ca")
    }
    /// The server showed a plain key: whoever is in the middle can always do that. So where a CA covers it, it is said.
    fn doubt(&self) -> Option<(String, bool)> {
        if self.cas.names.is_empty() {
            return self.cas.unsure.clone().map(|t| (t, false));
        }
        let why = match &*self.odd.lock().unwrap() {
            Some(e) => tr!("quello che ha mandato non vale: {0}", e),
            None => tr!("non ne ha mandato nessuno"),
        };
        let mut t = tr!(
            "ATTENZIONE: {0} dovrebbe presentarsi con un certificato della CA \"{1}\", ma {2}. Potrebbe rispondere qualcun altro al posto del server: se non sai perché, annulla.",
            label(&self.x),
            self.cas.names,
            why
        );
        if self.had_certificate() {
            t = t + " " + &tr!("Le altre volte ne aveva uno valido.")
        }
        trace::note("certificato", &t);
        Some((t, true))
    }
}
impl client::Handler for Client {
    type Error = russh::Error;
    async fn check_server_key(&mut self, k: &PublicKeyOrCertificate) -> Result<bool, russh::Error> {
        self.seen.store(true, SeqCst);
        match k {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                let fp = key.fingerprint(HashAlg::Sha256).to_string();
                Ok(trust_but(self.app, &self.win, &self.x, &fp, &tr!("la chiave SSH"), self.doubt()).await)
            }
            PublicKeyOrCertificate::Certificate(c) => match cert::vouched(c, &self.cas.keys, s(&self.x, "host")) {
                Ok(()) => Ok(self.trust_ca(&c.public_key().fingerprint(HashAlg::Sha256).to_string()).await),
                Err(e) => {
                    *self.odd.lock().unwrap() = Some(e);
                    Ok(false)
                }
            },
        }
    }
    async fn server_channel_open_x11(
        &mut self,
        c: Channel<client::Msg>,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), russh::Error> {
        let x = self.hooks.x11.lock().unwrap().clone();
        match x {
            Some(x) => {
                reply.accept().await;
                tokio::spawn(x.serve(Box::new(c.into_stream())));
            }
            None => reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await,
        }
        Ok(())
    }
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        c: Channel<client::Msg>,
        _: &str,
        _: u32,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), russh::Error> {
        let t = self.hooks.back.lock().unwrap().clone();
        match t {
            Some(t) => {
                reply.accept().await;
                let _ = t.send(Box::new(c.into_stream()));
            }
            None => reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await,
        }
        Ok(())
    }
}

/// Normally no SHA-1 and no CBC. With "legacy" the old devices' ciphers are added at the end.
/// OpenSSH's hybrid post-quantum exchanges come first, ML-KEM and sntrup761, always together with X25519: whoever does not
/// know them stays on the classic ones. With `pqc` also those with the NIST curves.
/// `certs` only for a server that a CA covers: certificates come first, so another key than the usual one would show up.
fn config(legacy: bool, pqc: bool, certs: bool) -> Arc<client::Config> {
    let mut p = Preferred::DEFAULT;
    let (mut kx, mut key, mut ci, mut mc) = (p.kex.to_vec(), p.key.to_vec(), p.cipher.to_vec(), p.mac.to_vec());
    ci.push(cipher::AES_128_GCM);
    kx.extend([kex::ECDH_SHA2_NISTP256, kex::ECDH_SHA2_NISTP384, kex::ECDH_SHA2_NISTP521]);
    if pqc {
        let i = kx.iter().position(|k| *k == kex::CURVE25519).unwrap_or(0);
        kx.splice(i..i, [kex::MLKEM768NISTP256_SHA256, kex::MLKEM1024NISTP384_SHA384]);
    }
    if legacy {
        kx.extend([kex::DH_GEX_SHA1, kex::DH_G14_SHA1, kex::DH_G1_SHA1]);
        ci.extend([cipher::AES_256_CBC, cipher::AES_192_CBC, cipher::AES_128_CBC, cipher::TRIPLE_DES_CBC]);
        mc.extend([mac::HMAC_SHA1_ETM, mac::HMAC_SHA1]);
    } else {
        key.retain(|a| !matches!(a, Algorithm::Rsa { hash: None }))
    }
    p.kex = Cow::Owned(kx);
    p.key = Cow::Owned(key);
    if certs {
        p.host_key_certificates = p.key.clone()
    }
    p.cipher = Cow::Owned(ci);
    p.mac = Cow::Owned(mc);
    Arc::new(client::Config {
        preferred: p,
        nodelay: true,
        keepalive_interval: Some(Duration::from_secs(20)),
        keepalive_max: 4,
        ..Default::default()
    })
}

pub fn explain_io(e: &std::io::Error, label: &str) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        ConnectionRefused => tr!("{0} rifiuta la connessione: servizio spento o porta sbagliata", label),
        TimedOut | HostUnreachable | NetworkUnreachable => tr!("{0} non risponde: controlla rete o VPN", label),
        _ if e.raw_os_error().is_none() && e.to_string().contains("lookup")
            || matches!(e.raw_os_error(), Some(11001..=11004)) =>
        {
            tr!("Nome non trovato: {0}", label)
        }
        _ => e.to_string(),
    }
}
/// The server has no plain key to show. The certificates with ML-DSA have shorter names than the others.
fn only_certificates(e: &russh::Error) -> bool {
    matches!(e, russh::Error::NoCommonAlgo { kind: AlgorithmKind::Key, theirs, .. }
        if theirs.iter().all(|t| t.contains("-cert-v01@") || t.ends_with("-cert")))
}
fn explain(e: russh::Error, label: &str) -> String {
    match e {
        russh::Error::IO(e) => explain_io(&e, label),
        e if only_certificates(&e) => tr!(
            "{0} si presenta solo con un certificato: aggiungi la sua CA nelle impostazioni, in \"CA dei server\"",
            label
        ),
        russh::Error::NoCommonAlgo { .. } => tr!(
            "{0} usa solo cifrature superate. Se è un apparato vecchio, attiva \"Permetti cifrature vecchie\" nella sessione",
            label
        ),
        russh::Error::UnknownKey => tr!("Identità di {0} non accettata", label),
        russh::Error::HUP | russh::Error::Disconnect => tr!("Connessione chiusa dal server"),
        russh::Error::ConnectionTimeout | russh::Error::KeepaliveTimeout | russh::Error::InactivityTimeout => {
            tr!("{0} non risponde: controlla rete o VPN", label)
        }
        e => e.to_string(),
    }
}
pub async fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    reach(host, port, Duration::from_secs(15)).await.map_err(|e| explain_io(&e, &format!("{host}:{port}")))
}
async fn reach(host: &str, port: u16, wait: Duration) -> std::io::Result<TcpStream> {
    let c = tokio::time::timeout(wait, TcpStream::connect((host.trim_matches(['[', ']']), port)))
        .await
        .unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()));
    if let Err(e) = &c {
        trace::note("rete", &format!("{host}:{port} non raggiunto: {e}"))
    }
    let c = c?;
    let _ = c.set_nodelay(true);
    Ok(c)
}
/// OpenVPN says it is connected a few seconds before Windows really uses the new address, routes and names. An attempt
/// started too early stays on the wrong network: in those seconds new ones are made, longer and longer.
async fn connect_patiently(up: Instant, host: &str, port: u16) -> Result<TcpStream, String> {
    let mut wait = 2;
    loop {
        let e = match reach(host, port, Duration::from_secs(wait)).await {
            Ok(c) => {
                trace::note(
                    "rete",
                    &format!("{host}:{port} raggiunto {:.1} s dopo l'accensione della VPN", up.elapsed().as_secs_f32()),
                );
                return Ok(c);
            }
            Err(e) => e,
        };
        // A closed port answers at once and stays closed: no point insisting for long.
        if up.elapsed() > if e.kind() == std::io::ErrorKind::ConnectionRefused { SETTLE / 3 } else { SETTLE } {
            return Err(explain_io(&e, &format!("{host}:{port}")));
        }
        if e.kind() == std::io::ErrorKind::TimedOut {
            wait = (wait + 2).min(10)
        } else {
            vpn::forget_names().await;
            tokio::time::sleep(Duration::from_millis(700)).await
        }
    }
}
const SETTLE: Duration = Duration::from_secs(25);

/// SSH connection with its bridge servers. `gone` tells when it drops; the VPN stays in use as long as the connection
/// lives.
pub struct Link {
    pub h: Arc<Handle<Client>>,
    hops: Vec<Arc<Handle<Client>>>,
    pub hooks: Arc<Hooks>,
    pub gone: watch::Receiver<()>,
    /// Where it leads, as `ident::target` says.
    pub place: String,
    _vpn: Option<vpn::Use>,
}
impl Drop for Link {
    fn drop(&mut self) {
        let l: Vec<_> = std::iter::once(&self.h).chain(self.hops.iter().rev()).cloned().collect();
        tauri::async_runtime::spawn(async move { bye(l).await });
    }
}
async fn bye(l: Vec<Arc<Handle<Client>>>) {
    for h in l {
        let _ = h.disconnect(russh::Disconnect::ByApplication, "", "").await;
    }
}
/// Turns on the session's VPN, if it has one and if it is really needed.
pub async fn vpn_for(app: &'static App, win: &str, id: Option<&str>, to: &Value) -> Result<Option<vpn::Use>, String> {
    let Some(v) = id else { return Ok(None) };
    if !app.vpns.up(v)
        && app.store.get_as(v, "vpn").is_some_and(|x| x["always"] != true)
        && reachable_without_vpn(app, to).await
    {
        trace::note("vpn", "non serve: il server risponde già");
        return Ok(None);
    }
    vpn::acquire(app, win, v).await.map(Some)
}
/// Can the server already be reached without a VPN? It isn't enough that someone answers: in another network the same
/// address may belong to a stranger. It counts only if the identity is the one already saved for this session, and that
/// is checked before sending a user name or a password. Whoever has no identity goes through the VPN. If there is only a
/// CA, it has to have vouched for this server already.
async fn reachable_without_vpn(app: &'static App, x: &Value) -> bool {
    let (host, port, ssh) = (
        s(x, "host"),
        x["port"].as_u64().unwrap_or(if s(x, "kind") == "rdp" { 3389 } else { 22 }) as u16,
        matches!(s(x, "kind"), "ssh" | "sftp" | "mosh"),
    );
    if !ssh && s(x, "kind") != "rdp" {
        return false;
    }
    let known = ident::known(app, x);
    let by_ca = ssh && known.is_none() && ident::level(app, x).as_deref() == Some("ca");
    let cas = if by_ca { cert::cas(app, x).keys } else { vec![] };
    if known.is_none() && cas.is_empty() {
        return false;
    }
    let Ok(Ok(c)) = tokio::time::timeout(Duration::from_millis(1500), tcp(host, port)).await else { return false };
    let sock: Boxed = Box::new(c);
    let look = async {
        if ssh {
            let same = Arc::new(AtomicBool::new(false));
            let conf = config(x["legacy"] == true, app.pqc(), !cas.is_empty());
            let _ =
                client::connect_stream(conf, sock, Look { app, x: x.clone(), known, cas, same: same.clone() }).await;
            same.load(SeqCst)
        } else {
            let seen = crate::rdp::identity(sock, host, port, app.pqc(), x["legacy"] == true).await;
            seen.is_some_and(|f| known == Some(f))
        }
    };
    // An old Windows takes several attempts, and the first may make Schannel look for the certificate's chain.
    let patience = Duration::from_secs(if !ssh && x["legacy"] == true { 20 } else { 4 });
    tokio::time::timeout(patience, look).await.unwrap_or(false)
}
/// Looks at the server's key and closes at once.
struct Look {
    app: &'static App,
    x: Value,
    known: Option<String>,
    cas: Vec<Fingerprint>,
    same: Arc<AtomicBool>,
}
impl client::Handler for Look {
    type Error = russh::Error;
    async fn check_server_key(&mut self, k: &PublicKeyOrCertificate) -> Result<bool, russh::Error> {
        let same = match k {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                self.known == Some(key.fingerprint(HashAlg::Sha256).to_string())
            }
            PublicKeyOrCertificate::Certificate(c) => {
                let fp = c.public_key().fingerprint(HashAlg::Sha256).to_string();
                cert::vouched(c, &self.cas, s(&self.x, "host")).is_ok() && ident::twin(self.app, &self.x, &fp).is_none()
            }
        };
        self.same.store(same, SeqCst);
        Ok(false)
    }
}
/// The way to a server that doesn't speak SSH: direct, inside a VPN or through a bridge server.
pub struct Way {
    link: Option<Arc<Link>>,
    vpn: Option<vpn::Use>,
}
impl Way {
    #[cfg(test)]
    pub fn straight() -> Self {
        Self { link: None, vpn: None }
    }
    pub async fn open(app: &'static App, win: &str, x: &Value) -> Result<Way, String> {
        let link = match x["jumpId"].as_str() {
            Some(j) => Some(
                Link::open(
                    app,
                    win,
                    app.store.get_as(j, "session").ok_or_else(|| tr!("Il server ponte non esiste più"))?,
                    x["vpnId"].as_str(),
                )
                .await?,
            ),
            None => None,
        };
        let vpn = if link.is_none() { vpn_for(app, win, x["vpnId"].as_str(), x).await? } else { None };
        note_opening(x, link.is_some(), vpn.is_some());
        Ok(Way { link, vpn })
    }
    pub async fn vpn(app: &'static App, win: &str, id: &str) -> Result<Way, String> {
        Ok(Way { link: None, vpn: Some(vpn::acquire(app, win, id).await?) })
    }
    pub async fn dial(&self, host: &str, port: u16) -> Result<Boxed, String> {
        match &self.link {
            Some(l) => l.forward(host, port).await,
            None => first_hop(&self.vpn, host, port).await,
        }
    }
    /// Is the server reached from this PC's network? With a bridge or with WireGuard it isn't: only TCP opened by
    /// Plancia goes through there.
    pub fn system(&self) -> bool {
        self.link.is_none() && !matches!(self.vpn.as_ref().map(|v| &*v.route), Some(Route::Proxy(_) | Route::Mesh(_)))
    }
    /// The VPN has been on for so little that an error may depend on it.
    pub fn vpn_just_started(&self) -> bool {
        self.link.is_none()
            && matches!(self.vpn.as_ref().map(|v| &*v.route), Some(Route::System(up)) if up.elapsed() < SETTLE)
    }
    /// No bridge and no VPN.
    pub fn is_direct(&self) -> bool {
        self.link.is_none() && self.vpn.is_none()
    }
}
fn note_opening(x: &Value, jump: bool, vpn: bool) {
    trace::note(
        "sessione",
        &format!(
            "{} {}:{}{}{}",
            s(x, "kind"),
            s(x, "host"),
            x["port"],
            if jump { ", da un ponte" } else { "" },
            if vpn { ", con VPN" } else { "" }
        ),
    )
}
/// First stretch towards a server: direct or inside the VPN.
pub async fn first_hop(v: &Option<vpn::Use>, host: &str, port: u16) -> Result<Boxed, String> {
    match v.as_ref().map(|v| &*v.route) {
        Some(Route::Proxy(p)) => p.dial(host, port).await,
        Some(Route::Mesh(m)) => m.dial(host, port).await,
        Some(Route::System(up)) if up.elapsed() < SETTLE => Ok(Box::new(connect_patiently(*up, host, port).await?)),
        _ => Ok(Box::new(tcp(host, port).await?)),
    }
}
impl Link {
    pub async fn open(app: &'static App, win: &str, session: Value, vpn: Option<&str>) -> Result<Arc<Link>, String> {
        let (place, own) = (ident::target(&session), session["vpnId"].as_str().map(String::from));
        let mut chain = vec![session];
        while let Some(j) = chain[0]["jumpId"].as_str().map(String::from) {
            let next = app
                .store
                .get_as(&j, "session")
                .filter(|x| x["kind"] == "ssh")
                .ok_or_else(|| tr!("Il server ponte di \"{0}\" non esiste più", s(&chain[0], "name")))?;
            if chain.len() > 5 || chain.iter().any(|c| c["id"] == next["id"]) {
                return Err(tr!("I server ponte formano un giro infinito"));
            }
            chain.insert(0, next);
        }
        let vpn_id = chain[0]["vpnId"].as_str().or(own.as_deref()).or(vpn);
        let vpn = vpn_for(app, win, vpn_id, &chain[0]).await?;
        note_opening(chain.last().unwrap(), chain.len() > 1, vpn.is_some());
        let hooks = Arc::new(Hooks::default());
        let mut hops: Vec<Arc<Handle<Client>>> = vec![];
        let mut gone = None;
        for hop in &chain {
            let (host, port) = (s(hop, "host"), hop["port"].as_u64().unwrap_or(22) as u16);
            let (mut cas, odd) = (cert::cas(app, hop), Arc::<Mutex<Option<String>>>::default());
            let mut given = None;
            let h = loop {
                let sock: Boxed = match hops.last() {
                    None => first_hop(&vpn, host, port).await?,
                    Some(h) => forward(h, host, port).await?,
                };
                let (tx, rx) = watch::channel(());
                gone = Some(rx);
                let handler = Client {
                    app,
                    win: win.into(),
                    x: hop.clone(),
                    cas: cas.clone(),
                    odd: odd.clone(),
                    seen: Arc::default(),
                    // Only the destination server may open channels towards this PC (tunnels, windows): a bridge may not.
                    hooks: if hops.len() + 1 == chain.len() { hooks.clone() } else { Arc::default() },
                    _alive: tx,
                };
                match connect(app, win, hop, sock, handler, given.as_ref()).await {
                    Ok(h) => break h,
                    // The server is there and it is the right one: only now is it worth asking for a password, and with
                    // the connection closed, because servers don't wait long for a sign-in.
                    Err(Stop::Certificate(user)) => {
                        let c = stepca::certificate(app, win, hop, &user, vpn_id).await?;
                        given = Some((user, c))
                    }
                    // A certificate that isn't valid: once more without asking for one, so that the server shows the
                    // same key as always.
                    Err(Stop::Error(_)) if !cas.keys.is_empty() && odd.lock().unwrap().is_some() => cas.keys.clear(),
                    Err(Stop::Error(e)) => return Err(e),
                }
            };
            hops.push(Arc::new(h));
        }
        let h = hops.pop().unwrap();
        Ok(Arc::new(Link { h, hops, hooks, gone: gone.unwrap(), place, _vpn: vpn }))
    }
    pub async fn forward(&self, host: &str, port: u16) -> Result<Boxed, String> {
        forward(&self.h, host, port).await
    }
    pub fn has_vpn(&self) -> bool {
        self._vpn.is_some()
    }
    /// Connected from this PC's network, without bridges or WireGuard?
    pub fn system(&self) -> bool {
        self.hops.is_empty() && !matches!(self._vpn.as_ref().map(|v| &*v.route), Some(Route::Proxy(_) | Route::Mesh(_)))
    }
    pub async fn close(&self) {
        bye(std::iter::once(&self.h).chain(self.hops.iter().rev()).cloned().collect()).await
    }
}
async fn forward(h: &Handle<Client>, host: &str, port: u16) -> Result<Boxed, String> {
    let c = h
        .channel_open_direct_tcpip(host, port as u32, "127.0.0.1", 0)
        .await
        .map_err(|e| tr!("Il server non raggiunge {0}:{1} ({2})", host, port, e))?;
    Ok(Box::new(c.into_stream()))
}

pub fn load_key(text: &str, phrase: Option<&str>) -> Result<PrivateKey, russh::keys::Error> {
    decode_secret_key(text, phrase)
}
/// Is the key protected by a passphrase?
pub fn locked(text: &str) -> bool {
    text.contains("ENCRYPTED")
        || text.lines().any(|l| l.starts_with("Encryption:") && !l.ends_with("none"))
        || matches!(load_key(text, None), Err(russh::keys::Error::KeyIsEncrypted))
}

/// The server writes the questions: title and notice always come from Plancia, so it can't pass itself off as the app
/// and ask for the master password.
fn asked(name: &str, text: &str) -> String {
    let said = [name.trim(), text.trim()]
        .into_iter()
        .filter(|x| !x.is_empty())
        .map(|x| {
            x.chars().filter(|c| *c == '\n' || !crate::risk::hidden(&c.to_string())).take(1000).collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let note = tr!("Questa domanda viene dal server, non da Plancia: non scrivere mai qui la password principale.");
    if said.is_empty() { note } else { format!("{note}\n\n{said}") }
}
fn label(x: &Value) -> String {
    format!("{}:{}", s(x, "host"), x["port"])
}
/// After too many attempts, and a certificate is one more, the server hangs up. For keys and passwords russh calls that a
/// refusal; here it does not, and the reason of the refusal would get lost.
fn hung_up(r: Result<Kbd, russh::Error>) -> Result<Kbd, russh::Error> {
    match r {
        Err(russh::Error::RecvError) => {
            Ok(Kbd::Failure { remaining_methods: MethodSet::empty(), partial_success: false })
        }
        r => r,
    }
}
/// Two servers can have the same address and the same user: whoever types a password must see which session is asking for
/// it.
pub fn who(x: &Value) -> String {
    tr!("Sessione: {0}", ident::place(x)) + "\n" + &label(x)
}
/// Why there is no connection.
enum Stop {
    /// The key takes its certificate from a step-ca, and one for this user is needed first.
    Certificate(String),
    Error(String),
}
impl From<String> for Stop {
    fn from(e: String) -> Self {
        Stop::Error(e)
    }
}
/// `given`: the user of an earlier attempt, and the certificate obtained for them.
async fn connect(
    app: &'static App,
    win: &str,
    c: &Value,
    sock: Boxed,
    handler: Client,
    given: Option<&(String, Certificate)>,
) -> Result<Handle<Client>, Stop> {
    let (label, legacy) = (label(c), c["legacy"] == true);
    let cancelled = || tr!("Annullato");
    let mut who = who(c);
    let fail = |e| explain(e, &label);
    let certs = !handler.cas.keys.is_empty();
    let (odd, seen, unsure) = (handler.odd.clone(), handler.seen.clone(), handler.cas.unsure.clone());
    let mut h = client::connect_stream(config(legacy, app.pqc(), certs), sock, handler).await.map_err(|e| {
        use russh::Error::{Keys, SshEncoding, SshKey, UnknownKey};
        // A user's certificate, or one that can't be read: russh stops before asking us.
        if certs && !seen.load(SeqCst) && matches!(e, UnknownKey | Keys(_) | SshKey(_) | SshEncoding(_)) {
            *odd.lock().unwrap() = Some(tr!("non rispetta le regole di OpenSSH"))
        }
        let odd = odd.lock().unwrap().as_ref().map(|w| tr!("Il certificato di {0} non è valido: {1}", label, w));
        // "Add its CA" would be the wrong advice: there is one.
        odd.or(unsure).filter(|_| only_certificates(&e)).unwrap_or_else(|| fail(e))
    })?;
    // Only now: with a certificate that isn't valid the connection starts over, and nobody should be asked twice.
    let mut user = given.map_or(s(c, "user"), |g| &g.0).to_string();
    if user.is_empty() {
        user = app
            .ask(
                win,
                Q {
                    title: tr!("Utente per {0}", s(c, "name")),
                    text: Some(who.clone()),
                    fields: vec![(tr!("Utente"), false)],
                    ok: tr!("Continua"),
                    ..Q::default()
                },
            )
            .await
            .and_then(|a| a.into_iter().next())
            .filter(|u| !u.is_empty())
            .ok_or_else(cancelled)?
    }
    let mut left: Option<MethodSet> = None;
    // Why a certificate didn't open the door.
    let mut why: Option<String> = None;
    macro_rules! done {
        ($r:expr) => {
            match $r {
                AuthResult::Success => return Ok(h),
                AuthResult::Failure { remaining_methods, .. } => left = Some(remaining_methods),
            }
        };
    }
    let hash = match h.best_supported_rsa_hash().await {
        Ok(Some(Some(x))) => Some(x),
        _ if legacy => None,
        _ => Some(HashAlg::Sha256),
    };
    macro_rules! certificate {
        ($r:expr, $refused:expr) => {{
            let r = $r;
            if let AuthResult::Failure { partial_success: false, .. } = r {
                why = Some($refused)
            }
            done!(r)
        }};
    }
    let keys_allowed = |l: &Option<MethodSet>| l.as_ref().is_none_or(|l| l.contains(&MethodKind::PublicKey));
    match s(c, "auth") {
        "key" => {
            let k = app
                .store
                .get_as(s(c, "keyId"), "key")
                .ok_or_else(|| tr!("La chiave SSH scelta non esiste più: modificala nella sessione"))?;
            let (text, name, step_ca) = (s(&k, "privateKey"), s(&k, "name"), k["stepCa"].is_object());
            let mut phrase = k["passphrase"].as_str().map(String::from);
            if phrase.is_none() && locked(text) {
                phrase = Some(
                    app.ask(
                        win,
                        Q {
                            title: tr!("Passphrase della chiave {0}", name),
                            fields: vec![(tr!("Passphrase"), true)],
                            ok: tr!("Sblocca"),
                            ..Q::default()
                        },
                    )
                    .await
                    .and_then(|a| a.into_iter().next())
                    .ok_or_else(cancelled)?,
                )
            }
            let key =
                load_key(text, phrase.as_deref()).map_err(|e| tr!("Chiave \"{0}\" non leggibile: {1}", name, e))?;
            let found = if step_ca {
                let Some(c) = given.map(|g| g.1.clone()).or_else(|| app.stepca.ready(&k, &user)) else {
                    let _ = h.disconnect(russh::Disconnect::ByApplication, "", "").await;
                    return Err(Stop::Certificate(user));
                };
                Ok(Some(c))
            } else {
                cert::of_key(app, &k, &key).await
            };
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            match found {
                Ok(Some(c)) => {
                    let refused = cert::refused(&c, name);
                    let r = h.authenticate_openssh_cert(&user, key.clone(), c).await.map_err(fail)?;
                    certificate!(r, refused)
                }
                Ok(None) => {}
                Err(e) => why = Some(e),
            }
            if step_ca && why.is_some() {
                // No server knows the plain key, and a password asked now could get the provisioner's.
                app.stepca.forget(&k, &user);
                left = Some(MethodSet::empty())
            } else if step_ca {
                who += "\n\n";
                who += &tr!(
                    "Il certificato non basta: il server chiede altro. Non scrivere qui la password del provisioner."
                )
            } else if keys_allowed(&left) {
                done!(h.authenticate_publickey(&user, key).await.map_err(fail)?)
            }
        }
        "agent" => {
            #[cfg(unix)]
            let agent = AgentClient::connect_env().await;
            #[cfg(windows)]
            let agent = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await;
            let mut agent = agent.map_err(|_| tr!("Agente SSH non attivo"))?;
            let mut l = agent.request_identities().await.map_err(|e| e.to_string())?;
            // The agent of Windows shows only the certificate, but signs for its plain key too.
            if cfg!(windows) {
                for i in l.clone() {
                    let AgentIdentity::Certificate { certificate: c, comment } = i else { continue };
                    let own = PublicKey::new(c.public_key().clone(), "");
                    if !l.iter().any(
                        |i| matches!(i, AgentIdentity::PublicKey { key, .. } if *key.key_data() == *own.key_data()),
                    ) {
                        l.push(AgentIdentity::PublicKey { key: own, comment })
                    }
                }
            }
            // Certificates first: agents list the plain key before them, and every refusal brings the server's limit
            // closer.
            l.sort_by_key(|i| matches!(i, AgentIdentity::PublicKey { .. }));
            for i in l {
                if !keys_allowed(&left) {
                    break;
                }
                match i {
                    AgentIdentity::PublicKey { key, .. } => {
                        let hash_alg = if key.algorithm().is_rsa() { hash } else { None };
                        if let Ok(r) = h.authenticate_publickey_with(&user, key, hash_alg, &mut agent).await {
                            done!(r)
                        }
                    }
                    AgentIdentity::Certificate { certificate: c, comment } if c.cert_type().is_user() => {
                        let name = cert::brief(&comment, 100);
                        let refused = cert::refused(&c, &name);
                        if let Err(e) = cert::dates(&c, &name) {
                            why.get_or_insert(e);
                        } else if let Ok(r) = h.authenticate_certificate_with(&user, c, hash, &mut agent).await {
                            certificate!(r, refused)
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    if left.is_none() {
        done!(h.authenticate_none(&user).await.map_err(fail)?)
    }
    let who = why.iter().cloned().chain([who]).collect::<Vec<_>>().join("\n\n");
    let saved = c["password"].as_str();
    let (mut password, mut kbd_saved) = (saved.map(String::from), false);
    for tries in 1..=4 {
        let l = left.clone().unwrap_or_else(MethodSet::empty);
        let (pw, kbd) = (l.contains(&MethodKind::Password), l.contains(&MethodKind::KeyboardInteractive));
        if pw && let Some(p) = password.take() {
            done!(h.authenticate_password(&user, p).await.map_err(fail)?);
            continue;
        }
        // After a key accepted halfway (2FA) or without "password" it moves on to the server's questions.
        if kbd && (!pw || tries > 1 && s(c, "auth") != "password") {
            let mut r = hung_up(h.authenticate_keyboard_interactive_start(&user, None).await).map_err(fail)?;
            loop {
                match r {
                    Kbd::Success => return Ok(h),
                    Kbd::Failure { remaining_methods, .. } => {
                        left = Some(remaining_methods);
                        break;
                    }
                    Kbd::InfoRequest { name, instructions, prompts } => {
                        let secret = |t: &str| {
                            let t = t.to_lowercase();
                            t.contains("pass") || t.contains("kennwort")
                        };
                        let a = if prompts.is_empty() {
                            vec![]
                        } else if prompts.len() == 1 && !kbd_saved && saved.is_some() && secret(&prompts[0].prompt) {
                            kbd_saved = true;
                            vec![saved.unwrap().to_string()]
                        } else {
                            app.ask(
                                win,
                                Q {
                                    title: tr!("Il server {0} chiede:", label),
                                    text: Some(format!("{who}\n\n{}", asked(&name, &instructions))),
                                    fields: prompts
                                        .iter()
                                        .map(|p| (p.prompt.trim_end().trim_end_matches(':').to_string(), !p.echo))
                                        .collect(),
                                    ok: tr!("Accedi"),
                                    ..Q::default()
                                },
                            )
                            .await
                            .ok_or_else(cancelled)?
                        };
                        r = hung_up(h.authenticate_keyboard_interactive_respond(a).await).map_err(fail)?
                    }
                }
            }
            continue;
        }
        if !pw {
            break;
        }
        let p = app
            .ask(
                win,
                Q {
                    title: tr!("Password per {0}@{1}", user, label),
                    text: Some(who.clone()),
                    fields: vec![(tr!("Password"), true)],
                    ok: tr!("Accedi"),
                    ..Q::default()
                },
            )
            .await
            .and_then(|a| a.into_iter().next())
            .ok_or_else(cancelled)?;
        done!(h.authenticate_password(&user, p).await.map_err(fail)?)
    }
    let _ = h.disconnect(russh::Disconnect::NoMoreAuthMethodsAvailable, "", "").await;
    Err(Stop::Error(match why {
        Some(w) => tr!("Accesso rifiutato da {0}. {1}", label, w),
        None => tr!("Accesso rifiutato da {0}: controlla utente, password o chiave", label),
    }))
}

#[cfg(test)]
mod waiting {
    use super::*;
    /// Windows takes two seconds to say that a port is closed: the times take it into account.
    #[tokio::test]
    async fn first_attempt_too_early() {
        let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let p = free();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let l = tokio::net::TcpListener::bind(("127.0.0.1", p)).await.unwrap();
            let _c = l.accept().await;
            tokio::time::sleep(Duration::from_secs(9)).await
        });
        assert!(tcp("127.0.0.1", p).await.is_err());
        let up = Instant::now();
        assert!(connect_patiently(up, "127.0.0.1", p).await.is_ok());
        assert!(up.elapsed() > Duration::from_secs(1));
        let up = Instant::now() - SETTLE;
        let t = Instant::now();
        assert!(connect_patiently(up, "127.0.0.1", free()).await.is_err());
        assert!(t.elapsed() < Duration::from_secs(4));
    }
}

#[cfg(test)]
mod exchanges {
    use super::*;
    use russh::{keys::ssh_key::private::Ed25519Keypair, server};
    struct Alone;
    impl server::Handler for Alone {
        type Error = russh::Error;
    }
    struct Seen(Arc<AtomicBool>);
    impl client::Handler for Seen {
        type Error = russh::Error;
        async fn check_server_key(&mut self, _: &PublicKeyOrCertificate) -> Result<bool, russh::Error> {
            self.0.store(true, SeqCst);
            Ok(false)
        }
    }
    /// A server that knows a single exchange: if its key arrives, the exchange worked.
    async fn works(only: kex::Name, pqc: bool) -> bool {
        let (a, b) = tokio::io::duplex(1 << 16);
        let s = server::Config {
            keys: vec![Ed25519Keypair::from_seed(&[7; 32]).into()],
            preferred: Preferred { kex: Cow::Owned(vec![only]), ..Preferred::DEFAULT },
            ..Default::default()
        };
        tokio::spawn(async move {
            if let Ok(r) = server::run_stream(Arc::new(s), a, Alone).await {
                let _ = r.await;
            }
        });
        let seen = Arc::new(AtomicBool::new(false));
        let c = client::connect_stream(config(false, pqc, false), b, Seen(seen.clone()));
        let _ = tokio::time::timeout(Duration::from_secs(10), c).await;
        seen.load(SeqCst)
    }
    /// The same order as OpenSSH: hybrids first, then the classic ones. Never a post-quantum method on its own.
    #[test]
    fn hybrids_first() {
        let names = |legacy, pqc| {
            config(legacy, pqc, false).preferred.kex.iter().map(|k| k.as_ref().to_string()).collect::<Vec<_>>()
        };
        let base = ["mlkem768x25519-sha256", "sntrup761x25519-sha512", "sntrup761x25519-sha512@openssh.com"];
        let nist = ["mlkem768nistp256-sha256", "mlkem1024nistp384-sha384"];
        for legacy in [false, true] {
            assert_eq!(names(legacy, false)[..4], [&base[..], &["curve25519-sha256"]].concat());
            assert_eq!(names(legacy, true)[..6], [&base[..], &nist, &["curve25519-sha256"]].concat())
        }
        assert!(names(false, true).iter().all(|k| !k.contains("sha1")));
    }
    #[tokio::test]
    async fn server_with_a_single_exchange() {
        for k in [
            kex::MLKEM768X25519_SHA256,
            kex::SNTRUP761X25519_SHA512,
            kex::SNTRUP761X25519_SHA512_OPENSSH,
            kex::CURVE25519,
            kex::ECDH_SHA2_NISTP256,
        ] {
            assert!(works(k, false).await, "{}", k.as_ref())
        }
        for k in [kex::MLKEM768NISTP256_SHA256, kex::MLKEM1024NISTP384_SHA384] {
            assert!(!works(k, false).await && works(k, true).await, "{}", k.as_ref())
        }
    }
}

#[cfg(test)]
mod certificates_only {
    use super::*;
    /// The names as OpenSSH 10.7 sends them.
    #[test]
    fn names_of_certificates() {
        let only = |l: &[&str]| {
            let theirs = l.iter().map(|t| t.to_string()).collect();
            only_certificates(&russh::Error::NoCommonAlgo { kind: AlgorithmKind::Key, ours: vec![], theirs })
        };
        let (new, old) = ("ssh-mldsa44-ed25519-cert", "ssh-ed25519-cert-v01@openssh.com");
        assert!(only(&[old]) && only(&[new]) && only(&["ssh-mldsa87-p384-cert"]) && only(&[old, new]));
        for plain in ["ssh-ed25519", "ssh-mldsa44-ed25519", "ssh-rsa"] {
            assert!(!only(&[plain]) && !only(&[new, plain]), "{plain}")
        }
    }
}
