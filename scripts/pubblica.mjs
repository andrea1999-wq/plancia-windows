// Pubblica i pacchetti già creati: firma le schede degli aggiornamenti e crea la release.
// Uso: npm run pubblica -- note.md [--versione 0.5.1]   mette sul GitLab di casa i pacchetti di quella versione che ci sono in uscita/
// Se la release c'è già, aggiunge solo i file mancanti (per esempio l'exe, che arriva dopo): quelli già usciti non cambiano mai.
// Prima vanno provati: appena un pacchetto è qui, le copie installate lo propongono.
// Il server è quello in casa/server.json. In quel progetto vanno solo installer, certificato e schede firmate, mai il codice.
// Il token sta in firma/gitlab-download.txt e deve valere solo per quel progetto.
import { execFileSync } from 'node:child_process'
import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { request } from 'node:https'
const casa = JSON.parse(readFileSync('casa/server.json', 'utf8')), LAB = casa.api, pem = readFileSync('casa/server.pem'), pick = process.argv.indexOf('--versione'), v = pick > 0 ? process.argv[pick + 1] : /^version = "(.+)"/m.exec(readFileSync('src-tauri/Cargo.toml', 'utf8'))[1], note = readFileSync(process.argv[2], 'utf8').trim(), run = (c, ...a) => execFileSync(c, a, { encoding: 'utf8' }).trim(), see = () => run('gh', 'repo', 'view', '--json', 'visibility', '-q', '.visibility')
if (!LAB) throw new Error('Manca il server in casa/server.json')
if (run('git', 'status', '--porcelain')) throw new Error('Ci sono modifiche non salvate')
const branch = run('git', 'branch', '--show-current'); if (run('git', 'rev-parse', 'HEAD') !== run('git', 'rev-parse', 'origin/' + branch)) throw new Error(branch + ' non è allineato con origin')
if (!/^\d+\.\d+\.\d+$/.test(v)) throw new Error('Le versioni di prova non si pubblicano da qui')
if (casa.privato && see() !== 'PRIVATE') throw new Error('Il repository del codice non è privato')
/** Se il certificato è fatto in casa vale solo quello, lo stesso dentro Plancia. */
const lab = (method, path, body, type) => new Promise((yes, no) => { const q = request(LAB + path, { method, ...pem.length ? { ca: pem } : {}, headers: { 'PRIVATE-TOKEN': readFileSync('firma/gitlab-download.txt', 'utf8').trim(), ...body ? { 'content-type': type ?? 'application/json', 'content-length': body.length } : {} } }, r => { const l = []; r.on('data', b => l.push(b)); r.on('end', () => { const b = Buffer.concat(l); r.statusCode < 300 ? yes(b) : no(Object.assign(new Error(`GitLab: ${r.statusCode} ${method} ${path} ${b.toString().slice(0, 200)}`), { code: r.statusCode })) }) }); q.on('error', no); q.end(body) })
const key = createPrivateKey(readFileSync('firma/aggiornamenti.pem')), pub = createPublicKey(key).export({ format: 'der', type: 'spki' }).toString('base64')
if (casa.chiave !== pub) throw new Error('La chiave in firma/ non è quella dentro Plancia')
const files = ['uscita/Plancia.cer']
for (const [file, card] of [[`Plancia-Installa-${v}.exe`, 'aggiornamento.json'], [`Plancia-${v}.AppImage`, 'aggiornamento-appimage.json'], [`plancia_${v}_amd64.deb`, 'aggiornamento-deb.json']]) {
  if (!existsSync('uscita/' + file)) { console.log('manca', file); continue } const b = readFileSync('uscita/' + file), dati = JSON.stringify({ versione: v, file, byte: b.length, sha256: createHash('sha256').update(b).digest('hex'), note })
  writeFileSync('uscita/' + card, JSON.stringify({ dati, firma: sign(null, Buffer.from('plancia-aggiornamento-1\n' + dati), key).toString('base64') })); files.push('uscita/' + file, 'uscita/' + card)
}
const apk = `uscita/Plancia-${v}.apk`; if (existsSync(apk)) {
  // OpenVPN è GPL: i suoi sorgenti e lo script che lo compila vanno accanto all'app che lo contiene.
  const g = process.env.HOME + '/.cache/plancia-ovpn/giu', src = 'uscita/sorgenti-openvpn.tar.gz', l = ['openvpn-2.7.10.tar.gz', 'lzo-2.10.tar.gz', 'lz4-1.10.0.tar.gz']; if (!l.every(f => existsSync(`${g}/${f}`))) throw new Error('Mancano i sorgenti di OpenVPN: android/vpn/openvpn.sh')
  run('tar', 'czf', src, '-C', g, ...l, '-C', process.cwd() + '/android/vpn', 'openvpn.sh', 'ndk.py'); files.push(apk, src)
}
if (files.length === 1) throw new Error(`In uscita/ non c'è nessun pacchetto della ${v}`)
const old = await lab('GET', '/releases/v' + v).then(b => JSON.parse(b), e => { if (e.code !== 404 && e.code !== 403) throw e; return null }), there = old?.assets.links.map(l => l.name) ?? []
const names = files.map(f => f.split('/').pop()).filter(n => !there.includes(n)), at = n => `/packages/generic/plancia/${v}/${n}`, link = name => ({ name, url: LAB + at(name), link_type: 'package' })
for (const n of names) { const b = readFileSync('uscita/' + n); await lab('PUT', at(n), b, 'application/octet-stream'); if (!(await lab('GET', at(n))).equals(b)) throw new Error(n + ' è arrivato diverso'); console.log('caricato', n) }
const send = (path, o) => lab('POST', path, Buffer.from(JSON.stringify(o)))
// Le schede firmate per ultime: chi cerca aggiornamenti in quel momento non deve trovare la scheda senza il file.
if (old) for (const n of names.sort((a, b) => a.endsWith('.json') - b.endsWith('.json'))) await send(`/releases/v${v}/assets/links`, link(n)); else await send('/releases', { tag_name: 'v' + v, ref: JSON.parse(await lab('GET', '')).default_branch, name: 'Plancia ' + v, description: note, assets: { links: names.map(link) } })
console.log(`${casa.pagina}/-/releases/v${v}`)
