import type { Doc, Group, HostKey, Item, Session, SshKey, Vpn } from '../shared/types'
import { setLang, tr } from '../shared/i18n'
import { TESTI } from '../shared/testi'
import { engineConf, parseWg } from '../shared/wg'
import { known, printOf, twin } from '../shared/identita'
import { tinta } from '../shared/colori'
import { b64, derive, deriveRaw, kdfId, merge, parseEnvelope, same, seal, tombstone, unb64, unseal, Unlocked, withKey, WrongPassword, Kdf, type KdfParams } from '../shared/vault'
import { failed, mac, type Out, wakeFrom } from '../shared/pannelli'
import TMUX from '../shared/tmux.sh'

interface Nativo {
  load(r: string): void; save(r: string, t: string): void; kdf(r: string, pw: string, salt: string, n: number, rr: number, p: number): void; pick(r: string): void; syncName(): string; readSync(r: string): void; writeSync(r: string, t: string): void
  typing(on: boolean): void; keyboard(on: boolean): void; paste(): string; copy(t: string): void; leave(): void; screenshots(on: boolean): void; screenshotsOn(): boolean
  rdpOpen(r: string, id: string, json: string): void; rdpWrite(id: string, d: string): void; rdpClose(id: string): void
  vncOpen(r: string, id: string, json: string): void; openUrl(u: string): boolean; words(json: string): void
  filesOpen(r: string, id: string, json: string): void; filesDo(r: string, id: string, op: string, a: string, b: string): void; filesGet(r: string, id: string, path: string, name: string, size: string): void; filesPut(r: string, id: string, dir: string): void; filesStop(id: string): void; filesClose(id: string): void
  connect(id: string, json: string, c: number, r: number): void; answer(k: string, v: string): void; write(id: string, d: string): void; resize(id: string, c: number, r: number): void; close(id: string): void
  exec(r: string, id: string, script: string, secs: number): void; far(r: string, id: string, json: string, script: string, secs: number): void; wake(r: string, mac: string, host: string): void; watch(key: string, id: string, cmd: string, stdin: string): void; unwatch(key: string): void
  lockMinutes(): number; lockMinutesSet(n: number): void; version(): string
  /** Aggiornamenti dell'app. */ updates(): boolean; updateLook(r: string): void; updateRun(r: string): void
  /** Perché l'impronta non si può usare. Vuoto = si può. */ fingerWhy(): '' | 'vecchio' | 'manca' | 'nessuna' | 'riprova'; fingerAdd(): void; fingerState(kdf: string): Finger; fingerOn(r: string, key: string, kdf: string): void; fingerOpen(r: string, kdf: string): void; fingerTyped(kdf: string): void; fingerOff(): void
}
/** Sblocco con l'impronta. "vecchio" = la password principale è cambiata, "scaduto" = sono passati 30 giorni: tutti e due tornano a posto scrivendo la password. */
export type Finger = 'no' | 'spento' | 'acceso' | 'vecchio' | 'scaduto'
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
  /** Cambia a ogni blocco e sblocco: un lavoro cominciato prima non deve toccare l'archivio di adesso. */
  private era = 0
  state: 'carica' | 'nuovo' | 'bloccato' | 'aperto' = 'carica'; sync: 'ok' | 'errore' | 'password' | 'lavoro' = 'lavoro'; message = ''
  changed: () => void = () => { }
  finger: Finger = 'no'
  /** L'impronta si chiede da sola una volta per blocco, e mai dopo un blocco voluto dall'utente. */
  offer = true
  look() { this.finger = this.text ? N.fingerState(kdfId(parseEnvelope(this.text).kdf)) : 'no' }
  async init() { this.text = await ask<string | null>(r => N.load(r)); this.look(); this.state = this.text ? 'bloccato' : 'nuovo'; this.changed() }
  /** La password è stata appena scritta: i 30 giorni ripartono, e se era cambiata lo sblocco con l'impronta passa a quella nuova. */
  private async typed(raw: Uint8Array, k: KdfParams) {
    this.look(); if (this.finger === 'vecchio') await ask(r => N.fingerOn(r, b64(raw), kdfId(k))).catch(() => { }); else if (this.finger === 'acceso' || this.finger === 'scaduto') N.fingerTyped(kdfId(k)); this.look(); this.changed()
  }
  async fingerOn(pw: string) { const e = parseEnvelope(this.text!), raw = await deriveRaw(pw, e.kdf, kdf); await unseal(e, await withKey(raw, e.kdf)); try { await ask(r => N.fingerOn(r, b64(raw), kdfId(e.kdf))) } finally { this.look(); this.changed() } }
  fingerOff() { N.fingerOff(); this.look(); this.changed() }
  /** Falso = l'utente ha annullato. */
  async unlockFinger() { const e = parseEnvelope(this.text!); try { const raw = await ask<string | null>(r => N.fingerOpen(r, kdfId(e.kdf))); if (!raw) return false; const u = await withKey(unb64(raw), e.kdf); this.enter(await unseal(e, u), u, ''); return true } finally { this.look(); this.changed() } }
  /** `pw` vuota = aperto con l'impronta. */
  private enter(doc: Doc, u: Unlocked, pw: string) { this.era++; this.doc = doc; this.u = u; this.pw = pw; this.state = 'aperto'; this.changed(); void this.syncNow() }
  async adopt(pw: string) {
    if (!N.syncName() || !this.picked) { const name = await ask<string | null>(r => N.pick(r)); if (!name) return; this.picked = true }
    let t: string; try { t = await ask<string>(r => N.readSync(r)); parseEnvelope(t) } catch (e) { this.picked = false; throw e }
    const e = parseEnvelope(t), u = await derive(pw, e.kdf, kdf); const doc = await unseal(e, u); await this.save(doc, u); this.era++; this.doc = doc; this.u = u; this.pw = pw; this.state = 'aperto'; this.sync = 'ok'; this.look(); this.changed()
  }
  picked = false
  async repick() { const name = await ask<string | null>(r => N.pick(r)); if (name) await this.syncNow() }
  async unlock(pw: string) { const e = parseEnvelope(this.text!), raw = await deriveRaw(pw, e.kdf, kdf), u = await withKey(raw, e.kdf); this.enter(await unseal(e, u), u, pw); void this.typed(raw, e.kdf) }
  /** `hand` = lo ha chiesto l'utente. */
  lock(hand = false) { if (this.state !== 'aperto') return; this.offer = !hand; this.look(); this.era++; this.u = null; this.pw = ''; this.doc = { items: [] }; this.state = 'bloccato'; this.changed() }
  private async save(doc: Doc, u: Unlocked) { const t = await seal(doc, u); await ask(r => N.save(r, t)); this.text = t }
  items<T extends Item>(type: T['type']) { return this.doc.items.filter(i => i.type === type && !i.deleted) as T[] }
  get<T extends Item>(id?: string) { return this.doc.items.find(i => i.id === id && !i.deleted) as T | undefined }
  async put(it: Item) { const old = this.doc.items.find(i => i.id === it.id); it = { ...it, updatedAt: Math.max(Date.now(), (old?.updatedAt ?? 0) + 1) }; await this.change(it, old) }
  async remove(id: string) { const it = this.get(id); if (!it) return; await this.change(tombstone(it), it) }
  /** Si vede subito; se il telefono non riesce a salvare torna com'era e chi ha chiesto lo sa. */
  private async change(now: Item, old?: Item) {
    const era = this.era, swap = (x?: Item) => { this.doc = { items: this.doc.items.filter(i => i.id !== now.id).concat(x ?? []) }; this.changed() }; swap(now)
    try { await this.serial(async () => { if (era !== this.era) throw new Error(tr`Plancia è bloccata`); await this.save(this.doc, this.u!) }, true) } catch (e) { if (era === this.era && this.doc.items.includes(now)) swap(old); throw e } void this.syncNow()
  }
  private serial(f: () => Promise<void>, always = false) { const p = this.queue.then(() => this.u || always ? f() : undefined); this.queue = p.catch(() => { }); return p }
  syncNow() { return this.serial(() => this.doSync()) }
  private async doSync() {
    const era = this.era, off = () => era !== this.era; this.sync = 'lavoro'; this.changed()
    try {
      const e = parseEnvelope(await ask<string>(r => N.readSync(r))); if (off()) return
      let shared: Doc, u = this.u!
      if (kdfId(e.kdf) === kdfId(u.kdf)) shared = await unseal(e, u)
      // Aperto con l'impronta: la password qui non c'è, va scritta.
      else if (!this.pw) throw new WrongPassword()
      // Password cambiata sul PC: con quella nuova il telefono adotta anche la nuova chiave.
      else { u = await derive(this.pw, e.kdf, kdf); shared = await unseal(e, u) }
      if (off()) return
      const was = this.doc, m = merge(was, shared); if (u !== this.u || !same(m, was)) { await this.save(m, u); if (off()) return; this.u = u } this.doc = this.doc === was ? m : merge(this.doc, m)
      if (!same(m, shared)) { const t = await seal(m, u); if (off()) return; await ask(r => N.writeSync(r, t)) }
      this.sync = 'ok'; this.message = ''
    } catch (x: any) { if (off()) return; this.sync = x instanceof WrongPassword ? 'password' : 'errore'; this.message = x instanceof WrongPassword ? tr`La password principale è cambiata sul PC.` : x.message }
    this.changed()
  }
  /** Dopo un cambio password sul PC. */
  async relink(pw: string) {
    const era = this.era; await this.serial(async () => {
      const e = parseEnvelope(await ask<string>(r => N.readSync(r))), raw = await deriveRaw(pw, e.kdf, kdf), u = await withKey(raw, e.kdf), shared = await unseal(e, u); if (era !== this.era) return
      const was = this.doc, m = merge(was, shared); await this.save(m, u); if (era !== this.era) return; this.u = u; this.pw = pw; this.doc = this.doc === was ? m : merge(this.doc, m); void this.typed(raw, e.kdf)
    }); await this.syncNow()
  }
}
export const vault = new Vault()
/** Colore del gruppo di un server, pronto come stile. */
export const hue = (s: { folder: string }) => { const c = tinta(Object.fromEntries(vault.items<Group>('gruppo').filter(g => g.color).map(g => [g.path, g.color!])), s.folder); return c ? { '--g': c } as any : undefined }

/** Chi parla SSH: qui Mosh si apre come SSH normale, con gli stessi dati. */
const ssh = (s: Session) => s.kind === 'ssh' || s.kind === 'sftp' || s.kind === 'mosh'
/** Come la parte Java chiama un server quando chiede della sua identità. */
const labelOf = (h: Session) => (ssh(h) ? '' : h.kind + ':') + `${h.host}:${h.port}`
const prints = printOf(id => vault.get<HostKey>(id))
/** Identità già accettata per questa sessione. */
export const accepted = (s: Session) => known(vault.items<Session>('session'), prints, s)
export const lookalike = (s: Session, now: string) => twin(vault.items<Session>('session'), prints, s, now)
/** Il server di questa strada (l'ultimo o un ponte) di cui parla la parte Java. */
export function hopOf(s: Session, label: string): Session { for (let h: Session | undefined = s, n = 0; h && n < 7; h = h.jumpId ? vault.get<Session>(h.jumpId) : undefined, n++) if (labelOf(h) === label) return h; return s }
/** Strada fino al server: ponti SSH dal primo da raggiungere, identità note e VPN. Per SSH l'ultimo della catena è il server stesso. */
export function route(s: Session) {
  const chain = [s]; while (chain[0].jumpId) { const j = vault.get<Session>(chain[0].jumpId); if (!j || j.kind !== 'ssh') throw new Error(tr`Il server ponte non esiste più`); if (chain.includes(j) || chain.length > 5) throw new Error(tr`I server ponte formano un giro infinito`); chain.unshift(j) }
  const seen: Record<string, string> = {}, vpnId = chain[0].vpnId || s.vpnId; for (const h of chain) { const k = accepted(h); if (k) seen[labelOf(h)] = k } if (!ssh(s)) chain.pop()
  let vpn; if (vpnId) { const v = vault.get<Vpn>(vpnId); if (!v) throw new Error(tr`La VPN scelta non esiste più: modificala nella sessione`); const w = v.kind === 'wireguard' ? parseWg(v.config) : undefined; vpn = { id: v.id, name: v.name, wireguard: !!w, always: !!v.always, dns: !!w?.dns.length, conf: w ? engineConf(w) : v.config, user: v.user ?? '', password: v.password ?? '' } }
  return { known: seen, vpn, hops: chain.map(h => { if (h.auth === 'agent') throw new Error(tr`"${h.name}" usa l'agente SSH del PC: sul telefono serve una password o una chiave`); const k = h.auth === 'key' ? vault.get<SshKey>(h.keyId) : undefined; if (h.auth === 'key' && !k) throw new Error(tr`Manca la chiave di "${h.name}"`); if (k && /^PuTTY-User-Key/.test(k.privateKey) === false && !/PRIVATE KEY/.test(k.privateKey)) throw new Error(tr`Formato della chiave non riconosciuto`); return { host: h.host, port: h.port, user: h.user, name: h.name, legacy: !!h.legacy, password: h.password, key: k?.privateKey, passphrase: k?.passphrase } }) }
}
/** Il comando che riapre la sessione tmux di questa scheda: lo stesso di src-tauri/src/term.rs. */
const tmux = (id: string) => `sh -c '${TMUX.replaceAll('\r', '')}' plancia p${id.replace(/[^a-z0-9]/gi, '').slice(0, 12)} '${tr`tmux non è installato su questo server: se cade la linea il lavoro non si può riprendere`.replaceAll("'", "'\\''")}'`
/** `run` = terminale che parte da un comando, per esempio dentro un container. */
export const shellRoute = (s: Session, id: string, run?: string) => ({ ...route(s), kind: s.kind, ...s.kind === 'telnet' ? { host: s.host, port: s.port, user: s.user, password: s.password } : run ? { run } : s.tmux ? { run: tmux(id) } : {} })
/** Server a cui ci si collega solo per un comando: chi chiede della loro identità li trova qui. */
export const far = new Map<string, Session>()
/** Accende una macchina spenta. Il segnale non esce dalla sua rete: con un server ponte lo manda lui. */
export async function wake(s: Session) {
  const m = mac(s.mac ?? ''); if (!m) throw new Error(tr`Scrivi l'indirizzo MAC nella sessione`); if (!s.jumpId) return void await ask(r => N.wake(r, m, s.host))
  const j = vault.get<Session>(s.jumpId); if (!j) throw new Error(tr`Il server ponte non esiste più`); const id = crypto.randomUUID(); far.set(id, j)
  try { const e = failed(await ask<Out>(r => N.far(r, id, JSON.stringify(route({ ...j, vpnId: j.vpnId || s.vpnId })), wakeFrom(m), 30))); if (e) throw new Error(tr`${j.name} non è riuscito a mandare il segnale: ${e}`) } finally { far.delete(id) }
}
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
