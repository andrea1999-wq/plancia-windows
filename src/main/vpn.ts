import { ChildProcess, execFile, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import * as dns from 'node:dns/promises'
import * as fs from 'node:fs'
import * as net from 'node:net'
import * as path from 'node:path'
import type { Vpn, VpnState } from '../shared/types'
import type { Ask } from './ssh'
import type { Store } from './store'
import { parseWg, Wg, wireproxyConf } from './vpnconf'
import { tr } from '../shared/i18n'

const win32 = process.platform === 'win32', wait = (ms: number) => new Promise<void>(r => setTimeout(r, ms))
export const OPENVPN = path.join(process.env.ProgramFiles ?? 'C:\\Program Files', 'OpenVPN', 'bin', 'openvpn.exe')
/** Il programma OpenVPN ufficiale, se c'è. */
export const openvpn = () => (win32 ? [OPENVPN] : ['/usr/sbin/openvpn', '/usr/bin/openvpn', '/usr/local/sbin/openvpn']).find(f => fs.existsSync(f))
interface Running { kill: () => void; ended: Promise<string>; /** Collegati: i file letti all'avvio non servono più. */ ready?: () => void }
const freePort = () => new Promise<number>((ok, no) => { const s = net.createServer(); s.once('error', no); s.listen(0, '127.0.0.1', () => { const p = (s.address() as net.AddressInfo).port; s.close(() => ok(p)) }) })

/** Una VPN accesa. dial assente = la rete è raggiungibile da tutto il PC (OpenVPN). */
interface Engine { dial?: (host: string, port: number) => Promise<net.Socket>; stop: () => void; ended: Promise<string> }
export interface VpnUse { dial?: Engine['dial']; release: () => void }
interface Live { state: VpnState; engine?: Promise<Engine>; uses: number; manual: boolean; idle?: NodeJS.Timeout; run: number }

/** Accende le VPN quando servono e le spegne quando nessuno le usa più. */
export class Vpns {
  private live = new Map<string, Live>()
  constructor(private o: { dir: string; store: Store; changed: () => void; wireproxy: string; openvpn?: (conf: string, args: string[], stdin: string) => Promise<Running>; linger?: number; patience?: number }) { }
  private at(id: string) { let l = this.live.get(id); if (!l) this.live.set(id, l = { state: { state: 'spenta', uses: 0 }, uses: 0, manual: false, run: 0 }); return l }
  state(id: string): VpnState { return this.live.get(id)?.state ?? { state: 'spenta', uses: 0 } }
  get active() { return [...this.live.values()].filter(l => l.engine).length }
  private set(l: Live, s: Partial<VpnState>) { l.state = { ...l.state, message: undefined, ...s, uses: l.uses }; this.o.changed() }

  private engine(id: string, ask: Ask): Promise<Engine> {
    const l = this.at(id); clearTimeout(l.idle); if (l.engine) return l.engine
    const v = this.o.store.get<Vpn>(id); if (!v || v.type !== 'vpn') return Promise.reject(new Error(tr`La VPN scelta non esiste più: modificala nella sessione`))
    const run = ++l.run; this.set(l, { state: 'apre' })
    const p = l.engine = (v.kind === 'wireguard' ? this.wireguard(v) : this.openvpn(v, ask)).then(e => {
      if (l.run !== run) { e.stop(); throw new Error(tr`Annullato`) }
      this.set(l, { state: 'accesa' }); void e.ended.then(m => { if (l.run === run && l.engine === p) { l.engine = undefined; l.manual = false; this.set(l, m ? { state: 'errore', message: m } : { state: 'spenta' }) } }); return e
    }).catch(e => { if (l.run === run) { l.engine = undefined; l.manual = false; this.set(l, e.message === tr`Annullato` ? { state: 'spenta' } : { state: 'errore', message: e.message }) } throw e.message === tr`Annullato` ? e : new Error(tr`VPN ${v.name}: ${e.message}`) })
    return p
  }
  async use(id: string, ask: Ask): Promise<VpnUse> {
    const l = this.at(id); l.uses++; let done = false
    const release = () => { if (done) return; done = true; l.uses--; this.set(l, { state: l.state.state, message: l.state.message }); this.rest(id) }
    try { const e = await this.engine(id, ask); this.set(l, { state: 'accesa' }); return { dial: e.dial, release } } catch (e) { release(); throw e }
  }
  private rest(id: string) { const l = this.at(id); clearTimeout(l.idle); if (!l.uses && !l.manual && l.engine) l.idle = setTimeout(() => { if (!l.uses && !l.manual) this.stop(id) }, this.o.linger ?? 10000) }
  async start(id: string, ask: Ask) { this.at(id).manual = true; await this.engine(id, ask) }
  stop(id: string) { const l = this.live.get(id); if (!l) return; clearTimeout(l.idle); l.manual = false; l.run++; const e = l.engine; l.engine = undefined; void e?.then(x => x.stop(), () => { }); this.set(l, { state: 'spenta' }) }
  stopAll() { for (const id of this.live.keys()) this.stop(id) }

  // ---------- WireGuard ----------
  private async wireguard(v: Vpn): Promise<Engine> {
    const w = parseWg(v.config), port = await freePort(), info = await freePort(), user = randomBytes(9).toString('hex'), password = randomBytes(24).toString('hex'), conf = this.temp(wireproxyConf(w, { port, user, password }))
    let kid: ChildProcess, out = ''; try { kid = spawn(this.o.wireproxy, ['-c', conf, '-i', `127.0.0.1:${info}`], { stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true }) } catch (e) { fs.rmSync(conf, { force: true }); throw e }
    for (const s of [kid.stdout!, kid.stderr!]) s.on('data', d => { out = (out + d).slice(-4000) })
    const mark = this.mark(kid.pid), dead = new Promise<string>(r => { kid.once('error', e => r(tr`wireproxy non parte (${e.message})`)); kid.once('exit', () => r(tr`si è chiusa da sola`)) }), stop = () => { kid.kill() }; let over = false; void dead.then(() => { over = true; mark() })
    try {
      for (let i = 0; ; i++) { if (over) throw new Error(/lookup|no such host/i.test(out) ? tr`nome del server non trovato` : tr`configurazione rifiutata`); if (await probe(port)) break; if (i > 100) throw new Error(tr`non parte`); await wait(100) }
    } catch (e) { stop(); throw e } finally { fs.rmSync(conf, { force: true }) }
    const linked = async () => { try { return /last_handshake_time_sec=[1-9]/.test(await (await fetch(`http://127.0.0.1:${info}/metrics`, { signal: AbortSignal.timeout(2000) })).text()) } catch { return false } }
    return { stop, ended: dead, dial: (host, p) => this.through(w, { port, user, password }, host, p, linked) }
  }
  private async through(w: Wg, o: { port: number; user: string; password: string }, host: string, port: number, linked: () => Promise<boolean>) {
    // Senza DNS nel profilo i nomi si risolvono dal PC.
    if (!net.isIP(host) && !w.dns.length) host = (await dns.lookup(host).catch(() => { throw new Error(tr`Nome non trovato: ${host}`) })).address
    try { return await socksDial(o, host, port, 20000) } catch (e: any) { throw new Error(await linked() ? tr`${host}:${port} non risponde attraverso la VPN` : tr`La VPN non si collega: controlla che il server WireGuard sia raggiungibile e che il profilo sia ancora valido`) }
  }

  // ---------- OpenVPN ----------
  private async openvpn(v: Vpn, ask: Ask): Promise<Engine> {
    if (!this.o.openvpn && !openvpn()) throw new Error(tr`manca il programma OpenVPN: installalo dalla finestra VPN`)
    const port = await freePort(), secret = randomBytes(24).toString('hex'), conf = this.temp(v.config)
    const args = ['--config', conf, '--script-security', '1', '--auth-retry', 'none', '--management', '127.0.0.1', String(port), 'stdin', '--management-query-passwords', '--management-hold', '--management-signal', '--verb', '3', ...v.split ? ['--pull-filter', 'ignore', 'redirect-gateway'] : []]
    let proc: Running | undefined, k: net.Socket | undefined, over = '', gone = false
    try {
      proc = await (this.o.openvpn ?? (win32 ? service : elevated))(conf, args, secret + '\n'); void proc.ended.then(m => { gone = true; over ||= m })
      for (let i = 0; !k; i++) { if (gone) throw new Error(over || tr`OpenVPN rifiuta il profilo`); k = await connect(port).catch(() => undefined); if (!k) { if (i > (win32 || this.o.openvpn ? 100 : 1800)) throw new Error(tr`OpenVPN non risponde`); await wait(100) } }
    } catch (e) { proc?.kill(); throw e } finally { fs.rmSync(conf, { force: true }); proc?.ready?.() }
    const s = k, p = proc, q = (t: string) => { if (/[\r\n]/.test(t)) throw new Error(tr`Password con caratteri non validi`); return `"${t.replace(/[\\"]/g, '\\$&')}"` }
    // Un comando alla volta, aspettando la risposta: su Windows due righe di fila a volte arrivano a OpenVPN come la prima ripetuta. Senza risposta si ripete una volta.
    const line: string[] = []; let turn: { c: string; again: boolean; t: NodeJS.Timeout } | undefined
    const send = (c: string, again: boolean) => { turn = { c, again, t: setTimeout(() => { turn = undefined; if (again) send(c, false); else next() }, 1500) }; if (!s.destroyed) s.write(c + '\n') }, next = () => { if (!turn && line.length) send(line.shift()!, true) }, say = (c: string) => { line.push(c); next() }
    const reply = (l: string) => { const what = turn && /^(username|password) /.exec(turn.c)?.[1]; if (!turn || (l.startsWith('SUCCESS:') && what && !l.includes(`${what} entered`))) return; clearTimeout(turn.t); turn = undefined; next() }, quiet = () => { line.length = 0; clearTimeout(turn?.t); turn = undefined }
    let mark = () => { }, end!: (m: string) => void; const ended = new Promise<string>(r => { end = r }), stop = () => { if (!s.destroyed) { quiet(); s.write('signal SIGTERM\n'); setTimeout(() => { s.destroy(); p.kill() }, 3000).unref() } }
    void ended.then(() => { quiet(); mark() }); void p.ended.then(m => end(over || m)); s.on('error', () => { }); s.on('close', () => setTimeout(() => end(over || tr`si è chiusa da sola`), 200))
    await new Promise<void>((ok, no) => {
      let slow: NodeJS.Timeout, buf = '', cr: { user: string; state: string; text: string } | undefined, settled = false; const arm = () => { clearTimeout(slow); if (!settled) slow = setTimeout(() => fail(tr`il server OpenVPN non risponde`), this.o.patience ?? 45000) }
      const fail = (m: string) => { settled = true; clearTimeout(slow); over ||= m; no(new Error(m)); stop() }; arm(); void ended.then(m => fail(m || tr`si è chiusa da sola`))
      const pass = async (line: string) => {
        const need = /^Need '([^']+)' (username\/password|password)(?: SC:(\d),(.*))?/.exec(line)
        if (/^Verification Failed/.test(line)) { const c = /CRV1:[^:]*:([^:]*):([^:]*):(.*?)'?\]?$/.exec(line); if (c) { cr = { state: c[1], user: Buffer.from(c[2], 'base64').toString(), text: c[3] }; return } return fail(/Private Key/.test(line) ? tr`password della chiave errata` : tr`utente o password errati`) }
        if (!need) return; const [, what, kind, , sc] = need; clearTimeout(slow) // mentre l'utente scrive non si conta il tempo
        if (kind === 'password') { const a = await ask({ title: tr`VPN ${v.name}: password della chiave`, fields: [{ label: tr`Password`, secret: true }], ok: tr`Continua` }); if (!a) return fail(tr`Annullato`); return say(`password ${q(what)} ${q(a[0])}`) }
        if (cr) { const c = cr; cr = undefined; const a = await ask({ title: `VPN ${v.name}`, text: c.text, fields: [{ label: tr`Risposta`, secret: false }], ok: tr`Continua` }); if (!a) return fail(tr`Annullato`); say(`username ${q(what)} ${q(c.user)}`); return say(`password ${q(what)} ${q(`CRV1::${c.state}::${a[0]}`)}`) }
        const f = [...v.user ? [] : [{ label: tr`Utente`, secret: false }], ...v.password ? [] : [{ label: tr`Password`, secret: true }], ...sc ? [{ label: sc, secret: false }] : []], a = f.length ? await ask({ title: tr`Accesso alla VPN ${v.name}`, fields: f, ok: tr`Collegati` }) : []; if (!a) return fail(tr`Annullato`)
        const user = v.user || a.shift()!, pw = v.password || a.shift()!; say(`username ${q(what)} ${q(user)}`); say(`password ${q(what)} ${q(sc ? `SCRV1:${Buffer.from(pw).toString('base64')}:${Buffer.from(a[0]).toString('base64')}` : pw)}`)
      }
      s.on('data', d => {
        buf += d.toString('utf8'); if (buf.startsWith('ENTER PASSWORD:')) { buf = buf.slice(15); say(secret); say('state on'); say('pid'); say('hold release') }
        for (let i; (i = buf.indexOf('\n')) >= 0;) {
          const l = buf.slice(0, i).trim(); buf = buf.slice(i + 1); if (/^(SUCCESS|ERROR):/.test(l)) reply(l)
          if (l.startsWith('SUCCESS: pid=')) mark = this.mark(Number(l.slice(13))); else if (l.startsWith('>HOLD:')) say('hold release'); else if (l.startsWith('>PASSWORD:')) pass(l.slice(10)).then(arm, e => fail(e.message))
          else if (l.startsWith('>FATAL:')) fail(l.slice(7).slice(0, 200)); else if (l.startsWith('>STATE:')) { const [, st, why] = l.slice(7).split(','); if (st === 'CONNECTED') { if (why === 'ERROR') return fail(tr`collegata, ma il PC non ha accettato le rotte`); settled = true; clearTimeout(slow); ok() } else if (st === 'EXITING') over ||= /auth/i.test(why) ? tr`utente o password errati` : ''; else if (st === 'RECONNECTING' && /auth/i.test(why)) fail(tr`utente o password errati`) }
        }
      })
    })
    return { stop, ended }
  }

  // ---------- file e processi lasciati indietro ----------
  private temp(text: string) { const f = path.join(this.o.dir, `vpn-${randomBytes(6).toString('hex')}.conf`); fs.writeFileSync(f, text, { mode: 0o600, flag: 'wx' }); return f }
  private mark(pid?: number) { const f = path.join(this.o.dir, `vpn-${pid}.pid`); if (pid) fs.writeFileSync(f, ''); return () => fs.rmSync(f, { force: true }) }
  /** Dopo una chiusura brusca: via i file e i processi VPN rimasti. */
  static clean(dir: string) {
    for (const f of fs.readdirSync(dir)) {
      if (/^vpn-[0-9a-f]{12}\.(conf|gestione)$/.test(f)) fs.rmSync(path.join(dir, f), { force: true }); const pid = /^vpn-(\d+)\.pid$/.exec(f)?.[1]; if (!pid) continue; fs.rmSync(path.join(dir, f), { force: true })
      if (win32) execFile('tasklist', ['/FI', `PID eq ${pid}`, '/FO', 'CSV', '/NH'], { windowsHide: true }, (_e, o) => { if (/^"(wireproxy|openvpn)\.exe"/i.test(o.trim())) try { process.kill(Number(pid)) } catch { /* già chiuso */ } })
      else try { if (/wireproxy|openvpn/.test(fs.readFileSync(`/proc/${pid}/comm`, 'utf8'))) process.kill(Number(pid)) } catch { /* già chiuso */ }
    }
  }
}

const connect = (port: number) => new Promise<net.Socket>((ok, no) => { const s = net.connect(port, '127.0.0.1'); s.once('error', no); s.once('connect', () => { s.off('error', no); ok(s) }) })
const probe = (port: number) => connect(port).then(s => { s.destroy(); return true }, () => false)

/** Cliente SOCKS5 con utente e password: restituisce il canale già collegato a destinazione. */
export function socksDial(o: { port: number; user: string; password: string }, host: string, port: number, ms: number): Promise<net.Socket> {
  return new Promise((ok, no) => {
    const s = net.connect({ port: o.port, host: '127.0.0.1', noDelay: true }); let b = Buffer.alloc(0), step = 0; const t = setTimeout(() => fail(tr`tempo scaduto`), ms)
    const fail = (m: string) => { clearTimeout(t); s.destroy(); no(new Error(m)) }, shut = () => fail('chiuso'), bad = (e: Error) => fail(e.message)
    const str = (v: string) => { const x = Buffer.from(v); return Buffer.concat([Buffer.from([x.length]), x]) }
    const on = (d: Buffer) => {
      b = Buffer.concat([b, d])
      if (step === 0 && b.length >= 2) { if (b[0] !== 5 || b[1] !== 2) return fail('proxy inatteso'); b = b.subarray(2); step = 1; s.write(Buffer.concat([Buffer.from([1]), str(o.user), str(o.password)])) }
      if (step === 1 && b.length >= 2) { if (b[1]) return fail('proxy: accesso rifiutato'); b = b.subarray(2); step = 2; const v4 = net.isIPv4(host), a = v4 ? Buffer.from([1, ...host.split('.').map(Number)]) : net.isIPv6(host) ? Buffer.concat([Buffer.from([4]), v6(host)]) : Buffer.concat([Buffer.from([3]), str(host)]); s.write(Buffer.concat([Buffer.from([5, 1, 0]), a, Buffer.from([port >> 8, port & 255])])) }
      if (step === 2 && b.length >= 5) { const n = b[3] === 1 ? 10 : b[3] === 4 ? 22 : 7 + b[4]; if (b[1]) return fail('destinazione non raggiunta'); if (b.length < n) return; clearTimeout(t); s.off('data', on); s.off('close', shut); s.off('error', bad); s.pause(); if (b.length > n) s.unshift(b.subarray(n)); ok(s) }
    }
    s.on('data', on); s.once('close', shut); s.once('error', bad); s.once('connect', () => s.write(Buffer.from([5, 1, 2])))
  })
}
const v6 = (h: string) => { h = h.replace(/(\d+)\.(\d+)\.(\d+)\.(\d+)$/, (_m, a, b, c, d) => `${(+a << 8 | +b).toString(16)}:${(+c << 8 | +d).toString(16)}`); const [l, r] = h.split('::'), x = l ? l.split(':') : [], y = r ? r.split(':') : [], g = r === undefined ? x : [...x, ...Array(8 - x.length - y.length).fill('0'), ...y]; return Buffer.from(g.flatMap(v => { const n = parseInt(v, 16); return [n >> 8, n & 255] })) }

/** Fa partire OpenVPN dal suo servizio di Windows: Plancia non ha bisogno dei diritti di amministratore. */
function service(conf: string, args: string[], stdin: string): Promise<Running> {
  return new Promise((ok, no) => {
    const quote = (a: string) => /^[\w.:\\-]+$/.test(a) ? a : `"${a}"`, pipe = net.connect('\\\\.\\pipe\\openvpn\\service'); let pid = 0, end!: (m: string) => void; const ended = new Promise<string>(r => { end = r })
    const t = setTimeout(() => { pipe.destroy(); no(new Error(tr`il servizio OpenVPN non risponde`)) }, 15000)
    pipe.once('connect', () => pipe.write(Buffer.from([path.dirname(conf), args.map(quote).join(' '), stdin].join('\0') + '\0', 'utf16le')))
    pipe.on('error', (e: any) => { clearTimeout(t); no(new Error(e.code === 'ENOENT' ? tr`il servizio "OpenVPN Interactive Service" non è attivo` : tr`servizio OpenVPN: ${e.message}`)); end('') })
    pipe.on('data', d => {
      const [code, second, ...rest] = d.toString('utf16le').replace(/\0+$/, '').split('\n'), n = parseInt(code, 16); clearTimeout(t)
      if (!n && !pid) { pid = parseInt(second, 16); return ok({ ended, kill: () => { try { process.kill(pid) } catch { /* già chiuso */ } } }) }
      const m = rest.join(' ') || second; if (pid) return end(tr`OpenVPN si è fermato: controlla il profilo`)
      no(new Error(/OpenVPN Administrators|admin approval/i.test(d.toString('utf16le')) ? tr`il tuo utente Windows non può usare profili suoi: aggiungilo al gruppo "OpenVPN Administrators", poi esci e rientra in Windows` : tr`servizio OpenVPN: ${m}`)); pipe.destroy()
    })
  })
}

/** Linux: OpenVPN chiede i permessi con la finestra di sistema (pkexec). Senza terminale non legge la password di gestione da stdin: passa da un file che sparisce appena è partito. */
export async function elevated(conf: string, args: string[], stdin: string, program = openvpn()!): Promise<Running> {
  const f = conf.replace(/\.conf$/, '.gestione'); fs.writeFileSync(f, stdin, { mode: 0o600, flag: 'wx' }); const ready = () => fs.rmSync(f, { force: true })
  // Opzioni solo per Windows che i profili dei clienti contengono spesso.
  const kid = spawn('pkexec', [program, '--ignore-unknown-option', 'ip-win32', 'dhcp-renew', 'dhcp-release', 'register-dns', 'block-outside-dns', 'windows-driver', ...args.map(a => a === 'stdin' ? f : a)], { stdio: 'ignore' })
  const ended = new Promise<string>(ok => { kid.once('error', () => ok(tr`manca pkexec: serve per dare a OpenVPN i permessi di amministratore`)); kid.once('exit', c => ok(c === 126 ? tr`Annullato` : c === 127 ? tr`permesso di amministratore non concesso` : c ? tr`OpenVPN si è fermato: controlla il profilo` : '')) }); void ended.then(ready)
  // Il processo è di root: si chiude con il comando di gestione, non da qui.
  return { ended, ready, kill: () => { try { kid.kill() } catch { /* di root */ } } }
}
