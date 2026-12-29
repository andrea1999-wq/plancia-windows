// Interfaccia e dizionario per il motore in Rust: stessi file della versione Electron, più src/ui/tauri.ts.
import { build } from 'esbuild'
import { cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { testo } from './licenze.mjs'
rmSync('dist-rust', { recursive: true, force: true }); mkdirSync('dist-rust/ui', { recursive: true }); mkdirSync('engine/data', { recursive: true })
const { metafile } = await build({ bundle: true, metafile: true, minify: true, logLevel: 'warning', define: { 'process.env.NODE_ENV': '"production"' }, entryPoints: { ponte: 'src/ui/tauri.ts', app: 'src/ui/app.tsx' }, outdir: 'dist-rust/ui', format: 'esm', splitting: true, chunkNames: '[name]-[hash]', target: ['chrome120', 'safari17'], jsx: 'automatic', jsxImportSource: 'preact', loader: { '.woff2': 'dataurl' } })
writeFileSync('dist-rust/ui/index.html', readFileSync('src/ui/index.html', 'utf8').replace('<script type="module" src="app.js">', '<script type="module" src="ponte.js"></script>$&').replace("connect-src 'self'", "connect-src 'self' ipc: http://ipc.localhost")); cpSync('build/icon.png', 'dist-rust/ui/icon.png')
const { outputFiles: [f] } = await build({ entryPoints: ['src/shared/texts.ts'], bundle: true, format: 'esm', write: false })
const { TESTI } = await import('data:text/javascript;base64,' + Buffer.from(f.contents).toString('base64')); writeFileSync('engine/data/i18n.json', JSON.stringify(TESTI))

// Le regole sui comandi rischiosi e sui segreti restano scritte in un posto solo; gli esempi servono a controllare che in Rust diano lo stesso risultato.
const { outputFiles: [g] } = await build({ entryPoints: ['src/shared/risk.ts'], bundle: true, format: 'esm', write: false })
const R = await import('data:text/javascript;base64,' + Buffer.from(g.contents).toString('base64')), re = r => (r.flags.includes('i') ? '(?i)' : '') + r.source.replaceAll('\\/', '/')
const lines = [...readFileSync('test/unit.ts', 'utf8').matchAll(/'((?:[^'\\\n]|\\.)*)'/g)].map(m => m[1].replace(/\\n/g, '\n').replace(/\\(.)/g, '$1')), more = ['èrm x', 'rmdir x', 'iptables -L -n', 'iptables -A x', 'nft list ruleset', 'ufw status', 'echo caffè', 'kill 1', 'chmod -R 777 /', 'chmod 600 x', 'ls\u00a0rm x', 'git push -f', 'token=abc password: "x y" è', '-----BEGIN RSA PRIVATE KEY-----\nabc']
writeFileSync('engine/data/risks.json', JSON.stringify({ danger: R.DANGER.map(re), read: re(R.READ), writes: re(R.WRITES), secrets: R.SECRETS.map(([r, to]) => [re(r), to]), esempi: [...lines, ...more].map(c => [c, R.classify(c), R.hiddenChars(c), R.redact(c)]) }))

// Modelli degli script dei pannelli: il motore li completa da solo con il comando che ha mostrato e scritto nel registro.
const { outputFiles: [m] } = await build({ entryPoints: ['src/shared/panels.ts'], bundle: true, format: 'esm', write: false })
writeFileSync('engine/data/panels.json', JSON.stringify((await import('data:text/javascript;base64,' + Buffer.from(m.contents).toString('base64'))).models()))

const names = new Set(Object.keys(metafile.inputs).map(f => /.*node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(f)?.[1]).filter(Boolean)); writeFileSync('dist-rust/LICENZE.txt', [...names].sort().map(n => { const d = `node_modules/${n}`, p = JSON.parse(readFileSync(d + '/package.json', 'utf8')), l = readdirSync(d).filter(f => /^(licen[sc]e|notice|copying)/i.test(f)).map(f => readFileSync(`${d}/${f}`, 'utf8').trim()); if (!l.length) l.push(testo(n)); return `${'='.repeat(70)}\n${n} ${p.version} (${p.license ?? '?'})\n${p.repository?.url ?? p.repository ?? p.homepage ?? ''}\n\n${l.join('\n\n')}\n` }).join('\n'))
