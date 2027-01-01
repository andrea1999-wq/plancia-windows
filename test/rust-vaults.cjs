// Several vaults on one PC, each in a Plancia of its own, in the real windows. Linux only.
const {
  launch,
  T,
  D,
  kids,
  sleep,
  ok,
  x,
  shot,
  until,
  spawn,
  execFileSync,
  fs,
  path,
  assert,
} = require('./rust-base.cjs')
const DATA = path.join(T, 'dati'),
  HOME = path.join(T, 'casa'),
  env = { HOME },
  PW = 'la-stessa-password',
  book = () => JSON.parse(fs.readFileSync(path.join(DATA, 'archivi.json'), 'utf8')),
  APP = process.env.APP || path.join(__dirname, '../src-tauri/target/debug/plancia')
fs.mkdirSync(path.join(HOME, 'Nextcloud'), { recursive: true })
const session = (name, host) => ({ kind: 'ssh', name, host, port: 22, user: 'u', folder: '', ai: true })
const state = p => p.val('state'),
  names = async p => (await state(p)).sessions.map(s => s.name).sort(),
  vault = async (p, name) => (await state(p)).vaults.find(v => v.name === name),
  /** The windows' titles, as the system sees them. */
  titles = () =>
    x('search', '--name', 'Plancia$')
      .split('\n')
      .filter(Boolean)
      .map(w => x('getwindowname', w))
      // xdotool doesn't look at capitals: the system's own windows are called after the program.
      .filter(t => /Plancia$/.test(t)),
  pids = id => {
    try {
      return execFileSync('pgrep', ['-f', `plancia --vault ${id}$`], { encoding: 'utf8' })
        .split('\n')
        .filter(Boolean)
    } catch {
      return []
    }
  },
  killed = async p => {
    p.app.kill('SIGKILL')
    await until(() => p.gone, 'chiusa')
  }
/** A program outside that uses `plancia mcp`. */
const ask = (args, method, params) =>
  new Promise((yes, no) => {
    const k = spawn(APP, ['mcp', ...args], { env: { ...process.env, ...env, PLANCIA_DATA: DATA, PLANCIA_LANG: 'it' } })
    let out = '',
      err = ''
    k.stdout.on('data', d => {
      out += d
      if (out.includes('\n')) k.kill()
    })
    k.stderr.on('data', d => (err += d))
    k.on('exit', () => (out ? yes(JSON.parse(out.split('\n')[0])) : no(new Error(err.trim()))))
    k.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }) + '\n')
  })
/** Gives a command that asks for a confirmation, and confirms. */
const approve = async (p, button, ...command) => {
  await p.ev(
    'c => void window.plancia.call(...c).then(r => { if (r.error) document.body.append(Object.assign(document.createElement("i"), { innerText: r.error })) })',
    [command],
  )
  await p.click(button)
}
const listed = async args => JSON.stringify(await ask(args, 'tools/call', { name: 'list_sessions', arguments: {} }))

;(async () => {
  let A = await launch(env)
  await until(() => A.has('Benvenuto'), 'avvio')
  await A.val('create', PW)
  assert.deepEqual(titles(), ['Plancia'])
  assert(!fs.existsSync(path.join(DATA, 'archivi.json')))
  await A.val('sessionSave', session('srv-lavoro', '10.0.0.1'))
  ok('con un solo archivio non cambia niente')

  // From the settings, as a user does.
  const settings = () =>
    A.ev(
      '() => [...document.querySelectorAll("button")].find(b => /^Impostazioni/.test(b.title || b.innerText.trim())).click()',
    )
  await settings()
  await until(() => A.has('Un altro archivio'), 'impostazioni')
  await A.click('Aggiungi')
  await A.fill('Nome', 'Privato')
  await A.ev('() => document.querySelector(".hues button:nth-child(6)").click()')
  await sleep(300)
  shot('archivi-nuovo')
  await A.click('Aggiungi e apri')
  await until(async () => (await vault(A, 'Privato'))?.open, 'secondo archivio aperto')
  const id = (await vault(A, 'Privato')).id
  assert.match(id, /^[0-9a-f]{12}$/)
  await until(() => titles().includes('Privato – Plancia'), 'titolo del secondo')
  await until(() => titles().includes('Principale – Plancia'), 'titolo del primo')
  await sleep(500)
  shot('archivi-due')
  ok('il secondo si apre nella sua finestra')

  // Asked for again, it is the same window.
  const was = pids(id)
  assert.equal(was.length, 1)
  await A.val('vaultOpen', id)
  await sleep(1500)
  assert.deepEqual(pids(id), was)
  ok('una finestra per archivio')
  process.kill(+was[0], 'SIGKILL')
  await until(async () => !(await vault(A, 'Privato')).open, 'chiuso di colpo')
  ok('chi cade non resta "aperto"')

  // From here the second is driven by the test too.
  let B = await launch(env, ['--vault', id])
  await until(() => B.has('Nuovo archivio: Privato'), 'prima schermata del secondo')
  shot('archivi-vuoto')
  await B.val('create', PW)
  assert.deepEqual(await names(B), [])
  await B.val('sessionSave', session('srv-privato', '10.0.0.2'))
  assert.deepEqual([await names(A), await names(B)], [['srv-lavoro'], ['srv-privato']])
  const files = [path.join(DATA, 'archivio.plancia'), path.join(DATA, 'archivi', id, 'archivio.plancia')]
  assert(files.every(f => fs.existsSync(f)))
  ok('stessa password, contenuti separati')

  // One lock each.
  await B.val('lock')
  await until(() => B.has('Privato è bloccato'), 'blocco')
  assert.equal((await state(A)).status, 'aperto')
  await B.click('Altri archivi')
  await until(() => B.has('già aperto'), 'elenco')
  await sleep(300)
  shot('archivi-bloccato')
  for (const c of ['vaultAdd', 'vaultEdit', 'vaultRemove']) assert.match(await B.err(c, '', 'x', ''), /bloccata/)
  assert.match(await B.err('vaultOpen', '../..'), /elenco/)
  await B.val('unlock', PW)
  assert.deepEqual(await names(B), ['srv-privato'])
  ok('bloccare uno non blocca gli altri; da bloccata si può solo aprire')

  // The drive: the first takes the usual place, the second gets a folder with its name.
  const usual = path.join(HOME, 'Nextcloud/Plancia/archivio.plancia'),
    drive = async p => (await p.val('drives')).find(d => d.name === 'Nextcloud').file
  assert.equal(await drive(A), usual)
  await A.val('syncDrive', usual)
  const own = path.join(HOME, 'Nextcloud/Plancia/Privato/archivio.plancia')
  assert.equal(await drive(B), own)
  assert.match(await B.err('testSync', usual), /già dell'archivio "Principale"/)
  assert.match(await B.err('testSync', path.join(HOME, 'Nextcloud/Plancia/../Plancia/archivio.plancia')), /Principale/)
  assert.match(await B.err('testSync', files[0]), /cartella di Plancia/)
  assert.match(await B.err('syncDrive', usual), /drive/)
  await B.val('syncDrive', own)
  for (const p of [A, B]) await until(async () => (await state(p)).sync.state === 'ok', 'sincronizzato')
  assert.match(await A.err('testSync', own), /"Privato"/)
  await sleep(6000)
  assert.deepEqual([await names(A), await names(B)], [['srv-lavoro'], ['srv-privato']])
  ok('sul drive un file per archivio')

  // The same password in both: nobody says any more whose the file is, but it isn't offered and isn't taken.
  await A.val('syncOff')
  assert.equal(await drive(B), own)
  assert.match(await B.err('testSync', usual), /l'archivio "Principale", che hai già qui/)
  assert.equal(await drive(A), usual)
  await A.val('syncDrive', usual)
  assert.equal((await state(A)).sync.state, 'ok')
  ok('di chi è un file lo dice il contenuto')

  // Another PC, with the same drive and the same password: at the start it sees both vaults.
  // Without the message bus, or it would take the first Plancia for its own.
  const C = await launch({ ...env, PLANCIA_DATA: path.join(T, 'altro-pc'), DBUS_SESSION_BUS_ADDRESS: undefined })
  await until(() => C.has('Benvenuto'), 'altro PC')
  await C.click('Ho già un archivio')
  await until(() => C.has('Apri da Nextcloud: Privato'), 'i due archivi')
  await sleep(300)
  shot('archivi-altro-pc')
  await C.click('Crea un archivio nuovo')
  await C.val('create', PW)
  await C.val('sessionSave', session('srv-altro', '10.0.0.3'))
  const far = path.join(HOME, 'Dropbox/Plancia/archivio.plancia')
  fs.mkdirSync(path.join(HOME, 'Dropbox'))
  await C.val('syncDrive', far)
  await killed(C)
  // Nobody here knows that file: only the user can say whether it is the same vault.
  const answered = c => B.ev('f => void window.plancia.call("syncDrive", f)', [far]).then(() => B.click(c))
  await answered('Annulla')
  await sleep(1500)
  assert.deepEqual([await names(B), (await state(B)).settings.syncFile], [['srv-privato'], own])
  ok('un file sconosciuto si unisce solo se lo dice chi usa Plancia')

  // In common: language and look. Of each: everything else.
  await A.val('settings', { theme: 'chiaro', lang: 'de', lockMinutes: 60 })
  await until(async () => (await state(B)).settings.theme === 'chiaro', 'tema in comune')
  const s = (await state(B)).settings
  assert.deepEqual([s.lang, s.lockMinutes, s.syncFile], ['de', 15, own])
  await until(() => B.has('Server oder Aktion suchen'), 'lingua')
  await B.val('settings', { theme: 'scuro', lang: 'it' })
  await until(async () => (await state(A)).settings.lang === 'it', 'lingua in comune')
  assert.equal((await state(A)).settings.lockMinutes, 60)
  ok('lingua e aspetto in comune, il resto no')

  // A program outside is allowed into one vault only.
  assert.match(await listed([]), /non risponde/)
  await approve(A, 'Apri', 'mcpSet', true)
  await until(async () => !/non risponde/.test(await listed([])), 'MCP del primo')
  assert.match(await listed([id]), /non risponde/)
  await approve(B, 'Apri', 'mcpSet', true)
  await until(async () => !/non risponde/.test(await listed([id])), 'MCP del secondo')
  // Each answers for its own vault: with one locked only that one says so.
  await B.val('lock')
  assert.match(await listed([id]), /bloccata/)
  assert.doesNotMatch(await listed([]), /bloccata/)
  await B.val('unlock', PW)
  await A.val('lock')
  assert.doesNotMatch(await listed([id]), /bloccata/)
  assert.match(await listed([]), /bloccata/)
  await A.val('unlock', PW)
  await assert.rejects(ask(['0123456789ab'], 'tools/list'), /elenco/)
  assert.match((await B.val('mcpSetup')).claude, new RegExp(`mcp ${id}$`))
  ok('MCP separato')

  // Names.
  assert.match(await A.err('vaultEdit', id, 'principale', ''), /si chiama così/)
  await A.val('vaultEdit', '', 'Lavoro', 'blu')
  await until(() => titles().includes('Lavoro – Plancia'), 'titolo nuovo')
  await until(async () => !!(await vault(B, 'Lavoro')), 'nome nuovo nell altra finestra')
  ok('nome e colore')

  // A new name doesn't move the file on the drive.
  await A.val('vaultEdit', id, 'Casa', 'viola')
  assert.equal(await drive(B), own)
  await A.val('vaultEdit', id, 'Privato', 'viola')

  // A damaged list is made again at the next start, whichever vault opens.
  fs.writeFileSync(path.join(DATA, 'archivi.json'), '{')
  await killed(A)
  A = await launch(env, ['--vault', '0'])
  await until(() => A.has('è bloccat'), 'avvio con la lista rovinata')
  await A.val('unlock', PW)
  assert.equal(book().vaults.length, 2)
  assert.match(await A.err('testSync', own), /già dell'archivio/)
  await A.val('vaultEdit', '', 'Lavoro', 'blu')
  await A.val('vaultEdit', id, 'Privato', 'viola')
  ok('lista rovinata')

  // Taken off the list, it isn't deleted.
  assert.match(await A.err('vaultRemove', id), /Prima chiudi questo archivio/)
  await killed(B)
  await until(async () => !(await vault(A, 'Privato')).open, 'chiuso')
  await approve(A, 'Togli', 'vaultRemove', id)
  await until(async () => (await state(A)).vaults.length === 1, 'tolto')
  await until(() => titles().includes('Plancia'), 'titolo di prima')
  assert(files.every(f => fs.existsSync(f)) && fs.existsSync(own))
  assert.match(await A.err('vaultOpen', id), /elenco/)
  await A.val('vaultAdd', 'PRIVATO', 'viola')
  await until(async () => (await vault(A, 'Privato'))?.open, 'tornato')
  assert.equal((await vault(A, 'Privato')).id, id)
  process.kill(+pids(id)[0], 'SIGKILL')
  await until(async () => !(await vault(A, 'Privato')).open, 'chiuso')
  ok('tolto e rimesso')

  // One in which nothing was created goes without questions, folder included.
  await A.val('vaultAdd', 'Prova', '')
  await until(async () => (await vault(A, 'Prova'))?.open, 'archivio vuoto')
  const empty = (await vault(A, 'Prova')).id
  await until(() => pids(empty).length === 1, 'programma')
  await sleep(1500)
  process.kill(+pids(empty)[0], 'SIGKILL')
  await until(async () => !(await vault(A, 'Prova')).open, 'chiuso')
  await A.val('vaultRemove', empty)
  assert(!fs.existsSync(path.join(DATA, 'archivi', empty)))
  ok('un archivio mai creato sparisce del tutto')

  // Only one is open: whoever clicks on the icon means that one, even if another was used later.
  const again = spawn(APP, [], { env: { ...process.env, ...env, PLANCIA_DATA: DATA, DISPLAY: D, GDK_BACKEND: 'x11' } })
  kids.push(again)
  await until(() => again.exitCode !== null, "l'icona porta avanti la finestra aperta")
  ok('una sola finestra aperta: è quella')

  // Without asking for one, the last used opens; the first one can always be asked for.
  await killed(A)
  A = await launch(env, ['--vault', id])
  await until(() => A.has('Privato è bloccato'), 'il secondo')
  await killed(A)
  B = await launch(env)
  await until(() => B.has('Privato è bloccato'), "l'ultimo usato")
  await B.val('unlock', PW)
  // It has come back without its file on the drive, but the same place is offered.
  assert.deepEqual([(await state(B)).settings.syncFile, await drive(B)], ['', own])
  assert.deepEqual(await names(B), ['srv-privato'])
  A = await launch(env, ['--vault', '0'])
  await until(() => A.has('Lavoro è bloccato'), 'il primo')
  await A.val('unlock', PW)
  assert.deepEqual(await names(A), ['srv-lavoro'])
  assert.equal(book().last, '')
  ok("si riapre l'ultimo usato")
})().then(
  () => finish(0),
  e => {
    console.log('FALLITO', e)
    shot('archivi-fallito')
    finish(1)
  },
)
function finish(c) {
  kids.forEach(k => k.kill('SIGKILL'))
  process.exit(c)
}
