//! Profili VPN: si tiene solo ciò che serve. Niente che esegua programmi, scriva file o carichi librerie.
use crate::tr;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::{collections::BTreeSet, net::IpAddr};

#[derive(Default, Debug)] pub struct Peer { public: String, shared: Option<String>, pub endpoint: Option<String>, allowed: Vec<String>, keep: Option<u32> }
/// Profilo WireGuard ridotto a ciò che serve: gli script (PostUp e simili) non entrano mai.
#[derive(Default, Debug)] pub struct Wg { private: String, address: Vec<String>, pub dns: Vec<String>, mtu: Option<u32>, pub peers: Vec<Peer> }
fn is_key(k: &str) -> bool { k.len() == 44 && k.ends_with('=') && B64.decode(k).is_ok_and(|b| b.len() == 32) }
fn is_cidr(v: &str) -> bool { let (a, m) = v.split_once('/').map_or((v, None), |x| (x.0, Some(x.1))); a.parse::<IpAddr>().is_ok_and(|ip| m.is_none_or(|m| !m.is_empty() && m.len() < 4 && m.bytes().all(|c| c.is_ascii_digit()) && m.parse::<u8>().is_ok_and(|n| n <= if ip.is_ipv4() { 32 } else { 128 }))) }
fn is_endpoint(e: &str) -> bool { let Some((h, p)) = e.rsplit_once(':') else { return false }; let host = match h.strip_prefix('[').and_then(|x| x.strip_suffix(']')) { Some(x) => x.parse::<std::net::Ipv6Addr>().is_ok(), None => !h.is_empty() && h.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) }; host && p.parse::<u16>().is_ok() }
pub fn parse_wg(text: &str) -> Result<Wg, String> {
    let bad = |m: &str| tr!("File WireGuard non valido: {0}", m); let (mut w, mut part) = (Wg::default(), String::new()); let list = |v: &str| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.split('#').next().unwrap().trim(); if line.is_empty() { continue }
        if let Some(h) = line.strip_prefix('[').and_then(|x| x.strip_suffix(']')) { part = h.to_lowercase(); if part == "peer" { w.peers.push(Peer::default()) } continue }
        let (k, v) = line.split_once('=').ok_or_else(|| bad(&tr!("riga senza valore")))?; let (k, v) = (k.trim().to_lowercase(), v.trim()); let num = |what: &str| v.parse::<u32>().map_err(|_| bad(what));
        if part == "interface" { match &*k { "privatekey" => w.private = v.into(), "address" => w.address.extend(list(v)), "dns" => w.dns.extend(list(v).into_iter().filter(|d| d.parse::<IpAddr>().is_ok())), "mtu" => w.mtu = Some(num("MTU")?), _ => {} } }
        else if part == "peer" { let p = w.peers.last_mut().unwrap(); match &*k { "publickey" => p.public = v.into(), "presharedkey" => p.shared = Some(v.into()), "endpoint" => p.endpoint = Some(v.into()), "allowedips" => p.allowed.extend(list(v)), "persistentkeepalive" => p.keep = Some(if v == "off" { 0 } else { num("PersistentKeepalive")? }), _ => {} } }
    }
    if !is_key(&w.private) { return Err(bad(&tr!("manca la chiave privata"))) } if w.address.is_empty() || !w.address.iter().all(|a| is_cidr(a)) { return Err(bad(&tr!("indirizzo mancante o sbagliato"))) } if w.peers.is_empty() { return Err(bad(&tr!("manca la parte [Peer]"))) } if w.mtu.is_some_and(|m| !(576..=65535).contains(&m)) { return Err(bad("MTU")) }
    for p in &w.peers { if !is_key(&p.public) || p.shared.as_ref().is_some_and(|k| !is_key(k)) { return Err(bad(&tr!("chiave del server"))) } if !p.allowed.iter().all(|a| is_cidr(a)) { return Err(bad("AllowedIPs")) } if p.endpoint.as_ref().is_some_and(|e| !is_endpoint(e)) { return Err(bad("Endpoint")) } if p.keep.is_some_and(|k| k > 65535) { return Err(bad("PersistentKeepalive")) } }
    if !w.peers.iter().any(|p| p.endpoint.is_some()) { return Err(bad(&tr!("manca l'indirizzo del server (Endpoint)"))) } Ok(w)
}
/// Configurazione per wireproxy: solo valori già controllati, uscita su un proxy locale con password. PersistentKeepalive spento nel profilo (0 o "off") resta spento; se manca vale 25.
pub fn wireproxy(w: &Wg, port: u16, user: &str, password: &str) -> String {
    let mut l = vec!["[Interface]".into(), format!("PrivateKey = {}", w.private), format!("Address = {}", w.address.join(", "))]; if !w.dns.is_empty() { l.push(format!("DNS = {}", w.dns.join(", "))) } if let Some(m) = w.mtu { l.push(format!("MTU = {m}")) }
    for p in &w.peers { l.extend([String::new(), "[Peer]".into(), format!("PublicKey = {}", p.public)]); if let Some(k) = &p.shared { l.push(format!("PresharedKey = {k}")) } if let Some(e) = &p.endpoint { l.push(format!("Endpoint = {e}")) } l.extend([format!("AllowedIPs = {}", p.allowed.join(", ")), format!("PersistentKeepalive = {}", p.keep.unwrap_or(25))]) }
    l.extend([String::new(), "[Socks5]".into(), format!("BindAddress = 127.0.0.1:{port}"), format!("Username = {user}"), format!("Password = {password}"), String::new()]); l.join("\n")
}

// ---------- OpenVPN ----------
/// Solo queste direttive passano.
const ALLOWED: &str = "client dev dev-type dev-node proto proto-force remote remote-random remote-random-hostname resolv-retry nobind bind port lport rport local float persist-key persist-tun persist-local-ip persist-remote-ip
key-direction remote-cert-tls remote-cert-ku remote-cert-eku ns-cert-type verify-x509-name peer-fingerprint tls-client tls-server tls-version-min tls-version-max tls-cipher tls-ciphersuites tls-cert-profile tls-groups tls-timeout tls-exit hand-window tran-window ecdh-curve
cipher data-ciphers data-ciphers-fallback ncp-ciphers ncp-disable auth auth-nocache auth-retry allow-compression comp-lzo comp-noadapt compress keysize compat-mode cryptoapicert pull pull-filter push-peer-info static-challenge
route route-ipv6 route-gateway route-ipv6-gateway route-metric route-delay route-method route-nopull route-noexec redirect-gateway redirect-private allow-pull-fqdn ifconfig ifconfig-ipv6 ifconfig-noexec ifconfig-nowarn ip-win32 dhcp-option dhcp-renew dhcp-release dns block-outside-dns block-ipv6 register-dns topology windows-driver disable-dco
mssfix tun-mtu tun-mtu-extra tun-mtu-max link-mtu fragment mtu-disc mtu-test sndbuf rcvbuf socket-flags fast-io txqueuelen keepalive ping ping-restart ping-exit ping-timer-rem inactive session-timeout explicit-exit-notify reneg-sec reneg-bytes reneg-pkts connect-timeout connect-retry connect-retry-max server-poll-timeout
http-proxy http-proxy-option socks-proxy verb mute mute-replay-warnings replay-window ignore-unknown-option";
const FILES: [&str; 11] = ["ca", "cert", "key", "extra-certs", "pkcs12", "tls-auth", "tls-crypt", "tls-crypt-v2", "crl-verify", "secret", "dh"];
const QUIET: [&str; 13] = ["user", "group", "daemon", "status", "log", "log-append", "writepid", "syslog", "auth-user-pass", "askpass", "management", "script-security", "suppress-timestamps"];
fn invalid() -> String { tr!("File OpenVPN non valido") }
fn words(line: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut q) = (vec![], None::<String>, None); let mut it = line.chars();
    while let Some(c) = it.next() {
        if let Some(x) = q { if c == x { q = None } else { let c = if c == '\\' && x == '"' { it.next().unwrap_or('\\') } else { c }; cur.as_mut().unwrap().push(c) } }
        else if c == '"' || c == '\'' { q = Some(c); cur.get_or_insert_default(); } else if c.is_whitespace() { out.extend(cur.take()) } else if (c == '#' || c == ';') && cur.is_none() { break }
        else { let c = if c == '\\' { it.next().unwrap_or('\\') } else { c }; cur.get_or_insert_default().push(c) }
    }
    if q.is_some() { return Err(tr!("File OpenVPN non valido: virgolette non chiuse")) } out.extend(cur); Ok(out)
}
#[derive(Default, Debug)] pub struct Ovpn { pub config: String, pub removed: Vec<String>, pub login: bool, pub user: Option<String>, pub password: Option<String>, pub server: String }
fn plain(t: Option<&str>) -> Option<String> { t.map(str::trim).filter(|x| !x.is_empty()).map(String::from) }
/// Rende il profilo un file unico e senza sorprese. `read` legge un file accanto al profilo.
pub fn clean_ovpn(text: &str, read: impl Fn(&str) -> Result<Vec<u8>, String>) -> Result<Ovpn, String> {
    let (mut out, mut removed, mut o): (Vec<String>, BTreeSet<String>, _) = (vec![], BTreeSet::new(), Ovpn::default()); let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect(); let allowed: BTreeSet<&str> = ALLOWED.split_whitespace().collect();
    let block = |out: &mut Vec<String>, name: &str, body: &str| { if body.lines().any(|l| { let l = l.trim_start(); l.starts_with(&format!("<{name}>")) || l.starts_with(&format!("</{name}>")) }) { return Err(invalid()) } out.extend([format!("<{name}>"), body.trim().into(), format!("</{name}>")]); Ok(()) };
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim(); i += 1; let tag = l.strip_prefix('<').and_then(|x| x.strip_suffix('>')).filter(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        if l == "<connection>" || l == "</connection>" { out.push(l.into()); continue }
        if let Some(t) = tag {
            let end = (i..lines.len()).find(|&j| lines[j].trim() == format!("</{t}>")).ok_or_else(|| tr!("File OpenVPN non valido: <{0}> non chiuso", t))?; let body = &lines[i..end]; i = end + 1;
            if t == "auth-user-pass" { o.login = true; o.user = plain(body.first().copied()); o.password = plain(body.get(1).copied()) } else if FILES.contains(&t) || t == "peer-fingerprint" { block(&mut out, t, &body.join("\n"))? } else { removed.insert(t.into()); } continue
        }
        let mut w = words(l)?; if w.is_empty() { continue } if let Some(x) = w[0].strip_prefix("--") { w[0] = x.into() } if w[0] == "setenv" && w.get(1).is_some_and(|x| x == "opt") { w.drain(..2); } if w.is_empty() { continue }
        let k = w[0].clone(); let a = w.get(1).cloned();
        if k == "auth-user-pass" { o.login = true; if let Some(a) = a && let Ok(b) = read(&a) { let t = String::from_utf8_lossy(&b).into_owned(); let mut l = t.lines(); o.user = plain(l.next()); o.password = plain(l.next()) } }
        else if FILES.contains(&&*k) {
            let Some(a) = a.filter(|a| a != "[inline]") else { continue }; let b = read(&a)?; if k == "pkcs12" { let t = B64.encode(b); block(&mut out, &k, &t.as_bytes().chunks(76).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("\n"))? } else { block(&mut out, &k, &String::from_utf8_lossy(&b))? }
            if (k == "tls-auth" || k == "secret") && w.get(2).is_some_and(|x| x == "0" || x == "1") { out.push(format!("key-direction {}", w[2])) }
        } else if k == "setenv" && a.as_ref().is_some_and(|a| a.starts_with("UV_") && a.len() > 3 && a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') || a == "FORWARD_COMPATIBLE" || a == "CLIENT_CERT") || allowed.contains(&*k) {
            if k == "http-proxy" && w.get(3).is_some_and(|x| x != "auto" && x != "auto-nct") || k == "socks-proxy" && w.len() > 3 { w.truncate(3) } if k == "remote" && o.server.is_empty() { o.server = a.unwrap_or_default() }
            out.push(w.iter().map(|x| if !x.is_empty() && x.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.:/@,=+%!*()-".contains(&c)) { x.clone() } else { format!("\"{}\"", x.replace('\\', "\\\\").replace('"', "\\\"")) }).collect::<Vec<_>>().join(" "))
        } else if !QUIET.contains(&&*k) { removed.insert(k); }
    }
    if o.server.is_empty() { return Err(tr!("File OpenVPN non valido: manca l'indirizzo del server (remote)")) } if o.login { out.insert(0, "auth-user-pass".into()) } o.config = out.join("\n") + "\n"; o.removed = removed.into_iter().collect(); Ok(o)
}

#[cfg(test)]
mod tests { use super::*;
    const K: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    #[test] fn wireguard() {
        let t = format!("[Interface]\nPrivateKey = {K} # mia\nAddress = 10.0.0.2/32, fd00::2/128\nDNS = 1.1.1.1, lan\nPostUp = rm -rf /\n[Peer]\nPublicKey = {K}\nEndpoint = [fd00::1]:51820\nAllowedIPs = 0.0.0.0/0"); let w = parse_wg(&t).unwrap(); let c = wireproxy(&w, 1080, "u", "p");
        assert_eq!(w.dns, ["1.1.1.1"]); assert!(c.contains("Endpoint = [fd00::1]:51820\nAllowedIPs = 0.0.0.0/0\nPersistentKeepalive = 25") && !c.contains("rm"));
        for (a, b) in [("/32", "/33"), (":51820", ":99999"), ("PrivateKey", "X"), ("Endpoint", "X"), ("0.0.0.0/0", "0.0.0.0/0\nx")] { assert!(parse_wg(&t.replacen(a, b, 1)).is_err(), "{b}") }
    }
    #[test] fn openvpn() {
        let read = |n: &str| if n == "ca.crt" { Ok(b"CERT".to_vec()) } else { Err("manca".into()) };
        let o = clean_ovpn("client\nremote \"vpn.x\" 1194\nca ca.crt\nup /tmp/x.sh\nscript-security 2\nplugin a.so\nsetenv opt block-outside-dns\nauth-user-pass\ndown \"rm x\"\n<key>\nK\n</key>\n# x\nverify-x509-name \"C=IT, CN=a b\"\nsetenv PATH x\n<up>\nx\n</up>", read).unwrap();
        assert_eq!(o.config, "auth-user-pass\nclient\nremote vpn.x 1194\n<ca>\nCERT\n</ca>\nblock-outside-dns\n<key>\nK\n</key>\nverify-x509-name \"C=IT, CN=a b\"\n"); assert_eq!(o.removed, ["down", "plugin", "setenv", "up"]); assert!(o.login && o.server == "vpn.x");
        for t in ["client", "remote x\nca no.crt", "remote x\n<ca>\nx", "remote \"x", "remote x\n<ca>\n<ca>\n</ca>"] { assert!(clean_ovpn(t, read).is_err(), "{t}") }
    }
}
