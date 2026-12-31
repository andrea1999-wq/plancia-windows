//! S3 stores (AWS, MinIO, Wasabi, R2…) for the File panel. The root lists the buckets; the AWS version 4 signature is
//! made here.
use crate::{
    app::{App, test},
    files::{Dst, Entry, Remote, Src, base, epoch, missing, month},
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
use std::{sync::Arc, time::Duration};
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
    _proxy: Option<Proxy>,
}
const OPEN: &str = "UNSIGNED-PAYLOAD";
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
            _proxy: proxy,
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
        let r = r.send().await.map_err(|e| {
            let mut e: &dyn std::error::Error = &e;
            while let Some(x) = e.source() {
                e = x
            }
            tr!("{0} non risponde: {1}", self.host, e)
        })?;
        if r.status().is_success() {
            return Ok(r);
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
            (404, _) => missing(),
            (_, "InvalidAccessKeyId" | "SignatureDoesNotMatch") => tr!("Accesso rifiutato: controlla chiave e segreto"),
            (403, _) => tr!("Permesso negato"),
            _ => {
                let m = tag(&t, "Message");
                tr!(
                    "Il server S3 risponde: {0}",
                    if m.is_empty() { format!("{code} {what}") } else { m.chars().take(300).collect() }
                )
            }
        })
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
            next = tag(&x, "NextContinuationToken");
            if tag(&x, "IsTruncated") != "true" || next.is_empty() || out.len() >= max {
                return Ok(out);
            }
        }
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
        match self.ask(Method::HEAD, &format!("/{b}/{k}"), &[], &[], None).await {
            Ok(r) => {
                let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("");
                Ok(Some(Entry {
                    name: base(f).into(),
                    size: h("content-length").parse().unwrap_or(0),
                    mtime: http_date(h("last-modified")),
                    ..Entry::default()
                }))
            }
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
    async fn get(&self, f: &str, to: Dst<'_>) -> E<()> {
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
        if fresh && self.stat(f).await?.is_some() {
            return Err(tr!("Esiste già un elemento con questo nome"));
        }
        let p = format!("/{b}/{k}");
        let one = part();
        if size <= one {
            return self.send(&p, &[], &[], from, size).await.map(|_| ());
        }
        // Large files: in parts, because in a single go S3 stops at 5 GB. There are 10,000 parts at most.
        let one = one.max(size.div_ceil(9999));
        let id = tag(&self.text(Method::POST, &p, &[("uploads", "")], &[], Some(String::new())).await?, "UploadId");
        let mut list = String::new();
        let r = async {
            let (mut left, mut n) = (size, 0);
            while left > 0 {
                n += 1;
                let z = left.min(one);
                let h = self.send(&p, &[("partNumber", &n.to_string()), ("uploadId", &id)], &[], &mut *from, z).await?;
                let tag = h.get("etag").and_then(|v| v.to_str().ok()).unwrap_or("");
                list += &format!("<Part><PartNumber>{n}</PartNumber><ETag>{tag}</ETag></Part>");
                left -= z
            }
            let x = self
                .text(
                    Method::POST,
                    &p,
                    &[("uploadId", &id)],
                    &[],
                    Some(format!("<CompleteMultipartUpload>{list}</CompleteMultipartUpload>")),
                )
                .await?;
            if x.contains("<Error>") {
                return Err(tr!("Il server S3 risponde: {0}", tag(&x, "Message")));
            }
            Ok(())
        }
        .await;
        if r.is_err() {
            let _ = self.ask(Method::DELETE, &p, &[("uploadId", &id)], &[], None).await;
        }
        r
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
    async fn rename(&self, a: &str, b: &str) -> E<()> {
        let e = self.stat(a).await?.ok_or_else(missing)?;
        if e.dir {
            return Err(tr!("S3 non sa rinominare le cartelle: creane una nuova e sposta i file"));
        }
        if e.size > 5 << 30 {
            return Err(tr!("S3 non rinomina file sopra i 5 GB"));
        }
        let ((fb, fk), (tb, tk)) = (split(a)?, split(b)?);
        let x = self
            .text(
                Method::PUT,
                &format!("/{tb}/{tk}"),
                &[],
                &[("x-amz-copy-source", enc(&format!("/{fb}/{fk}"), true))],
                Some(String::new()),
            )
            .await?;
        if x.contains("<Error>") || self.stat(b).await?.is_none_or(|n| n.size != e.size) {
            return Err(tr!("Copia non riuscita: il file originale è rimasto al suo posto"));
        }
        self.remove(a, false).await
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
