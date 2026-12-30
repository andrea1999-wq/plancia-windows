// Pacchetti della versione Rust per il sistema su cui gira: deb e AppImage su Linux, installer su Windows. Uso: npm run rust:pacchetti [-- deb]
// Da Linux si può fare anche l'installer Windows, senza GitHub: npm run rust:pacchetti -- windows
//   Servono `rustup target add x86_64-pc-windows-gnu`, NSIS 3.11 o più recente e mingw-w64, anche solo estratti con dpkg -x in ~/.cache/plancia-mingw (bin/ e r/). Qui non si può provare.
import { execFileSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import path from 'node:path'
import { testo } from './licenze.mjs'
const here = process.platform === 'win32', cross = !here && process.argv[2] === 'windows', win = here || cross, GNU = 'x86_64-pc-windows-gnu', run = (c, a, o = {}) => execFileSync(c, a, { stdio: 'inherit', shell: here, ...o }), v = /^version = "(.+)"/m.exec(readFileSync('src-tauri/Cargo.toml', 'utf8'))[1], want = cross ? 'nsis' : process.argv[2]
const proxy = win ? 'build/wireproxy/wireproxy.exe' : 'build/linux/wireproxy/wireproxy'; if (!existsSync(proxy)) throw new Error(`Manca ${proxy}: prima "npm run strumenti"`)
const mesh = win ? 'build/headscale/plancia-headscale.exe' : 'build/linux/headscale/plancia-headscale'; if (!existsSync(mesh)) throw new Error(`Manca ${mesh}: prima "npm run strumenti"`)
run(process.execPath, ['scripts/rust-ui.mjs'], { shell: false })
// Licenze: componenti dell'interfaccia (già raccolte da rust-ui), crate Rust di questo sistema, wireproxy e motore Headscale.
// Alcuni crate non portano con sé il testo: sta in licenses/, con i nomi nella prima riga. Se ne manca uno nuovo ci si ferma qui.
const out = [readFileSync('dist-rust/LICENZE.txt', 'utf8'), readFileSync(path.join(path.dirname(proxy), 'LICENSE'), 'utf8'), readFileSync(path.join(path.dirname(mesh), 'LICENSE'), 'utf8')], seen = new Map(), text = new Map()
const triple = cross ? GNU : /host: (.+)/.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))[1].trim(), meta = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked', '--filter-platform', triple, '--manifest-path', 'src-tauri/Cargo.toml'], { encoding: 'utf8', maxBuffer: 1 << 28 }))
for (const p of meta.packages) { if (p.name.startsWith('plancia')) continue; const d = path.dirname(p.manifest_path), l = readdirSync(d).filter(f => /^(licen[sc]e|notice|copying|unlicense)/i.test(f) && statSync(path.join(d, f)).isFile()).map(f => readFileSync(path.join(d, f), 'utf8').trim()); if (!l.length) l.push(testo(p.name)); seen.set(`${p.name} ${p.version} (${p.license ?? '?'}) ${p.repository ?? ''}`, l) }
// Lo stesso testo compare una volta sola, con l'elenco di chi lo usa.
for (const [n, l] of seen) for (const t of l.length ? l : ['']) text.set(t, [...text.get(t) ?? [], n]); for (const [t, n] of text) out.push(`${'='.repeat(70)}\n${n.sort().join('\n')}\n\n${t}\n`); writeFileSync('dist-rust/LICENZE.txt', out.join('\n'))
if (!win) writeFileSync('dist-rust/LICENZE.txt', `\n${'='.repeat(70)}\nPlancia-${v}.AppImage\n\nOnly the AppImage: it also contains libraries from Debian, such as GTK and WebKitGTK, unmodified and mostly under the LGPL.\nTheir copyright notices are in usr/share/doc and the licence texts in usr/share/common-licenses, inside the AppImage\n(--appimage-extract unpacks it). Their source code is in sorgenti-appimage-*.tar, on the same page as the AppImage.\n`, { flag: 'a' })
// L'AppImage prende le librerie da questo sistema. libjbig è GPL e finirebbe nello stesso processo di Plancia: resta fuori, serviva solo alle immagini TIFF compresse in JBIG.
if (!win) process.env.LINUXDEPLOY_EXCLUDED_LIBRARIES = 'libjbig.so*'
// Nei file pubblicati non devono restare i percorsi di questo PC.
process.env.CARGO_ENCODED_RUSTFLAGS = [[homedir(), '/casa'], [process.cwd(), '/plancia']].map(([a, b]) => `--remap-path-prefix=${a}=${b}`).join('\x1f')
const extra = []
if (cross) {
  const M = path.join(homedir(), '.cache/plancia-mingw'); if (existsSync(M + '/bin')) process.env.PATH = `${M}/bin:${M}/r/usr/bin:${process.env.PATH}`
  process.env.CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = 'x86_64-w64-mingw32-gcc'
  // Con questo compilatore WebView2Loader non entra nell'exe: la sua DLL (di Microsoft, nel pacchetto webview2-com-sys) va messa accanto.
  const dll = path.join(path.dirname(meta.packages.find(p => p.name === 'webview2-com-sys').manifest_path), 'x64/WebView2Loader.dll'); if (!existsSync(dll)) throw new Error('Manca ' + dll)
  extra.push('--target', GNU, '--config', JSON.stringify({ bundle: { resources: { [dll]: 'WebView2Loader.dll' } } }))
}
run('npx', ['tauri', 'build', ...want ? ['--bundles', want] : [], ...extra, '--ci'])
const app = 'src-tauri/target/release/bundle/appimage/Plancia.AppDir/usr/lib'; if (!win && want !== 'deb' && readdirSync(app, { recursive: true }).some(f => /libjbig/.test(f))) throw new Error('Nell\'AppImage è finita libjbig, che è GPL')
const from = `src-tauri/target/${cross ? GNU + '/' : ''}release/bundle`, names = win ? [['nsis', /-setup\.exe$/, `Plancia-Installa-${v}.exe`]] : [['deb', /\.deb$/, `plancia_${v}_amd64.deb`], ['appimage', /\.AppImage$/, `Plancia-${v}.AppImage`]]; mkdirSync('uscita', { recursive: true })
for (const [d, re, n] of names) { if (want && want !== d) continue; const f = readdirSync(path.join(from, d)).filter(f => re.test(f) && f.includes(`_${v}_`)); if (f.length !== 1) throw new Error('Pacchetto non trovato in ' + d); rmSync('uscita/' + n, { force: true }); copyFileSync(path.join(from, d, f[0]), 'uscita/' + n); console.log(n, (statSync('uscita/' + n).size / 1e6).toFixed(1) + ' MB') }
