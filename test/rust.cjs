// Tests the Rust version. Linux: WebKitGTK window under Xvfb, real keyboard with xdotool, the system's xrdp. Windows:
// WebView2, PowerShell, RDP with NLA towards the same PC (RDP_USER, RDP_PASS).
const {
  launch,
  T,
  SHOTS,
  D,
  WIN,
  kids,
  sleep,
  ok,
  run,
  x,
  shot,
  until,
  execFileSync,
  fs,
  os,
  path,
  assert,
  Server,
  utils,
} = require('./rust-base.cjs')
;(async () => {
  let code = 0
  try {
    const fake = new Server({ hostKeys: [utils.generateKeyPairSync('ed25519').private] }, c => {
      c.on('error', () => {})
      c.on('authentication', x => {
        if (x.method === 'password')
          return x.username === 'pw' && x.password === 'giusta' ? x.accept() : x.reject(['password'])
        if (x.method === 'keyboard-interactive' && x.username === 'due')
          return x.prompt(
            [
              { prompt: 'Password: ', echo: false },
              { prompt: 'Codice: ', echo: true },
            ],
            a => (a[0] === 'giusta' && a[1] === '123456' ? x.accept() : x.reject(['keyboard-interactive'])),
          )
        x.reject(x.username === 'due' ? ['keyboard-interactive'] : ['password'])
      })
      c.on('session', a => {
        const s = a()
        s.on('pty', f => f && f())
        s.on('window-change', f => f && f())
        s.on('shell', f => {
          f().write('FINTO$ ')
        })
      })
    })
    await new Promise(r => fake.listen(22933, '127.0.0.1', r))
    const P = await launch(),
      { app, t0, ev, val, err, has, click, fill, open, screen } = P

    await until(() => Promise.race([has('Benvenuto in Plancia'), sleep(400)]), 'prima schermata', 30000)
    ok(`avvio in ${Date.now() - t0} ms`)
    shot('01-benvenuto')
    assert.match(await err('sessionSave', {}), /bloccata/)
    ok("bloccata: l'interfaccia non può chiamare il resto")
    await fill('Password principale', 'password-di-prova')
    await fill('Ripeti la password', 'password-di-prova')
    await click('Crea archivio')
    await until(() => has('Non hai ancora server.'), 'archivio')
    ok('archivio creato')
    const add = o =>
      val('sessionSave', {
        kind: 'ssh',
        auth: 'password',
        folder: '',
        port: 22,
        user: os.userInfo().username,
        host: '127.0.0.1',
        ...o,
      })
    await add({ name: 'Finto', port: 22933, user: 'pw', password: 'giusta', folder: 'Lavoro/Italia' })
    await add({ name: 'Due', port: 22933, user: 'due', password: 'giusta' })
    await add({ name: 'Chiede', port: 22933, user: 'pw' })
    await add({ name: 'Spento', port: 22999, user: 'x' })
    const st = await val('state')
    assert.deepEqual(st.groups, ['Lavoro/Italia'])
    assert(!JSON.stringify(st).includes('giusta'))
    assert(!fs.readFileSync(T + '/dati/archivio.plancia', 'utf8').includes('Finto'))
    ok("sessioni e gruppi, segreti mai verso l'interfaccia")
    await val('groupSave', 'Lavoro', 'Ufficio')
    assert.deepEqual((await val('state')).groups, ['Ufficio/Italia', 'Ufficio'].sort())
    await val('groupSave', 'Ufficio', 'Ufficio', 'verde')
    assert.match(await err('groupSave', 'Ufficio', 'Ufficio', 'x"'), /non valido/i)
    await val('groupSave', 'Ufficio', 'Sede')
    assert.deepEqual((await val('state')).colors, { Sede: 'verde' })
    assert(await ev('() => document.querySelectorAll(".node.hue").length > 1'))
    await val('groupSave', 'Sede', 'Ufficio', '')
    assert.deepEqual((await val('state')).colors, {})
    await val('groupSave', 'Ufficio', 'Ufficio', 'blu')
    ok('colori dei gruppi: si ereditano e seguono il gruppo')
    ok('gruppo rinominato')
    await open('Finto')
    await until(() => has('Prima connessione a 127.0.0.1:22933'), 'impronta')
    shot('02-impronta')
    await click('Mi fido, continua')
    await until(async () => (await screen()).includes('FINTO$'), 'shell')
    ok('password e identità del server')
    await open('Chiede')
    await until(() => has('già salvato come "Ufficio / Italia / Finto"'), 'stesso server in un altro gruppo')
    await sleep(500)
    shot('02b-gemello')
    await click('Mi fido, continua')
    await fill('Password', 'giusta')
    await click('Accedi')
    await until(async () => (await screen()).split('FINTO$').length === 3, 'password chiesta')
    ok('password chiesta al momento')
    await open('Due')
    await fill('Password', 'giusta')
    await fill('Codice', '123456')
    await click('Accedi')
    await until(async () => (await screen()).split('FINTO$').length === 4, '2FA')
    ok('accesso con codice')
    await open('Spento')
    await until(() => has('rifiuta la connessione'), 'errore chiaro')
    ok('server spento: messaggio chiaro')

    let win
    if (WIN) {
      await click('Terminale locale')
      await until(async () => /PS .*>/.test(await screen()), 'PowerShell', 60000)
      const id = await ev('() => Object.keys(window.__terms).at(-1)'),
        say = t => val('write', id, t + '\r')
      await say('Write-Output ("som" + "ma" + (20+22) + " perché")')
      await until(async () => (await screen()).includes('somma42 perché'), 'uscita di PowerShell')
      ok('PowerShell in scheda')
      await say('exit')
      await until(() => has('Terminato'), 'chiusura')
      ok('fine del programma riconosciuta')
    } else {
      // Local terminal with a real keyboard: accents, window, a lot of text.
      await click('Terminale locale')
      await until(async () => /[$#>] ?$/.test(await screen()), 'prompt locale')
      win = x('search', '--onlyvisible', '--name', '^Plancia$').split('\n').at(-1)
      x('windowactivate', '--sync', win)
      await sleep(400)
      x('type', '--delay', '15', 'echo "som"$((40+2)) perché; stty size')
      x('key', 'Return')
      await until(async () => /som42 perché\n\d+ \d+/.test(await screen()), 'tastiera')
      ok('terminale locale, tastiera vera con accenti')
      // Faster than any finger, as a program that types passwords does: every character is a key of its own.
      const line = 'abcdefghijklmnopqrstuvwxyz0123456789'.repeat(2)
      for (let n = 0; n < 5; n++) {
        await ev('t => { const e = Object.values(window.__terms).at(-1); for (const c of t) e.input(c) }', [
          `echo ${n}${line}\r`,
        ])
        await until(async () => (await screen()).includes(`\n${n}${line}`), 'in ordine, riga ' + n, 5000)
      }
      ok('tasti in ordine anche se velocissimi')
      shot('03-terminale')
      x('type', 'seq 1 300000 | tail -c 1900000; echo FINE$((1+1))')
      x('key', 'Return')
      const t1 = Date.now()
      await until(async () => (await screen()).includes('\nFINE2'), 'molto testo', 60000)
      ok(`300.000 righe in ${Date.now() - t1} ms`)
      shot('04-molto-testo')
      x('type', 'exit')
      x('key', 'Return')
      await until(() => has('Terminato'), 'chiusura')
      ok('fine del programma riconosciuta')
    }

    if (process.env.RDP !== '0') {
      await val('sessionSave', {
        kind: 'rdp',
        name: 'Scrivania',
        folder: '',
        host: '127.0.0.1',
        port: 3389,
        user: process.env.RDP_USER || 'nessuno',
        password: process.env.RDP_PASS || 'x',
      })
      await open('Scrivania')
      const id = (await val('state')).sessions.find(s => s.name === 'Scrivania').id,
        W = 'desk-' + id
      await until(() => has('Prima connessione a 127.0.0.1:3389', W), 'certificato RDP', 30000)
      shot('05-certificato')
      await click('Mi fido, continua', W)
      if (!WIN) {
        await until(() => has('Collegarsi a Scrivania senza NLA?', W), 'avviso senza NLA')
        await click('Continua lo stesso', W)
        ok('xrdp senza NLA: avvisa prima di mandare la password')
      }
      const px = await until(
        () =>
          ev(
            '() => { const e = document.querySelector("iron-remote-desktop"), c = (e?.shadowRoot ?? e)?.querySelector("canvas"); return c && c.width > 300 && document.querySelector(".rdp-inline button:not([disabled])") ? [c.width, c.height] : null }',
            [],
            W,
          ),
        'desktop remoto',
        40000,
      )
      await sleep(2500)
      shot('06-rdp')
      ok('RDP in finestra propria: ' + px.join(' × '))
      assert.match(
        await ev('async () => (await window.plancia.call("sessionDelete", "x")).error', [], W),
        /Non consentito/,
      )
      ok('la finestra RDP non può usare altri comandi')
      await val('deskOpen', id)
      await ev('i => { window.plancia.call("deskCommand", i, "chiudi") }', [id], W).catch(() => {})
      await until(async () => !(await val('state')).desks.length, 'finestra chiusa')
      ok('finestra RDP chiusa')
    }
    if (WIN)
      console.log(
        '  memoria totale:',
        execFileSync(
          'powershell',
          [
            '-NoProfile',
            '-Command',
            `$a=Get-CimInstance Win32_Process; $q=@(${app.pid}); $all=@(); while($q){ $all+=$q; $q=@($a | Where-Object { $q -contains $_.ParentProcessId } | ForEach-Object ProcessId) }; [int]((Get-Process -Id $all -ErrorAction SilentlyContinue | Measure-Object PrivateMemorySize64 -Sum).Sum/1MB)`,
          ],
          { encoding: 'utf8' },
        ).trim(),
        'MB',
      )
    const mem = pid => {
      let kb = 0
      for (const p of [
        pid,
        ...execFileSync('ps', ['-eo', 'pid,ppid'], { encoding: 'utf8' })
          .split('\n')
          .map(l => l.trim().split(/\s+/).map(Number))
          .filter(l => l[1] === pid)
          .map(l => l[0]),
      ])
        try {
          kb += Number(/^Pss:\s+(\d+)/m.exec(fs.readFileSync(`/proc/${p}/smaps_rollup`, 'utf8'))?.[1] ?? 0)
        } catch {}
      return Math.round(kb / 1024)
    }
    if (!WIN)
      try {
        console.log('  memoria totale:', mem(app.pid), 'MB')
      } catch (e) {
        console.log('  memoria non letta:', e.message)
      }
    await val('lock')
    await until(() => has('Plancia è bloccata'), 'blocco')
    assert.match(await err('groupSave', '', 'x'), /bloccata/)
    ok('blocco')
    await fill('Password principale', 'password-di-prova')
    await ev('() => document.querySelector("form")?.requestSubmit()')
    await until(async () => (await val('state')).status === 'aperto', 'sblocco')
    ok('sblocco')
    if (!WIN) x('windowclose', win)
    else execFileSync('powershell', ['-NoProfile', '-Command', `[void](Get-Process -Id ${app.pid}).CloseMainWindow()`])
    await until(() => P.gone, 'chiusura', 8000)
    ok('chiusura pulita')
  } catch (e) {
    code = 1
    console.error('FALLITO', e)
    shot('errore')
  }
  for (const k of kids.reverse()) k.kill()
  await sleep(300)
  if (!code || !process.env.SHOTS) fs.rmSync(T, { recursive: true, force: true })
  process.exit(code)
})()
