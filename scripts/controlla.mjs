// Ultima barriera prima di pubblicare: nel pacchetto entrano solo i file previsti, mai chiavi di firma o sorgenti.
import { createRequire } from 'node:module'
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import path from 'node:path'
const asar = createRequire(import.meta.url)('@electron/asar')
const SECRET = /-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----\s+[A-Za-z0-9+/=]{40}|github_pat_\w{30}|\bgh[ps]_\w{30}/
export function controlla(dir) {
  const bad = [], res = path.join(dir, 'resources'), file = path.join(res, 'app.asar')
  if (!existsSync(file)) throw new Error('Manca ' + file)
  // I segreti veri del progetto, confrontati per contenuto: valgono anche se il file ha cambiato nome.
  const own = ['firma', 'android/firma'].filter(existsSync).flatMap(d => readdirSync(d).map(f => path.join(d, f))).filter(f => !/\.cer$/.test(f) && statSync(f).size > 15).map(f => readFileSync(f))
  const look = (n, b) => { if (own.some(k => b.includes(k.toString('latin1').trim() ? Buffer.from(k.toString('latin1').trim(), 'latin1') : k)) || b.length < 5e6 && SECRET.test(b.toString('latin1'))) bad.push(n + ' (contiene una chiave)') }
  const list = asar.listPackage(file, { isPack: false })
  for (const f of list) {
    const n = f.replace(/\\/g, '/'); if (!/^\/(dist|node_modules)(\/|$)|^\/package\.json$/.test(n) || /\.(pem|p12|pfx|jks|keystore|map)$|\/\.env/i.test(n)) { bad.push(n); continue }
    const s = asar.statFile(file, f.slice(1)); if (!s.files && !s.unpacked && !s.link) look(n, asar.extractFile(file, f.slice(1)))
  }
  for (const f of readdirSync(res)) if (!['app.asar', 'app.asar.unpacked', 'node', 'wireproxy', 'LICENZE.txt', 'package-type', 'apparmor-profile', 'elevate.exe'].includes(f)) bad.push('resources/' + f)
  for (const f of readdirSync(res, { recursive: true })) { const p = path.join(res, f); if (f !== 'app.asar' && statSync(p).isFile()) look('resources/' + f, readFileSync(p)) }
  if (bad.length) throw new Error(`Pacchetto rifiutato, file non previsti (${bad.length}): ${bad.slice(0, 12).join(', ')}`)
  console.log(`  contenuto controllato: ${list.length} voci, nessuna chiave, nessun file estraneo`)
}
if (process.argv[2]) controlla(process.argv[2])
