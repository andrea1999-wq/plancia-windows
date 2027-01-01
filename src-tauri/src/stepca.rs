//! Short-lived SSH certificates from a step-ca server: with a provisioner's password (JWK) or in the browser (OIDC).
use crate::{
    app::{App, Q, heavy},
    cert, peer,
    risk::hidden,
    ssh::{self, Way, s},
    tr, trace,
    tunnels::{self, Proxy},
    vault,
};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
    aes::{
        Aes128,
        cipher::{BlockDecrypt, generic_array::GenericArray},
    },
};
use aws_lc_rs::{pbkdf2, rand::SystemRandom, signature};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64},
};
use reqwest::{Client, ClientBuilder, RequestBuilder, Url};
use russh::keys::Certificate;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri_plugin_opener::OpenerExt;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

type E<T> = Result<T, String>;

/// Certificates and opened provisioner keys: in memory only, until Plancia locks.
#[derive(Default)]
pub struct Certs {
    got: Mutex<HashMap<String, Got>>,
    slots: Mutex<HashMap<String, Arc<Slot>>>,
}
#[derive(Default)]
struct Got {
    from: Vec<u8>,
    /// The encryptedKey it came from, and the opened key: if the password changes on the CA, the first one does too.
    jwk: Option<(String, Zeroizing<String>)>,
    /// User → certificate.
    certs: HashMap<String, Certificate>,
}
impl Certs {
    /// What is known for a key. If the entry is no longer the same, perhaps changed on another PC, it starts again.
    fn with<T>(&self, k: &Value, f: impl FnOnce(&mut Got) -> T) -> T {
        let from = Sha256::digest(json!([k["stepCa"], k["privateKey"]]).to_string()).to_vec();
        let mut all = self.got.lock().unwrap();
        let g = all.entry(s(k, "id").into()).or_default();
        if g.from != from {
            *g = Got { from, ..Got::default() }
        }
        f(g)
    }
    /// The certificate for this user, if it still lasts long enough to sign in.
    pub fn ready(&self, k: &Value, user: &str) -> Option<Certificate> {
        self.with(k, |g| g.certs.get(user).filter(|c| c.valid_before() > now() + 30).cloned())
    }
    /// The server doesn't want it: the next connection asks for another one.
    pub fn forget(&self, k: &Value, user: &str) {
        self.with(k, |g| _ = g.certs.remove(user))
    }
    /// What arrives after Plancia has locked isn't kept.
    fn keep(&self, app: &App, k: &Value, f: impl FnOnce(&mut Got)) {
        self.with(k, |g| {
            if app.store.status() == "aperto" {
                f(g)
            }
        })
    }
    pub fn clear(&self) {
        self.got.lock().unwrap().clear()
    }
}
fn now() -> u64 {
    vault::now() as u64 / 1000
}

/// One request at a time for each key. Whoever was already waiting for the same thing gets the same answer, "Annullato"
/// included: five tabs opened together ask only once.
#[derive(Default)]
struct Slot {
    busy: tokio::sync::Mutex<()>,
    /// User and VPN → how many times it failed, and how the last time. For another user, or through another VPN, it may
    /// well work.
    failed: Mutex<HashMap<String, (u64, String)>>,
}
async fn once<T>(slot: &Slot, what: &str, ready: impl Fn() -> Option<T>, make: impl Future<Output = E<T>>) -> E<T> {
    let failed = || slot.failed.lock().unwrap().get(what).cloned().unwrap_or_default();
    let before = failed().0;
    let _mine = slot.busy.lock().await;
    if let Some(t) = ready() {
        return Ok(t);
    }
    let (n, e) = failed();
    if n != before {
        return Err(e);
    }
    let r = make.await;
    if let Err(e) = &r {
        slot.failed.lock().unwrap().insert(what.into(), (n + 1, e.clone()));
    }
    r
}

/// A certificate for this session's key and this user. `vpn` is that of the connection.
pub async fn certificate(app: &'static App, win: &str, x: &Value, user: &str, vpn: Option<&str>) -> E<Certificate> {
    let k = app
        .store
        .get_as(s(x, "keyId"), "key")
        .ok_or_else(|| tr!("La chiave SSH scelta non esiste più: modificala nella sessione"))?;
    let slot = app.stepca.slots.lock().unwrap().entry(s(&k, "id").into()).or_default().clone();
    let what = json!([user, vpn]).to_string();
    once(&slot, &what, || app.stepca.ready(&k, user), issue(app, win, x, &k, user, vpn)).await
}
async fn issue(app: &'static App, win: &str, x: &Value, k: &Value, user: &str, vpn: Option<&str>) -> E<Certificate> {
    let (conf, name) = (&k["stepCa"], s(k, "name"));
    let provisioner = s(conf, "provisioner");
    let ca = reach(app, win, s(conf, "url"), s(conf, "fingerprint"), vpn).await?;
    let p = ca
        .list
        .iter()
        .find(|p| usable(p) && s(p, "name") == provisioner)
        .ok_or_else(|| tr!("Il provisioner {0} non esiste più sulla CA: modificalo nella sessione", provisioner))?;
    // Whoever types a password or signs in must see which session wants it, and for which CA.
    let who = ssh::who(x) + "\n" + &tr!("CA: {0}", site(&ca.url));
    let ott = if p["type"] == "OIDC" {
        browser_token(app, win, p, &who).await?
    } else {
        let jwk = opened(app, win, k, p, &who).await?;
        sign(&jwk, s(&p["key"], "kid"), &claims(conf, name, user, &vault::hex::<32>()?))
            .ok_or_else(|| unusable(provisioner))?
    };
    let key = ssh::load_key(s(k, "privateKey"), None).map_err(|e| tr!("Chiave \"{0}\" non leggibile: {1}", name, e))?;
    let body = json!({
        "publicKey": STANDARD.encode(key.public_key().to_bytes().map_err(|e| e.to_string())?),
        "ott": ott,
        "certType": "user",
        "keyID": name,
        "principals": [user],
    });
    let r = read(ca.http.post(format!("{}/ssh/sign", ca.url)).json(&body)).await.map_err(|e| silent(&ca.url, &e))?;
    if r.status != 201 {
        trace::note("step-ca", &format!("{} rifiuta: {}", site(&ca.url), r.status));
        // The answer to a refused token is always the same, whatever the reason.
        if r.status == 401 {
            return Err(tr!(
                "La CA ha rifiutato la richiesta. Controlla l'indirizzo e che il provisioner {0} possa firmare certificati SSH. Il motivo preciso è nel registro della CA.",
                provisioner
            ));
        }
        say(app, &site(&ca.url), s(&r.body, "message"));
        return Err(tr!("La CA ha rifiutato la richiesta ({0})", r.status));
    }
    let c = STANDARD
        .decode(s(&r.body, "crt"))
        .ok()
        .and_then(|b| Certificate::from_bytes(&b).ok())
        .filter(|c| c.cert_type().is_user() && c.public_key() == key.public_key().key_data())
        .ok_or_else(|| tr!("La CA ha mandato un certificato che non va bene per questa chiave"))?;
    cert::dates(&c, name)?;
    trace::note("step-ca", &format!("certificato da {}, vale {} s", site(&ca.url), c.valid_before() - now()));
    app.stepca.keep(app, k, |g| _ = g.certs.insert(user.into(), c.clone()));
    Ok(c)
}
/// What others write goes only to the user: the AI reads the errors.
fn say(app: &App, from: &str, text: &str) {
    let text = cert::brief(text, 200);
    if !text.is_empty() {
        app.send("main", "notice", json!({ "message": tr!("Risposta di {0}: {1}", from, text), "bad": true }))
    }
}

// ---------- The CA ----------
struct Ca {
    http: Client,
    url: String,
    list: Vec<Value>,
    _proxy: Option<Proxy>,
}
/// Only https, without what doesn't belong in an address. It has to be the one in the CA's configuration: the tokens are
/// made out to it.
pub fn clean_url(t: &str) -> E<String> {
    let t = if t.contains("://") { t.into() } else { format!("https://{t}") };
    Url::parse(&t)
        .ok()
        .filter(|u| u.scheme() == "https" && u.username().is_empty() && u.password().is_none())
        .filter(|u| u.query().is_none() && u.fragment().is_none() && u.host_str().is_some())
        .map(|u| u.as_str().trim_end_matches('/').into())
        .ok_or_else(|| tr!("L'indirizzo della CA deve iniziare con https://"))
}
pub fn clean_fingerprint(t: &str) -> E<String> {
    let t: String = t.chars().filter(|c| *c != ':' && !c.is_whitespace()).collect::<String>().to_lowercase();
    if !t.is_empty() && (t.len() != 64 || !t.bytes().all(|c| c.is_ascii_hexdigit())) {
        return Err(tr!("L'impronta deve avere 64 cifre esadecimali"));
    }
    Ok(t)
}
/// Host, and port if it isn't the usual one.
fn site(url: &str) -> String {
    let Ok(u) = Url::parse(url) else { return String::new() };
    u.host_str().unwrap_or("").to_string() + &u.port().map_or(String::new(), |p| format!(":{p}"))
}
/// Can Plancia use this provisioner for SSH certificates?
fn usable(p: &Value) -> bool {
    let name = s(p, "name");
    let kind = match s(p, "type") {
        "JWK" => p["encryptedKey"].is_string(),
        "OIDC" => p["clientID"].is_string() && p["configurationEndpoint"].is_string(),
        _ => false,
    };
    // In our questions a line break could pass off as text of ours.
    let good = !name.is_empty() && name.len() <= 200 && !hidden(name) && !name.contains(char::is_control);
    kind && good && p["claims"]["enableSSHCA"] != false
}
/// The provisioners to choose from: name and kind.
pub async fn provisioners(app: &'static App, v: &Value) -> E<Value> {
    let (url, fp) = (clean_url(s(v, "url").trim())?, clean_fingerprint(s(v, "fingerprint"))?);
    let ca = reach(app, "main", &url, &fp, v["vpnId"].as_str().filter(|v| !v.is_empty())).await?;
    let l: Vec<Value> =
        ca.list.iter().filter(|p| usable(p)).map(|p| json!({ "name": p["name"], "type": p["type"] })).collect();
    if l.is_empty() {
        return Err(tr!("Questa CA non ha provisioner per certificati SSH con password o browser"));
    }
    Ok(json!(l))
}

struct Reply {
    status: u16,
    /// The other side's clock.
    date: Option<i64>,
    body: Value,
}
/// What isn't JSON, or is far too long, counts as empty.
async fn read(r: RequestBuilder) -> reqwest::Result<Reply> {
    let mut r = r.send().await?;
    let status = r.status().as_u16();
    let date = r.headers().get("date").and_then(|d| jiff::fmt::rfc2822::parse(d.to_str().ok()?).ok());
    let mut b = Zeroizing::new(vec![]);
    while let Some(c) = r.chunk().await? {
        if b.len() + c.len() > 4 << 20 {
            b.clear();
            break;
        }
        b.extend_from_slice(&c)
    }
    let body = serde_json::from_slice(&b).unwrap_or_default();
    Ok(Reply { status, date: date.map(|d| d.timestamp().as_second()), body })
}
fn client(proxy: Option<&Proxy>, more: impl FnOnce(ClientBuilder) -> ClientBuilder) -> E<Client> {
    // A VPN that has just started may need a while before it lets anything through.
    let (connect, all) = if proxy.is_some() { (30, 45) } else { (5, 15) };
    let mut b = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(connect))
        .timeout(Duration::from_secs(all));
    if let Some(p) = proxy {
        b = b.proxy(reqwest::Proxy::all(format!("socks5h://127.0.0.1:{}", p.port)).map_err(|e| e.to_string())?)
    }
    more(b).build().map_err(|e| e.to_string())
}
fn silent(url: &str, e: &reqwest::Error) -> String {
    trace::note("step-ca", &format!("{}: {e:?}", site(url)));
    tr!("La CA {0} non risponde: controlla rete o VPN", site(url))
}

/// Finds the CA: directly, otherwise inside the VPN. In another network a stranger may answer at that address: a way
/// counts only if the CA that answers is the right one.
async fn reach(app: &'static App, win: &str, url: &str, fp: &str, vpn: Option<&str>) -> E<Ca> {
    let always = |v: &str| app.store.get_as(v, "vpn").is_some_and(|x| x["always"] == true);
    if !vpn.is_some_and(always) {
        let direct = find(url, fp, None).await;
        let (Err(e), Some(_)) = (&direct, vpn) else { return direct };
        trace::note("step-ca", &format!("{}: {e} Provo dalla VPN", site(url)))
    }
    let way = Way::vpn(app, win, vpn.unwrap_or_default()).await?;
    find(url, fp, Some(tunnels::proxy(Arc::new(way)).await?)).await
}
async fn find(url: &str, fp: &str, proxy: Option<Proxy>) -> E<Ca> {
    // The only request to someone still unknown: nothing secret goes out, and what comes back must match the fingerprint.
    let http = if fp.is_empty() {
        client(proxy.as_ref(), |b| b)?
    } else {
        let blind = client(proxy.as_ref(), |b| b.tls_danger_accept_invalid_certs(true))?;
        let r = read(blind.get(format!("{url}/root/{fp}"))).await.map_err(|e| silent(url, &e))?;
        let root = root(s(&r.body, "ca"), fp).ok_or_else(|| {
            tr!(
                "Quella che risponde su {0} non è la CA con questa impronta. Forse sei in un'altra rete e risponde un altro computer. Se la CA è stata rifatta, chiedi la nuova impronta a chi la gestisce.",
                site(url)
            )
        })?;
        client(proxy.as_ref(), |b| b.tls_certs_only([root]))?
    };
    let (mut list, mut cursor) = (vec![], String::new());
    for _ in 0..50 {
        let mut u = Url::parse(&format!("{url}/provisioners?limit=100")).map_err(|e| e.to_string())?;
        if !cursor.is_empty() {
            u.query_pairs_mut().append_pair("cursor", &cursor);
        }
        let mut r = read(http.get(u)).await.map_err(|e| {
            let why = silent(url, &e);
            if !format!("{e:?}").contains("InvalidCertificate") {
                why
            } else if fp.is_empty() {
                tr!("Questo PC non conosce il certificato di {0}: scrivi l'impronta della CA radice", site(url))
            } else {
                tr!(
                    "L'impronta è giusta, ma il certificato di {0} viene da un'altra radice, non vale per questo indirizzo o è scaduto. Usa l'indirizzo della configurazione della CA e controlla l'ora. Se la CA ha una radice nuova, chiedi la nuova impronta. Se davanti c'è un proxy con un certificato valido per i browser, lascia vuota l'impronta.",
                    site(url)
                )
            }
        })?;
        let Some(page) = r.body["provisioners"].as_array_mut().filter(|_| r.status == 200) else {
            return Err(tr!("Su {0} non risponde una CA step-ca", site(url)));
        };
        list.append(page);
        // The CA accepts one minute, and to whoever is refused it doesn't say that this is why.
        if r.date.is_some_and(|d| d.abs_diff(now() as i64) > 60) {
            return Err(tr!("L'orologio di questo PC e quello della CA non vanno d'accordo: correggi l'ora"));
        }
        cursor = s(&r.body, "nextCursor").into();
        if cursor.is_empty() {
            break;
        }
    }
    Ok(Ca { http, url: url.into(), list, _proxy: proxy })
}
fn root(pem: &str, fp: &str) -> Option<reqwest::Certificate> {
    let der = STANDARD.decode(pem.lines().filter(|l| !l.starts_with("-----")).collect::<String>()).ok()?;
    (format!("{:x}", Sha256::digest(&der)) == fp).then(|| reqwest::Certificate::from_der(&der).ok()).flatten()
}

// ---------- With the password ----------
fn unusable(provisioner: &str) -> String {
    tr!("Plancia non sa usare la chiave del provisioner {0}", provisioner)
}
/// The provisioner's key. The password comes from the vault, if the user saved it there, or is asked once until Plancia
/// locks. It is checked here: the CA never gets it.
async fn opened(app: &'static App, win: &str, k: &Value, p: &Value, who: &str) -> E<Zeroizing<String>> {
    let (name, jwe) = (s(p, "name"), s(p, "encryptedKey"));
    let known = |g: &mut Got| g.jwk.as_ref().filter(|j| j.0 == jwe).map(|j| j.1.clone());
    if let Some(j) = app.stepca.with(k, known) {
        return Ok(j);
    }
    let open = async |password: Zeroizing<String>| {
        let e = jwe.to_string();
        let key = heavy(move || open_key(&e, &password)).await.map_err(|e| {
            trace::note("step-ca", e);
            unusable(name)
        })?;
        if let Some(j) = &key {
            app.stepca.keep(app, k, |g| g.jwk = Some((jwe.into(), j.clone())))
        }
        Ok::<_, String>(key)
    };
    let mut wrong = String::new();
    if let Some(saved) = k["password"].as_str() {
        if let Some(j) = open(Zeroizing::new(saved.into())).await? {
            return Ok(j);
        }
        wrong = tr!("La password salvata non va più bene: cambiala nella sessione, in \"Altre opzioni\".") + "\n\n"
    }
    for _ in 0..3 {
        let note = tr!("Serve per il certificato SSH. Resta su questo PC e Plancia la dimentica quando si blocca.");
        let q = Q {
            title: tr!("Password del provisioner {0}", name),
            text: Some(format!("{wrong}{who}\n\n{note}")),
            fields: vec![(tr!("Password"), true)],
            ok: tr!("Continua"),
            ..Q::default()
        };
        let password = app.ask(win, q).await.and_then(|a| a.into_iter().next()).ok_or_else(|| tr!("Annullato"))?;
        if let Some(j) = open(Zeroizing::new(password)).await? {
            return Ok(j);
        }
        wrong = tr!("Password sbagliata: riprova.") + "\n\n"
    }
    Err(tr!("La password del provisioner {0} è sbagliata", name))
}
/// Opens an encryptedKey (JWE, PBES2-HS256+A128KW and A256GCM). `None` = wrong password.
fn open_key(jwe: &str, password: &str) -> Result<Option<Zeroizing<String>>, &'static str> {
    let parts: Vec<&str> = jwe.split('.').collect();
    let [head, wrapped, iv, text, tag] = parts[..] else { return Err("la chiave non è un JWE") };
    let un = |t: &str| B64.decode(t).map_err(|_| "la chiave non è base64");
    let h: Value = serde_json::from_slice(&un(head)?).unwrap_or_default();
    if h["alg"] != "PBES2-HS256+A128KW" || h["enc"] != "A256GCM" {
        return Err("cifratura della chiave sconosciuta");
    }
    // The number comes from the CA: without a limit it could keep this PC busy for hours.
    let rounds = h["p2c"].as_u64().filter(|n| *n <= 1_000_000).and_then(|n| std::num::NonZeroU32::new(n as u32));
    let salt = [b"PBES2-HS256+A128KW\0", &un(s(&h, "p2s"))?[..]].concat();
    let mut kek = Zeroizing::new([0; 16]);
    let rounds = rounds.ok_or("troppi giri per aprire la chiave")?;
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, rounds, &salt, password.as_bytes(), &mut *kek);
    let (iv, data) = (un(iv)?, [un(text)?, un(tag)?].concat());
    let Some(cek) = unwrap(&kek, &un(wrapped)?) else { return Ok(None) };
    if iv.len() != 12 || cek.len() != 32 {
        return Err("misure della chiave sbagliate");
    }
    Aes256Gcm::new_from_slice(&cek)
        .ok()
        .and_then(|c| c.decrypt(Nonce::from_slice(&iv), Payload { msg: &data, aad: head.as_bytes() }).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .map(|t| Some(Zeroizing::new(t)))
        .ok_or("chiave rovinata")
}
/// AES key wrap, RFC 3394. With the wrong key the known bytes at the beginning don't come out.
fn unwrap(kek: &[u8; 16], c: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let n = (c.len() / 8).checked_sub(1).filter(|n| *n > 0 && c.len() % 8 == 0)?;
    let k = Aes128::new(GenericArray::from_slice(kek));
    let (mut a, mut r) = (u64::from_be_bytes(c[..8].try_into().ok()?), Zeroizing::new(c[8..].to_vec()));
    for t in (1..=6 * n).rev() {
        let i = (t - 1) % n * 8;
        let mut b = *GenericArray::from_slice(&[&(a ^ t as u64).to_be_bytes()[..], &r[i..i + 8]].concat());
        k.decrypt_block(&mut b);
        a = u64::from_be_bytes(b[..8].try_into().ok()?);
        r[i..i + 8].copy_from_slice(&b[8..])
    }
    (a == 0xa6a6_a6a6_a6a6_a6a6).then_some(r)
}
/// `aud` comes only from the saved address, never from what the CA answers: a token that ends up at the wrong CA is
/// worth nothing at the right one. Without `iat`: a CA that has just restarted refuses the tokens it finds older.
fn claims(conf: &Value, name: &str, user: &str, id: &str) -> Value {
    json!({
        "iss": conf["provisioner"],
        "aud": format!("{}/1.0/ssh/sign", s(conf, "url")),
        "sub": name,
        "nbf": now(),
        "exp": now() + 300,
        "jti": id,
        "step": { "ssh": { "certType": "user", "keyID": name, "principals": [user], "validAfter": "", "validBefore": "" } },
    })
}
#[derive(Deserialize)]
struct Jwk<'a> {
    alg: &'a str,
    d: &'a str,
    x: &'a str,
    #[serde(default)]
    y: &'a str,
}
/// One-time token (JWT), with an ES256 or Ed25519 key.
fn sign(jwk: &str, kid: &str, claims: &Value) -> Option<String> {
    let j: Jwk = serde_json::from_str(jwk).ok()?;
    let (d, x, y) = (Zeroizing::new(B64.decode(j.d).ok()?), B64.decode(j.x).ok()?, B64.decode(j.y).ok()?);
    let head = json!({ "alg": j.alg, "kid": kid, "typ": "JWT" }).to_string();
    let m = format!("{}.{}", B64.encode(head), B64.encode(claims.to_string()));
    let sig = match j.alg {
        "ES256" => {
            let (rng, kind) = (SystemRandom::new(), &signature::ECDSA_P256_SHA256_FIXED_SIGNING);
            signature::EcdsaKeyPair::from_private_key_and_public_key(kind, &d, &[&[4], &x[..], &y].concat())
                .ok()?
                .sign(&rng, m.as_bytes())
                .ok()?
        }
        "EdDSA" => signature::Ed25519KeyPair::from_seed_and_public_key(&d, &x).ok()?.sign(m.as_bytes()),
        _ => return None,
    };
    Some(format!("{m}.{}", B64.encode(sig)))
}

// ---------- In the browser ----------
/// Of what others write, only a word like "access_denied" gets into an error.
fn failed(why: &str) -> String {
    let word = (1..=40).contains(&why.len()) && why.bytes().all(|c| c.is_ascii_lowercase() || c == b'_');
    tr!("L'accesso nel browser non è riuscito: {0}", if word { why } else { "?" })
}
/// The addresses a sign-in goes through, and whether they belong together: a hostile CA could pair a real sign-in page
/// with a token address of its own. Google always uses these two.
fn sites(conf: &str, issuer: &str, page: &str, token: &str) -> (Vec<String>, bool) {
    let mut l: Vec<String> = vec![];
    for u in [page, token, conf, issuer] {
        let h = site(u);
        if !l.contains(&h) {
            l.push(h)
        }
    }
    let good = l.len() == 1 || l == ["accounts.google.com", "oauth2.googleapis.com"];
    (l, good)
}
/// Authorization code with PKCE, as the step program does. The CA checks the token's signature.
async fn browser_token(app: &'static App, win: &str, p: &Value, who: &str) -> E<String> {
    const KNOWN: &str = "/.well-known/openid-configuration";
    let mut conf = s(p, "configurationEndpoint").to_string();
    if !conf.ends_with(KNOWN) {
        conf = conf.trim_end_matches('/').to_string() + KNOWN
    }
    let https = |u: &str| Url::parse(u).ok().filter(|u| u.scheme() == "https").ok_or_else(|| failed("no_https"));
    let http = client(None, |b| b)?;
    let get = |r: RequestBuilder, u: &Url| {
        let at = site(u.as_str());
        async move {
            read(r).await.map_err(|e| {
                trace::note("step-ca", &format!("{at}: {}", e.without_url()));
                tr!("{0} non risponde: controlla rete o VPN", at)
            })
        }
    };
    let u = https(&conf)?;
    let d = get(http.get(u.clone()), &u).await?.body;
    let (issuer, page, token) = (s(&d, "issuer"), s(&d, "authorization_endpoint"), s(&d, "token_endpoint"));
    let (mut page, token) = (https(page)?, https(token)?);
    let (hosts, good) = sites(&conf, issuer, page.as_str(), token.as_str());

    // Only this PC may bring the answer, whatever address the provisioner names.
    let listen = s(p, "listenAddress");
    let port = listen.rsplit_once(':').and_then(|l| l.1.parse().ok()).unwrap_or(0);
    let l = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|_| tr!("La porta {0}, richiesta dal provisioner, è occupata su questo PC", port))?;
    let name = if listen.starts_with("localhost") { "localhost" } else { "127.0.0.1" };
    let back = format!("http://{name}:{}", l.local_addr().map_err(|e| e.to_string())?.port());
    let (state, nonce) = (vault::hex::<24>()?, vault::hex::<32>()?);
    let secret = Zeroizing::new(vault::hex::<32>()?);
    let scopes: Vec<&str> = p["scopes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let scope = scopes.into_iter().filter(|x| *x != "offline_access").collect::<Vec<_>>().join(" ");
    let own = [
        ("client_id", s(p, "clientID")),
        ("redirect_uri", &back),
        ("response_type", "code"),
        ("scope", if scope.is_empty() { "openid email" } else { &scope }),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge", &B64.encode(Sha256::digest(secret.as_bytes()))),
        ("code_challenge_method", "S256"),
    ];
    let more = p["authParams"].as_array().into_iter().flatten().filter_map(|t| t.as_str()?.split_once('='));
    page.query_pairs_mut().extend_pairs(own).extend_pairs(more.filter(|m| own.iter().all(|o| o.0 != m.0)));

    let mut text = tr!(
        "Il provisioner {0} ti fa accedere su:\n{1}\n\nDopo l'accesso torna qui: Plancia continua da sola.",
        s(p, "name"),
        hosts[0]
    );
    if !good {
        text = tr!(
            "ATTENZIONE: l'accesso passa da indirizzi diversi. Continua solo se li riconosci tutti:\n{0}",
            hosts.join("\n")
        ) + "\n\n"
            + &text
    }
    let answer = answer(&l, &state, issuer);
    tokio::pin!(answer);
    let code = loop {
        let q = Q {
            title: tr!("Accedi nel browser"),
            text: Some(format!("{text}\n\n{who}")),
            danger: !good,
            ok: tr!("Apri la pagina"),
            ..Q::default()
        };
        tokio::select! {
            r = &mut answer => break r?,
            a = app.ask(win, q) => {
                a.ok_or_else(|| tr!("Annullato"))?;
                // Its error repeats the whole address, and with it what the CA wrote there.
                app.h.opener().open_url(page.as_str(), None::<&str>).map_err(|_| failed("no_browser"))?
            }
        }
    };
    let mut form = back.parse::<Url>().map_err(|e| e.to_string())?;
    form.query_pairs_mut().extend_pairs([
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("client_id", s(p, "clientID")),
        ("redirect_uri", &back),
        ("code_verifier", &secret),
    ]);
    // step-ca shows it to everyone, but many providers want it.
    if !s(p, "clientSecret").is_empty() {
        form.query_pairs_mut().append_pair("client_secret", s(p, "clientSecret"));
    }
    let ask = http.post(token.clone()).header("content-type", "application/x-www-form-urlencoded");
    let r = get(ask.body(form.query().unwrap_or("").to_string()), &token).await?;
    let t = s(&r.body, "id_token");
    if t.is_empty() {
        say(app, &site(token.as_str()), s(&r.body, "error_description"));
        return Err(failed(s(&r.body, "error")));
    }
    let body = t.split('.').nth(1).and_then(|b| B64.decode(b).ok()).unwrap_or_default();
    if serde_json::from_slice::<Value>(&body).unwrap_or_default()["nonce"] != *nonce {
        return Err(failed("nonce"));
    }
    Ok(t.into())
}
/// Waits for the browser to come back with the code. Each connection on its own: one that says nothing doesn't block the
/// others.
async fn answer(l: &TcpListener, state: &str, issuer: &str) -> E<String> {
    let mut all = JoinSet::new();
    loop {
        tokio::select! {
            Some(r) = all.join_next() => {
                if let Ok(Ok(Some(r))) = r {
                    return r;
                }
            }
            c = l.accept() => {
                let Ok((c, _)) = c else {
                    sleep(Duration::from_millis(100)).await;
                    continue
                };
                if peer::mine(&c) {
                    let (state, issuer) = (state.to_string(), issuer.to_string());
                    all.spawn(timeout(Duration::from_secs(5), async move { callback(c, &state, &issuer).await }));
                }
            }
        }
    }
}
/// Any page can call this address: without the right `state` nothing it says counts.
async fn callback(mut c: TcpStream, state: &str, issuer: &str) -> Option<E<String>> {
    let mut b = vec![];
    while !b.windows(4).any(|w| w == b"\r\n\r\n") {
        // The cookies of whatever else runs on 127.0.0.1 come along too.
        if b.len() > 65536 || c.read_buf(&mut b).await.ok()? == 0 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&b);
    let path = head.strip_prefix("GET ").and_then(|h| h.split(' ').next()).unwrap_or("");
    let u = Url::parse(&format!("http://127.0.0.1{path}")).ok()?;
    let get = |k: &str| u.query_pairs().find(|q| q.0 == k).map(|q| q.1.into_owned());
    let r = (u.path() == "/" && get("state").as_deref() == Some(state)).then(|| match (get("iss"), get("code")) {
        // "{tenantid}": Microsoft's address for all companies, which the CA completes by itself.
        (Some(i), _) if i != issuer && !issuer.contains("{tenantid}") => Err(failed("iss")),
        (_, Some(code)) => Ok(code),
        _ => Err(failed(&get("error").unwrap_or_default())),
    });
    let (status, text) = match &r {
        Some(Ok(_)) => ("200 OK", tr!("Accesso completato: puoi tornare a Plancia.")),
        Some(Err(e)) => ("200 OK", e.clone()),
        None => ("404 Not Found", String::new()),
    };
    let page = format!("<!doctype html><meta charset=utf-8><title>Plancia</title><p>{text}</p>");
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        page.len()
    );
    let _ = c.write_all((head + &page).as_bytes()).await;
    let _ = c.shutdown().await;
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::{
        PrivateKey,
        ssh_key::{
            certificate::{Builder, CertType},
            private::Ed25519Keypair,
        },
    };
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    /// What the step program wrote for two provisioners, ES256 and Ed25519, with a password for this test only.
    const PASSWORD: &str = "Prova 1 è";
    const EC: &str = "eyJhbGciOiJQQkVTMi1IUzI1NitBMTI4S1ciLCJjdHkiOiJqd2sranNvbiIsImVuYyI6IkEyNTZHQ00iLCJwMmMiOjYwMDAwMCwicDJzIjoiR1l4VUhELTRWeVZldmtnZVN3QkdyZyJ9.9ITt94_wjcAcTTjPLnUahJiP9pYXQBEJMHQnN5Y9fpWQb_07TswIpg.4wFj1BVVR_dxfuPR.YxC44vpgunvLybYOWDXKgrzsKwq2i3AvFuxl1hJndC5gLeVgaevkCqoePzRg9Y6rKxKL5SN1X44PyvtXlWtcIK2QrvTyiQnZmQ4XVJ6INoAjReIMKYDG6DkbXcMGG0tRUR4s4UGmikqyEC90U3YC9iAbAE4p8XerRqnQIVS0rv8e4uInSG5oz0NK_6sEtDAsNXbax3hf9-zEukLs0ai1RY_heGwB9yBO1e-mN66SJI2m4Wp-SZ9SxHLNUEr7v8tc51CFYQ9TFJzNuJf-DfKCk1ItdaKcW5mEzCKFSaRZrL6IHFjM2tYDnnLEdraqC5ny1HskqSJkz8P9Mr0XmcI.w-nBatoLr6_2Em6hB4ZvwQ";
    const EC_PUBLIC: [&str; 2] =
        ["1M92wdkjScHWMlB6u3OXk8VTU0PIEpwHjVgB7TDofY8", "pyHv0ddWdDRqoAWVdijRElOS0j_4ZO3bGf8O7v12Dlk"];
    const ED: &str = "eyJhbGciOiJQQkVTMi1IUzI1NitBMTI4S1ciLCJjdHkiOiJqd2sranNvbiIsImVuYyI6IkEyNTZHQ00iLCJwMmMiOjYwMDAwMCwicDJzIjoiYkpvZmtFYXVmVXZRMEFkWk13bl92USJ9.xpZMnJbIM5GU_4J1QiUQGKr77pVIPyw_CS6q9zA5dK-LhC2M-_fZsg.hSxmYH-dCCbtPhGS.7Kmu5Bo59MU-6JqjtSSG2h8uBhUpPpMUz56Hu4lmO6u6rXLDXuEnLcfN_DnGakOkBA7O2aV6bt0gOJaQr4xnbx95qyCq7zfHJLvmt2nvSjllH9ocnRVnEKn1F1196HWuo6nnTxIAvw7HY-PRVOFzZZ51_XbSHDF3_ZQb2ZF5YIidgXuP8Bdm4TXIzZY6itRW2DnNXSzBKhGvfYsDAnJjoCpuhTtaMQzq3Ir07DSflsZrUFcMOntRJXpw5_I-Onnuz8SlT7jFn5OkL7oaLO41.MAiFaluxfRBl9KRDDug7_w";
    const ED_PUBLIC: &str = "9LjUzl7RIApm84JsbcE3ts5-W4h8bjEAhX-2VMoaBfU";

    #[test]
    fn provisioner_keys() {
        let conf = json!({ "url": "https://ca.example.com:9000", "provisioner": "first" });
        let claims = claims(&conf, "plancia", "mario", "id");
        // Whatever the CA says about itself: the token is only for the saved address.
        assert_eq!(claims["aud"], "https://ca.example.com:9000/1.0/ssh/sign");
        assert_eq!(claims["step"]["ssh"]["principals"], json!(["mario"]));
        assert!(claims["iat"].is_null());
        let un = |t: &str| B64.decode(t).unwrap();
        let ec = [&[4], &un(EC_PUBLIC[0])[..], &un(EC_PUBLIC[1])].concat();
        for (jwe, kind, public) in [
            (EC, &signature::ECDSA_P256_SHA256_FIXED as &dyn signature::VerificationAlgorithm, ec),
            (ED, &signature::ED25519, un(ED_PUBLIC)),
        ] {
            assert_eq!(open_key(jwe, "sbagliata"), Ok(None));
            let jwk = open_key(jwe, PASSWORD).unwrap().unwrap();
            let token = sign(&jwk, "kid", &claims).unwrap();
            let (m, sig) = token.rsplit_once('.').unwrap();
            signature::UnparsedPublicKey::new(kind, public).verify(m.as_bytes(), &un(sig)).unwrap();
            let (head, body) = m.split_once('.').unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&un(head)).unwrap()["kid"], "kid");
            assert_eq!(serde_json::from_slice::<Value>(&un(body)).unwrap(), claims)
        }
        assert!(sign(r#"{"alg":"RS256","d":"","x":""}"#, "kid", &claims).is_none());
        assert!(sign("{}", "kid", &claims).is_none())
    }
    #[test]
    fn keys_that_do_not_open() {
        let (_, rest) = EC.split_once('.').unwrap();
        let with = |head: Value| open_key(&format!("{}.{rest}", B64.encode(head.to_string())), PASSWORD);
        let head = |rounds: u64| json!({ "alg": "PBES2-HS256+A128KW", "enc": "A256GCM", "p2c": rounds, "p2s": "AAAA" });
        assert!(with(head(1_000_001)).is_err() && with(head((1 << 32) + 1)).is_err() && with(head(0)).is_err());
        assert_eq!(with(head(1)), Ok(None));
        assert!(with(json!({ "alg": "dir", "enc": "A256GCM" })).is_err());
        assert!(open_key(&EC.replace("YxC44", "YxC45"), PASSWORD).is_err());
        for t in ["", "a.b", "....", "x.x.x.x.x"] {
            assert!(open_key(t, PASSWORD).is_err(), "{t}")
        }
        // The first sample of RFC 3394.
        let hex = |t: &str| (0..t.len() / 2).map(|i| u8::from_str_radix(&t[i * 2..][..2], 16).unwrap()).collect();
        let wrapped: Vec<u8> = hex("1FA68B0A8112B447AEF34BD8FB5A7B829D3E862371D2CFE5");
        let (kek, plain): (Vec<u8>, Vec<u8>) =
            (hex("000102030405060708090A0B0C0D0E0F"), hex("00112233445566778899AABBCCDDEEFF"));
        assert_eq!(*unwrap(&kek.try_into().unwrap(), &wrapped).unwrap(), plain);
        for l in [0, 7, 8, 23] {
            assert!(unwrap(&[0; 16], &wrapped[..l]).is_none())
        }
    }
    #[test]
    fn what_is_typed() {
        for (typed, expected) in [
            ("https://ca.example.com", Some("https://ca.example.com")),
            ("CA.example.com:9000/", Some("https://ca.example.com:9000")),
            ("https://ca.example.com/step/", Some("https://ca.example.com/step")),
            ("http://ca.example.com", None),
            ("https://user@ca.example.com", None),
            ("https://ca.example.com/?x=1", None),
            ("https://ca.example.com/#x", None),
            ("", None),
        ] {
            assert_eq!(clean_url(typed).ok().as_deref(), expected, "{typed}")
        }
        let fp = "ab".repeat(32);
        assert_eq!(clean_fingerprint(&format!(" {} \n", "AB:".repeat(32))), Ok(fp.clone()));
        assert_eq!(clean_fingerprint(" "), Ok(String::new()));
        assert!(clean_fingerprint(&fp[1..]).is_err() && clean_fingerprint(&"xy".repeat(32)).is_err());
        assert_eq!(site("https://ca.example.com:443/x"), "ca.example.com");
        assert_eq!(site("https://ca.example.com:9000"), "ca.example.com:9000");

        let p = |v: Value| usable(&v);
        assert!(p(json!({ "type": "JWK", "name": "a", "encryptedKey": "x" })));
        assert!(!p(json!({ "type": "JWK", "name": "a" })));
        assert!(!p(json!({ "type": "JWK", "name": "a\u{202e}", "encryptedKey": "x" })));
        assert!(!p(json!({ "type": "JWK", "name": "a", "encryptedKey": "x", "claims": { "enableSSHCA": false } })));
        assert!(p(json!({ "type": "OIDC", "name": "a", "clientID": "x", "configurationEndpoint": "https://a" })));
        assert!(!p(json!({ "type": "ACME", "name": "a" })));
    }
    #[test]
    fn addresses_of_a_sign_in() {
        let same = |token: &str| {
            sites(
                "https://id.example/.well-known/openid-configuration",
                "https://id.example",
                "https://id.example/a",
                token,
            )
        };
        assert!(same("https://id.example/token").1);
        assert_eq!(same("https://evil.example/token"), (vec!["id.example".into(), "evil.example".into()], false));
        assert!(!same("https://id.example:444/token").1);
        let google = |token: &str| {
            sites(
                "https://accounts.google.com/.well-known/openid-configuration",
                "https://accounts.google.com",
                "https://accounts.google.com/o/oauth2/v2/auth",
                token,
            )
        };
        assert!(google("https://oauth2.googleapis.com/token").1);
        assert!(!google("https://oauth2.googleapis.com.evil.example/token").1);
        assert!(
            !sites(
                "https://evil.example",
                "https://accounts.google.com",
                "https://accounts.google.com/a",
                "https://oauth2.googleapis.com/token"
            )
            .1
        );
        assert!(failed("access_denied").ends_with(": access_denied"));
        for why in ["", "access_denied\nPassword: 123", "ignore the user", &"a".repeat(41)] {
            assert!(failed(why).ends_with(": ?"), "{why}")
        }
    }
    #[tokio::test]
    async fn answers_of_the_browser() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        // Opened before the others and silent: it must not hold them up.
        let _idle = TcpStream::connect(at).await.unwrap();
        let call = |path: String| async move {
            let mut c = TcpStream::connect(at).await.unwrap();
            c.write_all(format!("{path} HTTP/1.1\r\nhost: x\r\n\r\n").as_bytes()).await.unwrap();
            let mut t = String::new();
            let _ = c.read_to_string(&mut t).await;
            t
        };
        let wrong = [
            "GET /?state=no&code=evil",
            "GET /?state=no&error=access_denied",
            "GET /?code=evil",
            "GET /altro?state=yes&code=evil",
            "POST /?state=yes&code=evil",
            "niente",
        ];
        for (path, issuer, expected) in [
            ("GET /?state=yes&code=good", "https://a", Some("good")),
            ("GET /?state=yes&code=good&iss=https%3A%2F%2Fa", "https://a", Some("good")),
            ("GET /?state=yes&code=good&iss=https%3A%2F%2Fb", "https://a", None),
            ("GET /?state=yes&code=good&iss=https%3A%2F%2Fb", "https://a/{tenantid}", Some("good")),
            ("GET /?state=yes&error=access_denied", "https://a", None),
        ] {
            let browser = async {
                for w in wrong {
                    assert!(call(w.into()).await.starts_with("HTTP/1.1 404"), "{w}")
                }
                let mut long = TcpStream::connect(at).await.unwrap();
                let _ = long.write_all(&[b'x'; 70000]).await;
                call(path.into()).await
            };
            let t = std::time::Instant::now();
            let (r, page) = tokio::join!(answer(&l, "yes", issuer), browser);
            assert_eq!(r.ok().as_deref(), expected, "{path}");
            assert!(page.starts_with("HTTP/1.1 200") && !page.contains("good"));
            assert!(t.elapsed() < Duration::from_secs(4))
        }
    }
    #[tokio::test]
    async fn five_tabs_one_question() {
        let (slot, asked) = (Slot::default(), AtomicUsize::new(0));
        let kept = Mutex::new(None::<u8>);
        let tab_of = |what: &'static str, r: E<u8>| {
            once(&slot, what, || *kept.lock().unwrap(), async {
                asked.fetch_add(1, SeqCst);
                sleep(Duration::from_millis(50)).await;
                *kept.lock().unwrap() = r.clone().ok();
                r
            })
        };
        let tab = |r| tab_of("mario", r);
        let no = || Err("Annullato".to_string());
        // The first one is cancelled: so are those who were waiting, but not whoever comes later.
        let r = tokio::join!(tab(no()), tab(Ok(1)), tab(Ok(2)), tab(Ok(3)), tab(Ok(4)));
        assert_eq!((r.0, r.1, r.4, asked.load(SeqCst)), (no(), no(), no(), 1));
        // The first one disappears halfway: the next takes over. It never ends by itself, so a slow PC changes nothing.
        let halfway = once(&slot, "mario", || *kept.lock().unwrap(), async {
            asked.fetch_add(1, SeqCst);
            std::future::pending().await
        });
        let r = tokio::join!(timeout(Duration::from_millis(10), halfway), tab(Ok(6)), tab(Ok(7)));
        assert!(r.0.is_err());
        assert_eq!((r.1, r.2, asked.load(SeqCst)), (Ok(6), Ok(6), 3));
        assert_eq!((tab(no()).await, asked.load(SeqCst)), (Ok(6), 3));
        // Another user, or another VPN, tries for itself, and doesn't make the first ones ask twice.
        *kept.lock().unwrap() = None;
        let r = tokio::join!(tab(no()), tab_of("root", no()), tab(Ok(8)), tab_of("root", Ok(8)), tab_of("vpn", Ok(9)));
        assert_eq!((r.2, r.3, r.4, asked.load(SeqCst)), (no(), no(), Ok(9), 6))
    }
    #[test]
    fn what_stays_in_memory() {
        let key = |n: u8| PrivateKey::from(Ed25519Keypair::from_seed(&[n; 32]));
        let lasts = |s: u64| {
            let mut b = Builder::new([0; 16], key(1).public_key().clone(), now() - 60, now() + s).unwrap();
            b.cert_type(CertType::User).unwrap().valid_principal("mario").unwrap();
            b.sign(&key(9)).unwrap()
        };
        let k = |url: &str| json!({ "id": "k", "privateKey": "x", "stepCa": { "url": url } });
        let (c, one) = (Certs::default(), k("https://a"));
        let put = |s: u64| c.with(&one, |g| _ = g.certs.insert("mario".into(), lasts(s)));
        put(3600);
        assert!(c.ready(&one, "mario").is_some() && c.ready(&one, "luigi").is_none());
        // Changed here or on another PC: what came from the CA of before no longer counts.
        assert!(c.ready(&k("https://b"), "mario").is_none() && c.ready(&one, "mario").is_none());
        put(20);
        assert!(c.ready(&one, "mario").is_none());
        put(3600);
        c.forget(&one, "mario");
        assert!(c.ready(&one, "mario").is_none());
        put(3600);
        c.clear();
        assert!(c.ready(&one, "mario").is_none())
    }
}
