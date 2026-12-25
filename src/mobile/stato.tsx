import { useEffect, useState } from 'preact/hooks'
import LINUX from '../../src-tauri/src/mon/linux.sh'
import WINDOWS from '../../src-tauri/src/mon/windows.ps1'
import { tr } from '../shared/i18n'
import { type Act, type Out, type Panel, panels, PROBE } from '../shared/pannelli'
import { type Detail, fromWindows, KEEP, linux, type Point, point, powershell, Reader, type Stat } from '../shared/stato'
import type { Session } from '../shared/types'
import { Icon } from '../ui/icons'
import { type Api, PANELS, PanelView } from '../ui/pannelli'
import { StatView } from '../ui/vista'
import { ask, N, on } from './core'

/** Il minimo che serve di una scheda. `run` cambia a ogni collegamento. */
export interface Live { id: string; run: number; s: Session; state: 'apre' | 'aperta' | 'chiusa'; why?: string; inside?: { run: string; name: string } }
/** Un server intero: non un container aperto dentro a un server, e non un apparato vecchio, che spesso accetta un solo canale. */
export const whole = (t: Live) => (t.s.kind === 'ssh' || t.s.kind === 'mosh') && !t.inside && !t.s.legacy
export const read = (id: string, script: string, secs = 60) => ask<Out>(r => N.exec(r, id, script, secs))

/** Legge lo stato finché non la si ferma, con le stesse regole di src-tauri/src/mon.rs. `null` = questo server non dà dati. */
function follow(id: string, what: 'base' | 'detail', show: (v: Stat | Detail | null) => void) {
  let key = '', win = false, seen = false, t = 0, r = new Reader(what)
  const quit = () => { if (key) N.unwatch(key); key = ''; clearTimeout(t) }, wait = () => { clearTimeout(t); t = window.setTimeout(ended, 40000) }
  const go = () => { quit(); key = crypto.randomUUID(); r = new Reader(what); wait(); win ? N.watch(key, id, powershell(WINDOWS), '') : N.watch(key, id, 'sh', linux(LINUX, what)) }
  const none = () => { quit(); if (what === 'base') show(null) }, windows = () => { if (what !== 'base' || win) return none(); win = true; go() }
  function ended() { seen ? none() : windows() }
  const line = (l: string) => {
    if (l === '@@win') return windows(); if (l === '@@no') return none(); if (l === '@@again') return go()
    if (!l.startsWith('@@w')) { const v = r.line(l); if (v) { seen = true; show(v) } return } try { const v = fromWindows(JSON.parse(l.slice(3))); seen = true; show(v) } catch { /* riga rovinata: arriva la prossima */ }
  }
  const off = [on('watch', d => { if (d.key !== key) return; wait(); /* sono righe intere: dopo l'ultimo a capo non c'è niente */ for (const l of d.text.split('\n').slice(0, -1)) { if (d.key !== key) return; line(l.replace(/\r$/, '')) } }), on('watched', k => { if (k === key) ended() })]; go()
  return () => { quit(); off.forEach(f => f()) }
}

/** Quali pannelli ha un server. Si chiede una volta per collegamento. */
const has = new Map<string, Promise<Panel[]>>()
export function panelsOf(t: Live) { const k = `${t.id} ${t.run}`; let p = has.get(k); if (!p) { p = whole(t) ? read(t.id, PROBE, 30).then(panels, () => { has.delete(k); return [] }) : Promise.resolve([]); has.set(k, p) } return p }
export interface Tools { toast: (m: string) => void; sure: (title: string, text: string, ok: string, danger: boolean) => Promise<boolean>; shell: (s: Session, inside: { run: string; name: string }) => void }
export const apiOf = (t: Live, x: Tools): Api => ({
  id: t.id, toast: x.toast, read: (s, secs) => read(t.id, s, secs), shell: (run, name) => x.shell(t.s, { run, name }),
  async act(a: Act) { if (a.title && !await x.sure(a.title, `${a.text ? a.text + '\n\n' : ''}${t.s.name} (${t.s.host})\n${a.cmd}`, a.ok ?? tr`Continua`, !!a.danger)) return null; return read(t.id, a.script, a.secs ?? 120) },
})

/** In secondo piano non si legge niente: consumerebbe batteria e rete per uno schermo spento. */
function useFront() { const [v, f] = useState(true); useEffect(() => { const off = [on('pause', () => f(false)), on('resume', () => f(true))]; return () => off.forEach(x => x()) }, []); return v }

export function StatPage({ t, tools, back, term }: { t: Live; tools: Tools; back: () => void; term: () => void }) {
  const front = useFront(), [seg, setSeg] = useState<'stato' | Panel>('stato'), [more, setMore] = useState<Panel[]>([]), [d, setD] = useState<{ now?: Stat; none?: boolean; hist: Point[]; det?: Detail }>({ hist: [] }), key = `${t.id} ${t.run}`, live = t.state === 'aperta', see = seg !== 'stato' && more.includes(seg) ? seg : 'stato'
  useEffect(() => { setMore([]); if (!live) return; let ok = true; void panelsOf(t).then(l => { if (ok) setMore(l) }); return () => { ok = false } }, [key, live])
  useEffect(() => {
    if (!live || !front || see !== 'stato') return; setD({ hist: [] })
    const off = [follow(t.id, 'base', v => setD(x => v ? { ...x, now: v as Stat, none: false, hist: [...x.hist.slice(1 - KEEP), point(v as Stat)] } : { ...x, now: undefined, none: true })), follow(t.id, 'detail', v => setD(x => ({ ...x, det: v as Detail })))]; return () => off.forEach(f => f())
  }, [key, live, front, see])
  const body = () => {
    if (!live) return <div class="dash-off"><p>{t.state === 'apre' ? tr`Collegamento…` : t.why || tr`Disconnesso`}</p><button class="btn" onClick={term}>{tr`Vai al terminale`}</button></div>
    if (see !== 'stato') return <PanelView key={`${key} ${see}`} p={see} api={apiOf(t, tools)} />
    return d.now ? <StatView s={d.now} hist={d.hist} det={d.det} title={t.s.name} /> : <p class="empty">{d.none ? tr`Questo server non fornisce dati` : tr`Leggo lo stato del server…`}</p>
  }
  return <div class="page statp"><header><button class="ib" aria-label={tr`Indietro`} onClick={back}><span class="back"><Icon n="chevron" s={20} /></span></button><h1>{t.s.name}<small>{t.s.host}</small></h1><button class="ib" aria-label={tr`Vai al terminale`} onClick={term}><Icon n="terminal" s={20} /></button></header>
    {!!more.length && live && <div class="seg" role="tablist">{(['stato', ...more] as const).map(k => <button role="tab" aria-selected={see === k} class={see === k ? 'on' : ''} onClick={() => setSeg(k)}>{k === 'stato' ? tr`Stato` : PANELS()[k]}</button>)}</div>}
    <div class="dash-body">{body()}</div></div>
}
