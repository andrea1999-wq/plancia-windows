/**
 * Status of a server read from the phone: same script and same rules as src-tauri/src/mon.rs, which does it on the PC.
 */
export interface Net {
  name: string
  rx: number
  tx: number
}
export interface Proc {
  pid: number
  name: string
  cpu: number
  rss: number
}
export interface Temp {
  name: string
  label: string
  c: number
  model?: string
}
export interface Stat {
  host: string
  os: string
  kernel: string
  model: string
  virt?: string
  windows?: boolean
  up: number
  load?: number[]
  cpu: number
  per: number[]
  mem: { total: number; used: number }
  swap: { total: number; used: number }
  net: Net
  nets: Net[]
  io: { r: number; w: number }
  temp: number | null
  temps: Temp[]
  disks: { mount: string; type: string; used: number; total: number }[] | null
  gpu?: { name: string; use: number; used: number; total: number; c: number }[] | null
  top?: Proc[]
  big?: Proc[]
}
export interface Detail {
  top: Proc[]
  big: Proc[]
  count: number
  failed?: string[]
  reboot?: boolean
  users?: number
}
export type Point = Record<'cpu' | 'load' | 'mem' | 'temp' | 'rx' | 'tx' | 'r' | 'w', number>
/** Reads kept for the charts, one every STEP seconds. */
export const KEEP = 120,
  STEP = 3
export const part = (x: { used: number; total: number }) => (x.total ? (100 * x.used) / x.total : 0)
export const point = (d: Stat): Point => ({
  cpu: d.cpu,
  load: d.load?.[0] ?? 0,
  mem: part(d.mem),
  temp: d.temp ?? 0,
  rx: d.net.rx,
  tx: d.net.tx,
  r: d.io.r,
  w: d.io.w,
})

const n = (t?: string) => {
    const x = Number(t)
    return t && Number.isFinite(x) ? x : 0
  },
  one = (x: number) => Math.round(x * 10) / 10,
  words = (l: string) => l.trim().split(/\s+/)
const REAL = [
  'ext2',
  'ext3',
  'ext4',
  'xfs',
  'btrfs',
  'zfs',
  'ntfs',
  'ntfs3',
  'fuseblk',
  'f2fs',
  'exfat',
  'bcachefs',
  'jfs',
  'reiserfs',
]
const inner = (i: string) =>
  i === 'lo' || /^(veth|docker|br-|virbr|tap|fwbr|fwpr|fwln|cali|flannel|cni|ifb|dummy)/.test(i)
/** The network card towards the Internet; if it isn't known which, the one that works the most. */
const mainNet = (l: Net[], gw?: string): Net =>
  l.find(x => x.name === gw) ??
  l.reduce<Net | undefined>((a, b) => (a && a.rx + a.tx >= b.rx + b.tx ? a : b), undefined) ?? {
    name: '',
    rx: 0,
    tx: 0,
  }
/** The processor's temperature; if missing, the highest one. */
function hot(l: Temp[]) {
  const cpu = l.filter(t => /^(coretemp|k10temp|zenpower|x86_pkg_temp)$|cpu|soc/i.test(t.name)),
    from = cpu.length ? cpu : l
  return from.length ? Math.max(...from.map(t => t.c)) : null
}

/** The script's output, line by line. Percentages and speeds come from the comparison with the previous read. */
export class Reader {
  private on = false
  private info = new Map<string, string>()
  private part = ''
  private rows = new Map<string, string[]>()
  private keep: { disks?: Stat['disks']; gpu?: Stat['gpu']; failed?: string[]; reboot?: boolean; users?: number } = {}
  private was = {
    up: 0,
    cpu: [] as [number, number][],
    net: new Map<string, [number, number]>(),
    io: [0, 0],
    proc: new Map<number, number>(),
  }
  constructor(private what: 'base' | 'detail') {}
  line(l: string): Stat | Detail | null {
    if (l === '@@info') {
      this.on = true
      this.part = 'info'
      return null
    }
    if (!this.on) return null
    if (l === '@@tick') {
      this.rows.clear()
      this.part = ''
      return null
    }
    if (l === '@@end') return this.what === 'base' ? this.base() : this.detail()
    if (this.part === 'info') {
      const i = l.indexOf('=')
      if (i > 0) this.info.set(l.slice(0, i), l.slice(i + 1).trim())
      return null
    }
    if (l.startsWith('@')) {
      const i = l.indexOf(' '),
        k = i < 0 ? l.slice(1) : l.slice(1, i),
        v = i < 0 ? '' : l.slice(i + 1)
      this.part = k
      const e = this.rows.get(k) ?? []
      if (v) e.push(v)
      this.rows.set(k, e)
    } else this.rows.get(this.part)?.push(l)
    return null
  }
  private of(k: string) {
    return this.rows.get(k) ?? []
  }
  private step(): [number, number] {
    const up = n(words(this.of('up')[0] ?? '')[0]),
      d = this.was.up > 0 ? Math.max(0, up - this.was.up) : 0
    this.was.up = up
    return [up, d]
  }
  private base(): Stat | null {
    const [up, dt] = this.step(),
      rate = (a: number, b: number) => (dt > 0 ? Math.round(Math.max(0, (a - b) / dt)) : 0)
    const cpu = this.of('cpu').map(l => {
      const v = words(l).slice(1, 9).map(n)
      return [v.reduce((a, b) => a + b, 0), (v[3] ?? 0) + (v[4] ?? 0)] as [number, number]
    })
    if (!cpu.length) return null
    const same = this.was.cpu.length === cpu.length,
      used = cpu.map((c, i) => {
        const o = same ? this.was.cpu[i] : [0, 0],
          t = c[0] - o[0]
        return t > 0 ? one(Math.min(100, Math.max(0, 100 * (1 - (c[1] - o[1]) / t)))) : 0
      })
    this.was.cpu = cpu
    const m = new Map(
        this.of('mem')
          .filter(l => l.includes(':'))
          .map(l => {
            const [k, v] = l.split(':')
            return [k, n(words(v)[0]) * 1024]
          }),
      ),
      g = (k: string) => m.get(k) ?? 0,
      total = g('MemTotal'),
      free = m.get('MemAvailable') ?? g('MemFree') + g('Buffers') + g('Cached')
    const now = this.of('net')
        .filter(l => l.includes(':'))
        .map(l => {
          const i = l.indexOf(':'),
            f = words(l.slice(i + 1))
          return { name: l.slice(0, i).trim(), a: n(f[0]), b: n(f[8]) }
        }),
      gw = words(this.of('gw')[0] ?? '')[0] || undefined
    const nets = now
      .filter(x => !inner(x.name) || x.name === gw)
      .map(x => {
        const [a, b] = this.was.net.get(x.name) ?? [x.a, x.b]
        return { name: x.name, rx: rate(x.a, a), tx: rate(x.b, b) }
      })
    this.was.net = new Map(now.map(x => [x.name, [x.a, x.b]]))
    const io = this.of('io')
        .map(words)
        .reduce((s, f) => [s[0] + n(f[5]) * 512, s[1] + n(f[9]) * 512], [0, 0]),
      old = this.was.io
    this.was.io = io
    const temps = this.of('temp')
      .map(l => l.split('|').map(x => x.trim()))
      .map(f => ({ name: f[0], label: f[1] ?? '', c: one(n(f[2]) / 1000), model: f[3] ?? '' }))
      .filter(t => t.c > 0 && t.c < 150)
    if (this.rows.has('df')) {
      const seen: string[] = []
      this.keep.disks = this.of('df')
        .map(words)
        .filter(f => f.length >= 7 && n(f[2]) > 0)
        .flatMap(f => {
          const [src, type] = f,
            mount = f.slice(6).join(' ')
          if (mount !== '/' && (!REAL.includes(type) || (type === 'zfs' && src.includes('/')) || seen.includes(src)))
            return []
          seen.push(src)
          const used = n(f[3]) * 1024
          return [{ mount, type, used, total: used + n(f[4]) * 1024 }]
        })
    }
    if (this.rows.has('gpu'))
      this.keep.gpu = this.of('gpu')
        .map(l => l.split(',').map(x => x.trim()))
        .filter(f => f.length === 5)
        .map(f => ({ name: f[0], use: n(f[1]), used: n(f[2]) * 1048576, total: n(f[3]) * 1048576, c: n(f[4]) }))
    const i = (k: string) => this.info.get(k) ?? ''
    return {
      host: i('host'),
      os: i('os'),
      kernel: i('kernel'),
      model: i('cpu'),
      virt: i('virt'),
      up,
      load: words(this.of('load')[0] ?? '')
        .slice(0, 3)
        .map(n),
      cpu: used[0],
      per: used.slice(1),
      mem: { total, used: Math.max(0, total - free) },
      swap: { total: g('SwapTotal'), used: g('SwapTotal') - g('SwapFree') },
      net: mainNet(nets, gw),
      nets,
      io: { r: rate(io[0], old[0]), w: rate(io[1], old[1]) },
      temp: hot(temps),
      temps,
      disks: this.keep.disks ?? null,
      gpu: this.keep.gpu ?? null,
    }
  }
  private detail(): Detail {
    const [, dt] = this.step(),
      hz = n(this.info.get('hz')) || 100,
      page = n(this.info.get('page')) || 4096,
      cores = n(this.info.get('cores')) || 1
    const l = this.of('proc')
      .map(x => /^(\d+) (\d+) (\d+) (.*)$/.exec(x))
      .filter(f => !!f)
      .map(f => ({ pid: n(f[1]), t: n(f[2]), rss: n(f[3]) * page, name: f[4] }))
    const p = l.map(({ pid, t, rss, name }) => {
      const o = this.was.proc.get(pid)
      return {
        pid,
        name,
        cpu: o !== undefined && dt > 0 ? one(Math.max(0, (((t - o) / hz / dt) * 100) / cores)) : 0,
        rss,
      }
    })
    this.was.proc = new Map(l.map(x => [x.pid, x.t]))
    const big = [...p].sort((a, b) => b.rss - a.rss)
    if (this.rows.has('fail')) {
      this.keep.failed = this.of('fail')
      this.keep.reboot = this.rows.has('reboot')
      this.keep.users = n(words(this.of('users')[0] ?? '')[0])
    }
    return {
      top: [...big].sort((a, b) => b.cpu - a.cpu).slice(0, 10),
      big: big.slice(0, 10),
      count: l.length,
      failed: this.keep.failed,
      reboot: this.keep.reboot,
      users: this.keep.users,
    }
  }
}
/** PowerShell already sends percentages and speeds; numbers that are missing or written as text become numbers. */
export function fromWindows(v: any): Stat {
  const text = ['name', 'host', 'os', 'kernel', 'model', 'mount', 'type', 'label'],
    lists = ['disks', 'temps', 'nets', 'top', 'big', 'per']
  const fix = (x: any, key: string): any =>
    Array.isArray(x)
      ? x.map(y => fix(y, key))
      : x && typeof x === 'object'
        ? Object.fromEntries(Object.entries(x).map(([k, y]) => [k, fix(y, k)]))
        : typeof x === 'string' && !text.includes(key)
          ? n(x)
          : x === null && !lists.includes(key)
            ? 0
            : x
  const o = fix(v, '')
  for (const k of lists) o[k] = Array.isArray(o[k]) ? o[k] : o[k] === null || o[k] === undefined ? [] : [o[k]]
  return { ...o, net: mainNet(o.nets), temp: hot(o.temps), windows: true }
}
/** Same command as mon.rs: PowerShell wants the text in UTF-16. */
export function powershell(script: string) {
  let s = ''
  for (const c of script
    .split(/\r?\n/)
    .filter((x, i, a) => x || i < a.length - 1)
    .join('\n')) {
    const k = c.charCodeAt(0)
    s += String.fromCharCode(k & 255, k >> 8)
  }
  return `powershell -NoProfile -NonInteractive -EncodedCommand ${btoa(s)}`
}
export const linux = (script: string, what: 'base' | 'detail') =>
  `${script.replaceAll('\r', '')}\n${what} < /dev/null\n`
