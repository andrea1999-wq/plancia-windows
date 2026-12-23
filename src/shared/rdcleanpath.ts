import { tr } from './i18n'
/** Codifica DER del protocollo RDCleanPath usato da IronRDP (versione 3390). Stesso codice su PC e telefono. */
export const cat = (...p: Uint8Array[]) => { const o = new Uint8Array(p.reduce((n, x) => n + x.length, 0)); let i = 0; for (const x of p) { o.set(x, i); i += x.length } return o }
const u8 = (...b: number[]) => Uint8Array.from(b), text = (b: Uint8Array) => new TextDecoder().decode(b)
const len = (n: number) => n < 128 ? u8(n) : n < 256 ? u8(0x81, n) : n < 65536 ? u8(0x82, n >> 8, n & 255) : u8(0x83, n >> 16, (n >> 8) & 255, n & 255)
const tlv = (tag: number, body: Uint8Array) => cat(u8(tag), len(body.length), body)
const ctx = (n: number, body: Uint8Array) => tlv(0xa0 | n, body)
const int = (n: number) => { const b: number[] = []; do { b.unshift(n & 255); n = Math.floor(n / 256) } while (n); if (b[0] & 128) b.unshift(0); return tlv(2, u8(...b)) }
const VERSION = 3390

function read(b: Uint8Array, o: number) {
  if (o + 2 > b.length) return null
  const tag = b[o]; let l = b[o + 1], h = 2
  if (l & 128) { const n = l & 127; if (n < 1 || n > 4) throw new Error('DER non valido'); if (o + 2 + n > b.length) return null; l = 0; for (let i = 0; i < n; i++) l = l * 256 + b[o + 2 + i]; h += n }
  return { tag, start: o + h, end: o + h + l }
}
export interface Request { version: number; auth?: string; destination?: string; pcb?: string; x224?: Uint8Array }

/** null = servono altri byte. */
export function parseRequest(b: Uint8Array): Request | null {
  const seq = read(b, 0); if (!seq) return null
  if (seq.tag !== 0x30 || seq.end > 1 << 20) throw new Error(tr`Richiesta RDP non valida`)
  if (b.length < seq.end) return null
  const r: Request = { version: 0 }
  for (let o = seq.start; o < seq.end;) {
    const f = read(b, o); if (!f || f.end > seq.end) throw new Error('DER non valido')
    const v = read(b, f.start); if (!v || v.end > f.end) throw new Error('DER non valido')
    const body = b.slice(v.start, v.end)
    switch (f.tag & 31) {
      case 0: r.version = body.subarray(0, 6).reduce((n, x) => n * 256 + x, 0); break
      case 2: r.destination = text(body); break
      case 3: r.auth = text(body); break
      case 5: r.pcb = text(body); break
      case 6: r.x224 = body; break
    }
    o = f.end
  }
  if (r.version !== VERSION) throw new Error('Versione RDCleanPath non supportata')
  return r
}
export const response = (x224: Uint8Array, chain: Uint8Array[], addr: string) => tlv(0x30, cat(
  ctx(0, int(VERSION)), ctx(6, tlv(4, x224)), ctx(7, tlv(0x30, cat(...chain.map(c => tlv(4, c))))), ctx(9, tlv(0x0c, new TextEncoder().encode(addr))),
))
export const failure = (code: number, x224?: Uint8Array) => tlv(0x30, cat(
  ctx(0, int(VERSION)), ctx(1, tlv(0x30, ctx(0, int(code)))), ...(x224 ? [ctx(6, tlv(4, x224))] : []),
))
