// A Proxmox with containers and disks, all fake but with a state: the panels' commands really run and one can see what
// they change. The answers have the shape of the real ones (PVE 9.3, Docker 29, smartctl 7.4).
const fs = require('node:fs'),
  path = require('node:path')
exports.fakes = dir => {
  const bin = path.join(dir, 'finti'),
    db = path.join(dir, 'finti.json')
  fs.mkdirSync(path.join(bin, 'pve-locale'), { recursive: true })
  const g = (vmid, type, name, status, o) => ({
    id: `${type}/${vmid}`,
    vmid,
    type,
    node: 'pve',
    name,
    status,
    maxcpu: 4,
    cpu: status === 'running' ? 0.12 : 0,
    mem: status === 'running' ? 3.1e9 : 0,
    maxmem: 8589934592,
    disk: 0,
    maxdisk: 53687091200,
    uptime: status === 'running' ? 482000 : 0,
    template: 0,
    ...o,
  })
  fs.writeFileSync(
    db,
    JSON.stringify({
      calls: [],
      guests: [
        g(100, 'qemu', 'domotica', 'running', { cpu: 0.03 }),
        g(201, 'lxc', 'ufficio', 'running', { mem: 8.4e9 }),
        g(202, 'lxc', 'wiki', 'stopped'),
        g(9000, 'qemu', 'modello-debian', 'stopped', { template: 1 }),
      ],
      snaps: {
        201: [
          { name: 'prima-aggiornamento', description: 'Debian 13\n', snaptime: 1766000000 },
          { name: 'current', description: 'You are here!', parent: 'prima-aggiornamento' },
        ],
      },
      boxes: [
        [
          'caddy',
          'caddy:2',
          'running',
          'Up 3 days',
          '0.0.0.0:80->80/tcp, [::]:80->80/tcp, 0.0.0.0:443->443/tcp',
          'web',
        ],
        ['blog', 'ghost:6', 'exited', 'Exited (1) 2 hours ago', '', 'web'],
        ['db', 'postgres:18', 'running', 'Up 3 days (healthy)', '5432/tcp', ''],
      ],
    }),
  )
  const tool = (name, body) => fs.writeFileSync(path.join(bin, name), body, { mode: 0o755 }),
    node = (name, body) =>
      tool(
        name,
        `#!${process.execPath}\nconst fs = require('node:fs'), F = ${JSON.stringify(db)}, d = JSON.parse(fs.readFileSync(F, 'utf8')), a = process.argv.slice(2), keep = () => fs.writeFileSync(F, JSON.stringify(d)), say = x => process.stdout.write(typeof x === 'string' ? x + '\\n' : JSON.stringify(x) + '\\n'), stop = (m, c = 1) => { process.stderr.write(m + '\\n'); process.exit(c) }\nif (/^(create|delete|start|stop|restart)$/.test(a[0])) { d.calls.push(${JSON.stringify(name)} + ' ' + a.join(' ')); keep() }\n${body}`,
      )
  tool('sudo', '#!/bin/sh\n[ "$1" = -n ] && shift\nexec "$@"\n')
  tool('systemd-detect-virt', '#!/bin/sh\ncase $* in *q*) exit 1;; esac\necho none; exit 1\n')
  tool('uname', '#!/bin/sh\n[ "$1" = -n ] && { echo pve; exit; }\nexec /usr/bin/uname "$@"\n')
  tool('lvs', '#!/bin/sh\necho "  pve|data|375809638400|87.52|4.10"\n')
  // Like the real one: the job can fail even if pvesh ends well.
  node(
    'pvesh',
    `
const p = a[1], m = /^\\/nodes\\/pve\\/(qemu|lxc)\\/(\\d+)\\/(.*)$/.exec(p), g = m && d.guests.find(x => x.vmid === +m[2]), opt = k => { const i = a.indexOf(k); return i < 0 ? undefined : a[i + 1] }, done = (what, bad = '') => { d.last = bad; keep(); say('progresso…'); say('UPID:pve:0001A2B3:01234567:6766AA00:' + what + ':' + m[2] + ':root@pam:') }
if (a[0] === 'get' && p === '/cluster/resources') say(d.guests)
else if (a[0] === 'get' && /\\/tasks\\/UPID:/.test(p)) { if (!d.wait) { d.wait = 1; keep(); say({ status: 'running' }) } else { d.wait = 0; keep(); say({ status: 'stopped', exitstatus: d.last || 'OK' }) } }
else if (!g) stop('no such resource')
else if (a[0] === 'get' && m[3] === 'snapshot') say(d.snaps[g.vmid] ?? [{ name: 'current', description: 'You are here!' }])
else if (/^status\\//.test(m[3])) { const w = m[3].slice(7), on = w === 'start' || w === 'reboot'; g.status = on ? 'running' : 'stopped'; g.uptime = on ? 5 : 0; g.mem = on ? 1e9 : 0; done('vz' + w) }
else if (m[3] === 'snapshot') { const n = opt('--snapname'); if (n === 'rotto') return done('vzsnapshot', "snapshot feature is not available"); (d.snaps[g.vmid] ??= []).push({ name: n, description: opt('--description') ?? '', snaptime: Math.floor(Date.now() / 1000) }); done('vzsnapshot') }
else if (/^snapshot\\//.test(m[3])) { const n = m[3].split('/')[1]; if (a[0] === 'delete') d.snaps[g.vmid] = d.snaps[g.vmid].filter(s => s.name !== n); done('vzdelsnapshot') }
else stop('unknown')`,
  )
  node(
    'docker',
    `
const b = n => d.boxes.find(x => x[0] === n) ?? stop('Error response from daemon: No such container: ' + n)
if (a[0] === 'ps') for (const [Names, Image, State, Status, Ports, pr] of a.includes('-a') ? d.boxes : []) say({ ID: 'id' + Names, Names, Image, State, Status, Ports, Labels: pr ? 'com.docker.compose.project=' + pr + ',x=y' : '' })
else if (a[0] === 'stats') for (const x of d.boxes) { if (x[2] === 'running') say({ Name: x[0], CPUPerc: '1.25%', MemUsage: '61.5MiB / 7.6GiB' }) }
else if (a[0] === 'logs') { const n = a.at(-1); b(n); for (let i = 1; i < 60; i++) say('2026-12-24T10:00:' + String(i).padStart(2, '0') + 'Z ' + n + ' riga ' + i) }
else if (a[0] === 'exec') { b(a[2]); process.stdout.write('dentro ' + a[2] + '# '); process.stdin.on('data', x => { if (/exit/.test(x)) process.exit(0) }) }
else { const x = b(a[1]), on = a[0] !== 'stop'; x[2] = on ? 'running' : 'exited'; x[3] = on ? 'Up 1 second' : 'Exited (0) 1 second ago'; keep(); say(a[1]) }`,
  )
  const smart = {
    '/dev/sda': {
      device: { name: '/dev/sda', protocol: 'ATA' },
      model_name: 'WDC WD40EFRX',
      serial_number: 'A1',
      user_capacity: { bytes: 4000787030016 },
      rotation_rate: 5400,
      smart_status: { passed: true },
      temperature: { current: 41 },
      power_on_time: { hours: 41234 },
      ata_smart_attributes: {
        table: [
          { id: 5, name: 'Reallocated_Sector_Ct', value: 200, raw: { value: 0 } },
          { id: 197, name: 'Current_Pending_Sector', value: 200, raw: { value: 8 } },
        ],
      },
    },
    '/dev/nvme0': {
      device: { name: '/dev/nvme0', protocol: 'NVMe' },
      model_name: 'Samsung SSD 990 PRO 2TB',
      serial_number: 'B2',
      user_capacity: { bytes: 2000398934016 },
      smart_status: { passed: true },
      temperature: { current: 48 },
      power_on_time: { hours: 5210 },
      nvme_smart_health_information_log: {
        critical_warning: 0,
        percentage_used: 7,
        available_spare: 100,
        available_spare_threshold: 10,
        media_errors: 0,
      },
    },
  }
  tool(
    'smartctl',
    `#!${process.execPath}\nconst S = ${JSON.stringify(smart)}, a = process.argv.slice(2); if (a[0] === '--scan') { console.log('/dev/sda -d sat # /dev/sda [SAT], ATA device\\n/dev/nvme0 -d nvme # /dev/nvme0, NVMe device') } else console.log(JSON.stringify(S[a.at(-1)] ?? {}, null, 2))\n`,
  )
  tool(
    'zpool',
    `#!/bin/sh\ncase $1 in list) case $* in *-Hp*) printf 'dati\\t3985729650688\\t1993000000000\\tDEGRADED\\n';; *) echo dati;; esac;; status) printf '  pool: dati\\n state: DEGRADED\\nstatus: One or more devices could not be used because the label is missing.\\naction: Replace the device.\\n  scan: scrub repaired 0B in 02:11:43 with 0 errors on Sun Dec 13 02:35:44 2026\\nconfig:\\n\\n\\tNAME STATE\\n\\nerrors: No known data errors\\n';; esac\n`,
  )
  /** Plancia's script looks for Proxmox's folder: here it finds it among the fakes. */
  const local = path.join(bin, 'pve-locale'),
    here = s => s.replaceAll('/etc/pve/local', local)
  return {
    bin,
    local,
    here,
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}` },
    db: () => JSON.parse(fs.readFileSync(db, 'utf8')),
  }
}
