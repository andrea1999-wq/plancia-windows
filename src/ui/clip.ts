// Appunti per il desktop remoto. La libreria RDP usa quelli del browser interno, che chiede un permesso (e se è stato negato non lo richiede più): qui li sostituiamo con quelli di Plancia.
import { call } from './lib'

type Parts = Record<string, Blob>
/** Stessa forma di quello del browser, ma c'è ovunque e accetta gli stessi tre tipi. */
class Item { constructor(private parts: Parts) { } get types() { return Object.keys(this.parts) } async getType(t: string) { const b = this.parts[t]; if (!b) throw new Error(t); return b } }
const b64 = (b: Blob) => new Promise<string>((yes, no) => { const r = new FileReader(); r.onload = () => yes(String(r.result).split(',')[1] ?? ''); r.onerror = () => no(r.error); r.readAsDataURL(b) })
const plain = (t: string) => t.replace(/\r\n/g, '\n')
let on = false, who = ''

/** Una finestra RDP può tenere più desktop: ognuno riceve e scrive gli appunti solo mentre lo si usa (`mine`). La libreria continua a leggere anche per quelli dietro: qui si ferma quello che sta per partire, e l'ultimo parte quando il desktop torna davanti (`flush`). */
export function gated(Backend: any, mine: () => boolean) {
  let held: any, send: ((d: any) => Promise<void>) | undefined
  function SessionBuilder() {
    const b = new Backend.SessionBuilder(), got = b.remoteClipboardChangedCallback.bind(b), go = b.connect.bind(b)
    b.remoteClipboardChangedCallback = (f: (d: any) => void) => got((d: any) => { if (mine()) f(d) })
    b.connect = async () => { const s = await go(), out = s.onClipboardPaste.bind(s); send = out; s.onClipboardPaste = async (d: any) => { if (mine()) { held = undefined; await out(d) } else held = d }; return s }
    return b
  }
  return { module: { ...Backend, SessionBuilder }, flush: () => { if (held && send && mine()) { const d = held; held = undefined; void send(d).catch(() => { }) } } }
}
export function nativeClipboard(id: string) {
  who = id; if (on) return; on = true
  let key = '', last: Item[] = [], mine: string | undefined, next = 0, busy: Promise<Item[]> | undefined
  addEventListener('focus', () => { next = 0 })
  const fetch = async () => {
    const t = performance.now(), v = await call<{ key: string; text?: string; html?: string; png?: string } | null>('clipGet', who, key).catch(() => null)
    // Dove leggere costa (immagini grandi) si guarda meno spesso.
    next = performance.now() + Math.max(200, (performance.now() - t) * 10); if (!v) return last; key = v.key
    // È quello appena arrivato dal desktop remoto: non va rimandato indietro in un'altra forma.
    if (v.text !== undefined && plain(v.text) === mine) return last
    mine = undefined; const p: Parts = {}; if (v.text) p['text/plain'] = new Blob([v.text], { type: 'text/plain' }); if (v.html) p['text/html'] = new Blob([v.html], { type: 'text/html' }); if (v.png) p['image/png'] = new Blob([Uint8Array.from(atob(v.png), c => c.charCodeAt(0))], { type: 'image/png' })
    return last = [new Item(p)]
  }
  const read = () => busy ??= (performance.now() < next ? Promise.resolve(last) : fetch()).finally(() => { busy = undefined })
  const write = async ([i]: Item[]) => {
    await busy?.catch(() => { }); const has = async (t: string) => i.types.includes(t) ? i.getType(t) : undefined, text = await (await has('text/plain'))?.text(), png = await has('image/png'); await call('clipSet', who, { text, html: await (await has('text/html'))?.text(), png: png && !text ? await b64(png) : undefined })
    last = [i]; mine = text === undefined ? undefined : plain(text); if (!text) { const v = await call<{ key: string } | null>('clipGet', who, key).catch(() => null); if (v) key = v.key }
  }
  const ask = navigator.permissions?.query?.bind(navigator.permissions)
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { read, write } }); Object.defineProperty(window, 'ClipboardItem', { configurable: true, writable: true, value: Item })
  Object.defineProperty(navigator, 'permissions', { configurable: true, value: { query: async (d: any) => d.name === 'clipboard-read' ? { state: 'granted', addEventListener() { } } : ask!(d) } })
}
