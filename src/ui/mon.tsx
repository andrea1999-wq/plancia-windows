import { Component, type ComponentChildren } from 'preact'
import { useEffect, useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import { type Panel, panels, PROBE } from '../shared/panels'
import { type Detail, KEEP, part, type Point, point, type Stat } from '../shared/status'
import { Icon } from './icons'
import { activate, addTab, call, on, set, TabUi, toast, ui, useUi } from './lib'
import { type Api, PANELS, PanelView } from './panels'
import {
  bytes,
  cpuL,
  deg,
  diskL,
  Flag,
  hottest,
  mainDisk,
  memL,
  Meter,
  num,
  pct,
  since,
  speed,
  StatView,
  tempL,
} from './view'

/**
 * `none`: the connection (`run`) in which the server answered that it has no data. After "Ricollega" (reconnect) it is
 * tried again.
 */
interface Live {
  now?: Stat
  none?: number
  hist: Point[]
  det?: Detail
}

/**
 * Latest reads of each tab. They are kept outside `ui`: they change every 3 seconds and must not redraw the whole
 * window.
 */
const live = new Map<string, Live>(),
  subs = new Set<() => void>()
const of = (id: string) => {
    let l = live.get(id)
    if (!l) live.set(id, (l = { hist: [] }))
    return l
  },
  tell = () => subs.forEach(f => f())
const feed = (d: any) => {
  const t = ui.tabs.find(t => t.id === d.id)
  if (!t) return void live.delete(d.id)
  if (!d.none && !d.mem) return
  const l = of(d.id)
  if (d.none) {
    l.none = t.run
    l.now = undefined
  } else {
    l.now = d
    l.none = undefined
    l.hist = [...l.hist.slice(1 - KEEP), point(d)]
  }
  tell()
}
on('mon', feed)
;(window as any).__mon = feed
on('mon-detail', d => {
  if (ui.tabs.some(t => t.id === d.id)) {
    of(d.id).det = d
    tell()
  }
})
function useLive() {
  const [, f] = useState(0)
  useEffect(() => {
    const g = () => f(n => n + 1)
    subs.add(g)
    return () => {
      subs.delete(g)
    }
  }, [])
}

/** A whole server: not a container opened inside a server, and not an old device. */
export const whole = (t: TabUi) =>
  t.kind === 'ssh' && !t.inside && !ui.app!.sessions.find(s => s.id === t.sessionId)?.legacy
/**
 * The bar is there for SSH sessions. Old devices (outdated ciphers) often accept a single channel: it isn't tried
 * there.
 */
export function watched(t: TabUi) {
  return whole(t) && ui.app!.settings.monitor !== false && live.get(t.id)?.none !== t.run
}
/** Like `watched`, but it updates when the server answers that it has no data. */
export function useWatched(t: TabUi) {
  const [v, f] = useState(() => watched(t)),
    now = watched(t)
  useEffect(() => {
    f(watched(t))
    const g = () => f(watched(t))
    subs.add(g)
    return () => {
      subs.delete(g)
    }
  }, [t.id, now])
  return v && now
}

/**
 * The server writes the data: if a part can't be drawn, that part alone disappears. The rest of the window, and above
 * all the lock, must keep working.
 */
class Shield extends Component<{ children: ComponentChildren }, { broken: boolean }> {
  state = { broken: false }
  componentDidCatch(e: any) {
    console.error(e)
    this.setState({ broken: true })
  }
  render() {
    return this.state.broken ? null : this.props.children
  }
}
export const MonBar = (p: { t: TabUi }) => (
  <Shield key={p.t.run}>
    <Bar {...p} />
  </Shield>
)
export const Dashboard = () => (
  <Shield>
    <Board />
  </Shield>
)

function Bar({ t }: { t: TabUi }) {
  useLive()
  const l = of(t.id),
    s = l.now
  useEffect(() => {
    if (t.state !== 'aperta') return
    void call('monStart', t.id).catch(() => {})
    return () => {
      l.hist = []
      l.now = l.det = undefined
      void call('monStop', t.id).catch(() => {})
    }
  }, [t.id, t.run, t.state])
  useEffect(
    () => () => {
      if (!ui.tabs.some(x => x.id === t.id)) live.delete(t.id)
    },
    [],
  )
  if (!s)
    return (
      <div class="monbar wait">
        <span>{t.state === 'aperta' ? tr`Leggo lo stato del server…` : ''}</span>
      </div>
    )
  const disk = mainDisk(s),
    mem = part(s.mem)
  return (
    <button class="monbar" title={tr`Apri la dashboard`} onClick={() => set({ dash: t.id })}>
      <span>
        <em>CPU</em>
        <Meter v={s.cpu} l={cpuL(s.cpu)} label="CPU" />
        <b>{pct(s.cpu)}</b>
        <Flag l={cpuL(s.cpu)} />
      </span>
      <span>
        <em>RAM</em>
        <Meter v={mem} l={memL(mem)} label="RAM" />
        <b>
          {bytes(s.mem.used)} / {bytes(s.mem.total)}
        </b>
        <Flag l={memL(mem)} />
      </span>
      {s.temp !== null && (
        <span>
          <em>{tr`Temp.`}</em>
          <b>{deg(s.temp)}</b>
          <Flag l={tempL(s.temp, hottest(s))} />
        </span>
      )}
      {disk && (
        <span>
          <em>
            {tr`Disco`} {disk.mount}
          </em>
          <Meter v={part(disk)} l={diskL(part(disk))} label={tr`Disco`} />
          <b>{pct(part(disk))}</b>
          <Flag l={diskL(part(disk))} />
        </span>
      )}
      <span class="p2">
        <em>{tr`Rete`}</em>
        <b>↓ {speed(s.net.rx)}</b>
        <b>↑ {speed(s.net.tx)}</b>
      </span>
      {s.load && (
        <span class="p3">
          <em>{tr`Carico`}</em>
          <b>{num(s.load[0] ?? 0, 2)}</b>
        </span>
      )}
      <span class="p3">
        <em>{tr`Acceso da`}</em>
        <b>{since(s.up)}</b>
      </span>
    </button>
  )
}

function Card({ t, on: sel, pick }: { t: TabUi; on: boolean; pick: () => void }) {
  const s = live.get(t.id)?.now,
    d = s && mainDisk(s),
    mem = s ? part(s.mem) : 0
  return (
    <button class={'scard' + (sel ? ' on' : '')} aria-pressed={sel} onClick={pick}>
      <b>{t.title}</b>
      {s ? (
        <span class="minis">
          <span>
            CPU <b>{pct(s.cpu)}</b>
            <Flag l={cpuL(s.cpu)} />
          </span>
          <span>
            RAM <b>{pct(mem)}</b>
            <Flag l={memL(mem)} />
          </span>
          {d && (
            <span>
              {tr`Disco`} <b>{pct(part(d))}</b>
              <Flag l={diskL(part(d))} />
            </span>
          )}
          {s.temp !== null && (
            <span>
              <b>{deg(s.temp)}</b>
              <Flag l={tempL(s.temp, hottest(s))} />
            </span>
          )}
        </span>
      ) : (
        <small>
          {live.get(t.id)?.none === t.run ? tr`Questo server non fornisce dati` : tr`Leggo lo stato del server…`}
        </small>
      )}
    </button>
  )
}

/** Which panels a server has. It is asked once per connection, when the dashboard is opened. */
const has = new Map<string, Promise<Panel[]>>()
export function panelsOf(t: TabUi) {
  const k = `${t.id} ${t.run}`
  let p = has.get(k)
  if (!p) {
    p = whole(t)
      ? call('peek', t.id, PROBE, 30).then(panels, () => {
          has.delete(k)
          return []
        })
      : Promise.resolve([])
    has.set(k, p)
  }
  return p
}
/** The Proxmox servers connected now, for the snapshot before a command. */
export const pves = async () =>
  (
    await Promise.all(
      ui.tabs
        .filter(t => t.state === 'aperta' && whole(t))
        .map(async t => ((await panelsOf(t)).includes('pve') ? [apiOf(t)] : [])),
    )
  ).flat()
export const apiOf = (t: TabUi): Api => ({
  id: t.id,
  server: t.sessionId,
  name: t.title,
  toast,
  read: (s, secs = 60) => call('peek', t.id, s, secs),
  act: a => call('act', t.id, a),
  shell: (run, name) => {
    set({ dash: null })
    addTab({ kind: 'ssh', sessionId: t.sessionId, title: name, sub: `${t.sub} › ${name}`, inside: { run, name } })
  },
})

function Board() {
  useLive()
  const { tabs, dash, app } = useUi(),
    open = tabs.filter(t => t.kind === 'ssh' && !t.inside && t.state === 'aperta'),
    cur = open.find(t => t.id === dash) ?? open[0],
    [part, setPart] = useState<'stato' | Panel>('stato'),
    [more, setMore] = useState<Panel[]>([]),
    id = cur?.id,
    key = cur && `${cur.id} ${cur.run}`,
    shut = () => set({ dash: null }),
    see = part !== 'stato' && more.includes(part) ? part : 'stato'
  useEffect(() => {
    if (!id || see !== 'stato') return
    void call('monStart', id, true).catch(() => {})
    return () => void call('monStop', id, true).catch(() => {})
  }, [id, see])
  useEffect(() => {
    setMore([])
    if (!cur) return
    let on = true
    void panelsOf(cur).then(l => {
      if (on) setMore(l)
    })
    return () => {
      on = false
    }
  }, [key])
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !ui.modal && !ui.asks.length) {
        e.preventDefault()
        e.stopPropagation()
        shut()
      }
    }
    addEventListener('keydown', k, true)
    ;(document.activeElement as HTMLElement)?.blur()
    return () => removeEventListener('keydown', k, true)
  }, [])
  const l = id ? of(id) : undefined,
    s = l?.now
  const body = () => {
    if (!cur)
      return (
        <p class="empty">{tr`Collegati a un server SSH per vedere qui processore, memoria, temperature e dischi.`}</p>
      )
    if (see !== 'stato') return <PanelView key={`${key} ${see}`} p={see} api={apiOf(cur)} />
    if (app!.settings.monitor === false)
      return (
        <div class="dash-off">
          <p>{tr`La lettura dello stato dei server è spenta.`}</p>
          <button class="btn main" onClick={() => void call('settings', { monitor: true })}>{tr`Accendi`}</button>
        </div>
      )
    if (!s)
      return <p class="empty">{!watched(cur) ? tr`Questo server non fornisce dati` : tr`Leggo lo stato del server…`}</p>
    return <StatView key={cur.id} s={s} hist={l!.hist} det={l!.det} title={cur.title} />
  }
  return (
    <div class="dash" role="region" aria-label={tr`Dashboard`}>
      <div class="dash-top">
        <Icon n="gauge" s={18} />
        <h1>{tr`Dashboard`}</h1>
        <span class="grow" />
        {cur && (
          <button
            class="btn"
            onClick={() => {
              shut()
              activate(cur.id)
            }}
          >{tr`Vai al terminale`}</button>
        )}
        <button class="ib" title={tr`Chiudi`} onClick={shut}>
          <Icon n="x" />
        </button>
      </div>
      <div class="dash-body">
        {open.length > 1 && (
          <div class="scards">
            {open.map(t => (
              <Card key={t.id} t={t} on={t === cur} pick={() => set({ dash: t.id })} />
            ))}
          </div>
        )}
        {!!more.length && (
          <div class="seg sm" role="tablist" aria-label={cur?.title}>
            {(['stato', ...more] as const).map(k => (
              <button role="tab" aria-selected={see === k} class={see === k ? 'on' : ''} onClick={() => setPart(k)}>
                {k === 'stato' ? tr`Stato` : PANELS()[k]}
              </button>
            ))}
          </div>
        )}
        {body()}
      </div>
    </div>
  )
}
