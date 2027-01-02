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
const http = require('http'),
  crypto = require('crypto'),
  DATA = path.join(T, 'dati'),
  HOME = path.join(T, 'casa'),
  // Something that says it is OpenVPN and that it is connected.
  OPENVPN = path.join(T, 'openvpn'),
  env = { HOME, PLANCIA_OPENVPN: OPENVPN },
  PW = 'la-stessa-password',
  book = () => JSON.parse(fs.readFileSync(path.join(DATA, 'archivi.json'), 'utf8')),
  APP = process.env.APP || path.join(__dirname, '../src-tauri/target/debug/plancia')
fs.mkdirSync(path.join(HOME, 'Nextcloud'), { recursive: true })
fs.writeFileSync(
  OPENVPN,
  `#!${process.execPath}
const a = process.argv, i = a.indexOf('--management'), s = require('net').connect(+a[i + 2], a[i + 1])
let text = ''
s.write('ENTER PASSWORD:')
s.on('close', () => process.exit(0))
s.on('data', d => {
  text += d
  for (let n; (n = text.indexOf('\\n')) >= 0; text = text.slice(n + 1)) {
    const l = text.slice(0, n).trim()
    s.write(l === 'pid' ? 'SUCCESS: pid=' + process.pid + '\\r\\n' : 'SUCCESS: ok\\r\\n')
    if (l.startsWith('signal')) s.end()
    if (l === 'hold release') s.write('>STATE:1,CONNECTED,SUCCESS,10.8.0.2,198.51.100.1,1194,,\\r\\n')
  }
})
`,
  { mode: 0o755 },
)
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
/** Another PC with the same drive. Without the message bus, or it would take the first Plancia for its own. */
const pc = name => launch({ ...env, PLANCIA_DATA: path.join(T, name), DBUS_SESSION_BUS_ADDRESS: undefined })
/** Connects to a file on a drive, as a button of the settings does, and answers the question. */
const connect = (p, file, button, command = 'syncDrive') =>
  p.ev('(c, f) => void window.plancia.call(c, f)', [command, file]).then(() => button && p.click(button))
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
  await A.click('Archivi')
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
  // The way back is on top, next to the name; nothing is left open behind.
  assert(!(await A.has('Impostazioni →')) && !(await A.ev('() => !!document.querySelector(".modal")')))
  assert.deepEqual(
    (await state(A)).vaults.map(v => v.color),
    ['blu', 'acqua'],
  )
  const ahead = () => x('getwindowname', x('getactivewindow'))
  x('windowactivate', '--sync', x('search', '--name', '^Principale – Plancia$').split('\n')[0])
  await until(() => ahead() === 'Principale – Plancia', 'davanti il primo')
  await A.click('Archivio di questa finestra: Principale')
  await until(() => A.has('Gestisci gli archivi'), 'elenco')
  await sleep(300)
  shot('archivi-passa')
  await A.ev(
    '() => [...document.querySelectorAll(".vault-list button")].find(b => b.innerText.includes("Privato")).click()',
  )
  await until(() => ahead() === 'Privato – Plancia', 'davanti il secondo')
  ok('il secondo si apre nella sua finestra, e si passa da uno all altro')

  // The same from the quick search.
  x('windowactivate', '--sync', x('search', '--name', '^Principale – Plancia$').split('\n')[0])
  await until(() => ahead() === 'Principale – Plancia', 'davanti il primo')
  await A.ev('() => document.querySelector(".omni").click()')
  await until(() => A.has('Passa a Privato'), 'nella ricerca')
  await A.ev(
    '() => [...document.querySelectorAll(".pal-list button")].find(b => b.innerText.includes("Passa a Privato")).click()',
  )
  await until(() => ahead() === 'Privato – Plancia', 'davanti il secondo')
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
  await until(() => B.ev('() => document.querySelector(".vault-list")?.innerText.includes("già aperto")'), 'elenco')
  await sleep(300)
  shot('archivi-bloccato')
  for (const c of ['vaultEdit', 'vaultRemove']) assert.match(await B.err(c, '', 'x', ''), /bloccata/)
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
  let C = await pc('altro-pc')
  await until(() => C.has('Benvenuto'), 'altro PC')
  await C.click('Ho già un archivio')
  await until(() => C.has('Apri da Nextcloud: Privato'), 'i due archivi')
  await sleep(300)
  shot('archivi-altro-pc')
  await C.fill('Password principale', PW)
  await C.click('Apri da Nextcloud: Privato')
  await until(async () => (await state(C)).sync.state === 'ok', 'aperto dal drive')
  assert.deepEqual(await names(C), ['srv-privato'])
  // Off and on again: it goes back to its file, not to the usual place, where the other vault is.
  await C.val('syncOff')
  assert.equal(await drive(C), own)
  await C.val('syncDrive', own)
  assert.deepEqual([(await state(C)).sync.state, await names(C)], ['ok', ['srv-privato']])
  await killed(C)
  ok('un altro PC apre quello giusto e ci resta')

  // Cut short while it was writing: nothing stays behind, neither here nor on the drive.
  {
    const local = path.join(T, 'altro-pc', '.archivio.plancia.4242.tmp'),
      shared = path.join(path.dirname(own), '.archivio.plancia.4242.tmp'),
      writing = path.join(path.dirname(own), '.archivio.plancia.77.tmp')
    for (const f of [local, shared, writing]) fs.writeFileSync(f, 'x')
    fs.utimesSync(shared, new Date(Date.now() - 25 * 3600e3), new Date(Date.now() - 25 * 3600e3))
    C = await pc('altro-pc')
    await until(() => C.has('Plancia è bloccata'), "di nuovo l'altro PC")
    assert(!fs.existsSync(local))
    await C.val('unlock', PW)
    await until(async () => (await state(C)).sync.state === 'ok', 'di nuovo sincronizzato')
    // The first PC may have been quicker there. Somebody may still be at work on the second one.
    assert.deepEqual([shared, writing].map(fs.existsSync), [false, true])
    fs.unlinkSync(writing)
  }
  await killed(C)
  ok('niente resti di una scrittura interrotta')

  // A PC with one vault, which knows nothing of these: nothing is merged unless the user says so.
  C = await pc('terzo-pc')
  await until(() => C.has('Benvenuto'), 'terzo PC')
  await C.val('create', PW)
  const before = fs.readFileSync(usual)
  assert.equal(await drive(C), usual)
  // Empty as it is, it would become the other one. Plancia ends while it asks: that is no yes.
  await connect(C, usual)
  await until(() => C.has('Unire con questo file?'), 'domanda')
  // A double click is one: the second neither takes the question away nor asks again.
  await C.val('syncDrive', usual)
  assert.equal(await C.ev('() => document.querySelectorAll(".modal").length'), 1)
  // Nor is it an answer if it is locked: nobody has said anything about this place.
  await C.val('lock')
  await until(async () => !(await state(C)).settings.syncNext, 'domanda ritirata')
  await C.val('unlock', PW)
  assert.deepEqual([(await state(C)).settings.syncNo, await drive(C), await names(C)], [undefined, usual, []])
  await connect(C, usual)
  await until(() => C.has('Unire con questo file?'), 'di nuovo la domanda')
  await killed(C)
  C = await pc('terzo-pc')
  await until(() => C.has('Plancia è bloccata'), 'di nuovo il terzo PC')
  await C.val('unlock', PW)
  assert.deepEqual([(await state(C)).settings.syncFile, await names(C)], ['', []])
  await C.val('sessionSave', session('srv-altro', '10.0.0.3'))
  assert.equal(await drive(C), usual)
  await connect(C, usual, 'Annulla')
  await until(async () => !('syncNext' in (await state(C)).settings), 'annullato')
  assert.equal((await state(C)).settings.syncFile, '')
  assert.deepEqual([await names(C), await names(A)], [['srv-altro'], ['srv-lavoro']])
  assert(before.equals(fs.readFileSync(usual)))
  assert.equal(await drive(C), path.join(HOME, 'Nextcloud/Plancia/Principale/archivio.plancia'))
  const far = path.join(HOME, 'Dropbox/Plancia/archivio.plancia')
  fs.mkdirSync(path.join(HOME, 'Dropbox'))
  await C.val('syncDrive', far)
  assert.equal((await state(C)).sync.state, 'ok')
  // Until the answer the earlier place counts.
  await connect(B, far)
  await until(() => B.has('Unire con questo file?'), 'domanda')
  assert.equal((await state(B)).settings.syncFile, own)
  await B.click('Annulla')
  await until(async () => !('syncNext' in (await state(B)).settings), 'annullato')
  assert.equal((await state(B)).settings.syncFile, own)
  await until(async () => (await state(B)).sync.state === 'ok', 'sincronizzato')
  assert.deepEqual(await names(B), ['srv-privato'])
  ok('due archivi senza niente in comune non si uniscono da soli')

  // The drive puts another vault's file in the place of this one's while Plancia is open.
  const good = fs.readFileSync(own)
  fs.copyFileSync(far, own)
  await until(async () => (await state(B)).sync.state === 'estraneo', 'file di un altro')
  await until(() => B.has('non ho unito niente'), 'avviso')
  await sleep(6000)
  assert.deepEqual(await names(B), ['srv-privato'])
  assert(fs.readFileSync(far).equals(fs.readFileSync(own)))
  assert.equal(await drive(B), path.join(HOME, `Nextcloud/Plancia/Privato ${id.slice(0, 4)}/archivio.plancia`))
  shot('archivi-estraneo')
  fs.writeFileSync(own, good)
  await until(async () => (await state(B)).sync.state === 'ok', 'di nuovo in ordine')
  await until(async () => (await drive(B)) === own, 'al suo posto')
  // The same, but the user had switched the sync off in the meantime.
  fs.copyFileSync(far, own)
  await until(async () => (await state(B)).sync.state === 'estraneo', 'di nuovo un altro')
  await B.val('syncOff')
  assert.notEqual(await drive(B), own)
  fs.writeFileSync(own, good)
  assert.equal(await drive(B), own)
  await B.val('syncDrive', own)
  assert.equal((await state(B)).sync.state, 'ok')
  ok('un file scambiato dal drive ferma la sincronizzazione')

  // Each vault has its own password: the other's file isn't connected, and the next click finds a place of its own.
  const other = await pc('quarto-pc')
  await until(() => other.has('Benvenuto'), 'quarto PC')
  await other.val('create', PW + ' diversa')
  await other.val('sessionSave', session('srv-quarto', '10.0.0.9'))
  assert.equal(await drive(other), usual)
  assert.match(await other.err('syncDrive', usual), /un'altra password principale: non l'ho collegato/)
  assert.deepEqual([(await state(other)).settings.syncFile, (await state(other)).sync.state], ['', 'off'])
  const apart = path.join(HOME, 'Nextcloud/Plancia/Principale/archivio.plancia')
  assert.equal(await drive(other), apart)
  await other.val('syncDrive', apart)
  assert.equal((await state(other)).sync.state, 'ok')
  // Opening one with a wrong password leaves nothing behind.
  await killed(other)
  const fifth = await pc('quinto-pc')
  await until(() => fifth.has('Benvenuto'), 'quinto PC')
  assert.match(await fifth.err('adopt', 'una password sbagliata', usual), /password/i)
  assert.deepEqual([(await state(fifth)).status, 'syncNext' in (await state(fifth)).settings], ['nuovo', false])
  assert.equal(await fifth.err('adopt', PW, usual), '')
  assert.deepEqual(await names(fifth), ['srv-lavoro'])
  await killed(fifth)
  fs.rmSync(path.dirname(apart), { recursive: true })
  ok('un altra password: niente vicoli ciechi')

  // If that is what the user wants, they are merged: the folder isn't offered again, but it can be chosen.
  assert.match(await C.err('syncDrive', usual), /drive/)
  await connect(C, usual, 'Unisci', 'testSync')
  await until(async () => (await names(C)).length === 2, 'uniti')
  await until(async () => (await names(A)).length === 2, 'uniti anche qui')
  const extra = (await state(A)).sessions.find(s => s.name === 'srv-altro').id
  await killed(C)
  await A.val('sessionDelete', extra)
  await until(async () => (await names(A)).length === 1, 'come prima')
  ok('unirli resta possibile')

  // An OpenVPN changes the routes of the whole PC: the other vault's counts too.
  const profile = path.join(T, 'vpn.ovpn'),
    live = async p => (await state(p)).vpns[0].live.state,
    on = async p => p.ev('i => void window.plancia.call("vpnStart", i)', [(await state(p)).vpns[0].id])
  fs.writeFileSync(profile, 'client\ndev tun\nproto udp\nremote 198.51.100.1 1194\n<ca>\nx\n</ca>\n')
  for (const p of [A, B]) await p.val('testVpn', profile)
  await on(A)
  await until(async () => (await live(A)) === 'accesa', 'VPN del primo')
  await on(B)
  await until(() => B.has("una dell'archivio Principale"), 'domanda')
  await B.click('Annulla')
  await until(async () => (await live(B)) === 'spenta', 'annullata')
  await A.val('vpnStop', (await state(A)).vpns[0].id)
  await until(async () => {
    if ((await live(B)) === 'spenta') await on(B)
    await sleep(500)
    if (await B.has("una dell'archivio")) await B.click('Annulla')
    return (await live(B)) === 'accesa'
  }, 'da sola va senza domande')
  await B.val('vpnStop', (await state(B)).vpns[0].id)
  ok('una OpenVPN alla volta, anche tra due archivi')

  // In common: language and look. Of each: everything else.
  await A.val('settings', { theme: 'chiaro', lang: 'de', lockMinutes: 60 })
  await until(async () => (await state(B)).settings.theme === 'chiaro', 'tema in comune')
  const s = (await state(B)).settings
  assert.deepEqual([s.lang, s.lockMinutes, s.syncFile], ['de', 15, own])
  await until(() => B.has('Server oder Aktion suchen'), 'lingua')
  await B.val('settings', { theme: 'scuro', lang: 'it', terminalKeys: 'linux' })
  await until(async () => (await state(A)).settings.lang === 'it', 'lingua in comune')
  assert.equal((await state(A)).settings.terminalKeys, 'linux')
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

  // Elsewhere it is called the same, whatever it was called there when it was added. The newer name counts.
  assert.match(await A.err('vaultEdit', id, 'Privato', 'url(x)'), /valid/i)
  C = await pc('sesto-pc')
  await until(() => C.has('Benvenuto'), 'sesto PC')
  await C.val('create', PW)
  // From the lock screen, where the way in has to be for whoever has just one vault.
  await C.val('lock')
  await C.click('Nuovo archivio')
  await C.fill('Nome del nuovo archivio', 'Provvisorio')
  await C.fill("Nome dell'archivio di questa finestra", 'Qui')
  await C.click('Aggiungi e apri')
  const there = await until(async () => (await vault(C, 'Provvisorio'))?.id, 'aggiunto')
  await until(() => pids(there).length, 'aperto')
  await until(() => C.ev('() => !document.querySelector(".modal") && !!document.querySelector(".gate")'), 'bloccato')
  await C.val('unlock', PW)
  process.kill(+pids(there)[0], 'SIGKILL')
  const its = await launch({ ...env, PLANCIA_DATA: path.join(T, 'sesto-pc'), DBUS_SESSION_BUS_ADDRESS: undefined }, [
    '--vault',
    there,
  ])
  await until(() => its.has('Provvisorio'), 'il secondo del sesto PC')
  const same = async (p, name, color) => {
    await until(async () => (await vault(p, name))?.color === color, name + ' ' + color, 30000)
  }
  await its.val('adopt', PW, own)
  await same(its, 'Privato', 'viola')
  await same(C, 'Privato', 'viola')
  await its.val('vaultEdit', there, 'Casa', '#12ab34')
  await same(B, 'Casa', '#12ab34')
  await same(A, 'Casa', '#12ab34')
  // Named from the window of another vault, and with that one closed: it takes it along at the next unlocking.
  await killed(its)
  await C.val('vaultEdit', there, 'Ufficio', 'verde')
  const later = await launch({ ...env, PLANCIA_DATA: path.join(T, 'sesto-pc'), DBUS_SESSION_BUS_ADDRESS: undefined }, [
    '--vault',
    there,
  ])
  await until(() => later.has('Ufficio è bloccato'), 'nome nuovo da bloccato')
  await later.val('unlock', PW)
  await same(B, 'Ufficio', 'verde')
  // What another vault is called on this PC isn't taken.
  await B.val('vaultEdit', id, 'Qui', 'rosa')
  await same(later, 'Ufficio', 'rosa')
  await B.val('vaultEdit', id, 'Privato', 'viola')
  await same(later, 'Privato', 'viola')
  await same(C, 'Privato', 'viola')
  await same(C, 'Qui', 'blu')
  await killed(later)
  await killed(C)
  ok('nome e colore uguali su tutti i dispositivi')

  // A damaged list is made again at the next start, whichever vault opens.
  fs.writeFileSync(path.join(DATA, 'archivi.json'), '{')
  await killed(A)
  A = await launch(env, ['--vault', '0'])
  await until(() => A.has('è bloccat'), 'avvio con la lista rovinata')
  await A.val('unlock', PW)
  assert.equal(book().vaults.length, 2)
  // Its name comes back by itself.
  await until(async () => (await vault(A, 'Lavoro'))?.me, 'di nuovo Lavoro')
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
  await until(() => book().last === '', "e quella è l'ultima usata")
  ok('una sola finestra aperta: è quella')

  // Without asking for one, the last used opens; the first one can always be asked for.
  await killed(A)
  A = await launch(env, ['--vault', id])
  await until(() => A.has('Privato è bloccato'), 'il secondo')
  await killed(A)
  // An earlier version, which doesn't know the list, has changed what is in common: that is the newest.
  const old = path.join(DATA, 'archivi', id, 'impostazioni.json')
  fs.writeFileSync(old, JSON.stringify({ ...JSON.parse(fs.readFileSync(old, 'utf8')), fontSize: 18 }))
  B = await launch(env)
  await until(() => B.has('Privato è bloccato'), "l'ultimo usato")
  await B.val('unlock', PW)
  // It has come back without its file on the drive, but the same place is offered.
  assert.deepEqual([(await state(B)).settings.syncFile, await drive(B)], ['', own])
  assert.deepEqual([(await state(B)).settings.fontSize, book().shared.fontSize], [18, 18])
  assert.deepEqual(await names(B), ['srv-privato'])
  A = await launch(env, ['--vault', '0'])
  await until(() => A.has('Lavoro è bloccato'), 'il primo')
  await A.val('unlock', PW)
  assert.deepEqual(await names(A), ['srv-lavoro'])
  assert.equal(book().last, '')
  ok("si riapre l'ultimo usato")

  // What the window remembers is inside Plancia's own folder, so that it goes with it.
  const local = path.join(HOME, '.local/share')
  assert.deepEqual(
    fs.readdirSync(local).filter(n => n.startsWith('it.plancia')),
    ['it.plancia.app'],
  )
  assert(fs.existsSync(path.join(local, 'it.plancia.app/archivi', id)))

  // Where the message bus doesn't keep a second Plancia from starting, it says so itself and ends.
  await A.val('sessionSave', session('srv-2', '10.0.0.4'))
  const second = spawn(APP, ['--vault', '0'], {
    env: {
      ...process.env,
      ...env,
      PLANCIA_DATA: DATA,
      PLANCIA_LANG: 'it',
      DISPLAY: D,
      GDK_BACKEND: 'x11',
      DBUS_SESSION_BUS_ADDRESS: undefined,
    },
  })
  kids.push(second)
  const box = await until(
    () =>
      x('search', '--onlyvisible', '--name', '^Plancia$')
        .split('\n')
        .find(w => w && x('getwindowpid', w) === String(second.pid)),
    'avviso',
  )
  await sleep(500)
  shot('archivi-gia-aperto')
  x('windowactivate', '--sync', box)
  x('key', 'Return')
  await until(() => second.exitCode !== null, 'chiusa')
  assert.equal(second.exitCode, 1)
  assert.deepEqual(await names(A), ['srv-2', 'srv-lavoro'])
  ok('lo stesso archivio non si apre due volte')

  // An update replaces the program for everybody.
  const pair = crypto.generateKeyPairSync('ed25519'),
    pack = Buffer.from('pacchetto'),
    file = 'plancia_9.9.9_amd64.deb',
    data = JSON.stringify({
      versione: '9.9.9',
      file,
      byte: pack.length,
      sha256: crypto.createHash('sha256').update(pack).digest('hex'),
      note: 'x',
      del: '2027-01-01',
    }),
    sign = crypto.sign(null, Buffer.from('plancia-aggiornamento-1\n' + data), pair.privateKey).toString('base64'),
    web = http.createServer((q, a) =>
      a.end(q.url.endsWith('.json') ? JSON.stringify({ dati: data, firma: sign }) : pack),
    )
  await new Promise(go => web.listen(22952, go))
  fs.mkdirSync(path.join(T, 'bin'))
  // The administrator's password is being asked for, and then it isn't given.
  fs.writeFileSync(path.join(T, 'bin/pkexec'), '#!/bin/sh\nsleep 4\nexit 3\n', { mode: 0o755 })
  await killed(A)
  A = await launch(
    {
      ...env,
      PATH: path.join(T, 'bin') + ':' + process.env.PATH,
      PLANCIA_UPDATE: JSON.stringify({
        base: 'http://localhost:22952',
        kind: 'deb',
        key: pair.publicKey.export({ format: 'der', type: 'spki' }).toString('base64'),
      }),
    },
    ['--vault', '0'],
  )
  await until(() => A.has('Lavoro è bloccato'), 'di nuovo il primo')
  await A.val('unlock', PW)
  await until(async () => {
    await A.val('updateCheck')
    return (await state(A)).update.state === 'disponibile'
  }, 'versione nuova')
  assert.match(await A.err('updateInstall'), /Prima chiudi gli altri archivi aperti: Privato/)
  await killed(B)
  await until(async () => !(await vault(A, 'Privato')).open, 'chiuso')
  await A.ev('() => void window.plancia.call("updateInstall").then(r => (window.__update = r.error))')
  await sleep(1500)
  assert.match(await A.err('vaultOpen', id), /si sta aggiornando/)
  assert.match(await until(() => A.ev('() => window.__update'), 'rifiutato'), /codice 3/)
  await A.val('vaultOpen', id)
  await until(async () => (await vault(A, 'Privato')).open, 'si riapre')
  web.close()
  ok('un aggiornamento vuole gli altri archivi chiusi')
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
  if (c === 0) execFileSync('sh', ['-c', 'pkill -9 -f "[p]lancia --vault" || true'])
  process.exit(c)
}
