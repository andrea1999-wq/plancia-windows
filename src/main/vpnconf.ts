import { tr } from '../shared/i18n'
import { parseWg, Wg } from '../shared/wg'
export { parseWg, type Wg }

/** Configurazione per wireproxy: solo valori già controllati, uscita su un proxy locale con password. */
export const wireproxyConf = (w: Wg, o: { port: number; user: string; password: string }) => ['[Interface]', `PrivateKey = ${w.privateKey}`, `Address = ${w.address.join(', ')}`, ...w.dns.length ? [`DNS = ${w.dns.join(', ')}`] : [], ...w.mtu ? [`MTU = ${w.mtu}`] : [],
  ...w.peers.flatMap(p => ['', '[Peer]', `PublicKey = ${p.publicKey}`, ...p.presharedKey ? [`PresharedKey = ${p.presharedKey}`] : [], ...p.endpoint ? [`Endpoint = ${p.endpoint}`] : [], `AllowedIPs = ${p.allowedIPs.join(', ')}`, `PersistentKeepalive = ${p.keepalive || 25}`]),
  '', '[Socks5]', `BindAddress = 127.0.0.1:${o.port}`, `Username = ${o.user}`, `Password = ${o.password}`, ''].join('\n')

// ---------- OpenVPN ----------
/** Solo queste direttive passano: niente che esegua programmi, scriva file o carichi librerie. */
const ALLOWED = new Set(`client dev dev-type dev-node proto proto-force remote remote-random remote-random-hostname resolv-retry nobind bind port lport rport local float persist-key persist-tun persist-local-ip persist-remote-ip
key-direction remote-cert-tls remote-cert-ku remote-cert-eku ns-cert-type verify-x509-name peer-fingerprint tls-client tls-server tls-version-min tls-version-max tls-cipher tls-ciphersuites tls-cert-profile tls-groups tls-timeout tls-exit hand-window tran-window ecdh-curve
cipher data-ciphers data-ciphers-fallback ncp-ciphers ncp-disable auth auth-nocache auth-retry allow-compression comp-lzo comp-noadapt compress keysize compat-mode cryptoapicert pull pull-filter push-peer-info static-challenge
route route-ipv6 route-gateway route-ipv6-gateway route-metric route-delay route-method route-nopull route-noexec redirect-gateway redirect-private allow-pull-fqdn ifconfig ifconfig-ipv6 ifconfig-noexec ifconfig-nowarn ip-win32 dhcp-option dhcp-renew dhcp-release dns block-outside-dns block-ipv6 register-dns topology windows-driver disable-dco
mssfix tun-mtu tun-mtu-extra tun-mtu-max link-mtu fragment mtu-disc mtu-test sndbuf rcvbuf socket-flags fast-io txqueuelen keepalive ping ping-restart ping-exit ping-timer-rem inactive session-timeout explicit-exit-notify reneg-sec reneg-bytes reneg-pkts connect-timeout connect-retry connect-retry-max server-poll-timeout
http-proxy http-proxy-option socks-proxy verb mute mute-replay-warnings replay-window ignore-unknown-option`.split(/\s+/))
const FILES = new Set(['ca', 'cert', 'key', 'extra-certs', 'pkcs12', 'tls-auth', 'tls-crypt', 'tls-crypt-v2', 'crl-verify', 'secret', 'dh']), QUIET = new Set(['user', 'group', 'daemon', 'status', 'log', 'log-append', 'writepid', 'syslog', 'auth-user-pass', 'askpass', 'management', 'script-security', 'suppress-timestamps'])
export function words(line: string): string[] {
  const out: string[] = []; let cur: string | null = null, q = ''
  for (let i = 0; i < line.length; i++) {
    const c = line[i]
    if (q) { if (c === q) q = ''; else if (c === '\\' && q === '"' && i + 1 < line.length) cur += line[++i]; else cur += c }
    else if (c === '"' || c === "'") { q = c; cur ??= '' } else if (/\s/.test(c)) { if (cur !== null) out.push(cur); cur = null }
    else if ((c === '#' || c === ';') && cur === null) break
    else if (c === '\\' && i + 1 < line.length) cur = (cur ?? '') + line[++i]; else cur = (cur ?? '') + c
  }
  if (q) throw new Error(tr`File OpenVPN non valido: virgolette non chiuse`); if (cur !== null) out.push(cur); return out
}
export interface Ovpn { config: string; removed: string[]; login: boolean; user?: string; password?: string; server: string }
/** Rende il profilo un file unico e senza sorprese. `read` legge un file accanto al profilo. */
export function cleanOvpn(text: string, read: (name: string) => Buffer): Ovpn {
  const out: string[] = [], removed = new Set<string>(), o: Ovpn = { config: '', removed: [], login: false, server: '' }, lines = text.replace(/^\uFEFF/, '').split(/\r?\n/)
  const put = (name: string, body: string) => { if (new RegExp(`^\\s*</?${name}>`, 'm').test(body)) throw new Error(tr`File OpenVPN non valido`); out.push(`<${name}>`, body.trim(), `</${name}>`) }
  for (let i = 0; i < lines.length; i++) {
    const tag = /^\s*<([\w-]+)>\s*$/.exec(lines[i])
    if (tag && tag[1] !== 'connection') {
      const end = lines.findIndex((l, j) => j > i && l.trim() === `</${tag[1]}>`); if (end < 0) throw new Error(tr`File OpenVPN non valido: <${tag[1]}> non chiuso`); const body = lines.slice(i + 1, end); i = end
      if (tag[1] === 'auth-user-pass') { o.login = true; o.user = body[0]?.trim(); o.password = body[1]?.trim() || undefined } else if (FILES.has(tag[1]) || tag[1] === 'peer-fingerprint') put(tag[1], body.join('\n')); else removed.add(tag[1]); continue
    }
    if (/^\s*<\/?connection>\s*$/.test(lines[i])) { out.push(lines[i].trim()); continue }
    let w = words(lines[i]); if (!w.length) continue; w[0] = w[0].replace(/^--/, '')
    if (w[0] === 'setenv' && w[1] === 'opt') w = w.slice(2); if (!w.length) continue
    const [k, a] = w
    if (k === 'auth-user-pass') { o.login = true; if (a) try { const [u, p] = read(a).toString('utf8').split(/\r?\n/); o.user = u?.trim() || undefined; o.password = p?.trim() || undefined } catch { /* si chiede a mano */ } }
    else if (FILES.has(k)) {
      if (a === '[inline]' || a === undefined) continue; const b = read(a); if (k === 'pkcs12') put(k, b.toString('base64').replace(/.{76}/g, '$&\n')); else put(k, b.toString('utf8'))
      if ((k === 'tls-auth' || k === 'secret') && /^[01]$/.test(w[2] ?? '')) out.push(`key-direction ${w[2]}`)
    } else if (k === 'setenv' && /^(UV_\w+|FORWARD_COMPATIBLE|CLIENT_CERT)$/.test(a ?? '') || ALLOWED.has(k)) {
      if (k === 'http-proxy' && w[3] && !/^auto(-nct)?$/.test(w[3]) || k === 'socks-proxy' && w[3]) w.length = 3
      if (k === 'remote' && !o.server) o.server = a ?? ''; out.push(w.map(x => /^[\w.:/@,=+%!*()-]+$/.test(x) ? x : `"${x.replace(/[\\"]/g, '\\$&')}"`).join(' '))
    } else if (!QUIET.has(k)) removed.add(k)
  }
  if (!o.server) throw new Error(tr`File OpenVPN non valido: manca l'indirizzo del server (remote)`)
  if (o.login) out.unshift('auth-user-pass'); return { ...o, config: out.join('\n') + '\n', removed: [...removed] }
}
