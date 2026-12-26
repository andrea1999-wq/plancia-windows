// Pubblica su GitHub i pacchetti già creati e provati: firma le schede degli aggiornamenti e crea la release.
// Uso: npm run pubblica -- note.md        servono tutti i pacchetti della versione in uscita/: Windows, Linux (AppImage e deb) e Android
// Il repository è quello in src/shared/canale.json, e dev'essere pubblico: le copie installate lo leggono senza accesso. Serve `gh` già collegato.
// La release nasce come bozza e si apre solo quando i file, riscaricati, sono identici: chi cerca aggiornamenti non ne trova mai una a metà.
import { execFileSync } from 'node:child_process'
import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
const run = (c, ...a) => execFileSync(c, a, { encoding: 'utf8', maxBuffer: 1 << 28 }).trim(), canale = JSON.parse(readFileSync('src/shared/canale.json', 'utf8')), v = /^version = "(.+)"/m.exec(readFileSync('src-tauri/Cargo.toml', 'utf8'))[1], note = readFileSync(process.argv[2] ?? '', 'utf8').trim()
const repo = /^https:\/\/github\.com\/([\w.-]+\/[\w.-]+)$/.exec(canale.pc)?.[1]; if (!repo || canale.android !== canale.pc) throw new Error('In src/shared/canale.json "pc" e "android" devono essere la stessa pagina https://github.com/utente/progetto')
if (!/^\d+\.\d+\.\d+$/.test(v)) throw new Error('Le versioni di prova non si pubblicano da qui')
if (run('git', 'status', '--porcelain')) throw new Error('Ci sono modifiche non salvate')
if (run('gh', 'repo', 'view', repo, '--json', 'visibility', '-q', '.visibility') !== 'PUBLIC') throw new Error(repo + ' non è pubblico: le copie installate non potrebbero leggerlo')
const key = createPrivateKey(readFileSync('firma/aggiornamenti.pem')); if (canale.chiave !== createPublicKey(key).export({ format: 'der', type: 'spki' }).toString('base64')) throw new Error('La chiave in firma/ non è quella dentro Plancia')
const sha = f => createHash('sha256').update(readFileSync(f)).digest('hex'), files = ['uscita/Plancia.cer']
for (const [file, card] of [[`Plancia-Installa-${v}.exe`, 'aggiornamento.json'], [`Plancia-${v}.AppImage`, 'aggiornamento-appimage.json'], [`plancia_${v}_amd64.deb`, 'aggiornamento-deb.json'], [`Plancia-${v}.apk`, 'aggiornamento-android.json']]) {
  const f = 'uscita/' + file; if (!existsSync(f)) throw new Error(`Manca ${f}: le versioni escono tutte insieme`)
  const dati = JSON.stringify({ versione: v, file, byte: readFileSync(f).length, sha256: sha(f), note }); writeFileSync('uscita/' + card, JSON.stringify({ dati, firma: sign(null, Buffer.from('plancia-aggiornamento-1\n' + dati), key).toString('base64') })); files.push(f, 'uscita/' + card)
}
// OpenVPN è GPL: i suoi sorgenti e lo script che lo compila vanno accanto all'app che lo contiene.
const g = process.env.HOME + '/.cache/plancia-ovpn/giu', l = ['openvpn-2.7.10.tar.gz', 'lzo-2.10.tar.gz', 'lz4-1.10.0.tar.gz']; if (!l.every(f => existsSync(`${g}/${f}`))) throw new Error('Mancano i sorgenti di OpenVPN: android/vpn/openvpn.sh')
run('tar', '--owner=0', '--group=0', '-czf', 'uscita/sorgenti-openvpn.tar.gz', '-C', g, ...l, '-C', process.cwd() + '/android/vpn', 'openvpn.sh', 'ndk.py'); files.push('uscita/sorgenti-openvpn.tar.gz')
run('gh', 'release', 'create', 'v' + v, '-R', repo, '--draft', '--title', 'Plancia ' + v, '--notes', note, ...files)
const t = mkdtempSync(join(tmpdir(), 'plancia-')); try {
  run('gh', 'release', 'download', 'v' + v, '-R', repo, '-D', t); for (const f of files) if (sha(join(t, f.split('/').pop())) !== sha(f)) throw new Error(f + ' è arrivato diverso: la release resta in bozza')
} finally { rmSync(t, { recursive: true, force: true }) }
run('gh', 'release', 'edit', 'v' + v, '-R', repo, '--draft=false', '--latest'); console.log(`${canale.pc}/releases/tag/v${v}`)
