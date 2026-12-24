import { useEffect, useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import type { Session } from '../shared/types'
import { Icon } from '../ui/icons'
import { ask, filesRoute, hue, N, on } from './core'

export interface Entry { name: string; dir: boolean; link: boolean; size: number; mtime: number }
export interface FileTab { id: string; s: Session; state: 'apre' | 'aperta' | 'chiusa'; why?: string; via?: string; dir: string; items: Entry[]; busy?: string; work?: { name: string; done: number; total: number }; user?: string; password?: string }
type Up = (p: Partial<FileTab>) => void
interface Tools { toast: (m: string) => void; prompt: (title: string, label: string, ok: string, value?: string) => Promise<string | null>; sure: (title: string, text: string, ok: string) => Promise<boolean> }

export const join = (dir: string, n: string) => (dir.endsWith('/') ? dir : dir + '/') + n, up = (d: string) => { const i = d.replace(/\/+$/, '').lastIndexOf('/'); return i <= 0 ? '/' : d.slice(0, i) }
const size = (n: number) => { let i = 0; while (n >= 1000 && i < 4) { n /= 1024; i++ } return n.toLocaleString(getLang(), { maximumFractionDigits: i && n < 10 ? 1 : 0 }) + ' ' + ['B', 'KB', 'MB', 'GB', 'TB'][i] }
const when = (t: number) => t ? new Date(t * 1000).toLocaleString(getLang(), { dateStyle: 'short', timeStyle: 'short' }) : ''
const run = <T,>(id: string, op: string, a = '', b = '') => ask<T>(r => N.filesDo(r, id, op, a, b))

export async function load(t: FileTab, dir: string, set: Up) {
  set({ busy: tr`Leggo la cartella…` })
  try { const l = await run<Entry[]>(t.id, 'list', dir); l.sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name, getLang(), { numeric: true })); set({ dir, items: l }) } finally { set({ busy: undefined }) }
}
export async function start(t: FileTab, set: Up) {
  set({ state: 'apre', why: undefined, via: undefined }); try { const home = await ask<string>(r => N.filesOpen(r, t.id, JSON.stringify(filesRoute(t.s, t.user, t.password)))); set({ state: 'aperta' }); await load(t, t.dir || home, set) } catch (e: any) { N.filesClose(t.id); set({ state: 'chiusa', why: e.message }) }
}

export function FilesView({ t, set, back, shut, again, tools }: { t: FileTab; set: Up; back: () => void; shut: () => void; again: () => void; tools: Tools }) {
  const [pick, setPick] = useState<Entry | null>(null), [menu, setMenu] = useState(false), [hidden, setHidden] = useState(false)
  useEffect(() => on('progress', d => { if (d.id === t.id) set({ work: { name: d.name, done: d.done, total: d.total } }) }), [t.id])
  /** Esegue, rilegge la cartella e mostra l'errore senza chiudere la sessione. */
  const act = async (f: () => Promise<string | void>) => { setPick(null); setMenu(false); tools.toast(''); try { const m = await f(); await load(t, t.dir, set); if (m) tools.toast(m) } catch (e: any) { tools.toast(e.message) } finally { set({ work: undefined, busy: undefined }) } }
  const go = (d: string) => { void load(t, d, set).catch(e => tools.toast(e.message)) }, list = t.items.filter(e => hidden || e.name[0] !== '.'), top = t.dir === '/' || !t.dir, free = !t.busy && !t.work && t.state === 'aperta'
  return <div class="page"><header><button class="ib" aria-label={tr`Elenco server`} onClick={back}><span class="back"><Icon n="chevron" s={20} /></span></button><h1>{hue(t.s) && <i class="blob" style={hue(t.s)} />}{t.s.name}<small>{t.via ? `VPN ${t.via} · ` : ''}{t.dir || t.s.host}</small></h1><button class="ib" aria-label={tr`Altro`} onClick={() => setMenu(!menu)}><Icon n="list" s={20} /></button></header>
    {menu && <div class="menu"><button disabled={!free} onClick={() => { setMenu(false); go(t.dir) }}>{tr`Aggiorna`}</button><button onClick={() => { setHidden(!hidden); setMenu(false) }}>{hidden ? tr`Nascondi i file nascosti` : tr`Mostra i file nascosti`}</button><button disabled={!free} onClick={() => act(async () => { const n = await tools.prompt(tr`Nuova cartella`, tr`Nome`, tr`Crea`); if (n) await run(t.id, 'mkdir', join(t.dir, n)) })}>{tr`Nuova cartella`}</button><button class="redt" onClick={shut}>{tr`Chiudi sessione`}</button></div>}
    <div class="list" onClick={() => setMenu(false)}>{t.state === 'aperta' && !top && <button class="item" disabled={!free} onClick={() => go(up(t.dir))}><Icon n="folder" s={20} /><div><b>..</b><small>{tr`Cartella superiore`}</small></div></button>}
      {list.map(e => <div class="item"><button class="hit" disabled={!free} onClick={() => e.dir ? go(join(t.dir, e.name)) : setPick(e)}><Icon n={e.dir ? 'folder' : 'file'} s={20} /><div><b>{e.name}</b><small>{[e.dir ? '' : size(e.size), when(e.mtime)].filter(Boolean).join(' · ')}</small></div></button>{e.dir && <button class="ib" aria-label={tr`Altro per ${e.name}`} disabled={!free} onClick={() => setPick(e)}><Icon n="edit" s={17} /></button>}</div>)}
      {t.state === 'aperta' && !t.busy && !list.length && <p class="none">{tr`Cartella vuota`}</p>}</div>
    {(t.busy || t.state === 'apre') && !t.work && <div class="toast">{t.state === 'apre' ? tr`Collegamento…` : t.busy}</div>}
    {t.work && <div class="ended"><b>{t.work.name}</b><progress max={t.work.total || 1} value={t.work.done} /><div class="acts"><small>{size(t.work.done)} / {size(t.work.total)}</small><button class="btn" onClick={() => N.filesStop(t.id)}>{tr`Annulla`}</button></div></div>}
    {t.state === 'chiusa' && <div class="ended"><b>{t.why}</b><div class="acts"><button class="btn" onClick={shut}>{tr`Chiudi`}</button><button class="btn main" onClick={again}>{tr`Ricollega`}</button></div></div>}
    {free && <button class="fab" aria-label={tr`Carica un file`} onClick={() => act(async () => { const n = await ask<number>(r => N.filesPut(r, t.id, join(t.dir, ''))); return n ? tr`File caricati: ${n}` : undefined })}><Icon n="plus" s={26} /></button>}
    {pick && <div class="veil" onClick={e => { if (e.target === e.currentTarget) setPick(null) }}><div class="sheet"><h2>{pick.name}</h2>{!pick.dir && <p class="pre">{size(pick.size)}</p>}
      {!pick.dir && <button class="btn main" onClick={() => { const e = pick; void act(async () => { const n = await ask<string | null>(r => N.filesGet(r, t.id, join(t.dir, e.name), e.name, String(e.size))); return n ? tr`${n} scaricato` : undefined }) }}>{tr`Scarica`}</button>}
      <button class="btn" onClick={() => { const e = pick; void act(async () => { const n = await tools.prompt(tr`Rinomina`, tr`Nome nuovo`, tr`Rinomina`, e.name); if (n && n !== e.name) await run(t.id, 'rename', join(t.dir, e.name), join(t.dir, n)) }) }}>{tr`Rinomina`}</button>
      <button class="btn redt" onClick={() => { const e = pick; void act(async () => { if (await tools.sure(tr`Eliminare ${e.name}?`, tr`Non si può annullare.`, tr`Elimina`)) await run(t.id, 'remove', join(t.dir, e.name), e.dir ? 'dir' : '') }) }}>{tr`Elimina`}</button><button class="btn" onClick={() => setPick(null)}>{tr`Chiudi`}</button></div></div>}</div>
}
