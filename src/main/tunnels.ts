import * as net from 'node:net'
import type { Duplex } from 'node:stream'
import type { Session, Tunnel, TunnelState } from '../shared/types'
import { Ask, SshLink } from './ssh'
import type { Store } from './store'
import { tr } from '../shared/i18n'

interface Live { state: TunnelState; link?: SshLink; server?: net.Server; socks: Set<net.Socket>; wanted: boolean; tries: number; timer?: NodeJS.Timeout }
const OFF: TunnelState = { state: 'spento', connections: 0 }

function join(a: net.Socket, b: Duplex) {
  const end = () => { a.destroy(); b.destroy() }
  a.on('error', end); b.on('error', end); a.on('close', end); b.on('close', end); a.pipe(b); b.pipe(a)
}

/** Legge un messaggio SOCKS5 pezzo per pezzo. */
function reader(s: net.Socket) {
  let b: Buffer = Buffer.alloc(0), want = 0, ok: ((b: Buffer) => void) | null = null, no: ((e: Error) => void) | null = null
  const give = () => { if (ok && b.length >= want) { const f = ok; ok = no = null; const v = b.subarray(0, want); b = b.subarray(want); f(v) } }
  const on = (d: Buffer) => { b = Buffer.concat([b, d]); if (b.length > 4096) return void s.destroy(); give() }, gone = () => no?.(new Error('chiuso'))
  s.on('data', on); s.on('close', gone)
  return { take: (n: number) => new Promise<Buffer>((y, x) => { if (s.destroyed) return x(new Error('chiuso')); want = n; ok = y; no = x; give() }), done: () => { s.off('data', on); s.off('close', gone); s.pause(); if (b.length) s.unshift(b) } }
}
/** Solo CONNECT, senza password: ascolta solo su 127.0.0.1. */
export async function socks(s: net.Socket, forward: (host: string, port: number) => Promise<Duplex>) {
  const r = reader(s), h = await r.take(2)
  if (h[0] !== 5) return void s.destroy()
  if (!(await r.take(h[1])).includes(0)) return void s.end(Buffer.from([5, 0xff]))
  s.write(Buffer.from([5, 0]))
  const q = await r.take(4), no = (c: number) => { s.end(Buffer.from([5, c, 0, 1, 0, 0, 0, 0, 0, 0])) }
  if (q[0] !== 5 || q[1] !== 1) return no(7)
  let host: string
  if (q[3] === 1) host = (await r.take(4)).join('.')
  else if (q[3] === 3) host = (await r.take((await r.take(1))[0])).toString('latin1')
  else if (q[3] === 4) { const b = await r.take(16); host = Array.from({ length: 8 }, (_, i) => b.readUInt16BE(i * 2).toString(16)).join(':') }
  else return no(8)
  const port = (await r.take(2)).readUInt16BE(0); r.done()
  let ch: Duplex; try { ch = await forward(host, port) } catch { return no(5) }
  if (s.destroyed) return void ch.destroy()
  s.write(Buffer.from([5, 0, 0, 1, 0, 0, 0, 0, 0, 0])); join(s, ch)
}

/** Tunnel con vita propria: non serve una scheda aperta e si ricollegano da soli. */
export class Tunnels {
  private live = new Map<string, Live>()
  constructor(private store: Store, private ask: Ask, private changed: () => void) { }
  state(id: string): TunnelState { return this.live.get(id)?.state ?? OFF }
  get active() { return [...this.live.values()].filter(l => l.wanted).length }
  private set(l: Live, s: Partial<TunnelState>) { l.state = { ...l.state, ...s }; this.changed() }

  autostart() { for (const t of this.store.items<Tunnel>('tunnel')) if (t.auto && !this.live.get(t.id)?.wanted) void this.start(t.id).catch(() => { }) }
  async start(id: string) {
    if (this.live.get(id)?.wanted) return
    const l: Live = { state: { state: 'apre', connections: 0 }, socks: new Set(), wanted: true, tries: 0 }; this.live.set(id, l); this.changed()
    try { await this.open(id, l) } catch (e: any) { this.drop(l); l.wanted = false; this.set(l, { state: 'errore', message: e.message, connections: 0 }); throw e }
  }
  stop(id: string) { const l = this.live.get(id); if (!l) return; l.wanted = false; clearTimeout(l.timer); this.drop(l); this.live.delete(id); this.changed() }
  stopAll() { for (const id of [...this.live.keys()]) this.stop(id) }
  private drop(l: Live) { l.server?.close(); l.server = undefined; for (const s of l.socks) s.destroy(); l.socks.clear(); const k = l.link; l.link = undefined; k?.close() }
  private track(l: Live, s: net.Socket) { l.socks.add(s); this.set(l, { connections: l.socks.size }); s.setNoDelay(true); s.on('error', () => { }); s.on('close', () => { if (l.socks.delete(s)) this.set(l, { connections: l.socks.size }) }) }

  private async open(id: string, l: Live) {
    const t = this.store.get<Tunnel>(id); if (!t) throw new Error(tr`Tunnel non trovato`)
    const s = this.store.get<Session>(t.sessionId); if (!s || s.kind !== 'ssh') throw new Error(tr`Il server del tunnel non esiste più`)
    if (t.kind !== 'remoto') {
      // Prima la porta: se è occupata si sa subito. Solo 127.0.0.1: dalla rete non si entra.
      const srv = l.server = net.createServer(k => {
        const link = l.link; if (!link || l.state.state !== 'attivo') return void k.destroy(); this.track(l, k)
        if (t.kind === 'dinamico') void socks(k, (h, p) => link.forward(h, p)).catch(() => k.destroy())
        else link.forward(t.host, t.port).then(ch => k.destroyed ? ch.destroy() : join(k, ch), (e: Error) => { k.destroy(); this.set(l, { message: e.message }) })
      })
      await new Promise<void>((ok, no) => { srv.once('error', (e: any) => no(new Error(e.code === 'EADDRINUSE' ? tr`La porta ${t.listenPort} è già occupata su questo PC` : e.code === 'EACCES' ? tr`La porta ${t.listenPort} non è permessa: usane una sopra 1024` : e.message))); srv.listen(t.listenPort, '127.0.0.1', ok) })
    }
    const link = await SshLink.open(this.store, this.ask, s, () => { })
    if (!l.wanted) { link.close(); return }
    l.link = link
    if (t.kind === 'remoto') {
      link.client.on('tcp connection', (_i, accept) => { const k = net.connect({ host: t.host, port: t.port }); this.track(l, k); const ch = accept(); k.once('error', () => this.set(l, { message: tr`${t.host}:${t.port} non risponde` })); join(k, ch) })
      await new Promise<void>((ok, no) => link.client.forwardIn('127.0.0.1', t.listenPort, e => e ? no(new Error(tr`Il server non apre la porta ${t.listenPort}: occupata o tunnel non permessi`)) : ok()))
    }
    if (link.closed) throw new Error(tr`Connessione interrotta`)
    l.tries = 0; this.set(l, { state: 'attivo', message: undefined })
    link.client.on('close', () => { if (l.link === link) this.again(id, l, tr`Connessione caduta`) })
  }
  private again(id: string, l: Live, why: string) {
    if (!l.wanted) return
    this.drop(l); const wait = Math.min(60, 3 * 2 ** l.tries++); this.set(l, { state: 'apre', message: tr`${why}: riprovo tra ${wait} s`, connections: 0 })
    l.timer = setTimeout(() => {
      if (!l.wanted) return
      if (this.store.status !== 'aperto') return this.again(id, l, tr`Plancia è bloccata`)
      this.open(id, l).catch(e => { if (e.message === tr`Annullato` || !l.wanted) { l.wanted = false; this.drop(l); this.set(l, { state: 'errore', message: why }) } else this.again(id, l, e.message) })
    }, wait * 1000)
  }
}
