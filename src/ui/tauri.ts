// Connects the same interface to the engine in Rust. It must be imported before everything else.
import { Channel, invoke } from '@tauri-apps/api/core'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
const me = getCurrentWebviewWindow(),
  wait: [string, any][] = []
let go: ((e: string, d: any) => void) | undefined
// The first commands wait until it is listening: no question or answer gets lost at the start.
const ready = me.listen<[string, any]>('plancia', ({ payload: [e, d] }) => (go ? go(e, d) : wait.push([e, d])))
window.plancia = {
  call: async (method, ...args) => {
    await ready
    return invoke('call', { method, args: args.map(a => (a === undefined ? null : a)) })
  },
  on: f => {
    go = f
    for (const [e, d] of wait.splice(0)) f(e, d)
  },
  pathOf: () => '',
  piece: async (id, b) => {
    await invoke('piece', b, { headers: { 'x-id': id } })
  },
  screen: async (id, draw) => {
    const output = new Channel<string | ArrayBuffer>()
    output.onmessage = text => draw(typeof text === 'string' ? text : new Uint8Array(text))
    await ready
    await invoke('screen', { id, output })
  },
}
window.open = u => {
  void window.plancia.call('openUrl', String(u))
  return null
}
// The window without borders is moved from the bar at the top.
addEventListener('mousedown', e => {
  const t = e.target as HTMLElement
  if (
    e.button === 0 &&
    e.detail === 1 &&
    location.hash.startsWith('#desktop=') &&
    t.closest?.('.bar') &&
    !t.closest('button,input,.rdp-menu')
  )
    void me.startDragging()
})
