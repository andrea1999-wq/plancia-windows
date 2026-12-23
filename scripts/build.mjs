import { build } from 'esbuild'
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
const prod = process.argv.includes('--prod')
rmSync('dist', { recursive: true, force: true }); mkdirSync('dist/ui', { recursive: true })
const common = { bundle: true, minify: prod, sourcemap: false, logLevel: 'warning', metafile: true, define: { 'process.env.NODE_ENV': '"production"' } }
const a = await build({ ...common, entryPoints: ['src/main/main.ts', 'src/main/preload.ts', 'src/main/tls-helper.ts'], outdir: 'dist', platform: 'node', format: 'cjs', target: 'node22', external: ['electron', 'ssh2', 'node-pty', '@lydell/node-pty', 'ws', '@xterm/headless'] })
const b = await build({ ...common, entryPoints: { app: 'src/ui/app.tsx' }, outdir: 'dist/ui', format: 'esm', target: 'chrome140', jsx: 'automatic', jsxImportSource: 'preact', loader: { '.woff2': 'dataurl' } })
cpSync('src/ui/index.html', 'dist/ui/index.html'); if (existsSync('build/icon.png')) cpSync('build/icon.png', 'dist/ui/icon.png')
// Licenze dei componenti: quelli uniti nel codice e quelli copiati come moduli.
const names = new Set(Object.keys(JSON.parse(readFileSync('package.json', 'utf8')).dependencies)); for (const m of [a, b]) for (const f of Object.keys(m.metafile.inputs)) { const n = /.*node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(f)?.[1]; if (n) names.add(n) }
for (const n of names) for (const d of Object.keys(JSON.parse(readFileSync(`node_modules/${n}/package.json`, 'utf8')).dependencies ?? {})) if (existsSync(`node_modules/${d}`)) names.add(d)
writeFileSync('dist/LICENZE.txt', [...names].sort().map(n => {
  const d = `node_modules/${n}`, p = JSON.parse(readFileSync(d + '/package.json', 'utf8')), l = readdirSync(d).filter(f => /^(licen[sc]e|notice|copying)/i.test(f)); return `${'='.repeat(70)}\n${n} ${p.version} (${p.license ?? '?'})\n${p.repository?.url ?? p.repository ?? p.homepage ?? ''}\n\n${l.map(f => readFileSync(`${d}/${f}`, 'utf8').trim()).join('\n\n')}\n`
}).join('\n'))
