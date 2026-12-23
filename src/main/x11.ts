import { ChildProcess, spawn } from 'node:child_process'
import { randomBytes, timingSafeEqual } from 'node:crypto'
import * as fs from 'node:fs'
import * as net from 'node:net'
import * as os from 'node:os'
import * as path from 'node:path'
import type { Duplex } from 'node:stream'
import type { Client } from 'ssh2'
import { tr } from '../shared/i18n'

const NAME = 'MIT-MAGIC-COOKIE-1'

/** Su Linux lo schermo X11 (o XWayland) c'è già: indirizzo e gettone si leggono come fanno gli altri programmi. */
export function localDisplay(env = process.env, host = os.hostname()): { to: net.NetConnectOpts; cookie?: Buffer } | null {
  if (process.platform === 'win32') return null
  const m = /^(?:unix|([\w.-]*))(?:\/unix)?:(\d+)(?:\.\d+)?$/.exec(env.DISPLAY ?? ''); if (!m) return null
  const n = m[2]; let cookie: Buffer | undefined
  try {
    const b = fs.readFileSync(env.XAUTHORITY || path.join(os.homedir(), '.Xauthority')); let o = 0, best = 0
    const next = () => { const l = b.readUInt16BE(o), v = b.subarray(o + 2, o + 2 + l); o += 2 + l; return v }
    while (o + 2 < b.length) {
      const family = b.readUInt16BE(o); o += 2; const [addr, num, name, data] = [next(), next().toString(), next().toString(), next()]
      // 256 = questo computer, 65535 = qualunque. Vince la riga più precisa.
      const score = name !== NAME || data.length !== 16 || num && num !== n ? 0 : family === 256 && addr.toString() === host ? 3 : family === 65535 ? 2 : 1
      if (score > best) { best = score; cookie = Buffer.from(data) }
    }
  } catch { /* nessun gettone: lo schermo può accettare lo stesso utente senza */ }
  return { to: m[1] ? { host: m[1], port: 6000 + Number(n) } : { path: `/tmp/.X11-unix/X${n}` }, cookie }
}

/** Programma che disegna le finestre Linux su Windows (VcXsrv). PLANCIA_XSERVER serve alle prove su Linux. */
export function xserver(): string | null {
  if (process.platform !== 'win32') return process.env.PLANCIA_XSERVER || null
  const { ProgramFiles: a, 'ProgramFiles(x86)': b, LOCALAPPDATA: c } = process.env
  return [a, b, c, c && path.join(c, 'Programs')].filter(Boolean).map(d => path.join(d!, 'VcXsrv', 'vcxsrv.exe')).find(f => fs.existsSync(f)) ?? null
}

/** File di autorizzazione X: una riga valida per ogni indirizzo (famiglia 0xffff). */
export function authFile(display: number, cookie: Buffer): Buffer {
  const f = (b: Buffer | string) => { const x = Buffer.from(b as any), n = Buffer.alloc(2); n.writeUInt16BE(x.length); return Buffer.concat([n, x]) }
  return Buffer.concat([Buffer.from([0xff, 0xff]), f(''), f(String(display)), f(NAME), f(cookie)])
}

/**
 * Primo messaggio di un programma X. Se il gettone è quello dato al server, lo cambia con quello vero.
 * Senza gettone vero la richiesta parte senza. null = servono altri byte; errore = programma non autorizzato.
 */
export function swapCookie(b: Buffer, fake: Buffer, real?: Buffer): Buffer | null {
  if (b.length < 12) return null
  const le = b[0] === 0x6c; if (!le && b[0] !== 0x42) throw new Error(tr`Richiesta X11 non valida`)
  const u = (o: number) => le ? b.readUInt16LE(o) : b.readUInt16BE(o), n = u(6), d = u(8), at = 12 + ((n + 3) & ~3)
  if (n > 64 || d > 64) throw new Error(tr`Richiesta X11 non valida`)
  if (b.length < at + ((d + 3) & ~3)) return null
  if (b.toString('latin1', 12, 12 + n) !== NAME || d !== fake.length || !timingSafeEqual(b.subarray(at, at + d), fake)) throw new Error(tr`Rifiutato un programma grafico senza autorizzazione`)
  if (!real) { const h = Buffer.from(b.subarray(0, 12)); h.fill(0, 6, 10); return Buffer.concat([h, b.subarray(at + ((d + 3) & ~3))]) }
  const out = Buffer.from(b); real.copy(out, at); return out
}

const taken = new Set<number>()
const free = (port: number) => new Promise<boolean>(ok => { const s = net.createServer(); s.once('error', () => ok(false)); s.listen(port, '127.0.0.1', () => s.close(() => ok(true))) })
const at = (port: number): net.NetConnectOpts => ({ host: '127.0.0.1', port, noDelay: true })
const dial = (to: net.NetConnectOpts) => new Promise<net.Socket>((ok, no) => { const s = net.connect(to, () => { s.off('error', no); ok(s) }); s.once('error', no) })

/**
 * Finestre grafiche di una sola sessione SSH: uno schermo separato per ogni scheda, così un server
 * non vede le finestre degli altri. Al server va un gettone finto: quello vero non esce dal PC.
 */
export class X11 {
  readonly fake = randomBytes(16); private real: Buffer | undefined = randomBytes(16); private local = xserver() ? null : localDisplay()
  private child?: ChildProcess; private file = ''; private display = 0; private ready?: Promise<number>; private closed = false
  constructor(private dir: string, private clipboard: boolean, private report: (m: string) => void) { }
  get option() { return { x11: { single: false, screen: 0, protocol: NAME, cookie: this.fake.toString('hex') } } }

  attach(c: Client) {
    c.on('x11', (_info, accept, reject) => {
      if (this.closed) return void reject()
      const ch = accept() as Duplex; ch.on('error', () => { }); ch.pause()
      this.serve(ch).catch(e => { ch.destroy(); if (!this.closed) this.report(e.message) })
    })
  }
  private async serve(ch: Duplex) {
    if (this.local) this.real = this.local.cookie
    const first = await new Promise<Buffer>((ok, no) => {
      let b: Buffer = Buffer.alloc(0); const t = setTimeout(() => end(new Error(tr`Il programma grafico non ha risposto`)), 15000)
      const end = (e?: Error, v?: Buffer) => { clearTimeout(t); ch.off('data', on); ch.off('close', gone); ch.pause(); e ? no(e) : ok(v!) }
      const gone = () => end(new Error(tr`Il programma grafico si è chiuso subito`)), on = (d: Buffer) => { b = Buffer.concat([b, d]); try { const v = swapCookie(b, this.fake, this.real); if (v) end(undefined, v) } catch (e: any) { end(e) } }
      ch.on('data', on); ch.on('close', gone); ch.resume()
    })
    const s = await dial(this.local ? this.local.to : at(await (this.ready ??= this.start())))
    s.on('error', () => { }); s.on('close', () => ch.destroy()); ch.on('close', () => s.destroy())
    s.write(first); s.pipe(ch); ch.pipe(s)
  }
  private async start(): Promise<number> {
    try {
      const exe = xserver(); if (!exe) throw new Error(tr`Per le finestre grafiche serve VcXsrv: si installa dalla scheda della sessione`)
      for (this.display = 60; taken.has(this.display) || !await free(6000 + this.display); this.display++) if (this.display > 99) throw new Error(tr`Nessuno schermo X11 libero`)
      taken.add(this.display); this.file = path.join(this.dir, `x11-${randomBytes(6).toString('hex')}`); fs.writeFileSync(this.file, authFile(this.display, this.real!), { mode: 0o600 })
      const win = process.platform === 'win32', port = 6000 + this.display; let dead = ''
      const args = [`:${this.display}`, '-auth', this.file, '-listen', 'tcp', ...(win ? ['-multiwindow', this.clipboard ? '-clipboard' : '-noclipboard', '-silent-dup-error', '-notrayicon', '-wgl'] : ['-screen', '0', '1024x700x24'])]
      this.child = spawn(exe, args, { stdio: 'ignore', windowsHide: false }); this.child.on('error', e => { dead = e.message }); this.child.on('exit', c => { dead ||= tr`codice ${c}`; this.release(); this.ready = undefined })
      for (let i = 0; i < 100; i++) {
        if (dead) throw new Error(tr`VcXsrv non si avvia (${dead})`)
        if (this.closed) throw new Error(tr`Sessione chiusa`)
        try { (await dial(at(port))).destroy(); return port } catch { await new Promise(r => setTimeout(r, 100)) }
      }
      throw new Error(tr`VcXsrv non risponde`)
    } catch (e) { this.child?.kill(); this.release(); this.ready = undefined; throw e }
  }
  private release() { taken.delete(this.display); if (this.file) fs.rmSync(this.file, { force: true }); this.file = '' }
  close() { if (this.closed) return; this.closed = true; this.child?.kill(); this.release() }
}
