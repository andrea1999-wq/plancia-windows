import type { ComponentChildren } from 'preact'
import { useEffect, useRef, useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import {
  type Act,
  type Box,
  BOXES,
  boxes,
  boxDo,
  boxL,
  boxLogs,
  BOXUSE,
  boxUse,
  type Disk,
  DISKS,
  disks,
  dropSnap,
  enterBox,
  enterCt,
  failed,
  goodSnap,
  type Guest,
  guestName,
  GUESTS,
  guests,
  type Level,
  type Note,
  type Out,
  type Panel,
  power,
  rollback,
  snapName,
  snaps,
  snapshot,
  snapsOf,
  type Thin,
  thinL,
  trouble,
} from '../shared/panels'
import { part } from '../shared/status'
import { Icon } from './icons'
import { bytes, cpuL, deg, diskL, Flag, memL, Meter, num, pct, Row, since, tempL } from './view'

/**
 * A server's panels. How to read and how to ask for confirmation is decided by whoever opens them: the PC and the phone
 * do it differently.
 */
export interface Api {
  /** Changes when the server changes: the earlier data no longer applies. */ id: string
  /** The saved session it comes from, and its name. */ server?: string
  name: string
  read(script: string, secs?: number): Promise<Out>
  /** Empty = the user said no. */ act(a: Act): Promise<Out | null>
  /** Opens a terminal that starts from this command. */ shell(run: string, name: string): void
  toast(text: string, bad?: boolean): void
}
export const PANELS = (): Record<Panel, string> => ({ pve: 'Proxmox', docker: tr`Container`, dischi: tr`Dischi` })

/**
 * Reads, and if `every` is given reads again every so many seconds as long as the page is visible. If a read fails the
 * earlier data stays, with the error next to it.
 */
function useData<T>(api: Api, script: string, parse: (o: Out) => T, every = 0, secs = 60) {
  const [d, setD] = useState<{ v?: T; err: string; busy: boolean }>({ err: '', busy: true }),
    turn = useRef(0),
    busy = useRef(false)
  const load = async () => {
    const k = ++turn.current,
      mine = () => k === turn.current
    busy.current = true
    setD(x => ({ ...x, busy: true }))
    try {
      const o = await api.read(script, secs)
      if (mine())
        setD(x => (o.code === 0 ? { v: parse(o), err: '', busy: false } : { ...x, err: trouble(o), busy: false }))
    } catch (e: any) {
      if (mine()) setD(x => ({ ...x, err: e.message, busy: false }))
    } finally {
      if (mine()) busy.current = false
    }
  }
  useEffect(() => {
    setD({ err: '', busy: true })
    void load()
    const t = every
      ? setInterval(() => {
          if (!busy.current && document.visibilityState === 'visible') void load()
        }, every * 1000)
      : 0
    return () => {
      clearInterval(t)
      turn.current++
    }
  }, [api.id, script])
  return { ...d, load }
}
/** One action at a time per row: while it lasts its buttons are still. */
function useWork(api: Api, after: () => void) {
  const [on, setOn] = useState<ReadonlySet<string>>(new Set())
  const go = async (key: string, a: Act) => {
    if (on.has(key)) return false
    setOn(s => new Set([...s, key]))
    let ok = false
    try {
      const o = await api.act(a)
      if (o) {
        const e = failed(o)
        ok = !e
        api.toast(e || tr`Fatto`, !!e)
        after()
      }
    } catch (e: any) {
      api.toast(e.message, true)
      after()
    }
    setOn(s => {
      const n = new Set(s)
      n.delete(key)
      return n
    })
    return ok
  }
  return { on, go }
}
const B = ({
  n,
  t,
  f,
  off,
  on,
  red,
}: {
  n: string
  t: string
  f: () => void
  off?: boolean
  on?: boolean
  red?: boolean
}) => (
  <button
    type="button"
    class={'pb' + (on ? ' on' : '') + (red ? ' red' : '')}
    title={t}
    aria-label={t}
    aria-pressed={on}
    disabled={off}
    onClick={f}
  >
    <Icon n={n} s={15} />
  </button>
)
const Top = ({
  title,
  sub,
  d,
  children,
}: {
  title: string
  sub?: string
  d: { busy: boolean; load: () => void }
  children?: ComponentChildren
}) => (
  <div class="ptop">
    <h2>{title}</h2>
    <small class="grow">{sub}</small>
    {children}
    <B n="refresh" t={tr`Aggiorna`} f={d.load} off={d.busy} />
  </div>
)
const Wait = ({ err, load }: { err: string; load: () => void }) =>
  err ? (
    <div class="dash-off">
      <p class="err">{err}</p>
      <button class="btn" onClick={load}>{tr`Riprova`}</button>
    </div>
  ) : (
    <p class="empty">{tr`Leggo…`}</p>
  )
const Notes = ({ l }: { l: Note[] }) => (
  <>
    {l.map(n => (
      <p class={'pnote ' + n.level}>
        <Flag l={n.level} />
        {n.text}
      </p>
    ))}
  </>
)
const Thins = ({ l }: { l: Thin[] }) => (
  <>
    {l.map(t => (
      <Row
        name={t.name}
        sub={t.meta > t.data ? tr`metadati` : bytes(t.size)}
        value={pct(Math.max(t.data, t.meta))}
        v={Math.max(t.data, t.meta)}
        l={thinL(t)}
      />
    ))}
  </>
)
const when = (ms: number) =>
  ms ? new Date(ms).toLocaleString(getLang(), { dateStyle: 'medium', timeStyle: 'short' }) : ''

// ---------- Proxmox ----------
export function Pve({ api }: { api: Api }) {
  const d = useData(api, GUESTS, guests, 10),
    w = useWork(api, d.load),
    [open, setOpen] = useState<number | null>(null),
    [q, setQ] = useState('')
  if (!d.v) return <Wait {...d} />
  const { host, list, thin } = d.v,
    run = list.filter(g => g.status === 'running').length,
    nodes = new Set(list.map(g => g.node)).size,
    shown = list.filter(g =>
      `${g.id} ${g.name} ${g.tags.join(' ')} ${g.node}`.toLowerCase().includes(q.trim().toLowerCase()),
    )
  return (
    <>
      <Top title={host || 'Proxmox'} sub={tr`${run} accese su ${list.length}`} d={d}>
        {list.length > 8 && (
          <input
            class="pfind"
            placeholder={tr`Filtra`}
            aria-label={tr`Filtra`}
            value={q}
            onInput={e => setQ(e.currentTarget.value)}
          />
        )}
      </Top>
      {d.err && <p class="err">{d.err}</p>}
      {thin.some(t => thinL(t)) && (
        <section class="tile pwarn">
          <p>{tr`Lo spazio dei dischi virtuali sta finendo. Se finisce si fermano tutte le macchine, e ogni snapshot ne usa ancora.`}</p>
          <Thins l={thin} />
        </section>
      )}
      <div class="plist">
        {shown.map(g => {
          const on = g.status === 'running',
            off = w.on.has(String(g.id)) || !!g.lock,
            go = (what: Parameters<typeof power>[1]) => void w.go(String(g.id), power(g, what)),
            more = open === g.id
          return (
            <section key={g.id} class={'prow' + (more ? ' open' : '')}>
              <div class="pline">
                <i class={'dot ' + (on ? 'aperta' : 'spenta')} />
                <div class="pname">
                  <b>{g.name}</b>
                  <small>
                    {[
                      (g.kind === 'lxc' ? 'CT ' : 'VM ') + g.id,
                      nodes > 1 && g.node,
                      g.template && tr`modello`,
                      w.on.has(String(g.id))
                        ? tr`in corso…`
                        : g.lock
                          ? tr`occupata (${g.lock})`
                          : on
                            ? tr`accesa da ${since(g.up)}`
                            : g.status === 'stopped'
                              ? tr`spenta`
                              : g.status,
                    ]
                      .filter(Boolean)
                      .join(' · ')}
                  </small>
                </div>
                {on && (
                  <div class="puse">
                    <span>
                      CPU <b>{pct(g.cpu)}</b>
                      <Flag l={cpuL(g.cpu)} />
                    </span>
                    <span>
                      RAM{' '}
                      <b>
                        {bytes(g.mem.used)} / {bytes(g.mem.total)}
                      </b>
                      <Flag l={memL(part(g.mem))} />
                    </span>
                  </div>
                )}
                {!g.template && (
                  <div class="pacts">
                    {on ? (
                      <>
                        {g.kind === 'lxc' && g.node === host && (
                          <B
                            n="terminal"
                            t={tr`Terminale dentro ${g.name}`}
                            f={() => api.shell(enterCt(g), guestName(g))}
                          />
                        )}
                        <B n="refresh" t={tr`Riavvia ${g.name}`} f={() => go('reboot')} off={off} />
                        <B n="power" t={tr`Spegni ${g.name}`} f={() => go('shutdown')} off={off} />
                      </>
                    ) : (
                      <B n="play" t={tr`Accendi ${g.name}`} f={() => go('start')} off={off} />
                    )}
                    <B n="camera" t={tr`Snapshot di ${g.name}`} f={() => setOpen(more ? null : g.id)} on={more} />
                  </div>
                )}
              </div>
              {more && (
                <Snaps
                  api={api}
                  g={g}
                  thin={thin}
                  off={off}
                  go={a => w.go(String(g.id), a)}
                  stop={on ? () => go('stop') : undefined}
                />
              )}
            </section>
          )
        })}
        {!shown.length && <p class="empty">{list.length ? tr`Nessun risultato` : tr`Nessuna macchina virtuale`}</p>}
      </div>
    </>
  )
}
function Snaps({
  api,
  g,
  thin,
  off,
  go,
  stop,
}: {
  api: Api
  g: Guest
  thin: Thin[]
  off: boolean
  go: (a: Act) => Promise<boolean>
  stop?: () => void
}) {
  const d = useData(api, snapsOf(g), snaps),
    [name, setName] = useState(snapName),
    [text, setText] = useState(''),
    act = async (a: Act) => {
      const ok = await go(a)
      d.load()
      return ok
    }
  return (
    <div class="psnap">
      <form
        class="pnew"
        onSubmit={e => {
          e.preventDefault()
          void act(snapshot(g, name, text.trim())).then(ok => {
            if (ok) {
              setName(snapName())
              setText('')
            }
          })
        }}
      >
        <input
          aria-label={tr`Nome dello snapshot`}
          value={name}
          maxLength={40}
          spellcheck={false}
          onInput={e => setName(e.currentTarget.value)}
        />
        <input
          class="grow"
          aria-label={tr`Descrizione`}
          placeholder={tr`Perché lo fai (facoltativo)`}
          value={text}
          maxLength={200}
          onInput={e => setText(e.currentTarget.value)}
        />
        <button class="btn main" disabled={off || !goodSnap(name)}>
          {off ? tr`Un momento…` : tr`Crea snapshot`}
        </button>
      </form>
      {!goodSnap(name) && <p class="err">{tr`Il nome comincia con una lettera e può avere lettere, numeri, - e _`}</p>}
      {thin.some(t => thinL(t)) && (
        <p class="pnote warn">
          <Flag l="warn" />
          {tr`Lo spazio è quasi finito: prima di crearne altri elimina gli snapshot che non servono.`}
        </p>
      )}
      {d.err && <p class="err">{d.err}</p>}
      {!d.v && !d.err && <p class="muted">{tr`Leggo…`}</p>}
      {d.v && !d.v.length && <p class="muted">{tr`Nessuno snapshot`}</p>}
      {d.v?.map(s => (
        <div class="psn" key={s.name}>
          <div class="pname">
            <b>{s.name}</b>
            <small>{[when(s.at), s.text, s.ram && tr`con la memoria`].filter(Boolean).join(' · ')}</small>
          </div>
          <button class="btn sm" disabled={off} onClick={() => void act(rollback(g, s))}>{tr`Torna qui`}</button>
          <B n="trash" t={tr`Elimina ${s.name}`} f={() => void act(dropSnap(g, s))} off={off} />
        </div>
      ))}
      {stop && <button class="link red-t" disabled={off} onClick={stop}>{tr`Non si spegne? Spegni di colpo`}</button>}
    </div>
  )
}

// ---------- containers ----------
export function Boxes({ api }: { api: Api }) {
  const d = useData(api, BOXES, boxes, 10),
    use = useData(api, BOXUSE, boxUse, 15),
    w = useWork(api, d.load),
    [log, setLog] = useState<Box | null>(null)
  if (!d.v) return <Wait {...d} />
  const groups = new Map<string, Box[]>()
  for (const b of d.v) groups.set(b.project, [...(groups.get(b.project) ?? []), b])
  if (log) return <Logs api={api} b={log} back={() => setLog(null)} />
  return (
    <>
      <Top
        title={tr`Container`}
        sub={tr`${d.v.filter(b => b.state === 'running').length} attivi su ${d.v.length}`}
        d={d}
      />
      {d.err && <p class="err">{d.err}</p>}
      {[...groups].map(([p, l]) => (
        <div class="plist" key={p}>
          {(p || groups.size > 1) && <h3>{p || tr`Senza progetto`}</h3>}
          {l.map(b => {
            const on = b.state === 'running',
              off = w.on.has(b.name),
              u = use.v?.get(b.name),
              go = (what: Parameters<typeof boxDo>[1]) => void w.go(b.name, boxDo(b, what))
            return (
              <section class="prow" key={b.id || b.name}>
                <div class="pline">
                  <i class={'dot ' + (on ? 'aperta' : 'spenta')} />
                  <div class="pname">
                    <b>
                      {b.name}
                      <Flag l={boxL(b)} />
                    </b>
                    <small title={b.image}>
                      {[off ? tr`in corso…` : b.status, b.ports && tr`porte ${b.ports}`, b.image]
                        .filter(Boolean)
                        .join(' · ')}
                    </small>
                  </div>
                  {on && u && (
                    <div class="puse">
                      <span>
                        CPU <b>{num(u.cpu, 1)}%</b>
                      </span>
                      <span>
                        RAM <b>{u.mem}</b>
                      </span>
                    </div>
                  )}
                  <div class="pacts">
                    <B n="list" t={tr`Log di ${b.name}`} f={() => setLog(b)} />
                    {on ? (
                      <>
                        <B
                          n="terminal"
                          t={tr`Terminale dentro ${b.name}`}
                          f={() => api.shell(enterBox(b), tr`Container ${b.name}`)}
                        />
                        <B n="refresh" t={tr`Riavvia ${b.name}`} f={() => go('restart')} off={off} />
                        <B n="power" t={tr`Ferma ${b.name}`} f={() => go('stop')} off={off} />
                      </>
                    ) : (
                      <B n="play" t={tr`Avvia ${b.name}`} f={() => go('start')} off={off} />
                    )}
                  </div>
                </div>
              </section>
            )
          })}
        </div>
      ))}
      {!d.v.length && <p class="empty">{tr`Nessun container`}</p>}
    </>
  )
}
function Logs({ api, b, back }: { api: Api; b: Box; back: () => void }) {
  const d = useData(api, boxLogs(b), o => o.out),
    r = useRef<HTMLPreElement>(null)
  useEffect(() => {
    if (r.current) r.current.scrollTop = r.current.scrollHeight
  }, [d.v])
  return (
    <>
      <Top title={b.name} sub={tr`ultime 400 righe`} d={d}>
        <button class="btn sm" onClick={back}>{tr`Indietro`}</button>
      </Top>
      {d.err && <p class="err">{d.err}</p>}
      {d.v === undefined ? (
        !d.err && <p class="empty">{tr`Leggo…`}</p>
      ) : (
        <pre class="plog" ref={r} tabIndex={0}>
          {d.v.trimEnd() || tr`(nessun testo)`}
        </pre>
      )}
    </>
  )
}

// ---------- disks ----------
const age = (h: number) => (h >= 8766 ? tr`${num(h / 8766, 1)} anni di lavoro` : tr`${num(h / 24)} giorni di lavoro`)
export function Disks({ api }: { api: Api }) {
  const d = useData(api, DISKS, disks, 0, 120)
  if (!d.v) return <Wait {...d} />
  const h = d.v,
    none = !h.disks.length && !h.raids.length && !h.pools.length && !h.thin.length,
    worst = (l: Note[]): Level =>
      l.some(n => n.level === 'bad') ? 'bad' : l.some(n => n.level === 'warn') ? 'warn' : ''
  const hint = h.noRoot
    ? tr`Per leggere la salute dei dischi servono i permessi di amministratore: collegati come root, o permetti a questo utente sudo senza password`
    : h.noSmart
      ? tr`Per leggere la salute dei dischi installa smartmontools sul server.`
      : ''
  const card = (x: Disk) => (
    <section class="tile" key={x.dev}>
      <h3>
        {x.model || x.dev}
        <Flag l={worst(x.notes)} />
      </h3>
      <small class="pwrap">
        {[x.dev, x.kind, x.size && bytes(x.size), x.hours !== null && age(x.hours)].filter(Boolean).join(' · ')}
      </small>
      <p class={'pstate' + (x.ok === false ? ' bad' : '')}>
        {x.asleep
          ? tr`Fermo: non lo sveglio per leggerlo`
          : x.ok === false
            ? tr`In guasto`
            : x.notes.some(n => n.level)
              ? tr`Da controllare`
              : x.ok
                ? tr`In salute`
                : tr`Non dichiara il suo stato`}
      </p>
      {x.temp !== null && (
        <Row
          name={tr`Temperatura`}
          value={deg(x.temp)}
          v={x.temp}
          l={tempL(x.temp, x.kind === 'NVMe' ? 'nvme' : 'drivetemp')}
        />
      )}
      {x.wear !== null && (
        <Row
          name={tr`Vita consumata`}
          value={pct(x.wear)}
          v={x.wear}
          l={x.wear >= 100 ? 'bad' : x.wear >= 90 ? 'warn' : ''}
        />
      )}
      <Notes l={x.notes} />
    </section>
  )
  return (
    <>
      <Top title={tr`Salute dei dischi`} d={d} />
      {d.err && <p class="err">{d.err}</p>}
      {hint && <p class="pnote">{hint}</p>}
      {none && !hint && <p class="empty">{tr`Nessun disco leggibile`}</p>}
      <div class="lists">
        {h.disks.map(card)}
        {h.raids.map(r => (
          <section class="tile" key={r.name}>
            <h3>
              RAID {r.name}
              <Flag l={r.bad ? 'bad' : ''} />
            </h3>
            <small>{[r.level, r.state].filter(Boolean).join(' · ')}</small>
            <p class={'pstate' + (r.bad ? ' bad' : '')}>
              {r.bad
                ? tr`Manca un disco: sostituiscilo prima che se ne rompa un altro`
                : tr`Tutti i dischi al loro posto`}
            </p>
            {r.busy && <p class="pnote">{r.busy}</p>}
          </section>
        ))}
        {h.pools.map(p => (
          <section class="tile" key={p.name}>
            <h3>
              ZFS {p.name}
              <Flag l={worst(p.notes)} />
            </h3>
            <Row
              name={p.health}
              value={`${bytes(p.used)} / ${bytes(p.size)}`}
              v={part({ used: p.used, total: p.size })}
              l={diskL(part({ used: p.used, total: p.size }))}
            />
            <Notes l={p.notes} />
            {p.scan && <small class="pwrap">{p.scan}</small>}
          </section>
        ))}
        {!!h.thin.length && (
          <section class="tile">
            <h3>{tr`Volumi sottili`}</h3>
            <Thins l={h.thin} />
            {h.thin.some(t => thinL(t)) && (
              <p class="pnote warn">{tr`Se questo spazio finisce si fermano tutte le macchine che lo usano.`}</p>
            )}
          </section>
        )}
      </div>
    </>
  )
}
export const PanelView = ({ p, api }: { p: Panel; api: Api }) =>
  p === 'pve' ? <Pve api={api} /> : p === 'docker' ? <Boxes api={api} /> : <Disks api={api} />
