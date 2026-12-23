import type { Doc, HostKey, Item, Session, SshKey, Vpn } from '../shared/types'
import { setLang, tr } from '../shared/i18n'
import { TESTI } from '../shared/testi'
import { engineConf, parseWg } from '../shared/wg'
import { b64, derive, merge, parseEnvelope, same, seal, tombstone, unb64, unseal, Unlocked, WrongPassword, Kdf } from '../shared/vault'

interface Nativo {
  load(r: string): void; save(r: string, t: string): void; kdf(r: string, pw: string, salt: string, n: number, rr: number, p: number): void; pick(r: string): void; syncName(): string; readSync(r: string): void; writeSync(r: string, t: string): void
  typing(on: boolean): void; keyboard(on: boolean): void; paste(): string; copy(t: string): void; leave(): void; screenshots(on: boolean): void; screenshotsOn(): boolean
  rdpOpen(r: string, id: string, json: string): void; rdpWrite(id: string, d: string): void; rdpClose(id: string): void
  vncOpen(r: string, id: string, json: string): void; openUrl(u: string): boolean; words(json: string): void
  filesOpen(r: string, id: string, json: string): void; filesDo(r: string, id: string, op: string, a: string, b: string): void; filesGet(r: string, id: string, path: string, name: string, size: string): void; filesPut(r: string, id: string, dir: string): void; filesStop(id: string): void; filesClose(id: string): void
  connect(id: string, json: string, c: number, r: number): void; answer(k: string, v: string): void; write(id: string, d: string): void; resize(id: string, c: number, r: number): void; close(id: string): void
}
declare global { interface Window { Nativo: Nativo; __native: (e: string, d: any) => void } }
export const N = window.Nativo

/** Lingua del telefono, oppure quella scelta qui. Anche i messaggi scritti in Java usano questo dizionario. */
export const language = () => localStorage.getItem('lang') ?? 'auto'
export function speak(l: string) { localStorage.setItem('lang', l); const x = setLang(l === 'auto' ? navigator.language : l), i = x === 'en' ? 0 : 1; document.documentElement.lang = x; N.words(JSON.stringify(x === 'it' ? {} : Object.fromEntries(Object.entries(TESTI).map(([k, v]) => [k, v[i]])))) }
speak(language())

let n = 0; const wait = new Map<string, [(v: any) => void, (e: Error) => void]>(), subs = new Map<string, Set<(d: any) => void>>()
export function on(e: string, f: (d: any) => void) { let s = subs.get(e); if (!s) subs.set(e, s = new Set()); s.add(f); return () => { s!.delete(f) } }
window.__native = (e, d) => { if (e === 'reply') { const w = wait.get(d.id); wait.delete(d.id); if (w) d.error !== undefined ? w[1](new Error(d.error)) : w[0](d.value); return } subs.get(e)?.forEach(f => f(d)) }
export const ask = <T>(f: (r: string) => void) => new Promise<T>((ok, no) => { const r = String(++n); wait.set(r, [ok, no]); f(r) })
const kdf: Kdf = async (pw, salt, p) => { let s = ''; for (const b of salt) s += String.fromCharCode(b); return unb64(await ask<string>(r => N.kdf(r, pw, btoa(s), p.N, p.r, p.p))) }

/** Stessa logica del PC: copia locale sempre utilizzabile, unione con il file kDrive elemento per elemento. */
class Vault {
  doc: Doc = { items: [] }; private u: Unlocked | null = null; private pw = ''; private text: string | null = null; private queue: Promise<void> = Promise.resolve()
  state: 'carica' | 'nuovo' | 'bloccato' | 'aperto' = 'carica'; sync: 'ok' | 'errore' | 'password' | 'lavoro' = 'lavoro'; message = ''
  changed: () => void = () => { }
  async init() { this.text = await ask<string | null>(r => N.load(r)); this.state = this.text ? 'bloccato' : 'nuovo'; this.changed() }
  async adopt(pw: string) {
    if (!N.syncName() || !this.picked) { const name = await ask<string | null>(r => N.pick(r)); if (!name) return; this.picked = true }
    let t: string; try { t = await ask<string>(r => N.readSync(r)); parseEnvelope(t) } catch (e) { this.picked = false; throw e }
    const e = parseEnvelope(t), u = await derive(pw, e.kdf, kdf); this.doc = await unseal(e, u); this.u = u; this.pw = pw; await this.save(); this.state = 'aperto'; this.sync = 'ok'; this.changed()
  }
  picked = false
  async repick() { const name = await ask<string | null>(r => N.pick(r)); if (name) await this.syncNow() }
  async unlock(pw: string) { const e = parseEnvelope(this.text!), u = await derive(pw, e.kdf, kdf); this.doc = await unseal(e, u); this.u = u; this.pw = pw; this.state = 'aperto'; this.changed(); void this.syncNow() }
  lock() { if (this.state !== 'aperto') return; this.u = null; this.pw = ''; this.doc = { items: [] }; this.state = 'bloccato'; this.changed() }
  private async save() { const t = await seal(this.doc, this.u!); await ask(r => N.save(r, t)); this.text = t }
  items<T extends Item>(type: T['type']) { return this.doc.items.filter(i => i.type === type && !i.deleted) as T[] }
  get<T extends Item>(id?: string) { return this.doc.items.find(i => i.id === id && !i.deleted) as T | undefined }
  async put(it: Item) { const old = this.doc.items.find(i => i.id === it.id); it = { ...it, updatedAt: Math.max(Date.now(), (old?.updatedAt ?? 0) + 1) }; this.doc = { items: this.doc.items.filter(i => i.id !== it.id).concat(it) }; this.changed(); await this.serial(() => this.save()); void this.syncNow() }
  async remove(id: string) { const it = this.get(id); if (!it) return; this.doc = { items: this.doc.items.filter(i => i.id !== id).concat(tombstone(it)) }; this.changed(); await this.serial(() => this.save()); void this.syncNow() }
  private serial(f: () => Promise<void>) { const p = this.queue.then(() => this.u ? f() : undefined); this.queue = p.catch(() => { }); return p }
  syncNow() { return this.serial(() => this.doSync()) }
  private async doSync() {
    this.sync = 'lavoro'; this.changed()
    try {
      const e = parseEnvelope(await ask<string>(r => N.readSync(r))); if (!this.u) return
      let shared: Doc
      if (JSON.stringify(e.kdf) === JSON.stringify(this.u.kdf)) shared = await unseal(e, this.u)
      // Password cambiata sul PC: con quella nuova il telefono adotta anche la nuova chiave.
      else { const u = await derive(this.pw, e.kdf, kdf); shared = await unseal(e, u); this.u = u }
      if (!this.u) return
      const m = merge(this.doc, shared); if (!same(m, this.doc)) { this.doc = m; await this.save() } else this.doc = m
      if (this.u && !same(m, shared)) { const t = await seal(m, this.u); await ask(r => N.writeSync(r, t)) }
      this.sync = 'ok'; this.message = ''
    } catch (x: any) { this.sync = x instanceof WrongPassword ? 'password' : 'errore'; this.message = x instanceof WrongPassword ? tr`La password principale è cambiata sul PC.` : x.message }
    this.changed()
  }
  /** Dopo un cambio password sul PC. */
  async relink(pw: string) { const e = parseEnvelope(await ask<string>(r => N.readSync(r))), u = await derive(pw, e.kdf, kdf), shared = await unseal(e, u); this.u = u; this.pw = pw; this.doc = merge(this.doc, shared); await this.save(); await this.syncNow() }
}
export const vault = new Vault()

/** Chi parla SSH: qui Mosh si apre come SSH normale, con gli stessi dati. */
const ssh = (s: Session) => s.kind === 'ssh' || s.kind === 'sftp' || s.kind === 'mosh'
/** Strada fino al server: ponti SSH dal primo da raggiungere, identità note e VPN. Per SSH l'ultimo della catena è il server stesso. */
export function route(s: Session) {
  const chain = [s]; while (chain[0].jumpId) { const j = vault.get<Session>(chain[0].jumpId); if (!j || j.kind !== 'ssh') throw new Error(tr`Il server ponte non esiste più`); if (chain.includes(j) || chain.length > 5) throw new Error(tr`I server ponte formano un giro infinito`); chain.unshift(j) }
  const known: Record<string, string> = {}, know = (id: string, label: string) => { const k = vault.get<HostKey>(id); if (k) known[label] = k.fingerprint }, vpnId = chain[0].vpnId || s.vpnId; if (!ssh(s)) { chain.pop(); const l = `${s.kind}:${s.host}:${s.port}`; know(l, l) } for (const h of chain) know(`hk:${h.host}:${h.port}`, `${h.host}:${h.port}`)
  let vpn; if (vpnId) { const v = vault.get<Vpn>(vpnId); if (!v) throw new Error(tr`La VPN scelta non esiste più: modificala nella sessione`); const w = v.kind === 'wireguard' ? parseWg(v.config) : undefined; vpn = { name: v.name, wireguard: !!w, always: !!v.always, dns: !!w?.dns.length, conf: w ? engineConf(w) : v.config, user: v.user ?? '', password: v.password ?? '' } }
  return { known, vpn, hops: chain.map(h => { if (h.auth === 'agent') throw new Error(tr`"${h.name}" usa l'agente SSH del PC: sul telefono serve una password o una chiave`); const k = h.auth === 'key' ? vault.get<SshKey>(h.keyId) : undefined; if (h.auth === 'key' && !k) throw new Error(tr`Manca la chiave di "${h.name}"`); if (k && /^PuTTY-User-Key/.test(k.privateKey) === false && !/PRIVATE KEY/.test(k.privateKey)) throw new Error(tr`Formato della chiave non riconosciuto`); return { host: h.host, port: h.port, user: h.user, name: h.name, legacy: !!h.legacy, password: h.password, key: k?.privateKey, passphrase: k?.passphrase } }) }
}
export const shellRoute = (s: Session) => ({ ...route(s), kind: s.kind, ...s.kind === 'telnet' ? { host: s.host, port: s.port, user: s.user, password: s.password } : {} })
export const filesRoute = (s: Session, user = s.user, password = s.password) => s.kind === 'ftp' || s.kind === 's3' ? { ...route(s), kind: s.kind, name: s.name, host: s.host, port: s.port, user: user || (s.kind === 'ftp' ? 'anonymous' : ''), password: password ?? (s.kind === 'ftp' && !user ? 'anonymous@' : ''), tls: s.tls, region: s.region, bucket: s.bucket } : { ...route(s), kind: 'sftp' }

/** Canale di un desktop remoto. In salita passa dal ponte nativo, in discesa da richieste interne all'app. */
export function deskChannel(id: string, s: Session) {
  const to = JSON.stringify({ ...route(s), host: s.host, port: s.port, legacy: !!s.legacy }); let n = 0, open = true
  return {
    async dial(hello: Uint8Array) { const a = await ask<{ answer: string; chain: string[] }>(r => N.rdpOpen(r, id, JSON.stringify({ ...JSON.parse(to), hello: b64(hello) }))); return { answer: unb64(a.answer), chain: a.chain.map(unb64) } },
    raw: () => ask<boolean>(r => N.vncOpen(r, id, to)),
    async read() { const r = await fetch(`/rdp/${id}?${n++}`, { cache: 'no-store' }); return r.ok ? new Uint8Array(await r.arrayBuffer()) : new Uint8Array(0) },
    write(d: Uint8Array) { N.rdpWrite(id, b64(d)) }, close() { if (open) { open = false; N.rdpClose(id) } },
  }
}
