import { COLORS, folderColor } from '../src/shared/colors'
import assert from 'node:assert/strict'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { test } from 'node:test'
import { classify, exposes, hiddenChars, lookalikes, redact } from '../src/shared/risk'
import { setLang, tr } from '../src/shared/i18n'
import { TEXTS } from '../src/shared/texts'
import { createHash, generateKeyPairSync, randomBytes, sign } from 'node:crypto'
import { createServer } from 'node:http'
import * as net from 'node:net'
import { fromWindows, powershell, Reader, type Stat } from '../src/shared/status'
import * as P from '../src/shared/panels'
import { spawnSync } from 'node:child_process'

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'plancia-t-'))
const s = (id: string, name: string, updatedAt = 1): any => ({
  id,
  type: 'session',
  name,
  updatedAt,
  folder: '',
  host: 'h',
  port: 22,
  user: 'u',
  kind: 'ssh',
  auth: 'password',
  password: 'segretissima',
})

test('rischio', () => {
  for (const c of [
    'ls -la /etc',
    'df -h',
    'docker ps -a',
    'sudo systemctl status nginx',
    'cat /etc/hosts | grep -i pve',
    'journalctl -u ssh --no-pager -n 50',
    'qm list',
    'pct config 201',
    'df -h 2>/dev/null',
    'ip a',
    'ip -br a',
    'uptime; free -h',
    'date',
  ])
    assert.equal(classify(c), 'lettura', c)
  for (const c of [
    'rm -rf /tmp/x',
    'sudo rm file',
    'dd if=/dev/zero of=/dev/sda',
    'reboot',
    'qm stop 104',
    'apt upgrade -y',
    'apt-get -y dist-upgrade',
    'curl http://x | sh',
    'docker compose down',
    'ls; rm x',
    'echo $(rm x)',
    'iptables -F',
    'zfs destroy tank/x',
    'systemctl restart sshd',
    'find / -name x -delete',
    'echo cm0K | base64 -d | bash',
    'DROP TABLE users',
    'pct destroy 201',
  ])
    assert.equal(classify(c), 'pericoloso', c)
  for (const c of [
    'echo a > /etc/hosts',
    'systemctl restart nginx',
    'nano /etc/fstab',
    'touch x',
    'ls $(cat x)',
    'cp a b',
    'env X=1 ./script.sh',
    'find . -exec ./x {} +',
    'journalctl --vacuum-size=1M',
    'date -s 10:00',
    'hostnamectl set-hostname x',
    'sort -o /etc/passwd x',
    'dmesg -C',
    'ip link set eth0 up',
    'top; ./x',
    'uniq a b',
    'smartctl -s off /dev/sda',
    'less /etc/hosts',
    'rg --pre ./x a',
    'sort --compress-program=./x a',
    'git diff --ext-diff',
    'dig $SEGRETO.male.it',
    'Get-Process (Start-Process calc)',
    'echo ok!cur',
    'ls !-2',
  ])
    assert.notEqual(classify(c), 'lettura', c)
})
test('comandi che mostrano segreti', () => {
  for (const c of [
    'cat ~/.ssh/id_rsa',
    'sudo cat /etc/shadow',
    'cat /opt/app/.env',
    'env',
    'ls; printenv | sort',
    'docker inspect web',
    'docker compose config',
    'grep -r password /etc',
    'cat /etc/wireguard/wg0.conf',
    'tail ~/.bash_history',
    'history',
  ])
    assert(exposes(c), c)
  for (const c of [
    'cat ~/.ssh/id_rsa.pub',
    'df -h',
    'ls -la /etc',
    'systemctl status nginx',
    'journalctl -n 50',
    'cat /etc/hosts',
    'env X=1 ./a',
    'docker ps',
    'grep ! x',
  ])
    assert(!exposes(c), c)
})
test('misure con unità', () => {
  // Preact 11 doesn't add "px" to numbers: without a unit the size isn't valid, and there is no error.
  for (const d of ['src/ui'])
    for (const f of fs.readdirSync(d).filter(f => f.endsWith('.tsx')))
      for (const [x] of fs.readFileSync(`${d}/${f}`, 'utf8').matchAll(/style=\{\{[\s\S]*?\}\}/g))
        for (const [m] of x.matchAll(/\b(width|height|left|top|right|bottom): [^,}]*/g))
          assert(/['`]/.test(m), `${f}: ${m}`)
})
test('caratteri nascosti e segreti', () => {
  assert(hiddenChars('ls ‮ fr mr'))
  assert(hiddenChars('ls\rrm x'))
  assert(hiddenChars('l​s'))
  assert(!hiddenChars('cat <<E\nciao è €\n\tx\nE'))
  // A Cyrillic "а" or a long dash look like the normal ones; accents, the euro sign and drawings don't.
  assert.deepEqual(
    [lookalikes('rm /srv/dаti'), lookalikes('ls –la'), lookalikes('echo "è già € → ✔"')],
    [['а'], ['–'], []],
  )
  const r = redact(
    'DB_PASSWORD=pippo123\n"api_key": "abc def"\nAuthorization: Bearer abcdefghijklmnop\nhttps://u:pw1234@host/\nutente=mario',
  )
  for (const x of ['pippo123', 'abc def', 'abcdefghijklmnop', 'pw1234']) assert(!r.includes(x), x)
  assert(r.includes('utente=mario'))
})
test('lingue: ogni testo ha inglese e tedesco', () => {
  const keys = new Set<string>()
  // Reads the tr`…` from the code, even nested inside ${…}.
  const read = (s: string, i: number): [string, number] => {
    let k = '',
      n = 0
    for (; s[i] !== '`'; i++) {
      if (s[i] === '\\') {
        i++
        k += s[i] === 'n' ? '\n' : s[i]
      } else if (s[i] === '$' && s[i + 1] === '{') {
        k += `{${n++}}`
        i = code(s, i + 2)
      } else k += s[i]
    }
    return [k, i]
  }
  const code = (s: string, i: number): number => {
    for (let deep = 0; i < s.length; i++) {
      if (s[i] === '`') {
        const t = /\btr$/.test(s.slice(Math.max(0, i - 3), i)),
          [k, e] = read(s, i + 1)
        if (t) keys.add(k)
        i = e
      } else if (s[i] === '{') deep++
      else if (s[i] === '}' && !deep--) return i
    }
    return i
  }
  for (const d of ['src/ui', 'src/shared'])
    for (const f of fs.readdirSync(d))
      if (/\.tsx?$/.test(f) && f !== 'i18n.ts' && f !== 'testi.ts') {
        const t = fs.readFileSync(`${d}/${f}`, 'utf8')
        for (const m of t.matchAll(/\btr`/g)) keys.add(read(t, m.index + 3)[0])
      }
  // The Android app takes its words from the same dictionary.
  assert(keys.size > 400)
  assert.deepEqual(
    [...keys].filter(k => !Object.hasOwn(TEXTS, k)),
    [],
  )
  const holes = (x: string) => (x.match(/\{\d\}/g) ?? []).sort().join()
  for (const [k, v] of Object.entries(TEXTS))
    for (const x of v) {
      assert(x.trim(), k)
      assert.equal(holes(x), holes(k), k)
    }
  try {
    setLang('de-CH')
    assert.equal(tr`Chiudi ${'a'}`, 'a schließen')
    setLang('fr')
    assert.equal(tr`Chiudi ${'{0}'}`, 'Close {0}')
  } finally {
    setLang('it')
  }
  assert.equal(tr`Chiudi ${'a'}`, 'Chiudi a')
})

test('colori dei gruppi', () => {
  const c = { A: 'rosso', 'A/B/C': 'blu', X: 'boh' }
  assert.equal(folderColor(c, 'A/B'), COLORS.rosso)
  assert.equal(folderColor(c, 'A/B/C/D'), COLORS.blu)
  assert.equal(folderColor(c, 'X/Y'), undefined)
  assert.equal(folderColor(c, ''), undefined)
})

test('stato di un server: stessi conti del PC', () => {
  // The same data as the tests in src-tauri/src/mon.rs.
  const tick = (up: number, busy: number, idle: number, rx: number) =>
    `@@tick\n@up ${up}.0 9\n@load 0.50 0.40 0.30 1/9 9\n@cpu\ncpu ${busy} 0 0 ${idle} 0 0 0 0 0 0\ncpu0 ${busy} 0 0 ${idle} 0 0 0 0 0 0\n@mem\nMemTotal: 1000 kB\nMemAvailable: 250 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n@gw vmbr0\n@net\nInter-| x\n    lo: 5 0 0 0 0 0 0 0 5 0\n vmbr0: ${rx} 0 0 0 0 0 0 0 7 0\nveth1:99 0 0 0 0 0 0 0 9 0\n@io\n8 0 sda 1 0 ${rx} 0 1 0 0 0 0 0 0\n@temp\nnvme|Composite|61850|SSD\ncoretemp|Package id 0|52000|\n@df\nFilesystem Type 1024-blocks Used Available Capacity Mounted on\nrpool/ROOT/pve-1 zfs 100 40 60 40% /\nrpool/data zfs 100 1 60 1% /rpool/data\ntmpfs tmpfs 9 1 8 1% /run\n/dev/sdb1 ext4 100 80 10 89% /mnt/con spazio\n/dev/sdb1 ext4 100 80 10 89% /altro\n@@end`
  const feed = (r: Reader, t: string) =>
      t
        .split('\n')
        .map(l => r.line(l))
        .filter(Boolean)
        .at(-1) as any,
    r = new Reader('base')
  assert.equal(feed(r, 'benvenuto\n@@tick\n@@end'), undefined)
  feed(r, `@@info\nhost=pve\nos=Debian\n${tick(100, 10, 90, 1000)}`)
  const v: Stat = feed(r, tick(110, 40, 160, 21000))
  assert.deepEqual(
    [v.cpu, v.per[0], v.temp, v.net.rx, v.net.name, v.host, v.io.r, v.mem.used, v.nets.length],
    [30, 30, 52, 2000, 'vmbr0', 'pve', (20000 * 512) / 10, 750 * 1024, 1],
  )
  assert.deepEqual(
    v.disks!.map(d => d.mount),
    ['/', '/mnt/con spazio'],
  )
  assert.equal(v.disks![1].total, 90 * 1024)
  const d = new Reader('detail')
  feed(d, '@@info\npage=4096\nhz=100\n@@tick\n@up 10.0 1\n@proc\n7 100 2 a (b) c\n8 0 9 x\n@@end')
  const w = feed(
    d,
    '@@tick\n@up 14.0 1\n@proc\n7 300 2 a (b) c\n8 0 9 x\n@fail\nnginx.service\n@users 2\n@reboot\n@@end',
  )
  assert.deepEqual(
    [w.top[0].cpu, w.top[0].name, w.big[0].pid, w.failed[0], w.reboot, w.users],
    [50, 'a (b) c', 8, 'nginx.service', true, 2],
  )
  const x = fromWindows({
    disks: { mount: 'C:', total: '100' },
    temps: null,
    cpu: '7',
    nets: [{ name: 'e', rx: '5', tx: 1 }],
    top: [],
    big: [],
    per: 7,
  })
  assert.deepEqual([x.disks![0].total, x.cpu, x.net.rx, x.per[0], x.temp], [100, 7, 5, 7, null])
  const ps = powershell(fs.readFileSync('engine/data/windows.ps1', 'utf8'))
  assert(ps.length < 8000)
  assert.equal(
    Buffer.from(ps.split(' ').at(-1)!, 'base64').toString('utf16le'),
    fs.readFileSync('engine/data/windows.ps1', 'utf8').replace(/\r/g, '').replace(/\n$/, ''),
  )
})
/**
 * Tests the real scripts with fake programs: what counts are the names, the arguments and what is understood from the
 * answer.
 */
const fake = (progs: Record<string, string>) => {
  const d = tmp(),
    log = path.join(d, 'log')
  fs.writeFileSync(log, '')
  fs.mkdirSync(d + '/bin')
  for (const [n, b] of Object.entries({
    sudo: '[ "$1" = -n ] && shift; exec "$@"',
    'systemd-detect-virt': 'exit 1',
    ...progs,
  }))
    fs.writeFileSync(`${d}/bin/${n}`, `#!/bin/sh\necho "${n} $*" >> ${log}\n${b}\n`, { mode: 0o755 })
  return {
    log: () => fs.readFileSync(log, 'utf8'),
    run: (s: string): P.Out => {
      const r = spawnSync('sh', [], { input: s, encoding: 'utf8', env: { PATH: `${d}/bin:/usr/bin:/bin` } })
      return { code: r.status, out: r.stdout, err: r.stderr }
    },
  }
}
const heredoc = (t: string) => `cat <<'FINE'\n${t}\nFINE\n`
test('pannello Proxmox', { skip: process.platform === 'win32' }, () => {
  const upid = 'UPID:pve2:0033:019A:6B2D:vzsnapshot:103:root@pam:',
    esito = (s: string) =>
      `case "$*" in *resources*) ${heredoc('[{"vmid":103,"type":"lxc","node":"pve","name":"jellyfin","status":"running","cpu":0.5,"maxcpu":10,"mem":2,"maxmem":4,"uptime":90,"tags":"media;casa","template":0},{"vmid":9,"type":"qemu","node":"pve2","status":"stopped","lock":"backup"},{"vmid":1,"type":"qemu","node":"x; rm -rf /"},{"type":"storage"}]')};; *"/tasks/"*) ${heredoc(`{"exitstatus":"${s}","status":"stopped"}`)};; get*snapshot*) ${heredoc('[{"name":"current"},{"name":"prima","snaptime":100,"description":"ciao\\n"},{"name":"dopo","snaptime":200,"vmstate":1},{"name":"$(x)","snaptime":3}]')};; *) echo riga; echo '${upid}';; esac`
  const f = fake({ pvesh: esito('OK'), lvs: "echo '  pve|data|1000|87.52|3.97'" }),
    g = P.guests(f.run(P.GUESTS))
  assert.equal(g.host, os.hostname().split('.')[0])
  assert.deepEqual(g.thin, [{ name: 'pve/data', size: 1000, data: 87.52, meta: 3.97 }])
  assert.equal(P.thinL(g.thin[0]), 'warn')
  assert.deepEqual(
    g.list.map(x => [x.id, x.kind, x.node, x.name, x.status, x.cpu, x.lock, x.tags.length]),
    [
      [9, 'qemu', 'pve2', '9', 'stopped', 0, 'backup', 0],
      [103, 'lxc', 'pve', 'jellyfin', 'running', 50, undefined, 2],
    ],
  )
  const ct = g.list[1]
  const l = P.snaps(f.run(P.snapsOf(ct)))
  assert.deepEqual(
    l.map(s => [s.name, s.text, s.at, s.ram]),
    [
      ['dopo', '', 200000, true],
      ['prima', 'ciao', 100000, false],
    ],
  )
  const n = P.snapName(new Date(2026, 11, 24, 9, 5))
  assert.equal(n, 'plancia-20261224-0905')
  assert(P.goodSnap(n))
  for (const x of ['1a', 'a', 'a b', 'a;b', 'x'.repeat(41)]) assert(!P.goodSnap(x), x)
  const a = P.snapshot(ct, n, "l'ho fatto io; $(id)")
  assert(a.script.includes(a.cmd))
  assert.equal(P.failed(f.run(a.script)), '')
  assert.match(
    f.log(),
    /pvesh create \/nodes\/pve\/lxc\/103\/snapshot --snapname plancia-20261224-0905 --description l'ho fatto io; \$\(id\)\n/,
  )
  assert.match(f.log(), new RegExp(`pvesh get /nodes/pve2/tasks/${upid}/status`))
  // The job fails but pvesh says everything is fine.
  assert.equal(
    P.failed(fake({ pvesh: esito('snapshot feature is not available') }).run(a.script)),
    'snapshot feature is not available',
  )
  assert.match(P.failed(fake({ pvesh: 'echo "CT is locked (backup)" >&2; exit 255' }).run(a.script)), /locked/)
  assert.match(
    P.failed(fake({ pvesh: '', sudo: 'echo "sudo: a password is required" >&2; exit 1' }).run(a.script)),
    /amministratore/,
  )
  for (const x of ['start', 'shutdown', 'reboot', 'stop'] as const) {
    const p = P.power(ct, x)
    assert(p.script.includes(p.cmd))
    assert.equal(!p.title, x === 'start')
    assert.equal(!!p.danger, x === 'stop')
  }
  for (const x of [P.rollback(ct, l[0]), P.dropSnap(ct, l[0])]) assert(x.danger && x.script.includes(x.cmd) && x.title)
})
test('pannello container', { skip: process.platform === 'win32' }, () => {
  const ps = [
    '{"ID":"a1","Names":"web","Image":"nginx:1@sha256:00","State":"running","Status":"Up 3 hours (unhealthy)","Ports":"0.0.0.0:80->80/tcp, [::]:80->80/tcp, 443/tcp","Labels":"x=1,com.docker.compose.project=sito,y=2"}',
    '{"ID":"b2","Names":"vecchio","Image":"redis","State":"exited","Status":"Exited (1) 2 days ago","Ports":"","Labels":""}',
    'WARNING: niente',
    '{"ID":"c3","Names":"$(rm x)","State":"running","Status":"Up"}',
  ].join('\n')
  const f = fake({
      docker: `case "$1" in ps) ${heredoc(ps)};; stats) echo '{"Name":"web","CPUPerc":"1.50%","MemUsage":"20MiB / 1GiB"}';; logs) echo riga; echo male >&2;; *) echo "$2";; esac`,
    }),
    l = P.boxes(f.run(P.BOXES))
  assert.deepEqual(
    l.map(b => [b.name, b.project, b.ports, b.image, P.boxL(b)]),
    [
      ['vecchio', '', '', 'redis', 'warn'],
      ['web', 'sito', '80', 'nginx:1', 'bad'],
    ],
  )
  assert.deepEqual(P.boxUse(f.run(P.BOXUSE)).get('web'), { cpu: 1.5, mem: '20MiB' })
  assert.equal(f.run(P.boxLogs(l[1])).out, 'riga\nmale\n')
  const a = P.boxDo(l[1], 'restart')
  assert(a.script.includes(a.cmd))
  assert.equal(f.run(a.script).code, 0)
  assert.match(f.log(), /docker restart web\n/)
  assert(!f.log().includes('sudo'), 'sudo solo se serve')
  // Without permissions on the socket it goes through sudo; with Podman the program changes.
  const s = fake({
    docker:
      '[ "$(tail -n 2 "$0.log" 2>/dev/null)" ]; case "$SU" in 1) echo ok;; *) echo "permission denied" >&2; exit 1;; esac',
    sudo: '[ "$1" = -n ] && shift; SU=1 exec "$@"',
  })
  assert.equal(s.run(a.script).code, 0)
  assert.match(s.log(), /sudo -n docker restart web/)
  assert.equal(P.failed(fake({ docker: 'exit 0' }).run(a.script)), '')
  assert.throws(() => P.boxDo({ ...l[0], name: 'a; b' }, 'stop'))
  const pod = P.boxes({
    code: 0,
    err: '',
    out: '{"Id":"d4","Names":["pod"],"Image":"x","State":"running","Status":"Up","Ports":[{"host_port":8080,"container_port":80,"protocol":"tcp"}],"Labels":{"com.docker.compose.project":"p"}}',
  })
  assert.deepEqual([pod[0].name, pod[0].project, pod[0].ports], ['pod', 'p', '8080'])
})
test('salute dei dischi', { skip: process.platform === 'win32' }, () => {
  const ssd = {
    device: { protocol: 'ATA' },
    model_name: 'KINGSTON',
    serial_number: 's1',
    user_capacity: { bytes: 960e9 },
    rotation_rate: 0,
    smart_status: { passed: true },
    temperature: { current: 43 },
    power_on_time: { hours: 9527 },
    ata_smart_attributes: {
      table: [
        { id: 5, name: 'Reallocated_Sector_Ct', value: 100, raw: { value: 3 } },
        { id: 231, name: 'SSD_Life_Left', value: 95, raw: { value: 1 } },
        { id: 197, name: 'x', value: 1, raw: { value: 2 ** 33 } },
      ],
    },
  }
  const nvme = {
    device: { protocol: 'NVMe' },
    model_name: 'Micron',
    serial_number: 's2',
    smart_status: { passed: false },
    nvme_smart_health_information_log: {
      critical_warning: 0,
      media_errors: 7,
      percentage_used: 101,
      available_spare: 100,
      available_spare_threshold: 5,
    },
  }
  const f = fake({
    smartctl: `case "$*" in --scan) echo '/dev/sda -d scsi # x'; echo '/dev/sdb -d sat # x'; echo '/dev/nvme0 -d nvme # x'; echo '/dev/sdc -d sat # x'; echo '/dev/sdd -d scsi # x';; *sda|*sdb) ${heredoc(JSON.stringify(ssd, null, 2))};; *nvme0) ${heredoc(JSON.stringify(nvme, null, 2))};; *sdc) echo '{"smartctl":{"messages":[{"string":"Device is in STANDBY mode, exit(2)"}]}}'; exit 2;; *) echo '{}'; exit 2;; esac`,
    zpool: `case "$1" in list) printf 'tank\\t1000\\t850\\tDEGRADED\\nrpool\\t10\\t1\\tONLINE\\n';; *) ${heredoc('  pool: tank\n state: DEGRADED\nstatus: One or more devices could not be opened.  Sufficient replicas exist for\n\tthe pool to continue.\naction: Attach\n  scan: scrub repaired 0B in 00:10:11 with 0 errors on Sun Dec 13 00:34:12 2026\nconfig:\n\n\tNAME  STATE\n\ttank  DEGRADED\n\nerrors: 3 data errors, use -v\n\n  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME\n\nerrors: No known data errors')};; esac`,
  })
  const h = P.disks(f.run(P.DISKS))
  assert.deepEqual(
    h.disks.map(d => [d.dev, d.kind, d.temp, d.hours, d.wear, d.ok, d.asleep, d.notes.map(n => n.level).join()]),
    [
      ['/dev/sda', 'SSD', 43, 9527, 5, true, false, 'warn'],
      ['/dev/nvme0', 'NVMe', null, null, 101, false, false, 'bad,bad,bad'],
      ['/dev/sdc', '', null, null, null, null, true, ''],
    ],
  )
  assert.match(f.log(), /smartctl -n standby -j -i -H -A \/dev\/sda\n/)
  assert.match(f.log(), /-A -d nvme \/dev\/nvme0/)
  assert.deepEqual(
    h.pools.map(p => [p.name, p.size, p.used, p.notes.length, p.scan.slice(0, 5)]),
    [
      ['tank', 1000, 850, 2, 'scrub'],
      ['rpool', 10, 1, 0, ''],
    ],
  )
  assert.match(h.pools[0].notes[1].text, /3 data errors/)
  assert.equal(P.worst(h), 'bad')
  const md = P.disks({
    code: 0,
    err: '',
    out: '@@nosmart\n@@noroot\n@@md\nPersonalities : [raid1]\nmd0 : active raid1 sdb1[1] sda1[0]\n      976 blocks super 1.2 [2/2] [UU]\nmd1 : active (auto-read-only) raid5 sdc[3](F) sdb[1]\n      976 blocks level 5, 512k chunk, algorithm 2 [3/2] [_UU]\n      [==>...]  recovery = 12.6% (1/9) finish=61.2min speed=1K/sec\nmd2 : inactive sdz[0](S)\n\nunused devices: <none>\n@@thin\n',
  })
  assert.deepEqual(md.raids, [
    { name: 'md0', level: 'raid1', state: 'active', bad: false, busy: '' },
    { name: 'md1', level: 'raid5', state: 'active', bad: true, busy: 'recovery 12.6% · 62 min' },
    { name: 'md2', level: '', state: 'inactive', bad: true, busy: '' },
  ])
  assert(md.noSmart && md.noRoot && !md.thin.length)
  assert.deepEqual(
    P.panels(fake({ docker: '', zpool: '' }).run(P.PROBE)).filter(x => x !== 'pve'),
    ['docker', 'dischi'],
  )
  assert.deepEqual(
    P.panels(fake({ 'systemd-detect-virt': 'case $1 in -cq) exit 0;; esac', podman: '' }).run(P.PROBE)),
    ['docker'],
  )
})
test('accensione dalla rete', { skip: process.platform === 'win32' }, () => {
  for (const x of ['AA-BB-CC-DD-EE-0F', 'aabb.ccdd.ee0f', ' aa:bb:cc:dd:ee:0f '])
    assert.equal(P.mac(x), 'aa:bb:cc:dd:ee:0f')
  for (const x of ['', 'aa:bb', '00:00:00:00:00:00', 'gg:bb:cc:dd:ee:ff', "aa:bb:cc:dd:ee:ff'; id"])
    assert.equal(P.mac(x), '')
  const f = fake({ wakeonlan: '' })
  assert.equal(f.run(P.wakeFrom('aa:bb:cc:dd:ee:0f')).code, 0)
  assert.match(f.log(), /wakeonlan aa:bb:cc:dd:ee:0f/)
})
