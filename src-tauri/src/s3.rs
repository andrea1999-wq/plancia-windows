//! S3 stores (AWS, MinIO, Wasabi, R2…) for the File panel. The root lists the buckets; the AWS version 4 signature is
//! made here.
use crate::{
    app::{App, test},
    files::{Dst, Entry, Remote, Src, Stuck, base, changed, denied, epoch, exists, full, missing, month},
    ident,
    ssh::{Way, s},
    tr,
    tunnels::{self, Proxy},
    vault,
};
use async_trait::async_trait;
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use reqwest::{Client, Method, Response, header::HeaderMap};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type E<T> = Result<T, String>;
pub struct S3 {
    c: Client,
    base: String,
    host: String,
    region: String,
    key: String,
    secret: String,
    bucket: String,
    /// Where it leads, as `ident::target` says.
    place: String,
    _proxy: Option<Proxy>,
    /** How many copies the server was asked for and hasn't confirmed: it may finish them all the same. */
    owed: AtomicUsize,
    /** It refuses the condition that nothing may be there yet. */
    plain: AtomicBool,
}
const OPEN: &str = "UNSIGNED-PAYLOAD";
/// S3 copies an object by itself only up to here.
const LARGEST: u64 = 5 << 30;
fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
fn mac(k: &[u8], t: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(k).unwrap();
    m.update(t.as_bytes());
    m.finalize().into_bytes().to_vec()
}
fn enc(t: &str, slash: bool) -> String {
    t.bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) || slash && c == b'/' {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect()
}
/// Intestazione Authorization. `head` in minuscolo e in ordine alfabetico.
#[allow(clippy::too_many_arguments)]
fn sign(
    method: &str,
    path: &str,
    query: &str,
    head: &[(String, String)],
    body: &str,
    when: &str,
    region: &str,
    key: &str,
    secret: &str,
) -> String {
    let names = head.iter().map(|h| &*h.0).collect::<Vec<_>>().join(";");
    let lines: String = head.iter().map(|h| format!("{}:{}\n", h.0, h.1.trim())).collect();
    let canon = format!("{method}\n{path}\n{query}\n{lines}\n{names}\n{body}");
    let scope = format!("{}/{region}/s3/aws4_request", &when[..8]);
    let text = format!("AWS4-HMAC-SHA256\n{when}\n{scope}\n{}", hex(&Sha256::digest(canon)));
    let k = ["s3", "aws4_request"]
        .iter()
        .fold(mac(&mac(format!("AWS4{secret}").as_bytes(), &when[..8]), region), |k, t| mac(&k, t));
    format!("AWS4-HMAC-SHA256 Credential={key}/{scope},SignedHeaders={names},Signature={}", hex(&mac(&k, &text)))
}
// The answers are simple XML, without attributes that matter.
fn tags<'a>(x: &'a str, t: &str) -> Vec<&'a str> {
    let (a, b) = (format!("<{t}>"), format!("</{t}>"));
    let mut o = vec![];
    let mut r = x;
    while let Some(i) = r.find(&a) {
        r = &r[i + a.len()..];
        let Some(j) = r.find(&b) else { break };
        o.push(&r[..j]);
        r = &r[j..]
    }
    o
}
fn tag(x: &str, t: &str) -> String {
    tags(x, t).first().map_or(String::new(), |v| plain(v))
}
fn plain(t: &str) -> String {
    let mut o = String::new();
    let mut r = t;
    while let Some(i) = r.find('&') {
        o.push_str(&r[..i]);
        r = &r[i..];
        let Some(j) = r.find(';').filter(|j| *j < 12) else {
            o.push('&');
            r = &r[1..];
            continue;
        };
        let e = &r[1..j];
        let c = match e {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => e
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| e.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                o.push(c);
                r = &r[j + 1..]
            }
            None => {
                o.push('&');
                r = &r[1..]
            }
        }
    }
    o + r
}
fn iso(t: &str) -> i64 {
    let n: Vec<i64> = t.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
    if n.len() < 6 { 0 } else { epoch(n[0], n[1], n[2], n[3], n[4], n[5]) }
}
/// "Wed, 21 Oct 2015 07:28:00 GMT"
fn http_date(t: &str) -> i64 {
    let w: Vec<&str> = t.split([' ', ':']).collect();
    let n = |i: usize| w.get(i).and_then(|x| x.parse::<i64>().ok());
    (|| Some(epoch(n(3)?, month(w.get(2)?)?, n(1)?, n(4)?, n(5)?, n(6)?)))().unwrap_or(0)
}

/// Lists and errors are read into memory, but with a ceiling.
async fn whole(mut r: Response) -> E<String> {
    let mut b = vec![];
    while let Some(c) = r.chunk().await.map_err(|e| e.to_string())? {
        if b.len() + c.len() > 64 << 20 {
            return Err(tr!("Risposta del server troppo grande"));
        }
        b.extend_from_slice(&c)
    }
    Ok(String::from_utf8_lossy(&b).into_owned())
}

impl S3 {
    pub async fn open(app: &'static App, x: &Value) -> E<Self> {
        let (host, port, plain) = (s(x, "host"), x["port"].as_u64().unwrap_or(443), s(x, "tls") == "none");
        let (key, secret) = crate::app::login(app, x, false).await?;
        let way = Way::open(app, "main", x).await?;
        // With a bridge or a VPN the requests go through a proxy that lives as long as the tab.
        let direct = way.is_direct();
        let way = Arc::new(way);
        let proxy = if direct { None } else { Some(tunnels::proxy(way).await?) };
        let mut b = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(90));
        if let Some(p) = &proxy {
            b = b.proxy(reqwest::Proxy::all(format!("socks5h://127.0.0.1:{}", p.port)).map_err(|e| e.to_string())?)
        }
        let host = if port == if plain { 80 } else { 443 } { host.to_string() } else { format!("{host}:{port}") };
        let region = Some(s(x, "region"))
            .filter(|r| !r.is_empty())
            .map(String::from)
            .or_else(|| host.strip_prefix("s3.")?.strip_suffix(".amazonaws.com").map(String::from))
            .unwrap_or_else(|| "us-east-1".into());
        let me = Self {
            c: b.build().map_err(|e| e.to_string())?,
            base: format!("http{}://{host}", if plain { "" } else { "s" }),
            host,
            region,
            key,
            secret,
            bucket: s(x, "bucket").trim_matches('/').into(),
            place: ident::target(x),
            _proxy: proxy,
            owed: AtomicUsize::new(0),
            plain: AtomicBool::new(false),
        };
        me.list(&me.home().await?).await?;
        Ok(me)
    }
    async fn ask(
        &self,
        m: Method,
        path: &str,
        query: &[(&str, &str)],
        more: &[(&str, String)],
        body: Option<(reqwest::Body, u64, String)>,
    ) -> E<Response> {
        let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (enc(k, false), enc(v, false))).collect();
        q.sort();
        let q = q.into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
        let path = enc(path, true);
        let when: String = vault::iso().chars().filter(|c| !"-:".contains(*c)).take(15).chain(['Z']).collect();
        let hash = body.as_ref().map_or_else(|| hex(&Sha256::digest(b"")), |b| b.2.clone());
        let mut h: Vec<(String, String)> = more
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .chain([
                ("host".into(), self.host.clone()),
                ("x-amz-content-sha256".into(), hash.clone()),
                ("x-amz-date".into(), when.clone()),
            ])
            .collect();
        h.sort();
        let auth = sign(m.as_str(), &path, &q, &h, &hash, &when, &self.region, &self.key, &self.secret);
        let mut r = self
            .c
            .request(m, format!("{}{path}{}{q}", self.base, if q.is_empty() { "" } else { "?" }))
            .header("authorization", auth);
        for (k, v) in &h {
            if k != "host" {
                r = r.header(k, v)
            }
        }
        if let Some((b, n, _)) = body {
            r = r.header("content-length", n).body(b)
        }
        let has = |n: &str| more.iter().any(|h| h.0 == n);
        let (copies, only_new) = (has("x-amz-copy-source"), has(NEW));
        let r = r.send().await.map_err(|e| {
            if copies && !e.is_connect() {
                self.unheard()
            }
            let mut e: &dyn std::error::Error = &e;
            while let Some(x) = e.source() {
                e = x
            }
            tr!("{0} non risponde: {1}", self.host, e)
        })?;
        if r.status().is_success() {
            return Ok(r);
        }
        // A gateway that gives up on the server behind it. "Not implemented" is a plain no.
        if copies && r.status().is_server_error() && r.status().as_u16() != 501 {
            self.unheard()
        }
        let (code, region) = (
            r.status().as_u16(),
            r.headers().get("x-amz-bucket-region").and_then(|v| v.to_str().ok()).map(String::from),
        );
        if let Some(g) = region.filter(|g| *g != self.region) {
            return Err(tr!("Il bucket sta nella regione {0}: scrivila nella sessione", g));
        }
        let t = whole(r).await.unwrap_or_default();
        let what = tag(&t, "Code");
        Err(match (code, &*what) {
            (501, _) | (_, "NotImplemented") if only_new => {
                self.plain.store(true, SeqCst);
                no_terms()
            }
            // Google says 400 for what others call 501. It can also be about something else: without the condition that shows.
            (_, "InvalidArgument" | "InvalidRequest") if only_new => no_terms(),
            (412, _) | (409, "ConditionalRequestConflict") if only_new => exists(),
            (404, _) => missing(),
            (_, "InvalidAccessKeyId" | "SignatureDoesNotMatch") => tr!("Accesso rifiutato: controlla chiave e segreto"),
            (507, _) | (_, "XMinioStorageFull" | "QuotaExceeded" | "InsufficientStorage") => full(),
            (403, _) => denied(),
            _ => {
                let m = tag(&t, "Message");
                tr!(
                    "Il server S3 risponde: {0}",
                    if m.is_empty() { format!("{code} {what}") } else { m.chars().take(300).collect() }
                )
            }
        })
    }
    /// The server was asked to copy something, and hasn't said how it ended.
    fn unheard(&self) {
        self.owed.fetch_add(1, SeqCst);
    }
    async fn text(
        &self,
        m: Method,
        p: &str,
        q: &[(&str, &str)],
        more: &[(&str, String)],
        body: Option<String>,
    ) -> E<String> {
        let b = body
            .map(|t| {
                let h = hex(&Sha256::digest(&t));
                (t.len() as u64, h, t)
            })
            .map(|(n, h, t)| (t.into(), n, h));
        whole(self.ask(m, p, q, more, b).await?).await
    }
    /// One page at a time; `max` limits it when it is enough to know whether there is something.
    async fn page(&self, bucket: &str, prefix: &str, max: usize) -> E<Vec<Entry>> {
        let (mut out, mut next) = (vec![], String::new());
        loop {
            let n = max.min(1000).to_string();
            let mut q = vec![("list-type", "2"), ("delimiter", "/"), ("prefix", prefix), ("max-keys", &*n)];
            if !next.is_empty() {
                q.push(("continuation-token", &*next))
            }
            let x = self.text(Method::GET, &format!("/{bucket}"), &q, &[], None).await?;
            for c in tags(&x, "Contents") {
                let k = tag(c, "Key");
                if let Some(n) = k.strip_prefix(prefix).filter(|n| !n.is_empty()) {
                    out.push(Entry {
                        name: n.into(),
                        size: tag(c, "Size").parse().unwrap_or(0),
                        mtime: iso(&tag(c, "LastModified")),
                        tag: tag(c, "ETag").trim_matches('"').into(),
                        ..Entry::default()
                    })
                }
            }
            for c in tags(&x, "CommonPrefixes") {
                let k = tag(c, "Prefix");
                if let Some(n) = k.strip_prefix(prefix).map(|n| n.trim_end_matches('/')).filter(|n| !n.is_empty()) {
                    out.push(Entry { name: n.into(), dir: true, ..Entry::default() })
                }
            }
            if out.len() > 2_000_000 {
                return Err(tr!("Risposta del server troppo grande"));
            }
            next = tag(&x, "NextContinuationToken");
            if tag(&x, "IsTruncated") != "true" || next.is_empty() || out.len() >= max {
                return Ok(out);
            }
        }
    }
    /// The server copies an object by itself. An error can also come with a good answer, and an object of the same size
    /// may have been there before: only the new object's tag says that it worked.
    async fn copied(&self, a: &str, b: &str, size: u64, terms: Vec<Header>) -> E<bool> {
        let ((fb, fk), (tb, tk)) = (split(a)?, split(b)?);
        let ask = async |terms: Vec<Header>| {
            let mut h = vec![("x-amz-copy-source", enc(&format!("/{fb}/{fk}"), true))];
            h.extend(terms);
            let body = (reqwest::Body::from(""), 0, hex(&Sha256::digest(b"")));
            self.ask(Method::PUT, &format!("/{tb}/{tk}"), &[], &h, Some(body)).await
        };
        let r = match ask(terms).await {
            Err(e) if e == no_terms() => self.without(ask(vec![]).await)?,
            r => r?,
        };
        let x = whole(r).await.inspect_err(|_| self.unheard())?;
        Ok(!x.contains("<Error>") && !tag(&x, "ETag").is_empty()
            // Without this answer the copy may well be there.
            && self.head(b).await.inspect_err(|_| self.unheard())?.size == size)
    }
    /// A copy, and then the original goes.
    async fn moved(&self, a: &str, b: &str, new: bool) -> Result<(), Stuck> {
        let e = self.stat(a).await?.ok_or_else(missing)?;
        if e.dir {
            return Err(tr!("S3 non sa rinominare le cartelle: creane una nuova e sposta i file").into());
        }
        if e.size > LARGEST {
            return Err(tr!("S3 non rinomina file sopra i 5 GB").into());
        }
        let owed = self.owed();
        match self.copied(a, b, e.size, self.terms(new)).await {
            Ok(true) => {}
            // The copy may be there now or later, and the original certainly is.
            Err(e) if self.owed() != owed || !self.alive().await => return Err(Stuck::Unknown(e)),
            Err(e) if e == exists() => return Err(e.into()),
            _ => return Err(tr!("Copia non riuscita: il file originale è rimasto al suo posto").into()),
        }
        if let Err(e) = self.remove(a, false).await {
            // The original is there or not, and the copy is complete: nothing is lost, but the names must be read again.
            return Err(Stuck::Unknown(e));
        }
        Ok(())
    }
    /// The condition that nothing is there yet. There is also one for a certain content, but stores understand it in too
    /// many ways: some compare it with its quotes, some refuse only this one. So before something is replaced it is looked
    /// at once more, at the last moment.
    fn terms(&self, new: bool) -> Vec<Header> {
        if new && !self.plain.load(SeqCst) { vec![(NEW, "*".into())] } else { vec![] }
    }
    /// It was the condition that it didn't want: from now on it isn't asked again.
    fn without<T>(&self, done: E<T>) -> E<T> {
        if done.is_ok() {
            self.plain.store(true, SeqCst)
        }
        done
    }
    /// Is there still what may be replaced, or nothing? Not every store that takes the condition also minds it. True =
    /// there is nothing.
    async fn last_look(&self, f: &str, old: Option<&Entry>) -> E<bool> {
        match (self.lstat(f).await?, old) {
            (Some(_), None) => Err(exists()),
            (Some(now), Some(old)) if !old.still(&now) => Err(changed()),
            (now, _) => Ok(now.is_none()),
        }
    }
    async fn head(&self, f: &str) -> E<Entry> {
        let (b, k) = split(f)?;
        let r = self.ask(Method::HEAD, &format!("/{b}/{k}"), &[], &[], None).await?;
        let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("");
        Ok(Entry {
            name: base(f).into(),
            size: h("content-length").parse().unwrap_or(0),
            mtime: http_date(h("last-modified")),
            tag: h("etag").trim_matches('"').into(),
            ..Entry::default()
        })
    }
    /// Sends `n` bytes read from `from` without keeping them in memory.
    async fn send(&self, p: &str, q: &[(&str, &str)], more: &[(&str, String)], from: Src<'_>, n: u64) -> E<HeaderMap> {
        let (mut w, r) = tokio::io::duplex(1 << 20);
        let body = reqwest::Body::wrap_stream(futures_util::stream::unfold(r, |mut r| async move {
            let mut b = vec![0; 65536];
            match r.read(&mut b).await {
                Ok(0) => None,
                Ok(n) => {
                    b.truncate(n);
                    Some((Ok::<_, std::io::Error>(b), r))
                }
                Err(e) => Some((Err(e), r)),
            }
        }));
        let feed = async {
            let mut b = vec![0; 262144];
            let mut left = n;
            while left > 0 {
                let k = b.len().min(left as usize);
                let k = from.read(&mut b[..k]).await.map_err(|e| e.to_string())?;
                if k == 0 {
                    return Err(tr!("Il file è più corto del previsto: caricamento annullato"));
                }
                if w.write_all(&b[..k]).await.is_err() {
                    break;
                }
                left -= k as u64
            }
            drop(w);
            Ok(())
        };
        let (r, f) = tokio::join!(self.ask(Method::PUT, p, q, more, Some((body, n, OPEN.into()))), feed);
        f?;
        Ok(r?.headers().clone())
    }
}
type Header = (&'static str, String);
const NEW: &str = "if-none-match";
/// It doesn't know conditions, and nothing has been written.
fn no_terms() -> String {
    "If-None-Match?".into()
}
/// Files up to here are kept in memory while they are sent: then they can be sent again.
const SMALL: u64 = 8 << 20;
/// The same for a file that replaces another one. On a slow line even a few megabytes take long enough for somebody to
/// write there meanwhile.
const TINY: u64 = 1 << 20;
fn split(p: &str) -> E<(String, String)> {
    let p = p.trim_start_matches('/');
    if p.split('/').any(|x| x == "." || x == "..") {
        return Err(crate::app::invalid());
    }
    let (b, k) = p.split_once('/').unwrap_or((p, ""));
    Ok((b.into(), k.trim_end_matches('/').into()))
}
fn part() -> u64 {
    test("PLANCIA_S3_PARTE").and_then(|x| x.parse().ok()).unwrap_or(512 << 20)
}
#[async_trait]
impl Remote for S3 {
    fn server(&self) -> String {
        self.place.clone()
    }
    fn whole(&self) -> bool {
        true
    }
    async fn home(&self) -> E<String> {
        Ok(format!("/{}", self.bucket))
    }
    async fn list(&self, dir: &str) -> E<Vec<Entry>> {
        let (b, k) = split(dir)?;
        if !b.is_empty() {
            return self.page(&b, &if k.is_empty() { k } else { k + "/" }, usize::MAX).await;
        }
        let x = self.text(Method::GET, "/", &[], &[], None).await?;
        Ok(tags(&x, "Bucket")
            .into_iter()
            .map(|b| Entry { name: tag(b, "Name"), dir: true, mtime: iso(&tag(b, "CreationDate")), ..Entry::default() })
            .collect())
    }
    async fn stat(&self, f: &str) -> E<Option<Entry>> {
        let (b, k) = split(f)?;
        if k.is_empty() {
            return if b.is_empty() || self.page(&b, "", 1).await.is_ok() {
                Ok(Some(Entry { name: base(f).into(), dir: true, ..Entry::default() }))
            } else {
                Ok(None)
            };
        }
        match self.head(f).await {
            Ok(e) => Ok(Some(e)),
            Err(e) if e == missing() => {
                let up = k.rsplit_once('/').map_or(String::new(), |x| format!("{}/", x.0));
                Ok(self
                    .page(&b, &format!("{k}/"), 1)
                    .await
                    .is_ok_and(|l| !l.is_empty())
                    .then(|| Entry { name: base(f).into(), dir: true, ..Entry::default() })
                    .or(self.page(&b, &up, usize::MAX).await?.into_iter().find(|e| e.dir && e.name == base(&k))))
            }
            Err(e) => Err(e),
        }
    }
    async fn get(&self, f: &str, _: Option<&Entry>, to: Dst<'_>) -> E<()> {
        let (b, k) = split(f)?;
        let mut r = self.ask(Method::GET, &format!("/{b}/{k}"), &[], &[], None).await?.bytes_stream();
        while let Some(c) = r.next().await {
            to.write_all(&c.map_err(|_| tr!("Connessione interrotta"))?).await.map_err(|e| e.to_string())?
        }
        to.flush().await.map_err(|e| e.to_string())
    }
    async fn put(&self, f: &str, from: Src<'_>, size: u64, fresh: bool, _: Option<u32>) -> E<()> {
        let (b, k) = split(f)?;
        if k.is_empty() {
            return Err(tr!("Scegli prima un bucket"));
        }
        if fresh {
            if self.stat(f).await?.is_some() {
                return Err(exists());
            }
            return self.put_over(f, from, size, None).await;
        }
        self.send(&format!("/{b}/{k}"), &[], &[], from, size).await.map(|_| ())
    }
    /// Only for small ones: what is larger goes in parts, and is looked at once more before it gets its name.
    async fn put_over(&self, f: &str, from: Src<'_>, size: u64, old: Option<&Entry>) -> E<()> {
        let (b, k) = split(f)?;
        if k.is_empty() {
            return Err(tr!("Scegli prima un bucket"));
        }
        let (path, begun) = (format!("/{b}/{k}"), Instant::now());
        let mut all = vec![];
        from.take(size).read_to_end(&mut all).await.map_err(|e| e.to_string())?;
        // Whoever calls has just looked.
        let new =
            if begun.elapsed() > Duration::from_millis(500) { self.last_look(f, old).await? } else { old.is_none() };
        match self.send(&path, &[], &self.terms(new), &mut &all[..], size).await {
            Err(e) if e == no_terms() => {
                self.without(self.send(&path, &[], &[], &mut &all[..], size).await).map(|_| ())
            }
            r => r.map(|_| ()),
        }
    }
    /// In parts: in a single go S3 stops at 5 GB, and with them there is still a moment to look before the file gets its
    /// name.
    async fn announce(&self, f: &str, size: u64, over: bool) -> E<Option<String>> {
        let (b, k) = split(f)?;
        if k.is_empty() || size <= if over { TINY } else { SMALL }.min(part()) {
            return Ok(None);
        }
        let x = match self.text(Method::POST, &format!("/{b}/{k}"), &[("uploads", "")], &[], Some(String::new())).await
        {
            // Some stores want another right for that. In a single go it worked before.
            Err(e) if e == denied() && size <= SMALL => return Ok(None),
            x => x?,
        };
        let number = tag(&x, "UploadId");
        if number.is_empty() { Err(tr!("Il server S3 risponde: {0}", tag(&x, "Message"))) } else { Ok(Some(number)) }
    }
    async fn put_parts(&self, f: &str, number: &str, from: Src<'_>, size: u64, old: Option<&Entry>) -> E<()> {
        let (b, k) = split(f)?;
        let p = format!("/{b}/{k}");
        // There are 10,000 parts at most.
        let one = part().max(size.div_ceil(9999));
        let (mut list, mut left, mut n) = (String::new(), size, 0);
        while left > 0 {
            n += 1;
            let z = left.min(one);
            let q = [("partNumber", &*n.to_string()), ("uploadId", number)];
            let h = self.send(&p, &q, &[], &mut *from, z).await?;
            let tag = h.get("etag").and_then(|v| v.to_str().ok()).unwrap_or("");
            list += &format!("<Part><PartNumber>{n}</PartNumber><ETag>{tag}</ETag></Part>");
            left -= z
        }
        let all = format!("<CompleteMultipartUpload>{list}</CompleteMultipartUpload>");
        let (q, new) = ([("uploadId", number)], self.last_look(f, old).await?);
        let x = match self.text(Method::POST, &p, &q, &self.terms(new), Some(all.clone())).await {
            Err(e) if e == no_terms() => self.without(self.text(Method::POST, &p, &q, &[], Some(all)).await)?,
            x => x?,
        };
        if x.contains("<Error>") {
            return Err(tr!("Il server S3 risponde: {0}", tag(&x, "Message")));
        }
        Ok(())
    }
    /// An upload in parts that nobody has completed isn't shown anywhere, but the server keeps the parts and they cost
    /// money. Only this one is dropped: somebody else may be uploading the same file.
    async fn forget(&self, f: &str, number: &str) -> E<()> {
        let (b, k) = split(f)?;
        match self.ask(Method::DELETE, &format!("/{b}/{k}"), &[("uploadId", number)], &[], None).await {
            // It is no longer there: completed or dropped already.
            Err(e) if e != missing() => Err(e),
            _ => Ok(()),
        }
    }
    async fn mkdir(&self, d: &str) -> E<()> {
        let (b, k) = split(d)?;
        if k.is_empty() {
            return self
                .text(
                    Method::PUT,
                    &format!("/{b}"),
                    &[],
                    &[],
                    Some(if self.region == "us-east-1" {
                        String::new()
                    } else {
                        format!("<CreateBucketConfiguration><LocationConstraint>{}</LocationConstraint></CreateBucketConfiguration>", self.region)
                    }),
                )
                .await
                .map(|_| ());
        }
        self.text(Method::PUT, &format!("/{b}/{k}/"), &[], &[], Some(String::new())).await.map(|_| ())
    }
    async fn rename(&self, a: &str, b: &str) -> Result<(), Stuck> {
        self.moved(a, b, true).await
    }
    /// A copy in place of an object shows only when it is complete.
    async fn replace(&self, a: &str, b: &str) -> Result<bool, Stuck> {
        self.moved(a, b, false).await.map(|()| true)
    }
    /// Only the object itself. A folder of the same name can exist next to it, and looking for one means reading a list.
    async fn lstat(&self, f: &str) -> E<Option<Entry>> {
        match self.head(f).await {
            Err(e) if e == missing() => Ok(None),
            r => r.map(Some),
        }
    }
    async fn alive(&self) -> bool {
        let q = [("list-type", "2"), ("max-keys", "1")];
        let q = if self.bucket.is_empty() { &q[..0] } else { &q[..] };
        let path = format!("/{}", self.bucket);
        matches!(
            tokio::time::timeout(Duration::from_secs(15), self.ask(Method::GET, &path, q, &[], None)).await,
            Ok(Ok(_))
        )
    }
    async fn twin(
        &self,
        from: &str,
        _: &Entry,
        to: &str,
        old: Option<&Entry>,
        done: &(dyn Fn(u64) + Send + Sync),
    ) -> E<bool> {
        let Some(e) = self.lstat(from).await?.filter(|e| e.size <= LARGEST) else { return Ok(false) };
        if !self.copied(from, to, e.size, self.terms(old.is_none())).await? {
            return Err(tr!("Il file sul server non è completo: copia annullata"));
        }
        done(e.size);
        Ok(true)
    }
    fn owed(&self) -> usize {
        self.owed.load(SeqCst)
    }
    fn is_store(&self, path: &str) -> bool {
        split(path).is_ok_and(|(_, k)| k.is_empty())
    }
    async fn remove(&self, f: &str, dir: bool) -> E<()> {
        let (b, k) = split(f)?;
        if !dir {
            return self.ask(Method::DELETE, &format!("/{b}/{k}"), &[], &[], None).await.map(|_| ());
        }
        let inside = if k.is_empty() { String::new() } else { format!("{k}/") };
        if !self.page(&b, &inside, 2).await?.is_empty() {
            return Err(tr!("La cartella non è vuota"));
        }
        self.ask(Method::DELETE, &if k.is_empty() { format!("/{b}") } else { format!("/{b}/{inside}") }, &[], &[], None)
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fake::{Dir, Yes, key, opened},
        pending::{Books, Pending},
        relocate::relocate,
        transfer::{Item, Job, copy, delete, upload},
    };
    use std::{collections::BTreeMap, sync::Mutex};
    use tokio_util::sync::CancellationToken;

    /// A small store that answers what is needed here and remembers what it was asked.
    #[derive(Default)]
    struct Store {
        asked: Mutex<Vec<String>>,
        /// The uploads in parts that are open, ours and those of others.
        open: Mutex<Vec<String>>,
        objects: Mutex<BTreeMap<String, usize>>,
        /// Bytes per second it takes in. 0: as fast as it can.
        speed: AtomicUsize,
        /// So many requests to drop an upload fail.
        refuses: AtomicUsize,
        /// This key may write, but neither drop uploads in parts nor ("start") begin them.
        poor: Mutex<&'static str>,
        /// How long it copies, in seconds.
        copies: AtomicUsize,
        /// Where something goes wrong although it has been done: "copy" and "remove" get no answer, "gateway" is one that
        /// has given up waiting for the copy, and "look" is the question after it.
        fails: Mutex<&'static str>,
        /// What it makes of the condition: "" keeps it, "501" and "400" say that it doesn't know it, "ignores" says nothing.
        /// "odd" refuses everything.
        terms: Mutex<&'static str>,
        /// Somebody else writes this much under the same name: as soon as the first part has arrived (true), or right before
        /// the next object gets its name.
        later: Mutex<Option<(usize, bool)>>,
        /// How much has arrived in parts.
        parts: Mutex<BTreeMap<String, usize>>,
    }
    impl Store {
        fn somebody(&self, key: &str, part: bool) {
            let mut later = self.later.lock().unwrap();
            if let Some((n, _)) = later.take_if(|l| l.1 == part) {
                self.objects.lock().unwrap().insert(key.into(), n);
            }
        }
        /// Something gets its name. The answer if that isn't to be.
        fn named(&self, key: &str, size: usize, has: impl Fn(&str) -> Option<String>) -> Option<&'static str> {
            let terms = *self.terms.lock().unwrap();
            let new = has(NEW).is_some();
            assert!(has("if-match").is_none());
            if terms == "odd" {
                return Some("400 Odd");
            }
            if new && matches!(terms, "501" | "400") {
                return Some(if terms == "501" { "501 Not Implemented" } else { "400 Bad Request" });
            }
            self.somebody(key, false);
            let mut all = self.objects.lock().unwrap();
            if new && terms.is_empty() && all.contains_key(key) {
                return Some("412 Precondition Failed");
            }
            all.insert(key.into(), size);
            None
        }
    }
    async fn answer(s: Arc<Store>, c: tokio::net::TcpStream) -> Option<()> {
        let mut c = tokio::io::BufReader::new(c);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            if tokio::io::AsyncBufReadExt::read_line(&mut c, &mut head).await.ok()? == 0 {
                return None;
            }
        }
        let first = head.lines().next()?.to_string();
        let has = |n: &str| head.lines().find_map(|l| l.strip_prefix(&format!("{n}: ")).map(String::from));
        let mut left: usize = has("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
        s.asked.lock().unwrap().push(first.clone());
        let (what, path) = (first.split(' ').next()?, first.split(' ').nth(1)?);
        let (key, query) = path.split_once('?').unwrap_or((path, ""));
        let fails = *s.fails.lock().unwrap();
        let number = query.split('&').find_map(|q| q.strip_prefix("uploadId=")).map(String::from);
        let size = left;
        let mut b = vec![0; 65536];
        while left > 0 {
            let n = c.read(&mut b).await.ok().filter(|n| *n > 0)?;
            left -= n.min(left);
            let speed = s.speed.load(SeqCst);
            if speed > 0 {
                tokio::time::sleep(Duration::from_secs_f64(n as f64 / speed as f64)).await
            }
        }
        let mut code = "200 OK";
        let mut length = None;
        let body = match what {
            "POST" if query == "uploads=" && *s.poor.lock().unwrap() == "start" => {
                code = "403 Forbidden";
                String::new()
            }
            "DELETE" if number.is_some() && !s.poor.lock().unwrap().is_empty() => {
                code = "403 Forbidden";
                String::new()
            }
            "POST" if query == "uploads=" => {
                let id = format!("n{}", s.asked.lock().unwrap().len());
                s.open.lock().unwrap().push(id.clone());
                format!("<R><UploadId>{id}</UploadId></R>")
            }
            "POST" | "DELETE" if number.is_some() => {
                if what == "DELETE" && s.refuses.load(SeqCst) > 0 {
                    s.refuses.fetch_sub(1, SeqCst);
                    code = "503 Slow Down"
                } else {
                    let mut open = s.open.lock().unwrap();
                    let was = open.len();
                    open.retain(|o| Some(o) != number.as_ref());
                    let part = s.parts.lock().unwrap().get(number.as_ref()?).copied();
                    if open.len() == was {
                        code = "404 Not Found"
                    } else if what == "POST"
                        && let Some(no) = s.named(key, part.unwrap_or(0), has)
                    {
                        open.push(number.clone()?);
                        code = no
                    }
                }
                String::new()
            }
            "PUT" if has("x-amz-copy-source").is_some() => {
                tokio::time::sleep(Duration::from_secs(s.copies.load(SeqCst) as u64)).await;
                if let Some(no) = s.named(key, 7, has) {
                    code = no
                }
                match fails {
                    "copy" => return None,
                    "gateway" => code = "504 Gateway Timeout",
                    _ => {}
                }
                "<R><ETag>x</ETag></R>".into()
            }
            "DELETE" => {
                s.objects.lock().unwrap().remove(key);
                if fails == "remove" {
                    return None;
                }
                String::new()
            }
            "PUT" if number.is_none() => {
                if let Some(no) = s.named(key, size, has) {
                    code = no
                }
                String::new()
            }
            "PUT" => {
                s.somebody(key, true);
                *s.parts.lock().unwrap().entry(number.clone()?).or_default() += size;
                String::new()
            }
            "HEAD" if fails == "look" && key == "/b/d/x" && s.objects.lock().unwrap().contains_key(key) => {
                code = "503 Slow Down";
                String::new()
            }
            "HEAD" => {
                length = s.objects.lock().unwrap().get(key).copied();
                if length.is_none() {
                    code = "404 Not Found"
                }
                String::new()
            }
            "GET" if key == "/" => "<R><Bucket><Name>b</Name></Bucket></R>".into(),
            "GET" if query.contains("list-type") => {
                let one = |(k, n): (&String, &usize)| {
                    let k = k.trim_start_matches("/b/");
                    format!("<Contents><Key>{k}</Key><Size>{n}</Size><ETag>&quot;t{n}&quot;</ETag></Contents>")
                };
                format!("<R>{}</R>", s.objects.lock().unwrap().iter().map(one).collect::<String>())
            }
            _ => String::new(),
        };
        let body = match code {
            "400 Odd" => "<Error><Code>InvalidArgument</Code></Error>".into(),
            _ if code.starts_with("400") => "<Error><Code>NotImplemented</Code></Error>".into(),
            _ => body,
        };
        let tag = length.map_or(String::new(), |n| format!("etag: \"t{n}\"\r\n"));
        let length = length.unwrap_or(body.len());
        let t = format!("HTTP/1.1 {code}\r\ncontent-length: {length}\r\n{tag}connection: close\r\n\r\n{body}");
        c.get_mut().write_all(t.as_bytes()).await.ok()
    }
    async fn store() -> (Arc<Store>, Arc<dyn Remote>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (s, host) = (Arc::new(Store::default()), l.local_addr().unwrap().to_string());
        let me = s.clone();
        tokio::spawn(async move {
            while let Ok((c, _)) = l.accept().await {
                tokio::spawn(answer(me.clone(), c));
            }
        });
        #[allow(deprecated)]
        let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
        let r = S3 {
            c: Client::new(),
            base: format!("http://{host}"),
            host,
            region: "eu-central-1".into(),
            key: "k".into(),
            secret: "s".into(),
            bucket: "b".into(),
            place: "qui".into(),
            _proxy: None,
            owed: AtomicUsize::new(0),
            plain: AtomicBool::new(false),
        };
        (s, Arc::new(r))
    }
    /// Just larger than a part, and nothing of it on the disk.
    fn film(pc: &Dir) -> std::path::PathBuf {
        let f = pc.0.join("film.iso");
        std::fs::File::create(&f).unwrap().set_len(part() + 1).unwrap();
        f
    }
    /// However an upload in parts ends, its own parts go, and those of somebody else who is uploading the same file stay.
    #[tokio::test]
    async fn only_our_own_parts_go() {
        // Stopped over a slow line; stopped, and the store refuses to drop them; Plancia or the PC stops.
        for (refuses, crash) in [(0, false), (1, false), (0, true)] {
            let (s, r) = store().await;
            s.open.lock().unwrap().push("altrui".into());
            s.speed.store(200_000, SeqCst);
            s.refuses.store(refuses, SeqCst);
            let (pc, dir, yes, stop) = (Dir::new(), Dir::new(), Yes::default(), CancellationToken::new());
            {
                let pending = Pending::new(&dir.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let job = Job { front: &yes, stop: stop.clone() };
                let press = async {
                    while !s.asked.lock().unwrap().iter().any(|a| a.contains("partNumber")) {
                        tokio::time::sleep(Duration::from_millis(20)).await
                    }
                    if !crash {
                        stop.cancel();
                        std::future::pending::<()>().await
                    }
                };
                tokio::select! { _ = upload(&job, &books, &*r, vec![film(&pc)], "/b") => {} () = press => {} }
            }
            let notes = std::fs::read_to_string(dir.0.join("in-corso.json")).unwrap_or_default();
            assert_eq!(!notes.is_empty(), crash || refuses > 0, "{notes}");
            // Somebody begins while our entry waits.
            s.open.lock().unwrap().push("dopo".into());
            opened(&Pending::new(&dir.0), &*r).await;
            assert_eq!(*s.open.lock().unwrap(), ["altrui", "dopo"], "{refuses} {crash}");
            assert!(!dir.0.join("in-corso.json").exists())
        }
    }
    /// A key that may write and nothing more. It can't drop the parts of an upload that was stopped: the user learns of
    /// that once, and the entry goes. And where it can't even begin one, a few megabytes go as before.
    #[tokio::test]
    async fn a_key_that_may_only_write() {
        for poor in ["drop", "start"] {
            let (s, r) = store().await;
            s.objects.lock().unwrap().insert("/b/medio".into(), 3);
            *s.poor.lock().unwrap() = poor;
            *s.later.lock().unwrap() = (poor == "drop").then_some((4, true));
            let (pc, dir, yes) = (Dir::new(), Dir::new(), Yes::default());
            std::fs::File::create(pc.0.join("medio")).unwrap().set_len(TINY + 1).unwrap();
            {
                let pending = Pending::new(&dir.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let job = Job { front: &yes, stop: Default::default() };
                let o = upload(&job, &books, &*r, vec![pc.0.join("medio")], "/b").await.unwrap().unwrap();
                assert_eq!(o.done, usize::from(poor == "start"), "{o:?}")
            }
            assert_eq!(dir.0.join("in-corso.json").exists(), poor == "drop");
            let told = opened(&Pending::new(&dir.0), &*r).await;
            assert_eq!(told.matches("AbortMultipartUpload").count(), usize::from(poor == "drop"), "{told}");
            assert!(!dir.0.join("in-corso.json").exists())
        }
    }
    /// The number is on the disk of the PC before the first part is sent.
    #[tokio::test]
    async fn the_number_is_written_down_first() {
        let (s, r) = store().await;
        let (pc, dir, yes) = (Dir::new(), Dir::new(), Yes::default());
        let pending = Pending::new(&dir.0);
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let job = Job { front: &yes, stop: Default::default() };
        let notes = dir.0.join("in-corso.json");
        let look = async {
            loop {
                if s.asked.lock().unwrap().iter().any(|a| a.contains("partNumber")) {
                    return std::fs::read_to_string(&notes).unwrap();
                }
                tokio::time::sleep(Duration::from_millis(1)).await
            }
        };
        s.speed.store(50_000_000, SeqCst);
        let t = tokio::select! { _ = upload(&job, &books, &*r, vec![film(&pc)], "/b") => panic!(), t = look => t };
        assert!(t.contains(&format!("[[0,\"{}\"]]", s.open.lock().unwrap()[0])), "{t}")
    }
    /// The store copies by itself and finishes also if nobody waits any more: after a stop the user must not be told
    /// that nothing has happened.
    #[tokio::test]
    async fn stopping_while_the_store_copies() {
        let (s, r) = store().await;
        s.objects.lock().unwrap().extend([("/b/x".to_string(), 7), ("/b/d/x".to_string(), 3)]);
        s.copies.store(3, SeqCst);
        let (dir, yes, stop) = (Dir::new(), Yes::default(), CancellationToken::new());
        let pending = Pending::new(&dir.0);
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let job = Job { front: &yes, stop: stop.clone() };
        let press = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            stop.cancel()
        };
        let l = [Item { path: "/b/x".into(), dir: false }];
        let (o, ()) = tokio::join!(copy(&job, &books, &r, &l, &r, "/b/y"), press);
        assert_eq!(o.unwrap().unwrap().done, 1);
        assert_eq!(s.objects.lock().unwrap().get("/b/y/x"), Some(&7));
        assert!(!dir.0.join("in-corso.json").exists())
    }
    /// The copy is there, or the original is gone, and the store hasn't said so: nobody may take that for a no. At the next
    /// opening the user learns of what is there twice.
    #[tokio::test]
    async fn a_store_that_does_not_answer() {
        for (fails, moved) in
            [("copy", true), ("gateway", true), ("look", true), ("remove", true), ("copy", false), ("look", false)]
        {
            let (s, r) = store().await;
            s.objects.lock().unwrap().insert("/b/x".into(), 7);
            *s.fails.lock().unwrap() = fails;
            let (dir, yes) = (Dir::new(), Yes::default());
            let o = {
                let pending = Pending::new(&dir.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let job = Job { front: &yes, stop: Default::default() };
                let l = [Item { path: "/b/x".into(), dir: false }];
                if moved {
                    relocate(&job, &books, &r, &l, "/b/d", false, &mut vec![]).await
                } else {
                    copy(&job, &books, &r, &l, &r, "/b/d").await
                }
            };
            assert!(o.as_ref().is_err_and(|e| e.contains("Non so se il server l'ha fatto")), "{fails}: {o:?}");
            assert!(s.objects.lock().unwrap().contains_key("/b/d/x") && dir.0.join("in-corso.json").exists());
            assert_eq!(r.server(), "qui");
            *s.fails.lock().unwrap() = "";
            let told = opened(&Pending::new(&dir.0), &*r).await;
            let twice = moved && fails != "remove";
            assert_eq!(told.contains("c'è anche /b/d/x"), twice, "{fails}: {told}");
            assert!(!dir.0.join("in-corso.json").exists())
        }
    }
    /// Sending something takes long, and meanwhile somebody else writes under the same name. A store that doesn't know the
    /// condition gets everything all the same.
    #[tokio::test]
    async fn what_somebody_writes_meanwhile_stays() {
        let pc = Dir::new();
        // Small, in parts, and copied by the store.
        for (name, size) in [("poco", 5), ("tanto", SMALL as usize + 1), ("medio", TINY as usize + 1), ("x", 7)] {
            std::fs::File::create(pc.0.join(name)).unwrap().set_len(size as u64).unwrap();
            for terms in ["", "501", "400", "ignores"] {
                for (old, later) in [
                    (None, None),
                    (Some(3), None),
                    (None, Some((4, false))),
                    (None, Some((4, true))),
                    (Some(3), Some((4, true))),
                ] {
                    // In the last moment only the condition helps, and there are parts only of something large.
                    match later {
                        Some((_, false)) if !terms.is_empty() => continue,
                        // What replaces something goes in parts also if it isn't that large.
                        Some((_, true)) if name != "tanto" && (name != "medio" || old.is_none()) => continue,
                        _ => {}
                    }
                    let (s, r) = store().await;
                    *s.terms.lock().unwrap() = terms;
                    let to = format!("/b/d/{name}");
                    s.objects.lock().unwrap().extend(old.map(|n| (to.clone(), n)));
                    s.objects.lock().unwrap().insert("/b/x".into(), 7);
                    *s.later.lock().unwrap() = later;
                    let (dir, yes) = (Dir::new(), Yes::default());
                    let pending = Pending::new(&dir.0);
                    let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                    let job = Job { front: &yes, stop: Default::default() };
                    let o = if name == "x" {
                        copy(&job, &books, &r, &[Item { path: "/b/x".into(), dir: false }], &r, "/b/d").await
                    } else {
                        upload(&job, &books, &*r, vec![pc.0.join(name)], "/b/d").await
                    };
                    let (o, what) = (o.unwrap().unwrap(), format!("{name} {terms:?} {old:?} {later:?}"));
                    assert_eq!(s.objects.lock().unwrap()[&to], later.map_or(size, |l| l.0), "{what}");
                    assert_eq!(
                        (o.done, o.skipped.len()),
                        if later.is_some() { (0, 1) } else { (1, 0) },
                        "{what}: {o:?}"
                    );
                    if later.is_some() {
                        let why = if old.is_some() { changed() } else { exists() };
                        assert_eq!(o.skipped[0].1, why, "{what}")
                    }
                    assert_eq!(yes.0.lock().unwrap().len(), old.iter().count(), "{what}");
                    assert!(s.open.lock().unwrap().is_empty(), "{what}: le parti sono rimaste");
                    assert!(!dir.0.join("in-corso.json").exists(), "{what}")
                }
            }
        }
    }
    /// A store that refuses the condition once is asked without it from then on, also for what comes in parts.
    #[tokio::test]
    async fn a_store_without_conditions() {
        let (s, r) = store().await;
        *s.terms.lock().unwrap() = "501";
        for n in ["/b/uno", "/b/due"] {
            r.put_over(n, &mut &b"1234"[..], 4, None).await.unwrap()
        }
        let puts = || s.asked.lock().unwrap().iter().filter(|a| a.starts_with("PUT")).count();
        assert_eq!((puts(), s.objects.lock().unwrap().len()), (3, 2));
        // A word that can mean anything counts only if it works without the condition.
        let (s, r) = store().await;
        *s.terms.lock().unwrap() = "odd";
        r.put_over("/b/uno", &mut &b"1234"[..], 4, None).await.unwrap_err();
        *s.terms.lock().unwrap() = "";
        s.objects.lock().unwrap().insert("/b/uno".into(), 9);
        assert_eq!(r.put_over("/b/uno", &mut &b"1234"[..], 4, None).await, Err(exists()))
    }
    /// The system says 0, and yet there is something in it: S3 wants to know the length before.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_file_without_a_length() {
        let (s, r) = store().await;
        let (dir, yes) = (Dir::new(), Yes::default());
        let pending = Pending::new(&dir.0);
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let job = Job { front: &yes, stop: Default::default() };
        let l = vec!["/proc/version".into()];
        let o = upload(&job, &books, &*r, l, "/b").await.unwrap().unwrap();
        assert!(o.done == 0 && o.skipped[0].1.contains("quanto è grande") && s.objects.lock().unwrap().is_empty())
    }
    /// A server that lists a link with its own length. What it leads to is large.
    struct Links;
    #[async_trait]
    impl Remote for Links {
        async fn home(&self) -> E<String> {
            Ok("/".into())
        }
        async fn list(&self, _: &str) -> E<Vec<Entry>> {
            Ok(vec![Entry { name: "ultimo.iso".into(), link: true, size: 7, ..Entry::default() }])
        }
        async fn stat(&self, _: &str) -> E<Option<Entry>> {
            Ok(None)
        }
        async fn size(&self, _: &str) -> E<Option<u64>> {
            Ok(Some(part() + 1))
        }
        async fn get(&self, _: &str, _: Option<&Entry>, to: Dst<'_>) -> E<()> {
            loop {
                to.write_all(&[0; 65536]).await.map_err(|e| e.to_string())?
            }
        }
        async fn put(&self, _: &str, _: Src<'_>, _: u64, _: bool, _: Option<u32>) -> E<()> {
            unreachable!()
        }
        async fn mkdir(&self, _: &str) -> E<()> {
            unreachable!()
        }
        async fn rename(&self, _: &str, _: &str) -> Result<(), Stuck> {
            unreachable!()
        }
        async fn remove(&self, _: &str, _: bool) -> E<()> {
            unreachable!()
        }
    }
    #[tokio::test]
    async fn a_link_to_a_large_file() {
        let (s, r) = store().await;
        s.speed.store(200_000, SeqCst);
        let (dir, yes) = (Dir::new(), Yes::default());
        {
            let pending = Pending::new(&dir.0);
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            let job = Job { front: &yes, stop: Default::default() };
            let (from, l): (Arc<dyn Remote>, _) = (Arc::new(Links), [Item { path: "/ultimo.iso".into(), dir: false }]);
            let sent = async {
                while !s.asked.lock().unwrap().iter().any(|a| a.contains("partNumber")) {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
            };
            tokio::select! { o = copy(&job, &books, &from, &l, &r, "/b") => panic!("{o:?}"), () = sent => {} }
        }
        assert_eq!(s.open.lock().unwrap().len(), 1);
        opened(&Pending::new(&dir.0), &*r).await;
        assert!(s.open.lock().unwrap().is_empty() && !dir.0.join("in-corso.json").exists())
    }
    #[tokio::test]
    async fn a_bucket_with_something_in_it_stays() {
        let (s, r) = store().await;
        s.objects.lock().unwrap().insert("/b/x".into(), 1);
        let yes = Yes::default();
        let job = Job { front: &yes, stop: Default::default() };
        let gone = delete(&job, &*r, &[Item { path: "/b".into(), dir: true }]).await.unwrap().unwrap();
        assert_eq!(gone.skipped, [("/b".to_string(), "La cartella non è vuota".to_string())]);
        assert!(yes.0.lock().unwrap().is_empty());
        assert!(!s.asked.lock().unwrap().iter().any(|a| a.starts_with("DELETE")));
        // What is in it can still be deleted.
        delete(&job, &*r, &[Item { path: "/b/x".into(), dir: false }]).await.unwrap().unwrap();
        assert!(s.objects.lock().unwrap().is_empty())
    }
    /// Examples from the AWS documentation.
    #[test]
    fn signature() {
        let h = |v: &[(&str, &str)]| v.iter().map(|x| (x.0.to_string(), x.1.to_string())).collect::<Vec<_>>();
        let e = hex(&Sha256::digest(b""));
        let go = |p: &str, q: &str, l: &[(&str, &str)]| {
            sign(
                "GET",
                p,
                q,
                &h(l),
                &e,
                "20130524T000000Z",
                "us-east-1",
                "AKIAIOSFODNN7EXAMPLE",
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            )
        };
        let host = ("host", "examplebucket.s3.amazonaws.com");
        let (a, b) = (("x-amz-content-sha256", &*e), ("x-amz-date", "20130524T000000Z"));
        assert!(
            go("/test.txt", "", &[host, ("range", "bytes=0-9"), a, b])
                .ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41")
        );
        assert!(
            go("/", "max-keys=2&prefix=J", &[host, a, b])
                .ends_with("Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7")
        );
        assert_eq!(enc("a b/è+", true), "a%20b/%C3%A8%2B");
        assert_eq!(plain("a&amp;b &#233;&#x20ac; &boh; &"), "a&b é€ &boh; &");
        assert_eq!(tags("<A><K>1</K></A><A><K>2</K></A>", "K"), ["1", "2"]);
        assert_eq!(http_date("Wed, 21 Oct 2015 07:28:00 GMT"), 1445412480);
        assert_eq!(iso("2015-10-21T07:28:00.000Z"), 1445412480);
        assert!(split("/b/../x").is_err())
    }
}
