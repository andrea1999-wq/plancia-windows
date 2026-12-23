import { ChildProcess, spawn } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import * as fs from 'node:fs'
import * as net from 'node:net'
import * as path from 'node:path'
import type { Duplex } from 'node:stream'
import * as tls from 'node:tls'
import { WebSocketServer, WebSocket } from 'ws'
import type { Session } from '../shared/types'
import { failure, parseRequest, response } from '../shared/rdcleanpath'
import { Ask, explain, SshLink, trust } from './ssh'
import type { VpnUse } from './vpn'
import type { Store } from './store'
import { tr } from '../shared/i18n'

interface Ticket { session: Session; at: number }

/** Ponte locale tra IronRDP (nella finestra) e il server RDP. Ascolta solo su 127.0.0.1 e vuole un biglietto monouso. */
export class RdpBridge {
  private wss?: WebSocketServer; private port = 0; private tickets = new Map<string, Ticket>()
  constructor(private store: Store, private asker: (sessionId: string) => Ask, private report: (sessionId: string, message: string) => void) { }
  get active() { return this.wss?.clients.size ?? 0 }

  async ticket(session: Session): Promise<{ url: string; token: string }> {
    if (!this.wss) {
      this.wss = new WebSocketServer({ host: '127.0.0.1', port: 0, maxPayload: 16 << 20 })
      this.wss.on('connection', ws => this.serve(ws))
      await new Promise(ok => this.wss!.once('listening', ok)); this.port = (this.wss.address() as net.AddressInfo).port
    }
    for (const [k, t] of this.tickets) if (Date.now() - t.at > 60000) this.tickets.delete(k)
    const token = randomBytes(24).toString('hex'); this.tickets.set(token, { session, at: Date.now() })
    return { url: `ws://127.0.0.1:${this.port}/`, token }
  }
  close() { this.wss?.clients.forEach(c => c.terminate()); this.wss?.close() }

  private serve(ws: WebSocket) {
    let buf = Buffer.alloc(0), started = false
    const early = setTimeout(() => ws.terminate(), 15000)
    const onMessage = (d: Buffer) => {
      if (started) return
      try {
        buf = Buffer.concat([buf, d]); if (buf.length > 1 << 20) throw new Error(tr`Richiesta troppo grande`)
        const r = parseRequest(buf); if (!r) return
        started = true; clearTimeout(early)
        const t = this.tickets.get(r.auth ?? ''); this.tickets.delete(r.auth ?? '')
        if (!t || !r.x224) return ws.close(1008)
        // La destinazione è quella salvata nella sessione, mai quella scritta nella richiesta.
        ws.off('message', onMessage)
        this.bridge(ws, t.session, Buffer.from(r.x224)).catch(e => { this.report(t.session.id, e.message); if (ws.readyState === ws.OPEN) { ws.send(failure(1)); ws.close() } })
      } catch { ws.terminate() }
    }
    ws.on('message', onMessage); ws.on('error', () => { }); ws.on('close', () => clearTimeout(early))
  }

  /** Collega il server e prova i modi TLS in ordine: Electron, Node ufficiale. TLS 1.0/1.1 e scambio RSA solo se la sessione lo permette. */
  private async dial(s: Session, x224: Buffer, link?: SshLink, vpn?: VpnUse): Promise<{ answer: Buffer; sec?: Secure; raw: Duplex }> {
    const label = `${s.host}:${s.port}`; let first: Error | undefined
    for (const mode of s.legacy ? [inside, outside, insideRsa] : [inside, outside]) {
      const raw: Duplex = link ? await link.forward(s.host, s.port) : vpn?.dial ? await vpn.dial(s.host, s.port) : await new Promise<net.Socket>((ok, no) => {
        const k = net.connect({ host: s.host, port: s.port, noDelay: true }); k.setTimeout(15000, () => k.destroy(Object.assign(new Error(), { code: 'ETIMEDOUT' })))
        k.once('error', e => no(new Error(explain(e, label)))); k.once('connect', () => { k.setTimeout(0); ok(k) })
      })
      raw.on('error', () => { })
      try {
        raw.write(x224)
        const answer = await readTpkt(raw)
        // Byte 11: 2 = il server accetta TLS/NLA, 3 = rifiuto. Senza risposta il server parla solo la vecchia cifratura RDP.
        if (answer[11] === 3) return { answer, raw }
        if (answer[11] !== 2 || !answer.readUInt32LE(15)) throw Object.assign(new Error(tr`Il server offre solo la vecchia sicurezza RDP senza TLS: attiva TLS o NLA sul server`), { final: true })
        return { answer, raw, sec: await mode(raw, s.host, !!s.legacy) }
      } catch (e: any) { raw.destroy(); if (e.final || !e.tls) throw e; first ??= e }
    }
    if (!s.legacy && /version|protocol|handshake.failure|ha chiuso/i.test(first!.message)) throw new Error(tr`Il server non accetta TLS 1.2. Se è un Windows vecchio (fino al 2008 R2), attiva "Permetti cifrature vecchie" nella sessione`)
    throw new Error(tr`TLS con il server RDP non riuscito: ${first!.message}`)
  }

  private async bridge(ws: WebSocket, s: Session, x224: Buffer) {
    let link: SshLink | undefined, vpn: VpnUse | undefined; const label = `${s.host}:${s.port}`
    if (s.jumpId) {
      const j = this.store.get<Session>(s.jumpId); if (!j) throw new Error(tr`Il server ponte non esiste più`)
      link = await SshLink.open(this.store, this.asker(s.id), j, () => { }, s.vpnId)
    } else if (s.vpnId && SshLink.vpns) vpn = await SshLink.vpns.use(s.vpnId, this.asker(s.id))
    let raw: Duplex | undefined, plain: Duplex | undefined
    const end = () => { plain?.destroy(); raw?.destroy(); link?.close(); vpn?.release(); if (ws.readyState === ws.OPEN) ws.close() }
    try {
      const d = await this.dial(s, x224, link, vpn); raw = d.raw
      if (!d.sec) { ws.send(failure(2, d.answer)); this.report(s.id, tr`Il server ha rifiutato il tipo di sicurezza richiesto`); return end() }
      const sec = plain = d.sec.stream, { chain } = d.sec
      if (!chain.length) throw new Error(tr`Il server RDP non ha presentato un certificato`)
      let dead = false; const gone = () => { dead = true; end() }
      raw.on('close', gone); ws.on('close', gone); sec.on('error', gone); sec.on('close', gone)
      const fp = 'SHA256:' + createHash('sha256').update(chain[0]).digest('base64').replace(/=+$/, '')
      if (!await trust(this.store, this.asker(s.id), `rdp:${label}`, label, fp, tr`l'identità del certificato RDP`)) throw new Error(tr`Certificato di ${label} non accettato`)
      if (dead || ws.readyState !== ws.OPEN) throw new Error(tr`Il server ha chiuso la connessione durante la conferma: riprova`)
      ws.on('message', (d: Buffer) => { if (!sec.write(d)) { ws.pause(); sec.once('drain', () => ws.resume()) } })
      sec.on('data', d => { ws.send(d); if (ws.bufferedAmount > 8 << 20) { sec.pause(); const t = setInterval(() => { if (ws.bufferedAmount < 1 << 20 || ws.readyState !== ws.OPEN) { clearInterval(t); sec.resume() } }, 10) } })
      // Il canale del componente TLS arriva in pausa: senza questo le risposte del server non passano mai.
      ws.send(response(d.answer, chain, s.host)); sec.resume()
    } catch (e) { plain?.destroy(); raw?.destroy(); link?.close(); vpn?.release(); throw e }
  }
}

function readTpkt(s: Duplex): Promise<Buffer> {
  return new Promise((ok, no) => {
    let b = Buffer.alloc(0)
    const t = setTimeout(() => done(new Error(tr`Il server RDP non risponde`)), 15000)
    const done = (e?: Error) => { clearTimeout(t); s.off('data', on); s.off('close', gone); s.pause(); e ? no(e) : ok(b) }
    const gone = () => done(new Error(tr`Il server RDP ha chiuso la connessione`))
    const on = (d: Buffer) => {
      b = Buffer.concat([b, d]); if (b.length < 4) return
      if (b[0] !== 3) return done(new Error(tr`Su questa porta non risponde un server RDP`))
      const n = b.readUInt16BE(2); if (n < 11 || n > 1024) return done(new Error(tr`Risposta RDP non valida`))
      if (b.length >= n) { const pad = Buffer.alloc(Math.max(n, 19)); b.copy(pad, 0, 0, n); b = n < 19 ? pad : b.subarray(0, n); done() }
    }
    s.on('data', on); s.once('close', gone); s.resume()
  })
}

interface Secure { stream: Duplex; chain: Buffer[] }
type Mode = (raw: Duplex, host: string, legacy: boolean) => Promise<Secure>
const tlsError = (e: Error) => Object.assign(new Error(e.message.replace(/^\d+:error:/, '').trim()), { tls: true })

const viaElectron = (raw: Duplex, host: string, extra: tls.ConnectionOptions = {}) => new Promise<Secure>((ok, no) => {
  // Il certificato RDP è quasi sempre autofirmato: l'identità si controlla con l'impronta (trust), non con le CA.
  const t = tls.connect({ socket: raw as any, rejectUnauthorized: false, minVersion: 'TLSv1.2', servername: net.isIP(host) ? undefined : host, ...extra })
  const bad = (e: Error) => no(tlsError(e)), shut = () => no(tlsError(new Error(tr`il server ha chiuso la connessione`)))
  t.once('error', bad); t.once('close', shut)
  t.once('secureConnect', () => {
    t.off('error', bad); t.off('close', shut)
    const chain: Buffer[] = []; for (let c: any = t.getPeerCertificate(true); c?.raw && chain.length < 8 && !chain.some(x => x.equals(c.raw)); c = c.issuerCertificate) chain.push(c.raw)
    ok({ stream: t, chain })
  })
})
const inside: Mode = (raw, host, legacy) => viaElectron(raw, host, legacy ? { minVersion: 'TLSv1' } : {})
const insideRsa: Mode = (raw, host) => viaElectron(raw, host, { minVersion: 'TLSv1', maxVersion: 'TLSv1.2', ciphers: 'AES256-GCM-SHA384:AES128-GCM-SHA256:AES256-SHA:AES128-SHA' })

/** Node ufficiale incluso nel pacchetto (in sviluppo quello del sistema). */
const nodeExe = () => {
  const n = process.platform === 'win32' ? 'node.exe' : 'node'
  return [path.join(process.resourcesPath ?? '', 'node', n), path.join(__dirname, '..', 'build', 'node', n)].find(f => fs.existsSync(f)) ?? (process.platform === 'win32' ? null : 'node')
}
const helperJs = () => { const f = path.join(process.resourcesPath ?? '', 'node', 'tls-helper.js'); return fs.existsSync(f) ? f : path.join(__dirname, 'tls-helper.js') }

const outside: Mode = (raw, host, legacy) => new Promise((ok, no) => {
  const exe = nodeExe(); if (!exe) return no(tlsError(new Error('componente TLS mancante')))
  const ticket = randomBytes(24).toString('hex'), srv = net.createServer(); let child: ChildProcess | undefined, done = false
  const fail = (m: string) => { if (done) return; done = true; clearTimeout(timer); srv.close(); child?.kill(); no(tlsError(new Error(m))) }
  const timer = setTimeout(() => fail(tr`nessuna risposta dal componente TLS`), 20000)
  srv.on('connection', c => {
    c.setNoDelay(true); c.on('error', () => { }); let b = Buffer.alloc(0), kind = ''
    const on = (d: Buffer) => {
      b = Buffer.concat([b, d])
      if (!kind) {
        if (b.length < 1 + ticket.length) return
        if (b.toString('latin1', 1, 1 + ticket.length) !== ticket) return void c.destroy()
        kind = String.fromCharCode(b[0]); b = b.subarray(1 + ticket.length)
        if (kind === 'R') { c.off('data', on); if (b.length) raw.write(b); c.pipe(raw); raw.pipe(c); raw.on('close', () => c.destroy()); return }
      }
      if (b.length < 4 || b.length < 4 + b.readUInt32BE(0)) return
      const n = b.readUInt32BE(0), m = JSON.parse(b.toString('utf8', 4, 4 + n)), rest = b.subarray(4 + n)
      c.off('data', on); c.pause(); if (m.error) return fail(m.error)
      if (done) return void c.destroy()
      done = true; clearTimeout(timer); srv.close(); if (rest.length) c.unshift(rest); ok({ stream: c, chain: m.chain.map((x: string) => Buffer.from(x, 'base64')) })
    }
    c.on('data', on)
  })
  srv.on('error', e => fail(e.message))
  srv.listen(0, '127.0.0.1', () => {
    if (done) return
    child = spawn(exe, [helperJs()], { stdio: 'ignore', windowsHide: true, env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, PLANCIA_PORT: String((srv.address() as net.AddressInfo).port), PLANCIA_TICKET: ticket, PLANCIA_HOST: host, PLANCIA_LEGACY: legacy ? '1' : '' } as any })
    child.on('error', e => fail(e.message)); child.on('exit', () => fail('componente TLS terminato'))
  })
})
