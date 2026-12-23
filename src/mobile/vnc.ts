import RFB from '@novnc/novnc'
import { b64, sha256 } from './bytes'
import { tr } from '../shared/i18n'
import type { Desk, Key } from './rdp'

export interface VncOptions { user: string; password?: string; channel: { read(): Promise<Uint8Array>; write(d: Uint8Array): void; close(): void }; login(user: boolean): Promise<{ username: string; password: string } | null>; trust(print: string): Promise<boolean>; canvas(c: HTMLCanvasElement): void; closed(why: string): void; resized(): void }
/** Canale già aperto dall'app, con la forma che si aspetta noVNC. */
class Line {
  binaryType = 'arraybuffer'; protocol = ''; readyState = 1; onopen: any = null; onmessage: any = null; onerror: any = null; onclose: any = null
  constructor(private c: VncOptions['channel']) { }
  send(d: ArrayBuffer | ArrayBufferView) { if (this.readyState === 1) this.c.write((ArrayBuffer.isView(d) ? new Uint8Array(d.buffer, d.byteOffset, d.byteLength) : new Uint8Array(d)).slice()) }
  close() { if (this.readyState > 1) return; this.readyState = 3; this.c.close(); setTimeout(() => this.onclose?.({ code: 1000, reason: '', wasClean: true })) }
  async pump() { try { while (this.readyState === 1) { const b = await this.c.read(); if (!b.length) break; if (this.readyState === 1) this.onmessage?.({ data: b.byteLength === b.buffer.byteLength ? b.buffer : b.slice().buffer }) } } catch { /* canale caduto */ } this.close() }
}
const SYM: Partial<Record<Key, number>> = { esc: 0xff1b, back: 0xff08, tab: 0xff09, enter: 0xff0d, ctrl: 0xffe3, shift: 0xffe1, alt: 0xffe9, win: 0xffeb, home: 0xff50, left: 0xff51, up: 0xff52, right: 0xff53, down: 0xff54, pgup: 0xff55, pgdn: 0xff56, end: 0xff57, del: 0xffff }
const sym = (k: Key) => SYM[k] ?? (/^f\d+$/.test(k) ? 0xffbd + Number(k.slice(1)) : 0), char = (c: string) => { const n = c.codePointAt(0)!; return c === '\r' || c === '\n' ? 0xff0d : c === '\x7f' ? 0xff08 : c === '\t' ? 0xff09 : n < 0x100 ? n : 0x01000000 | n }

/** Desktop VNC con gli stessi gesti e la stessa tastiera del desktop remoto di Windows. */
export function connect(o: VncOptions) {
  return new Promise<Desk>((done, fail) => {
    const line = new Line(o.channel), M = (RFB as any).messages; let detail = '', up = false, over = false, asked = false, mask = 0, at = [0, 0]
    // `viewOnly`: tocchi e tasti li gestisce già la vista del telefono, uguali per tutti i desktop.
    const v: any = new RFB(document.createElement('div'), line as any, { credentials: { username: o.user || undefined, password: o.password }, shared: true }); v.viewOnly = true; v.scaleViewport = false; v.resizeSession = false; v.background = '#000'
    const sock = () => v._sock, point = () => { if (up && !over) M.pointerEvent(sock(), at[0], at[1], mask) }, tap = (k: number, down: boolean) => { if (up && !over && k) M.keyEvent(sock(), k, down ? 1 : 0) }, press = (k: number) => { tap(k, true); tap(k, false) }, held = new Set<Key>()
    v.addEventListener('credentialsrequired', (e: any) => { asked = true; void o.login(e.detail.types.includes('username')).then(a => { if (a) v.sendCredentials({ username: a.username || o.user, password: a.password }); else { detail = tr`Annullato`; v.disconnect() } }) })
    v.addEventListener('serververification', (e: any) => { const hex = [...e.detail.publickey as Uint8Array].map(b => b.toString(16).padStart(2, '0')).join(''); void sha256(new TextEncoder().encode(hex)).then(h => o.trust('SHA256:' + b64(h).replace(/=+$/, ''))).then(y => { if (y) v.approveServer(); else { detail = tr`Identità del server non accettata`; v.disconnect() } }) })
    v.addEventListener('securityfailure', (e: any) => { detail = e.detail.reason && !/^authentication fail/i.test(e.detail.reason) ? tr`Il server VNC rifiuta: ${e.detail.reason}` : tr`Password VNC errata` })
    v.addEventListener('disconnect', (e: any) => { if (over) return; over = true; line.close(); const why = detail || (up && e.detail.clean ? tr`Sessione terminata` : up || asked ? tr`Connessione interrotta` : tr`Il server VNC ha chiuso la connessione: può usare un tipo di sicurezza che Plancia non conosce`); up ? o.closed(why) : fail(new Error(why)) })
    v.addEventListener('connect', () => {
      up = true; const c = v._canvas as HTMLCanvasElement; o.canvas(c); new MutationObserver(() => o.resized()).observe(c, { attributes: true, attributeFilter: ['width', 'height'] })
      const desk: Desk = {
        move(x, y) { at = [x, y]; point() }, button(n, down) { const b = [1, 2, 4][n] ?? 1; mask = down ? mask | b : mask & ~b; point() },
        click(x, y, n = 0) { this.move(x, y); this.button(n, true); setTimeout(() => this.button(n, false), 30) },
        wheel(d) { const b = d > 0 ? 8 : 16; mask |= b; point(); mask &= ~b; point() },
        hold(k, on) { if (held.has(k) === on) return; on ? held.add(k) : held.delete(k); tap(sym(k), on) }, key: k => press(sym(k)),
        text(t) { for (const c of t) press(char(held.has('shift') ? c.toUpperCase() : c)) },
        cad() { for (const k of ['ctrl', 'alt', 'del'] as Key[]) tap(sym(k), true); for (const k of ['del', 'alt', 'ctrl'] as Key[]) tap(sym(k), false) },
        // Lo schermo può essere condiviso con altri: dal telefono non si cambia la sua misura.
        resize() { }, close() { over = true; try { v.disconnect() } catch { /* già chiusa */ } line.close() },
      }
      done(desk)
    })
    void line.pump()
  })
}
