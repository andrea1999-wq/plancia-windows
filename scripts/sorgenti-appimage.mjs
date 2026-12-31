// The AppImage carries Debian's libraries (GTK, WebKitGTK and others), almost all LGPL: whoever distributes it must
// offer the sources too.
// This script collects them, in the same versions, in uscita/sorgenti-appimage-<version>.tar, to be put next to the
// AppImage.
// Usage, on the same PC and right after "npm run rust:pacchetti": npm run sorgenti. The libraries change only when
// Debian is updated: what is already downloaded stays in build/sorgenti.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
const v = /^version = "(.+)"/m.exec(readFileSync('src-tauri/Cargo.toml', 'utf8'))[1],
  app = 'src-tauri/target/release/bundle/appimage/Plancia.AppDir',
  G = 'build/sorgenti',
  S = 'https://snapshot.debian.org',
  dpkg = (...a) =>
    execFileSync('dpkg-query', a, { encoding: 'utf8', maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'ignore'] })
if (!existsSync(app)) throw new Error(`Manca ${app}: prima "npm run rust:pacchetti -- appimage"`)
// From each library to the Debian package it comes from. Our own don't count.
const names = new Set(
    readdirSync(app + '/usr/lib', { recursive: true })
      .map(f => f.split('/').pop())
      .filter(f => /\.so(\.|$)/.test(f) && f !== 'libgsttauriasset.so'),
  ),
  packages = new Set(),
  unknown = []
for (const n of names) {
  let r = ''
  try {
    r = dpkg('-S', '*/' + n)
  } catch {}
  const l = r
    .split('\n')
    .filter(x => x.endsWith('/' + n))
    .map(x => x.slice(0, x.lastIndexOf(': ')))
  if (l.length)
    l.join(', ')
      .split(', ')
      .forEach(p => packages.add(p))
  else unknown.push(n)
}
if (unknown.length) throw new Error('Non viene da un pacchetto Debian: ' + unknown.join(', '))
const sources = new Map()
for (const p of packages) {
  const s = dpkg('-W', '-f', '${source:Package} ${source:Version}', p).trim()
  sources.set(s, [...(sources.get(s) ?? []), p.replace(/:.*/, '')])
}
async function fetchOne(url) {
  for (let i = 0; ; i++) {
    const r = await fetch(url).catch(e => ({ status: e.message }))
    if (r.ok) return Buffer.from(await r.arrayBuffer())
    if (i === 5) throw new Error(`Scaricamento non riuscito (${r.status}): ${url}`)
    await new Promise(f => setTimeout(f, 5000 * (i + 1)))
  }
}
mkdirSync(G, { recursive: true })
mkdirSync('uscita', { recursive: true })
const file = new Set(['ELENCO.txt']),
  index = [`Librerie di Debian dentro Plancia-${v}.AppImage e i loro sorgenti, da ${S}`, '']
for (const [s, p] of [...sources].sort()) {
  const [name, ver] = s.split(' '),
    { fileinfo } = JSON.parse(await fetchOne(`${S}/mr/package/${name}/${encodeURIComponent(ver)}/srcfiles?fileinfo=1`))
  index.push(`${name} ${ver}: ${p.sort().join(', ')}`)
  for (const [sha, [i]] of Object.entries(fileinfo)) {
    if (!/^[\w.+~-]+$/.test(i.name)) throw new Error('Nome strano: ' + i.name)
    const f = `${G}/${i.name}`,
      right = b => createHash('sha1').update(b).digest('hex') === sha
    file.add(i.name)
    if (existsSync(f) && right(readFileSync(f))) continue
    const b = await fetchOne(`${S}/file/${sha}`)
    if (!right(b)) throw new Error('Impronta errata: ' + i.name)
    writeFileSync(f, b)
    console.log('ok', i.name)
  }
}
writeFileSync(G + '/ELENCO.txt', index.join('\n') + '\n')
const out = `uscita/sorgenti-appimage-${v}.tar`
rmSync(out, { force: true })
execFileSync('tar', ['cf', out, '-C', G, ...[...file].sort()])
console.log(out, (statSync(out).size / 1e6).toFixed(1) + ' MB,', sources.size, 'sorgenti')
