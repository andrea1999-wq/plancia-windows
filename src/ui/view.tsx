import './view.css'
import type { ComponentChildren } from 'preact'
import { useRef, useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import type { Level } from '../shared/panels'
import { type Detail, KEEP, part, type Point, type Stat, STEP, type Temp } from '../shared/status'
import { Icon } from './icons'

/** Pieces to show a server's status. They don't know where the data comes from: the PC and the phone both use them. */
export const num = (n: number, d = 0) => n.toLocaleString(getLang(), { maximumFractionDigits: d })
export function bytes(n: number) {
  let i = 0
  while (n >= 1000 && i < 5) {
    n /= 1024
    i++
  }
  return `${num(n, i && n < 10 ? 1 : 0)} ${['B', 'KB', 'MB', 'GB', 'TB', 'PB'][i]}`
}
export const speed = (n: number) => bytes(n) + '/s',
  pct = (n: number) => num(n) + '%',
  deg = (n: number) => num(n) + ' °C'
export function since(s: number) {
  const d = Math.floor(s / 86400),
    h = Math.floor((s % 86400) / 3600),
    m = Math.floor((s % 3600) / 60)
  return d ? tr`${d} g ${h} h` : h ? tr`${h} h ${m} min` : tr`${m} min`
}

export const level = (v: number, warn: number, bad: number): Level => (v >= bad ? 'bad' : v >= warn ? 'warn' : '')
export const cpuL = (v: number) => level(v, 80, 95),
  memL = (v: number) => level(v, 85, 95),
  diskL = (v: number) => level(v, 80, 90)
/** Disks suffer from heat before the processor does. */
export const tempL = (t: number, name = '') =>
  /drivetemp/.test(name)
    ? level(t, 50, 60)
    : /nvme/.test(name)
      ? level(t, 70, 80)
      : /^pch/.test(name)
        ? level(t, 90, 100)
        : level(t, 75, 88)
export const Flag = ({ l }: { l: Level }) =>
  l ? (
    <span class={'flag ' + l} title={l === 'bad' ? tr`Valore critico` : tr`Valore alto`}>
      <Icon n="warn" s={13} />
    </span>
  ) : null
export const Meter = ({ v, l = '', label }: { v: number; l?: Level; label: string }) => (
  <span
    class={'meter ' + l}
    role="meter"
    aria-label={label}
    aria-valuenow={Math.round(v)}
    aria-valuemin={0}
    aria-valuemax={100}
  >
    <i style={{ width: `${Math.max(1.5, Math.min(100, v))}%` }} />
  </span>
)
/** The disk to keep an eye on: the system one, or another if it is fuller and close to the limit. */
export function mainDisk(s: Stat) {
  const d = s.disks ?? [],
    root = d.find(x => x.mount === '/' || /^C:/i.test(x.mount)) ?? d[0],
    full = [...d].sort((a, b) => part(b) - part(a))[0]
  return full && root && part(full) >= 80 && part(full) > part(root) ? full : root
}
export const hottest = (s: Stat) => s.temps.find(t => t.c === s.temp)?.name ?? ''

/** The trend of the last minutes: a single series, scale from zero, value when the mouse passes over. */
function Spark({
  data,
  max,
  show,
  label,
}: {
  data: number[]
  max?: number
  show: (n: number) => string
  label: string
}) {
  const [at, setAt] = useState<number | null>(null),
    box = useRef<HTMLDivElement>(null),
    top = max ?? Math.max(10240, ...data) * 1.1,
    x = (i: number) => (100 * (KEEP - data.length + i)) / (KEEP - 1),
    y = (v: number) => 100 - 100 * Math.min(1, v / top)
  const pts = data.map((v, i) => `${x(i).toFixed(2)},${y(v).toFixed(2)}`).join(' '),
    i = at === null ? null : Math.min(data.length - 1, at),
    last = data.length - 1
  const move = (e: PointerEvent) => {
    const r = box.current!.getBoundingClientRect(),
      k = Math.round(((e.clientX - r.left) / r.width) * (KEEP - 1)) - (KEEP - data.length)
    setAt(k < 0 ? null : k)
  }
  return (
    <div
      class="spark"
      ref={box}
      role="img"
      aria-label={`${label}: ${last >= 0 ? show(data[last]) : ''}`}
      onPointerMove={move}
      onPointerLeave={() => setAt(null)}
    >
      <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
        {data.length > 1 && (
          <>
            <polygon points={`${x(0)},100 ${pts} 100,100`} />
            <polyline points={pts} />
          </>
        )}
      </svg>
      {last >= 0 && <i class="end" style={{ left: `${x(i ?? last)}%`, top: `${y(data[i ?? last])}%` }} />}
      {i !== null && (
        <>
          <i class="cross" style={{ left: `${x(i)}%` }} />
          <span class={'tip' + (x(i) > 60 ? ' left' : '')} style={{ left: `${x(i)}%` }}>
            <b>{show(data[i])}</b> {last - i ? tr`${since2((last - i) * STEP)} fa` : tr`adesso`}
          </span>
        </>
      )}
    </div>
  )
}
const since2 = (s: number) => (s < 60 ? `${s} s` : `${Math.floor(s / 60)} min${s % 60 ? ` ${s % 60} s` : ''}`)
export const Tile = ({
  title,
  value,
  sub,
  l = '',
  children,
}: {
  title: string
  value: string
  sub?: string
  l?: Level
  children?: ComponentChildren
}) => (
  <section class="tile">
    <h3>
      {title}
      <Flag l={l} />
    </h3>
    <strong>{value}</strong>
    <small title={sub}>{sub || '\u00a0'}</small>
    {children}
  </section>
)
export const Row = ({
  name,
  sub,
  value,
  v,
  l = '',
}: {
  name: string
  sub?: string
  value: string
  v: number
  l?: Level
}) => (
  <div class="mrow">
    <span title={name}>
      {name}
      {sub && <small>{sub}</small>}
    </span>
    <b>
      {value}
      <Flag l={l} />
    </b>
    <Meter v={v} l={l} label={name} />
  </div>
)

function tempName(t: Temp) {
  const what: Record<string, string> = {
    coretemp: 'CPU',
    k10temp: 'CPU',
    zenpower: 'CPU',
    x86_pkg_temp: 'CPU',
    cpu_thermal: 'CPU',
    nvme: 'NVMe',
    drivetemp: tr`Disco`,
    acpitz: tr`Scheda madre`,
    amdgpu: 'GPU',
    nouveau: 'GPU',
    i915: 'GPU',
    iwlwifi_1: 'Wi-Fi',
    pch_cannonlake: 'Chipset',
  }
  const k = what[t.name] ?? (/^pch/.test(t.name) ? 'Chipset' : /wifi|wlan/.test(t.name) ? 'Wi-Fi' : t.name),
    core = /^Core (\d+)$/.exec(t.label)
  return {
    name: core ? tr`Core ${core[1]}` : /^Package/.test(t.label) ? 'CPU' : k,
    sub:
      core || /^Package/.test(t.label)
        ? ''
        : [t.model, t.label === 'Composite' ? '' : t.label].filter(Boolean).join(' · '),
  }
}
/**
 * The single cores matter only if the reading of the whole processor is missing; for an NVMe the overall value counts,
 * not the inner sensors.
 */
function temps(s: Stat) {
  const pack = s.temps.some(t => /^Package|^Tctl|^Tdie/.test(t.label))
  return s.temps
    .filter(t => !(pack && /^Core \d+$/.test(t.label)) && !(t.name === 'nvme' && /^Sensor/.test(t.label)))
    .sort((a, b) => b.c - a.c)
}

/** A server's full status: numbers, trend, disks, temperatures and processes. */
export function StatView({ s, hist, det, title }: { s: Stat; hist: Point[]; det?: Detail; title: string }) {
  const [by, setBy] = useState<'cpu' | 'ram'>('cpu'),
    col = (k: keyof Point) => hist.map(p => p[k])
  const mem = part(s.mem),
    procs = (by === 'cpu' ? (det?.top ?? s.top) : (det?.big ?? s.big)) ?? [],
    heat = temps(s),
    hot = heat.find(t => t.c === s.temp)
  return (
    <>
      <div class="dash-head">
        <h2>{s.host || title}</h2>
        <p>{[s.os, s.kernel, tr`acceso da ${since(s.up)}`].filter(Boolean).join(' · ')}</p>
        {det?.reboot && (
          <span class="note-w">
            <Icon n="warn" s={13} />
            {tr`Riavvio richiesto dagli aggiornamenti`}
          </span>
        )}
        {!!det?.failed?.length && (
          <span class="note-w" title={det.failed.join('\n')}>
            <Icon n="warn" s={13} />
            {tr`Servizi fermi per errore: ${det.failed.slice(0, 3).join(', ') + (det.failed.length > 3 ? '…' : '')}`}
          </span>
        )}
      </div>
      <div class="tiles">
        <Tile title={tr`Processore`} value={pct(s.cpu)} l={cpuL(s.cpu)} sub={s.model}>
          <Spark data={col('cpu')} max={100} show={pct} label={tr`Processore`} />
        </Tile>
        <Tile
          title={tr`Memoria`}
          value={pct(mem)}
          l={memL(mem)}
          sub={
            tr`${bytes(s.mem.used)} di ${bytes(s.mem.total)}` + (s.swap.total ? ` · swap ${bytes(s.swap.used)}` : '')
          }
        >
          <Spark data={col('mem')} max={100} show={pct} label={tr`Memoria`} />
        </Tile>
        {s.temp !== null ? (
          <Tile
            title={tr`Temperatura`}
            value={deg(s.temp)}
            l={tempL(s.temp, hot?.name)}
            sub={hot && [tempName(hot).name, tempName(hot).sub].filter(Boolean).join(' · ')}
          >
            <Spark data={col('temp')} max={100} show={deg} label={tr`Temperatura`} />
          </Tile>
        ) : (
          <Tile
            title={tr`Temperatura`}
            value="–"
            sub={
              s.virt && s.virt !== 'none'
                ? tr`È una macchina virtuale: guarda quella del server fisico`
                : tr`Il server non ha sensori leggibili`
            }
          />
        )}
        {s.load && (
          <Tile
            title={tr`Carico`}
            value={num(s.load[0] ?? 0, 2)}
            sub={tr`${num(s.load[1] ?? 0, 2)} in 5 min · ${num(s.load[2] ?? 0, 2)} in 15 min · ${s.per.length} core`}
          >
            <Spark
              data={col('load')}
              max={Math.max(1, s.per.length, ...col('load'))}
              show={n => num(n, 2)}
              label={tr`Carico`}
            />
          </Tile>
        )}
        <Tile title={tr`Rete in arrivo`} value={speed(s.net.rx)} sub={s.net.name}>
          <Spark data={col('rx')} show={speed} label={tr`Rete in arrivo`} />
        </Tile>
        <Tile title={tr`Rete in uscita`} value={speed(s.net.tx)} sub={s.net.name}>
          <Spark data={col('tx')} show={speed} label={tr`Rete in uscita`} />
        </Tile>
        <Tile title={tr`Lettura dai dischi`} value={speed(s.io.r)}>
          <Spark data={col('r')} show={speed} label={tr`Lettura dai dischi`} />
        </Tile>
        <Tile title={tr`Scrittura sui dischi`} value={speed(s.io.w)}>
          <Spark data={col('w')} show={speed} label={tr`Scrittura sui dischi`} />
        </Tile>
      </div>
      <p class="dash-note">{tr`I grafici mostrano gli ultimi 6 minuti.`}</p>
      <div class="lists">
        <section class="tile">
          <h3>{tr`Dischi`}</h3>
          {(s.disks ?? []).map(d => (
            <Row
              name={d.mount}
              sub={d.type}
              value={`${bytes(d.used)} / ${bytes(d.total)}`}
              v={part(d)}
              l={diskL(part(d))}
            />
          ))}
          {!s.disks?.length && <p class="muted">{tr`Nessun disco leggibile`}</p>}
        </section>
        {!!heat.length && (
          <section class="tile">
            <h3>{tr`Temperature`}</h3>
            {heat.slice(0, 12).map(t => {
              const n = tempName(t)
              return <Row name={n.name} sub={n.sub} value={deg(t.c)} v={t.c} l={tempL(t.c, t.name)} />
            })}
          </section>
        )}
        {!!s.per.length && (
          <section class="tile">
            <h3>
              {tr`Core del processore`}
              <small>{s.per.length}</small>
            </h3>
            <div class="cores">
              {s.per.map((v, i) => (
                <span title={`${tr`Core ${i}`}: ${pct(v)}`}>
                  <Meter v={v} l={cpuL(v)} label={tr`Core ${i}`} />
                </span>
              ))}
            </div>
          </section>
        )}
        {(s.gpu || []).map(g => (
          <section class="tile">
            <h3>{g.name}</h3>
            <Row name="GPU" value={`${pct(g.use)} · ${deg(g.c)}`} v={g.use} l={tempL(g.c)} />
            <Row name={tr`Memoria`} value={`${bytes(g.used)} / ${bytes(g.total)}`} v={part(g)} l={memL(part(g))} />
          </section>
        ))}
        <section class="tile procs">
          <h3>
            {tr`Processi`}
            {det && <small>{num(det.count)}</small>}
            <span class="grow" />
            <span class="seg sm">
              <button class={by === 'cpu' ? 'on' : ''} aria-pressed={by === 'cpu'} onClick={() => setBy('cpu')}>
                CPU
              </button>
              <button class={by === 'ram' ? 'on' : ''} aria-pressed={by === 'ram'} onClick={() => setBy('ram')}>
                RAM
              </button>
            </span>
          </h3>
          <table>
            <thead>
              <tr>
                <th>{tr`Nome`}</th>
                <th>PID</th>
                <th>CPU</th>
                <th>RAM</th>
              </tr>
            </thead>
            <tbody>
              {procs.map(p => (
                <tr key={p.pid}>
                  <td title={p.name}>{p.name}</td>
                  <td>{p.pid}</td>
                  <td>{num(p.cpu, 1)}%</td>
                  <td>{bytes(p.rss)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {!procs.length && <p class="muted">{tr`Leggo i processi…`}</p>}
        </section>
        {s.nets.length > 1 && (
          <section class="tile">
            <h3>{tr`Schede di rete`}</h3>
            <table>
              <thead>
                <tr>
                  <th>{tr`Nome`}</th>
                  <th>↓</th>
                  <th>↑</th>
                </tr>
              </thead>
              <tbody>
                {s.nets.slice(0, 12).map(n => (
                  <tr key={n.name}>
                    <td title={n.name}>{n.name}</td>
                    <td>{speed(n.rx)}</td>
                    <td>{speed(n.tx)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        )}
      </div>
    </>
  )
}
