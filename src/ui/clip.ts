// Clipboard for the remote desktop. The RDP library uses the internal browser's, which asks for a permission (and if it
// was denied never asks again): here it is replaced with Plancia's.
import { call } from './lib'

type Parts = Record<string, Blob>
/** The same shape as the browser's, but it is available everywhere and accepts the same three types. */
class Item {
  constructor(private parts: Parts) {}
  get types() {
    return Object.keys(this.parts)
  }
  async getType(t: string) {
    const b = this.parts[t]
    if (!b) throw new Error(t)
    return b
  }
}
const b64 = (b: Blob) =>
  new Promise<string>((yes, no) => {
    const r = new FileReader()
    r.onload = () => yes(String(r.result).split(',')[1] ?? '')
    r.onerror = () => no(r.error)
    r.readAsDataURL(b)
  })
const plain = (t: string) => t.replace(/\r\n/g, '\n')
let on = false,
  who = ''

/**
 * An RDP window can hold several desktops: each receives and writes the clipboard only while it is being used (`mine`).
 * The library keeps reading for those behind too: here what is about to leave is stopped, and the last one leaves when
 * the desktop comes back to the front (`flush`).
 */
export function gated(Backend: any, mine: () => boolean) {
  let held: any, send: ((d: any) => Promise<void>) | undefined
  function SessionBuilder() {
    const b = new Backend.SessionBuilder(),
      got = b.remoteClipboardChangedCallback.bind(b),
      go = b.connect.bind(b)
    b.remoteClipboardChangedCallback = (f: (d: any) => void) =>
      got((d: any) => {
        if (mine()) f(d)
      })
    b.connect = async () => {
      const s = await go(),
        out = s.onClipboardPaste.bind(s)
      send = out
      s.onClipboardPaste = async (d: any) => {
        if (mine()) {
          held = undefined
          await out(d)
        } else held = d
      }
      return s
    }
    return b
  }
  return {
    module: { ...Backend, SessionBuilder },
    flush: () => {
      if (held && send && mine()) {
        const d = held
        held = undefined
        void send(d).catch(() => {})
      }
    },
  }
}
export function nativeClipboard(id: string) {
  who = id
  if (on) return
  on = true
  let key = '',
    last: Item[] = [],
    mine: string | undefined,
    next = 0,
    busy: Promise<Item[]> | undefined
  addEventListener('focus', () => {
    next = 0
  })
  const fetch = async () => {
    const t = performance.now(),
      v = await call<{ key: string; text?: string; html?: string; png?: string } | null>('clipGet', who, key).catch(
        () => null,
      )
    // Where reading is expensive (large images) it is looked at less often.
    next = performance.now() + Math.max(200, (performance.now() - t) * 10)
    if (!v) return last
    key = v.key
    // It is the one that has just arrived from the remote desktop: it must not be sent back in another form.
    if (v.text !== undefined && plain(v.text) === mine) return last
    mine = undefined
    const p: Parts = {}
    if (v.text) p['text/plain'] = new Blob([v.text], { type: 'text/plain' })
    if (v.html) p['text/html'] = new Blob([v.html], { type: 'text/html' })
    if (v.png) p['image/png'] = new Blob([Uint8Array.from(atob(v.png), c => c.charCodeAt(0))], { type: 'image/png' })
    return (last = [new Item(p)])
  }
  const read = () =>
    (busy ??= (performance.now() < next ? Promise.resolve(last) : fetch()).finally(() => {
      busy = undefined
    }))
  const write = async ([i]: Item[]) => {
    await busy?.catch(() => {})
    const has = async (t: string) => (i.types.includes(t) ? i.getType(t) : undefined),
      text = await (await has('text/plain'))?.text(),
      png = await has('image/png')
    await call('clipSet', who, {
      text,
      html: await (await has('text/html'))?.text(),
      png: png && !text ? await b64(png) : undefined,
    })
    last = [i]
    mine = text === undefined ? undefined : plain(text)
    if (!text) {
      const v = await call<{ key: string } | null>('clipGet', who, key).catch(() => null)
      if (v) key = v.key
    }
  }
  const ask = navigator.permissions?.query?.bind(navigator.permissions)
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { read, write } })
  Object.defineProperty(window, 'ClipboardItem', { configurable: true, writable: true, value: Item })
  Object.defineProperty(navigator, 'permissions', {
    configurable: true,
    value: {
      query: async (d: any) => (d.name === 'clipboard-read' ? { state: 'granted', addEventListener() {} } : ask!(d)),
    },
  })
}
