import { tr } from './i18n'

/** Profilo WireGuard ridotto a ciò che serve: gli script (PostUp e simili) non entrano mai. */
export interface Wg { privateKey: string; address: string[]; dns: string[]; mtu?: number; peers: { publicKey: string; presharedKey?: string; endpoint?: string; allowedIPs: string[]; keepalive?: number }[] }
/** 4, 6 oppure 0. Vale sul PC e nella pagina del telefono. */
export function isIP(a: string) { if (/^(\d{1,3}\.){3}\d{1,3}$/.test(a)) return a.split('.').every(x => Number(x) < 256 && (x === '0' || x[0] !== '0')) ? 4 : 0; if (!/^[0-9a-fA-F:.]+$/.test(a) || !a.includes(':')) return 0; try { new URL(`http://[${a}]/`); return 6 } catch { return 0 } }
const KEY = /^[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=$/, cidr = (v: string) => { const [a, m, x] = v.split('/'), k = isIP(a); return !!k && x === undefined && (m === undefined || /^\d{1,3}$/.test(m) && Number(m) <= (k === 4 ? 32 : 128)) }
export function parseWg(text: string): Wg {
  const w: Wg = { privateKey: '', address: [], dns: [], peers: [] }; let part = ''
  const bad = (m: string) => new Error(tr`File WireGuard non valido: ${m}`), list = (v: string) => v.split(',').map(x => x.trim()).filter(Boolean)
  for (const raw of text.replace(/^\uFEFF/, '').split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, '').trim(); if (!line) continue
    const h = /^\[(\w+)\]$/.exec(line); if (h) { part = h[1].toLowerCase(); if (part === 'peer') w.peers.push({ publicKey: '', allowedIPs: [] }); continue }
    const i = line.indexOf('='); if (i < 0) throw bad(tr`riga senza valore`); const k = line.slice(0, i).trim().toLowerCase(), v = line.slice(i + 1).trim(), p = w.peers.at(-1)!
    if (part === 'interface') { if (k === 'privatekey') w.privateKey = v; else if (k === 'address') w.address.push(...list(v)); else if (k === 'dns') w.dns.push(...list(v).filter(d => isIP(d))); else if (k === 'mtu') w.mtu = Number(v) }
    else if (part === 'peer') { if (k === 'publickey') p.publicKey = v; else if (k === 'presharedkey') p.presharedKey = v; else if (k === 'endpoint') p.endpoint = v; else if (k === 'allowedips') p.allowedIPs.push(...list(v)); else if (k === 'persistentkeepalive') p.keepalive = v === 'off' ? 0 : Number(v) }
  }
  if (!KEY.test(w.privateKey)) throw bad(tr`manca la chiave privata`); if (!w.address.length || !w.address.every(cidr)) throw bad(tr`indirizzo mancante o sbagliato`); if (!w.peers.length) throw bad(tr`manca la parte [Peer]`)
  if (w.mtu !== undefined && !(w.mtu >= 576 && w.mtu <= 65535)) throw bad('MTU')
  for (const p of w.peers) { if (!KEY.test(p.publicKey) || p.presharedKey && !KEY.test(p.presharedKey)) throw bad(tr`chiave del server`); if (!p.allowedIPs.every(cidr)) throw bad('AllowedIPs'); if (p.endpoint && !/^(\[[0-9a-fA-F:]+\]|[\w.-]+):\d{1,5}$/.test(p.endpoint)) throw bad('Endpoint'); if (p.keepalive !== undefined && !(p.keepalive >= 0 && p.keepalive <= 65535)) throw bad('PersistentKeepalive') }
  if (!w.peers.some(p => p.endpoint)) throw bad(tr`manca l'indirizzo del server (Endpoint)`)
  return w
}
/** Configurazione per il motore del telefono (android/vpn/main.go): solo valori già controllati. */
export function engineConf(w: Wg) {
  const hex = (k: string) => [...atob(k)].map(c => c.charCodeAt(0).toString(16).padStart(2, '0')).join('')
  return [...w.address.map(a => 'address=' + a), ...w.dns.map(d => 'dns=' + d), ...w.mtu ? ['mtu=' + w.mtu] : [], '', 'private_key=' + hex(w.privateKey),
    ...w.peers.flatMap(p => ['public_key=' + hex(p.publicKey), ...p.presharedKey ? ['preshared_key=' + hex(p.presharedKey)] : [], 'persistent_keepalive_interval=' + (p.keepalive ?? 25), ...p.endpoint ? ['endpoint=' + p.endpoint] : [], ...p.allowedIPs.map(a => 'allowed_ip=' + (a.includes('/') ? a : a + (isIP(a) === 4 ? '/32' : '/128')))]), ''].join('\n')
}
