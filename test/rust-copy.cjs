// Copying and pasting in the terminal with real mouse and keyboard, in each of the three ways (src/ui/termkeys.ts).
const { launch, T, kids, x, ok, shot, until, sleep, fs, path, assert } = require('./rust-base.cjs')
const PW = 'password-di-prova',
  env = { PLANCIA_DATA: path.join(T, 'copia'), PLANCIA_LANG: 'it', SHELL: '/bin/bash' },
  term = 'Object.values(window.__terms ?? {}).at(-1)'
;(async () => {
  const A = await launch(env)
  const text = () =>
    A.ev(
      `() => { const t = ${term}; if (!t) return ''; const b = t.buffer.active, o = []; for (let y = 0; y < b.length; y++) o.push(b.getLine(y).translateToString(true)); return o.join('\\n').trimEnd() }`,
    )
  const marked = () => A.ev(`() => ${term}.getSelection()`),
    clip = () => A.val('paste', true),
    way = async w => {
      await A.val('settings', { terminalKeys: w })
      await until(async () => (await A.val('state')).settings.terminalKeys === w, w)
      await sleep(300)
    },
    win = () => x('getactivewindow')
  /** Where on the screen of the window the n-th letter after the start of `t` is, in the last line that shows it. */
  const spot = (t, n = 0) =>
    A.ev(
      `(t, n) => { const x = ${term}, b = x.buffer.active, r = x.element.querySelector('.xterm-screen').getBoundingClientRect(); for (let y = x.rows - 1; y >= 0; y--) { const c = b.getLine(b.viewportY + y)?.translateToString(true).lastIndexOf(t) ?? -1; if (c >= 0) return [r.x + (c + n + 0.5) * (r.width / x.cols), r.y + (y + 0.5) * (r.height / x.rows)].map(Math.round) } throw new Error('not on the screen: ' + t) }`,
      [t, n],
    )
  const move = (x1, y1) => x('mousemove', '--window', win(), String(x1), String(y1))
  /** Marks `t` by dragging. `end` = where the button is released instead. */
  const mark = async (t, end) => {
    move(...(await spot(t)))
    x('mousedown', '1')
    await sleep(60)
    const [a, b] = await spot(t, t.length)
    move(a - 3, b)
    await sleep(60)
    if (end) move(...end)
    await sleep(60)
    x('mouseup', '1')
    await sleep(250)
  }
  const click = async (button, t) => {
    move(...(await spot(t)))
    x('click', String(button))
    await sleep(400)
  }
  const run = async (c, seen) => {
    x('type', '--delay', '12', c)
    x('key', 'Return')
    await until(async () => (await text()).includes(seen), c)
    await sleep(150)
  }
  const line = async () =>
      (await text())
        .split('\n')
        .at(-1)
        .replace(/^.*?[$#>] ?/, ''),
    empty = async () => {
      x('key', 'ctrl+u')
      await until(async () => (await line()) === '', 'riga vuota')
    }
  /** Something that only ends with Ctrl+C: is it still running? */
  const busy = async () => {
    x('type', '--delay', '12', 'sleep 50; echo finito')
    x('key', 'Return')
    await sleep(500)
  }
  const stopped = async () => /\^C[\s\S]*[$#>] ?$/.test((await text()).slice(-60))

  await until(() => A.has('Benvenuto'), 'avvio', 30000)
  await A.val('create', PW)
  await A.click('Terminale locale')
  await until(async () => /[$#>] ?$/.test((await text()).trimEnd()), 'prompt')
  x('windowactivate', '--sync', x('search', '--name', '^Plancia$').split('\n').at(-1))
  move(700, 500)
  x('click', '1')
  await sleep(300)
  await run("PS1='$ '; clear; echo alfa-beta gamma-delta https://esempio.test/pagina", '\n$')

  // As it has always been.
  assert.equal((await A.val('state')).settings.terminalKeys, 'mobaxterm')
  await mark('alfa-beta')
  await until(async () => (await clip()) === 'alfa-beta', 'copiato selezionando')
  await click(3, 'gamma')
  await until(async () => (await line()) === 'alfa-beta', 'incollato col destro')
  assert(!(await A.has('Seleziona tutto')))
  await empty()
  await mark('gamma-delta', [600, 20])
  // Up there the selection has grown: whatever is marked now is copied.
  await until(async () => (await clip()) === (await marked()).replace(/\r/g, ''), 'rilasciato fuori dal terminale')
  assert.notEqual(await clip(), 'alfa-beta')
  await busy()
  await mark('alfa-beta')
  x('key', 'ctrl+c')
  await until(stopped, 'Ctrl+C interrompe')
  ok('come MobaXterm: selezionare copia, il destro incolla, Ctrl+C interrompe')

  await way('windows')
  await run('clear; echo alfa-beta gamma-delta', '\n$')
  await A.val('copy', 'prima')
  await mark('alfa-beta')
  assert.equal(await clip(), 'prima')
  await busy()
  await mark('alfa-beta')
  x('keydown', 'ctrl')
  x('keydown', 'c')
  await sleep(1200)
  x('keyup', 'c')
  x('keyup', 'ctrl')
  await until(() => A.has('Copiato'), 'detto')
  assert.equal(await clip(), 'alfa-beta')
  assert.equal(await marked(), '')
  assert(!(await stopped()), 'Ctrl+C held down must not interrupt')
  x('key', 'ctrl+c')
  await until(stopped, 'senza selezione interrompe')
  x('key', 'ctrl+v')
  await until(async () => (await line()) === 'alfa-beta', 'Ctrl+V')
  await empty()
  await mark('gamma-delta')
  await click(3, 'alfa')
  assert.deepEqual([await clip(), await marked(), await line()], ['gamma-delta', '', ''])
  await click(3, 'alfa')
  await until(async () => (await line()) === 'gamma-delta', 'il destro incolla')
  await empty()
  ok('come Windows: Ctrl+C e il destro copiano la selezione, senza fanno il loro lavoro')

  await way('linux')
  await run('clear; echo alfa-beta gamma-delta https://esempio.test/pagina', '\n$')
  await A.val('copy', 'prima')
  await mark('alfa-beta')
  assert.equal(await clip(), 'prima')
  await click(2, 'gamma')
  await until(async () => (await line()) === 'alfa-beta', 'il centrale incolla la selezione')
  await sleep(500)
  assert.equal(await line(), 'alfa-beta')
  await empty()
  const menu = () =>
    A.ev(
      '() => [...document.querySelectorAll(".menu button")].map(b => b.innerText.split("\\n")[0] + (b.disabled ? " -" : ""))',
    )
  const choose = async t => {
    const at = await A.ev(
      '(t) => { const r = [...document.querySelectorAll(".menu button")].find(b => b.innerText.startsWith(t)).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2].map(Math.round) }',
      [t],
    )
    move(...at)
    x('click', '1')
    await sleep(400)
  }
  await mark('gamma-delta')
  await click(3, 'alfa')
  assert.deepEqual(await menu(), ['Copia', 'Incolla', 'Seleziona tutto', 'Cerca nel terminale'])
  shot('copia-menu')
  await choose('Copia')
  assert.equal(await clip(), 'gamma-delta')
  // And the keyboard is in the terminal again.
  await click(1, 'alfa')
  await click(3, 'alfa')
  assert.equal((await menu())[0], 'Copia -')
  await choose('Incolla')
  await until(async () => (await line()) === 'gamma-delta', 'incollato dal menu')
  x('type', 'ancora')
  await until(async () => (await line()) === 'gamma-deltaancora', 'si continua a scrivere')
  await empty()
  await click(3, 'esempio')
  assert((await menu()).includes('Copia il link'), (await menu()).join())
  await choose('Copia il link')
  assert.equal(await clip(), 'https://esempio.test/pagina')
  await click(3, 'alfa')
  x('key', 'Escape')
  await sleep(300)
  assert.deepEqual(await menu(), [])
  await busy()
  await mark('alfa-beta')
  x('key', 'ctrl+c')
  await until(stopped, 'Ctrl+C interrompe sempre')
  ok('come Linux: menu col destro, il centrale incolla la selezione, Ctrl+C interrompe')

  // A program that follows the mouse gets the left button, and the others only if Plancia doesn't need them.
  await run("stty lnext undef; clear; printf 'inizio\\n\\033[?1000h\\033[?1006h'; cat -v", 'inizio')
  await click(1, 'inizio')
  await until(async () => /\[<0;/.test(await text()), 'il sinistro arriva')
  await click(3, 'inizio')
  x('key', 'Escape')
  await A.val('copy', 'centro')
  await click(2, 'inizio')
  await sleep(300)
  assert(!/\[<[12];/.test(await text()), await text())
  x('key', 'ctrl+v')
  await until(async () => (await text()).includes('^V'), 'Ctrl+V al programma')
  await way('mobaxterm')
  await click(3, 'inizio')
  await until(async () => /\[<2;/.test(await text()), 'come prima')
  ok('i programmi che seguono il mouse')
  x('key', 'ctrl+c')

  await A.click('Impostazioni')
  await A.click('Sessioni')
  await until(() => A.has('Copia e incolla'), 'impostazioni')
  await A.ev(
    '() => [...document.querySelectorAll("label")].find(l => l.innerText.startsWith("Copia e incolla")).scrollIntoView({ block: "center" })',
  )
  await A.ev(
    '() => { const s = [...document.querySelectorAll("label")].find(l => l.innerText.startsWith("Copia e incolla")).querySelector("select"); s.value = "linux"; s.dispatchEvent(new Event("change", { bubbles: true })) }',
  )
  await until(() => A.has('Il tasto destro apre un menu'), 'spiegazione')
  assert.equal((await A.val('state')).settings.terminalKeys, 'linux')
  await sleep(1500)
  shot('copia-impostazioni')
  ok('si sceglie nelle impostazioni')
  console.log('Tutto bene')
})()
  .catch(e => {
    console.error(e)
    try {
      shot('errore-copia')
    } catch {}
    process.exitCode = 1
  })
  .finally(() => {
    for (const k of kids) k.kill('SIGKILL')
    fs.rmSync(T, { recursive: true, force: true })
  })
