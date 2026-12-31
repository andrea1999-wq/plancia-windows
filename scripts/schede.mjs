// Signed update cards: version, fingerprint and notes of each package. Installed copies accept only those.
// Usage: node scripts/schede.mjs note.md uscita/PACKAGE…     Each card ends up next to its package. It needs
// firma/aggiornamenti.pem.
import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
const KINDS = [
  [/^Plancia-Installa-(\d+\.\d+\.\d+)\.exe$/, 'aggiornamento.json'],
  [/^Plancia-(\d+\.\d+\.\d+)\.AppImage$/, 'aggiornamento-appimage.json'],
  [/^plancia_(\d+\.\d+\.\d+)_amd64\.deb$/, 'aggiornamento-deb.json'],
  [/^Plancia-(\d+\.\d+\.\d+)\.apk$/, 'aggiornamento-android.json'],
]
export const sha = f => createHash('sha256').update(readFileSync(f)).digest('hex')
export function sheets(note, packages) {
  const key = createPrivateKey(readFileSync('firma/aggiornamenti.pem')),
    pub = createPublicKey(key).export({ format: 'der', type: 'spki' }).toString('base64')
  for (const f of ['src/shared/channel.json', 'android/channel.json'])
    if (existsSync(f) && JSON.parse(readFileSync(f, 'utf8')).chiave !== pub)
      throw new Error(`La chiave in firma/ non è quella scritta in ${f}`)
  return packages.map(f => {
    const file = basename(f),
      t = KINDS.find(([re]) => re.test(file))
    if (!t) throw new Error('Pacchetto sconosciuto: ' + file)
    const data = JSON.stringify({
        versione: t[0].exec(file)[1],
        file,
        byte: readFileSync(f).length,
        sha256: sha(f),
        note,
        del: new Date().toISOString().slice(0, 10),
      }),
      s = join(dirname(f), t[1])
    writeFileSync(
      s,
      JSON.stringify({
        dati: data,
        firma: sign(null, Buffer.from('plancia-aggiornamento-1\n' + data), key).toString('base64'),
      }),
    )
    return s
  })
}
if (import.meta.main ?? process.argv[1]?.endsWith('schede.mjs'))
  console.log(sheets(readFileSync(process.argv[2] ?? '', 'utf8').trim(), process.argv.slice(3)).join('\n'))
