// A server's panels (Proxmox, containers, disks), snapshot before a command, terminal in the containers, tmux, turning
// on from the network and Windows Hello, in the real window. The server is an sshd on this PC with the fake programs of
// fakes.cjs. TMUX_USR = "usr" folder with tmux, if it isn't installed here. Linux only.
const {
    launch,
    T,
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
  } = require('./rust-base.cjs'),
  { fakes } = require('./fakes.cjs')
;(async () => {
  let code = 0
  try {
    const F = fakes(T),
      M = process.env.TMUX_USR,
      me = os.userInfo().username
    execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', T + '/host'])
    execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', T + '/id'])
    fs.writeFileSync(F.bin + '/wakeonlan', `#!/bin/sh\necho "$1" >> ${T}/sveglia\n`, { mode: 0o755 })
    // Like a real server: "sh" reads the script from the standard input, the rest runs as it is.
    fs.writeFileSync(
      T + '/entra',
      `#!/bin/sh\nexport PATH=${F.bin}:${M ? M + '/bin:' : ''}$PATH ${M ? `LD_LIBRARY_PATH=${M}/lib/x86_64-linux-gnu` : ''} TMUX_TMPDIR=${T} SHELL=${T}/guscio\ncase "$SSH_ORIGINAL_COMMAND" in "") exec ${T}/guscio;; sh) sed 's#/etc/pve/local#${F.local}#g' | sh;; *) exec sh -c "$SSH_ORIGINAL_COMMAND";; esac\n`,
      { mode: 0o755 },
    )
    fs.writeFileSync(T + '/rc', "PS1='root@ufficio:~# '\n")
    fs.writeFileSync(T + '/guscio', `#!/bin/sh\nexec bash --noprofile --rcfile ${T}/rc -i\n`, { mode: 0o755 })
    fs.writeFileSync(
      T + '/sshd',
      `Port 22952\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/id.pub\nPasswordAuthentication no\nUsePAM no\nPidFile none\nStrictModes no\nMaxStartups 50\nForceCommand ${T}/entra\n`,
    )
    const sshd = () => run('/usr/sbin/sshd', ['-D', '-e', '-f', T + '/sshd'])
    sshd()
    await sleep(500)
    const P = await launch({ PLANCIA_HELLO: T + '/hello' }),
      { ev, val, err, has, click, fill, open } = P
    fs.writeFileSync(T + '/hello', 'chiave uno')
    await until(() => Promise.race([has('Benvenuto in Plancia'), sleep(400)]), 'avvio', 30000)
    await val('create', 'password-di-prova')
    await until(() => has('Non hai ancora server.'), 'archivio')
    // The key comes in as the user would do it, from a MobaXterm export.
    fs.writeFileSync(
      T + '/m.mxtsessions',
      `[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\npve=#109#0%127.0.0.1%22952%${me}%%-1%-1%%%%%0%0%0%${T}/id%%-1#x\r\n`,
    )
    await val('testImport', T + '/m.mxtsessions')
    const st = () => val('state'),
      keyId = (await st()).sessions[0].keyId
    const add = o =>
      val('sessionSave', {
        kind: 'ssh',
        auth: 'key',
        keyId,
        folder: '',
        port: 22952,
        user: me,
        host: '127.0.0.1',
        ...o,
      })
    await add({ name: 'riprende', tmux: true })
    await add({
      name: 'nas',
      host: '10.255.0.9',
      mac: 'AA-BB-CC-DD-EE-01',
      jumpId: (await st()).sessions.find(s => s.name === 'pve').id,
    })
    assert.equal((await st()).sessions.find(s => s.name === 'nas').mac, 'aa:bb:cc:dd:ee:01')
    assert.match(
      await err('sessionSave', {
        kind: 'ssh',
        name: 'x',
        host: 'x',
        port: 22,
        folder: '',
        auth: 'password',
        mac: 'boh',
      }),
      /MAC non valido/,
    )
    ok('indirizzo MAC controllato')
    const tabs = () => ev('() => Object.keys(window.__terms)'),
      text = id =>
        ev(
          'i => { const b = window.__terms[i].buffer.active, o = []; for (let y = 0; y < b.length; y++) o.push(b.getLine(y).translateToString(true)); return o.join("\\n").trimEnd() }',
          [id],
        ),
      say = (id, t) => val('write', id, t + '\r'),
      rows = () => F.db().calls,
      part = t =>
        until(
          () =>
            ev(
              't => { const b = [...document.querySelectorAll(".dash [role=tab]")].find(b => b.innerText.trim() === t); b?.click(); return !!b }',
              [t],
            ),
          'linguetta ' + t,
        )
    await open('pve')
    await click('Mi fido, continua')
    const a = await until(async () => (await tabs())[0], 'scheda')
    await until(async () => /# ?$/.test(await text(a)), 'prompt')
    await until(() => has('Rete'), 'barra')

    // --- Proxmox
    await click('Dashboard')
    await part('Proxmox')
    await until(() => has('2 accese su 4'), 'macchine')
    assert(await has('Lo spazio dei dischi virtuali sta finendo'))
    await sleep(600)
    shot('q-proxmox')
    await click('Accendi wiki')
    await until(() => has('3 accese su 4'), 'accesa')
    assert(rows().includes('pvesh create /nodes/pve/lxc/202/status/start'))
    await click('Spegni wiki')
    await until(() => has('Spegnere CT 202 (wiki)?'), 'conferma')
    await sleep(500)
    shot('q-conferma')
    await click('Annulla')
    await sleep(400)
    assert(!rows().some(c => /shutdown/.test(c)))
    await click('Spegni wiki')
    await click('Spegni')
    await until(() => has('2 accese su 4'), 'spenta')
    ok('Proxmox: accendi, spegni con conferma, annulla')
    await click('Snapshot di ufficio')
    await until(() => has('prima-aggiornamento'), 'snapshot')
    await fill('Nome dello snapshot', 'rotto')
    await click('Crea snapshot')
    await until(() => has('snapshot feature is not available'), 'errore del lavoro')
    await fill('Nome dello snapshot', 'prova-1')
    await fill('Descrizione', "l'aggiornamento")
    await click('Crea snapshot')
    await until(() => has('prova-1'), 'creato')
    assert.equal(F.db().snaps[201].at(-1).description, "l'aggiornamento")
    await sleep(500)
    shot('q-snapshot')
    await click('Elimina prova-1')
    await click('Elimina')
    await until(async () => F.db().snaps[201].length === 2, 'eliminato')
    const log = (await val('audit')).rows.filter(r => r.client === 'utente').map(r => r.action)
    assert(
      log.includes('Proxmox: start CT 202 (wiki)') &&
        log.includes('Proxmox: snapshot rotto di CT 201 (ufficio)') &&
        log.includes('Proxmox: snapshot rotto di CT 201 (ufficio): non riuscito') &&
        !log.includes('Proxmox: snapshot prova-1 di CT 201 (ufficio): non riuscito'),
      log.join('\n'),
    )
    ok('snapshot: errore riconosciuto, crea, elimina, tutto nel registro')
    // What is approved must be what runs.
    assert.match(await err('act', a, { cmd: 'echo a', script: 'rm -rf x', log: 'x' }), /non valid/i)
    assert.match(await err('act', a, { cmd: 'echo a‮', script: 'echo a‮', log: 'x' }), /non valid/i)
    assert.match(await err('act', a, { cmd: 'docker stop web', log: 'x' }), /non valid/i)
    ok('solo le azioni conosciute, e quelle che fermano qualcosa si chiedono sempre')

    // --- containers and disks
    await part('Container')
    await until(() => has('2 attivi su 3'), 'container')
    await until(() => has('61.5MiB'), 'consumi')
    await sleep(300)
    shot('q-container')
    await click('Avvia blog')
    await until(() => has('3 attivi su 3'), 'avviato')
    await click('Ferma blog')
    await until(() => has('Fermare blog?'), 'conferma')
    await click('Ferma')
    await until(() => has('2 attivi su 3'), 'fermato')
    await click('Log di caddy')
    await until(() => has('caddy riga 59'), 'log')
    await sleep(300)
    shot('q-log')
    await click('Indietro')
    await part('Dischi')
    await until(() => has('8 settori in attesa'), 'dischi')
    assert((await has('In salute')) && (await has('ZFS dati')) && (await has('pve/data')))
    await sleep(400)
    shot('q-dischi')
    await val('settings', { theme: 'chiaro' })
    await sleep(500)
    shot('q-dischi-chiaro')
    await part('Proxmox')
    await until(() => has('2 accese su 4'), 'macchine')
    await click('Snapshot di ufficio')
    await sleep(700)
    shot('q-proxmox-chiaro')
    await val('settings', { theme: 'scuro' })
    ok('container, log e salute dei dischi')
    {
      const w = x('search', '--onlyvisible', '--name', '^Plancia$').split('\n').at(-1)
      x('windowsize', w, '820', '640')
      await sleep(900)
      shot('q-stretta')
      assert.deepEqual(
        await ev(
          '() => [...document.querySelectorAll(".dash-body *")].filter(e => e.getBoundingClientRect().right > document.querySelector(".dash-body").getBoundingClientRect().right + 1).slice(0, 3).map(e => e.outerHTML.slice(0, 90))',
        ),
        [],
      )
      x('windowsize', w, '1400', '860')
      await sleep(500)
    }
    await part('Container')
    await until(() => has('2 attivi su 3'), 'container')
    await click('Terminale dentro db')
    const b = await until(async () => (await tabs())[1], 'scheda nuova')
    await until(async () => (await text(b)).includes('dentro db#'), 'dentro il container')
    await sleep(400)
    shot('q-dentro')
    assert(
      await ev(
        '() => !document.querySelector(".dash") && ![...document.querySelectorAll("button.chip")].some(b => b.offsetParent && b.innerText.trim() === "File")',
      ),
      'dentro un container niente file',
    )
    await say(b, 'exit')
    await until(async () => has('Sessione terminata'), 'fine')
    await click('Chiudi scheda')
    ok('terminale dentro un container')

    // --- snapshot before a command
    await val('snippetSave', { name: 'Aggiorna tutto', command: 'rm -rf /tmp/plancia-non-esiste' })
    const pal = async t => {
      await ev('() => { document.querySelector(".omni").click() }')
      await until(
        () =>
          ev(
            't => { const i = document.querySelector(".palette input"); if (!i) return false; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, t); i.dispatchEvent(new Event("input", { bubbles: true })); return true }',
            [t],
          ),
        'ricerca rapida',
      )
      await sleep(300)
      await ev('() => { document.querySelector(".palette button").click() }')
    }
    await pal('Aggiorna tutto')
    await until(
      () =>
        ev(
          '() => { const b = [...document.querySelectorAll(".trow .hit, .trow button")].find(b => b.innerText.includes("Aggiorna tutto")); b?.click(); return !!b }',
        ),
      'comando',
    )
    await click('Fai prima uno snapshot')
    await until(() => ev('() => !!document.querySelector(".snap1 select")'), 'macchine')
    assert.equal(
      await ev('() => document.querySelector(".snap1 select").value'),
      '-1',
      "nome diverso: sceglie l'utente",
    )
    await ev(
      '() => { const s = document.querySelector(".snap1 select"); s.value = [...s.options].find(o => o.text.includes("ufficio")).value; s.dispatchEvent(new Event("change", { bubbles: true })) }',
    )
    await sleep(400)
    shot('q-prima')
    await click('Crea snapshot')
    await until(() => F.db().snaps[201].some(s => /^plancia-/.test(s.name)), 'snapshot fatto')
    await until(() => has('controllalo tu e metti la spunta a mano'), 'avviso')
    assert.equal(
      await ev(
        '() => document.querySelector(".modal input[type=checkbox], [role=dialog] input[type=checkbox]").checked',
      ),
      false,
    )
    ok("snapshot prima di un comando rischioso: se lo conferma lo stesso server, la spunta resta all'utente")
    await ev('() => dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))')
    await sleep(300)

    // --- turning on from the network, from the bridge server
    {
      const id = (await st()).sessions.find(s => s.name === 'nas').id
      await pal('Accendi nas')
      await until(() => fs.existsSync(T + '/sveglia'), 'segnale')
      assert.equal(fs.readFileSync(T + '/sveglia', 'utf8'), 'aa:bb:cc:dd:ee:01\n')
      await until(() => has('Segnale di accensione mandato a nas'), 'avviso')
      ok('accensione dalla rete attraverso il server ponte')
    }

    // --- tmux
    if (
      M ||
      (() => {
        try {
          execFileSync('tmux', ['-V'])
          return true
        } catch {
          return false
        }
      })()
    ) {
      const was = await tabs()
      await open('riprende')
      const t = await until(async () => (await tabs()).find(i => !was.includes(i)), 'scheda tmux')
      await until(async () => /# ?$/.test(await text(t)), 'prompt in tmux')
      await say(t, 'export RESTA=qui$((40+2))')
      await sleep(500)
      for (const l of execFileSync('pgrep', ['-f', '^sshd: ' + me + '( |@|$)'], { encoding: 'utf8' })
        .trim()
        .split('\n')) {
        try {
          if (
            fs
              .readFileSync(`/proc/${fs.readFileSync(`/proc/${l}/stat`, 'utf8').split(' ')[3]}/cmdline`, 'utf8')
              .includes(T)
          )
            process.kill(Number(l))
        } catch {}
      }
      await until(() => has('Ricollega'), 'linea caduta')
      shot('q-caduta')
      await ev(
        '() => [...document.querySelectorAll("button")].filter(b => b.offsetParent && b.innerText.trim() === "Ricollega").at(-1).click()',
      )
      await sleep(2500)
      await say(t, 'echo "[$RESTA]"')
      await until(async () => (await text(t)).includes('[qui42]'), 'ripresa')
      shot('q-ripresa')
      ok('tmux: la linea cade, si ricollega e ritrova tutto')
    } else console.log('  --  tmux non provato: manca')

    // --- Windows Hello (fake)
    assert.equal((await st()).hello, 'spento')
    await val('helloSet', true)
    assert.equal((await st()).hello, 'acceso')
    assert(!fs.readFileSync(T + '/dati/sblocco-hello.json', 'utf8').includes('password'))
    await val('lock')
    await until(() => has('Usa Windows Hello'), 'blocco')
    await sleep(500)
    shot('q-hello')
    assert.equal((await st()).status, 'bloccato', 'dopo un blocco voluto non si apre da sola')
    fs.writeFileSync(T + '/hello', 'annulla')
    await click('Usa Windows Hello')
    await sleep(500)
    assert.equal((await st()).status, 'bloccato')
    fs.writeFileSync(T + '/hello', 'chiave uno')
    await click('Usa Windows Hello')
    await until(async () => (await st()).status === 'aperto', 'aperta con Hello')
    ok('Windows Hello: accende, annulla, apre')
    await val('password', 'password-di-prova', 'password-nuova-1')
    assert.equal((await st()).hello, 'acceso')
    await val('lock')
    await click('Usa Windows Hello')
    await until(async () => (await st()).status === 'aperto', 'aperta dopo il cambio')
    await val('lock')
    assert.match(await err('unlock', 'password-di-prova'), /errata/)
    await val('unlock', 'password-nuova-1')
    ok('cambio password: Hello segue la nuova')
    fs.writeFileSync(T + '/hello', 'persa')
    await val('lock')
    await until(() => has('Usa Windows Hello'), 'blocco')
    await click('Usa Windows Hello')
    await until(() => has('Windows Hello è cambiato'), 'chiave persa')
    await val('unlock', 'password-nuova-1')
    assert.equal((await st()).hello, 'spento')
    ok('Hello cambiato: torna la password')
  } catch (e) {
    console.error('FALLITO', e)
    shot('q-errore')
    code = 1
  }
  try {
    execFileSync('tmux', ['-L', 'plancia', 'kill-server'], {
      env: {
        ...process.env,
        TMUX_TMPDIR: T,
        ...(process.env.TMUX_USR
          ? {
              PATH: process.env.TMUX_USR + '/bin:' + process.env.PATH,
              LD_LIBRARY_PATH: process.env.TMUX_USR + '/lib/x86_64-linux-gnu',
            }
          : {}),
      },
      stdio: 'ignore',
    })
  } catch {} // the tmux server outlives everything else
  for (const k of kids) k.kill('SIGKILL')
  await sleep(300)
  try {
    execFileSync('pkill', ['-f', T])
  } catch {}
  fs.rmSync(T, { recursive: true, force: true })
  process.exit(code)
})()
