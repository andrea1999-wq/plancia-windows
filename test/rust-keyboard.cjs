// Where the keyboard goes, with real keys and a real mouse: what is typed arrives in order, and after the start, a lock or
// a change of vault nobody has to click first. Usage: node test/rust-keyboard.cjs (Linux)
const { launch, T, kids, x, ok, shot, until, sleep, fs, path, assert } = require('./rust-base.cjs')
const PW = 'password-di-prova',
  env = { HOME: path.join(T, 'casa') },
  screen = p =>
    p.ev(
      '() => { const b = Object.values(window.__terms ?? {})[0]?.buffer.active; return b ? [...Array(b.length)].map((_, i) => b.getLine(i).translateToString(true)).join("\\n") : "" }',
    ),
  // A window that is only now appearing can make xdotool stumble.
  front = async name => {
    await until(() => x('windowactivate', '--sync', x('search', '--name', name).split('\n').at(-1)) === '', name)
    await sleep(400)
  }
/** A real click in the middle of an element of the window in front. `wait`: until what comes next. */
const press = async (p, selector, text = '', wait = 300) => {
  const at = await p.ev(
    '(s, t) => { const r = [...document.querySelectorAll(s)].find(e => e.innerText.includes(t)).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2].map(Math.round) }',
    [selector, text],
  )
  x('mousemove', '--window', x('getactivewindow'), ...at.map(String), 'click', '1')
  await sleep(wait)
}
const type = (t, enter = true) => {
  x('type', '--delay', '15', t)
  if (enter) x('key', 'Return')
}
const arrives = async (p, n) => {
  type(`echo "qui"$((${n}+1))`)
  await until(async () => (await screen(p)).includes('\nqui' + (n + 1)), 'scritto nel terminale: ' + n)
}
;(async () => {
  let A = await launch(env)
  await until(() => A.has('Benvenuto'), 'avvio', 30000)
  await front('^Plancia$')
  // Both fields and the button, without the mouse.
  type(PW, false)
  x('key', 'Tab')
  type(PW)
  await until(() => A.has('Non hai ancora server.'), 'archivio creato dalla tastiera')
  ok('la password si scrive subito, al primo avvio')

  await A.click('Terminale locale')
  await until(async () => /[$#>] ?$/.test((await screen(A)).trimEnd()), 'prompt')
  // Faster than any finger, as a program that types passwords does.
  const line = 'abcdefghijklmnopqrstuvwxyz0123456789'.repeat(2)
  for (let n = 0; n < 10; n++) {
    await A.ev('t => { const e = Object.values(window.__terms).at(-1); for (const c of t) e.input(c) }', [
      `echo ${n}${line}\r`,
    ])
    await until(async () => (await screen(A)).includes(`\n${n}${line}`), 'in ordine, riga ' + n, 5000)
  }
  ok('i tasti arrivano in ordine')
  await press(A, '.term-box')
  for (let n = 0; n < 8; n++) {
    await A.val('copy', `echo incolla${n}$((1+1))`)
    x('key', '--delay', '0', 'ctrl+shift+v', 'Return')
    await until(async () => (await screen(A)).includes(`\nincolla${n}2`), 'incollato, poi Invio: ' + n, 5000)
  }
  // But nothing waits for the answer to a question: the terminal itself may have something to say to the server.
  type("bind 'set enable-bracketed-paste off'")
  await sleep(600)
  await A.val('copy', 'echo uno\necho due\n')
  await sleep(400)
  x('key', 'ctrl+shift+v')
  await until(() => A.has('Incollare 2 righe?'), 'domanda')
  await sleep(700)
  await A.ev('() => Object.values(window.__terms)[0].input("echo durante$((1+1))\\r")')
  await until(async () => (await screen(A)).includes('\ndurante2'), 'durante la domanda', 5000)
  await A.click('Annulla')
  await sleep(400)
  assert(!/\nuno/.test(await screen(A)))
  ok('Invio subito dopo aver incollato arriva dopo, ma nessuno aspetta una risposta')

  await press(A, '.term-box')
  await arrives(A, 10)
  await press(A, 'button[title="Blocca"]')
  await until(() => A.has('Plancia è bloccata'), 'bloccata')
  await sleep(300)
  type(PW)
  await until(async () => (await A.val('state')).status === 'aperto', 'sbloccata dalla tastiera')
  await sleep(500)
  await arrives(A, 20)
  ok('bloccata e sbloccata senza mouse, e si continua nel terminale')
  // Also if it was locked from the quick search.
  await A.ev('() => document.querySelector(".omni").click()')
  await until(() => A.has('Blocca Plancia'), 'ricerca')
  await A.ev(
    '() => [...document.querySelectorAll(".pal-list button")].find(b => b.innerText.includes("Blocca Plancia")).click()',
  )
  await until(() => A.has('Plancia è bloccata'), 'bloccata')
  await sleep(300)
  type(PW)
  await until(async () => (await A.val('state')).status === 'aperto', 'sbloccata')
  await sleep(500)
  await arrives(A, 25)
  // Something else unlocks while the password is being typed: the rest of it doesn't go to the terminal.
  await A.val('lock')
  await until(() => A.has('Plancia è bloccata'), 'bloccata')
  await sleep(300)
  type(PW.slice(0, 9), false)
  await A.val('unlock', PW)
  await until(() => A.ev('() => !document.querySelector(".gate")'), 'sbloccata da altro')
  await sleep(300)
  const before = await screen(A)
  type(PW.slice(9))
  await sleep(700)
  assert.equal(await screen(A), before)
  ok('mezza password non finisce nel terminale')

  // Whoever was writing to the AI goes on with the AI, and not in the server's terminal.
  // Something that stays open, whatever it is started with.
  const ai = path.join(T, 'ai')
  fs.writeFileSync(ai, '#!/bin/sh\nexec cat\n', { mode: 0o755 })
  await A.val('settings', { claudeCmd: ai })
  const all = () => A.ev('() => Object.keys(window.__terms).length'),
    with_ai = await all()
  await A.ev('() => document.querySelector("button[title^=\\"Pannello AI\\"]").click()')
  await until(() => A.ev('() => !!document.querySelector(".aipane .agents")'), 'pannello')
  await A.ev('() => [...document.querySelectorAll("button")].find(b => /Claude/.test(b.innerText))?.click()')
  await until(async () => (await all()) > with_ai, 'terminale accanto')
  await sleep(1500)
  await press(A, '.agent .term-box')
  await A.val('lock')
  await until(() => A.has('Plancia è bloccata'), 'bloccata')
  await sleep(300)
  type(PW)
  await until(async () => (await A.val('state')).status === 'aperto', 'sbloccata')
  await sleep(500)
  assert(await A.ev('() => !!document.activeElement.closest(".agent")'), 'di nuovo con la AI')
  ok('chi scriveva alla AI continua con la AI')
  await A.ev('() => document.querySelector("button[title^=\\"Pannello AI\\"]").click()')
  await sleep(300)

  await A.val('vaultEdit', '', 'Lavoro', 'blu')
  await A.val('vaultAdd', 'Privato', 'verde')
  await until(() => x('search', '--name', '^Privato – Plancia$'), 'secondo archivio')
  await front('^Lavoro – Plancia$')
  await press(A, '.term-box')
  await press(A, '.vault-name')
  await until(() => A.has('Gestisci gli archivi'), 'elenco')
  x('key', 'Escape')
  await sleep(300)
  await arrives(A, 30)
  await press(A, '.vault-name')
  await press(A, '.vault-name')
  await arrives(A, 40)
  // Typed at once, before the other window is there: that is for the other one, and must not be seen here.
  for (const closed of [false, true]) {
    if (closed) {
      x('windowclose', x('search', '--name', '^Privato – Plancia$').split('\n').at(-1))
      await until(async () => !(await A.val('state')).vaults.find(v => v.name === 'Privato').open, 'chiuso')
      await front('^Lavoro – Plancia$')
      await press(A, '.term-box')
    }
    const was = await screen(A)
    await press(A, '.vault-name')
    await press(A, '.vault-list button', 'Privato', 0)
    x('type', '--delay', '40', 'segreto-del-secondo-archivio')
    await until(() => x('getwindowname', x('getactivewindow')) === 'Privato – Plancia', 'davanti il secondo')
    assert.equal(await screen(A), was)
    await front('^Lavoro – Plancia$')
    await arrives(A, closed ? 60 : 50)
  }
  // With a double click in the quick search, over the terminal, too.
  await A.ev('() => document.querySelector(".omni").click()')
  await until(() => A.has('Passa a Privato'), 'nella ricerca')
  await sleep(300)
  const was = await screen(A)
  await press(A, '.pal-list button', 'Passa a Privato', 0)
  x('click', '1')
  x('type', '--delay', '40', 'segreto-del-secondo-archivio')
  await until(() => x('getwindowname', x('getactivewindow')) === 'Privato – Plancia', 'davanti il secondo')
  assert.equal(await screen(A), was)
  await front('^Lavoro – Plancia$')
  ok('dopo l’elenco degli archivi si continua nel terminale, ma niente di quello che è per l’altro')
  // By keyboard alone it goes back to the name.
  await A.ev('() => document.querySelector(".vault-name").focus()')
  x('key', 'Return')
  await until(() => A.has('Gestisci gli archivi'), 'elenco dalla tastiera')
  x('key', 'Escape')
  await until(() => A.ev('() => document.activeElement.classList.contains("vault-name")'), 'di nuovo sul nome')
  ok('anche solo con la tastiera')

  // While it is locked the name on top leads to the others too, and nothing else up there or behind it can be used.
  await A.val('lock')
  await until(() => A.has('Lavoro è bloccato'), 'bloccato')
  assert.deepEqual(
    await A.ev(
      '() => [...document.querySelectorAll(".shell :is(button, input, textarea, select, a)")].filter(e => !e.closest("[inert]")).map(e => e.className)',
    ),
    ['vault-name'],
  )
  await press(A, '.gate input')
  await press(A, '.vault-name')
  assert.deepEqual(
    await A.ev('() => [...document.querySelectorAll(".vault-list button span")].map(e => e.innerText)'),
    ['Privato'],
  )
  shot('tastiera-bloccato-elenco')
  x('key', 'Escape')
  await sleep(300)
  x('type', 'abc')
  await until(() => A.ev('() => document.querySelector(".gate input").value === "abc"'), 'di nuovo nella password')
  await press(A, '.vault-name')
  await press(A, '.vault-list button', 'Privato', 0)
  await until(() => x('getwindowname', x('getactivewindow')) === 'Privato – Plancia', 'davanti il secondo')
  assert((await A.val('state')).status === 'bloccato')
  await front('^Lavoro – Plancia$')
  ok('anche da bloccato si passa a un altro archivio dal nome in alto')

  A.app.kill()
  await until(() => A.gone, 'chiusa')
  await sleep(500)
  A = await launch(env, ['--vault', '0'])
  await until(() => A.has('Lavoro è bloccato'), 'di nuovo')
  await front('^Lavoro – Plancia$')
  type(PW)
  await until(async () => (await A.val('state')).status === 'aperto', 'sbloccata all’avvio')
  ok('anche dopo l’avvio la password si scrive subito')
})()
  .then(
    () => console.log('Tutto bene'),
    e => {
      console.error('FALLITO', e)
      shot('errore-tastiera')
      process.exitCode = 1
    },
  )
  .finally(() => {
    for (const k of kids) k.kill('SIGKILL')
    try {
      require('child_process').execFileSync('pkill', ['-9', '-f', '[p]lancia --vault'])
    } catch {}
    setTimeout(() => {
      if (!process.exitCode && !process.env.SHOTS) fs.rmSync(T, { recursive: true, force: true })
      process.exit()
    }, 500)
  })
