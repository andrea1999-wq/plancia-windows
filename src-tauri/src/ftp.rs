//! FTP and FTPS for the File panel. Each operation takes a free connection or opens one: during a transfer one can keep
//! browsing.
use crate::{
    app::App,
    files::{Cap, Dst, Entry, Remote, Src, base, copy, epoch, missing, month, partial, swap},
    ident,
    rdp::{Chain, chain, fingerprint, peer_fingerprint, public, tls, tls_config},
    ssh::{Boxed, Way, remember, s, trust},
    tr,
};
use async_trait::async_trait;
use serde_json::Value;
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};
use tokio_rustls::rustls::{
    ClientConfig, NamedGroup,
    client::{ClientSessionStore, Resumption, Tls12ClientSessionValue, Tls13ClientSessionValue},
    pki_types::ServerName,
};

type E<T> = Result<T, String>;
pub struct Ftp {
    host: String,
    port: u16,
    user: String,
    password: String,
    implicit: bool,
    tls: Option<Arc<ClientConfig>>,
    /** TLS 1.3 may come out of it: each connection then keeps its own tickets. */
    v13: bool,
    print: String,
    way: Way,
    idle: Mutex<Vec<(Ctl, Instant)>>,
    latin: Arc<AtomicBool>,
    /** Can the server rename? It is tried only once. */
    moves: OnceLock<bool>,
}
/// A command connection. `busy` = an answer is still missing: it can't be reused.
struct Ctl {
    io: BufReader<Boxed>,
    busy: bool,
    mlst: bool,
    unix: bool,
    latin: Arc<AtomicBool>,
    tls: Option<Arc<ClientConfig>>,
    tickets: Arc<Tickets>,
    /** The server gives TLS 1.3 tickets. */
    counted: bool,
}
/// Many servers want the same TLS session on the data as on the commands. In TLS 1.3 each ticket counts only once and not
/// all servers give new ones after an upload: each connection counts its own and, once they run out, is not reused.
#[derive(Debug, Default)]
struct Tickets {
    group: Mutex<Option<NamedGroup>>,
    old: Mutex<Option<Tls12ClientSessionValue>>,
    new: Mutex<Vec<(Instant, Tls13ClientSessionValue)>>,
}
impl Tickets {
    /// Old tickets don't count: some servers let them expire after half an hour, less than a transfer can take.
    fn left(&self) -> usize {
        self.new.lock().unwrap().iter().filter(|t| t.0.elapsed().as_secs() < 1200).count()
    }
}
impl ClientSessionStore for Tickets {
    fn set_kx_hint(&self, _: ServerName<'static>, g: NamedGroup) {
        *self.group.lock().unwrap() = Some(g)
    }
    fn kx_hint(&self, _: &ServerName<'_>) -> Option<NamedGroup> {
        *self.group.lock().unwrap()
    }
    fn set_tls12_session(&self, _: ServerName<'static>, v: Tls12ClientSessionValue) {
        *self.old.lock().unwrap() = Some(v)
    }
    fn tls12_session(&self, _: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        self.old.lock().unwrap().clone()
    }
    fn remove_tls12_session(&self, _: &ServerName<'static>) {
        *self.old.lock().unwrap() = None
    }
    fn insert_tls13_ticket(&self, _: ServerName<'static>, v: Tls13ClientSessionValue) {
        let mut l = self.new.lock().unwrap();
        if l.len() == 8 {
            l.remove(0);
        }
        l.push((Instant::now(), v))
    }
    fn take_tls13_ticket(&self, _: &ServerName<'static>) -> Option<Tls13ClientSessionValue> {
        self.new.lock().unwrap().pop().map(|t| t.1)
    }
}
struct Reply {
    code: u16,
    text: String,
}
fn changed() -> String {
    tr!("L'identità del server è cambiata durante la sessione: ricollegati")
}
fn lost() -> String {
    tr!("Connessione interrotta")
}
impl Reply {
    fn err(&self) -> String {
        match self.code {
            530 => tr!("Accesso rifiutato: controlla utente e password"),
            _ => tr!(
                "Il server FTP risponde: {0}",
                self.text.lines().next().unwrap_or("").chars().take(300).collect::<String>()
            ),
        }
    }
    fn ok(self) -> E<Self> {
        if self.code < 400 { Ok(self) } else { Err(self.err()) }
    }
}
/// Old servers write names in Latin-1: this shows from the first name that isn't UTF-8, and they are answered in the
/// same way.
fn decode(b: &[u8], latin: &AtomicBool) -> String {
    std::str::from_utf8(b).map(String::from).unwrap_or_else(|_| {
        latin.store(true, SeqCst);
        b.iter().map(|&c| c as char).collect()
    })
}

impl Ctl {
    async fn line(&mut self) -> E<Vec<u8>> {
        let mut b = vec![];
        let n = timeout(Duration::from_secs(90), (&mut self.io).take(65536).read_until(b'\n', &mut b))
            .await
            .map_err(|_| tr!("Il server FTP non risponde"))?
            .map_err(|_| lost())?;
        if n == 0 || b.last() != Some(&b'\n') {
            return Err(lost());
        }
        while matches!(b.last(), Some(b'\n' | b'\r')) {
            b.pop();
        }
        Ok(b)
    }
    async fn reply(&mut self) -> E<Reply> {
        let bad = || tr!("Su questa porta non risponde un server FTP");
        let first = self.line().await?;
        let num =
            |b: &[u8]| std::str::from_utf8(b.get(..3)?).ok()?.parse::<u16>().ok().filter(|n| (100..600).contains(n));
        let code = num(&first).ok_or_else(bad)?;
        let mut all = decode(first.get(4..).unwrap_or(b""), &self.latin);
        if first.get(3) == Some(&b'-') {
            for i in 0.. {
                if i > 100_000 || all.len() > 8 << 20 {
                    return Err(bad());
                }
                let l = self.line().await?;
                let end = num(&l) == Some(code) && l.get(3) == Some(&b' ');
                all.push('\n');
                all.push_str(&decode(if end { &l[4..] } else { &l }, &self.latin));
                if end {
                    break;
                }
            }
        }
        if code >= 200 {
            self.busy = false
        }
        Ok(Reply { code, text: all })
    }
    async fn send(&mut self, c: &str) -> E<()> {
        // A line break in a file name would become a second command.
        if c.contains(['\r', '\n', '\0']) {
            return Err(crate::app::invalid());
        }
        let mut b = if self.latin.load(SeqCst) && c.chars().all(|c| (c as u32) < 256) {
            c.chars().map(|c| c as u8).collect()
        } else {
            c.as_bytes().to_vec()
        };
        b.extend(b"\r\n");
        self.busy = true;
        self.io.get_mut().write_all(&b).await.map_err(|_| lost())?;
        self.io.get_mut().flush().await.map_err(|_| lost())
    }
    async fn cmd(&mut self, c: &str) -> E<Reply> {
        self.send(c).await?;
        self.reply().await
    }
}

impl Ftp {
    pub async fn open(app: &'static App, x: &Value) -> E<Self> {
        let (host, port, mode) = (s(x, "host").to_string(), x["port"].as_u64().unwrap_or(21) as u16, s(x, "tls"));
        let (user, password) = crate::app::login(app, x, true).await?;
        let pqc = app.pqc();
        let mut f = Self {
            host,
            port,
            user,
            password,
            implicit: mode == "implicit",
            tls: (mode != "none").then(|| tls_config(!pqc, pqc)),
            v13: pqc,
            print: String::new(),
            way: Way::open(app, "main", x).await?,
            idle: Mutex::default(),
            latin: Arc::default(),
            moves: OnceLock::new(),
        };
        // First it checks whether the server can encrypt and who it is, only then is the password sent.
        if f.tls.is_some() {
            // TLS 1.2 first: its session can be resumed any number of times, while TLS 1.3's tickets run out after a
            // few files and a new connection is then needed. Post-quantum exchanges however exist only in TLS 1.3: with
            // the experimental option it starts from that.
            let label = format!("{}:{port}", f.host);
            let mut seen = f.probe().await;
            if seen.is_err() {
                f.tls = Some(tls_config(pqc, pqc));
                f.v13 = !pqc;
                seen = f.probe().await
            }
            let seen = seen?;
            match seen {
                Some(l) => {
                    let fp = l.first().map(|c| fingerprint(c)).unwrap_or_default();
                    // Renewed certificate (Let's Encrypt does it every two months): if the earlier one too was valid as
                    // in a browser, the new one passes without questions. An identity confirmed by hand instead never
                    // becomes a public one by itself: there every change is asked about.
                    let open = public(l, &f.host).await;
                    if open
                        && ident::known(app, x).is_some_and(|k| k != fp)
                        && ident::level(app, x).as_deref() == Some("pubblico")
                    {
                        remember(app, x, &fp)
                    }
                    if !trust(app, "main", x, &fp, &tr!("l'identità del certificato FTPS")).await {
                        return Err(tr!("Certificato di {0} non accettato", label));
                    }
                    ident::set_level(app, x, if open { "pubblico" } else { "a mano" });
                    f.print = fp
                }
                // If it used encryption last time, someone in the middle may have removed it to read the password.
                None if ident::known(app, x).is_some() => {
                    return Err(tr!(
                        "{0} prima cifrava la connessione e adesso dice di non saperlo fare: qualcuno potrebbe essersi messo in mezzo. La password non è stata inviata. Se il cambio è voluto, scegli \"Cifratura: Nessuna\" nella sessione.",
                        label
                    ));
                }
                None => {
                    if !app
                        .confirm(
                            tr!("Collegarsi a {0} senza cifratura?", s(x, "name")),
                            tr!("Questo server FTP non sa cifrare: password e file viaggiano in chiaro e chi sta sulla stessa rete può leggerli. Se puoi, usa SFTP."),
                            tr!("Continua lo stesso"),
                            true,
                        )
                        .await
                    {
                        return Err(tr!("Annullato"));
                    }
                    f.tls = None
                }
            }
        }
        let c = f.dial().await?;
        f.back(c);
        Ok(f)
    }
    async fn probe(&self) -> E<Option<Chain>> {
        let mut c = self.hello().await?;
        self.secure(&mut c).await
    }
    async fn hello(&self) -> E<Ctl> {
        let mut raw = self.way.dial(&self.host, self.port).await?;
        let tickets = Arc::<Tickets>::default();
        let cfg = self.tls.as_ref().map(|t| {
            if !self.v13 {
                return t.clone();
            }
            let mut own = (**t).clone();
            own.resumption = Resumption::store(tickets.clone());
            Arc::new(own)
        });
        if self.implicit {
            let t = tls(cfg.clone().unwrap(), raw, &self.host)
                .await
                .map_err(|e| tr!("TLS con il server FTP non riuscito: {0}", e))?;
            if !self.print.is_empty() && peer_fingerprint(&t).as_ref() != Some(&self.print) {
                return Err(changed());
            }
            raw = Box::new(t)
        }
        let mut c = Ctl {
            io: BufReader::new(raw),
            busy: true,
            mlst: false,
            unix: true,
            latin: self.latin.clone(),
            tls: cfg,
            tickets,
            counted: false,
        };
        loop {
            let r = c.reply().await?;
            if r.code != 120 {
                r.ok()?;
                return Ok(c);
            }
        }
    }
    /// Turns on TLS and returns the server's certificates; None = the server can't do it.
    async fn secure(&self, c: &mut Ctl) -> E<Option<Chain>> {
        let Some(cfg) = c.tls.clone() else { return Ok(None) };
        let fail = |e: std::io::Error| tr!("TLS con il server FTP non riuscito: {0}", e);
        if self.implicit {
            let raw = self.way.dial(&self.host, self.port).await?;
            return Ok(Some(chain(&tls(cfg.clone(), raw, &self.host).await.map_err(fail)?)));
        }
        if c.cmd("AUTH TLS").await?.code != 234 {
            return Ok(None);
        }
        if !c.io.buffer().is_empty() {
            return Err(tr!("Risposta del server FTP non valida"));
        }
        let raw = std::mem::replace(c.io.get_mut(), Box::new(tokio::io::duplex(1).0));
        let t = tls(cfg.clone(), raw, &self.host).await.map_err(fail)?;
        let l = chain(&t);
        c.io = BufReader::new(Box::new(t));
        Ok(Some(l))
    }
    async fn dial(&self) -> E<Ctl> {
        let mut c = self.hello().await?;
        if self.tls.is_some()
            && !self.implicit
            && self.secure(&mut c).await?.and_then(|l| l.first().map(|c| fingerprint(c))).as_ref() != Some(&self.print)
        {
            return Err(changed());
        }
        let mut r = c.cmd(&format!("USER {}", self.user)).await?;
        if r.code == 331 || r.code == 332 {
            r = c.cmd(&format!("PASS {}", self.password)).await?
        }
        r.ok()?;
        if self.tls.is_some() {
            c.cmd("PBSZ 0").await?;
            c.cmd("PROT P").await?.ok()?;
        }
        let f = c.cmd("FEAT").await?.text.to_uppercase();
        c.mlst = f.contains("MLST");
        if f.contains("UTF8") {
            c.cmd("OPTS UTF8 ON").await?;
        }
        if !c.mlst {
            c.unix = !c.cmd("SYST").await?.text.to_uppercase().contains("WINDOWS")
        }
        c.cmd("TYPE I").await?.ok()?;
        c.counted = c.tickets.left() > 0;
        Ok(c)
    }
    async fn take(&self) -> E<Ctl> {
        loop {
            let l = self.idle.lock().unwrap().pop();
            let Some((mut c, at)) = l else { return self.dial().await };
            if at.elapsed().as_secs() < 15
                || matches!(timeout(Duration::from_secs(5), c.cmd("NOOP")).await, Ok(Ok(r)) if r.code < 400)
            {
                return Ok(c);
            }
        }
    }
    fn back(&self, c: Ctl) {
        let mut l = self.idle.lock().unwrap();
        if !c.busy && l.len() < 3 && (!c.counted || c.tickets.left() > 0) {
            l.push((c, Instant::now()))
        }
    }
    /// Data channel, always towards the same server: the address it declares doesn't count (behind a NAT it is wrong).
    async fn data(&self, c: &mut Ctl, cmd: &str) -> E<Boxed> {
        let r = c.cmd("EPSV").await?;
        let port = if r.code == 229 {
            r.text.rsplit('|').nth(1).and_then(|p| p.parse::<u16>().ok())
        } else {
            let r = c.cmd("PASV").await?.ok()?;
            let t = &r.text;
            let n: Vec<u16> = t
                .rsplit_once('(')
                .map_or(&**t, |x| x.1)
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|x| x.parse().ok())
                .collect();
            (n.len() >= 6 && n[4] < 256 && n[5] < 256).then(|| n[4] * 256 + n[5])
        }
        .ok_or_else(|| tr!("Risposta del server FTP non valida"))?;
        let raw = self.way.dial(&self.host, port).await?;
        let r = c.cmd(cmd).await?;
        if r.code == 550 {
            return Err(if cmd.starts_with("RETR") && r.text.to_lowercase().contains("no such") {
                missing()
            } else {
                r.err()
            });
        }
        r.ok()?;
        match &c.tls {
            Some(t) => {
                let t = tls(t.clone(), raw, &self.host)
                    .await
                    .map_err(|e| tr!("TLS con il server FTP non riuscito: {0}", e))?;
                if peer_fingerprint(&t).as_deref() != Some(&self.print) {
                    return Err(changed());
                }
                Ok(Box::new(t))
            }
            None => Ok(raw),
        }
    }
    async fn read(&self, c: &mut Ctl, cmd: &str, to: Dst<'_>) -> E<()> {
        let mut d = self.data(c, cmd).await?;
        let r = copy(&mut Lenient(&mut d), to).await;
        drop(d);
        r?;
        if c.busy {
            c.reply().await?.ok()?;
        }
        Ok(())
    }
    async fn rows(&self, c: &mut Ctl, dir: &str) -> E<Vec<Entry>> {
        let mut b = Cap(vec![], 64 << 20, tr!("Risposta del server troppo grande"));
        if c.mlst {
            self.read(c, &format!("MLSD {dir}"), &mut b).await?;
            return Ok(decode(&b.0, &c.latin).lines().filter_map(mlsx).collect());
        }
        c.cmd(&format!("CWD {dir}")).await?.ok()?;
        let first = if c.unix { "LIST -a" } else { "LIST" };
        let r = self.read(c, first, &mut b).await;
        if c.unix && (r.is_err() && !c.busy || b.0.is_empty()) {
            b.0.clear();
            self.read(c, "LIST", &mut b).await?
        } else {
            r?
        }
        let now = crate::vault::now() / 1000;
        Ok(decode(&b.0, &c.latin).lines().filter_map(|l| listing(l, now)).collect())
    }
    async fn look(&self, c: &mut Ctl, f: &str) -> E<Option<Entry>> {
        if f.trim_matches('/').is_empty() {
            return Ok(Some(Entry { name: "/".into(), dir: true, ..Entry::default() }));
        }
        if c.mlst {
            let r = c.cmd(&format!("MLST {f}")).await?;
            if r.code == 550 {
                return Ok(None);
            }
            let r = r.ok()?;
            return Ok(r.text.lines().find_map(|l| mlsx(l.trim_start())).map(|e| Entry { name: base(f).into(), ..e }));
        }
        let up = f.trim_end_matches('/').rsplit_once('/').map_or("/", |x| if x.0.is_empty() { "/" } else { x.0 });
        let Ok(l) = self.rows(c, up).await else { return if c.busy { Err(lost()) } else { Ok(None) } };
        let Some(mut e) = l.into_iter().find(|e| e.name == base(f)) else { return Ok(None) };
        // The listing only has minutes: to notice changes the precise time is needed.
        if !e.dir {
            let r = c.cmd(&format!("MDTM {f}")).await?;
            if r.code == 213
                && let Some(t) = stamp(r.text.trim())
            {
                e.mtime = t
            }
        }
        Ok(Some(e))
    }
}
/// Many servers close the data without TLS's final greeting: it is the 226 answer that says the file is whole.
struct Lenient<'a>(&'a mut Boxed);
impl tokio::io::AsyncRead for Lenient<'_> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        c: &mut std::task::Context,
        b: &mut tokio::io::ReadBuf,
    ) -> std::task::Poll<std::io::Result<()>> {
        match std::pin::Pin::new(&mut *self.0).poll_read(c, b) {
            std::task::Poll::Ready(Err(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                std::task::Poll::Ready(Ok(()))
            }
            r => r,
        }
    }
}

macro_rules! with {
    ($me:expr, $c:ident, $e:expr) => {{
        let mut c = $me.take().await?;
        let r: E<_> = {
            let $c = &mut c;
            async { $e }.await
        };
        $me.back(c);
        r
    }};
}
#[async_trait]
impl Remote for Ftp {
    async fn home(&self) -> E<String> {
        with!(self, c, {
            let r = c.cmd("PWD").await?.ok()?;
            Ok(r.text
                .split_once('"')
                .and_then(|x| x.1.rsplit_once('"'))
                .map(|x| x.0.replace("\"\"", "\""))
                .filter(|p| p.starts_with('/'))
                .unwrap_or_else(|| "/".into()))
        })
    }
    async fn list(&self, dir: &str) -> E<Vec<Entry>> {
        with!(self, c, self.rows(c, dir).await)
    }
    async fn stat(&self, f: &str) -> E<Option<Entry>> {
        with!(self, c, self.look(c, f).await)
    }
    async fn get(&self, f: &str, to: Dst<'_>) -> E<()> {
        with!(self, c, self.read(c, &format!("RETR {f}"), to).await)
    }
    async fn put(&self, f: &str, from: Src<'_>, _: u64, fresh: bool, mode: Option<u32>) -> E<()> {
        with!(self, c, {
            if fresh && self.look(c, f).await?.is_some() {
                return Err(tr!("Esiste già un elemento con questo nome"));
            }
            let mut d = self.data(c, &format!("STOR {f}")).await?;
            copy(from, &mut d).await?;
            let _ = d.shutdown().await;
            if c.counted {
                // Read to the end, to receive the new ticket.
                let (mut rest, mut nowhere) = (Lenient(&mut d), tokio::io::sink());
                let _ = timeout(Duration::from_secs(5), tokio::io::copy(&mut rest, &mut nowhere)).await;
            }
            drop(d);
            c.reply().await?.ok()?;
            if let Some(m) = mode {
                c.cmd(&format!("SITE CHMOD {m:o} {f}")).await?;
            }
            Ok(())
        })
    }
    async fn mkdir(&self, d: &str) -> E<()> {
        with!(self, c, c.cmd(&format!("MKD {d}")).await?.ok().map(|_| ()))
    }
    async fn rename(&self, a: &str, b: &str) -> E<()> {
        with!(self, c, {
            c.cmd(&format!("RNFR {a}")).await?.ok()?;
            c.cmd(&format!("RNTO {b}")).await?.ok().map(|_| ())
        })
    }
    async fn remove(&self, f: &str, dir: bool) -> E<()> {
        with!(self, c, {
            if !dir {
                return c.cmd(&format!("DELE {f}")).await?.ok().map(|_| ());
            }
            let r = c.cmd(&format!("RMD {f}")).await?;
            if r.code == 550 && self.rows(c, f).await.is_ok_and(|l| l.iter().any(|e| e.name != "." && e.name != "..")) {
                return Err(tr!("La cartella non è vuota"));
            }
            r.ok().map(|_| ())
        })
    }
    async fn size(&self, f: &str) -> E<Option<u64>> {
        with!(self, c, {
            let r = c.cmd(&format!("SIZE {f}")).await?;
            if r.code == 213
                && let Ok(n) = r.text.trim().parse()
            {
                return Ok(Some(n));
            }
            Ok(self.look(c, f).await?.map(|e| e.size).filter(|n| *n > 0))
        })
    }
    async fn aside(&self, f: &str, old: Option<&Entry>) -> E<Option<String>> {
        if old.is_some_and(|o| o.link || o.mode != 0 && o.mode & 0o222 == 0) || self.moves.get() == Some(&false) {
            return Ok(None);
        }
        let mut tmp = partial(f)?;
        if self.put(&tmp, &mut &b""[..], 0, false, None).await.is_err() {
            return Ok(None);
        }
        if self.moves.get().is_none() {
            let t = partial(f)?;
            let ok = self.rename(&tmp, &t).await.is_ok();
            let _ = self.moves.set(ok);
            if ok {
                tmp = t
            } else {
                let _ = self.remove(&tmp, false).await;
                return Ok(None);
            }
        }
        // Another user's file is rewritten in place, otherwise its owner would change.
        if let Some(o) = old.filter(|o| !o.owner.is_empty())
            && self.stat(&tmp).await?.is_none_or(|n| n.owner != o.owner)
        {
            let _ = self.remove(&tmp, false).await;
            return Ok(None);
        }
        Ok(Some(tmp))
    }
    async fn publish(&self, tmp: &str, f: &str, old: Option<&Entry>) -> E<()> {
        if let Some(o) = old.filter(|o| o.mode != 0) {
            with!(self, c, c.cmd(&format!("SITE CHMOD {:o} {tmp}", o.mode)).await)?;
        }
        match self.rename(tmp, f).await {
            Err(_) if old.is_some() => swap(self, tmp, f).await,
            r => r,
        }
    }
    async fn close(&self) {
        let l = std::mem::take(&mut *self.idle.lock().unwrap());
        for (mut c, _) in l {
            let _ = timeout(Duration::from_secs(2), c.send("QUIT")).await;
        }
    }
}

/// "20260131235959.123" → seconds.
fn stamp(t: &str) -> Option<i64> {
    if t.len() < 14 || !t.bytes().take(14).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| t[a..b].parse::<i64>().ok();
    Some(epoch(n(0, 4)?, n(4, 6)?, n(6, 8)?, n(8, 10)?, n(10, 12)?, n(12, 14)?))
}
/// A line of MLSD/MLST: "type=file;size=5;modify=...; name".
fn mlsx(l: &str) -> Option<Entry> {
    let (facts, name) = l.split_once(' ')?;
    if !facts.contains('=') {
        return None;
    }
    let mut e = Entry { name: name.into(), ..Entry::default() };
    for f in facts.split(';') {
        let Some((k, v)) = f.split_once('=') else { continue };
        match &*k.to_lowercase() {
            "type" => {
                let v = v.to_lowercase();
                if v == "cdir" || v == "pdir" {
                    return Some(Entry {
                        name: if base(name).is_empty() { "/".into() } else { ".".into() },
                        dir: true,
                        ..e
                    });
                }
                e.dir = v == "dir";
                e.link = v.contains("link")
            }
            "size" => e.size = v.parse().unwrap_or(0),
            "modify" => e.mtime = stamp(v).unwrap_or(0),
            "unix.owner" | "unix.uid" | "unix.group" | "unix.gid" => {
                e.owner.push_str(v);
                e.owner.push(' ')
            }
            "unix.mode" => e.mode = u32::from_str_radix(v, 8).unwrap_or(0) & 0o7777,
            _ => {}
        }
    }
    Some(e)
}
/// A line of LIST, like "ls -l" or like "dir" on Windows.
fn listing(l: &str, now: i64) -> Option<Entry> {
    let mut rest = l;
    let mut word = || {
        rest = rest.trim_start();
        let i = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (w, r) = rest.split_at(i);
        rest = r;
        w
    };
    let a = word();
    if a.as_bytes().first().is_some_and(u8::is_ascii_digit) && a.contains('-') {
        let (d, t, z) = (a, word(), word());
        let name = rest.trim_start();
        let n: Vec<i64> = d.split('-').filter_map(|x| x.parse().ok()).collect();
        let (h, m) = t.get(..5)?.split_once(':')?;
        let mut h: i64 = h.parse().ok()?;
        let up = t.to_uppercase();
        if up.ends_with("PM") && h < 12 {
            h += 12
        }
        if up.ends_with("AM") && h == 12 {
            h = 0
        }
        if n.len() != 3 || name.is_empty() {
            return None;
        }
        let y = if n[2] > 99 {
            n[2]
        } else if n[2] < 70 {
            2000 + n[2]
        } else {
            1900 + n[2]
        };
        return Some(Entry {
            name: name.into(),
            dir: z == "<DIR>",
            size: z.parse().unwrap_or(0),
            mtime: epoch(y, n[0], n[1], h, m.parse().ok()?, 0),
            ..Entry::default()
        });
    }
    if a.len() < 10 || !"dl-bcps".contains(&a[..1]) {
        return None;
    }
    let bits = a.as_bytes();
    let mode = (1..10).fold(0, |m, i| m << 1 | u32::from(bits[i] != b'-' && bits[i] != b'S' && bits[i] != b'T'));
    word();
    let owner = format!("{} {}", word(), word());
    let mut size = word();
    let mut m = word();
    if month(m).is_none() {
        size = m;
        m = word()
    } // device file: two numbers in place of the size
    let (m, d, y) = (month(m)?, word().parse().ok()?, word());
    let name = rest.strip_prefix(' ')?;
    let mtime = match y.split_once(':') {
        Some((h, mi)) => {
            let (h, mi) = (h.parse().ok()?, mi.parse().ok()?);
            let mut year = 1970 + now / 31_556_952;
            if epoch(year, m, d, h, mi, 0) > now + 86400 {
                year -= 1
            }
            epoch(year, m, d, h, mi, 0)
        }
        None => epoch(y.parse().ok()?, m, d, 0, 0, 0),
    };
    let link = bits[0] == b'l';
    let name = if link { name.split(" -> ").next().unwrap_or(name) } else { name };
    Some(Entry {
        name: name.into(),
        dir: bits[0] == b'd',
        link,
        size: size.trim_end_matches(',').parse().unwrap_or(0),
        mtime,
        mode,
        owner,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::join;
    #[test]
    fn listings() {
        let now = epoch(2026, 12, 22, 12, 0, 0);
        assert_eq!(now, 1797940800);
        let e = listing("-rw-r-----   1 bob  staff      1234 Mar  5 08:30 due  spazi.txt", now).unwrap();
        assert_eq!((&*e.name, e.size, e.mode, e.mtime), ("due  spazi.txt", 1234, 0o640, epoch(2026, 3, 5, 8, 30, 0)));
        assert_eq!(
            listing("lrwxrwxrwx 1 0 0 7 Dec 31 23:00 bin -> usr/bin", now).map(|e| (e.name, e.link, e.mtime)),
            Some(("bin".into(), true, epoch(2025, 12, 31, 23, 0, 0)))
        );
        assert!(listing("total 12", now).is_none());
        assert_eq!(listing("crw-rw-rw- 1 0 0 1, 3 Jan 1 2020 null", now).unwrap().name, "null");
        let w = listing("10-23-24  02:05PM       <DIR>          Program Files", now).unwrap();
        assert_eq!((&*w.name, w.dir, w.mtime), ("Program Files", true, epoch(2024, 10, 23, 14, 5, 0)));
        assert_eq!(
            mlsx("type=file;size=5;modify=20260131235959.5;UNIX.mode=0600; a b"),
            Some(Entry {
                name: "a b".into(),
                size: 5,
                mtime: epoch(2026, 1, 31, 23, 59, 59),
                mode: 0o600,
                ..Entry::default()
            })
        );
        assert_eq!(mlsx("type=cdir; /x").unwrap().name, ".");
        assert_eq!(join("/a", "b"), "/a/b")
    }
}
