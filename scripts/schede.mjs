// Schede firmate degli aggiornamenti: versione, impronta e note di ogni pacchetto. Le copie installate accettano solo quelle.
// Uso: node scripts/schede.mjs note.md uscita/PACCHETTO…     Ogni scheda finisce accanto al suo pacchetto. Serve firma/aggiornamenti.pem.
import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
const TIPI = [[/^Plancia-Installa-(\d+\.\d+\.\d+)\.exe$/, 'aggiornamento.json'], [/^Plancia-(\d+\.\d+\.\d+)\.AppImage$/, 'aggiornamento-appimage.json'], [/^plancia_(\d+\.\d+\.\d+)_amd64\.deb$/, 'aggiornamento-deb.json'], [/^Plancia-(\d+\.\d+\.\d+)\.apk$/, 'aggiornamento-android.json']]
export const sha = f => createHash('sha256').update(readFileSync(f)).digest('hex')
export function schede(note, pacchetti) {
  const key = createPrivateKey(readFileSync('firma/aggiornamenti.pem')), pub = createPublicKey(key).export({ format: 'der', type: 'spki' }).toString('base64')
  for (const f of ['src/shared/channel.json', 'android/channel.json']) if (existsSync(f) && JSON.parse(readFileSync(f, 'utf8')).chiave !== pub) throw new Error(`La chiave in firma/ non è quella scritta in ${f}`)
  return pacchetti.map(f => {
    const file = basename(f), t = TIPI.find(([re]) => re.test(file)); if (!t) throw new Error('Pacchetto sconosciuto: ' + file)
    const dati = JSON.stringify({ versione: t[0].exec(file)[1], file, byte: readFileSync(f).length, sha256: sha(f), note, del: new Date().toISOString().slice(0, 10) }), s = join(dirname(f), t[1])
    writeFileSync(s, JSON.stringify({ dati, firma: sign(null, Buffer.from('plancia-aggiornamento-1\n' + dati), key).toString('base64') })); return s
  })
}
if (import.meta.main ?? process.argv[1]?.endsWith('schede.mjs')) console.log(schede(readFileSync(process.argv[2] ?? '', 'utf8').trim(), process.argv.slice(3)).join('\n'))
