import { Backend, credentialsCallback, displayControl, init, keyboardLayout } from '@devolutions/iron-remote-desktop-rdp'
import { cat, failure, parseRequest, response } from '../shared/rdcleanpath'
import { rdpKind } from '../shared/rdperr'
import { tr } from '../shared/i18n'

/** Canale verso il server: il lato Android fa TCP, ponte SSH e TLS; qui passano i byte già in chiaro. */
export interface Channel { dial(hello: Uint8Array): Promise<{ answer: Uint8Array; chain: Uint8Array[] }>; read(): Promise<Uint8Array>; write(d: Uint8Array): void; close(): void }
export interface Options { canvas: HTMLCanvasElement; host: string; user: string; password: string; domain?: string; width: number; height: number; channel: Channel; closed(why: string): void; resized(): void }
const lines = new Map<string, { c: Channel; host: string; fail(m: string): void }>()

/**
 * IronRDP parla con un WebSocket. Qui al suo posto c'è un canale interno all'app: nessuna porta aperta
 * sul telefono, quindi nessun'altra app può collegarsi.
 */
class Line extends EventTarget {
  static CONNECTING = 0; static OPEN = 1; static CLOSING = 2; static CLOSED = 3
  readyState = 0; binaryType = 'arraybuffer'; bufferedAmount = 0; protocol = ''; extensions = ''; onopen: any; onmessage: any; onerror: any; onclose: any
  private buf: Uint8Array | null = new Uint8Array(0); private out: Promise<void> = Promise.resolve(); private l
  constructor(readonly url: string) { super(); const id = new URL(url).pathname.slice(1), l = lines.get(id); if (!l) throw new Error('Canale sconosciuto'); lines.delete(id); this.l = l; setTimeout(() => { if (this.readyState) return; this.readyState = 1; this.fire(new Event('open')) }) }
  private fire(e: Event) { (this as any)['on' + e.type]?.(e); this.dispatchEvent(e) }
  private give(d: Uint8Array) { this.fire(new MessageEvent('message', { data: d.byteLength === d.buffer.byteLength ? d.buffer : d.slice().buffer })) }
  /** IronRDP spedisce anche dei Blob, che si leggono solo in modo asincrono: la coda conserva l'ordine. */
  send(d: any) {
    if (this.readyState !== 1) return
    const b = d instanceof Blob ? d.arrayBuffer().then(x => new Uint8Array(x)) : d instanceof ArrayBuffer ? new Uint8Array(d.slice(0)) : new Uint8Array(d.buffer, d.byteOffset, d.byteLength).slice()
    this.out = this.out.then(async () => this.up(await b)).catch(() => this.close())
  }
  private up(b: Uint8Array) {
    if (this.readyState !== 1) return
    if (!this.buf) return this.l.c.write(b)
    this.buf = cat(this.buf, b); const r = parseRequest(this.buf); if (!r) return
    this.buf = null; if (!r.x224) return this.close()
    this.l.c.dial(r.x224).then(a => { if (!a.chain.length) { this.l.fail(tr`Il server ha rifiutato il tipo di sicurezza richiesto`); this.give(failure(2, a.answer)); return this.close() } this.give(response(a.answer, a.chain, this.l.host)); void this.pump() }, e => { this.l.fail(e.message); this.give(failure(1)); this.close() })
  }
  private async pump() { try { while (this.readyState === 1) { const b = await this.l.c.read(); if (!b.length) break; if (this.readyState === 1) this.give(b) } } catch { /* canale caduto */ } this.close() }
  close() { if (this.readyState > 1) return; this.readyState = 3; this.l.c.close(); setTimeout(() => this.fire(new CloseEvent('close', { code: 1000, wasClean: true }))) }
}
;(globalThis as any).WebSocket = Line

/** Posizione dei tasti su una tastiera americana: serve per le combinazioni, il testo normale viaggia come Unicode. */
const ROWS: [number, string][] = [[0x02, '1234567890-='], [0x10, 'qwertyuiop[]'], [0x1e, "asdfghjkl;'`"], [0x2c, 'zxcvbnm,./']], CODES = new Map<string, number>([[' ', 0x39], ['\\', 0x2b]])
for (const [at, keys] of ROWS) [...keys].forEach((k, i) => CODES.set(k, at + i))
export const KEYS = { esc: 0x01, back: 0x0e, tab: 0x0f, enter: 0x1c, ctrl: 0x1d, shift: 0x2a, alt: 0x38, f1: 0x3b, f2: 0x3c, f3: 0x3d, f4: 0x3e, f5: 0x3f, f6: 0x40, f7: 0x41, f8: 0x42, f9: 0x43, f10: 0x44, f11: 0x57, f12: 0x58, win: 0xe05b, home: 0xe047, up: 0xe048, pgup: 0xe049, left: 0xe04b, right: 0xe04d, end: 0xe04f, down: 0xe050, pgdn: 0xe051, del: 0xe053 }
export type Key = keyof typeof KEYS

let ready: Promise<void> | undefined
export async function connect(o: Options) {
  let detail = '', over = false; const end = (m: string) => { if (over) return; over = true; o.closed(m) }
  await (ready ??= init('WARN')); const id = crypto.randomUUID(); lines.set(id, { c: o.channel, host: o.host, fail: m => { detail = m } })
  const b = new Backend.SessionBuilder()
  for (const f of [() => b.username(''), () => b.password(''), () => b.serverDomain(''), () => b.destination(o.host), () => b.proxyAddress(`ws://plancia/${id}`), () => b.authToken(id), () => b.webSocketProtocols([]), () => b.desktopSize(new Backend.DesktopSize(o.width, o.height)), () => b.renderCanvas(o.canvas), () => b.setCursorStyleCallbackContext(o), () => b.setCursorStyleCallback(() => { }), () => b.canvasResizedCallback(() => o.resized()),
    () => b.extension(credentialsCallback(() => ({ username: o.user, password: o.password, domain: o.domain || undefined }))), () => b.extension(displayControl(true)), () => b.extension(keyboardLayout(0x409))]) f()
  let s: Awaited<ReturnType<typeof b.connect>>
  try { s = await b.connect() } catch (x: any) { o.channel.close(); const k = typeof x?.kind === 'function' ? x.kind() : -1; throw new Error(detail || rdpKind(k) || tr`Connessione RDP non riuscita`) }
  void s.run().then(i => end(i.reason() || tr`Sessione terminata`), () => end(detail || tr`Connessione interrotta`)).finally(() => o.channel.close())
  const D = Backend.DeviceEvent, tx = (...e: any[]) => { if (over) return; const t = new Backend.InputTransaction(); for (const x of e) t.addEvent(x); try { s.applyInputs(t) } catch { /* sessione in chiusura */ } }
  const held = new Set<Key>(), press = (c: number) => tx(D.keyPressed(c), D.keyReleased(c))
  return {
    move: (x: number, y: number) => tx(D.mouseMove(x, y)), button: (n: number, down: boolean) => tx(down ? D.mouseButtonPressed(n) : D.mouseButtonReleased(n)),
    click(x: number, y: number, n = 0) { tx(D.mouseMove(x, y), D.mouseButtonPressed(n)); setTimeout(() => tx(D.mouseButtonReleased(n)), 30) },
    wheel: (d: number) => tx(D.wheelRotations(true, d, 0 as any)),
    hold(k: Key, on: boolean) { if (held.has(k) === on) return; on ? held.add(k) : held.delete(k); tx(on ? D.keyPressed(KEYS[k]) : D.keyReleased(KEYS[k])) },
    key: (k: Key) => press(KEYS[k]),
    /** Testo della tastiera del telefono. Con un tasto Ctrl/Alt/Win premuto conta la posizione, non il carattere. */
    text(t: string) { const combo = held.has('ctrl') || held.has('alt') || held.has('win'); for (let ch of t) { if (!combo && held.has('shift')) ch = ch.toUpperCase(); if (ch === '\r' || ch === '\n') press(KEYS.enter); else if (ch === '\x7f') press(KEYS.back); else if (ch === '\t') press(KEYS.tab); else if (combo && CODES.has(ch.toLowerCase())) press(CODES.get(ch.toLowerCase())!); else tx(D.unicodePressed(ch), D.unicodeReleased(ch)) } },
    cad() { tx(D.keyPressed(KEYS.ctrl), D.keyPressed(KEYS.alt), D.keyPressed(KEYS.del), D.keyReleased(KEYS.del), D.keyReleased(KEYS.alt), D.keyReleased(KEYS.ctrl)) },
    resize(w: number, h: number) { try { s.resize(w, h, 100) } catch { /* il server non lo permette */ } },
    close() { over = true; try { s.shutdown() } catch { /* già chiusa */ } o.channel.close() },
  }
}
export type Desk = Awaited<ReturnType<typeof connect>>
