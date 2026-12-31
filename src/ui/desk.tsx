import { useEffect, useRef, useState } from 'preact/hooks'
import type { FunctionComponent } from 'preact'
import { AskDialog } from './dialogs'
import { Gate } from './gate'
import { LogButton } from './info'
import {
  attempt,
  call,
  closeTab,
  fullTab,
  getState,
  on,
  patchTab,
  PublicSession,
  RDP_SIZES,
  set,
  TabUi,
  tint,
  tinted,
  ui,
  ui as store,
  useUi,
} from './lib'
import { Icon, Logo } from './icons'
import { target } from './kinds'
import { tr } from '../shared/i18n'

interface Monitor {
  id: number
  x: number
  y: number
  width: number
  height: number
  scale: number
  primary: boolean
}
export interface MonitorRect {
  left: number
  top: number
  right: number
  bottom: number
  primary: boolean
}
/** The remote desktop's own window: commands and screens go through the main program. */
export interface Desk {
  full: number[] | null
  enter: (ids: number[] | null) => void
  layout: MonitorRect[] | null
  max: boolean
}
interface Keys {
  ctrlAltDel(): void
  metaKey(): void
}
interface ViewProps {
  tab: TabUi
  visible: boolean
  full: boolean
  refit: () => void
  desk?: Desk
}
/** RDP and VNC. The RDP module weighs 6 MB: it is loaded only when needed. */
export function DeskView(p: ViewProps) {
  const [V, setV] = useState<FunctionComponent<ViewProps> | null>(null)
  useEffect(() => {
    void (p.tab.kind === 'vnc' ? import('./vnc').then(m => m.VncView) : import('./rdp').then(m => m.RdpView)).then(v =>
      setV(() => v as FunctionComponent<ViewProps>),
    )
  }, [])
  return V && <V {...p} />
}

/** In a window it stays in view; in full screen it disappears and comes back when the mouse goes to the top edge. */
export function Bar({
  tab,
  full,
  stuck,
  real,
  session,
  ui,
  refit,
  desk,
  fixed,
  clip,
}: {
  desk?: Desk
  /** VNC only: sends this PC's clipboard. */ clip?: () => void
  tab: TabUi
  full: boolean
  stuck?: boolean
  real?: string
  session?: PublicSession
  ui: () => Keys | undefined
  refit: () => void
  /** VNC: the server decides the size. */ fixed?: boolean
}) {
  const hue = tint(store.app!, tab.sessionId),
    [mini, setMini] = useState(false),
    [pin, setPin] = useState(false),
    [shown, setShown] = useState(true),
    [menu, setMenu] = useState<'' | 'misura' | 'schermi'>(''),
    ref = useRef<HTMLDivElement>(null)
  // On several screens the bar sits at the top centre of one of them, never across two or where there is no screen: it
  // starts from the main one and follows the mouse.
  const wall = desk?.layout,
    spots = () => {
      if (!wall) return [{ x: 0, y: 0, w: innerWidth }]
      const z = devicePixelRatio || 1,
        x = Math.min(...wall.map(m => m.left)),
        y = Math.min(...wall.map(m => m.top))
      return wall.map(m => ({ x: (m.left - x) / z, y: (m.top - y) / z, w: (m.right - m.left + 1) / z }))
    }
  const [at, setAt] = useState(() => Math.max(0, wall?.findIndex(m => m.primary) ?? 0)),
    spot = wall && full ? (spots()[at] ?? spots()[0]) : null
  useEffect(() => {
    if (!full) return
    let hide = window.setTimeout(() => setShown(false), 3000),
      show = 0
    setShown(true)
    // On Linux the last pixels at the top never reach the page: moving up quickly towards the edge and then silence
    // counts too.
    const linux = store.app?.platform !== 'win32'
    let was = 0
    const move = (e: PointerEvent) => {
      const up = linux && e.clientY < was - 6
      was = e.clientY
      const over = !!ref.current?.contains(e.target as Node),
        n = spots().findIndex(
          m =>
            e.clientY >= m.y - 1 &&
            e.clientY <= m.y + (up ? 80 : linux ? 14 : 3) &&
            Math.abs(e.clientX - m.x - m.w / 2) < m.w * 0.3,
        ),
        edge = n >= 0
      if (edge) {
        if (!show)
          show = window.setTimeout(() => {
            setAt(n)
            setShown(true)
          }, 120)
      } else {
        clearTimeout(show)
        show = 0
      }
      if (over || edge) {
        clearTimeout(hide)
        hide = 0
      } else if (!hide)
        hide = window.setTimeout(() => {
          setShown(false)
          setMenu('')
        }, 700)
    }
    addEventListener('pointermove', move, true)
    return () => {
      removeEventListener('pointermove', move, true)
      clearTimeout(hide)
      clearTimeout(show)
    }
  }, [full, wall])
  const size = (v?: string) => {
      setMenu('')
      void attempt(() => call('rdpSize', session?.id, v))
    },
    small = mini && !full && !desk,
    inline = !!desk && !full,
    open = tab.state === 'aperta'
  // mousedown cancelled: the key pressed after a click on the bar still goes to the remote desktop.
  return (
    <div
      ref={ref}
      class={
        (inline ? 'rdp-inline' : 'rdp-bar') + (small ? ' mini' : '') + (full && !pin && !shown && !menu ? ' away' : '')
      }
      style={spot ? { left: spot.x + spot.w / 2, top: spot.y } : undefined}
      onMouseDown={e => e.preventDefault()}
    >
      {!small && (
        <>
          {full && (
            <b>
              {hue && <i class="blob" style={tinted(hue)} />}
              {tab.title}
            </b>
          )}
          <button disabled={!open} onClick={() => ui()?.ctrlAltDel()}>{tr`Ctrl+Alt+Canc`}</button>
          <button disabled={!open} onClick={() => ui()?.metaKey()}>
            Win
          </button>
          {clip && (
            <button
              disabled={!open}
              title={tr`Manda al desktop remoto quello che hai copiato qui. Con Ctrl+V parte da solo`}
              onClick={clip}
            >{tr`Invia appunti`}</button>
          )}
          {!fixed && (
            <button
              title={tr`Risoluzione del desktop remoto`}
              aria-expanded={menu === 'misura'}
              disabled={!!desk?.layout}
              onClick={() => setMenu(menu === 'misura' ? '' : 'misura')}
            >
              {session?.size ? session.size.replace('x', ' × ') : tr`Automatica`}
            </button>
          )}
          {desk && (
            <button
              title={tr`Su quali schermi`}
              aria-expanded={menu === 'schermi'}
              onClick={() => setMenu(menu === 'schermi' ? '' : 'schermi')}
            >
              <Icon n="monitor" s={14} />
              {desk.full && desk.full.length > 1 ? tr`${desk.full.length} schermi` : tr`Schermi`}
            </button>
          )}
          {stuck && (
            <button
              class="hot"
              title={tr`Questo server non cambia misura da solo: mi ricollego con quella giusta, i programmi restano aperti`}
              onClick={refit}
            >{tr`Adatta`}</button>
          )}
          {full && (
            <button
              class={pin ? 'on' : ''}
              aria-pressed={pin}
              title={tr`Accesa: la barra resta. Spenta: scompare e torna dal bordo in alto`}
              onClick={() => setPin(!pin)}
            >{tr`Fissa barra`}</button>
          )}
          <button
            title={full ? tr`Esci da schermo intero` : tr`Schermo intero`}
            onClick={() => (desk ? desk.enter(full ? null : []) : fullTab(full ? null : tab.id))}
          >
            <Icon n={full ? 'shrink' : 'expand'} s={14} />
          </button>
          {!inline && (
            <button
              title={tr`Disconnetti`}
              onClick={() => (desk ? call('deskCommand', tab.sessionId, 'chiudi') : closeTab(tab.id))}
            >
              <Icon n="x" s={14} />
            </button>
          )}
        </>
      )}
      {!full && !desk && (
        <button
          title={mini ? tr`Mostra barra` : tr`Riduci barra`}
          onClick={() => {
            setMini(!mini)
            setMenu('')
          }}
        >
          <span class={mini ? 'rot-down' : 'rot-up'}>
            <Icon n="chevron" s={14} />
          </span>
        </button>
      )}
      {menu === 'schermi' && desk && (
        <Screens
          id={tab.sessionId!}
          full={desk.full}
          go={ids => {
            setMenu('')
            desk.enter(ids)
          }}
        />
      )}
      {menu === 'misura' && !small && (
        <div class="rdp-menu" role="menu">
          <button role="menuitemradio" aria-checked={!session?.size} onClick={() => size()}>
            {tr`Automatica`}
            <small>
              {tr`segue la finestra`}
              {!session?.size && real ? tr`, ora ${real}` : ''}
            </small>
          </button>
          {RDP_SIZES.map(v => (
            <button role="menuitemradio" aria-checked={session?.size === v} onClick={() => size(v)}>
              {v.replace('x', ' × ')}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

/** The PC's monitors in miniature, laid out as on the desk: one touches those to use. */
function Screens({ id, full, go }: { id: string; full: number[] | null; go: (ids: number[] | null) => void }) {
  const [list, setList] = useState<Monitor[]>([]),
    [pick, setPick] = useState<number[]>([])
  useEffect(() => {
    void call('deskInfo', id).then(i => {
      setList(i.monitors)
      setPick(full ?? [i.here])
    })
  }, [])
  if (!list.length) return <div class="rdp-menu" />
  const x0 = Math.min(...list.map(m => m.x)),
    y0 = Math.min(...list.map(m => m.y)),
    w = Math.max(...list.map(m => m.x + m.width)) - x0,
    h = Math.max(...list.map(m => m.y + m.height)) - y0,
    k = Math.min(260 / w, 120 / h),
    n = pick.length
  return (
    <div class="rdp-menu screens">
      <div class="map" style={{ width: w * k + 'px', height: h * k + 'px' }}>
        {list.map((m, i) => (
          <button
            key={m.id}
            aria-pressed={pick.includes(m.id)}
            title={tr`Schermo ${i + 1}, ${m.width} × ${m.height}${m.primary ? tr`, principale` : ''}`}
            style={{
              left: (m.x - x0) * k + 'px',
              top: (m.y - y0) * k + 'px',
              width: m.width * k - 3 + 'px',
              height: m.height * k - 3 + 'px',
            }}
            onClick={() => setPick(pick.includes(m.id) ? pick.filter(p => p !== m.id) : [...pick, m.id])}
          >
            {i + 1}
          </button>
        ))}
      </div>
      <small>
        {list.length === 1
          ? tr`Questo PC ha un solo schermo`
          : n > 1
            ? tr`Mi ricollego un attimo, i programmi restano aperti`
            : tr`Tocca gli schermi da usare`}
      </small>
      <button class="hot" disabled={!n} onClick={() => go(pick)}>
        {n > 1 ? tr`Usa ${n} schermi` : tr`Usa questo schermo`}
      </button>
      {full && <button onClick={() => go(null)}>{tr`Torna in finestra`}</button>}
    </div>
  )
}

/** Content of a remote desktop's own window. */
export function DeskWindow({ id }: { id: string }) {
  const { app, tabs, asks } = useUi(),
    tab = tabs[0],
    [desk, setDesk] = useState<{ full: number[] | null; layout: MonitorRect[] | null } | null>(null),
    [max, setMax] = useState(false),
    now = useRef(desk),
    moving = useRef(false)
  now.current = desk
  const again = () => patchTab('desk', { state: 'apre', message: undefined, run: ui.tabs[0].run + 1 }),
    cmd = (c: string) => void call('deskCommand', id, c)
  const enter = (ids: number[] | null) =>
    attempt(async () => {
      if (moving.current) return
      moving.current = true
      try {
        const want = ids?.length === 0 ? [(await call('deskInfo', id)).here] : ids,
          had = now.current?.layout
        if (!want && document.fullscreenElement) await document.exitFullscreen().catch(() => {})
        const r = await call('deskFull', id, want)
        setDesk(r)
        if (r.layout && ui.tabs[0]?.kind === 'rdp' && JSON.stringify(r.layout) !== JSON.stringify(had)) again()
      } finally {
        moving.current = false
      }
    })
  useEffect(() => {
    void getState().then(async app => {
      const s: PublicSession = app.sessions.find((x: PublicSession) => x.id === id)
      if (!s) return cmd('chiudi')
      const { saved, monitors } = await call('deskInfo', id),
        keep = saved?.filter((m: number) => monitors.some((x: Monitor) => x.id === m)) ?? []
      setDesk(keep.length ? await call('deskFull', id, keep) : { full: null, layout: null })
      set({
        app,
        tabs: [
          {
            id: 'desk',
            kind: s.kind,
            sessionId: id,
            title: s.name,
            sub: target(s),
            group: 0,
            state: 'apre',
            ai: false,
            files: false,
            run: 0,
          },
        ],
      })
    })
    let last = 0
    const act = () => {
      if (Date.now() - last > 10000) {
        last = Date.now()
        void call('activity')
      }
    }
    for (const e of ['keydown', 'pointerdown', 'wheel']) addEventListener(e, act, { capture: true, passive: true })
    const esc = () => {
      if (!document.fullscreenElement && now.current?.full) void enter(null)
    }
    document.addEventListener('fullscreenchange', esc)
    return on('desk-max', setMax)
  }, [])
  useEffect(() => {
    if (app) document.documentElement.dataset.theme = app.settings.theme
  }, [app?.settings.theme])
  if (!app || !tab || !desk) return null
  const open = app.status === 'aperto',
    full = !!desk.full
  return (
    <>
      <div class="shell desk" inert={!open}>
        <header
          class="bar"
          style={full ? { display: 'none' } : undefined}
          onDblClick={e => {
            if (!(e.target as HTMLElement).closest('button')) cmd('ingrandisci')
          }}
        >
          <Logo s={18} />
          {tint(app, id) && <i class="blob" style={tinted(tint(app, id))} />}
          <b class="brand">{tab.title}</b>
          <small class="cut">{tab.sub}</small>
          <span class="grow" />
          <div id="desk-bar" />
          <span class="grow" />
          <div class="win-keys">
            <button title={tr`Riduci a icona`} onClick={() => cmd('riduci')}>
              <Icon n="min" s={14} />
            </button>
            <button title={max ? tr`Ripristina` : tr`Ingrandisci`} onClick={() => cmd('ingrandisci')}>
              <Icon n="max" s={13} />
            </button>
            <button class="shut" title={tr`Chiudi`} onClick={() => cmd('chiudi')}>
              <Icon n="x" s={14} />
            </button>
          </div>
        </header>
        <section class="view">
          <DeskBody tab={tab} full={full} again={again} desk={{ ...desk, max, enter: ids => void enter(ids) }} />
        </section>
        {open && asks[0] && <AskDialog key={asks[0].id} q={asks[0]} />}
      </div>
      {!open && <Gate />}
      <div class="toasts" role="status">
        {ui.toasts.map(t => (
          <div key={t.id} class={t.bad ? 'bad' : ''}>
            <Icon n={t.bad ? 'warn' : 'check'} s={15} />
            {t.text}
          </div>
        ))}
      </div>
    </>
  )
}
function DeskBody({ tab, full, again, desk }: { tab: TabUi; full: boolean; again: () => void; desk: Desk }) {
  const [ready, setReady] = useState(false)
  useEffect(() => setReady(true), []) // the bar goes in the header, which must already exist
  return (
    <>
      {ready && <DeskView key={tab.run} tab={tab} visible full={full} refit={again} desk={desk} />}
      {tab.state === 'apre' && (
        <div class="over">
          <div class="spin" />
          <b>
            {tr`Mi collego a`} {tab.title}
          </b>
          <small>{tab.sub}</small>
        </div>
      )}
      {tab.state === 'chiusa' && (
        <div class="over end">
          <div class="over-card">
            <b>{tab.message ?? tr`Disconnesso`}</b>
            <small>{tab.sub}</small>
            <div class="inline">
              {tab.message && <LogButton />}
              <button
                class="btn"
                onClick={() => call('deskCommand', tab.sessionId, 'chiudi')}
              >{tr`Chiudi finestra`}</button>
              <button class="btn main" autoFocus onClick={again}>{tr`Ricollega`}</button>
            </div>
          </div>
        </div>
      )}
    </>
  )
}
