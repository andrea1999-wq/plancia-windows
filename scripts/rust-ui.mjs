// Interface and dictionary for the engine in Rust: the same files as the Electron version, plus src/ui/tauri.ts.
import { build } from 'esbuild'
import { cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { licenceText } from './licenze.mjs'
rmSync('dist-rust', { recursive: true, force: true })
mkdirSync('dist-rust/ui', { recursive: true })
mkdirSync('engine/data', { recursive: true })

/** The engine of remote desktops comes as a line of text of 6 MB inside its JavaScript. As a file of its own it is a quarter smaller and the window compiles it while it reads it. */
const separateEngine = {
  name: 'separate-engine',
  setup(b) {
    const start = 'const FA = "data:application/wasm;base64,'
    b.onLoad({ filter: /iron-remote-desktop-rdp\.js$/ }, ({ path }) => {
      const code = readFileSync(path, 'utf8'),
        from = code.indexOf(start),
        to = code.indexOf('"', from + start.length)
      if (from < 0 || to < 0) throw new Error('iron-remote-desktop-rdp has changed: look for its WebAssembly')
      writeFileSync('dist-rust/ui/rdp.wasm', Buffer.from(code.slice(from + start.length, to), 'base64'))
      return {
        contents: code.slice(0, from) + 'const FA = new URL("rdp.wasm", document.baseURI)' + code.slice(to + 1),
        loader: 'js',
      }
    })
  },
}
const { metafile } = await build({
  plugins: [separateEngine],
  bundle: true,
  metafile: true,
  minify: true,
  logLevel: 'warning',
  define: { 'process.env.NODE_ENV': '"production"' },
  entryPoints: { ponte: 'src/ui/tauri.ts', app: 'src/ui/app.tsx' },
  outdir: 'dist-rust/ui',
  format: 'esm',
  splitting: true,
  chunkNames: '[name]-[hash]',
  target: ['chrome120', 'safari17'],
  jsx: 'automatic',
  jsxImportSource: 'preact',
  loader: { '.woff2': 'dataurl' },
})
writeFileSync(
  'dist-rust/ui/index.html',
  readFileSync('src/ui/index.html', 'utf8')
    .replace('<script type="module" src="app.js">', '<script type="module" src="ponte.js"></script>$&')
    .replace("connect-src 'self'", "connect-src 'self' ipc: http://ipc.localhost"),
)
cpSync('build/icon.png', 'dist-rust/ui/icon.png')
const {
  outputFiles: [f],
} = await build({ entryPoints: ['src/shared/texts.ts'], bundle: true, format: 'esm', write: false })
const { TEXTS } = await import('data:text/javascript;base64,' + Buffer.from(f.contents).toString('base64'))
writeFileSync('engine/data/i18n.json', JSON.stringify(TEXTS))

// The rules on risky commands and secrets are written in one place only; the examples serve to check that they give the
// same result in Rust.
const {
  outputFiles: [g],
} = await build({ entryPoints: ['src/shared/risk.ts'], bundle: true, format: 'esm', write: false })
const R = await import('data:text/javascript;base64,' + Buffer.from(g.contents).toString('base64')),
  re = r => (r.flags.includes('i') ? '(?i)' : '') + r.source.replaceAll('\\/', '/')
const lines = [...readFileSync('test/unit.ts', 'utf8').matchAll(/'((?:[^'\\\n]|\\.)*)'/g)].map(m =>
    m[1].replace(/\\n/g, '\n').replace(/\\(.)/g, '$1'),
  ),
  more = [
    'èrm x',
    'rmdir x',
    'iptables -L -n',
    'iptables -A x',
    'nft list ruleset',
    'ufw status',
    'echo caffè',
    'kill 1',
    'chmod -R 777 /',
    'chmod 600 x',
    'ls\u00a0rm x',
    'git push -f',
    'token=abc password: "x y" è',
    '-----BEGIN RSA PRIVATE KEY-----\nabc',
  ]
writeFileSync(
  'engine/data/risks.json',
  JSON.stringify({
    danger: R.DANGER.map(re),
    read: re(R.READ),
    writes: re(R.WRITES),
    secrets: R.SECRETS.map(([r, to]) => [re(r), to]),
    esempi: [...lines, ...more].map(c => [c, R.classify(c), R.hiddenChars(c), R.redact(c)]),
  }),
)

// Templates of the panels' scripts: the engine completes them by itself with the command it showed and wrote in the
// log.
const {
  outputFiles: [m],
} = await build({ entryPoints: ['src/shared/panels.ts'], bundle: true, format: 'esm', write: false })
writeFileSync(
  'engine/data/panels.json',
  JSON.stringify((await import('data:text/javascript;base64,' + Buffer.from(m.contents).toString('base64'))).models()),
)

const names = new Set(
  Object.keys(metafile.inputs)
    .map(f => /.*node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(f)?.[1])
    .filter(Boolean),
)
writeFileSync(
  'dist-rust/LICENZE.txt',
  [...names]
    .sort()
    .map(n => {
      const d = `node_modules/${n}`,
        p = JSON.parse(readFileSync(d + '/package.json', 'utf8')),
        l = readdirSync(d)
          .filter(f => /^(licen[sc]e|notice|copying)/i.test(f))
          .map(f => readFileSync(`${d}/${f}`, 'utf8').trim())
      if (!l.length) l.push(licenceText(n))
      return `${'='.repeat(70)}\n${n} ${p.version} (${p.license ?? '?'})\n${p.repository?.url ?? p.repository ?? p.homepage ?? ''}\n\n${l.join('\n\n')}\n`
    })
    .join('\n'),
)
