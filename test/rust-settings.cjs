// The settings: a page per subject, with the mouse and with the keyboard alone, and what happens if something is refused.
const { launch, T, kids, x, ok, shot, until, sleep, fs, path, assert } = require('./rust-base.cjs')
const PW = 'password-di-prova',
  NEW = 'password-del-tutto-nuova',
  env = { PLANCIA_DATA: path.join(T, 'impostazioni'), PLANCIA_LANG: process.env.LINGUA ?? 'it', SHELL: '/bin/bash' }
;(async () => {
  const A = await launch(env),
    set = async () => (await A.val('state')).settings,
    tab = () => A.ev('() => document.querySelector(".set-tabs [aria-selected=true]")?.id'),
    open = async () => {
      await A.ev('() => document.querySelector(".bar .ib:has(+ .ib:last-child)").click()')
      await until(tab, 'aperte')
    },
    /** The control of the row with this name. */
    row = (name, act) =>
      A.ev(
        `(n) => { const r = [...document.querySelectorAll(".set-page .set")].find(r => r.querySelector("b").innerText.trim() === n); if (!r) throw new Error("no row: " + n); const c = r.querySelector("input, select, button"); ${act} }`,
        [name],
      )
  await until(() => A.ev('() => !!document.querySelector("button")'), 'avvio', 30000)
  await sleep(500)
  await A.val('create', PW)
  await until(() => A.has('Non hai ancora server.'), 'creato')
  x('windowactivate', '--sync', x('search', '--name', '^Plancia$').split('\n').at(-1))
  await open()
  assert.equal(await tab(), 'set-general')
  // The keyboard starts on the tabs and not in a list, where an arrow would already change something.
  assert.equal(await A.ev('() => document.activeElement.id'), 'set-general')
  const seen = []
  for (;;) {
    const now = await tab()
    if (seen.includes(now)) break
    seen.push(now)
    // Name and explanation have room, whatever is next to them.
    const rooms = await A.ev('() => [...document.querySelectorAll(".set-page .set > .grow")].map(e => e.offsetWidth)')
    assert(rooms.length && Math.min(...rooms) > 300, now + ' ' + rooms)
    await sleep(900)
    shot('impostazioni-' + now.slice(4))
    x('key', 'Down')
    await until(async () => (await tab()) !== now, 'pagina dopo ' + now)
  }
  assert.deepEqual(seen, ['set-general', 'set-vaults', 'set-security', 'set-sessions', 'set-ai'])
  x('key', 'End')
  await until(async () => (await tab()) === 'set-ai', 'Fine')
  x('key', 'Up', 'Up')
  await until(async () => (await tab()) === 'set-security', 'su')
  x('key', 'Tab')
  assert(await A.ev('() => !!document.activeElement.closest(".set-page")'))
  ok('le pagine, anche solo con la tastiera')

  await row('Metodi post-quantistici sperimentali', 'c.click()')
  await until(async () => (await set()).pqc === true, 'acceso')
  await A.click('Sessioni')
  await row('Desktop remoti', 'c.selectedIndex = 1; c.dispatchEvent(new Event("change", { bubbles: true }))')
  await row('Dimensione del carattere', 'c.value = "18"; c.dispatchEvent(new Event("change", { bubbles: true }))')
  await until(async () => (await set()).fontSize === 18, 'carattere')
  const s = await set()
  // They keep their kind: a number stays a number, a yes or no stays that.
  assert.deepEqual([s.rdpTabs, s.fontSize, s.pqc], [true, 18, true])
  await A.click('AI')
  await row('Comando Codex', 'c.value = "  "; c.dispatchEvent(new Event("change", { bubbles: true }))')
  await sleep(400)
  assert.equal((await set()).codexCmd, 'codex')
  ok('interruttori, scelte e testi si salvano')

  // Refused in the question: the switch must not say otherwise.
  const mcp = 'Apri Plancia ad altri programmi AI'
  await row(mcp, 'c.click()')
  await until(() => A.has('Aprire Plancia ad altri programmi AI?'), 'domanda')
  await A.click('Annulla')
  await until(
    () =>
      A.ev(
        '(n) => ![...document.querySelectorAll(".set-page .set")].find(r => r.innerText.startsWith(n)).querySelector(".switch.on")',
        [mcp],
      ),
    'torna spento',
  )
  assert.equal((await set()).mcp, false)
  assert.equal(await tab(), 'set-ai')
  ok('se si annulla, l’interruttore torna indietro')

  await A.click('Sicurezza')
  await row('Password principale', 'c.click()')
  await until(() => A.has('Cambia password principale'), 'finestra della password')
  const type = async l => {
    for (const t of l) {
      x('type', '--delay', '12', t)
      x('key', 'Tab')
    }
  }
  await type([PW, NEW, NEW + 'x'])
  assert(await A.has('Le due password non coincidono'))
  x('key', 'Escape')
  await until(async () => (await tab()) === 'set-security', 'di nuovo alle impostazioni')
  await row('Password principale', 'c.click()')
  await until(() => A.has('Cambia password principale'), 'di nuovo la finestra')
  await type(['sbagliata-del-tutto', NEW, NEW])
  await A.ev('() => document.querySelector(".modal footer .main").click()')
  await until(() => A.ev('() => !!document.querySelector(".modal .err")'), 'password sbagliata detta')
  shot('impostazioni-password')
  await A.ev('() => document.querySelector(".modal input").select()')
  await A.ev('() => document.querySelector(".modal input").focus()')
  x('type', '--delay', '12', PW)
  x('key', 'Return')
  await until(async () => (await tab()) === 'set-security', 'cambiata', 30000)
  await A.val('lock')
  await A.val('unlock', NEW)
  ok('la password si cambia nella sua finestra, e si torna qui')

  // Whoever comes from elsewhere lands on the right page.
  await open()
  await A.click('Sicurezza')
  await row('CA dei server', 'c.click()')
  await until(() => A.has('Aggiungi CA'), 'CA')
  x('key', 'Escape')
  await until(async () => (await tab()) === 'set-security', 'dalle CA')
  x('key', 'Escape')
  await until(async () => !(await tab()), 'chiuse')
  await A.ev('() => document.querySelector(".ib.sync").click()')
  await until(async () => (await tab()) === 'set-vaults', 'dalla nuvola agli archivi')
  ok('si arriva alla pagina giusta')

  // A small window: everything can still be reached.
  x('windowsize', '--sync', x('getactivewindow'), '660', '460')
  await sleep(700)
  for (const id of seen) {
    await A.ev('i => document.getElementById(i).click()', [id])
    await sleep(150)
    const r = await A.ev(
      `() => {
        const p = document.querySelector(".set-page"), m = document.querySelector(".modal").getBoundingClientRect(), edge = p.getBoundingClientRect().left + p.clientWidth
        p.scrollTop = 1e6
        return {
          wide: [...p.querySelectorAll("*")].filter(e => e.getBoundingClientRect().right > edge + 1).map(e => e.tagName + "." + e.className + " " + e.innerText?.slice(0, 30)),
          below: Math.round(p.lastElementChild.getBoundingClientRect().bottom - m.bottom),
          out: m.right > innerWidth || m.bottom > innerHeight,
          all: [p.scrollWidth, p.clientWidth, p.offsetWidth],
        }
      }`,
    )
    assert(!r.wide.length && r.below <= 0 && !r.out, id + ' ' + JSON.stringify(r))
  }
  shot('impostazioni-stretta')
  ok('anche in una finestra piccola')
})()
  .then(
    () => console.log('Tutto bene'),
    e => {
      console.error('FALLITO', e)
      shot('errore-impostazioni')
      process.exitCode = 1
    },
  )
  .finally(() => {
    for (const k of kids) k.kill('SIGKILL')
    setTimeout(() => {
      if (!process.exitCode && !process.env.SHOTS) fs.rmSync(T, { recursive: true, force: true })
      process.exit()
    }, 500)
  })
