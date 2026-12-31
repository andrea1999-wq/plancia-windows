// This system's Headscale engine starts, refuses incomplete requests and talks to the chosen server. Without a real
// Headscale: it runs on Windows too. The full test is rust-headscale.cjs.
const { spawn } = require('node:child_process'),
  fs = require('node:fs'),
  os = require('node:os'),
  path = require('node:path'),
  http = require('node:http')
const E = path.resolve(
    process.env.ENGINE ??
      (process.platform === 'win32'
        ? 'build/headscale/plancia-headscale.exe'
        : 'build/linux/headscale/plancia-headscale'),
  ),
  T = fs.mkdtempSync(path.join(os.tmpdir(), 'plancia-hs-'))
const start = text => {
  const k = spawn(E, [], { stdio: ['pipe', 'pipe', 'ignore'] })
  let out = ''
  k.stdout.on('data', d => {
    out += d
  })
  const end = new Promise((y, n) => {
    k.on('error', n)
    k.on('close', code => y({ code, out }))
  })
  k.stdin.on('error', () => {})
  k.stdin.write(text)
  return { k, end }
}
const limit = (p, ms, m) => Promise.race([p, new Promise((_, n) => setTimeout(() => n(new Error('mai: ' + m)), ms))])
;(async () => {
  let code = 0
  const seen = [],
    srv = http.createServer((q, r) => {
      seen.push(q.url)
      hit()
      r.writeHead(500).end()
    })
  let hit
  const asked = new Promise(y => {
    hit = y
  })
  try {
    const bad = await limit(start('server=http://127.0.0.1:1\n\n').end, 20000, 'rifiuto')
    if (!bad.out.startsWith('errore configurazione')) throw new Error('richiesta incompleta: ' + JSON.stringify(bad))
    console.log('  ok  richiesta incompleta rifiutata')
    await new Promise(y => srv.listen(0, '127.0.0.1', y))
    const m = start(
      `token=${'t'.repeat(48)}\nserver=http://127.0.0.1:${srv.address().port}\nname=plancia-prova\ndir=${path.join(T, 'casa')}\nsecret=${'07'.repeat(32)}\n\n`,
    )
    await limit(asked, 40000, 'domanda al server')
    if (!seen[0].startsWith('/key?')) throw new Error('domanda inattesa ' + seen[0])
    console.log('  ok  parla con il server scelto')
    m.k.stdin.end()
    await limit(m.end, 10000, 'chiusura')
    console.log('  ok  si chiude insieme a Plancia')
  } catch (e) {
    code = 1
    console.error('FALLITO', e)
  }
  srv.close()
  try {
    fs.rmSync(T, { recursive: true, force: true, maxRetries: 5 })
  } catch {}
  process.exit(code)
})()
