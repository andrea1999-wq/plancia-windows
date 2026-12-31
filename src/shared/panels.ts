import { tr } from './i18n'

/**
 * A server's panels: Proxmox machines, containers, disk health. Here the commands are written and the answers read, the
 * same for PC and phone. They run in the SSH connection already open, outside the terminal: nothing is installed on the
 * server.
 */
export interface Out {
  code: number | null
  out: string
  err: string
}
/**
 * An action that changes something. `cmd` is the part that matters, to be shown and written in the log; `script` is
 * what really runs and contains it: on the PC the engine rebuilds it from `cmd` (scripts/rust-ui.mjs), what comes from
 * here doesn't count.
 */
export interface Act {
  cmd: string
  script: string
  /** Description for the log. */ log: string
  title?: string
  text?: string
  ok?: string
  danger?: boolean
  secs?: number
}
export type Level = '' | 'warn' | 'bad'
export type Panel = 'pve' | 'docker' | 'dischi'

/** Any text as a single word for `sh`. */
export const word = (s: string) => `'${s.replaceAll("'", "'\\''")}'`
const HEAD = `export LC_ALL=C; PATH=$PATH:/usr/local/sbin:/usr/local/bin:/usr/sbin:/sbin; R=; [ "$(id -u)" = 0 ] || R='sudo -n'; T=; command -v timeout >/dev/null 2>&1 && T='timeout 20'\n`
/** Docker or Podman; sudo only if one's own permissions aren't enough. */
const DOCKER = `D=; for x in docker podman; do command -v $x >/dev/null 2>&1 && { D=$x; break; }; done; [ -n "$D" ] || { echo 'docker non trovato' >&2; exit 127; }; $D ps >/dev/null 2>&1 || D="$R $D"; docker() { command $D "$@"; }\n`
/** The script reaches `sh` from the standard input: inside a function, so no command eats it up. */
const script = (body: string, head = '') => `fai() {\n${HEAD}${head}${body}\n}\nfai < /dev/null\n`
/** The first useful line of an error. Without free sudo it is said plainly. */
export function trouble(o: Out) {
  const t = (o.err.trim() || o.out.trim())
    .split('\n')
    .map(l => l.trim())
    .filter(Boolean)
  if (t.some(l => /^sudo:|a password is required/.test(l)))
    return tr`Servono i permessi di amministratore: collegati come root, o permetti a questo utente sudo senza password`
  return (
    t.find(l => !/^(Warning|WARN)/i.test(l))?.slice(0, 300) ?? tr`Il comando non è riuscito (codice ${o.code ?? '?'})`
  )
}
const json = <T>(t: string, no: T): T => {
  try {
    return JSON.parse(t)
  } catch {
    return no
  }
}
/** Splits the output into parts: "@@name rest" opens a new part. */
function parts(out: string) {
  const l: { name: string; arg: string; text: string[] }[] = []
  for (const r of out.split('\n')) {
    const m = /^@@(\w+) ?(.*)$/.exec(r)
    if (m) l.push({ name: m[1], arg: m[2], text: [] })
    else l.at(-1)?.text.push(r)
  }
  return l.map(p => ({ ...p, text: p.text.join('\n') }))
}

// ---------- which panels this server has ----------
export const PROBE = script(`[ -d /etc/pve/local ] && command -v pvesh >/dev/null 2>&1 && echo pve
for x in docker podman; do command -v $x >/dev/null 2>&1 && { echo docker; break; }; done
systemd-detect-virt -cq 2>/dev/null && return
{ [ -r /proc/stat ] && ! systemd-detect-virt -q 2>/dev/null; } || grep -q '^md' /proc/mdstat 2>/dev/null || [ -n "$(zpool list -H 2>/dev/null)" ] && echo dischi
return 0`)
export const panels = (o: Out) => (['pve', 'docker', 'dischi'] as Panel[]).filter(p => o.out.split('\n').includes(p))

// ---------- Proxmox ----------
export interface Guest {
  id: number
  kind: 'qemu' | 'lxc'
  node: string
  name: string
  status: string
  cpu: number
  cores: number
  mem: { used: number; total: number }
  disk: { used: number; total: number }
  up: number
  tags: string[]
  lock?: string
  template: boolean
}
export interface Thin {
  name: string
  size: number
  data: number
  meta: number
}
export interface Snap {
  name: string
  text: string
  at: number
  ram: boolean
}
const THIN = `echo; echo @@thin; $T $R lvs --noheadings --nosuffix --units b --separator '|' -o vg_name,lv_name,lv_size,data_percent,metadata_percent -S segtype=thin-pool 2>/dev/null`
const thin = (t: string): Thin[] =>
  t
    .split('\n')
    .map(l => l.trim().split('|'))
    .filter(f => f.length === 5)
    .map(f => ({ name: `${f[0]}/${f[1]}`, size: Number(f[2]) || 0, data: Number(f[3]) || 0, meta: Number(f[4]) || 0 }))
export const GUESTS = script(
  `echo "@@host $(uname -n)"; echo @@list; $T $R pvesh get /cluster/resources --type vm --output-format json; c=$?; ${THIN}; return $c`,
)
export function guests(o: Out): { host: string; list: Guest[]; thin: Thin[] } {
  const p = parts(o.out),
    of = (k: string) => p.find(x => x.name === k),
    l = json<any[]>(of('list')?.text ?? '', []),
    num = (x: any) => Number(x) || 0
  return {
    host: of('host')?.arg.split('.')[0] ?? '',
    thin: thin(of('thin')?.text ?? ''),
    list: (Array.isArray(l) ? l : [])
      .filter(g => (g.type === 'qemu' || g.type === 'lxc') && Number.isInteger(g.vmid) && /^[\w.-]+$/.test(g.node))
      .map(g => ({
        id: g.vmid,
        kind: g.type,
        node: g.node,
        name: String(g.name ?? g.vmid),
        status: String(g.status ?? ''),
        cpu: 100 * num(g.cpu),
        cores: num(g.maxcpu),
        mem: { used: num(g.mem), total: num(g.maxmem) },
        disk: { used: num(g.disk), total: num(g.maxdisk) },
        up: num(g.uptime),
        tags: String(g.tags ?? '')
          .split(/[;, ]+/)
          .filter(Boolean),
        lock: g.lock || undefined,
        template: !!g.template,
      }))
      .sort((a, b) => a.id - b.id),
  }
}
const label = (g: Guest) => `${g.kind === 'lxc' ? 'CT' : 'VM'} ${g.id} (${g.name})`,
  path = (g: Guest) => `/nodes/${g.node}/${g.kind}/${g.id}`
/** pvesh ends well even if the job failed: the real outcome is in Proxmox's task log. */
const task = (cmd: string) =>
  script(`o=$($R ${cmd} 2>&1); c=$?; printf '%s\\n' "$o" | tail -n 20; [ $c = 0 ] || return $c
u=$(printf '%s\\n' "$o" | grep -o 'UPID:[A-Za-z0-9@!:_.-]*' | tail -n 1); [ -n "$u" ] || return 0; n=\${u#UPID:}; n=\${n%%:*}
while s=$($R pvesh get "/nodes/$n/tasks/$u/status" --output-format json 2>&1); do case $s in *'"status":"running"'*) sleep 1;; *) break;; esac; done; echo; echo "@@esito $(printf %s "$s" | tr -d '\\n')"`)
/** The error's text, or empty if the job succeeded. */
export function failed(o: Out) {
  if (o.code !== 0) return trouble(o)
  const s = parts(o.out).find(p => p.name === 'esito')
  if (!s) return ''
  const x = json<any>(s.arg, {}).exitstatus
  return x === undefined || x === 'OK' || /^WARNINGS/.test(x) ? '' : String(x).slice(0, 300)
}
export type Power = 'start' | 'shutdown' | 'reboot' | 'stop'
export function power(g: Guest, what: Power): Act {
  const cmd = `pvesh create ${path(g)}/status/${what}`,
    n = label(g),
    base = { cmd, script: task(cmd), log: `Proxmox: ${what} ${n}`, secs: 420 }
  if (what === 'start') return base
  if (what === 'stop')
    return {
      ...base,
      danger: true,
      title: tr`Spegnere di colpo ${n}?`,
      text: tr`È come staccare la corrente: quello che non è stato salvato si perde. Usalo solo se non si spegne normalmente.`,
      ok: tr`Spegni di colpo`,
    }
  return what === 'reboot'
    ? {
        ...base,
        title: tr`Riavviare ${n}?`,
        text: tr`I suoi servizi si fermano finché non è ripartito.`,
        ok: tr`Riavvia`,
      }
    : {
        ...base,
        title: tr`Spegnere ${n}?`,
        text: tr`I suoi servizi si fermano finché non lo riaccendi.`,
        ok: tr`Spegni`,
      }
}
export const snapsOf = (g: Guest) => script(`$T $R pvesh get ${path(g)}/snapshot --output-format json`)
export const snaps = (o: Out): Snap[] => {
  const l = json<any[]>(o.out.trim(), [])
  return (Array.isArray(l) ? l : [])
    .filter(s => s.name !== 'current' && /^[A-Za-z][\w-]*$/.test(s.name))
    .map(s => ({
      name: String(s.name),
      text: String(s.description ?? '').trim(),
      at: (Number(s.snaptime) || 0) * 1000,
      ram: !!s.vmstate,
    }))
    .sort((a, b) => b.at - a.at)
}
/** Proxmox's rules: it starts with a letter, 40 characters at most. */
export const goodSnap = (n: string) => /^[A-Za-z][\w-]{1,39}$/.test(n)
/** plancia-20261224-1530 */
export function snapName(d = new Date()) {
  const p = (n: number) => String(n).padStart(2, '0')
  return `plancia-${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`
}
export function snapshot(g: Guest, name: string, text = ''): Act {
  const cmd = `pvesh create ${path(g)}/snapshot --snapname ${word(name)}${text ? ` --description ${word(text)}` : ''}`
  return { cmd, script: task(cmd), log: `Proxmox: snapshot ${name} di ${label(g)}`, secs: 900 }
}
export function rollback(g: Guest, s: Snap): Act {
  const cmd = `pvesh create ${path(g)}/snapshot/${s.name}/rollback`
  return {
    cmd,
    script: task(cmd),
    log: `Proxmox: ritorno allo snapshot ${s.name} di ${label(g)}`,
    secs: 900,
    danger: true,
    title: tr`Riportare ${label(g)} allo snapshot ${s.name}?`,
    text: tr`Tutto quello che è cambiato lì dentro dopo lo snapshot si perde e non si recupera.`,
    ok: tr`Torna indietro`,
  }
}
export function dropSnap(g: Guest, s: Snap): Act {
  const cmd = `pvesh delete ${path(g)}/snapshot/${s.name}`
  return {
    cmd,
    script: task(cmd),
    log: `Proxmox: eliminato lo snapshot ${s.name} di ${label(g)}`,
    secs: 900,
    danger: true,
    title: tr`Eliminare lo snapshot ${s.name}?`,
    text: tr`${label(g)} resta com'è adesso, ma non potrai più tornare a quel momento.`,
    ok: tr`Elimina`,
  }
}
/** A terminal inside a container of this same server. */
export const enterCt = (g: Guest) => `${ROOT}exec $R pct enter ${g.id}`
const ROOT = `PATH=$PATH:/usr/local/bin:/usr/sbin:/sbin; R=; [ "$(id -u)" = 0 ] || R=sudo; `
export const guestName = label
/** The space of thin volumes runs out for all of them together: a snapshot asks for more of it. */
export const thinL = (t: Thin): Level => {
  const v = Math.max(t.data, t.meta)
  return v >= 95 ? 'bad' : v >= 85 ? 'warn' : ''
}

// ---------- containers ----------
export interface Box {
  id: string
  name: string
  image: string
  state: string
  status: string
  ports: string
  project: string
}
export interface BoxUse {
  cpu: number
  mem: string
}
const lines = (t: string) =>
    t
      .split('\n')
      .map(l => json<any>(l.trim(), null))
      .filter(x => x && typeof x === 'object'),
  name = (n: string) => {
    if (!/^\w[\w.-]*$/.test(n)) throw new Error(tr`Valore non valido`)
    return n
  }
export const BOXES = script(`$T $D ps -a --format '{{json .}}'`, DOCKER)
export const boxes = (o: Out): Box[] =>
  lines(o.out)
    .map(b => {
      const l = b.Labels,
        project =
          typeof l === 'string'
            ? /(?:^|,)com\.docker\.compose\.project=([^,]*)/.exec(l)?.[1]
            : l?.['com.docker.compose.project'],
        ports = Array.isArray(b.Ports)
          ? b.Ports.map((p: any) => `${p.host_port}->${p.container_port}/${p.protocol}`).join(', ')
          : b.Ports
      return {
        id: String(b.ID ?? b.Id ?? ''),
        name: String(Array.isArray(b.Names) ? b.Names[0] : (b.Names ?? '')).split(',')[0],
        image: String(b.Image ?? '').replace(/@sha256:.*/, ''),
        state: String(b.State ?? '').toLowerCase(),
        status: String(b.Status ?? ''),
        ports: open(String(ports ?? '')),
        project: project ?? '',
      }
    })
    .filter(b => /^\w[\w.-]*$/.test(b.name))
    .sort((a, b) => a.project.localeCompare(b.project) || a.name.localeCompare(b.name))
/** Only the ports reachable from outside, once each: "0.0.0.0:80->80/tcp, [::]:80->80/tcp" → "80". */
const open = (p: string) => [...new Set([...p.matchAll(/(?:^|[\s:])(\d+(?:-\d+)?)->/g)].map(m => m[1]))].join(', ')
export const boxL = (b: Box): Level =>
  /unhealthy|dead/i.test(b.status + b.state) || b.state === 'restarting'
    ? 'bad'
    : b.state === 'exited' && !/\((0|143|137)\)/.test(b.status)
      ? 'warn'
      : ''
export const BOXUSE = script(`$T $D stats --no-stream --format '{{json .}}'`, DOCKER)
export const boxUse = (o: Out) =>
  new Map<string, BoxUse>(
    lines(o.out).map(s => [
      String(s.Name ?? s.name ?? ''),
      {
        cpu: parseFloat(s.CPUPerc ?? s.cpu_percent ?? '0') || 0,
        mem: String(s.MemUsage ?? s.mem_usage ?? '')
          .split('/')[0]
          .trim(),
      },
    ]),
  )
export type BoxDo = 'start' | 'stop' | 'restart'
export function boxDo(b: Box, what: BoxDo): Act {
  const n = name(b.name),
    cmd = `docker ${what} ${n}`,
    base = { cmd, script: script(cmd, DOCKER), log: `Container: ${what} ${n}`, secs: 120 }
  return what === 'start'
    ? base
    : what === 'stop'
      ? { ...base, title: tr`Fermare ${n}?`, text: tr`Il servizio si ferma finché non lo riavvii.`, ok: tr`Ferma` }
      : { ...base, title: tr`Riavviare ${n}?`, text: tr`Il servizio si ferma per qualche secondo.`, ok: tr`Riavvia` }
}
export const boxLogs = (b: Box, rows = 400) =>
  script(`$T $D logs --tail ${rows} --timestamps ${name(b.name)} 2>&1`, DOCKER)
/** A terminal inside the container: bash if there is one, otherwise sh. */
export const enterBox = (b: Box) =>
  `${ROOT}D=docker; command -v docker >/dev/null 2>&1 || D=podman; $D ps >/dev/null 2>&1 || D="$R $D"; exec $D exec -it ${name(b.name)} sh -c 'command -v bash >/dev/null 2>&1 && exec bash; exec sh'`

// ---------- disks ----------
export interface Note {
  level: Level
  text: string
}
export interface Disk {
  dev: string
  model: string
  kind: string
  size: number
  temp: number | null
  hours: number | null
  /** Life already used up, in percent (SSD only). */ wear: number | null
  ok: boolean | null
  asleep: boolean
  notes: Note[]
}
export interface Raid {
  name: string
  level: string
  state: string
  bad: boolean
  busy: string
}
export interface Pool {
  name: string
  size: number
  used: number
  health: string
  notes: Note[]
  scan: string
}
export interface Health {
  disks: Disk[]
  raids: Raid[]
  pools: Pool[]
  thin: Thin[]
  noSmart: boolean
  noRoot: boolean
}
/** `-n standby`: a disk at rest isn't woken up to read it. */
export const DISKS = script(`N=; if [ -n "$R" ] && ! $R true 2>/dev/null; then N=1; echo @@noroot; fi
if ! command -v smartctl >/dev/null 2>&1; then echo @@nosmart; elif [ -z "$N" ]; then
$R smartctl --scan 2>/dev/null | while read -r d f t _; do echo "@@smart $d"; if [ "$f" = -d ] && [ "$t" != scsi ]; then $T $R smartctl -n standby -j -i -H -A -d "$t" "$d"; else $T $R smartctl -n standby -j -i -H -A "$d"; fi 2>/dev/null < /dev/null; echo; done; fi
echo @@md; cat /proc/mdstat 2>/dev/null
if command -v zpool >/dev/null 2>&1; then echo @@zpool; $T zpool list -Hp -o name,size,alloc,health 2>/dev/null; echo @@zstatus; $T zpool status 2>/dev/null; fi; ${THIN}; return 0`)
export function disks(o: Out): Health {
  const p = parts(o.out),
    text = (k: string) => p.find(x => x.name === k)?.text ?? '',
    seen = new Set<string>(),
    list: Disk[] = []
  // The same disk can appear twice, under two names: the serial number counts.
  for (const x of p)
    if (x.name === 'smart') {
      const j = json<any>(x.text, {}),
        dev = x.arg.trim(),
        d = disk(dev, j),
        k = j.serial_number ?? dev
      if (d && !seen.has(k)) {
        seen.add(k)
        list.push(d)
      }
    }
  return {
    disks: list,
    raids: raids(text('md')),
    pools: pools(text('zpool'), text('zstatus')),
    thin: thin(text('thin')),
    noSmart: p.some(x => x.name === 'nosmart'),
    noRoot: p.some(x => x.name === 'noroot'),
  }
}
function disk(dev: string, j: any): Disk | null {
  const asleep = /standby|sleep/i.test((j.smartctl?.messages ?? []).map((m: any) => m.string).join()),
    nv = j.nvme_smart_health_information_log,
    at = (j.ata_smart_attributes?.table ?? []) as any[],
    raw = (...id: number[]) =>
      at.filter(a => id.includes(a.id)).reduce((n, a) => Math.max(n, Number(a.raw?.value) || 0), 0),
    notes: Note[] = []
  // A virtual disk or an empty reader: there is nothing to say.
  if (!asleep && !j.smart_status && !nv && !at.length) return null
  const ok = j.smart_status?.passed ?? null,
    bad = (n: number, text: string, level: Level = 'bad') => {
      if (n) notes.push({ level, text })
    }
  if (ok === false)
    notes.push({ level: 'bad', text: tr`Il disco si dichiara in guasto: copia subito i dati e cambialo` })
  // The raw value of these counters sometimes holds several numbers together: above a million it isn't a count of
  // sectors.
  const count = (n: number) => (n < 1e6 ? n : 0),
    pend = count(raw(197)),
    lost = count(raw(198)),
    moved = count(raw(5)),
    wires = count(raw(199))
  bad(pend, tr`${pend} settori in attesa: non si leggono bene`)
  bad(lost, tr`${lost} settori illeggibili`)
  bad(moved, tr`${moved} settori già sostituiti: tienilo d'occhio`, 'warn')
  bad(wires, tr`${wires} errori di trasmissione: di solito è il cavo`, '')
  if (nv) {
    bad(nv.critical_warning, tr`Il disco segnala un problema (codice ${nv.critical_warning})`)
    bad(nv.media_errors, tr`${nv.media_errors} errori di lettura o scrittura`)
    if (nv.available_spare < nv.available_spare_threshold)
      notes.push({ level: 'bad', text: tr`Riserva quasi finita: ${nv.available_spare}%` })
  }
  const left = at.find(a =>
      /^(SSD_Life_Left|Media_Wearout_Indicator|Wear_Leveling_Count|Percent_Lifetime_Remain|Remaining_Lifetime_Perc)/.test(
        a.name,
      ),
    )?.value,
    wear =
      j.endurance_used?.current_percent ?? nv?.percentage_used ?? (left === undefined ? null : Math.max(0, 100 - left))
  if (wear !== null && wear >= 90)
    notes.push({ level: wear >= 100 ? 'bad' : 'warn', text: tr`Vita quasi finita: pensa a cambiarlo` })
  return {
    dev,
    model: String(j.model_name ?? j.scsi_model_name ?? j.device?.name ?? ''),
    kind: nv || j.device?.protocol === 'NVMe' ? 'NVMe' : j.rotation_rate ? 'HDD' : j.rotation_rate === 0 ? 'SSD' : '',
    size: Number(j.user_capacity?.bytes) || 0,
    temp: j.temperature?.current || null,
    hours: j.power_on_time?.hours ?? null,
    wear,
    ok,
    asleep,
    notes,
  }
}
function raids(t: string): Raid[] {
  const l: Raid[] = []
  for (const r of t.split('\n')) {
    const m = /^(md\S*) : (\S+)(?: \(\S+\))?(?: (raid\d+|linear|multipath))? /.exec(r)
    if (m) {
      l.push({ name: m[1], level: m[3] ?? '', state: m[2], bad: m[2] !== 'active' || /\(F\)/.test(r), busy: '' })
      continue
    }
    const d = l.at(-1)
    if (!d) continue
    const n = /\[(\d+)\/(\d+)\] \[[U_]+\]/.exec(r)
    if (n && Number(n[2]) < Number(n[1])) d.bad = true
    const b = /(recovery|resync|reshape|check) *= *([\d.]+%)(?:.*finish=([\d.]+)min)?/.exec(r)
    if (b) d.busy = `${b[1]} ${b[2]}` + (b[3] ? ` · ${Math.ceil(Number(b[3]))} min` : '')
  }
  return l
}
function pools(list: string, status: string): Pool[] {
  const by = new Map(
    status
      .split(/^\s*pool: /m)
      .slice(1)
      .map(b => {
        const [name, ...r] = b.split('\n'),
          t = r.join('\n'),
          f = (k: string) =>
            new RegExp(`^\\s*${k}: ([\\s\\S]*?)(?=^\\s*[a-z]+:|^\\s*$|(?![\\s\\S]))`, 'm')
              .exec(t)?.[1]
              .replace(/\s+/g, ' ')
              .trim() ?? ''
        return [name.trim(), { status: f('status'), scan: f('scan'), errors: f('errors') }]
      }),
  )
  return list
    .split('\n')
    .map(l => l.split('\t'))
    .filter(f => f.length === 4)
    .map(([name, size, used, health]) => {
      const s = by.get(name),
        notes: Note[] = []
      if (health !== 'ONLINE') notes.push({ level: 'bad', text: tr`Stato: ${health}` })
      if (s?.errors && !/^No known data errors/.test(s.errors))
        notes.push({ level: 'bad', text: s.errors.slice(0, 200) })
      else if (s?.status) notes.push({ level: health === 'ONLINE' ? '' : 'bad', text: s.status.slice(0, 200) })
      return { name, size: Number(size) || 0, used: Number(used) || 0, health, notes, scan: s?.scan ?? '' }
    })
}
export const worst = (h: Health): Level => {
  const l: Level[] = [
    ...h.disks.flatMap(d => d.notes.map(n => n.level)),
    ...h.raids.map(r => (r.bad ? ('bad' as const) : '')),
    ...h.pools.flatMap(p => p.notes.map(n => n.level)),
    ...h.thin.map(thinL),
  ]
  return l.includes('bad') ? 'bad' : l.includes('warn') ? 'warn' : ''
}

// ---------- turning on from the network ----------
/** "AA-BB-CC-DD-EE-FF" or "aabbccddeeff" → "aa:bb:cc:dd:ee:ff"; empty if it isn't an address. */
export function mac(t: string) {
  const h = t
    .trim()
    .toLowerCase()
    .replace(/[:.\-\s]/g, '')
  return /^[0-9a-f]{12}$/.test(h) && !/^(0{12}|f{12})$/.test(h) ? h.match(/../g)!.join(':') : ''
}
/** Sends the signal from a server in the same network as the machine that is off, with whatever it finds there. */
export const wakeFrom = (m: string) =>
  script(`m=${word(m)}
if command -v wakeonlan >/dev/null 2>&1; then wakeonlan "$m"; elif command -v python3 >/dev/null 2>&1; then python3 -c 'import socket,sys
b=bytes.fromhex("ff"*6+sys.argv[1].replace(":","")*16); s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.setsockopt(socket.SOL_SOCKET,socket.SO_BROADCAST,1); s.sendto(b,("255.255.255.255",9))' "$m"
elif command -v perl >/dev/null 2>&1; then perl -MSocket -e '$h=$ARGV[0]; $h=~s/://g; socket(S,PF_INET,SOCK_DGRAM,17) or die $!; setsockopt(S,SOL_SOCKET,SO_BROADCAST,1); send(S,(chr(255)x6).(pack("H*",$h)x16),0,sockaddr_in(9,INADDR_BROADCAST)) or die $!' "$m"
elif command -v etherwake >/dev/null 2>&1; then $R etherwake "$m"; else echo 'serve wakeonlan, python3 o perl' >&2; return 127; fi`)

/** The same templates for the engine in Rust: `cmd` (or the MAC address) goes in place of "@@QUI@@". */
export const models = () => ({ task: task('@@QUI@@'), docker: script('@@QUI@@', DOCKER), wake: wakeFrom('@@QUI@@') })
