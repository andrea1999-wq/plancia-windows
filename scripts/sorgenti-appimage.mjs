// L'AppImage porta con sé le librerie di Debian (GTK, WebKitGTK e altre), quasi tutte LGPL: chi la distribuisce deve offrire anche i sorgenti.
// Questo script li raccoglie, nelle stesse versioni, in uscita/sorgenti-appimage-<versione>.tar, da mettere accanto all'AppImage.
// Uso, sullo stesso PC e subito dopo "npm run rust:pacchetti": npm run sorgenti. Le librerie cambiano solo quando si aggiorna Debian: ciò che è già scaricato resta in build/sorgenti.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
const v = /^version = "(.+)"/m.exec(readFileSync('src-tauri/Cargo.toml', 'utf8'))[1], app = 'src-tauri/target/release/bundle/appimage/Plancia.AppDir', G = 'build/sorgenti', S = 'https://snapshot.debian.org', dpkg = (...a) => execFileSync('dpkg-query', a, { encoding: 'utf8', maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'ignore'] })
if (!existsSync(app)) throw new Error(`Manca ${app}: prima "npm run rust:pacchetti -- appimage"`)
// Da ogni libreria al pacchetto Debian da cui viene. Quelle nostre non contano.
const nomi = new Set(readdirSync(app + '/usr/lib', { recursive: true }).map(f => f.split('/').pop()).filter(f => /\.so(\.|$)/.test(f) && f !== 'libgsttauriasset.so')), pacchetti = new Set(), ignote = []
for (const n of nomi) { let r = ''; try { r = dpkg('-S', '*/' + n) } catch {} const l = r.split('\n').filter(x => x.endsWith('/' + n)).map(x => x.slice(0, x.lastIndexOf(': '))); if (l.length) l.join(', ').split(', ').forEach(p => pacchetti.add(p)); else ignote.push(n) }
if (ignote.length) throw new Error('Non viene da un pacchetto Debian: ' + ignote.join(', '))
const sorgenti = new Map(); for (const p of pacchetti) { const s = dpkg('-W', '-f', '${source:Package} ${source:Version}', p).trim(); sorgenti.set(s, [...sorgenti.get(s) ?? [], p.replace(/:.*/, '')]) }
async function prendi(url) { for (let i = 0; ; i++) { const r = await fetch(url).catch(e => ({ status: e.message })); if (r.ok) return Buffer.from(await r.arrayBuffer()); if (i === 5) throw new Error(`Scaricamento non riuscito (${r.status}): ${url}`); await new Promise(f => setTimeout(f, 5000 * (i + 1))) } }
mkdirSync(G, { recursive: true }); mkdirSync('uscita', { recursive: true }); const file = new Set(['ELENCO.txt']), elenco = [`Librerie di Debian dentro Plancia-${v}.AppImage e i loro sorgenti, da ${S}`, '']
for (const [s, p] of [...sorgenti].sort()) {
  const [nome, ver] = s.split(' '), { fileinfo } = JSON.parse(await prendi(`${S}/mr/package/${nome}/${encodeURIComponent(ver)}/srcfiles?fileinfo=1`)); elenco.push(`${nome} ${ver}: ${p.sort().join(', ')}`)
  for (const [sha, [i]] of Object.entries(fileinfo)) {
    if (!/^[\w.+~-]+$/.test(i.name)) throw new Error('Nome strano: ' + i.name); const f = `${G}/${i.name}`, giusto = b => createHash('sha1').update(b).digest('hex') === sha; file.add(i.name)
    if (existsSync(f) && giusto(readFileSync(f))) continue
    const b = await prendi(`${S}/file/${sha}`); if (!giusto(b)) throw new Error('Impronta errata: ' + i.name); writeFileSync(f, b); console.log('ok', i.name)
  }
}
writeFileSync(G + '/ELENCO.txt', elenco.join('\n') + '\n'); const out = `uscita/sorgenti-appimage-${v}.tar`; rmSync(out, { force: true })
execFileSync('tar', ['cf', out, '-C', G, ...[...file].sort()]); console.log(out, (statSync(out).size / 1e6).toFixed(1) + ' MB,', sorgenti.size, 'sorgenti')
