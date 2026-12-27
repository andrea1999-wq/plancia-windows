//! Ponte locale tra la finestra (IronRDP, noVNC) e il server RDP o VNC. Ascolta solo su 127.0.0.1 e vuole un biglietto monouso.
use crate::{app::App, ssh::{Boxed, Way, s, trust}, tr, trace, vault};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering::SeqCst}}, time::{Duration, Instant}};
use tokio::{io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt}, net::{TcpListener, TcpStream}, sync::OnceCell, time::timeout};
use tokio_rustls::{TlsConnector, client::TlsStream, rustls::{self, ClientConfig, DigitallySignedStruct, SignatureScheme, client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier}, crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature}, pki_types::{CertificateDer, ServerName, UnixTime}}};
use tokio_tungstenite::{WebSocketStream, accept_hdr_async, tungstenite::{Message, handshake::server::{Request, Response}}};

/// Codifica DER del protocollo RDCleanPath usato da IronRDP (versione 3390).
mod der {
    pub fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let n = body.len(); let mut o = vec![tag];
        match n { 0..128 => o.push(n as u8), 128..256 => o.extend([0x81, n as u8]), 256..65536 => o.extend([0x82, (n >> 8) as u8, n as u8]), _ => o.extend([0x83, (n >> 16) as u8, (n >> 8) as u8, n as u8]) }
        o.extend(body); o
    }
    pub fn ctx(n: u8, body: &[u8]) -> Vec<u8> { tlv(0xa0 | n, body) }
    fn int(n: u16) -> Vec<u8> { let b = n.to_be_bytes(); let mut v = if b[0] == 0 { vec![b[1]] } else { b.to_vec() }; if v[0] & 128 != 0 { v.insert(0, 0) } tlv(2, &v) }
    /// (etichetta, inizio, fine). None = servono altri byte.
    fn read(b: &[u8], o: usize) -> Result<Option<(u8, usize, usize)>, ()> {
        let (Some(&tag), Some(&l)) = (b.get(o), b.get(o + 1)) else { return Ok(None) }; if l & 128 == 0 { return Ok(Some((tag, o + 2, o + 2 + l as usize))) }
        let n = (l & 127) as usize; if !(1..=4).contains(&n) { return Err(()) } let Some(x) = b.get(o + 2..o + 2 + n) else { return Ok(None) };
        let len = x.iter().fold(0usize, |a, &c| a << 8 | c as usize); if len > 1 << 20 { return Err(()) } Ok(Some((tag, o + 2 + n, o + 2 + n + len)))
    }
    #[derive(Default, Debug, PartialEq)] pub struct Request { pub auth: String, pub x224: Vec<u8> }
    pub fn request(b: &[u8]) -> Result<Option<Request>, ()> {
        let Some((tag, mut o, end)) = read(b, 0)? else { return Ok(None) }; if tag != 0x30 { return Err(()) } if b.len() < end { return Ok(None) }
        let (mut r, mut version) = (Request::default(), vec![]);
        while o < end {
            let (t, a, z) = read(b, o)?.filter(|f| f.2 <= end).ok_or(())?; let (_, x, y) = read(b, a)?.filter(|v| v.2 <= z).ok_or(())?; let body = b[x..y].to_vec();
            match t & 31 { 0 => version = body, 3 => r.auth = String::from_utf8(body).map_err(|_| ())?, 6 => r.x224 = body, _ => {} } o = z
        }
        if version != 3390u16.to_be_bytes() { return Err(()) } Ok(Some(r))
    }
    pub fn response(x224: &[u8], chain: &[Vec<u8>], addr: &str) -> Vec<u8> { tlv(0x30, &[ctx(0, &int(3390)), ctx(6, &tlv(4, x224)), ctx(7, &tlv(0x30, &chain.iter().flat_map(|c| tlv(4, c)).collect::<Vec<_>>())), ctx(9, &tlv(0x0c, addr.as_bytes()))].concat()) }
    pub fn failure(code: u16, x224: Option<&[u8]>) -> Vec<u8> { let mut o = [ctx(0, &int(3390)), ctx(1, &tlv(0x30, &ctx(0, &int(code))))].concat(); if let Some(x) = x224 { o.extend(ctx(6, &tlv(4, x))) } tlv(0x30, &o) }
    #[cfg(test)]
    #[test]
    fn andata_e_ritorno() {
        let b = tlv(0x30, &[ctx(0, &int(3390)), ctx(3, &tlv(0x0c, b"biglietto")), ctx(6, &tlv(4, &[7; 300]))].concat());
        assert_eq!(request(&b[..b.len() - 1]), Ok(None)); assert_eq!(request(&b), Ok(Some(Request { auth: "biglietto".into(), x224: vec![7; 300] }))); assert_eq!(request(&[0x31, 0]), Err(()));
        assert_eq!(int(3390), [2, 2, 0x0d, 0x3e]); assert_eq!(int(200), [2, 2, 0, 200])
    }
}

/// Il certificato RDP è quasi sempre autofirmato: l'identità si controlla con l'impronta (trust), non con le CA. La firma dello scambio si verifica sempre.
#[derive(Debug)]
struct ByPrint(Arc<CryptoProvider>);
impl ServerCertVerifier for ByPrint {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> { Ok(ServerCertVerified::assertion()) }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> { verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms) }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> { verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms) }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.0.signature_verification_algorithms.supported_schemes() }
}
/// `old` = solo TLS 1.2. Chi la usa più volte riprende la stessa sessione TLS: certi server FTP lo pretendono per i file.
const OLD: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS12];
#[allow(deprecated)] // ring basta: i server RDP non usano ancora scambi post-quantistici
pub fn tls_config(old: bool) -> Arc<ClientConfig> { let p = Arc::new(ring::default_provider()); Arc::new(ClientConfig::builder_with_provider(p.clone()).with_protocol_versions(if old { OLD } else { rustls::ALL_VERSIONS }).unwrap().dangerous().with_custom_certificate_verifier(Arc::new(ByPrint(p))).with_no_client_auth()) }
pub async fn tls(c: Arc<ClientConfig>, raw: Boxed, host: &str) -> std::io::Result<TlsStream<Boxed>> {
    let name = ServerName::try_from(host.trim_matches(['[', ']']).to_string()).unwrap_or(ServerName::IpAddress(std::net::Ipv4Addr::UNSPECIFIED.into())); // senza un nome valido non si manda
    timeout(Duration::from_secs(20), TlsConnector::from(c).connect(name, raw)).await.unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))
}
pub fn fingerprint(cert: &[u8]) -> String { format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(cert))) }
/// Impronta del certificato presentato dal server.
pub fn print(t: &TlsStream<Boxed>) -> Option<String> { t.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c)) }
async fn tpkt(r: &mut Boxed) -> Result<Vec<u8>, String> {
    let f = async {
        let shut = |_| tr!("Il server RDP ha chiuso la connessione"); let mut b = vec![0; 4]; r.read_exact(&mut b).await.map_err(shut)?;
        if b[0] != 3 { return Err(tr!("Su questa porta non risponde un server RDP")) } let n = u16::from_be_bytes([b[2], b[3]]) as usize; if !(11..=1024).contains(&n) { return Err(tr!("Risposta RDP non valida")) }
        b.resize(n, 0); r.read_exact(&mut b[4..]).await.map_err(shut)?; b.resize(n.max(19), 0); Ok(b)
    };
    timeout(Duration::from_secs(15), f).await.unwrap_or_else(|_| Err(tr!("Il server RDP non risponde")))
}

#[derive(Default)]
pub struct Bridge { port: OnceCell<u16>, tickets: Mutex<HashMap<String, (Value, Instant)>>, /** Desktop remoti collegati, in finestra o in scheda. */ pub live: AtomicUsize }
struct Counted(&'static App);
impl Counted { fn new(app: &'static App) -> Self { app.rdp.live.fetch_add(1, SeqCst); Self(app) } }
impl Drop for Counted { fn drop(&mut self) { self.0.rdp.live.fetch_sub(1, SeqCst); } }
type Ws = WebSocketStream<TcpStream>;

pub async fn ticket(app: &'static App, session: Value) -> Result<(String, String), String> {
    let port = *app.rdp.port.get_or_try_init(|| async {
        let l = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?; let port = l.local_addr().map_err(|e| e.to_string())?.port();
        tokio::spawn(async move { loop { if let Ok((c, _)) = l.accept().await { let _ = c.set_nodelay(true); tokio::spawn(serve(app, c)); } } }); Ok::<_, String>(port)
    }).await?;
    let token = vault::hex::<24>()?; let mut t = app.rdp.tickets.lock().unwrap(); t.retain(|_, v| v.1.elapsed().as_secs() < 60); t.insert(token.clone(), (session, Instant::now()));
    Ok((format!("ws://127.0.0.1:{port}/"), token))
}
#[allow(clippy::result_large_err)]
async fn serve(app: &'static App, c: TcpStream) {
    let mut path = String::new(); let Ok(Ok(mut ws)) = timeout(Duration::from_secs(15), accept_hdr_async(c, |q: &Request, r: Response| { path = q.uri().path().to_string(); Ok(r) })).await else { return };
    if let Some(t) = path.strip_prefix("/vnc/") {
        let Some((x, _)) = app.rdp.tickets.lock().unwrap().remove(t).filter(|t| t.1.elapsed().as_secs() < 60 && t.0["kind"] == "vnc") else { return }; let id = s(&x, "id"); let win = app.window_of(id);
        let r = async { let way = Way::open(app, &win, &x).await?; let c = way.dial(s(&x, "host"), x["port"].as_u64().unwrap_or(5900) as u16).await?; let _live = Counted::new(app); pipe(&mut ws, c, 0).await; Ok::<_, String>(()) }.await;
        if let Err(m) = r { for w in ["main".into(), format!("desk-{id}")] { app.send(&w, "vnc-error", json!({ "id": id, "message": m })) } } let _ = ws.close(None).await; return
    }
    let early = async {
        let mut b = vec![];
        loop { if let Message::Binary(d) = ws.next().await?.ok()? { b.extend_from_slice(&d); if b.len() > 1 << 20 { return None } if let Some(r) = der::request(&b).ok()? { return Some(r) } } }
    };
    let Ok(Some(r)) = timeout(Duration::from_secs(15), early).await else { return };
    // La destinazione è quella salvata nella sessione, mai quella scritta nella richiesta.
    let Some((session, _)) = app.rdp.tickets.lock().unwrap().remove(&r.auth).filter(|t| t.1.elapsed().as_secs() < 60 && !r.x224.is_empty()) else { return };
    if let Err(m) = bridge(app, &mut ws, &session, &r.x224).await { let id = s(&session, "id"); for w in ["main".into(), format!("desk-{id}")] { app.send(&w, "rdp-error", json!({ "id": id, "message": m })) } let _ = ws.send(Message::binary(der::failure(1, None))).await; }
    let _ = ws.close(None).await;
}
/// Impronta del certificato di un server RDP, senza accedere.
pub async fn identity(mut raw: Boxed, host: &str) -> Option<String> {
    raw.write_all(&[3, 0, 0, 19, 14, 0xe0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 3, 0, 0, 0]).await.ok()?; let a = tpkt(&mut raw).await.ok()?; if a[11] != 2 { return None }
    let t = tls(tls_config(false), raw, host).await.ok()?; t.get_ref().1.peer_certificates()?.first().map(|c| fingerprint(c))
}
/// Primo scambio con il server; con TLS se lo accetta.
async fn hello(mut raw: Boxed, host: &str, x224: &[u8]) -> Result<(Vec<u8>, Option<TlsStream<Boxed>>), String> {
    raw.write_all(x224).await.map_err(|e| e.to_string())?; let answer = tpkt(&mut raw).await?; if answer[11] != 2 || answer[15..19] == [0; 4] { return Ok((answer, None)) }
    let sec = tls(tls_config(false), raw, host).await.map_err(|e| tr!("TLS con il server RDP non riuscito: {0}", e))?; Ok((answer, Some(sec)))
}
async fn bridge(app: &'static App, ws: &mut Ws, session: &Value, x224: &[u8]) -> Result<(), String> {
    let (host, port, win) = (s(session, "host"), session["port"].as_u64().unwrap_or(3389) as u16, app.window_of(s(session, "id"))); let label = format!("{host}:{port}");
    let way = Way::open(app, &win, session).await?;
    let (answer, sec) = loop { let raw = way.dial(host, port).await?; match hello(raw, host, x224).await { Ok(x) => break x, Err(e) => { trace::note("rdp", &format!("{label}: {e}")); if !way.fresh() { return Err(e) } tokio::time::sleep(Duration::from_secs(1)).await } } };
    // Byte 11: 2 = il server accetta TLS/NLA, 3 = rifiuto. Senza risposta il server parla solo la vecchia cifratura RDP.
    if answer[11] == 3 { let _ = ws.send(Message::binary(der::failure(2, Some(&answer)))).await; return Err(tr!("Il server ha rifiutato il tipo di sicurezza richiesto")) }
    if answer[11] != 2 || answer[15..19] == [0; 4] { return Err(tr!("Il server offre solo la vecchia sicurezza RDP senza TLS: attiva TLS o NLA sul server")) }
    let Some(sec) = sec else { return Err(tr!("Risposta RDP non valida")) };
    let chain: Vec<Vec<u8>> = sec.get_ref().1.peer_certificates().unwrap_or_default().iter().map(|c| c.to_vec()).collect(); if chain.is_empty() { return Err(tr!("Il server RDP non ha presentato un certificato")) }
    let fp = fingerprint(&chain[0]);
    if !trust(app, &win, session, &fp, &tr!("l'identità del certificato RDP")).await { return Err(tr!("Certificato di {0} non accettato", label)) }
    ws.send(Message::binary(der::response(&answer, &chain, host))).await.map_err(|e| e.to_string())?; let _live = Counted::new(app); pipe(ws, sec, 60).await; Ok(())
}
/// xrdp entra da solo solo se il client lo chiede (INFO_AUTOLOGON): IronRDP nel browser non lo fa e il server mostrerebbe la sua finestra, senza la password che ha già ricevuto.
/// Accende quel segnale nel pacchetto con utente e password, se ci sono tutti e due. `true` = pacchetto trovato, non serve più cercare.
fn autologon(d: &mut [u8]) -> bool {
    let mut i = 0;
    while i + 15 < d.len() && d[i] == 3 {
        let n = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize; if n < 16 || i + n > d.len() { return false } let p = &mut d[i..i + n]; i += n; if p[4..7] != [2, 0xf0, 0x80] || p[7] != 0x64 { continue }
        let o = if p[13] & 0x80 != 0 { 15 } else { 14 }; if p.len() < o + 22 || p[o] & 0x40 == 0 { continue } let size = |k: usize| u16::from_le_bytes([p[o + k], p[o + k + 1]]); if size(14) > 0 && size(16) > 0 { p[o + 8] |= 8 } return true
    }
    false
}
/// I due versi sono indipendenti e ognuno aspetta chi riceve: niente code senza limite.
async fn pipe<S: AsyncRead + AsyncWrite>(ws: &mut Ws, sec: S, mut logon: u8) {
    let (mut out, mut inp) = ws.split(); let (mut r, mut w) = tokio::io::split(sec);
    let down = async { let mut b = vec![0; 65536]; while let Ok(n) = r.read(&mut b).await { if n == 0 || out.send(Message::binary(b[..n].to_vec())).await.is_err() { break } } };
    let up = async { while let Some(Ok(m)) = inp.next().await { match m { Message::Binary(d) => { let mut d = Vec::from(d); if logon > 0 { logon = if autologon(&mut d) { 0 } else { logon - 1 } } if w.write_all(&d).await.is_err() || w.flush().await.is_err() { break } } Message::Close(_) => break, _ => {} } } };
    tokio::select! { () = down => {} () = up => {} }
}

#[cfg(test)]
#[test]
fn accesso_da_solo() {
    let info = |user: u16, pass: u16, big: bool| { let mut b = vec![0x64, 0, 6, 3, 0xeb, 0x70]; let mut x = vec![0x40, 0, 0, 0, 0, 0, 0, 0, 0x33, 1, 0, 0, 0, 0]; x.extend(user.to_le_bytes()); x.extend(pass.to_le_bytes()); x.extend([0; 90]); if big { b.push(0x80) } b.push(x.len() as u8); b.extend(x); let mut p = vec![3, 0]; p.extend((b.len() as u16 + 7).to_be_bytes()); p.extend([2, 0xf0, 0x80]); p.extend(b); p };
    for big in [false, true] { let o = if big { 23 } else { 22 }; let mut p = info(12, 16, big); let was = p.clone(); assert!(autologon(&mut p)); assert_eq!(p[o], 0x3b); p[o] = 0x33; assert_eq!(p, was); let mut p = info(12, 0, big); assert!(autologon(&mut p)); assert_eq!(p, info(12, 0, big)) }
    let mut two = [vec![3, 0, 0, 16, 2, 0xf0, 0x80, 0x38, 0, 6, 3, 0xeb, 0, 0, 0, 0], info(2, 2, false)].concat(); assert!(autologon(&mut two)); assert_eq!(two[16 + 22], 0x3b);
    for x in [vec![], vec![0x30, 5, 1, 2], vec![3, 0, 0xff, 0xff, 2, 0xf0, 0x80, 0x64], info(2, 2, false)[..30].to_vec()] { let mut y = x.clone(); assert!(!autologon(&mut y)); assert_eq!(x, y) }
}
