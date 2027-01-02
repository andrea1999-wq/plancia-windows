// Tests syncing with the most common drives in the real window, with fake folders: choice from the Settings,
// conflicting copies, first start on another PC. Usage: node test/rust-drive.cjs
const { launch, T, kids, ok, shot, until, sleep, fs, path, assert } = require('./rust-base.cjs')
;(async () => {
  let code = 0
  try {
    const home = path.join(T, 'casa'),
      D = n => path.join(home, n, 'Plancia', 'archivio.plancia')
    for (const d of ['Google Drive/My Drive', 'OneDrive', 'Nextcloud'])
      fs.mkdirSync(path.join(home, d), { recursive: true })
    const base = { HOME: home, XAUTHORITY: process.env.XAUTHORITY ?? path.join(require('os').homedir(), '.Xauthority') }
    let P = await launch(base)
    await until(() => P.has('Benvenuto in Plancia'), 'prima schermata', 30000)
    await P.fill('Password principale', 'password-di-prova')
    await P.fill('Ripeti la password', 'password-di-prova')
    await P.click('Crea archivio')
    await until(() => P.has('Non hai ancora server.'), 'archivio')
    const l = await P.val('drives')
    assert.deepEqual(l.map(d => [d.name, d.here]).sort(), [
      ['Google Drive', false],
      ['Nextcloud', false],
      ['OneDrive', false],
    ])
    ok('drive riconosciuti')
    assert.match(await P.err('syncDrive', path.join(home, 'altrove.plancia')), /non c'è più/)
    ok("l'interfaccia non può scegliere un percorso qualunque")
    await P.click('Impostazioni')
    await P.click('Archivi')
    await until(() => P.has('Usa Google Drive'), 'pulsanti dei drive')
    await sleep(300)
    shot('drive-1-impostazioni')
    await P.click('Usa Google Drive')
    await until(() => fs.existsSync(D('Google Drive/My Drive')), 'file nel drive')
    ok('archivio in Google Drive con un clic')
    await P.val('sessionSave', {
      kind: 'ssh',
      auth: 'password',
      folder: '',
      port: 22,
      user: 'x',
      host: '127.0.0.1',
      name: 'Uno',
    })
    await P.val('syncNow')
    const f = D('Google Drive/My Drive')
    fs.copyFileSync(f, path.join(path.dirname(f), 'archivio (1).plancia'))
    await P.val('syncNow')
    assert.deepEqual(fs.readdirSync(path.dirname(f)), ['archivio.plancia'])
    ok('copia "(1)" di Google Drive unita e tolta')
    P.app.kill()
    await sleep(800)
    P = await launch({ ...base, PLANCIA_DATA: path.join(T, 'altro-pc') })
    await until(() => P.has('Benvenuto in Plancia'), 'altro PC', 30000)
    await P.click('Ho già un archivio')
    await P.fill('Password principale', 'password-di-prova')
    await sleep(300)
    shot('drive-2-altro-pc')
    await P.click('Apri da Google Drive')
    await until(() => P.has('Uno'), 'server arrivato')
    assert.equal((await P.val('state')).settings.syncFile, f)
    ok('altro PC: archivio aperto da Google Drive')
  } catch (e) {
    code = 1
    console.error(e)
  } finally {
    kids.forEach(k => k.kill())
    process.env.TIENI || (!code && fs.rmSync(T, { recursive: true, force: true }))
    process.exit(code)
  }
})()
