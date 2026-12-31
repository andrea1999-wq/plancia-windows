//! Local bridge between the window (IronRDP, noVNC) and the RDP or VNC server. It listens only on 127.0.0.1 and wants a
//! one-time ticket.
use crate::{
    app::App,
    ident, oldtls,
    ssh::{Boxed, Way, s, trust},
    tr, trace, vault,
};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use plancia_motore::x224::{Restart, anonymous, modern};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::OnceCell,
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{
        self, ClientConfig, DigitallySignedStruct, SignatureScheme,
        client::{
            KeyShareSelection, KeyShareSelector,
            danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        },
        crypto::{
            CryptoProvider, SupportedKxGroup,
            aws_lc_rs::{self, kx_group},
            verify_tls12_signature, verify_tls13_signature,
        },
        pki_types::{CertificateDer, ServerName, UnixTime},
    },
};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};

/// DER encoding of the RDCleanPath protocol used by IronRDP (version 3390).
mod der {
    pub fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let n = body.len();
        let mut o = vec![tag];
        match n {
            0..128 => o.push(n as u8),
            128..256 => o.extend([0x81, n as u8]),
            256..65536 => o.extend([0x82, (n >> 8) as u8, n as u8]),
            _ => o.extend([0x83, (n >> 16) as u8, (n >> 8) as u8, n as u8]),
        }
        o.extend(body);
        o
    }
    pub fn ctx(n: u8, body: &[u8]) -> Vec<u8> {
        tlv(0xa0 | n, body)
    }
    fn int(n: u16) -> Vec<u8> {
        let b = n.to_be_bytes();
        let mut v = if b[0] == 0 { vec![b[1]] } else { b.to_vec() };
        if v[0] & 128 != 0 {
            v.insert(0, 0)
        }
        tlv(2, &v)
    }
    /// (label, start, end). None = more bytes are needed.
    fn read(b: &[u8], o: usize) -> Result<Option<(u8, usize, usize)>, ()> {
        let (Some(&tag), Some(&l)) = (b.get(o), b.get(o + 1)) else { return Ok(None) };
        if l & 128 == 0 {
            return Ok(Some((tag, o + 2, o + 2 + l as usize)));
        }
        let n = (l & 127) as usize;
        if !(1..=4).contains(&n) {
            return Err(());
        }
        let Some(x) = b.get(o + 2..o + 2 + n) else { return Ok(None) };
        let len = x.iter().fold(0usize, |a, &c| a << 8 | c as usize);
        if len > 1 << 20 {
            return Err(());
        }
        Ok(Some((tag, o + 2 + n, o + 2 + n + len)))
    }
    #[derive(Default, Debug, PartialEq)]
    pub struct Request {
        pub auth: String,
        pub x224: Vec<u8>,
    }
    pub fn request(b: &[u8]) -> Result<Option<Request>, ()> {
        let Some((tag, mut o, end)) = read(b, 0)? else { return Ok(None) };
        if tag != 0x30 {
            return Err(());
        }
        if b.len() < end {
            return Ok(None);
        }
        let (mut r, mut version) = (Request::default(), vec![]);
        while o < end {
            let (t, a, z) = read(b, o)?.filter(|f| f.2 <= end).ok_or(())?;
            let (_, x, y) = read(b, a)?.filter(|v| v.2 <= z).ok_or(())?;
            let body = b[x..y].to_vec();
            match t & 31 {
                0 => version = body,
                3 => r.auth = String::from_utf8(body).map_err(|_| ())?,
                6 => r.x224 = body,
                _ => {}
            }
            o = z
        }
        if version != 3390u16.to_be_bytes() {
            return Err(());
        }
        Ok(Some(r))
    }
    pub fn response(x224: &[u8], chain: &[Vec<u8>], addr: &str) -> Vec<u8> {
        tlv(
            0x30,
            &[
                ctx(0, &int(3390)),
                ctx(6, &tlv(4, x224)),
                ctx(7, &tlv(0x30, &chain.iter().flat_map(|c| tlv(4, c)).collect::<Vec<_>>())),
                ctx(9, &tlv(0x0c, addr.as_bytes())),
            ]
            .concat(),
        )
    }
    pub fn failure(code: u16, x224: Option<&[u8]>) -> Vec<u8> {
        let mut o = [ctx(0, &int(3390)), ctx(1, &tlv(0x30, &ctx(0, &int(code))))].concat();
        if let Some(x) = x224 {
            o.extend(ctx(6, &tlv(4, x)))
        }
        tlv(0x30, &o)
    }
    #[cfg(test)]
    #[test]
    fn round_trip() {
        let b = tlv(0x30, &[ctx(0, &int(3390)), ctx(3, &tlv(0x0c, b"biglietto")), ctx(6, &tlv(4, &[7; 300]))].concat());
        assert_eq!(request(&b[..b.len() - 1]), Ok(None));
        assert_eq!(request(&b), Ok(Some(Request { auth: "biglietto".into(), x224: vec![7; 300] })));
        assert_eq!(request(&[0x31, 0]), Err(()));
        assert_eq!(int(3390), [2, 2, 0x0d, 0x3e]);
        assert_eq!(int(200), [2, 2, 0, 200])
    }
}

/// The RDP certificate is almost always self-signed: the identity is checked with the fingerprint (trust), not with the
/// CAs. The exchange's signature is always verified.
#[derive(Debug)]
struct ByPrint(Arc<CryptoProvider>);
impl ServerCertVerifier for ByPrint {
    fn verify_server_cert(
        &self,
        _: &CertificateDer,
        _: &[CertificateDer],
        _: &ServerName,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
/// `old` = TLS 1.2 only. Whoever uses it several times resumes the same TLS session: some FTP servers demand it for the
/// files.
const OLD: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS12];
/// With `pqc` the first message carries a ready key only for X25519MLKEM768: were there a classic one too, some servers
/// would take that one even though they know another hybrid.
#[derive(Debug)]
struct Hybrid;
impl KeyShareSelector for Hybrid {
    fn select_key_shares(&self, hint: Option<usize>, _: &[&'static dyn SupportedKxGroup]) -> KeyShareSelection {
        KeyShareSelection::new().with(hint.unwrap_or(0))
    }
}
/// First the post-quantum hybrid X25519MLKEM768, as rustls does by default, then the classic exchanges. With `pqc` also
/// the other two hybrids: a Windows may have only one of those turned on.
pub fn tls_config(old: bool, pqc: bool) -> Arc<ClientConfig> {
    let mut p = aws_lc_rs::default_provider();
    if pqc {
        p.kx_groups.splice(1..1, [kx_group::SECP384R1MLKEM1024, kx_group::SECP256R1MLKEM768]);
    }
    let p = Arc::new(p);
    let mut c = ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(if old { OLD } else { rustls::ALL_VERSIONS })
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(ByPrint(p)))
        .with_no_client_auth();
    if pqc {
        c.kx_selector = &Hybrid
    }
    Arc::new(c)
}
pub async fn tls(c: Arc<ClientConfig>, raw: Boxed, host: &str) -> std::io::Result<TlsStream<Boxed>> {
    let name = ServerName::try_from(host.trim_matches(['[', ']']).to_string())
        .unwrap_or(ServerName::IpAddress(std::net::Ipv4Addr::UNSPECIFIED.into())); // without a valid name it isn't sent
    timeout(Duration::from_secs(20), TlsConnector::from(c).connect(name, raw))
        .await
        .unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))
}
pub fn fingerprint(cert: &[u8]) -> String {
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(cert)))
}
/// Fingerprint of the certificate presented by the server.
pub fn peer_fingerprint(t: &TlsStream<Boxed>) -> Option<String> {
    t.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c))
}
pub type Chain = Vec<CertificateDer<'static>>;
pub fn chain(t: &TlsStream<Boxed>) -> Chain {
    t.get_ref().1.peer_certificates().unwrap_or_default().iter().map(|c| c.clone().into_owned()).collect()
}
/// Is the certificate valid as in a browser: an authority the system knows, issued to that name, not expired?
pub async fn public(chain: Chain, host: &str) -> bool {
    let Ok(name) = ServerName::try_from(host.trim_matches(['[', ']']).to_string()) else { return false };
    if chain.is_empty() {
        return false;
    }
    crate::app::heavy(move || {
        rustls_platform_verifier::Verifier::new(Arc::new(aws_lc_rs::default_provider()))
            .is_ok_and(|v| v.verify_server_cert(&chain[0], &chain[1..], &name, &[], UnixTime::now()).is_ok())
    })
    .await
}
async fn tpkt(r: &mut Boxed) -> Result<Vec<u8>, String> {
    let f = async {
        let shut = |_| tr!("Il server RDP ha chiuso la connessione");
        let mut b = vec![0; 4];
        r.read_exact(&mut b).await.map_err(shut)?;
        if b[0] != 3 {
            return Err(tr!("Su questa porta non risponde un server RDP"));
        }
        let n = u16::from_be_bytes([b[2], b[3]]) as usize;
        if !(11..=1024).contains(&n) {
            return Err(tr!("Risposta RDP non valida"));
        }
        b.resize(n, 0);
        r.read_exact(&mut b[4..]).await.map_err(shut)?;
        b.resize(n.max(19), 0);
        Ok(b)
    };
    timeout(Duration::from_secs(15), f).await.unwrap_or_else(|_| Err(tr!("Il server RDP non risponde")))
}

#[derive(Default)]
pub struct Bridge {
    port: OnceCell<u16>,
    tickets: Mutex<HashMap<String, (Value, Instant)>>,
    /** Desktop remoti collegati, in finestra o in scheda. */
    pub live: AtomicUsize,
}
struct Counted(&'static App);
impl Counted {
    fn new(app: &'static App) -> Self {
        app.rdp.live.fetch_add(1, SeqCst);
        Self(app)
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        self.0.rdp.live.fetch_sub(1, SeqCst);
    }
}
type Ws = WebSocketStream<TcpStream>;

pub async fn ticket(app: &'static App, session: Value) -> Result<(String, String), String> {
    let port = *app
        .rdp
        .port
        .get_or_try_init(|| async {
            let l = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
            let port = l.local_addr().map_err(|e| e.to_string())?.port();
            tokio::spawn(async move {
                loop {
                    if let Ok((c, _)) = l.accept().await {
                        let _ = c.set_nodelay(true);
                        tokio::spawn(serve(app, c));
                    }
                }
            });
            Ok::<_, String>(port)
        })
        .await?;
    let token = vault::hex::<24>()?;
    let mut t = app.rdp.tickets.lock().unwrap();
    t.retain(|_, v| v.1.elapsed().as_secs() < 60);
    t.insert(token.clone(), (session, Instant::now()));
    Ok((format!("ws://127.0.0.1:{port}/"), token))
}
#[allow(clippy::result_large_err)]
async fn serve(app: &'static App, c: TcpStream) {
    let mut path = String::new();
    let Ok(Ok(mut ws)) = timeout(
        Duration::from_secs(15),
        accept_hdr_async(c, |q: &Request, r: Response| {
            path = q.uri().path().to_string();
            Ok(r)
        }),
    )
    .await
    else {
        return;
    };
    if let Some(t) = path.strip_prefix("/vnc/") {
        let Some((x, _)) =
            app.rdp.tickets.lock().unwrap().remove(t).filter(|t| t.1.elapsed().as_secs() < 60 && t.0["kind"] == "vnc")
        else {
            return;
        };
        let id = s(&x, "id");
        let win = app.window_of(id);
        let r = async {
            let way = Way::open(app, &win, &x).await?;
            let mut c = way.dial(s(&x, "host"), x["port"].as_u64().unwrap_or(5900) as u16).await?;
            rfb(app, &win, &x, &mut ws, &mut c).await?;
            let _live = Counted::new(app);
            pipe(&mut ws, c, 0).await;
            Ok::<_, String>(())
        }
        .await;
        if let Err(m) = r {
            for w in ["main".into(), format!("desk-{id}")] {
                app.send(&w, "vnc-error", json!({ "id": id, "message": m }))
            }
        }
        let _ = ws.close(None).await;
        return;
    }
    let early = async {
        let mut b = vec![];
        loop {
            if let Message::Binary(d) = ws.next().await?.ok()? {
                b.extend_from_slice(&d);
                if b.len() > 1 << 20 {
                    return None;
                }
                if let Some(r) = der::request(&b).ok()? {
                    return Some(r);
                }
            }
        }
    };
    let Ok(Some(r)) = timeout(Duration::from_secs(15), early).await else { return };
    // The destination is the one saved in the session, never the one written in the request.
    let Some((session, _)) =
        app.rdp.tickets.lock().unwrap().remove(&r.auth).filter(|t| t.1.elapsed().as_secs() < 60 && !r.x224.is_empty())
    else {
        return;
    };
    if let Err(m) = bridge(app, &mut ws, &session, &r.x224).await {
        let id = s(&session, "id");
        for w in ["main".into(), format!("desk-{id}")] {
            app.send(&w, "rdp-error", json!({ "id": id, "message": m }))
        }
        let _ = ws.send(Message::binary(der::failure(1, None))).await;
    }
    let _ = ws.close(None).await;
}
/// The best type of security among the server's that noVNC knows too. Plancia decides the order: someone in the middle
/// can't choose the one that makes the password leave. 6 = RA2 (encrypted, with identity) · 30 and 113 = Apple and
/// Windows, with a user name · 2 = VNC password · 1 = none · 16, 19, 22 = may send the password in the clear.
fn best(types: &[u8], user: bool) -> Option<u8> {
    (if user { [6, 30, 113, 2, 1, 16, 19, 22] } else { [6, 2, 30, 113, 1, 16, 19, 22] })
        .into_iter()
        .find(|t| types.contains(t))
}
fn version(hello: &[u8; 12]) -> bool {
    hello[11] == b'\n'
        && matches!(
            &hello[4..11],
            b"003.003" | b"003.006" | b"003.007" | b"003.008" | b"003.889" | b"004.000" | b"004.001" | b"005.000"
        )
}
/// Start of the VNC dialogue: reads which types of security the server offers and lets the window see only one.
async fn rfb(app: &App, win: &str, x: &Value, ws: &mut Ws, c: &mut Boxed) -> Result<(), String> {
    let shut = |_| tr!("Il server VNC ha chiuso la connessione");
    let gone = || tr!("Connessione interrotta");
    let slow = |_| tr!("Il server VNC non risponde");
    let wait = Duration::from_secs(20);
    let mut hello = [0; 12];
    timeout(wait, c.read_exact(&mut hello)).await.map_err(slow)?.map_err(shut)?;
    if !hello.starts_with(b"RFB ") {
        return Err(tr!("Su questa porta non risponde un server VNC"));
    }
    // Only the versions noVNC treats as a normal start. With 000.000 (repeater) it would start all over again after
    // this check, and the server would choose by itself how to have the password sent.
    if !version(&hello) {
        return Err(tr!("Il server VNC usa una versione che Plancia non conosce"));
    }
    ws.send(Message::binary(hello.to_vec())).await.map_err(|_| gone())?;
    let mut mine = vec![];
    while mine.len() < 12 {
        match timeout(wait, ws.next()).await {
            Ok(Some(Ok(Message::Binary(d)))) => mine.extend_from_slice(&d),
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            _ => return Err(gone()),
        }
    }
    if mine.len() != 12 || !matches!(&mine[..], b"RFB 003.003\n" | b"RFB 003.007\n" | b"RFB 003.008\n") {
        return Err(gone());
    }
    c.write_all(&mine).await.map_err(shut)?;
    c.flush().await.map_err(shut)?;
    // With version 3.3 the server imposes the type; from 3.7 it sends a list.
    let old = &mine[4..11] == b"003.003";
    let mut head = vec![0; if old { 4 } else { 1 }];
    timeout(wait, c.read_exact(&mut head)).await.map_err(slow)?.map_err(shut)?;
    let types = if old {
        vec![u8::try_from(u32::from_be_bytes([head[0], head[1], head[2], head[3]])).unwrap_or(255)]
    } else {
        let mut l = vec![0; head[0] as usize];
        timeout(wait, c.read_exact(&mut l)).await.map_err(slow)?.map_err(shut)?;
        l
    };
    // Zero = the server refuses and right after says why.
    if types.is_empty() || old && types[0] == 0 {
        return ws.send(Message::binary(head)).await.map_err(|_| gone());
    }
    let Some(pick) = best(&types, !s(x, "user").is_empty()) else {
        return Err(tr!(
            "Il server VNC usa un tipo di sicurezza che Plancia non conosce ({0})",
            types.iter().map(u8::to_string).collect::<Vec<_>>().join(", ")
        ));
    };
    if pick != 6 && ident::known(app, x).is_some() {
        return Err(tr!(
            "{0} prima cifrava la connessione e si faceva riconoscere, adesso no: qualcuno potrebbe essersi messo in mezzo. La password non è stata inviata. Se il cambio è voluto, crea di nuovo la sessione.",
            s(x, "name")
        ));
    }
    if matches!(pick, 16 | 19 | 22) && ident::level(app, x).as_deref() != Some("chiaro") {
        if !app
            .confirm_in(
                win,
                tr!("Mandare la password a {0} senza cifratura?", s(x, "name")),
                tr!("Questo server VNC può ricevere utente e password solo in chiaro: chi sta sulla stessa rete può leggerli, e non si può sapere se risponde davvero lui. Continua solo dentro una VPN, attraverso un server ponte o in una rete di cui ti fidi."),
                tr!("Continua lo stesso"),
                true,
            )
            .await
        {
            return Err(tr!("Annullato"));
        }
        ident::set_level(app, x, "chiaro")
    }
    if matches!(pick, 30 | 113) && !matches!(ident::level(app, x).as_deref(), Some("chiaro" | "anonimo")) {
        if !app
            .confirm_in(
                win,
                tr!("Mandare la password a {0} senza sapere chi risponde?", s(x, "name")),
                tr!("Questo server VNC cifra utente e password, ma non dimostra chi è: chi si mette in mezzo può riceverli. Continua solo dentro una VPN, attraverso un server ponte o in una rete di cui ti fidi."),
                tr!("Continua lo stesso"),
                true,
            )
            .await
        {
            return Err(tr!("Annullato"));
        }
        ident::set_level(app, x, "anonimo")
    }
    ws.send(Message::binary(if old { head } else { vec![1, pick] })).await.map_err(|_| gone())
}
/// Fingerprint of an RDP server's certificate, without signing in.
pub async fn identity(mut raw: Boxed, host: &str, port: u16, pqc: bool, legacy: bool) -> Option<String> {
    let mut step = 0;
    loop {
        match hello(raw, host, &[3, 0, 0, 19, 14, 0xe0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 3, 0, 0, 0], pqc, step).await {
            Ok((_, sec)) => return sec?.1.first().map(|c| fingerprint(c)),
            Err(Failed::Nothing(..)) if legacy && step < oldtls::STEPS => {
                step += 1;
                raw = Box::new(crate::ssh::tcp(host, port).await.ok()?)
            }
            Err(_) => return None,
        }
    }
}
/// What went wrong in the first exchange: only if the server found nothing in common does an older TLS make sense.
enum Failed {
    /// `true` = it said so. `false` = it closed without a word: old Windows do that, but it may also be the network.
    Nothing(bool, String),
    Other(String),
}
/// The encrypted channel and the server's certificates.
type Secure = (Boxed, Vec<Vec<u8>>);
/// First exchange with the server; with TLS if it accepts it. `step` 0 = rustls, then the attempts of `oldtls`.
async fn hello(
    mut raw: Boxed,
    host: &str,
    x224: &[u8],
    pqc: bool,
    step: usize,
) -> Result<(Vec<u8>, Option<Secure>), Failed> {
    raw.write_all(x224).await.map_err(|e| Failed::Other(e.to_string()))?;
    let answer = tpkt(&mut raw).await.map_err(Failed::Other)?;
    if answer[11] != 2 || answer[15..19] == [0; 4] {
        return Ok((answer, None));
    }
    let sec = if step == 0 {
        let t = tls(tls_config(false, pqc), raw, host).await.map_err(|e| match nothing_in_common(&e) {
            Some(sure) => Failed::Nothing(
                sure,
                tr!("Nessuna cifratura attuale in comune con il server, oppure ha chiuso la connessione ({0}). Solo se è un Windows fino a 8.1 / Server 2012 R2, attiva \"Permetti cifrature vecchie\" nella sessione", e),
            ),
            None => Failed::Other(tr!("TLS con il server RDP non riuscito: {0}", e)),
        })?;
        let chain = chain(&t).iter().map(|c| c.to_vec()).collect();
        (Box::new(t) as Boxed, chain)
    } else {
        let (t, cert) = oldtls::connect(raw, host, step - 1).await.map_err(|e| {
            let text = tr!("TLS con il server RDP non riuscito: {0}", e);
            match e.kind() {
                std::io::ErrorKind::TimedOut => Failed::Other(text),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => Failed::Nothing(false, text),
                _ => Failed::Nothing(true, text),
            }
        })?;
        (t, vec![cert])
    };
    Ok((answer, Some(sec)))
}
/// Did the server find nothing in common? Some(true) = it said so, Some(false) = it closed without a word.
fn nothing_in_common(e: &std::io::Error) -> Option<bool> {
    use rustls::{AlertDescription::*, Error};
    match e.get_ref().and_then(|e| e.downcast_ref::<Error>()) {
        Some(Error::AlertReceived(HandshakeFailure | ProtocolVersion | InsufficientSecurity)) => Some(true),
        Some(Error::PeerIncompatible(_)) => Some(true),
        Some(_) => None,
        None => {
            matches!(e.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset).then_some(false)
        }
    }
}
async fn bridge(app: &'static App, ws: &mut Ws, session: &Value, x224: &[u8]) -> Result<(), String> {
    let (host, port, win) =
        (s(session, "host"), session["port"].as_u64().unwrap_or(3389) as u16, app.window_of(s(session, "id")));
    let label = format!("{host}:{port}");
    let way = Way::open(app, &win, session).await?;
    let (mut step, mut again) = (0, false);
    let (answer, sec) = loop {
        let raw = way.dial(host, port).await?;
        let e = match hello(raw, host, &anonymous(x224), app.pqc(), step).await {
            Ok(x) => break x,
            Err(Failed::Nothing(sure, e)) if session["legacy"] == true && step < oldtls::STEPS => {
                trace::note("rdp", &format!("{label}: {e} (tentativo {step})"));
                // A line that dropped must not be enough to give up a better TLS: without an explicit answer each
                // attempt is made twice.
                again = !sure && !again;
                if !again {
                    step += 1
                }
                continue;
            }
            Err(Failed::Nothing(_, e) | Failed::Other(e)) => e,
        };
        trace::note("rdp", &format!("{label}: {e}"));
        if !way.vpn_just_started() {
            return Err(e);
        }
        (step, again) = (0, false);
        tokio::time::sleep(Duration::from_secs(1)).await
    };
    // Byte 11: 2 = the server accepts TLS/NLA, 3 = refusal. Without an answer the server speaks only the old RDP
    // encryption.
    if answer[11] == 3 {
        let _ = ws.send(Message::binary(der::failure(2, Some(&answer)))).await;
        return Err(tr!("Il server ha rifiutato il tipo di sicurezza richiesto"));
    }
    if answer[11] != 2 || answer[15..19] == [0; 4] {
        return Err(tr!("Il server offre solo la vecchia sicurezza RDP senza TLS: attiva TLS o NLA sul server"));
    }
    let Some((sec, chain)) = sec else { return Err(tr!("Risposta RDP non valida")) };
    if chain.is_empty() {
        return Err(tr!("Il server RDP non ha presentato un certificato"));
    }
    let fp = fingerprint(&chain[0]);
    if !trust(app, &win, session, &fp, &tr!("l'identità del certificato RDP")).await {
        return Err(tr!("Certificato di {0} non accettato", label));
    }
    // Without NLA the password reaches whoever answers in readable form: someone in the middle could remove NLA from
    // the choice precisely for this.
    if matches!(u32::from_le_bytes([answer[15], answer[16], answer[17], answer[18]]), 2 | 8) {
        ident::set_level(app, session, "nla")
    } else {
        match ident::level(app, session).as_deref() {
            Some("tls") => {}
            Some("nla") => {
                return Err(tr!(
                    "{0} prima proteggeva la password con NLA e adesso dice di non saperlo fare: qualcuno potrebbe essersi messo in mezzo. La password non è stata inviata. Se il cambio è voluto, crea di nuovo la sessione.",
                    s(session, "name")
                ));
            }
            _ => {
                if !app
                    .confirm_in(
                        &win,
                        tr!("Collegarsi a {0} senza NLA?", s(session, "name")),
                        tr!("Questo server non usa NLA (autenticazione a livello di rete): la tua password arriva leggibile a chi risponde. È normale con xrdp su Linux. Con un server Windows no: annulla e controlla."),
                        tr!("Continua lo stesso"),
                        true,
                    )
                    .await
                {
                    return Err(tr!("Annullato"));
                }
                ident::set_level(app, session, "tls")
            }
        }
    }
    ws.send(Message::binary(der::response(&answer, &chain, host))).await.map_err(|e| e.to_string())?;
    let _live = Counted::new(app);
    pipe(ws, sec, 60).await;
    Ok(())
}
/// xrdp signs in by itself only if the client asks for it (INFO_AUTOLOGON): IronRDP in the browser doesn't, and the
/// server would show its own window, without the password it has already received. Turns on that flag in the packet
/// with user name and password, if both are there. `true` = packet found, no need to look any more.
fn autologon(d: &mut [u8]) -> bool {
    let mut i = 0;
    while i + 15 < d.len() && d[i] == 3 {
        let n = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        if n < 16 || i + n > d.len() {
            return false;
        }
        let p = &mut d[i..i + n];
        i += n;
        if p[4..7] != [2, 0xf0, 0x80] || p[7] != 0x64 {
            continue;
        }
        let o = if p[13] & 0x80 != 0 { 15 } else { 14 };
        if p.len() < o + 22 || p[o] & 0x40 == 0 {
            continue;
        }
        let size = |k: usize| u16::from_le_bytes([p[o + k], p[o + k + 1]]);
        if size(14) > 0 && size(16) > 0 {
            p[o + 8] |= 8
        }
        return true;
    }
    false
}
/// The two directions are independent and each waits for whoever receives: no unlimited queues.
async fn pipe<S: AsyncRead + AsyncWrite>(ws: &mut Ws, sec: S, mut logon: u8) {
    let (mut out, mut inp) = ws.split();
    let (mut r, mut w) = tokio::io::split(sec);
    let rdp = AtomicBool::new(false);
    let mut order = Restart::default();
    let down = async {
        let mut b = vec![0; 65536];
        while let Ok(n) = r.read(&mut b).await {
            if n == 0 {
                break;
            }
            let v = if rdp.load(SeqCst) { order.push(&b[..n]) } else { b[..n].to_vec() };
            if !v.is_empty() && out.send(Message::binary(v)).await.is_err() {
                break;
            }
        }
    };
    let up = async {
        while let Some(Ok(m)) = inp.next().await {
            match m {
                Message::Binary(d) => {
                    let mut d = Vec::from(d);
                    if logon > 0 {
                        if modern(&mut d) {
                            rdp.store(true, SeqCst)
                        }
                        logon = if autologon(&mut d) { 0 } else { logon - 1 }
                    }
                    if w.write_all(&d).await.is_err() || w.flush().await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    };
    tokio::select! { () = down => {} () = up => {} }
}

#[cfg(test)]
#[test]
fn cautious_choices() {
    assert_eq!(
        (
            best(&[19, 2, 6], false),
            best(&[19, 2], false),
            best(&[2, 30], true),
            best(&[2, 30], false),
            best(&[19], true),
            best(&[5, 129], true)
        ),
        (Some(6), Some(2), Some(30), Some(2), Some(19), None)
    );
}
#[cfg(test)]
#[test]
fn vnc_versions() {
    for (v, ok) in [
        (b"RFB 003.008\n", true),
        (b"RFB 005.000\n", true),
        (b"RFB 000.000\n", false),
        (b"RFB 003.00x\n", false),
        (b"RFB 003.008 ", false),
    ] {
        assert_eq!(version(v), ok)
    }
}
#[cfg(test)]
#[test]
fn sign_in_alone() {
    let info = |user: u16, pass: u16, big: bool| {
        let mut b = vec![0x64, 0, 6, 3, 0xeb, 0x70];
        let mut x = vec![0x40, 0, 0, 0, 0, 0, 0, 0, 0x33, 1, 0, 0, 0, 0];
        x.extend(user.to_le_bytes());
        x.extend(pass.to_le_bytes());
        x.extend([0; 90]);
        if big {
            b.push(0x80)
        }
        b.push(x.len() as u8);
        b.extend(x);
        let mut p = vec![3, 0];
        p.extend((b.len() as u16 + 7).to_be_bytes());
        p.extend([2, 0xf0, 0x80]);
        p.extend(b);
        p
    };
    for big in [false, true] {
        let o = if big { 23 } else { 22 };
        let mut p = info(12, 16, big);
        let was = p.clone();
        assert!(autologon(&mut p));
        assert_eq!(p[o], 0x3b);
        p[o] = 0x33;
        assert_eq!(p, was);
        let mut p = info(12, 0, big);
        assert!(autologon(&mut p));
        assert_eq!(p, info(12, 0, big))
    }
    let mut two = [vec![3, 0, 0, 16, 2, 0xf0, 0x80, 0x38, 0, 6, 3, 0xeb, 0, 0, 0, 0], info(2, 2, false)].concat();
    assert!(autologon(&mut two));
    assert_eq!(two[16 + 22], 0x3b);
    for x in
        [vec![], vec![0x30, 5, 1, 2], vec![3, 0, 0xff, 0xff, 2, 0xf0, 0x80, 0x64], info(2, 2, false)[..30].to_vec()]
    {
        let mut y = x.clone();
        assert!(!autologon(&mut y));
        assert_eq!(x, y)
    }
}

#[cfg(test)]
mod groups {
    use super::*;
    #[test]
    fn hybrids_first() {
        let names = |pqc| {
            let c = tls_config(false, pqc);
            c.crypto_provider().kx_groups.iter().map(|g| format!("{:?}", g.name())).collect::<Vec<_>>()
        };
        let classic = ["secp384r1", "X25519", "secp256r1"];
        assert_eq!(names(false), [&["X25519MLKEM768"][..], &classic].concat());
        assert_eq!(
            names(true),
            [&["X25519MLKEM768", "secp384r1MLKEM1024", "secp256r1MLKEM768"][..], &classic].concat()
        );
    }
    /// The keys ready in the first message, read from the bytes that really leave.
    fn ready(pqc: bool) -> Vec<u16> {
        let mut c = rustls::ClientConnection::new(tls_config(false, pqc), "server.test".try_into().unwrap()).unwrap();
        let mut b = vec![];
        c.write_tls(&mut b).unwrap();
        let n = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]) as usize;
        let mut i = 43; // after record, message, version and random: session, ciphers, compression, extensions
        i += 1 + b[i] as usize;
        i += 2 + n(i);
        i += 1 + b[i] as usize;
        i += 2;
        while n(i) != 51 {
            i += 4 + n(i + 2)
        }
        let end = i + 6 + n(i + 4);
        i += 6;
        let mut l = vec![];
        while i < end {
            l.push(n(i) as u16);
            i += 4 + n(i + 2)
        }
        l
    }
    #[test]
    fn a_single_ready_key() {
        assert_eq!((ready(false), ready(true)), (vec![0x11ec, 0x0018], vec![0x11ec]))
    }
}
