import { useEffect, useRef, useState } from 'preact/hooks'
import type { ComponentChildren } from 'preact'
import { getLang, tr } from '../shared/i18n'
import { Icon } from './icons'
import { activate, call, on, set, TabUi, ui, useUi } from './lib'

interface Net { name: string; rx: number; tx: number }
interface Proc { pid: number; name: string; cpu: number; rss: number }
interface Temp { name: string; label: string; c: number; model?: string }
interface Stat { host: string; os: string; kernel: string; model: string; virt?: string; windows?: boolean; up: number; load?: number[]; cpu: number; per: number[]; mem: { total: number; used: number }; swap: { total: number; used: number }; net: Net; nets: Net[]; io: { r: number; w: number }; temp: number | null; temps: Temp[]; disks: { mount: string; type: string; used: number; total: number }[] | null; gpu?: { name: string; use: number; used: number; total: number; c: number }[] | null; top?: Proc[]; big?: Proc[] }
interface Detail { top: Proc[]; big: Proc[]; count: number; failed?: string[]; reboot?: boolean; users?: number }
type Point = Record<'cpu' | 'load' | 'mem' | 'temp' | 'rx' | 'tx' | 'r' | 'w', number>
interface Live { now?: Stat; none?: boolean; hist: Point[]; det?: Detail }

/** Ultime letture di ogni scheda. Stanno fuori da `ui`: cambiano ogni 3 secondi e non devono ridisegnare tutta la finestra. */
const live = new Map<string, Live>(), subs = new Set<() => void>(), KEEP = 120, STEP = 3
const of = (id: string) => { let l = live.get(id); if (!l) live.set(id, l = { hist: [] }); return l }, tell = () => subs.forEach(f => f())
const part = (x: { used: number; total: number }) => x.total ? 100 * x.used / x.total : 0
const feed = (d: any) => { if (!ui.tabs.some(t => t.id === d.id)) return void live.delete(d.id); const l = of(d.id); if (d.none) { l.none = true; l.now = undefined } else { l.now = d; l.none = false; l.hist = [...l.hist.slice(1 - KEEP), { cpu: d.cpu, load: d.load?.[0] ?? 0, mem: part(d.mem), temp: d.temp ?? 0, rx: d.net.rx, tx: d.net.tx, r: d.io.r, w: d.io.w }] } tell() }
on('mon', feed); (window as any).__mon = feed
on('mon-detail', d => { if (ui.tabs.some(t => t.id === d.id)) { of(d.id).det = d; tell() } })
function useLive() { const [, f] = useState(0); useEffect(() => { const g = () => f(n => n + 1); subs.add(g); return () => { subs.delete(g) } }, []) }

/** La barra c'è per le sessioni SSH. Gli apparati vecchi (cifrature superate) spesso accettano un solo canale: lì non si prova. */
export function watched(t: TabUi) { return t.kind === 'ssh' && ui.app!.settings.monitor !== false && !ui.app!.sessions.find(s => s.id === t.sessionId)?.legacy && !live.get(t.id)?.none }
/** Come `watched`, ma si aggiorna quando il server risponde che non ha dati. */
export function useWatched(t: TabUi) { const [v, f] = useState(() => watched(t)), now = watched(t); useEffect(() => { f(watched(t)); const g = () => f(watched(t)); subs.add(g); return () => { subs.delete(g) } }, [t.id, now]); return v && now }

const num = (n: number, d = 0) => n.toLocaleString(getLang(), { maximumFractionDigits: d })
export function bytes(n: number) { let i = 0; while (n >= 1000 && i < 5) { n /= 1024; i++ } return `${num(n, i && n < 10 ? 1 : 0)} ${['B', 'KB', 'MB', 'GB', 'TB', 'PB'][i]}` }
const speed = (n: number) => bytes(n) + '/s', pct = (n: number) => num(n) + '%', deg = (n: number) => num(n) + ' °C'
function since(s: number) { const d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60); return d ? tr`${d} g ${h} h` : h ? tr`${h} h ${m} min` : tr`${m} min` }

type Level = '' | 'warn' | 'bad'
const level = (v: number, warn: number, bad: number): Level => v >= bad ? 'bad' : v >= warn ? 'warn' : ''
const cpuL = (v: number) => level(v, 80, 95), memL = (v: number) => level(v, 85, 95), diskL = (v: number) => level(v, 80, 90)
/** I dischi soffrono il caldo prima del processore. */
const tempL = (t: number, name = '') => /drivetemp/.test(name) ? level(t, 50, 60) : /nvme/.test(name) ? level(t, 70, 80) : /^pch/.test(name) ? level(t, 90, 100) : level(t, 75, 88)
const Flag = ({ l }: { l: Level }) => l ? <span class={'flag ' + l} title={l === 'bad' ? tr`Valore critico` : tr`Valore alto`}><Icon n="warn" s={13} /></span> : null
const Meter = ({ v, l = '', label }: { v: number; l?: Level; label: string }) => <span class={'meter ' + l} role="meter" aria-label={label} aria-valuenow={Math.round(v)} aria-valuemin={0} aria-valuemax={100}><i style={{ width: `${Math.max(1.5, Math.min(100, v))}%` }} /></span>
/** Il disco da tenere d'occhio: quello di sistema, o un altro se è più pieno e vicino al limite. */
function mainDisk(s: Stat) { const d = s.disks ?? [], root = d.find(x => x.mount === '/' || /^C:/i.test(x.mount)) ?? d[0], full = [...d].sort((a, b) => part(b) - part(a))[0]; return full && root && part(full) >= 80 && part(full) > part(root) ? full : root }
const hottest = (s: Stat) => s.temps.find(t => t.c === s.temp)?.name ?? ''

export function MonBar({ t }: { t: TabUi }) {
  useLive(); const l = of(t.id), s = l.now
  useEffect(() => { if (t.state !== 'aperta') return; void call('monStart', t.id).catch(() => { }); return () => { l.hist = []; l.now = l.det = undefined; void call('monStop', t.id).catch(() => { }) } }, [t.id, t.run, t.state])
  useEffect(() => () => { if (!ui.tabs.some(x => x.id === t.id)) live.delete(t.id) }, [])
  if (!s) return <div class="monbar wait"><span>{t.state === 'aperta' ? tr`Leggo lo stato del server…` : ''}</span></div>
  const disk = mainDisk(s), mem = part(s.mem)
  return <button class="monbar" title={tr`Apri la dashboard`} onClick={() => set({ dash: t.id })}>
    <span><em>CPU</em><Meter v={s.cpu} l={cpuL(s.cpu)} label="CPU" /><b>{pct(s.cpu)}</b><Flag l={cpuL(s.cpu)} /></span>
    <span><em>RAM</em><Meter v={mem} l={memL(mem)} label="RAM" /><b>{bytes(s.mem.used)} / {bytes(s.mem.total)}</b><Flag l={memL(mem)} /></span>
    {s.temp !== null && <span><em>{tr`Temp.`}</em><b>{deg(s.temp)}</b><Flag l={tempL(s.temp, hottest(s))} /></span>}
    {disk && <span><em>{tr`Disco`} {disk.mount}</em><Meter v={part(disk)} l={diskL(part(disk))} label={tr`Disco`} /><b>{pct(part(disk))}</b><Flag l={diskL(part(disk))} /></span>}
    <span class="p2"><em>{tr`Rete`}</em><b>↓ {speed(s.net.rx)}</b><b>↑ {speed(s.net.tx)}</b></span>
    {s.load && <span class="p3"><em>{tr`Carico`}</em><b>{num(s.load[0] ?? 0, 2)}</b></span>}<span class="p3"><em>{tr`Acceso da`}</em><b>{since(s.up)}</b></span></button>
}

/** Andamento degli ultimi minuti: una sola serie, scala da zero, valore al passaggio del mouse. */
function Spark({ data, max, show, label }: { data: number[]; max?: number; show: (n: number) => string; label: string }) {
  const [at, setAt] = useState<number | null>(null), box = useRef<HTMLDivElement>(null), top = max ?? Math.max(10240, ...data) * 1.1, x = (i: number) => 100 * (KEEP - data.length + i) / (KEEP - 1), y = (v: number) => 100 - 100 * Math.min(1, v / top)
  const pts = data.map((v, i) => `${x(i).toFixed(2)},${y(v).toFixed(2)}`).join(' '), i = at === null ? null : Math.min(data.length - 1, at), last = data.length - 1
  const move = (e: PointerEvent) => { const r = box.current!.getBoundingClientRect(), k = Math.round((e.clientX - r.left) / r.width * (KEEP - 1)) - (KEEP - data.length); setAt(k < 0 ? null : k) }
  return <div class="spark" ref={box} role="img" aria-label={`${label}: ${last >= 0 ? show(data[last]) : ''}`} onPointerMove={move} onPointerLeave={() => setAt(null)}>
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">{data.length > 1 && <><polygon points={`${x(0)},100 ${pts} 100,100`} /><polyline points={pts} /></>}</svg>
    {last >= 0 && <i class="end" style={{ left: `${x(i ?? last)}%`, top: `${y(data[i ?? last])}%` }} />}
    {i !== null && <><i class="cross" style={{ left: `${x(i)}%` }} /><span class={'tip' + (x(i) > 60 ? ' left' : '')} style={{ left: `${x(i)}%` }}><b>{show(data[i])}</b> {last - i ? tr`${since2((last - i) * STEP)} fa` : tr`adesso`}</span></>}</div>
}
const since2 = (s: number) => s < 60 ? `${s} s` : `${Math.floor(s / 60)} min${s % 60 ? ` ${s % 60} s` : ''}`
const Tile = ({ title, value, sub, l = '', children }: { title: string; value: string; sub?: string; l?: Level; children?: ComponentChildren }) => <section class="tile"><h3>{title}<Flag l={l} /></h3><strong>{value}</strong><small title={sub}>{sub || '\u00a0'}</small>{children}</section>
const Row = ({ name, sub, value, v, l = '' }: { name: string; sub?: string; value: string; v: number; l?: Level }) => <div class="mrow"><span title={name}>{name}{sub && <small>{sub}</small>}</span><b>{value}<Flag l={l} /></b><Meter v={v} l={l} label={name} /></div>

function tempName(t: Temp) {
  const what: Record<string, string> = { coretemp: 'CPU', k10temp: 'CPU', zenpower: 'CPU', x86_pkg_temp: 'CPU', cpu_thermal: 'CPU', nvme: 'NVMe', drivetemp: tr`Disco`, acpitz: tr`Scheda madre`, amdgpu: 'GPU', nouveau: 'GPU', i915: 'GPU', iwlwifi_1: 'Wi-Fi', pch_cannonlake: 'Chipset' }
  const k = what[t.name] ?? (/^pch/.test(t.name) ? 'Chipset' : /wifi|wlan/.test(t.name) ? 'Wi-Fi' : t.name), core = /^Core (\d+)$/.exec(t.label); return { name: core ? tr`Core ${core[1]}` : /^Package/.test(t.label) ? 'CPU' : k, sub: core || /^Package/.test(t.label) ? '' : [t.model, t.label === 'Composite' ? '' : t.label].filter(Boolean).join(' · ') }
}
/** I singoli core interessano solo se manca la lettura dell'intero processore; di un NVMe conta il valore complessivo, non i sensori interni. */
function temps(s: Stat) { const pack = s.temps.some(t => /^Package|^Tctl|^Tdie/.test(t.label)); return s.temps.filter(t => !(pack && /^Core \d+$/.test(t.label)) && !(t.name === 'nvme' && /^Sensor/.test(t.label))).sort((a, b) => b.c - a.c) }

function Card({ t, on: sel, pick }: { t: TabUi; on: boolean; pick: () => void }) {
  const s = live.get(t.id)?.now, d = s && mainDisk(s), mem = s ? part(s.mem) : 0
  return <button class={'scard' + (sel ? ' on' : '')} aria-pressed={sel} onClick={pick}><b>{t.title}</b>{s ? <span class="minis"><span>CPU <b>{pct(s.cpu)}</b><Flag l={cpuL(s.cpu)} /></span><span>RAM <b>{pct(mem)}</b><Flag l={memL(mem)} /></span>{d && <span>{tr`Disco`} <b>{pct(part(d))}</b><Flag l={diskL(part(d))} /></span>}{s.temp !== null && <span><b>{deg(s.temp)}</b><Flag l={tempL(s.temp, hottest(s))} /></span>}</span> : <small>{live.get(t.id)?.none ? tr`Questo server non fornisce dati` : tr`Leggo lo stato del server…`}</small>}</button>
}

export function Dashboard() {
  useLive(); const { tabs, dash, app } = useUi(), open = tabs.filter(t => t.kind === 'ssh' && t.state === 'aperta'), cur = open.find(t => t.id === dash) ?? open[0], [by, setBy] = useState<'cpu' | 'ram'>('cpu'), id = cur?.id, shut = () => set({ dash: null })
  useEffect(() => { if (!id) return; void call('monStart', id, true).catch(() => { }); return () => void call('monStop', id, true).catch(() => { }) }, [id])
  useEffect(() => { const k = (e: KeyboardEvent) => { if (e.key === 'Escape' && !ui.modal && !ui.asks.length) { e.preventDefault(); e.stopPropagation(); shut() } }; addEventListener('keydown', k, true); (document.activeElement as HTMLElement)?.blur(); return () => removeEventListener('keydown', k, true) }, [])
  const l = id ? of(id) : undefined, s = l?.now, h = l?.hist ?? [], det = l?.det, col = (k: keyof Point) => h.map(p => p[k])
  const body = () => {
    if (!cur) return <p class="empty">{tr`Collegati a un server SSH per vedere qui processore, memoria, temperature e dischi.`}</p>
    if (app!.settings.monitor === false) return <div class="dash-off"><p>{tr`La lettura dello stato dei server è spenta.`}</p><button class="btn main" onClick={() => void call('settings', { monitor: true })}>{tr`Accendi`}</button></div>
    if (!s) return <p class="empty">{l?.none || !watched(cur) ? tr`Questo server non fornisce dati` : tr`Leggo lo stato del server…`}</p>
    const mem = part(s.mem), procs = (by === 'cpu' ? det?.top ?? s.top : det?.big ?? s.big) ?? [], heat = temps(s), hot = heat.find(t => t.c === s.temp)
    return <>
      <div class="dash-head"><h2>{s.host || cur.title}</h2><p>{[s.os, s.kernel, tr`acceso da ${since(s.up)}`].filter(Boolean).join(' · ')}</p>
        {det?.reboot && <span class="note-w"><Icon n="warn" s={13} />{tr`Riavvio richiesto dagli aggiornamenti`}</span>}{!!det?.failed?.length && <span class="note-w" title={det.failed.join('\n')}><Icon n="warn" s={13} />{tr`Servizi fermi per errore: ${det.failed.slice(0, 3).join(', ') + (det.failed.length > 3 ? '…' : '')}`}</span>}</div>
      <div class="tiles">
        <Tile title={tr`Processore`} value={pct(s.cpu)} l={cpuL(s.cpu)} sub={s.model}><Spark data={col('cpu')} max={100} show={pct} label={tr`Processore`} /></Tile>
        <Tile title={tr`Memoria`} value={pct(mem)} l={memL(mem)} sub={tr`${bytes(s.mem.used)} di ${bytes(s.mem.total)}` + (s.swap.total ? ` · swap ${bytes(s.swap.used)}` : '')}><Spark data={col('mem')} max={100} show={pct} label={tr`Memoria`} /></Tile>
        {s.temp !== null ? <Tile title={tr`Temperatura`} value={deg(s.temp)} l={tempL(s.temp, hot?.name)} sub={hot && [tempName(hot).name, tempName(hot).sub].filter(Boolean).join(' · ')}><Spark data={col('temp')} max={100} show={deg} label={tr`Temperatura`} /></Tile>
          : <Tile title={tr`Temperatura`} value="–" sub={s.virt && s.virt !== 'none' ? tr`È una macchina virtuale: guarda quella del server fisico` : tr`Il server non ha sensori leggibili`} />}
        {s.load && <Tile title={tr`Carico`} value={num(s.load[0] ?? 0, 2)} sub={tr`${num(s.load[1] ?? 0, 2)} in 5 min · ${num(s.load[2] ?? 0, 2)} in 15 min · ${s.per.length} core`}><Spark data={col('load')} max={Math.max(1, s.per.length, ...col('load'))} show={n => num(n, 2)} label={tr`Carico`} /></Tile>}
        <Tile title={tr`Rete in arrivo`} value={speed(s.net.rx)} sub={s.net.name}><Spark data={col('rx')} show={speed} label={tr`Rete in arrivo`} /></Tile>
        <Tile title={tr`Rete in uscita`} value={speed(s.net.tx)} sub={s.net.name}><Spark data={col('tx')} show={speed} label={tr`Rete in uscita`} /></Tile>
        <Tile title={tr`Lettura dai dischi`} value={speed(s.io.r)}><Spark data={col('r')} show={speed} label={tr`Lettura dai dischi`} /></Tile>
        <Tile title={tr`Scrittura sui dischi`} value={speed(s.io.w)}><Spark data={col('w')} show={speed} label={tr`Scrittura sui dischi`} /></Tile></div>
      <p class="dash-note">{tr`I grafici mostrano gli ultimi 6 minuti.`}</p>
      <div class="lists">
        <section class="tile"><h3>{tr`Dischi`}</h3>{(s.disks ?? []).map(d => <Row name={d.mount} sub={d.type} value={`${bytes(d.used)} / ${bytes(d.total)}`} v={part(d)} l={diskL(part(d))} />)}{!s.disks?.length && <p class="muted">{tr`Nessun disco leggibile`}</p>}</section>
        {!!heat.length && <section class="tile"><h3>{tr`Temperature`}</h3>{heat.slice(0, 12).map(t => { const n = tempName(t); return <Row name={n.name} sub={n.sub} value={deg(t.c)} v={t.c} l={tempL(t.c, t.name)} /> })}</section>}
        {!!s.per.length && <section class="tile"><h3>{tr`Core del processore`}<small>{s.per.length}</small></h3><div class="cores">{s.per.map((v, i) => <span title={`${tr`Core ${i}`}: ${pct(v)}`}><Meter v={v} l={cpuL(v)} label={tr`Core ${i}`} /></span>)}</div></section>}
        {(s.gpu || []).map(g => <section class="tile"><h3>{g.name}</h3><Row name="GPU" value={`${pct(g.use)} · ${deg(g.c)}`} v={g.use} l={tempL(g.c)} /><Row name={tr`Memoria`} value={`${bytes(g.used)} / ${bytes(g.total)}`} v={part(g)} l={memL(part(g))} /></section>)}
        <section class="tile procs"><h3>{tr`Processi`}{det && <small>{num(det.count)}</small>}<span class="grow" /><span class="seg sm"><button class={by === 'cpu' ? 'on' : ''} aria-pressed={by === 'cpu'} onClick={() => setBy('cpu')}>CPU</button><button class={by === 'ram' ? 'on' : ''} aria-pressed={by === 'ram'} onClick={() => setBy('ram')}>RAM</button></span></h3>
          <table><thead><tr><th>{tr`Nome`}</th><th>PID</th><th>CPU</th><th>RAM</th></tr></thead><tbody>{procs.map(p => <tr key={p.pid}><td title={p.name}>{p.name}</td><td>{p.pid}</td><td>{num(p.cpu, 1)}%</td><td>{bytes(p.rss)}</td></tr>)}</tbody></table>{!procs.length && <p class="muted">{tr`Leggo i processi…`}</p>}</section>
        {s.nets.length > 1 && <section class="tile"><h3>{tr`Schede di rete`}</h3><table><thead><tr><th>{tr`Nome`}</th><th>↓</th><th>↑</th></tr></thead><tbody>{s.nets.slice(0, 12).map(n => <tr key={n.name}><td title={n.name}>{n.name}</td><td>{speed(n.rx)}</td><td>{speed(n.tx)}</td></tr>)}</tbody></table></section>}
      </div></>
  }
  return <div class="dash" role="region" aria-label={tr`Dashboard`}><div class="dash-top"><Icon n="gauge" s={18} /><h1>{tr`Dashboard`}</h1><span class="grow" />{cur && <button class="btn" onClick={() => { shut(); activate(cur.id) }}>{tr`Vai al terminale`}</button>}<button class="ib" title={tr`Chiudi`} onClick={shut}><Icon n="x" /></button></div>
    <div class="dash-body">{open.length > 1 && <div class="scards">{open.map(t => <Card key={t.id} t={t} on={t === cur} pick={() => set({ dash: t.id })} />)}</div>}{body()}</div></div>
}
