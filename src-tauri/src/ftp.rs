//! FTP and FTPS for the File panel. Each operation takes a free connection or opens one: during a transfer one can keep
//! browsing.
use crate::{
    app::App,
    files::{
        Cap, Dst, Entry, Look, Remote, Src, Stuck, base, copy, epoch, exists, incomplete, join, missing, month, up,
    },
    ident,
    rdp::{Chain, chain, fingerprint, peer_fingerprint, public, tls, tls_config},
    ssh::{Boxed, Way, remember, s, trust},
    tr,
};
use async_trait::async_trait;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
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
    /// Where it leads, as `ident::target` says.
    place: String,
    way: Way,
    idle: Mutex<Vec<(Ctl, Instant)>>,
    latin: Arc<AtomicBool>,
    /** Can the server rename and remove? That differs from folder to folder. And write a second time in the same file? It
     * is tried only once. */
    moves: Mutex<HashMap<String, bool>>,
    again: OnceLock<bool>,
    owed: Arc<AtomicUsize>,
    /** Its lists have seconds. */
    exact: AtomicBool,
    /** Does it say yes to SIZE and to CWD only for what is there? Asked when it first says yes. */
    honest: [OnceLock<bool>; 2],
    windows: OnceLock<bool>,
}
/// A command connection. `busy` = an answer is still missing: it can't be reused.
struct Ctl {
    io: BufReader<Boxed>,
    busy: bool,
    /** The code of the last answer. */
    last: u16,
    mlst: bool,
    unix: bool,
    latin: Arc<AtomicBool>,
    /** The last list wasn't complete: pure-ftpd stops at 10,000 entries and says it only in words. */
    short: bool,
    /** What it is waiting for creates or moves something, and how many such answers have never come. */
    acts: bool,
    owed: Arc<AtomicUsize>,
    tls: Option<Arc<ClientConfig>>,
    tickets: Arc<Tickets>,
    /** The server gives TLS 1.3 tickets. */
    counted: bool,
}
/// Every connection that is given up passes from here: after a time-out, a dropped line, or somebody who stops waiting.
impl Drop for Ctl {
    fn drop(&mut self) {
        if self.busy && self.acts {
            self.owed.fetch_add(1, SeqCst);
        }
    }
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
            452 | 552 => crate::files::full(),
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

/// How long an answer may take.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 90 });
impl Ctl {
    /// How long a file is; `None`: it isn't there, or the server doesn't say it.
    async fn length(&mut self, f: &str) -> E<Option<u64>> {
        let r = self.cmd(&format!("SIZE {f}")).await?;
        Ok(r.text.trim().parse().ok().filter(|_| r.code == 213))
    }
    /// When it was changed, to the second.
    async fn time(&mut self, f: &str) -> E<Option<i64>> {
        let r = self.cmd(&format!("MDTM {f}")).await?;
        Ok(stamp(r.text.trim()).filter(|_| r.code == 213))
    }
    /// Ends an upload. `whole`: nothing has stopped it, so the server may still hand over the ticket for the next one.
    async fn sent(&mut self, mut d: Boxed, whole: bool) {
        let _ = d.shutdown().await;
        if self.counted && whole {
            let (mut rest, mut nowhere) = (Lenient(&mut d), tokio::io::sink());
            let _ = timeout(Duration::from_secs(5), tokio::io::copy(&mut rest, &mut nowhere)).await;
        }
    }
    async fn line(&mut self) -> E<Vec<u8>> {
        let mut b = vec![];
        let n = timeout(PATIENCE, (&mut self.io).take(65536).read_until(b'\n', &mut b))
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
        // 421: the server closes the connection.
        if code >= 200 && code != 421 {
            self.busy = false
        }
        self.last = code;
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
        self.acts = ["STOR ", "MKD ", "RNTO "].iter().any(|a| c.starts_with(a));
        self.io.get_mut().write_all(&b).await.map_err(|_| lost())?;
        self.io.get_mut().flush().await.map_err(|_| lost())
    }
    async fn cmd(&mut self, c: &str) -> E<Reply> {
        self.send(c).await?;
        self.reply().await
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
            place: ident::target(x),
            way: Way::open(app, "main", x).await?,
            idle: Mutex::default(),
            latin: Arc::default(),
            moves: Mutex::default(),
            again: OnceLock::new(),
            owed: Arc::default(),
            exact: false.into(),
            honest: Default::default(),
            windows: OnceLock::new(),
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
            last: 0,
            mlst: false,
            unix: true,
            latin: self.latin.clone(),
            short: false,
            acts: false,
            owed: self.owed.clone(),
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
        self.exact.store(c.mlst, SeqCst);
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
        c.short = false;
        if c.busy {
            c.short = c.reply().await?.ok()?.text.to_lowercase().contains("truncated")
        }
        Ok(())
    }
    async fn rows(&self, c: &mut Ctl, dir: &str) -> E<Vec<Entry>> {
        if !c.mlst {
            return self.long(c, dir).await;
        }
        let mut b = Cap(vec![], 64 << 20, tr!("Risposta del server troppo grande"));
        self.read(c, &format!("MLSD {dir}"), &mut b).await?;
        Ok(decode(&b.0, &c.latin).lines().filter_map(mlsx).collect())
    }
    /// The list for people, like "ls -l".
    async fn long(&self, c: &mut Ctl, dir: &str) -> E<Vec<Entry>> {
        let mut b = Cap(vec![], 64 << 20, tr!("Risposta del server troppo grande"));
        c.cmd(&format!("CWD {dir}")).await?.ok()?;
        let first = if c.unix { "LIST -a" } else { "LIST" };
        let mut r = self.read(c, first, &mut b).await;
        if c.unix && !c.busy && (r.is_err() || b.0.is_empty()) {
            b.0.clear();
            r = self.read(c, "LIST", &mut b).await
        }
        if !c.busy {
            // Some servers refuse everything once the folder they are in has been deleted.
            c.cmd("CWD /").await?;
        }
        r?;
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
        let l = match self.rows(c, up(f)).await {
            Ok(l) => l,
            // Only the server's own "there is no such folder" means that the file isn't there. After any other failure
            // it may well be, and whoever takes it for missing would write over it.
            Err(_) if !c.busy && c.last == 550 => return Ok(None),
            Err(e) => return Err(e),
        };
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
    /// Makes a file, empty. False = not here: a protected folder. A full disk or a lost line are something else.
    async fn touch(&self, f: &str) -> E<bool> {
        with!(self, c, {
            let d = match self.data(c, &format!("STOR {f}")).await {
                Ok(d) => d,
                Err(_) if !c.busy && matches!(c.last, 550 | 553) => return Ok(false),
                Err(e) => return Err(e),
            };
            c.sent(d, true).await;
            c.reply().await?.ok().map(|_| true)
        })
    }
    /// Renames, and says also with which code the server has refused.
    async fn moved(&self, a: &str, b: &str) -> Result<(), (Stuck, u16)> {
        let mut c = self.take().await.map_err(|e| (e.into(), 0))?;
        let r = async {
            c.cmd(&format!("RNFR {a}")).await?.ok()?;
            // From here on the server may do it even if its answer gets lost.
            c.cmd(&format!("RNTO {b}")).await.map_err(Stuck::Unknown)?.ok()?;
            Ok(())
        }
        .await;
        let last = c.last;
        self.back(c);
        r.map_err(|e| (e, last))
    }
    /// Can files get a temporary name here? Tried once, with an empty file that goes again. `false` for this file only,
    /// if the server has refused without saying that it doesn't know how to.
    async fn try_moving(&self, tmp: &str) -> E<bool> {
        if !self.touch(tmp).await? {
            return Ok(false);
        }
        // The end of the name stays the same: if something stops here, the clean-up finds it. And it isn't longer than
        // the first one, which may already be as long as a name can be.
        let name = base(tmp);
        let first = if name.starts_with('_') { '-' } else { '_' };
        let other = join(up(tmp), &format!("{first}{}", &name[name.chars().next().map_or(0, char::len_utf8)..]));
        let tried = match self.moved(tmp, &other).await {
            Ok(()) => {
                let back = self.moved(&other, tmp).await;
                if back.is_err() {
                    let _ = self.remove(&other, false).await;
                }
                back
            }
            r => r,
        };
        let (renames, unknown) = match tried {
            Ok(()) => (true, false),
            Err((Stuck::Refused { .. }, code)) => (false, matches!(code, 500 | 502 | 504)),
            Err((e, _)) => return Err(e.into()),
        };
        // What can't be removed can't be temporary.
        let stays = !crate::files::sweep(self, tmp).await;
        if stays && !self.alive().await {
            return Err(lost());
        }
        let moves = renames && !stays;
        if moves || unknown || stays {
            self.moves.lock().unwrap().insert(up(tmp).into(), moves);
        }
        Ok(moves)
    }
    /// Some servers say yes to every name: then that means nothing, and only the list counts.
    async fn says_yes(&self, f: &str, folder: bool) -> E<bool> {
        let ask = async |f: &str| {
            with!(self, c, {
                if !folder {
                    return Ok(c.length(f).await?.is_some());
                }
                let yes = c.cmd(&format!("CWD {f}")).await?.code == 250;
                if yes {
                    c.cmd("CWD /").await?;
                }
                Ok(yes)
            })
        };
        let honest = &self.honest[usize::from(folder)];
        if honest.get() == Some(&false) || !ask(f).await? {
            return Ok(false);
        }
        if honest.get().is_none() {
            let nobody = join(up(f), &format!("{}.{}", crate::vault::hex::<4>()?, crate::vault::hex::<4>()?));
            let _ = honest.set(!ask(&nobody).await?);
        }
        Ok(honest.get() == Some(&true))
    }
    /// Some servers refuse to write in a file that is already there, others give the second one another name.
    async fn writes_again(&self, tmp: &str) -> E<bool> {
        if let Some(known) = self.again.get() {
            return Ok(*known);
        }
        let twin = format!("{tmp}.1");
        let again = self.touch(tmp).await? && self.stat(&twin).await?.is_none();
        if !again {
            let _ = self.remove(&twin, false).await;
        }
        Ok(*self.again.get_or_init(|| again))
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

#[async_trait]
impl Remote for Ftp {
    fn server(&self) -> String {
        self.place.clone()
    }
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
    /// With MLSD some servers describe what a link leads to and don't say that it is one. "ls -l" does.
    async fn descend(&self, dir: &str) -> E<Vec<Entry>> {
        with!(self, c, {
            let mut l = self.rows(c, dir).await?;
            if c.short {
                return Err(incomplete());
            }
            let real = |e: &Entry| !matches!(&*e.name, "." | ".." | "/");
            if !c.mlst || !l.iter().any(real) {
                return Ok(l);
            }
            let long = self.long(c, dir).await?;
            if c.short {
                return Err(incomplete());
            }
            let links: HashMap<&str, bool> = long.iter().map(|x| (&*x.name, x.link)).collect();
            for e in l.iter_mut().filter(|e| real(e)) {
                match links.get(&*e.name) {
                    Some(link) => e.link |= link,
                    None if e.dir => {
                        return Err(tr!("Il server non dice se {0} è una cartella o un collegamento", e.name));
                    }
                    // It may be one: it can be copied and removed all the same, but it isn't moved in place of anything.
                    None => e.link = true,
                }
            }
            Ok(l)
        })
    }
    async fn stat(&self, f: &str) -> E<Option<Entry>> {
        with!(self, c, self.look(c, f).await)
    }
    /// MLST describes what a link leads to and doesn't say that it is one either.
    async fn lstat(&self, f: &str) -> E<Option<Entry>> {
        with!(self, c, {
            let Some(mut e) = self.look(c, f).await? else { return Ok(None) };
            if c.mlst && e.name != "/" {
                match self.long(c, up(f)).await {
                    Ok(l) => match l.iter().find(|x| x.name == e.name) {
                        Some(x) => e.link |= x.link,
                        None if c.short => return Err(incomplete()),
                        None => {}
                    },
                    Err(e) if c.busy => return Err(e),
                    // A folder one may not list: nothing more can be known.
                    Err(_) => {}
                }
            }
            Ok(Some(e))
        })
    }
    /// Whether it is a link has just been seen, and asking for that means reading the whole folder.
    async fn glance(&self, f: &str) -> E<Option<Entry>> {
        if !self.exact.load(SeqCst) {
            let (size, time) = with!(self, c, Ok::<_, String>((c.length(f).await?, c.time(f).await?)))?;
            if let (Some(size), Some(mtime)) = (size, time) {
                return Ok(Some(Entry { name: base(f).into(), size, mtime, ..Entry::default() }));
            }
        }
        self.stat(f).await
    }
    /// "ls -l" only knows minutes, or even days.
    async fn precise(&self, f: &str, e: Entry) -> E<Entry> {
        if self.exact.load(SeqCst) || e.dir {
            return Ok(e);
        }
        let time = with!(self, c, c.time(f).await)?;
        Ok(Entry { mtime: time.unwrap_or(e.mtime), ..e })
    }
    /// Without MLST a name is only looked for in the list, and there it is as somebody has written it.
    async fn finds(&self, f: &str) -> E<bool> {
        if !self.exact.load(SeqCst) {
            // A folder has no size, but one can go there.
            for folder in [false, true] {
                if self.says_yes(f, folder).await? {
                    return Ok(true);
                }
            }
        }
        Ok(self.lstat(f).await?.is_some())
    }
    /// Without MLST the only answer would be a whole list, and that name is never in it.
    async fn windows(&self, dir: &str) -> E<bool> {
        if !self.exact.load(SeqCst) {
            return Ok(false);
        }
        if let Some(known) = self.windows.get() {
            return Ok(*known);
        }
        let there = self.stat(&join(dir, ".\\.")).await;
        Ok(there.is_ok_and(|e| *self.windows.get_or_init(|| e.is_some())))
    }
    fn latin(&self) -> bool {
        self.latin.load(SeqCst)
    }
    fn speak_latin(&self) {
        self.latin.store(true, SeqCst)
    }
    fn owed(&self) -> usize {
        self.owed.load(SeqCst)
    }
    async fn drafts(&self, probe: &str) -> E<bool> {
        let known = self.moves.lock().unwrap().get(up(probe)).copied();
        match known {
            Some(known) => Ok(known),
            None => self.try_moving(probe).await,
        }
    }
    async fn get(&self, f: &str, _: Option<&Entry>, to: Dst<'_>) -> E<()> {
        with!(self, c, self.read(c, &format!("RETR {f}"), to).await)
    }
    async fn put(&self, f: &str, from: Src<'_>, _: u64, fresh: bool, mode: Option<u32>) -> E<()> {
        with!(self, c, {
            if fresh && self.look(c, f).await?.is_some() {
                return Err(exists());
            }
            let mut d = self.data(c, &format!("STOR {f}")).await?;
            let sent = copy(from, &mut d).await;
            c.sent(d, sent.is_ok()).await;
            // Also if the content has stopped halfway: only this answer says that the server is no longer writing.
            let r = c.reply().await;
            if let Err(e) = sent {
                // What the server says is more exact than a data channel that breaks off, unless the user has stopped.
                return Err(match r {
                    Ok(r) if r.code >= 400 && e != crate::transfer::stopped() => r.err(),
                    _ => e,
                });
            }
            r?.ok()?;
            if let Some(m) = mode {
                c.cmd(&format!("SITE CHMOD {m:o} {f}")).await?;
            }
            Ok(())
        })
    }
    async fn mkdir(&self, d: &str) -> E<()> {
        with!(self, c, c.cmd(&format!("MKD {d}")).await?.ok().map(|_| ()))
    }
    async fn rename(&self, a: &str, b: &str) -> Result<(), Stuck> {
        self.moved(a, b).await.map_err(|e| e.0)
    }
    /// Some servers do it when renaming, others refuse.
    async fn replace(&self, a: &str, b: &str) -> Result<bool, Stuck> {
        match self.rename(a, b).await {
            Err(Stuck::Refused { .. }) => Ok(false),
            r => r.map(|()| true),
        }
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
    async fn aside(&self, tmp: &str, old: Option<&Entry>, private: bool) -> E<bool> {
        if old.is_some_and(|o| o.link || o.mode != 0 && o.mode & 0o222 == 0) {
            return Ok(false);
        }
        // Without anything to compare or to protect the file appears together with its content: some servers let nobody
        // write twice in the same one.
        if old.is_none() && !private {
            return Ok(true);
        }
        if !self.touch(tmp).await? {
            return Ok(false);
        }
        // Another user's file would change its owner.
        let keeps = match old.filter(|o| !o.owner.is_empty()) {
            Some(o) => self.stat(tmp).await?.is_some_and(|n| n.owner == o.owner),
            None => true,
        };
        if keeps && private && self.writes_again(tmp).await? {
            self.dress(tmp, &Look { mode: Some(0o600), ..Look::default() }).await?;
            return Ok(true);
        }
        self.remove(tmp, false).await?;
        Ok(keeps)
    }
    /// Many servers don't know the command: then the permissions stay those the server gives.
    async fn dress(&self, f: &str, look: &Look) -> E<()> {
        let Some(m) = look.mode else { return Ok(()) };
        with!(self, c, c.cmd(&format!("SITE CHMOD {m:o} {f}")).await).map(|_| ())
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
                e.link = v.contains("link");
                e.special = !(e.dir || e.link || v == "file")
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
        special: b"bcps".contains(&bits[0]),
        ..Entry::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        clash::Want,
        fake::{Dir, Yes, key, litter, looked, opened},
        files::write_text,
        pending::{Books, Pending, Place, Step},
        relocate::relocate,
        transfer::{Item, Job, Outcome, copy as copy_files, delete, upload},
    };
    use std::collections::BTreeMap;
    use tokio_util::sync::CancellationToken;

    /// The ways of a server, each of them seen on a real one.
    #[derive(Clone, Default)]
    struct Ways {
        /// proftpd, unless it is told otherwise: nobody writes twice in the same file.
        once: bool,
        /// pure-ftpd with AutoRename: the second file gets another name, and the server says that all is well.
        numbered: bool,
        /// A box for deliveries: files and folders can be made, and nothing else.
        drop_box: bool,
        /// pure-ftpd: a list ends here, and says so in words.
        at_most: Option<usize>,
        /// A disk that hangs: the first content is written only after the client has given up.
        hangs: bool,
        /// An old one, with its names in Latin-1.
        latin: bool,
        /// A disk that hangs while this file is opened: it is emptied only after twice the patience of the client.
        slow: &'static str,
        /// So many removals are refused, for example because a virus scanner is looking at what is new.
        keeps: Arc<AtomicUsize>,
        /// Only this folder is a box for deliveries.
        box_in: &'static str,
        /// It doesn't know how to rename. Or it does, but not in place of another file.
        no_moves: bool,
        polite: bool,
        /// It renames and never says so.
        silent: bool,
        /// With "ls -l" this one doesn't show.
        hidden: &'static str,
        /// vsftpd: no exact lists, and no exact answer about a single name.
        vague: bool,
        /// Its disk makes no difference between "Uno" and "uno".
        folds: bool,
        /// It says yes to this one, whatever it is asked for.
        yes_to: &'static str,
    }
    /// The name as it is there, if capitals make no difference.
    fn called(files: &BTreeMap<String, String>, path: &str) -> String {
        let mut at = String::new();
        for p in path.split('/').filter(|p| !p.is_empty()) {
            let next = format!("{at}/{p}");
            let mut all = files.keys().map(|k| k.trim_end_matches('/'));
            at = all.find(|k| k.to_lowercase() == next.to_lowercase()).unwrap_or(&next).into()
        }
        if at.is_empty() { "/".into() } else { at }
    }
    /// A small FTP server in memory. A folder is a path with a slash at the end, a link one with its target.
    struct Server {
        port: u16,
        files: Arc<Mutex<BTreeMap<String, String>>>,
        seen: Arc<Mutex<Vec<String>>>,
    }
    fn there(l: &[&str]) -> BTreeMap<String, String> {
        l.iter().map(|t| t.split_once('=').unwrap_or((t, ""))).map(|(p, t)| (p.into(), t.into())).collect()
    }
    impl Server {
        async fn new(l: &[&str], ways: Ways) -> Self {
            let files = Arc::new(Mutex::new(there(l)));
            let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let me = Self { port: socket.local_addr().unwrap().port(), files, seen: Arc::default() };
            let (files, seen) = (me.files.clone(), me.seen.clone());
            tokio::spawn(async move {
                while let Ok((c, _)) = socket.accept().await {
                    tokio::spawn(serve(c, files.clone(), seen.clone(), ways.clone()));
                }
            });
            me
        }
        fn open(&self) -> Arc<Ftp> {
            Arc::new(Ftp {
                host: "127.0.0.1".into(),
                port: self.port,
                user: "u".into(),
                password: "p".into(),
                implicit: false,
                tls: None,
                v13: false,
                print: String::new(),
                place: "qui".into(),
                way: Way::straight(),
                idle: Mutex::default(),
                latin: Arc::default(),
                moves: Mutex::default(),
                again: OnceLock::new(),
                owed: Arc::default(),
                exact: false.into(),
                honest: Default::default(),
                windows: OnceLock::new(),
            })
        }
        fn files(&self) -> BTreeMap<String, String> {
            self.files.lock().unwrap().clone()
        }
        /// Waits until it has been asked for something `n` times.
        async fn asked(&self, what: &str, n: usize) {
            while self.seen.lock().unwrap().iter().filter(|c| c.starts_with(what)).count() < n {
                tokio::time::sleep(Duration::from_millis(1)).await
            }
        }
    }
    async fn serve(
        c: tokio::net::TcpStream,
        files: Arc<Mutex<BTreeMap<String, String>>>,
        seen: Arc<Mutex<Vec<String>>>,
        ways: Ways,
    ) -> Option<()> {
        let (r, mut w) = c.into_split();
        let mut r = BufReader::new(r);
        w.write_all(b"220 ciao\r\n").await.ok()?;
        let (mut data, mut from, mut at) = (None, String::new(), String::from("/"));
        let lock = || files.lock().unwrap();
        let bytes = |t: &str| if ways.latin { t.chars().map(|c| c as u8).collect() } else { t.as_bytes().to_vec() };
        loop {
            let mut b = vec![];
            if r.read_until(b'\n', &mut b).await.ok()? == 0 {
                return None;
            }
            let line = match String::from_utf8(b) {
                Ok(t) if !ways.latin => t,
                Ok(t) if t.is_ascii() => t,
                // Whoever sends UTF-8 to this one means another name.
                Ok(t) => t.bytes().map(|b| b as char).collect(),
                Err(e) => e.as_bytes().iter().map(|&b| b as char).collect(),
            };
            let line = line.trim_end();
            seen.lock().unwrap().push(line.into());
            let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
            let arg = arg.trim_start_matches("CHMOD ").to_string();
            let arg = if ways.folds && arg.starts_with('/') { called(&lock(), &arg) } else { arg };
            let is = |p: &str| {
                let l = lock();
                let to = l.get(p).and_then(|t| t.strip_prefix('>')).unwrap_or(p).to_string();
                let dir = p == "/" || l.contains_key(&format!("{to}/"));
                (dir, l.get(&to).cloned())
            };
            let no = "550 no".to_string();
            let done = |ok: bool| if ok { "250 ok".into() } else { "550 no".to_string() };
            let answer = match cmd {
                "USER" => "331 e?".into(),
                "FEAT" if ways.vague => "211 fine".into(),
                "CWD" if ways.yes_to == "CWD" => {
                    at = arg.clone();
                    "250 ok".into()
                }
                "SIZE" if ways.yes_to == "SIZE" && is(&arg).1.is_none() => "213 0".into(),
                "FEAT" => "211-\r\n MLST type*;size*;\r\n211 fine".into(),
                "PWD" => "257 \"/\"".into(),
                "CWD" => {
                    at = arg.clone();
                    done(is(&arg).0)
                }
                "EPSV" => {
                    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.ok()?;
                    let port = l.local_addr().ok()?.port();
                    data = Some(l);
                    format!("229 (|||{port}|)")
                }
                "MLSD" | "LIST" => {
                    let dir = if cmd == "MLSD" { arg } else { at.clone() };
                    if !is(&dir).0 {
                        w.write_all(b"550 no\r\n").await.ok()?;
                        continue;
                    }
                    let l: Vec<String> = lock()
                        .iter()
                        .filter(|(p, _)| *p != "/" && (up(p) == dir.trim_end_matches('/') || up(p) == dir))
                        .filter(|(p, _)| cmd == "MLSD" || **p != ways.hidden)
                        .map(|(p, t)| {
                            let (n, dir) = (base(p), p.ends_with('/'));
                            match (cmd, t.strip_prefix('>')) {
                                // It says what the link leads to.
                                ("MLSD", to) => {
                                    let size = to.map_or(t.len(), |_| 5);
                                    format!("type={};size={size};UNIX.mode=0644; {n}", if dir { "dir" } else { "file" })
                                }
                                (_, Some(to)) => format!("lrwxrwxrwx 1 u g 5 Mar  5 08:30 {n} -> {to}"),
                                _ => {
                                    let kind = if dir { "drwxr-xr-x" } else { "-rw-r--r--" };
                                    format!("{kind} 1 u g {} Mar  5 08:30 {n}", t.len())
                                }
                            }
                        })
                        .collect();
                    w.write_all(b"150 ecco\r\n").await.ok()?;
                    let (mut d, _) = data.take()?.accept().await.ok()?;
                    let max = ways.at_most.unwrap_or(usize::MAX);
                    for l in l.iter().take(max) {
                        d.write_all(&bytes(&format!("{l}\r\n"))).await.ok()?
                    }
                    if l.len() > max { format!("226 Output truncated to {max} matches") } else { "226 fatto".into() }
                }
                "MLST" => match is(&arg) {
                    (true, _) => format!("250-\r\n type=dir; {arg}\r\n250 fine"),
                    (_, Some(t)) => format!("250-\r\n type=file;size={};UNIX.mode=0644; {arg}\r\n250 fine", t.len()),
                    _ => no,
                },
                "SIZE" => is(&arg).1.map_or(no, |t| format!("213 {}", t.len())),
                "STOR" => {
                    let there = is(&arg).1.is_some();
                    let name = if there && ways.numbered { format!("{arg}.1") } else { arg.clone() };
                    if ways.once && there || base(&arg).len() > 255 || !is(up(&arg)).0 {
                        no
                    } else {
                        if ways.slow == arg {
                            tokio::time::sleep(PATIENCE * 2).await;
                            lock().insert(arg.clone(), String::new());
                        }
                        w.write_all(b"150 dai\r\n").await.ok()?;
                        let (mut d, _) = data.take()?.accept().await.ok()?;
                        let mut b = vec![];
                        d.read_to_end(&mut b).await.ok()?;
                        if ways.hangs {
                            // Longer than the client waits. Another connection has its own process.
                            tokio::time::sleep(PATIENCE * 2).await
                        }
                        lock().insert(name, String::from_utf8(b).unwrap());
                        "226 fatto".into()
                    }
                }
                "RETR" => {
                    let Some(t) = is(&arg).1 else {
                        w.write_all(b"550 no such file\r\n").await.ok()?;
                        continue;
                    };
                    w.write_all(b"150 ecco\r\n").await.ok()?;
                    let (mut d, _) = data.take()?.accept().await.ok()?;
                    d.write_all(t.as_bytes()).await.ok()?;
                    "226 fatto".into()
                }
                "MKD" => done(is(up(&arg)).0 && !is(&arg).0 && lock().insert(arg + "/", String::new()).is_none()),
                "RMD" => {
                    let empty = lock().keys().filter(|p| p.starts_with(&format!("{arg}/"))).count() == 1;
                    done(empty && !ways.drop_box && lock().remove(&(arg + "/")).is_some())
                }
                "DELE" | "RNFR" if up(&arg) == ways.box_in => no,
                "DELE" if ways.keeps.load(SeqCst) > 0 => {
                    ways.keeps.fetch_sub(1, SeqCst);
                    no
                }
                "DELE" => done(!ways.drop_box && lock().remove(&arg).is_some()),
                "RNFR" if ways.no_moves => "502 what?".into(),
                "RNFR" => {
                    from = arg.clone();
                    if ways.drop_box || !lock().contains_key(&arg) { no } else { "350 e poi?".into() }
                }
                "RNTO" if ways.polite && is(&arg).1.is_some() => no,
                "RNTO" => {
                    let old = lock().remove(&from);
                    if ways.silent {
                        lock().insert(arg, old?);
                        return std::future::pending().await;
                    }
                    done(old.is_some_and(|t| base(&arg).len() <= 255 && lock().insert(arg, t).is_none_or(|_| true)))
                }
                _ => "200 ok".into(),
            };
            w.write_all(format!("{answer}\r\n").as_bytes()).await.ok()?;
        }
    }
    struct Desk {
        pc: Dir,
        data: Dir,
        yes: Yes,
    }
    impl Desk {
        fn new(files: &[(&str, &str)]) -> Self {
            let d = Self { pc: Dir::new(), data: Dir::new(), yes: Yes::default() };
            for (n, t) in files {
                std::fs::create_dir_all(d.pc.0.join(n).parent().unwrap()).unwrap();
                std::fs::write(d.pc.0.join(n), t).unwrap()
            }
            d
        }
        async fn run<T>(&self, work: impl AsyncFnOnce(&Job<'_>, &Books<'_>) -> T) -> T {
            let pending = Pending::new(&self.data.0);
            let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
            work(&Job { front: &self.yes, stop: Default::default() }, &books).await
        }
        /// Plancia ends as soon as the server has been asked for something `n` times.
        async fn killed(&self, s: &Server, ask: &str, n: usize, work: impl AsyncFnOnce(&Job<'_>, &Books<'_>)) {
            tokio::select! { () = self.run(work) => panic!("troppo presto"), () = s.asked(ask, n) => {} }
        }
        /// The next start, and only one look. Returns what the user is told.
        async fn looked(&self, s: &Server) -> String {
            looked(&Pending::new(&self.data.0), &*s.open()).await
        }
        async fn opened(&self, s: &Server) -> String {
            opened(&Pending::new(&self.data.0), &*s.open()).await
        }
        async fn upload(&self, r: &Arc<Ftp>, name: &str, dir: &str) -> E<Option<Outcome>> {
            self.run(async |job, books| upload(job, books, &**r, vec![self.pc.0.join(name)], dir).await).await
        }
        fn noted(&self) -> bool {
            self.data.0.join("in-corso.json").exists()
        }
    }
    /// The first file of a session tells whether files can be renamed there. Its name may be as long as names can be, and
    /// that must not turn off the protection of all the others.
    #[tokio::test]
    async fn a_long_name_first() {
        let long = "l".repeat(240);
        let d = Desk::new(&[(&long, "lungo"), ("conf", "nuovo")]);
        for ways in
            [Ways::default(), Ways { once: true, ..Ways::default() }, Ways { numbered: true, ..Ways::default() }]
        {
            let s = Server::new(&["/", "/conf=vecchio"], ways).await;
            let r = s.open();
            for n in [&*long, "conf"] {
                assert_eq!(d.upload(&r, n, "/").await.unwrap().unwrap().done, 1)
            }
            // A copy on the server itself has to protect its temporary file, and for that writes in it twice.
            let same: Arc<dyn Remote> = r.clone();
            let l = [Item { path: "/conf".into(), dir: false }];
            let o = d.run(async |job, books| copy_files(job, books, &same, &l, &same, "/").await).await;
            assert_eq!(o.unwrap().unwrap().names, ["conf (2)"]);
            assert_eq!(r.moves.lock().unwrap().get("/"), Some(&true));
            for n in [&*long, "conf"] {
                assert!(!s.seen.lock().unwrap().contains(&format!("STOR /{n}")), "direttamente al suo posto: {n}")
            }
            assert_eq!(s.files(), there(&["/", "/conf=nuovo", &format!("/{long}=lungo"), "/conf (2)=nuovo"]));
            assert!(!d.noted())
        }
    }
    /// Without MLST a name is looked for in the list, and there "uno" isn't "Uno". The disk makes no difference, and the
    /// server replaces without a word: the user must be asked before, or the file stays.
    #[tokio::test]
    async fn an_old_server_without_capitals() {
        let start = ["/", "/c/", "/c/foto/", "/c/Uno=vecchio", "/a/", "/a/uno=nuovo"];
        let d = Desk::new(&[("uno", "nuovo"), ("Foto/b", "bbbb")]);
        // A folder comes first, and of that the server says no size. Where CWD means nothing the file is asked for too.
        for (l, yes_to) in [(&["uno"][..], ""), (&["Foto"], ""), (&["Foto", "uno"], ""), (&["Foto", "uno"], "CWD")] {
            let s = Server::new(&start, Ways { vague: true, folds: true, yes_to, ..Ways::default() }).await;
            let (r, yes) = (s.open(), d.yes.0.lock().unwrap().len());
            let paths = l.iter().map(|n| d.pc.0.join(n)).collect();
            let o = d.run(async |job, books| upload(job, books, &*r, paths, "/c").await).await.unwrap().unwrap();
            assert_eq!((o.done, o.skipped.len()), (l.len(), 0), "{o:?}");
            let file = l.contains(&"uno");
            assert!(d.yes.0.lock().unwrap()[yes..].concat().contains("Uno") == file, "nessuno ha chiesto");
            let (f, new) = (s.files(), if file { "nuovo" } else { "vecchio" });
            assert_eq!((f.get("/c/Uno"), f.get("/c/uno")), (Some(&new.to_string()), None), "{f:?}");
            assert_eq!((f.contains_key("/c/foto/b"), d.noted()), (l.contains(&"Foto"), false), "{l:?} {f:?}")
        }
        // Whoever hasn't asked doesn't replace anything: a name inside Plancia, and a move.
        let s = Server::new(&start, Ways { vague: true, folds: true, ..Ways::default() }).await;
        let (r, was): (Arc<dyn Remote>, _) = (s.open(), s.files());
        assert_eq!(crate::files::rename(&*r, "/a/uno", "/c/uno").await, Err(exists()));
        let l = [Item { path: "/a/uno".into(), dir: false }];
        let o = d.run(async |job, books| relocate(job, books, &r, &l, "/c", false, &mut vec![]).await).await;
        assert_eq!((o.unwrap().unwrap().skipped.len(), s.files()), (1, was));
        // Another way of writing the same name is no other file.
        crate::files::rename(&*r, "/c/Uno", "/c/UNO").await.unwrap();
        assert!(s.files().len() == start.len())
    }
    /// Some say yes to every name (minio, and small ones in a light bulb). Then that means nothing: "uno" isn't "Uno", and
    /// what is new can be written.
    #[tokio::test]
    async fn a_server_that_always_says_yes() {
        for yes_to in ["SIZE", "CWD"] {
            for no_moves in [false, true] {
                let ways = Ways { vague: true, yes_to, no_moves, ..Ways::default() };
                let s = Server::new(&["/", "/c/", "/c/Uno=resta"], ways).await;
                let (r, d) = (s.open(), Desk::new(&[("uno", "nuovo"), ("due", "2")]));
                for n in ["uno", "due"] {
                    assert_eq!(d.upload(&r, n, "/c").await.unwrap().unwrap().done, 1, "{yes_to} {n}")
                }
                assert!(d.yes.0.lock().unwrap().is_empty() && !d.noted());
                assert_eq!(s.files(), there(&["/", "/c/", "/c/Uno=resta", "/c/uno=nuovo", "/c/due=2"]), "{yes_to}")
            }
        }
    }
    /// A move asks for one list per file, as before: in a large folder each of them is long.
    #[tokio::test]
    async fn no_list_too_many() {
        let mut lists = vec![];
        for n in [1, 3] {
            let ways = Ways { vague: true, ..Ways::default() };
            let s = Server::new(&["/", "/a/", "/c/", "/a/1=1", "/a/2=2", "/a/3=3"], ways).await;
            let (r, d): (Arc<dyn Remote>, _) = (s.open(), Desk::new(&[]));
            let l: Vec<_> = (1..=n).map(|i| Item { path: format!("/a/{i}"), dir: false }).collect();
            let o = d.run(async |job, books| relocate(job, books, &r, &l, "/c", false, &mut vec![]).await).await;
            assert_eq!(o.unwrap().unwrap().done, n);
            lists.push(s.seen.lock().unwrap().iter().filter(|c| c.starts_with("LIST")).count())
        }
        // One per file, to see whether its new name is free.
        assert_eq!(lists[1] - lists[0], 2, "{lists:?}")
    }
    /// A box for deliveries: what can't be renamed or removed isn't prepared under another name.
    #[tokio::test]
    async fn a_server_that_only_takes_new_files() {
        let d = Desk::new(&[("uno", "1111"), ("foto/estate/b", "bbbb")]);
        let s = Server::new(&["/"], Ways { drop_box: true, ..Ways::default() }).await;
        let r = s.open();
        for n in ["foto", "uno"] {
            assert_eq!(d.upload(&r, n, "/").await.unwrap().unwrap().done, 1)
        }
        let mut now = s.files();
        // The attempt itself can't be removed, and it stays written down. But it is only one, and it is empty.
        let left: Vec<_> = now.extract_if(.., |p, t| litter(p) && t.is_empty()).collect();
        assert_eq!((left.len(), d.noted()), (1, true));
        assert_eq!(now, there(&["/", "/uno=1111", "/foto/", "/foto/estate/", "/foto/estate/b=bbbb"]))
    }
    /// MLSD and MLST describe what a link leads to and don't say that it is one.
    #[tokio::test]
    async fn links_are_seen() {
        let s = Server::new(&["/", "/a/", "/b/", "/a/x=>/b/x", "/b/x=unico", "/b/l=>/b/x"], Ways::default()).await;
        let r = s.open();
        let was = s.files();
        let d = Desk::new(&[("l", "nuovo")]);
        // A link in place of the file it leads to: the only content would be gone.
        let l = [Item { path: "/a/x".into(), dir: false }];
        let same: Arc<dyn Remote> = r.clone();
        let o = d.run(async |job, books| relocate(job, books, &same, &l, "/b", false, &mut vec![]).await).await;
        assert_eq!((o.unwrap().unwrap().skipped.len(), s.files() == was), (1, true));
        // Nor does something new take the place of a link, or empty the file it leads to.
        let o = d.upload(&r, "l", "/b").await.unwrap().unwrap();
        assert!(o.done == 0 && o.skipped[0].1.contains("collegamento"), "{o:?}");
        assert!(s.files() == was && !d.noted())
    }
    /// In place of a file only a copy goes: a move could end in the moment in which neither of the two has its name.
    #[tokio::test]
    async fn nothing_is_moved_in_place_of_a_file() {
        let s = Server::new(&["/", "/a/", "/b/", "/a/x=nuovo", "/b/x=vecchio", "/a/y=y"], Ways::default()).await;
        let r: Arc<dyn Remote> = s.open();
        let d = Desk::new(&[]);
        let l = ["/a/x", "/a/y"].map(|p| Item { path: p.into(), dir: false });
        let o = d.run(async |job, books| relocate(job, books, &r, &l, "/b", false, &mut vec![]).await).await;
        let o = o.unwrap().unwrap();
        assert!(o.done == 1 && o.left == 1 && o.skipped.is_empty(), "{o:?}");
        assert_eq!(s.files(), there(&["/", "/a/", "/b/", "/a/x=nuovo", "/b/x=vecchio", "/b/y=y"]));
        // But both can stay.
        let d = Desk { yes: Yes(Default::default(), Some(|_| Want::Both)), ..d };
        let o = d.run(async |job, books| relocate(job, books, &r, &l[..1], "/b", false, &mut vec![]).await).await;
        assert_eq!(o.unwrap().unwrap().names, ["x (2)"]);
        assert_eq!(s.files(), there(&["/", "/a/", "/b/", "/b/x (2)=nuovo", "/b/x=vecchio", "/b/y=y"]));
        assert!(!d.noted())
    }
    #[tokio::test]
    async fn a_list_that_stops_early() {
        let ways = Ways { at_most: Some(2), ..Ways::default() };
        let s = Server::new(&["/", "/a/", "/a/1=1", "/a/2=2", "/a/3=3", "/b/", "/b/4=4"], ways).await;
        let r = s.open();
        assert_eq!(r.list("/a").await.unwrap().len(), 2);
        let d = Desk::new(&[]);
        let l = [Item { path: "/a".into(), dir: true }];
        let o = d.run(async |job, _| delete(job, &*r, &l).await).await.unwrap().unwrap();
        assert!(o.done == 0 && o.skipped[0].1.contains("non elenca tutto") && s.files().len() == 7, "{o:?}");
        // What was chosen in such a folder can be found one by one, unless the server doesn't say whether it is a link.
        let l = ["/a/1", "/a/3"].map(|p| Item { path: p.into(), dir: false });
        let o = d.run(async |job, _| delete(job, &*r, &l).await).await.unwrap().unwrap();
        assert!(o.done == 1 && o.skipped[0].0 == "/a/3" && s.files().len() == 6, "{o:?}");
        // After a list the server isn't left in a folder that may be gone by then.
        assert_eq!(r.descend("/b").await.unwrap().len(), 1);
        let last = s.seen.lock().unwrap().iter().rfind(|c| c.starts_with("CWD")).cloned();
        assert_eq!(last.as_deref(), Some("CWD /"))
    }
    /// The answer to an upload takes longer than the client waits, and the content arrives afterwards: in between nothing
    /// is there, and yet the entry has to stay.
    #[tokio::test]
    async fn an_answer_that_comes_too_late() {
        let d = Desk::new(&[("uno", "nuovo")]);
        let s = Server::new(&["/", "/uno=vecchio"], Ways { hangs: true, ..Ways::default() }).await;
        assert_eq!(d.upload(&s.open(), "uno", "/").await.unwrap().unwrap().done, 0);
        assert!(d.noted() && s.files() == there(&["/", "/uno=vecchio"]));
        tokio::time::sleep(PATIENCE * 2).await;
        assert!(s.files().keys().any(|p| litter(p)));
        d.opened(&s).await;
        assert_eq!((s.files(), d.noted()), (there(&["/", "/uno=vecchio"]), false))
    }
    /// The same, and Plancia ends meanwhile. Opened again it finds nothing, and the content appears afterwards.
    #[tokio::test]
    async fn an_upload_that_hangs_when_plancia_ends() {
        let d = Desk::new(&[("uno", "nuovo")]);
        let s = Server::new(&["/", "/uno=vecchio"], Ways { hangs: true, ..Ways::default() }).await;
        let r = s.open();
        r.moves.lock().unwrap().insert("/".into(), true);
        d.killed(&s, "STOR", 1, async |job, books| drop(upload(job, books, &*r, vec![d.pc.0.join("uno")], "/").await))
            .await;
        assert!(d.looked(&s).await.contains("si era interrotta") && s.files() == there(&["/", "/uno=vecchio"]));
        tokio::time::sleep(PATIENCE * 3).await;
        assert!(s.files().keys().any(|p| litter(p)) && d.noted());
        assert_eq!(d.opened(&s).await, "", "lo sa già");
        assert_eq!((s.files(), d.noted()), (there(&["/", "/uno=vecchio"]), false))
    }
    /// The server hangs while it opens the file of the editor, and empties it when nobody expects that any more: nobody
    /// waits for an answer, or Plancia has ended. The earlier text must still be somewhere, and the user must know where.
    #[tokio::test]
    async fn a_save_that_hangs() {
        for (ends, keep) in [(true, true), (true, false), (false, false)] {
            let d = Desk::new(&[]);
            let s = Server::new(&["/", "/conf=prima"], Ways { slow: "/conf", ..Ways::default() }).await;
            let r = s.open();
            let mut told = String::new();
            if ends {
                let save =
                    async |_: &Job<'_>, books: &Books<'_>| drop(write_text(&*r, books, "/conf", "x", 0, keep).await);
                d.killed(&s, "STOR", 2, save).await;
                assert_eq!(d.looked(&s).await, "", "è ancora com'era")
            } else {
                told = d.run(async |_, books| write_text(&*r, books, "/conf", "x", 0, keep).await).await.unwrap_err();
                // At once, and not only at the next opening.
                let copy = s.files().into_keys().find(|p| p.contains(".bak-")).expect("senza copia");
                assert!(told.contains(&copy), "{told}")
            }
            assert!(d.noted() && s.files()["/conf"] == "prima");
            tokio::time::sleep(PATIENCE * 3).await;
            assert_eq!(s.files()["/conf"], "");
            told += &d.opened(&s).await;
            let now = s.files();
            let copy = now.iter().find(|f| f.1 == "prima").expect("perso");
            assert!(told.contains(copy.0) && now.len() == 3 && !d.noted(), "{told}")
        }
    }
    /// What one may do is found out for each folder, and a single refusal proves nothing. Otherwise the files that are
    /// there would be written in their place, and an interruption would leave half of them.
    #[tokio::test]
    async fn folders_with_their_own_rules() {
        let files = [("conf", "nuovo"), ("altro", "nuovo")];
        let all = ["/", "/conf=vecchio", "/altro=vecchio", "/posta/"];
        let once = Ways { keeps: Arc::new(1.into()), ..Ways::default() };
        let boxed = Ways { box_in: "/posta", ..Ways::default() };
        for (ways, l, empty) in [
            (once, [("conf", "/"), ("altro", "/")], 0),
            (boxed.clone(), [("conf", "/"), ("altro", "/posta")], 1),
            (boxed, [("altro", "/posta"), ("conf", "/")], 1),
        ] {
            let (d, s) = (Desk::new(&files), Server::new(&all, ways).await);
            let r = s.open();
            for (n, dir) in l {
                let o = d.upload(&r, n, dir).await.unwrap().unwrap();
                assert!(o.done == 1 && s.files()[&join(dir, n)] == "nuovo", "{o:?}")
            }
            assert!(!s.seen.lock().unwrap().iter().any(|c| c == "STOR /conf" || c == "STOR /altro"));
            // The attempt in the box can't be removed.
            let left: Vec<_> = s.files().into_iter().filter(|f| litter(&f.0)).map(|f| f.1).collect();
            assert_eq!((left, d.noted()), (vec![String::new(); empty], empty > 0))
        }
    }
    /// Where nothing can be renamed, or nothing removed, files are written in their place, and it is tried only once.
    #[tokio::test]
    async fn one_attempt_is_enough() {
        let never = Arc::new(usize::MAX.into());
        for (ways, left, asked) in [
            (Ways { no_moves: true, ..Ways::default() }, 0, 1),
            // The earlier files would stay, moved aside, for ever. This one renames the attempt, and back.
            (Ways { keeps: never, polite: true, ..Ways::default() }, 1, 2),
        ] {
            let d = Desk::new(&[("conf", "nuovo"), ("altro", "nuovo")]);
            let s = Server::new(&["/", "/conf=vecchio", "/altro=vecchio"], ways).await;
            let r = s.open();
            for n in ["conf", "altro"] {
                assert_eq!(d.upload(&r, n, "/").await.unwrap().unwrap().done, 1)
            }
            let mut now = s.files();
            assert_eq!(now.extract_if(.., |p, _| litter(p)).count(), left);
            assert_eq!(now, there(&["/", "/conf=nuovo", "/altro=nuovo"]));
            let tried =
                s.seen.lock().unwrap().iter().filter(|c| c.contains(".parziale") && c.starts_with("RNFR")).count();
            assert_eq!(tried, asked)
        }
    }
    /// It has renamed the file, and its answer never comes: that isn't a no.
    #[tokio::test]
    async fn a_move_without_an_answer() {
        let s = Server::new(&["/", "/a/", "/b/", "/a/x=x"], Ways { silent: true, ..Ways::default() }).await;
        let (r, d): (Arc<dyn Remote>, _) = (s.open(), Desk::new(&[]));
        let l = [Item { path: "/a/x".into(), dir: false }];
        let o = d.run(async |job, books| relocate(job, books, &r, &l, "/b", false, &mut vec![]).await).await;
        assert!(o.as_ref().is_err_and(|e| e.contains("Non so se il server l'ha fatto")), "{o:?}");
        assert!(s.files().contains_key("/b/x"))
    }
    /// What is temporary lies behind the end of the list.
    #[tokio::test]
    async fn left_overs_in_a_folder_that_is_too_full() {
        let all = ["/", "/a/", "/a/1=1", "/a/2=2", "/a/3=3"];
        let (d, full) = (Desk::new(&[("zeta", &"z".repeat(20_000_000))]), Ways { at_most: Some(2), ..Ways::default() });
        let s = Server::new(&all, full).await;
        let (r, stop, l) = (s.open(), CancellationToken::new(), vec![d.pc.0.join("zeta")]);
        let job = Job { front: &d.yes, stop: stop.clone() };
        // The first one is the attempt, the second one the content.
        let press = async {
            s.asked("STOR", 2).await;
            stop.cancel()
        };
        let (o, ()) = tokio::join!(d.run(async |_, books| upload(&job, books, &*r, l.clone(), "/a").await), press);
        assert!(o == Ok(None) && s.files() == there(&all) && !d.noted(), "{o:?} {:?}", s.files().keys());
        d.killed(&s, "STOR", 3, async |job, books| drop(upload(job, books, &*r, l.clone(), "/a").await)).await;
        while s.files() == there(&all) {
            tokio::time::sleep(Duration::from_millis(1)).await
        }
        // That something may be left is all that can be known.
        let told = d.looked(&s).await;
        let left = s.files().into_keys().find(|p| litter(p)).unwrap();
        let end = left.trim_start_matches("/a/zeta");
        assert!(told.contains("non la elenca tutta") && told.contains(end) && d.noted(), "{told}");
        assert!(d.opened(&s).await.is_empty() && d.noted(), "lo sa già");
        let emptier = Server::new(&[], Ways::default()).await;
        *emptier.files.lock().unwrap() = s.files();
        d.opened(&emptier).await;
        assert!(emptier.files() == there(&all) && !d.noted())
    }
    /// For another reason than its end the two lists of a server don't agree: for the clean-up one of them is enough.
    #[tokio::test]
    async fn lists_that_do_not_agree() {
        let s = Server::new(&["/", "/a/", "/a/strana/"], Ways { hidden: "/a/strana/", ..Ways::default() }).await;
        let (r, d) = (s.open(), Desk::new(&[]));
        assert_eq!(r.server(), "qui");
        assert!(r.descend("/a").await.is_err(), "la prova non dice niente");
        let place = Place { folders: vec!["/a".into()], ..Place::default() };
        let id = d.run(async |_, books| books.open(&*r, Step::Copy, place).await.unwrap().id().to_string()).await;
        s.files.lock().unwrap().insert(format!("/a/x.{id}.parziale"), "mezzo".into());
        d.opened(&s).await;
        assert_eq!((s.files(), d.noted()), (there(&["/", "/a/", "/a/strana/"]), false))
    }
    /// The server takes the connection and says nothing any more. Many entries must not wait for it one after the other.
    #[tokio::test]
    async fn a_silent_server_and_many_entries() {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (port, calls) = (socket.local_addr().unwrap().port(), Arc::new(AtomicUsize::new(0)));
        let n = calls.clone();
        tokio::spawn(async move {
            let mut l = vec![];
            while let Ok(c) = socket.accept().await {
                n.fetch_add(1, SeqCst);
                l.push(c)
            }
        });
        let (s, d) = (Server { port, files: Arc::default(), seen: Arc::default() }, Desk::new(&[]));
        let r = s.open();
        d.run(async |_, books| {
            for _ in 0..5 {
                let place = Place { folders: vec!["/a".into()], ..Place::default() };
                drop(books.open(&*r, Step::Copy, place).await.unwrap())
            }
        })
        .await;
        d.looked(&s).await;
        // The two lists of the first entry, and twice the question whether anybody is there.
        assert_eq!((calls.load(SeqCst), d.noted()), (4, true))
    }
    /// The clean-up runs on a new connection, which hasn't seen yet that the names there are in Latin-1.
    #[tokio::test]
    async fn an_old_server_after_a_restart() {
        let s = Server::new(&["/", "/Müller/"], Ways { latin: true, ..Ways::default() }).await;
        let (r, d) = (s.open(), Desk::new(&[]));
        assert_eq!(r.list("/").await.unwrap()[0].name, "Müller");
        let id = d
            .run(async |_, books| {
                let place = Place { folders: vec!["/Müller".into()], ..Place::default() };
                books.open(&*r, Step::Copy, place).await.unwrap().id().to_string()
            })
            .await;
        s.files.lock().unwrap().insert(format!("/Müller/x.{id}.parziale"), "mezzo".into());
        opened(&Pending::new(&d.data.0), &*s.open()).await;
        assert_eq!((s.files(), d.noted()), (there(&["/", "/Müller/"]), false))
    }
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
        let null = listing("crw-rw-rw- 1 0 0 1, 3 Jan 1 2020 null", now).unwrap();
        assert_eq!((&*null.name, null.special, e.special), ("null", true, false));
        assert!(mlsx("type=OS.unix=chr-1/3; null").unwrap().special);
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
