import { useEffect, useRef, useState } from 'preact/hooks'
import type { Session } from '../shared/types'
import { Icon } from '../ui/icons'
import { tr } from '../shared/i18n'
import { deskChannel, N } from './core'
import type { Desk, Key } from './rdp'

export interface DeskTab { id: string; s: Session; state: 'apre' | 'aperta' | 'chiusa'; why?: string; via?: string; user: string; password?: string; desk?: Desk; canvas: HTMLCanvasElement; run: number; stop?: () => void }
/** Il motore RDP pesa qualche MB: si carica solo quando serve. */
const engine = (): Promise<typeof import('./rdp')> => { const f = './rdp.js'; return import(f) }, vnc = (): Promise<typeof import('./vnc')> => { const f = './vnc.js'; return import(f) }
export interface Asks { login(t: DeskTab, user: boolean): Promise<{ username: string; password: string } | null>; trust(id: string, label: string, print: string): Promise<boolean> }

/** Lo schermo del PC segue l'orientamento del telefono; ruotando si adatta. */
function dims(el: HTMLElement) { const w = el.clientWidth || 400, h = el.clientHeight || 700, wide = w > h, k = wide ? 760 / h : 820 / w; return { width: Math.min(2400, Math.round(w * k)) & ~3, height: Math.min(2400, Math.round(h * k)) & ~1 } }

export function start(t: DeskTab, box: HTMLElement, upd: (p: Partial<DeskTab>) => void, asks: Asks) {
  const run = ++t.run; t.stop?.(); upd({ state: 'apre', why: undefined, via: undefined, desk: undefined })
  const mine = () => t.run === run, m = /^([^\\]+)\\(.+)$/.exec(t.user), domain = m && m[1] !== '.' ? m[1] : t.s.domain
  void (async () => {
    try {
      const channel = deskChannel(t.id, t.s), closed = (why: string) => { if (mine()) { t.password = t.s.password; upd({ state: 'chiusa', why, desk: undefined }) } }, resized = () => upd({}); t.stop = () => channel.close()
      if (t.s.kind === 'vnc') {
        const e = await vnc(); if (!mine()) return; await channel.raw(); if (!mine()) return channel.close(); const label = `${t.s.host}:${t.s.port}`
        const desk = await e.connect({ user: t.user, password: t.password, channel, resized, closed, login: u => asks.login(t, u), trust: f => asks.trust('vnc:' + label, label, f), canvas: c => { t.canvas.replaceWith(c); t.canvas = c } }); if (!mine()) return desk.close(); return upd({ state: 'aperta', desk })
      }
      const e = await engine(); if (!mine()) return
      const desk = await e.connect({ canvas: t.canvas, host: `${t.s.host}:${t.s.port}`, user: m ? m[2] : t.user, password: t.password ?? '', domain, ...dims(box), channel, resized, closed })
      if (!mine()) return desk.close(); upd({ state: 'aperta', desk })
    } catch (x: any) { if (mine()) upd({ state: 'chiusa', why: x.message }) }
  })()
}

const MODS: [Key, string][] = [['ctrl', 'Ctrl'], ['alt', 'Alt'], ['win', 'Win'], ['shift', 'Shift']]
export const mods = new Set<Key>()
/** Rilascia i tasti "appiccicosi" dopo il primo tasto battuto. */
export function typed(t: DeskTab, text: string, bump: () => void) { t.desk?.text(text); if (mods.size) { for (const k of mods) t.desk?.hold(k, false); mods.clear(); bump() } }

/** Tasti che arrivano come eventi: Invio e Canc di molte tastiere a schermo, e le tastiere Bluetooth. */
const NAMED: Record<string, Key> = { Enter: 'enter', Backspace: 'back', Tab: 'tab', Escape: 'esc', Delete: 'del', Home: 'home', End: 'end', PageUp: 'pgup', PageDown: 'pgdn', ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right' }, HELD: Record<string, Key> = { Control: 'ctrl', Alt: 'alt', Meta: 'win', Shift: 'shift' }
function physical(t: DeskTab, e: KeyboardEvent, down: boolean, bump: () => void) {
  const h = HELD[e.key]; if (e.isComposing || e.key === 'Unidentified') return; e.preventDefault()
  if (h) return t.desk?.hold(h, down); if (!down) return
  const k = NAMED[e.key] ?? (/^F\d+$/.test(e.key) ? e.key.toLowerCase() as Key : undefined); if (k) { t.desk?.key(k); if (mods.size) typed(t, '', bump) } else if (e.key.length === 1) typed(t, e.key, bump)
}

export function DeskView({ t, free, bump, back, shut, again }: { t: DeskTab; free: boolean; bump: () => void; back: () => void; shut: () => void; again: (box: HTMLElement) => void }) {
  const box = useRef<HTMLDivElement>(null), keys = useRef<HTMLTextAreaElement>(null), view = useRef({ z: 1, x: 0, y: 0 }), [menu, setMenu] = useState(false), [zoomed, setZ] = useState(false), full = useRef({ w: 0, h: 0 }), last = useRef(0)
  const fit = () => { const b = box.current!, c = t.canvas, k = Math.min(b.clientWidth / c.width, full.current.h / c.height || 1); return { k, w: c.width * k, h: c.height * k } }
  const place = () => {
    const b = box.current; if (!b || !t.canvas.width) return
    const f = fit(), v = view.current, w = f.w * v.z, h = f.h * v.z, cl = (p: number, size: number, room: number) => size <= room ? (room - size) / 2 : Math.max(room - size, Math.min(0, p))
    v.x = cl(v.x, w, b.clientWidth); v.y = cl(v.y, h, b.clientHeight); t.canvas.style.cssText = `position:absolute;left:0;top:0;transform-origin:0 0;transform:translate(${v.x}px,${v.y}px) scale(${f.k * v.z})`; setZ(v.z > 1.02)
  }
  useEffect(() => {
    const b = box.current!; b.append(t.canvas); full.current = { w: b.clientWidth, h: b.clientHeight }; let timer = 0, seen = b.clientHeight
    const ro = new ResizeObserver(() => {
      // Cambia la larghezza = telefono ruotato. Cambia solo l'altezza = tastiera: lo schermo remoto resta com'è.
      if (b.clientWidth !== full.current.w) { full.current = { w: b.clientWidth, h: b.clientHeight }; view.current = { z: 1, x: 0, y: 0 }; clearTimeout(timer); timer = window.setTimeout(() => { full.current.h = b.clientHeight; const d = dims(b); t.desk?.resize(d.width, d.height); place() }, 400) }
      else {
        // La tastiera si è aperta: si tiene in vista il punto toccato per ultimo.
        if (b.clientHeight < seen && last.current) { const f = fit(), v = view.current; v.y = b.clientHeight / 2 - last.current * f.k * v.z }
        full.current.h = Math.max(full.current.h, b.clientHeight)
      }
      seen = b.clientHeight
      place()
    }); ro.observe(b); place()
    const pts = new Map<number, { x: number; y: number }>(); let mode: '' | 'tocco' | 'sposta' | 'due' | 'trascina' = '', at = { x: 0, y: 0 }, hold = 0, tap = { t: 0, x: 0, y: 0 }, span = 0, mid = { x: 0, y: 0 }, turn = 0
    const rel = (e: PointerEvent) => { const r = b.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top } }
    const map = (p: { x: number; y: number }) => { const f = fit(), v = view.current, c = t.canvas; return [Math.max(0, Math.min(c.width - 1, Math.round((p.x - v.x) / (f.k * v.z)))), Math.max(0, Math.min(c.height - 1, Math.round((p.y - v.y) / (f.k * v.z))))] as const }
    const two = () => { const [a, c] = [...pts.values()]; return { d: Math.hypot(a.x - c.x, a.y - c.y), x: (a.x + c.x) / 2, y: (a.y + c.y) / 2 } }
    const down = (e: PointerEvent) => {
      e.preventDefault(); b.setPointerCapture(e.pointerId); pts.set(e.pointerId, rel(e)); setMenu(false); clearTimeout(hold)
      if (pts.size === 2) { if (mode === 'trascina') t.desk?.button(0, false); mode = 'due'; const m = two(); span = m.d; mid = m; return }
      if (pts.size > 2) return
      mode = 'tocco'; at = rel(e); turn = 0; hold = window.setTimeout(() => { if (mode !== 'tocco') return; mode = 'trascina'; navigator.vibrate?.(15); t.desk?.move(...map(at)) }, 450)
    }
    let dragged = false
    const move = (e: PointerEvent) => {
      const old = pts.get(e.pointerId); if (!old) return; const p = rel(e); pts.set(e.pointerId, p); const v = view.current
      if (mode === 'due' && pts.size === 2) { const m = two(), z = Math.max(1, Math.min(5, v.z * m.d / (span || 1))), f = z / v.z; v.x = m.x - (mid.x - v.x) * f; v.y = m.y - (mid.y - v.y) * f; v.z = z; span = m.d; mid = m; return place() }
      if (mode === 'tocco' && Math.hypot(p.x - at.x, p.y - at.y) > 9) { clearTimeout(hold); mode = 'sposta' }
      if (mode === 'sposta') { if (v.z > 1.02 || b.clientHeight < fit().h - 2) { v.x += p.x - old.x; v.y += p.y - old.y; place() } else { turn += p.y - old.y; if (Math.abs(turn) > 14) { t.desk?.move(...map(at)); t.desk?.wheel(turn * 3); turn = 0 } } }
      if (mode === 'trascina') { if (!dragged && Math.hypot(p.x - at.x, p.y - at.y) > 6) { dragged = true; t.desk?.button(0, true) } if (dragged) t.desk?.move(...map(p)) }
    }
    const up = (e: PointerEvent) => {
      if (!pts.delete(e.pointerId)) return; clearTimeout(hold); if (pts.size) return
      if (e.type === 'pointerup') {
        // Secondo tocco vicino e veloce: stessa posizione, così Windows lo vede come doppio clic.
        if (mode === 'tocco') { const near = Date.now() - tap.t < 400 && Math.hypot(at.x - tap.x, at.y - tap.y) < 28, p = near ? tap : at; tap = { t: near ? 0 : Date.now(), x: p.x, y: p.y }; const m = map(p); last.current = m[1]; t.desk?.click(...m) }
        if (mode === 'trascina' && !dragged) t.desk?.click(...map(at), 2)
      }
      if (dragged) t.desk?.button(0, false); dragged = false; mode = ''
    }
    const still = (e: Event) => e.preventDefault(); b.addEventListener('mousedown', still); b.addEventListener('pointerdown', down); b.addEventListener('pointermove', move); b.addEventListener('pointerup', up); b.addEventListener('pointercancel', up)
    if (t.state === 'apre' && !t.run) again(b)
    return () => { ro.disconnect(); clearTimeout(timer); clearTimeout(hold); t.canvas.remove(); N.typing(false); N.keyboard(false) }
  }, [t.id])
  // Tastiera Bluetooth: funziona subito. Quella a schermo si apre solo dal pulsante, così non copre il desktop.
  useEffect(() => {
    place(); const on = free && t.state === 'aperta'; N.typing(on); if (!on) return; const d = (e: KeyboardEvent) => physical(t, e, true, bump), u = (e: KeyboardEvent) => physical(t, e, false, bump)
    window.addEventListener('keydown', d); window.addEventListener('keyup', u); return () => { window.removeEventListener('keydown', d); window.removeEventListener('keyup', u) }
  })
  const type = () => { keys.current?.focus({ preventScroll: true }); N.keyboard(true) }
  const K = ({ l, f, on, a }: { l: any; f: () => void; on?: boolean; a?: string }) => <button class={on ? 'on' : ''} aria-label={a} aria-pressed={on} onPointerDown={e => e.preventDefault()} onMouseDown={e => e.preventDefault()} onClick={f}>{l}</button>
  const key = (k: Key) => () => { t.desk?.key(k); if (mods.size) typed(t, '', bump) }, mod = (k: Key) => () => { const on = !mods.has(k); on ? mods.add(k) : mods.delete(k); t.desk?.hold(k, on); bump() }
  return <div class="page termp"><header><button class="ib" aria-label={tr`Elenco server`} onClick={back}><span class="back"><Icon n="chevron" s={20} /></span></button><h1>{t.s.name}<small>{t.state === 'aperta' ? (t.via ? `VPN ${t.via} · ` : '') + t.s.host : t.state === 'apre' ? tr`Collegamento…` : tr`Disconnesso`}</small></h1>{zoomed && <button class="btn small" onClick={() => { view.current = { z: 1, x: 0, y: 0 }; place() }}>{tr`Intero`}</button>}<button class="ib" aria-label={tr`Altro`} onClick={() => setMenu(!menu)}><Icon n="list" s={20} /></button></header>
    {menu && <div class="menu"><button onClick={() => { t.desk?.cad(); setMenu(false) }}>{tr`Ctrl+Alt+Canc`}</button><button onClick={() => { t.desk?.hold('alt', true); t.desk?.key('f4'); t.desk?.hold('alt', false); setMenu(false) }}>{tr`Alt+F4 (chiudi finestra)`}</button><button class="redt" onClick={shut}>{tr`Chiudi sessione`}</button></div>}
    <div class="desk" ref={box} role="img" aria-label={tr`Schermo di ${t.s.name}`} />
    <textarea class="ghost" ref={keys} aria-label={tr`Tastiera verso il server`} autocapitalize="off" autocomplete="off" spellcheck={false} onInput={e => { const x = e.currentTarget.value; e.currentTarget.value = ''; if (x) typed(t, x, bump) }} />
    {t.state === 'apre' && <div class="ended"><b>{tr`Mi collego a ${t.s.name}…`}</b><div class="acts"><button class="btn" onClick={shut}>{tr`Annulla`}</button></div></div>}
    {t.state === 'chiusa' && <div class="ended"><b>{t.why}</b><div class="acts"><button class="btn" onClick={shut}>{tr`Chiudi`}</button><button class="btn main" onClick={() => again(box.current!)}>{tr`Ricollega`}</button></div></div>}
    <div class="keys"><K l={tr`Tastiera`} f={type} />{MODS.map(([k, l]) => <K l={k === 'shift' ? tr`Maiusc` : l} on={mods.has(k)} f={mod(k)} />)}<K l="Esc" f={key('esc')} /><K l="Tab" f={key('tab')} /><K l={tr`Canc`} f={key('del')} /><K l="←" a={tr`Sinistra`} f={key('left')} /><K l="↑" a={tr`Su`} f={key('up')} /><K l="↓" a={tr`Giù`} f={key('down')} /><K l="→" a={tr`Destra`} f={key('right')} /><K l={tr`Incolla`} f={() => { const x = N.paste(); if (x) typed(t, x.replace(/\r?\n/g, '\r'), bump) }} /><K l={tr`Inizio`} f={key('home')} /><K l={tr`Fine`} f={key('end')} /><K l={tr`Pag↑`} f={key('pgup')} /><K l={tr`Pag↓`} f={key('pgdn')} /></div></div>
}
