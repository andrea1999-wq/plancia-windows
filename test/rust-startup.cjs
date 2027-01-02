// "Avvia insieme al PC" (start with the PC) in the real window, with a fake personal folder. Linux only.
const { launch, T, kids, sleep, ok, x, shot, until, fs, path, assert } = require('./rust-base.cjs')
const F = path.join(T, 'casa/.config/autostart/Plancia.desktop'),
  env = { HOME: path.join(T, 'casa'), PLANCIA_HELLO: T + '/hello' }
fs.mkdirSync(env.HOME, { recursive: true })
fs.writeFileSync(T + '/hello', 'chiave')
;(async () => {
  // The first screen is already in the system's language, not only after the state's first update.
  for (const [code, text] of [
    ['en-US', 'Welcome to Plancia'],
    ['de-DE', 'Willkommen bei Plancia'],
  ]) {
    const plancia = await launch({ PLANCIA_DATA: path.join(T, 'lingua-' + code), PLANCIA_LANG: code })
    await until(() => plancia.has(text), 'prima schermata ' + code)
    shot('avvio-' + code)
    plancia.app.kill()
    await until(() => plancia.gone, 'chiusa')
    ok('prima schermata ' + code)
  }
  // From the first screen the language can be changed, but nothing else, and the choice stays.
  {
    const data = { PLANCIA_DATA: path.join(T, 'scelta'), PLANCIA_LANG: 'en-US' }
    let plancia = await launch(data)
    await until(() => plancia.has('Welcome to Plancia'), 'inglese')
    assert.match(await plancia.err('settings', { lang: 'de' }), /locked/)
    assert.notEqual(await plancia.err('lang', 'xx'), '')
    await plancia.ev(
      '() => { const s = document.querySelector(".gate select"); s.value = "de"; s.dispatchEvent(new Event("change", { bubbles: true })) }',
    )
    await until(() => plancia.has('Willkommen bei Plancia'), 'tedesco')
    await sleep(400)
    shot('avvio-scelta')
    plancia.app.kill()
    await until(() => plancia.gone, 'chiusa')
    plancia = await launch(data)
    await until(() => plancia.has('Willkommen bei Plancia'), 'tedesco dopo il riavvio')
    plancia.app.kill()
    await until(() => plancia.gone, 'chiusa')
    ok('lingua scelta dalla prima schermata')
  }
  let P = await launch(env),
    st = () => P.val('state')
  await until(() => P.has('Benvenuto'), 'avvio')
  assert.match(await P.err('autostartSet', true), /bloccata/)
  assert(!fs.existsSync(F))
  ok('da bloccata non si cambia')
  await P.val('create', 'password-di-prova')
  assert.equal((await st()).autostart, false)
  await P.ev(
    '() => [...document.querySelectorAll("button")].find(b => /^Impostazioni/.test(b.title || b.innerText.trim())).click()',
  )
  await until(() => P.has("Avvia all'accensione del PC"), 'impostazioni')
  await sleep(400)
  shot('avvio-spento')
  const press = () =>
    P.ev(
      '() => [...document.querySelectorAll(".set")].find(d => d.innerText.includes("Avvia all\'accensione")).querySelector("button").click()',
    )
  await press()
  await until(async () => (await st()).autostart, 'acceso')
  assert.match(fs.readFileSync(F, 'utf8'), /Exec=.*plancia.* "?--avvio"?/)
  await sleep(300)
  shot('avvio-acceso')
  ok('acceso')
  await press()
  await until(async () => !(await st()).autostart, 'spento')
  assert(!fs.existsSync(F))
  ok('spento')
  await P.ev('() => [...document.querySelectorAll("button")].find(b => b.title === "Chiudi").click()')
  fs.writeFileSync(F, '[Desktop Entry]')
  await P.ev(
    '() => [...document.querySelectorAll("button")].find(b => /^Impostazioni/.test(b.title || b.innerText.trim())).click()',
  )
  await until(
    () =>
      P.ev(
        '() => [...document.querySelectorAll(".set")].find(d => d.innerText.includes("Avvia all\'accensione"))?.querySelector("button").getAttribute("aria-checked") === "true"',
      ),
    'cambiato da fuori',
  )
  fs.rmSync(F)
  ok('segue anche i cambi fatti fuori')
  await P.val('helloSet', true)
  P.app.kill()
  await until(() => P.gone, 'chiusa')
  await sleep(500)
  P = await launch(env, ['--avvio'])
  await until(async () => (await st()).quiet, 'riaperta')
  await sleep(2500)
  assert.equal((await st()).status, 'bloccato', 'Hello non va chiesto finché è ridotta a icona')
  ok('parte bloccata e senza chiedere Hello')
  shot('avvio-ridotta')
  const vis = () => {
    try {
      return x('search', '--onlyvisible', '--name', '^Plancia$')
    } catch {
      return ''
    }
  }
  assert.equal(vis(), '', 'la finestra doveva essere ridotta a icona')
  ok('ridotta a icona')
  x('windowactivate', x('search', '--name', '^Plancia$').split('\n').at(-1))
  await until(async () => (await st()).status === 'aperto', 'aprendola parte Hello')
  ok('aprendola chiede Hello')
  P.app.kill()
})()
  .then(
    () => console.log('Tutto bene'),
    e => {
      console.error(e)
      shot('errore')
      process.exitCode = 1
    },
  )
  .finally(() => {
    for (const k of kids) k.kill()
    if (!process.exitCode && !process.env.SHOTS) fs.rmSync(T, { recursive: true, force: true })
    setTimeout(() => process.exit(), 500)
  })
