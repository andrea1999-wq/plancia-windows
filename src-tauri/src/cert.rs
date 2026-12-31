//! OpenSSH certificates: the user's, next to a key, and those of the servers, signed by a CA.
use crate::{
    app::{App, heavy},
    commands::sessions::inside,
    ident,
    risk::hidden,
    ssh::{load_key, s},
    tr, trace, vault,
};
use russh::keys::{Algorithm, Certificate, HashAlg, PrivateKey, PublicKey, ssh_key::Fingerprint};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// `*` and `?` as in OpenSSH.
fn like(pattern: &str, name: &str) -> bool {
    let chars = |t: &str| t.to_lowercase().chars().collect::<Vec<_>>();
    let (p, n) = (chars(pattern), chars(name));
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if p.get(i) == Some(&'*') {
            star = Some((i, j));
            i += 1
        } else if p.get(i).is_some_and(|c| *c == '?' || *c == n[j]) {
            i += 1;
            j += 1
        } else if let Some((s, t)) = star {
            star = Some((s, t + 1));
            i = s + 1;
            j = t + 1
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}
/// Comma list: a server counts with its address or as "[server]:port". A "!" that matches excludes it, whatever the
/// others say.
fn covers(list: &str, host: &str, port: u64) -> bool {
    let host = bare(host);
    let hit = |p: &str| like(p, host) || like(p, &format!("[{host}]:{port}"));
    let mut l = list.split(',').map(str::trim);
    l.clone().any(hit) && !l.any(|p| p.strip_prefix('!').is_some_and(hit))
}
/// An IPv6 address can be written with or without brackets.
pub fn bare(host: &str) -> &str {
    host.trim_matches(['[', ']'])
}

/// The CAs that may answer for a server.
#[derive(Clone, Default)]
pub struct Cas {
    pub keys: Vec<Fingerprint>,
    /// Their names, for the questions.
    pub names: String,
    /// Why a CA that covers this address doesn't count here.
    pub unsure: Option<String>,
}
pub fn cas(app: &App, x: &Value) -> Cas {
    among(&app.store.items("hostca"), &app.store.items("session"), x)
}
fn among(cas: &[Value], sessions: &[Value], x: &Value) -> Cas {
    let mut found = Cas::default();
    for ca in cas {
        let Ok(key) = PublicKey::from_openssh(s(ca, "publicKey")) else { continue };
        let (name, group) = (s(ca, "name"), s(ca, "folder"));
        let counts = |y: &Value| group.is_empty() || inside(s(y, "folder"), group);
        if !counts(x) || !covers(s(ca, "hosts"), s(x, "host"), x["port"].as_u64().unwrap_or(22)) {
            continue;
        }
        if let Some(other) = ident::rival(sessions, x, counts) {
            found.unsure = Some(tr!(
                "La CA \"{0}\" qui non conta: lo stesso indirizzo è salvato anche in \"{1}\" e Plancia non sa quale dei due risponde. Se sono gruppi diversi, limita la CA a un gruppo.",
                name,
                other
            ));
            continue;
        }
        found.keys.push(key.fingerprint(HashAlg::Sha256));
        if !found.names.is_empty() {
            found.names += ", "
        }
        found.names += name
    }
    found
}

/// Is this the certificate of that server, signed by one of these CAs? Otherwise says why not. What it contains counts,
/// and is shown, only after the signature.
pub fn vouched(c: &Certificate, cas: &[Fingerprint], host: &str) -> Result<(), String> {
    if !cas.contains(&c.signature_key().fingerprint(HashAlg::Sha256)) {
        return Err(tr!("lo ha firmato un'altra CA"));
    }
    // At its own first second: so an expired one isn't mistaken for a forged one.
    if c.validate_at(c.valid_after(), cas).is_err() {
        return Err(tr!("la firma non è valida"));
    }
    if !c.cert_type().is_host()
        || !c.critical_options().is_empty()
        || c.signature().algorithm() == (Algorithm::Rsa { hash: None })
    {
        return Err(tr!("non rispetta le regole di OpenSSH"));
    }
    dates(c, host)?;
    if !c.valid_principals().iter().any(|p| like(p, bare(host))) {
        return Err(tr!("non è per questo indirizzo"));
    }
    Ok(())
}
/// Expired or not yet valid, in words.
pub fn dates(c: &Certificate, name: &str) -> Result<(), String> {
    let now = vault::now() as u64 / 1000;
    let day = |t: u64| {
        let t =
            i64::try_from(t).ok().and_then(|t| jiff::Timestamp::from_second(t).ok()).unwrap_or(jiff::Timestamp::MAX);
        jiff::ZonedDateTime::new(t, jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string()
    };
    if now < c.valid_after() {
        return Err(tr!(
            "Il certificato \"{0}\" vale solo dal {1}: controlla l'orologio di questo PC",
            name,
            day(c.valid_after())
        ));
    }
    if now >= c.valid_before() {
        return Err(tr!("Il certificato \"{0}\" è scaduto il {1}", name, day(c.valid_before())));
    }
    Ok(())
}
/// Why a server may have refused a certificate that hasn't expired.
pub fn refused(c: &Certificate, name: &str) -> String {
    let t = tr!("Il server non accetta il certificato \"{0}\", che vale per: {1}", name, names(c));
    if [c.public_key(), c.signature_key()].iter().any(|k| k.algorithm().as_str().contains("mldsa")) {
        return t + ". " + &tr!("Usa ML-DSA: i server meno recenti non lo conoscono");
    }
    t
}
/// Whom a certificate is valid for, short and clean: the names come from outside.
pub fn names(c: &Certificate) -> String {
    let good = |n: &&String| !n.is_empty() && !n.contains(char::is_whitespace) && !hidden(n);
    let l: Vec<&str> = c.valid_principals().iter().filter(good).take(5).map(String::as_str).collect();
    match brief(&l.join(", "), 100) {
        t if t.is_empty() => "-".into(),
        t if c.valid_principals().len() > 5 => t + "…",
        t => t,
    }
}
pub fn brief(t: &str, max: usize) -> String {
    t.chars().filter(|c| !c.is_control() && !hidden(&c.to_string())).take(max).collect()
}

/// Reads a -cert.pub: a user certificate, and of this key if the key can be read.
fn read(text: &str, key: Option<&PrivateKey>) -> Result<Certificate, String> {
    let line = text.trim_start_matches('\u{feff}').trim_start().lines().next().unwrap_or("");
    let c = Certificate::from_openssh(line)
        .map_err(|_| tr!("Il file non è un certificato SSH: serve quello che finisce con -cert.pub"))?;
    if !c.cert_type().is_user() {
        return Err(tr!("Questo è il certificato di un server, non di un utente"));
    }
    if key.is_some_and(|k| k.public_key().key_data() != c.public_key()) {
        return Err(tr!(
            "Il certificato è di un'altra chiave. Se il tuo programma crea ogni volta una chiave nuova, usa l'agente SSH."
        ));
    }
    Ok(c)
}
fn load(f: &Path) -> Option<String> {
    std::fs::metadata(f).ok().filter(|m| m.is_file() && m.len() <= 65536)?;
    std::fs::read_to_string(f).ok()
}
/// The certificate for a connection: this PC's file first, read again each time, then the copy in the vault.
pub async fn of_key(app: &App, k: &Value, key: &PrivateKey) -> Result<Option<Certificate>, String> {
    let mut texts = vec![];
    if let Some(f) = app.settings()["certFiles"][s(k, "id")].as_str().map(PathBuf::from) {
        let note = format!("{} non si legge: uso la copia nell'archivio", f.display());
        match heavy(move || load(&f)).await {
            Some(t) => texts.push(t),
            None => trace::note("certificato", &note),
        }
    }
    texts.extend(k["certificate"].as_str().map(String::from));
    first_good(&texts, s(k, "name"), key)
}
/// If none is good, the reason is that of the first: the file is newer than the copy.
fn first_good(texts: &[String], name: &str, key: &PrivateKey) -> Result<Option<Certificate>, String> {
    let mut why = None;
    for t in texts {
        match read(t, Some(key)).and_then(|c| dates(&c, name).map(|()| c)) {
            Ok(c) => return Ok(Some(c)),
            Err(e) => {
                why.get_or_insert(e);
            }
        }
    }
    why.map_or(Ok(None), Err)
}
/// Remembers a certificate file for a key: text in the vault, path only on this PC. The entry still has to be saved.
pub fn attach(app: &App, k: &mut Value, f: &Path) -> Result<(), String> {
    let key = load_key(s(k, "privateKey"), k["passphrase"].as_str()).ok();
    let c = read(&load(f).unwrap_or_default(), key.as_ref())?;
    k["certificate"] = json!(c.to_openssh().map_err(|e| e.to_string())?);
    set_file(app, s(k, "id"), Some(f))
}
pub fn set_file(app: &App, id: &str, f: Option<&Path>) -> Result<(), String> {
    app.set(|o| {
        if let Some(l) = o.entry("certFiles").or_insert_with(|| json!({})).as_object_mut() {
            match f {
                Some(f) => l.insert(id.into(), json!(f.to_string_lossy())),
                None => l.shift_remove(id),
            };
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::ssh_key::{
        certificate::{Builder, CertType},
        private::{Ed25519Keypair, MlDsa44Ed25519Keypair},
    };

    /// Another test changes the language for a moment: the German words count too.
    fn says(e: &str, words: &str) {
        assert!(words.split('|').any(|w| e.contains(w)), "{e}")
    }
    fn key(n: u8) -> PrivateKey {
        Ed25519Keypair::from_seed(&[n; 32]).into()
    }
    fn print(k: &PrivateKey) -> Fingerprint {
        k.public_key().fingerprint(HashAlg::Sha256)
    }
    fn now() -> u64 {
        vault::now() as u64 / 1000
    }
    /// Key 1 signed by key 9: names, seconds from now, and what a test wants to be different.
    fn signed(kind: CertType, names: &[&str], from: i64, to: i64, more: impl FnOnce(&mut Builder)) -> Certificate {
        let at = |t: i64| now().saturating_add_signed(t);
        let mut b = Builder::new([0; 16], key(1).public_key().clone(), at(from), at(to)).unwrap();
        b.cert_type(kind).unwrap().all_principals_valid().unwrap();
        for n in names {
            b.valid_principal(*n).unwrap();
        }
        more(&mut b);
        b.sign(&key(9)).unwrap()
    }
    fn server(names: &[&str]) -> Certificate {
        signed(CertType::Host, names, -60, 3600, |_| {})
    }
    fn user(from: i64, to: i64) -> Certificate {
        signed(CertType::User, &["mario"], from, to, |_| {})
    }

    #[test]
    fn patterns() {
        for (list, host, port, expected) in [
            ("*", "srv", 22, true),
            ("*.example.com", "a.b.Example.com", 22, true),
            ("*.example.com", "example.com", 22, false),
            ("10.0.0.?", "10.0.0.7", 22, true),
            ("10.0.0.?", "10.0.0.77", 22, false),
            ("a*b*c", "aXbYbZc", 22, true),
            ("a*b*c", "aXbYcZ", 22, false),
            ("**srv**", "srv", 22, true),
            ("other, srv", "srv", 2222, true),
            ("[srv]:2222", "srv", 2222, true),
            ("[srv]:2222", "srv", 22, false),
            ("*.example.com, !db.example.com", "web.example.com", 22, true),
            ("*.example.com, !db.example.com", "db.example.com", 2222, false),
            ("!db.example.com, *.example.com", "db.example.com", 22, false),
            ("!db.example.com", "web.example.com", 22, false),
            ("*, ![srv]:2222", "srv", 2222, false),
            ("fd00::*", "[fd00::1]", 22, true),
            ("[fd00::1]:2222", "fd00::1", 2222, true),
            ("", "srv", 22, false),
        ] {
            assert_eq!(covers(list, host, port), expected, "{list} con {host}:{port}")
        }
    }
    #[test]
    fn certificates_of_servers() {
        let ca = [print(&key(9))];
        let check = |c: &Certificate| vouched(c, &ca, "SRV.example.com");
        let forever = |after: u64, before: u64| {
            let mut b = Builder::new([0; 16], key(1).public_key().clone(), after, before).unwrap();
            b.cert_type(CertType::Host).unwrap().valid_principal("srv.example.com").unwrap();
            b.sign(&key(9)).unwrap()
        };
        assert_eq!(check(&server(&["other", "srv.example.com"])), Ok(()));
        assert_eq!(check(&server(&["*.example.com"])), Ok(()));
        assert_eq!(check(&forever(0, u64::MAX)), Ok(()));
        assert_eq!(vouched(&server(&["fd00::1"]), &ca, "[fd00::1]"), Ok(()));
        let wrong = |c: Certificate, words: &str| says(&check(&c).unwrap_err(), words);
        assert!(vouched(&server(&["srv.example.com"]), &[print(&key(8))], "srv.example.com").is_err());
        assert!(vouched(&server(&["srv.example.com"]), &[], "srv.example.com").is_err());
        wrong(server(&["example.com"]), "indirizzo|Adresse");
        // OpenSSH read an empty list as "anyone" for years.
        wrong(server(&[]), "indirizzo|Adresse");
        wrong(signed(CertType::Host, &["srv.example.com"], -60, -1, |_| {}), "scaduto|abgelaufen");
        wrong(signed(CertType::Host, &["srv.example.com"], 60, 3600, |_| {}), "vale solo dal|gilt erst");
        // Beyond the dates that can be written.
        wrong(forever(u64::MAX - 1, u64::MAX), "vale solo dal|gilt erst");
        wrong(signed(CertType::User, &["srv.example.com"], -60, 3600, |_| {}), "regole|Regeln");
        let option = |b: &mut Builder| _ = b.critical_option("force-command", "x").unwrap();
        wrong(signed(CertType::Host, &["srv.example.com"], -60, 3600, option), "regole|Regeln");
        // Expired and forged: it has to say forged, what it contains isn't worth anything.
        let mut b = signed(CertType::Host, &["srv.example.com"], -60, -1, |_| {}).to_bytes().unwrap();
        *b.last_mut().unwrap() ^= 1;
        wrong(Certificate::from_bytes(&b).unwrap(), "la firma|Signatur");
    }
    /// Made with ssh-keygen -s ca -t ssh-rsa -h -n srv.example.com: everything is right except SHA-1.
    #[test]
    fn signed_with_sha1() {
        let c = Certificate::from_openssh("ssh-ed25519-cert-v01@openssh.com AAAAIHNzaC1lZDI1NTE5LWNlcnQtdjAxQG9wZW5zc2guY29tAAAAINoFTe8rCg5idZgXsT37ERjo0LzIo9EScUHdm04CmD6wAAAAIGbhFm1pEXfeI59+UrzlpeWP4m7yDNIxwktx7iLSHQ8SAAAAAAAAAAAAAAACAAAAAXQAAAATAAAAD3Nydi5leGFtcGxlLmNvbQAAAAAAAAAA//////////8AAAAAAAAAAAAAAAAAAAEXAAAAB3NzaC1yc2EAAAADAQABAAABAQCrKiMq5CSdmz1xyvLEwLfAiQL4GgB8sMizGkY9dgsdsyJPvlmHTTxeRzVeOWgbBQ9D1C289IOLN0+du+87IZrHcONe9AegDyd/Y034SP+ve9hyvWwlQt77RwwqVbgtuGv2yLPfjhySrpnVtQO1CIgRKAwKY5EGS4WLFORIUtXeALyyYiV9hMf500Ss4gvfRwYvgPixSy/eV3o8GV6o/ewRMfN8MNu1dKH6U8pqhL0t5Cg+i+6cwV7QhP9pg9x5n2T03jjDfR9HhK3/5pERzjOBttsMpQ50VnpTEw0G8gDoIcfMb4Dkgl6WtzP8m4Zl/WjY19gDbuLhn0+nNfx14Ao3AAABDwAAAAdzc2gtcnNhAAABAFVHI7gVMK1jrgH5meeErH6AScT+LeXLvBqU5Hr8rYCZqLIGEHAh9SSXvr1yWHwXwXm5qziT5CUN9nr/INztm6jhU0LMJpdK/qYuCgdn6LBaPZarxANgEU2MvpcgWmF3NRLif40vZomsSNvbNYqYzojLxcejcl0MvL67ijvQKphnS19M6Ee/EQ2mrXFpVianETWlorrZs8hh+ZYXm29+J98DzTZDOLsCtkSPp8N0k3NgyLQMaHVVd3QI8/W45gTSatZLXo4oO/aRIOrSnErzIWL3Xr109M8d8A8Z3eLOxQLkDQM+68HJP0yFJJqNJVsp0XOFpRHr/eQ7tsxMUP07i5Y=").unwrap();
        let ca = [c.signature_key().fingerprint(HashAlg::Sha256)];
        assert!(c.validate_at(now(), &ca).is_ok());
        says(&vouched(&c, &ca, "srv.example.com").unwrap_err(), "regole|Regeln")
    }
    #[test]
    fn certificates_of_keys() {
        let t = user(-60, 60).to_openssh().unwrap();
        for text in [t.clone(), format!("\u{feff}{t}\r\n"), format!("\r\n  {t} mario@pc\r\n"), format!("{t}\n{t}\n")] {
            assert!(read(&text, Some(&key(1))).is_ok(), "{text:?}")
        }
        assert!(read(&t, None).is_ok());
        says(&read(&t, Some(&key(2))).unwrap_err(), "un'altra chiave|anderen Schlüssel");
        let own = key(1).public_key().to_openssh().unwrap();
        for text in ["", "x", &own] {
            says(&read(text, None).unwrap_err(), "-cert.pub")
        }
        says(&read(&server(&["srv"]).to_openssh().unwrap(), None).unwrap_err(), "di un server|eines Servers");

        let old = user(-60, -1).to_openssh().unwrap();
        let first = |l: &[&String]| first_good(&l.iter().map(|t| t.to_string()).collect::<Vec<_>>(), "chiave", &key(1));
        assert_eq!(first(&[]), Ok(None));
        assert!(first(&[&old, &t]).unwrap().is_some());
        says(&first(&[&old]).unwrap_err(), "scaduto|abgelaufen");
        // Key and certificate were replaced together: the old copy must not hide the real reason.
        let other = Builder::new([0; 16], key(2).public_key().clone(), 0, u64::MAX)
            .and_then(|mut b| {
                b.valid_principal("mario")?;
                b.sign(&key(9))?.to_openssh()
            })
            .unwrap();
        says(&first(&[&other, &old]).unwrap_err(), "un'altra chiave|anderen Schlüssel")
    }
    #[test]
    fn refused_by_an_older_server() {
        let new: PrivateKey = MlDsa44Ed25519Keypair::from_seed(&[1; 64]).unwrap().into();
        let of = |k: &PrivateKey, ca: &PrivateKey| {
            let mut b = Builder::new([0; 16], k.public_key().clone(), 0, u64::MAX).unwrap();
            b.valid_principal("mario").unwrap();
            refused(&b.sign(ca).unwrap(), "chiave")
        };
        assert!(!of(&key(1), &key(9)).contains("ML-DSA"));
        assert!(of(&new, &key(9)).contains("mario. ") && of(&key(1), &new).contains("ML-DSA"))
    }
    #[test]
    fn short_names() {
        assert_eq!(names(&server(&["root", "two words", "a\u{202e}b", "line\nbreak", "mario"])), "root, mario");
        assert_eq!(names(&server(&[])), "-");
        let l: Vec<String> = (0..200).map(|i| format!("n{i}")).collect();
        assert_eq!(names(&server(&l.iter().map(String::as_str).collect::<Vec<_>>())), "n0, n1, n2, n3, n4…");
        assert_eq!(names(&server(&[&"x".repeat(5000)])).len(), 100);
        assert_eq!(brief("pc\u{200b}\r\n di mario", 100), "pc di mario")
    }
    #[test]
    fn whose_word_counts() {
        let x = |id: &str, folder: &str| json!({ "id": id, "name": id, "kind": "ssh", "host": "10.0.0.1", "port": 22, "folder": folder });
        let ca = |folder: &str, hosts: &str| json!({ "name": "CA", "publicKey": key(9).public_key().to_openssh().unwrap(), "folder": folder, "hosts": hosts });
        let (a, b) = (x("a", "A/Web"), x("b", "B"));
        let both = [a.clone(), b.clone()];
        let c = among(&[ca("", "10.*")], &both[..1], &a);
        assert_eq!((c.keys, &*c.names, c.unsure), (vec![print(&key(9))], "CA", None));
        assert!(among(&[ca("", "192.168.*")], &both, &a).names.is_empty());
        // Two customers at one address: a CA for everyone says nothing, one for a customer only answers for theirs.
        let c = among(&[ca("", "10.*")], &both, &a);
        assert!(c.keys.is_empty() && c.names.is_empty() && c.unsure.unwrap().contains("\"B / b\""));
        let c = among(&[ca("A", "10.*")], &both, &a);
        assert!(c.keys.len() == 1 && c.unsure.is_none());
        let c = among(&[ca("A", "10.*")], &both, &b);
        assert!(c.keys.is_empty() && c.unsure.is_none())
    }
}
