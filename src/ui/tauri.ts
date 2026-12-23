// Collega la stessa interfaccia al motore in Rust. Va importato prima di tutto il resto.
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
const me = getCurrentWebviewWindow(), wait: [string, any][] = []; let go: ((e: string, d: any) => void) | undefined
// I primi comandi aspettano che l'ascolto sia attivo: nessuna domanda o risposta si perde all'avvio.
const ready = me.listen<[string, any]>('plancia', ({ payload: [e, d] }) => go ? go(e, d) : wait.push([e, d]))
window.plancia = { call: async (method, ...args) => { await ready; return invoke('call', { method, args: args.map(a => a === undefined ? null : a) }) }, on: f => { go = f; for (const [e, d] of wait.splice(0)) f(e, d) }, pathOf: () => '', piece: async (id, b) => { await invoke('piece', b, { headers: { 'x-id': id } }) } }
window.open = u => { void window.plancia.call('openUrl', String(u)); return null }
// La finestra senza bordi si sposta dalla barra in alto.
addEventListener('mousedown', e => { const t = e.target as HTMLElement; if (e.button === 0 && e.detail === 1 && location.hash.startsWith('#desktop=') && t.closest?.('.bar') && !t.closest('button,input,.rdp-menu')) void me.startDragging() })
