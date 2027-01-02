// What is copied in one vault is pasted in another, in the real windows and from a real server. Linux only.
// Usage: node test/rust-neighbours.cjs
const { launch, T, kids, sleep, run, until, shot, ok, fs, path, os, execFileSync, assert } = require('./rust-base.cjs')
const crypto = require('crypto'),
  env = { HOME: path.join(T, 'casa') },
  PW = 'password-di-prova',
  PORT = 22961,
  F = path.join(T, 'server'),
  me = os.userInfo().username,
  items = (...l) => l.map(p => ({ path: p, dir: fs.statSync(p).isDirectory() })),
  hash = f => crypto.createHash('sha256').update(fs.readFileSync(f)).digest('hex'),
  /** Everything below a folder: path, permissions, time and content. */
  tree = d =>
    fs
      .readdirSync(d, { recursive: true })
      .sort()
      .map(n => {
        const s = fs.statSync(path.join(d, n))
        return [
          n,
          s.mode & 0o777,
          s.isDirectory() ? 0 : Math.floor(s.mtimeMs / 1000),
          s.isFile() && hash(path.join(d, n)),
        ]
      }),
  litter = () => fs.readdirSync(F, { recursive: true }).filter(n => /\.(parziale|prima)$/.test(n)),
  /** Entries of operations that aren't over. */
  noted = id => {
    const f = path.join(T, 'dati', id ? `archivi/${id}` : '', 'in-corso.json')
    return fs.existsSync(f) ? JSON.parse(fs.readFileSync(f)).length : 0
  }

;(async () => {
  let code = 0
  try {
    for (const d of ['lavoro/sito/vuota', 'privato', 'uguale']) fs.mkdirSync(path.join(F, d), { recursive: true })
    fs.writeFileSync(F + '/lavoro/sito/index', '<html>')
    fs.writeFileSync(F + '/lavoro/sito/chiave', 'segreta', { mode: 0o600 })
    fs.writeFileSync(F + '/lavoro/uno', '1111')
    fs.writeFileSync(F + '/lavoro/grande', crypto.randomBytes(400 << 20))
    fs.utimesSync(F + '/lavoro/sito/index', 1e9, 1e9)
    for (const k of ['host', 'id']) execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', `${T}/${k}`])
    fs.writeFileSync(
      T + '/sshd',
      `Port ${PORT}\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/id.pub\nPasswordAuthentication no\nUsePAM no\nPidFile none\nStrictModes no\nSubsystem sftp internal-sftp\nMaxStartups 50\n`,
    )
    run('/usr/sbin/sshd', ['-D', '-e', '-f', T + '/sshd'])
    fs.writeFileSync(
      T + '/m.mxtsessions',
      `[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nPonte=#109#0%127.0.0.1%${PORT}%${me}%%-1%-1%%%%%0%0%0%${T}/id%%-1#x\r\n`,
    )
    /** A vault with a session of files on the server, and its tab. */
    const ready = async (p, name) => {
      await p.val('testImport', T + '/m.mxtsessions')
      const { keyId } = (await p.val('state')).sessions[0],
        s = { folder: '', host: '127.0.0.1', port: PORT, user: me, auth: 'key', keyId, kind: 'sftp', name }
      return files(p, await p.val('sessionSave', s))
    }
    const files = async (p, id) => {
      const t = 'f-' + crypto.randomUUID(),
        there = () => p.ev('() => !!window.__r')
      await p.ev(
        '(t, id) => { window.__r = null; window.plancia.call("openFiles", t, id).then(r => { window.__r = r }); return 1 }',
        [t, id],
      )
      await until(async () => (await there()) || p.has('Mi fido, continua'), 'identità')
      if (!(await there())) await p.click('Mi fido, continua')
      const r = await until(() => p.ev('() => window.__r'), 'collegamento')
      if (r.error) throw new Error(r.error)
      return t
    }
    /** A command that takes longer than the harness waits. */
    let n = 0
    const long = async (p, ...a) => {
      const k = 'l' + ++n
      await p.ev('(k, a) => { window.plancia.call(...a).then(r => { window[k] = r }); return 1 }', [k, a])
      return async () => {
        const r = await until(() => p.ev('k => window[k] ?? null', [k]), a[0], 60000)
        if (r.error !== undefined) throw new Error(r.error)
        return r.value
      }
    }
    const asks = p => p.ev('() => document.querySelector(".modal.ask")?.innerText.replace(/\\s+/g, " ") ?? ""')

    const A = await launch(env)
    await until(() => A.has('Benvenuto'), 'avvio', 30000)
    await A.val('create', PW)
    await A.val('vaultAdd', 'Privato', 'verde')
    const id = (await A.val('state')).vaults.find(v => v.name === 'Privato').id
    // The one that opened by itself doesn't obey the tests.
    await until(() => execFileSync('pgrep', ['-f', `plancia --vault ${id}$`], { encoding: 'utf8' }), 'secondo')
    execFileSync('pkill', ['-KILL', '-f', `plancia --vault ${id}$`])
    await sleep(800)
    const B = await launch(env, ['--vault', id])
    await until(() => B.has('Nuovo archivio'), 'secondo avvio', 30000)
    await B.val('create', 'un-altra-password')
    for (const p of [A, B]) await p.val('settings', { lockMinutes: 0 })
    const a = await ready(A, 'web01'),
      b = await ready(B, 'nas')

    await A.val('sftpCopy', a, items(F + '/lavoro/sito', F + '/lavoro/uno'), false)
    let paste = await long(B, 'sftpPaste', b, F + '/privato')
    await until(() => B.has('Copiare da un altro archivio?'), 'domanda')
    await sleep(600)
    shot('q-fra-archivi')
    assert.match(await asks(B), /Principale Privato 2 elementi vanno in .*\/privato su «nas»/)
    // Nobody learns where it comes from before a yes, and not after it either.
    assert(!(await asks(B)).includes('lavoro'))
    await B.click('Annulla')
    assert.equal(await paste(), null)
    assert.deepEqual(fs.readdirSync(F + '/privato'), [])
    paste = await long(B, 'sftpPaste', b, F + '/privato')
    await B.click('Copia')
    const o = await paste()
    assert.deepEqual([o.done, o.names, o.skipped], [3, ['sito', 'uno'], []])
    assert.deepEqual(tree(F + '/privato/sito'), tree(F + '/lavoro/sito'))
    ok('copiato in un archivio, incollato nell’altro dopo una domanda: permessi, orari e cartelle vuote compresi')

    // The box: from now on nobody is asked about the vault, but still about names that are there.
    paste = await long(B, 'sftpPaste', b, F + '/privato')
    await until(() => B.has('Copiare da un altro archivio?'), 'domanda')
    await B.ev('() => document.querySelector(".modal.ask input[type=checkbox]").click()')
    await B.click('Copia')
    await until(() => B.has('Cartella 1 di 1'), 'esiste già')
    await B.click('Avanti')
    await until(() => B.has('File 1 di 1'), 'esiste già, file')
    await B.click('Avanti')
    assert.deepEqual((await paste()).names, ['sito (2)', 'uno (2)'])
    await A.val('sftpCopy', a, items(F + '/lavoro/sito/index'), false)
    paste = await long(B, 'sftpPaste', b, F + '/privato')
    assert.equal((await paste()).done, 1)
    assert.equal((await B.val('state')).settings.pasteFromVaults, true)
    assert(!(await A.val('state')).settings.pasteFromVaults)
    ok('la domanda si può togliere, per l’archivio in cui si incolla; i nomi già presenti si chiedono lo stesso')

    // The same path in both: what counts is what was copied last, whoever pastes.
    const same = F + '/uguale/x'
    fs.writeFileSync(same, 'di tutti e due')
    for (const [first, last, from] of [
      [A, B, 'B'],
      [B, A, 'A'],
    ]) {
      for (const p of [first, last]) {
        await p.val('sftpCopy', p === A ? a : b, items(same), false)
        await sleep(300)
      }
      const text = await asks(B),
        r = await (await long(B, 'sftpPaste', b, F + '/privato'))()
      assert.deepEqual([text, r.done], ['', 1], from)
      fs.rmSync(F + '/privato/x')
    }
    // With the question on again one can see where it comes from.
    await B.val('settings', { pasteFromVaults: false })
    paste = await long(B, 'sftpPaste', b, F + '/privato')
    await until(() => B.has('Copiare da un altro archivio?'), 'viene dall’altro')
    await B.click('Annulla')
    await paste()
    await B.val('sftpCopy', b, items(same), false)
    assert.equal((await (await long(B, 'sftpPaste', b, F + '/privato'))()).done, 1)
    fs.rmSync(F + '/privato/x')
    await B.val('settings', { pasteFromVaults: true })
    ok('lo stesso percorso in due archivi: vale l’ultimo copiato')

    // Locked while it is being fetched: it goes on. What was copied is forgotten all the same.
    await A.val('sftpCopy', a, items(F + '/lavoro/grande', F + '/lavoro/uno'), false)
    paste = await long(B, 'sftpPaste', b, F + '/uguale')
    await until(() => litter().length, 'in corso', 10000)
    await A.val('lock')
    assert.equal((await paste()).done, 2)
    assert.equal(hash(F + '/uguale/grande'), hash(F + '/lavoro/grande'))
    assert.match(await B.err('sftpPaste', b, F + '/uguale'), /«Principale» è bloccato/)
    await A.val('unlock', PW)
    assert.match(await B.err('sftpPaste', b, F + '/uguale'), /niente da incollare/)
    ok('bloccato a metà: la copia finisce, e poi non c’è più niente da incollare')

    // The tab it comes from closes, or the whole program ends: what was there stays, and nothing temporary.
    fs.writeFileSync(F + '/uguale/grande', 'di prima')
    for (const how of ['scheda', 'programma']) {
      const from =
        how === 'scheda' ? a : await files(A, (await A.val('state')).sessions.find(s => s.name === 'web01').id)
      await A.val('sftpCopy', from, items(F + '/lavoro/grande'), false)
      paste = await long(B, 'sftpPaste', b, F + '/uguale')
      await until(() => B.has('File 1 di 1'), 'esiste già')
      await B.ev('() => [...document.querySelectorAll(".clash .seg button")][1].click()')
      await sleep(200)
      await B.ev('() => document.querySelector(".clash footer button:last-child").click()')
      await until(() => litter().length, 'in corso', 10000)
      if (how === 'scheda') await A.val('close', from)
      else A.app.kill('SIGKILL')
      await assert.rejects(paste(), /non è più aperto/, how)
      assert.equal(fs.readFileSync(F + '/uguale/grande', 'utf8'), 'di prima')
      assert.deepEqual([litter(), noted(id)], [[], 0], how)
    }
    await until(() => A.gone, 'chiuso')
    assert.match(await B.err('sftpPaste', b, F + '/uguale'), /niente da incollare/)
    ok('l’altro archivio si chiude a metà: il file di prima resta, nessun avanzo')

    for (const f of ['log.txt', 'impostazioni.json']) {
      const at = path.join(T, 'dati/archivi', id, f)
      assert(!fs.existsSync(at) || !fs.readFileSync(at, 'utf8').includes('/lavoro'), f)
    }
    ok('di dove venivano i file qui non resta traccia')
    console.log('Tutto bene')
  } catch (e) {
    code = 1
    console.log('FALLITO', e.stack)
    shot('errore-vicini')
  }
  for (const k of kids)
    try {
      k.kill()
    } catch {}
  await sleep(300)
  fs.rmSync(T, { recursive: true, force: true })
  process.exit(code)
})()
