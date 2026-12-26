// Compila l'APK senza Gradle: esbuild → aapt2 → javac → d8 → zipalign → apksigner.
import { build } from 'esbuild'
import { execFileSync } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
const A = resolve('android'), T = join(A, 'strumenti'), O = mkdtempSync(join(tmpdir(), 'plancia-apk-')), bt = join(T, 'bt'), jar = join(T, 'android.jar'), libs = ['jsch-2.28.9.jar', 'bcprov-jdk18on-1.87.jar', 'bctls-jdk18on-1.87.jar', 'bcutil-jdk18on-1.87.jar'].map(f => join(T, f))
const java = join(T, 'jdk/bin/java'), run = (c, ...a) => execFileSync(c, a, { stdio: ['ignore', 'pipe', 'inherit'] })
// Stessa versione del PC. Le prove (0.5.0-prova.3 → 50003) si aggiornano da sole alla definitiva (0.5.0 → 50099).
const version = /^version = "(\d+\.\d+\.\d+(?:-prova\.\d+)?)"/m.exec(readFileSync('src-tauri/Cargo.toml', 'utf8'))[1], [base, test] = version.split('-prova.'), code = base.split('.').reduce((n, x) => n * 100 + Number(x), 0) * 100 + Number(test ?? 99)
const engine = join(T, 'libvpn.so'); if (!existsSync(engine)) throw new Error('Manca il motore VPN: node scripts/strumenti.mjs android'); const ovpn = join(T, 'libopenvpn.so'); if (!existsSync(ovpn)) throw new Error('Manca OpenVPN: android/vpn/openvpn.sh')
for (const d of ['assets', 'gen', 'classi', 'dex']) mkdirSync(join(O, d))
const { metafile } = await build({ metafile: true, entryPoints: { app: 'src/mobile/app.tsx', rdp: 'src/mobile/rdp.ts', vnc: 'src/mobile/vnc.ts' }, outdir: join(O, 'assets'), bundle: true, minify: true, format: 'esm', target: 'chrome100', jsx: 'automatic', jsxImportSource: 'preact', loader: { '.sh': 'text', '.ps1': 'text' }, logLevel: 'warning' }); copyFileSync('src/mobile/index.html', join(O, 'assets/index.html'))
// Licenze: moduli uniti nella pagina, librerie Java e motore VPN.
const line = '='.repeat(70), names = new Set(Object.keys(metafile.inputs).map(f => /.*node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(f)?.[1]).filter(Boolean))
const info = readFileSync('src/shared/info.ts', 'utf8'), head = `Plancia ${version}\n© ${/YEAR = (\d+)/.exec(info)[1]} ${/OWNER = '(.+?)'/.exec(info)[1]}\n\n@@\n`
writeFileSync(join(O, 'assets/licenze.txt'), [head, ...[...names].sort().map(n => { const d = `node_modules/${n}`, p = JSON.parse(readFileSync(d + '/package.json', 'utf8')), l = readdirSync(d).filter(f => /^(licen[sc]e|notice|copying)/i.test(f)); return `${line}\n${n} ${p.version} (${p.license ?? 'vedi testo'})\nhttps://www.npmjs.com/package/${n}\n\n${l.map(f => readFileSync(join(d, f), 'utf8').trim()).join('\n\n')}` }), ...libs.slice(0, 2).map(f => `${line}\n${/([a-z]+)-/.exec(f.split('/').pop())[1] === 'jsch' ? 'JSch 2.28.9' : 'Bouncy Castle 1.87'}\n\n` + run('python3', '-I', '-c', 'import sys,zipfile\nz=zipfile.ZipFile(sys.argv[1])\nprint("\\n\\n".join(z.read(n).decode() for n in sorted(z.namelist()) if n.startswith("META-INF/LICENSE")))', f).toString().trim()), readFileSync(join(A, 'licenze/licenze-vpn.txt'), 'utf8').trim(), readFileSync(join(A, 'licenze/licenze-openvpn.txt'), 'utf8').trim()].join('\n\n') + '\n')
run(join(bt, 'aapt2'), 'compile', '--dir', join(A, 'res'), '-o', join(O, 'res.zip'))
run(join(bt, 'aapt2'), 'link', '-o', join(O, 'base.apk'), '-I', jar, '--manifest', join(A, 'AndroidManifest.xml'), '--java', join(O, 'gen'), '-A', join(O, 'assets'), '--version-code', String(code), '--version-name', version, '--replace-version', '--auto-add-overlay', join(O, 'res.zip'))
const src = join(A, 'java/it/plancia/app'); { const c = JSON.parse(readFileSync('src/shared/canale.json', 'utf8')); writeFileSync(join(O, 'gen/it/plancia/app/Canale.java'), `package it.plancia.app;\nfinal class Canale { static final String BASE = ${JSON.stringify(c.android ? c.android + '/releases' : '')}, KEY = ${JSON.stringify(c.chiave)}; }\n`) }
run(join(T, 'jdk/bin/javac'), '-nowarn', '-Xlint:-options', '-source', '11', '-target', '11', '-encoding', 'UTF-8', '-classpath', [jar, ...libs].join(':'), '-d', join(O, 'classi'), join(O, 'gen/it/plancia/app/R.java'), join(O, 'gen/it/plancia/app/Canale.java'), ...readdirSync(src).map(f => join(src, f)))
const cls = join(O, 'classi/it/plancia/app'); run(java, '-Xmx2g', '-cp', join(bt, 'lib/d8.jar'), 'com.android.tools.r8.D8', '--release', '--min-api', '26', '--lib', jar, '--output', join(O, 'dex'), ...readdirSync(cls).map(f => join(cls, f)), ...libs)
// Bouncy Castle legge alcune tabelle dal suo jar: vanno copiate nell'APK, altrimenti mancano a runtime.
execFileSync('python3', ['-I', '-c', `
import sys,zipfile
out=zipfile.ZipFile(sys.argv[1],'a',zipfile.ZIP_DEFLATED); out.write(sys.argv.pop(2),'lib/arm64-v8a/libvpn.so'); out.write(sys.argv.pop(2),'lib/arm64-v8a/libopenvpn.so')
import os
for f in sorted(os.listdir(sys.argv[2])): out.write(os.path.join(sys.argv[2],f),f)
seen=set(out.namelist())
for j in sys.argv[3:]:
  z=zipfile.ZipFile(j)
  for n in z.namelist():
    if n.endswith(('/','.class','.SF','.RSA','.DSA','MANIFEST.MF')) or n.startswith('META-INF/') or n in seen: continue
    seen.add(n); out.writestr(n,z.read(n))
`, join(O, 'base.apk'), engine, ovpn, join(O, 'dex'), ...libs])
run(join(bt, 'zipalign'), '-P', '16', '-f', '4', join(O, 'base.apk'), join(O, 'ok.apk'))
// La firma va conservata: senza la stessa chiave gli aggiornamenti non si installano sopra.
const F = join(A, 'firma'), ks = join(F, 'plancia.p12'), pw = join(F, 'password.txt'); if (!existsSync(ks)) { mkdirSync(F, { recursive: true, mode: 0o700 }); writeFileSync(pw, randomBytes(24).toString('hex'), { mode: 0o600 }); run(join(T, 'jdk/bin/keytool'), '-genkeypair', '-keystore', ks, '-storetype', 'PKCS12', '-storepass:file', pw, '-alias', 'plancia', '-keyalg', 'RSA', '-keysize', '4096', '-validity', '10950', '-dname', 'CN=Plancia'); chmodSync(ks, 0o600) }
mkdirSync('uscita', { recursive: true }); const apk = `uscita/Plancia-${version}.apk`
run(java, '-jar', join(bt, 'lib/apksigner.jar'), 'sign', '--ks', ks, '--ks-pass', 'file:' + pw, '--ks-key-alias', 'plancia', '--out', apk, join(O, 'ok.apk'))
console.log(run(java, '-jar', join(bt, 'lib/apksigner.jar'), 'verify', '--verbose', '--min-sdk-version', '26', apk).toString().split('\n').slice(0, 5).join('\n')); console.log(apk, O)
