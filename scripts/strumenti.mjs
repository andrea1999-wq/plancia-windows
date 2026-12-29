// Scarica ciò che non sta nel repository, controllando le impronte. Uso: node scripts/strumenti.mjs [windows] [linux] [android] [prove] [jar] [firma]
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { chmodSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
const JARS = [
  ['com/github/mwiede/jsch/2.28.9/jsch-2.28.9.jar', 'c474d2eaebc8b7d9ff019d9bec37ede5d8d9a102ceae5fcec39b79cee0402c98'], ['org/bouncycastle/bcprov-jdk18on/1.87/bcprov-jdk18on-1.87.jar', '12d2d3dd82a9ec15e92ec7c7943ee64f6097c6dc12c07e984f1693b77565b9aa'],
  ['org/bouncycastle/bctls-jdk18on/1.87/bctls-jdk18on-1.87.jar', '63319e1721859d4c97b11489457aae7823a4f88d70e49ac92058ebae04183ec7'], ['org/bouncycastle/bcutil-jdk18on/1.87/bcutil-jdk18on-1.87.jar', 'af46dd381553fdc466cd0c18f8bf2144c7dbcb7337eee3e16cab15e96613ddf0'],
]
const want = process.argv.slice(2), all = !want.length
async function get(url, sum, file) {
  if (existsSync(file)) return
  // Maven limita chi scarica tanto (429): a turno si prova la copia di Google. L'impronta si controlla comunque.
  const altra = url.replace(/^https:\/\/(repo1\.maven\.org|repo\.maven\.apache\.org)\//, 'https://maven-central.storage-download.googleapis.com/')
  let r; for (let i = 0; i < 6; i++) { r = await fetch(i % 2 ? altra : url).catch(e => ({ status: e.message })); if (r.ok) break; await new Promise(f => setTimeout(f, 3000 * (i + 1))) }
  if (!r.ok) throw new Error(`Scaricamento non riuscito (${r.status}): ${url}`)
  const b = Buffer.from(await r.arrayBuffer()); if (createHash('sha256').update(b).digest('hex') !== sum) throw new Error('Impronta errata: ' + url)
  writeFileSync(file, b); console.log('ok', file)
}
// Go: sta in android/strumenti, serve alla VPN del telefono e a wireproxy.
const T = 'android/strumenti', D = resolve(T)
// Gli archivi zip li apre Python: `unzip` non c'è su tutti i sistemi.
const apri = f => execFileSync('python3', ['-I', '-m', 'zipfile', '-e', `${T}/${f}`, T]), dentro = (f, fine) => execFileSync('python3', ['-I', '-c', 'import sys,zipfile\nz=zipfile.ZipFile(sys.argv[1])\nsys.stdout.buffer.write(z.read(next(n for n in z.namelist() if n.endswith(sys.argv[2]))))', f, fine], { maxBuffer: 1 << 28 })
async function go(cwd, os, arch, out, pkg, ld = '', tags = []) {
  const win = process.platform === 'win32'; mkdirSync(T, { recursive: true })
  if (win) await get('https://go.dev/dl/go1.27.5.windows-amd64.zip', 'd32fac0b088b92c35df5c230fd5e8a71f3b68c5196c5c53dd349cbcb989e1847', T + '/go.tgz')
  else await get('https://go.dev/dl/go1.27.5.linux-amd64.tar.gz', '174b28eaedab04ef98bf14ee72d24122d14f66fcde618c76028b61d9f88fff91', T + '/go.tgz')
  if (!existsSync(T + '/go/bin')) execFileSync('tar', ['-xf', 'go.tgz'], { cwd: T })
  execFileSync(`${D}/go/bin/go${win ? '.exe' : ''}`, ['build', '-tags', tags.join(','), '-trimpath', '-ldflags', '-s -w -buildid=' + ld, '-o', resolve(out), pkg], { cwd, stdio: 'inherit', env: { ...process.env, GOPATH: resolve(T, 'gomod'), GOCACHE: resolve(T, 'gocache'), GOTOOLCHAIN: 'local', GOFLAGS: '-modcacherw', CGO_ENABLED: '0', GOOS: os, GOARCH: arch } })
}
// wireproxy: codice originale degli autori, compilato qui con Go e librerie aggiornate (wireproxy/go.mod, impronte in go.sum). I programmi già pronti degli autori restano indietro con le correzioni.
async function wireproxy(os, dir) {
  const v = /windtf\/wireproxy (v\S+)/.exec(readFileSync('wireproxy/go.mod', 'utf8'))[1]; mkdirSync(dir, { recursive: true })
  await go('wireproxy', os, 'amd64', `${dir}/wireproxy${os === 'windows' ? '.exe' : ''}`, 'github.com/windtf/wireproxy/cmd/wireproxy', ` -X main.version=${v}`); licenzeGo('wireproxy', 'wireproxy', os, 'amd64', 'github.com/windtf/wireproxy/cmd/wireproxy', dir + '/LICENSE'); console.log('ok', dir)
}
// Motore Headscale: libreria originale di Tailscale, senza le parti che qui non servono (registri, SSH, aggiornamenti, cartelle condivise…). Accanto, le licenze di tutto quello che contiene.
const VIA = 'logtail netlog acme advertiseexitnode advertiseroutes appconnectors aws bird capture clientupdate cloud completion completion_scripts conn25 debug debugeventbus debugportmapper desktop_sessions doctor drive flashappliance identityfederation kube linkspeed linuxdnsfight networkmanager oauthkey outboundproxy portlist posture qrcodes relayserver remoteconfig resolved sdnotify serve serviceclientprefs ssh synology syslog systray taildrop tailnetlock tap tpm wakeonlan webbrowser webclient clientmetrics usermetrics c2n'.split(' ').map(x => 'ts_omit_' + x)
async function headscale(os, arch, out, licenze) {
  mkdirSync(dirname(out), { recursive: true }); await go('headscale', os, arch, out, '.', '', VIA); licenzeGo('Motore Headscale', 'headscale', os, arch, '.', licenze, VIA); console.log('ok', out)
}
// Le licenze di tutti i moduli che finiscono nel programma. Lo stesso testo compare una volta sola, con l'elenco di chi lo usa.
function licenzeGo(nome, cwd, os, arch, pkg, file, tags = []) {
  const l = execFileSync(`${D}/go/bin/go${process.platform === 'win32' ? '.exe' : ''}`, ['list', '-deps', '-tags', tags.join(','), '-f', '{{with .Module}}{{if not .Main}}{{.Path}} {{.Version}}\t{{.Dir}}{{end}}{{end}}', pkg], { cwd, encoding: 'utf8', maxBuffer: 1 << 26, env: { ...process.env, GOPATH: resolve(T, 'gomod'), GOCACHE: resolve(T, 'gocache'), GOTOOLCHAIN: 'local', GOFLAGS: '-modcacherw', CGO_ENABLED: '0', GOOS: os, GOARCH: arch } }), testi = new Map()
  for (const r of new Set(l.split('\n').map(x => x.trim()).filter(Boolean))) { const [n, d] = r.split('\t'), f = readdirSync(d, { withFileTypes: true }).filter(f => f.isFile() && /^(licen[sc]e|notice|copying|patents)/i.test(f.name)).map(f => f.name); if (!f.length) throw new Error('Senza licenza: ' + n); for (const x of f) { const t = readFileSync(`${d}/${x}`, 'utf8').trim(); testi.set(t, [...testi.get(t) ?? [], n]) } }
  { const t = readFileSync(`${D}/go/LICENSE`, 'utf8').trim(); testi.set(t, [...testi.get(t) ?? [], 'Go']) }
  writeFileSync(file, [...testi].map(([t, n]) => `${'='.repeat(70)}\n${nome}: ${[...new Set(n)].sort().join(', ')}\n\n${t}`).join('\n\n') + '\n')
}
const ci = f => existsSync(f)
if ((all && ci('wireproxy')) || want.includes('windows')) { await wireproxy('windows', 'build/wireproxy'); await headscale('windows', 'amd64', 'build/headscale/plancia-headscale.exe', 'build/headscale/LICENSE') }
if ((all && ci('wireproxy')) || want.includes('linux')) { await wireproxy('linux', 'build/linux/wireproxy'); await headscale('linux', 'amd64', 'build/linux/headscale/plancia-headscale', 'build/linux/headscale/LICENSE') }
if ((all && ci('src-tauri')) || want.includes('firma')) { mkdirSync('build/strumenti', { recursive: true }); await get('https://github.com/ebourg/jsign/releases/download/7.4/jsign-7.4.jar', '2abf2ade9ea322acc2d60c24794eadc465ff9380938fca4c932d09e0b25f1c28', 'build/strumenti/jsign-7.4.jar') }
const tel = all && ci('android')
if (tel || want.includes('android') || want.includes('jar')) { mkdirSync(T + '/jdk', { recursive: true }); for (const [p, sum] of JARS) await get('https://repo.maven.apache.org/maven2/' + p, sum, `${T}/${p.split('/').pop()}`) }
if (tel || want.includes('android')) {
  const G = 'https://dl.google.com/android/repository'
  await get(`${G}/platform-36_r02.zip`, '37607369a28c5b640b3a7998868d45898ebcb777565a0e85f9acf36f29631d2e', T + '/platform.zip'); await get(`${G}/build-tools_r36_linux.zip`, '5d9ac77fb6ff43d9da518a337b4fcf8f9097113df531d99ccefe80ef7ce8250b', T + '/bt.zip')
  if (!existsSync(T + '/bt/aapt2')) { apri('bt.zip'); renameSync(`${T}/${readdirSync(T).find(f => /^android-\d+$/.test(f))}`, T + '/bt'); writeFileSync(T + '/android.jar', dentro(T + '/platform.zip', '/android.jar')) }; for (const f of ['aapt2', 'zipalign']) chmodSync(`${T}/bt/${f}`, 0o755)
  if (!existsSync(T + '/jdk/bin/java')) { await get('https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_linux_hotspot_21.0.13.1_2.tar.gz', 'bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e', T + '/jdk.tgz'); execFileSync('tar', ['xzf', T + '/jdk.tgz', '-C', T + '/jdk', '--strip-components=1']) }
  if (!existsSync(T + '/kotlinc/build.txt')) { await get('https://github.com/JetBrains/kotlin/releases/download/v2.5.0/kotlin-compiler-2.5.0.zip', 'eed3e0c994d7588d27f74e80c5623a97118006d78ed2c5bb756af97903815a27', T + '/kotlinc.zip'); apri('kotlinc.zip') }
  // Motore VPN: si compila dal nostro codice, con moduli fissati da go.sum.
  if (!existsSync(T + '/libopenvpn.so')) execFileSync('bash', ['android/vpn/openvpn.sh'], { stdio: 'inherit' })
  if (!['so', 'txt'].every(x => existsSync(`${T}/libheadscale.${x}`))) await headscale('android', 'arm64', T + '/libheadscale.so', T + '/libheadscale.txt')
  if (!existsSync(T + '/libvpn.so')) {
    const V = 'android/vpn'; await go(V, 'linux', 'amd64', T + '/vpn-linux', '.'); await go(V, 'linux', 'amd64', T + '/rete-prova', './test'); await go(V, 'android', 'arm64', T + '/libvpn.so', '.')
  }
}
// Robolectric e le sue librerie, per android/tests/test.sh.
if (want.includes('prove')) {
  const R = T + '/robolectric', lista = []; for (const d of ['jar', 'lib']) mkdirSync(`${R}/${d}`, { recursive: true })
  for (const r of readFileSync('android/tests/libraries.txt', 'utf8').trim().split('\n')) {
    const [sum, url] = r.split(' '), n = url.split('/').pop(), sistema = n.startsWith('android-all-'), f = `${R}/${sistema ? 'jar' : 'lib'}/${n}`; await get(url, sum, f); if (sistema) continue
    if (n.endsWith('.aar')) { const j = f.replace(/aar$/, 'jar'); if (!existsSync(j)) writeFileSync(j, dentro(f, 'classes.jar')); lista.push(resolve(j)) } else lista.push(resolve(f))
  }
  writeFileSync(R + '/lista.txt', lista.join('\n') + '\n')
}
