// Tests in Rust the parts that talk to a real server: SFTP, dragging, tunnels, several servers, AI, SSH certificates,
// X11, import, VPN, updates. Linux only.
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
    spawn,
    execFileSync,
    fs,
    os,
    path,
    assert,
    Server,
    utils,
  } = require('./rust-base.cjs'),
  net = require('net'),
  http = require('http'),
  crypto = require('crypto')
const only = process.env.SOLO?.split(','),
  part = async (n, f) => {
    if (!only || only.includes(n)) {
      console.log(n)
      await f()
    }
  }
const OVPN = process.env.OPENVPN
// The folder with step-ca and step, both from smallstep.
const STEPCA = process.env.STEPCA
;(async () => {
  let code = 0
  try {
    execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', T + '/host'])
    execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', 'frase', '-f', T + '/id'])
    execFileSync('ssh-keygen', ['-q', '-t', 'rsa', '-b', '3072', '-N', '', '-f', T + '/idrsa'])
    fs.writeFileSync(T + '/auth', fs.readFileSync(T + '/id.pub', 'utf8') + fs.readFileSync(T + '/idrsa.pub', 'utf8'))
    const conf = (p, more = '') => {
      fs.writeFileSync(
        `${T}/sshd${p}`,
        `Port ${p}\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/auth\nPasswordAuthentication no\nUsePAM no\nPidFile none\nStrictModes no\nSubsystem sftp internal-sftp\nAllowTcpForwarding yes\nX11Forwarding yes\nX11UseLocalhost yes\nXAuthLocation /usr/bin/xauth\nMaxStartups 50\n${more}`,
      )
      return () => run('/usr/sbin/sshd', ['-D', '-e', '-f', `${T}/sshd${p}`])
    }
    conf(22942)()
    let second = conf(22944)(),
      again = conf(22944)
    // A fake GitHub with a signed update: like the real one, it sends to another address with a redirect.
    const pair = crypto.generateKeyPairSync('ed25519'),
      file = Buffer.from('#!/bin/sh\n# nuova\n'),
      names = { appimage: 'Plancia-9.9.9.AppImage' }
    let broken = false
    const gh = http.createServer((q, r) => {
      const u = q.url
      if (u.startsWith('/latest/download/') || u.startsWith('/download/v9.9.9/')) {
        r.writeHead(302, { location: 'http://127.0.0.1:22950/file/' + u.split('/').pop() })
        return r.end()
      }
      if (!u.startsWith('/file/')) {
        r.writeHead(404)
        return r.end()
      }
      if (u.endsWith('/aggiornamento-appimage.json')) {
        const data = JSON.stringify({
          versione: '9.9.9',
          file: names.appimage,
          byte: file.length,
          sha256: crypto.createHash('sha256').update(file).digest('hex'),
          note: 'Novità',
        })
        return r.end(
          JSON.stringify({
            dati: data,
            firma: crypto
              .sign(null, Buffer.from('plancia-aggiornamento-1\n' + data), pair.privateKey)
              .toString('base64'),
          }),
        )
      }
      r.end(broken ? Buffer.alloc(file.length) : file)
    })
    await new Promise(r => gh.listen(22950, r))
    fs.mkdirSync(T + '/salva')
    fs.writeFileSync(T + '/Plancia.AppImage', 'vecchia')
    fs.writeFileSync(T + '/carica.txt', 'dal PC')
    fs.mkdirSync(T + '/bin')
    fs.writeFileSync(
      T + '/bin/finto-ai',
      `#!/bin/sh\necho "$@" > ${T}/ai.args\necho "$PLANCIA_TOKEN" > ${T}/ai.token\necho pronto\nexec cat\n`,
      { mode: 0o755 },
    )
    const P = await launch({
        PLANCIA_SALVA: T + '/salva',
        PLANCIA_CARICA: T + '/carica.txt',
        APPIMAGE: T + '/Plancia.AppImage',
        SSH_AUTH_SOCK: T + '/agente',
        PLANCIA_UPDATE: JSON.stringify({
          base: 'http://localhost:22950',
          kind: 'appimage',
          key: pair.publicKey.export({ format: 'der', type: 'spki' }).toString('base64'),
        }),
        WIREPROXY: path.join(__dirname, '../build/linux/wireproxy/wireproxy'),
        ...(OVPN ? { PLANCIA_OPENVPN: T + '/bin/openvpn' } : {}),
      }),
      { ev, val, err, has, click, fill, open, screen } = P
    if (OVPN)
      fs.writeFileSync(
        T + '/bin/openvpn',
        `#!/bin/sh\nexec ${OVPN} "$@" --dev null --ifconfig-noexec --route-noexec\n`,
        { mode: 0o755 },
      )
    await until(() => Promise.race([has('Benvenuto in Plancia'), sleep(400)]), 'avvio', 30000)
    await val('create', 'password-di-prova')
    await until(() => has('Non hai ancora server.'), 'archivio')
    const me = os.userInfo().username,
      add = o =>
        val('sessionSave', { kind: 'ssh', auth: 'key', folder: '', port: 22942, user: me, host: '127.0.0.1', ...o }),
      tabs = () => ev('() => Object.keys(window.__terms).filter(k => !k.startsWith("ai-"))'),
      last = async () => (await tabs()).at(-1)
    const text = id =>
        ev(
          'i => { const b = window.__terms[i].buffer.active, o = []; for (let y = 0; y < b.length; y++) o.push(b.getLine(y).translateToString(true)); return o.join("\\n").trimEnd() }',
          [id],
        ),
      ready = id => until(async () => /[$#>] ?$/.test(await text(id)), 'prompt')
    // The keys are imported from a MobaXterm export, as the user would do.
    fs.writeFileSync(
      T + '/m.mxtsessions',
      `[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nProva=#109#0%127.0.0.1%22942%${me}%%-1%-1%%%%%0%0%0%${T}/id%%-1#x\r\n[Bookmarks_1]\r\nSubRep=Clienti\\Rossi\r\nponte=#109#0%127.0.0.1%22944%${me}%%-1%-1%%127.0.0.1%22942%${me}%0%0%0%${T}/idrsa%%-1#x\r\nvecchio=#91#4%win.lan%3389%x#x\r\nboh=#1#77%a\r\n`,
    )
    const r = await val('testImport', T + '/m.mxtsessions')
    assert.deepEqual([r.done, r.skipped, r.missingKeys], [3, 1, 0])
    assert.equal((await val('testImport', T + '/m.mxtsessions')).already, 3)
    ok('import da MobaXterm: sessioni, gruppi, chiavi e server ponte')
    await open('Prova')
    await click('Mi fido, continua')
    await fill('Passphrase', 'frase')
    await click('Sblocca')
    const a = await until(last, 'scheda')
    await ready(a)
    ok('accesso con chiave protetta da passphrase')
    await open('ponte')
    await fill('Passphrase', 'frase').catch(() => {})
    await click('Sblocca')
    await click('Mi fido, continua')
    const b = await until(async () => {
      const l = await tabs()
      return l.length === 2 && l[1]
    }, 'seconda scheda')
    await ready(b)
    ok('chiave RSA attraverso un server ponte')

    await part('stato', async () => {
      const bar = () =>
          ev(
            '() => [...document.querySelectorAll(".monbar")].find(b => b.innerText.trim())?.innerText.replace(/\\s+/g, " ") ?? ""',
          ),
        row = () => ev('i => window.__terms[i].rows', [b]),
        lines = await row()
      await until(
        async () => /CPU \d+% RAM [\d.,]+ .B \/ .*Disco.*Rete ↓ .*↑ .*Carico .*Acceso da/.test(await bar()),
        'barra',
      )
      await sleep(7000)
      assert.equal(await row(), lines)
      shot('p-barra')
      ok('barra: CPU, memoria, disco, rete, carico e uptime, senza spostare il terminale')
      await click('Dashboard')
      await until(
        () =>
          ev(
            '() => document.querySelectorAll(".procs tbody tr").length > 3 && document.querySelectorAll(".scard").length === 2',
          ),
        'dashboard',
      )
      assert.ok(await has('Core del processore'))
      await sleep(6000)
      shot('p-dash')
      ok('dashboard: tutti i server aperti, processi, dischi e core')
      // A fake physical server: temperatures, almost full disks and a GPU, which don't exist here.
      await ev(
        `(id) => { let k = 0; const G = 2 ** 30, send = () => { const s = Math.sin(k++ / 9); window.__mon({ id, host: 'pve-casa', os: 'Debian GNU/Linux 13', kernel: '7.0.14-pve', model: 'Intel Core i7-12700', virt: 'none', up: 1987654, load: [3.1, 2.4, 2.2], cpu: 46 + 30 * s, per: Array.from({ length: 20 }, (_, i) => (i * 37 + k) % 100), mem: { total: 64 * G, used: 56.5 * G }, swap: { total: 8 * G, used: 1.2 * G }, net: { name: 'vmbr0', rx: 4e6 + 3e6 * s, tx: 9e5 - 6e5 * s }, nets: [{ name: 'vmbr0', rx: 4e6, tx: 9e5 }, { name: 'enp3s0', rx: 4e6, tx: 9e5 }, { name: 'tap100i0', rx: 2e5, tx: 1e4 }], io: { r: 2e6 + 1e6 * s, w: 5e7 + 3e7 * s }, temp: 64 + 8 * s, temps: [{ name: 'coretemp', label: 'Package id 0', c: 64 + 8 * s }, { name: 'coretemp', label: 'Core 0', c: 61 }, { name: 'nvme', label: 'Composite', c: 72, model: 'Samsung SSD 980 PRO 2TB' }, { name: 'drivetemp', label: '', c: 41, model: 'WDC WD80EFZZ' }, { name: 'acpitz', label: '', c: 28 }], disks: [{ mount: '/', type: 'ext4', used: 38 * G, total: 94 * G }, { mount: '/mnt/pve/un-nome-molto-lungo-per-un-disco', type: 'zfs', used: 6.9e12, total: 7.3e12 }], gpu: [{ name: 'NVIDIA GeForce RTX 3060', use: 34, used: 5 * G, total: 12 * G, c: 57 }] }) }; for (let i = 0; i < 118; i++) send(); clearInterval(window.__finto); window.__finto = setInterval(send, 200) }`,
        [b],
      )
      await until(() => has('NVIDIA GeForce RTX 3060'), 'server fisico')
      await sleep(700)
      assert.ok(await has('Samsung SSD 980 PRO'))
      shot('p-dash-fisico')
      await val('settings', { theme: 'chiaro' })
      await sleep(500)
      shot('p-dash-chiaro')
      await ev('() => { document.querySelector(".dash-body").scrollTop = 9999 }')
      await sleep(300)
      shot('p-dash-sotto')
      await val('settings', { theme: 'scuro' })
      await ev('() => { clearInterval(window.__finto) }')
      await ev('() => { dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })) }')
      await until(async () => !(await ev('() => !!document.querySelector(".dash")')), 'chiusura')
      await sleep(500)
      shot('p-barra-fisico')
      {
        const w = x('search', '--onlyvisible', '--name', '^Plancia$').split('\n').at(-1)
        x('windowsize', w, '940', '700')
        await sleep(900)
        shot('p-barra-stretta')
        x('windowsize', w, '1440', '900')
        await until(async () => (await row()) === lines, 'finestra come prima')
      }
      await val('settings', { monitor: false })
      await until(async () => !(await bar()) && (await row()) > lines, 'barra spenta')
      await val('settings', { monitor: true })
      await until(async () => /CPU/.test(await bar()) && (await row()) === lines, 'barra riaccesa')
      ok('si chiude con Esc, si spegne e si riaccende dalle impostazioni')
      // The server restarts with the tab open: after "Ricollega" (reconnect) the data must come back in the same tab,
      // even if it was missing before.
      const bars = () =>
          ev('() => [...document.querySelectorAll(".monbar")].filter(b => /CPU/.test(b.innerText)).length'),
        all = await bars()
      assert.ok(all > 0)
      await ev('id => window.__mon({ id, none: true })', [b])
      await until(async () => (await bars()) < all, 'barra nascosta senza dati')
      await val('write', b, 'kill -9 $PPID\r')
      await click('Ricollega')
      await fill('Passphrase', 'frase')
      await click('Sblocca')
      await until(async () => (await bars()) === all, 'dati dopo il ricollegamento', 30000)
      ok('server riavviato: dopo "Ricollega" lo stato torna')
    })
    await part('info', async () => {
      const v = (await val('state')).version
      await click('Plancia ' + v)
      await until(() => has('Tutti i diritti riservati'), 'informazioni')
      await sleep(400)
      shot('p-info')
      await click('Mostra le licenze')
      await until(() => ev('() => document.querySelector(".lic-text")?.innerText.length > 5000'), 'licenze')
      await sleep(300)
      shot('p-licenze')
      await click('Raccogli log')
      await until(() => has('Log salvato'), 'log')
      const name = fs.readdirSync(T + '/salva').find(f => /^plancia-log-.*\.txt$/.test(f)),
        log = fs.readFileSync(T + '/salva/' + name, 'utf8')
      assert.match(log, new RegExp('^Plancia ' + v))
      assert.match(log, /sessione: ssh 127\.0\.0\.1:22942/)
      assert.match(log, /--- rotte adesso ---\n\S/)
      assert(!/frase|password-di-prova|PRIVATE KEY/.test(log))
      await click('Chiudi')
      ok('versione, proprietario, licenze e log senza segreti')
    })
    // The window for names that are already there: the same answer for each of them.
    const overwriting = async p => {
      let over = false
      const end = () => (over = true)
      p.then(end, end)
      while (!over) {
        const shown = await ev(
          '() => { const q = document.querySelector(".clash"); if (!q) return 0; [...q.querySelectorAll(".seg button")].find(b => b.innerText.trim() === "Sovrascrivi")?.click(); return 1 }',
        )
        await sleep(120)
        // Not before "Sovrascrivi" has been chosen: the window proposes to keep both.
        if (shown) await ev('() => { document.querySelector(".clash footer button:last-child")?.click(); return 1 }')
        await sleep(120)
      }
      return p
    }
    await part('file', async () => {
      const F = T + '/remoto'
      fs.mkdirSync(F)
      fs.writeFileSync(F + '/uno.txt', 'però\n', { mode: 0o640 })
      fs.writeFileSync(F + '/file10', '')
      fs.writeFileSync(F + '/file2', '')
      fs.mkdirSync(F + '/zeta')
      fs.symlinkSync(F + '/zeta', F + '/link')
      fs.symlinkSync('/manca', F + '/rotto')
      fs.writeFileSync(F + '/bin', Buffer.from([0, 1, 255]))
      assert.equal(await val('sftpHome', a), os.homedir())
      assert.deepEqual(
        (await val('sftpList', a, F)).map(e => e.name + (e.dir ? '/' : '')),
        ['link/', 'zeta/', 'bin', 'file2', 'file10', 'rotto', 'uno.txt'],
      )
      ok('elenco: cartelle prima, ordine naturale, collegamenti')
      const t = await val('sftpRead', a, F + '/uno.txt')
      assert.equal(t.text, 'però\n')
      const w = await val('sftpWrite', a, F + '/uno.txt', 'nuovo\n', t.mtime)
      assert.equal(fs.readFileSync(w.backup, 'utf8'), 'però\n')
      assert.equal(fs.statSync(w.backup).mode & 0o777, 0o640)
      assert.equal(fs.readFileSync(F + '/uno.txt', 'utf8'), 'nuovo\n')
      assert.equal(fs.statSync(F + '/uno.txt').mode & 0o777, 0o640)
      assert.match(await err('sftpWrite', a, F + '/uno.txt', 'x', t.mtime - 5), /cambiato sul server/)
      assert.match(await err('sftpRead', a, F + '/bin'), /UTF-8/)
      assert.match(await err('sftpRead', a, F + '/no'), /non trovati/)
      ok('modifica con copia .bak, permessi mantenuti, conflitto riconosciuto')
      await val('sftpMkdir', a, F + '/nuova')
      await val('sftpRename', a, F + '/nuova', F + '/altra')
      assert.match(await err('sftpRename', a, F + '/altra', F + '/zeta'), /Esiste già/)
      const rm = val('sftpRemove', a, F + '/altra', true)
      await click('Elimina')
      assert(await rm)
      assert(!fs.existsSync(F + '/altra'))
      fs.writeFileSync(F + '/zeta/x', '')
      const no = err('sftpRemove', a, F + '/zeta', true)
      await click('Elimina')
      assert.match(await no, /non è vuota/)
      ok('cartelle: crea, rinomina, elimina solo se vuota')
      const big = crypto.randomBytes(60 << 20)
      fs.writeFileSync(F + '/zeta/grande', big)
      let t0 = Date.now()
      assert.equal(
        await ev('async (...a) => { const p = window.plancia.call(...a); window.__p = p; return 1 }', [
          'sftpDownload',
          a,
          F + '/zeta',
        ]),
        1,
      )
      await until(
        () => fs.existsSync(T + '/salva/zeta/grande') && !fs.existsSync(T + '/salva/zeta/grande.parziale'),
        'scaricamento',
        60000,
      )
      assert(big.equals(fs.readFileSync(T + '/salva/zeta/grande')))
      ok(`cartella con 60 MB scaricata in ${Date.now() - t0} ms`)
      assert.equal(await val('sftpUpload', a, F, null), 1)
      assert.equal(fs.readFileSync(F + '/carica.txt', 'utf8'), 'dal PC')
      assert.equal(await overwriting(val('sftpUpload', a, F, null)), 1)
      ok('caricamento, e domanda prima di sovrascrivere')
      // The same steps as dragging: content in pieces from inside the window.
      await ev(
        `async (id, to) => { const c = (...a) => window.plancia.call(...a).then(r => { if (r.error) throw new Error(r.error); return r.value }); const b = new Uint8Array(5 << 20).map((_, i) => i * 7); const k = await c('sftpDropStart', id, to, b.length); for (let o = 0; o < b.length; o += 1 << 20) await window.plancia.piece(k, b.slice(o, o + (1 << 20))); await c('sftpDropEnd', id, k) }`,
        [a, F + '/trascinato'],
      )
      assert(fs.readFileSync(F + '/trascinato').equals(Buffer.from(new Uint8Array(5 << 20).map((_, i) => i * 7))))
      ok('file trascinato arrivato intero')
      // What was there stays whole until the new one is complete, and the new one takes its place with the same
      // permissions.
      const parts = () => fs.readdirSync(F).filter(f => /\.(parziale|prima)$/.test(f)),
        five = Buffer.from(new Uint8Array(5 << 20).map((_, i) => i * 7)),
        piece = (k, n) => ev('async (k, n) => { await window.plancia.piece(k, new Uint8Array(n)) }', [k, n])
      let k = await val('sftpDropStart', a, F + '/trascinato', 5 << 20)
      await piece(k, 1 << 20)
      await until(() => parts().length === 1, 'file provvisorio')
      assert(fs.readFileSync(F + '/trascinato').equals(five))
      await val('sftpDropCancel', a, k)
      await until(() => !parts().length, 'file provvisorio tolto')
      assert(fs.readFileSync(F + '/trascinato').equals(five))
      k = await val('sftpDropStart', a, F + '/trascinato', 5 << 20)
      await piece(k, 1000)
      assert.match(await err('sftpDropEnd', a, k), /più corto del previsto/)
      k = await val('sftpDropStart', a, F + '/mai', 10)
      await val('sftpDropCancel', a, k)
      await until(() => !parts().length, 'niente avanzi')
      assert(!fs.existsSync(F + '/mai') && fs.readFileSync(F + '/trascinato').equals(five))
      ok('caricamento interrotto: resta il file di prima, nessun avanzo')
      const again = async d => {
        assert.equal(await overwriting(val('sftpUpload', a, d, null)), 1)
      }
      fs.writeFileSync(F + '/carica.txt', 'vecchio')
      fs.chmodSync(F + '/carica.txt', 0o751)
      await again(F)
      assert.equal(fs.readFileSync(F + '/carica.txt', 'utf8'), 'dal PC')
      assert.equal(fs.statSync(F + '/carica.txt').mode & 0o777, 0o751)
      fs.mkdirSync(F + '/d2')
      fs.writeFileSync(F + '/vero', 'vecchio e più lungo')
      fs.symlinkSync(F + '/vero', F + '/d2/carica.txt')
      await again(F + '/d2')
      assert(fs.lstatSync(F + '/d2/carica.txt').isSymbolicLink())
      assert.equal(fs.readFileSync(F + '/vero', 'utf8'), 'dal PC')
      fs.mkdirSync(F + '/d3')
      fs.writeFileSync(F + '/d3/carica.txt', 'vecchio')
      fs.chmodSync(F + '/d3', 0o555)
      await again(F + '/d3')
      fs.chmodSync(F + '/d3', 0o755)
      assert.equal(fs.readFileSync(F + '/d3/carica.txt', 'utf8'), 'dal PC')
      assert(!parts().length)
      ok('sovrascrittura: permessi, collegamenti e cartelle protette rispettati')
      await until(() => has('Mostra i file nascosti'), 'pannello File aperto da solo')
      shot('p-file')
      await click('File sul server (SFTP)')
      await until(async () => !(await has('Mostra i file nascosti')), 'pannello chiuso')
      await click('File sul server (SFTP)')
      await until(() => has('Mostra i file nascosti'), 'pannello riaperto')
      ok('pannello File: si apre da solo, si chiude e si riapre')
    })
    // Before the tunnels: that test drops the "ponte" tab too.
    await part('multi', async () => {
      await open('Prova')
      await fill('Passphrase', 'frase')
      await click('Sblocca')
      const c = await until(async () => {
        const l = await tabs()
        return l.at(-1) !== b && l.at(-1)
      }, 'terza scheda')
      await ready(c)
      await ev('() => { window.__m = []; const o = window.plancia; const s = document.createElement("i"); void s }')
      assert.match(await err('multi', [a, c], 'rm -rf /tmp/xx', false), /rischioso/i)
      await val('multi', [a, c], 'printf "uno\\ndue\\n"; for i in 1 2; do sleep 1; echo riga$i; done', false)
      for (const t of [a, c]) await until(async () => (await text(t)).includes('riga2'), 'comando su più server')
      await sleep(900)
      assert.equal(fs.readFileSync(T + '/dati/registro-ai.jsonl', 'utf8').split('invio a 2 server').length, 3)
      assert.equal((await val('audit')).broken, -1)
      ok('stesso comando su due server, registrato')
      const checks = () => ev('() => [...document.querySelectorAll(".picks input")].map(i => i.checked)')
      await click('Invia a più server')
      await until(() => has('Server aperti'), 'finestra')
      assert.equal((await checks()).filter(Boolean).length, 1)
      assert(await has('Stesso indirizzo di Prova'))
      await click('Tutti')
      await until(() => has('Stai scegliendo server di gruppi diversi'), 'avviso gruppi')
      await sleep(300)
      shot('p-multi')
      // The results of another send don't mix; the shortcuts don't throw away the open window.
      await ev(
        '() => { const t = document.querySelector(".multi textarea"); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(t, "echo mio"); t.dispatchEvent(new Event("input", { bubbles: true })) }',
      )
      await click('Esegui su 3 server')
      await until(() => has('Finito su 3 di 3'), 'risultati')
      await val('multi', [a], 'echo altrui', false, 'altro-invio')
      await sleep(1500)
      assert(!(await ev('() => document.querySelector(".results").innerText')).includes('altrui'))
      for (const code of ['KeyK', 'KeyM', 'KeyD'])
        await ev(
          'c => { document.querySelector(".multi textarea").dispatchEvent(new KeyboardEvent("keydown", { code: c, ctrlKey: true, shiftKey: c !== "KeyK", bubbles: true })) }',
          [code],
        )
      await sleep(300)
      assert(await has('Server aperti'))
      await click('Chiudi')
      ok('solo la scheda attiva preselezionata, avvisi, risultati del proprio invio, scorciatoie ferme')
    })
    await part('tunnel', async () => {
      await add({
        name: 'Diretto',
        port: 22944,
        keyId: (await val('state')).sessions.find(s => s.name === 'ponte').keyId,
      })
      const web = http.createServer((q, r) => r.end('pagina interna'))
      await new Promise(r => web.listen(22951, '127.0.0.1', r))
      const get = p =>
          new Promise((y, n) =>
            http
              .get({ host: '127.0.0.1', port: p, agent: false }, r => {
                let t = ''
                r.on('data', d => (t += d))
                r.on('end', () => y(t))
              })
              .on('error', n),
          ),
        s = (await val('state')).sessions,
        id = n => s.find(x => x.name === n).id,
        live = async t => (await val('state')).tunnels.find(x => x.id === t).live
      const save = o => val('tunnelSave', { sessionId: id('Diretto'), host: '127.0.0.1', port: 22951, ...o }),
        L = await save({ kind: 'locale', listenPort: 22960 })
      {
        const go = val('tunnelStart', L)
        await click('Mi fido, continua')
        await go
      }
      assert.equal(await get(22960), 'pagina interna')
      assert.equal((await live(L)).state, 'attivo')
      ok('tunnel locale')
      const R = await save({ kind: 'remoto', listenPort: 22961 })
      await val('tunnelStart', R)
      assert.equal(await get(22961), 'pagina interna')
      ok('tunnel dal server a qui')
      const D = await save({ kind: 'dinamico', listenPort: 22962 })
      await val('tunnelStart', D)
      assert.equal(
        (
          await require('util').promisify(require('child_process').execFile)('curl', [
            '-s',
            '-m',
            '9',
            '--socks5-hostname',
            '127.0.0.1:22962',
            'http://localhost:22951/',
          ])
        ).stdout,
        'pagina interna',
      )
      ok('proxy SOCKS5')
      const X = await save({ kind: 'locale', listenPort: 22951 })
      assert.match(await err('tunnelStart', X), /già occupata/)
      assert.match(await err('sessionDelete', id('Diretto')), /Usata dal tunnel/)
      const below = p =>
          fs
            .readFileSync(`/proc/${p}/task/${p}/children`, 'utf8')
            .split(' ')
            .filter(Boolean)
            .flatMap(c => [Number(c), ...below(c)]),
        v = below(second.pid)
      second.kill()
      for (const p of v)
        try {
          process.kill(p, 'SIGKILL')
        } catch {}
      await until(async () => (await live(L)).state === 'apre', 'caduta')
      second = again()
      await until(async () => (await live(L)).state === 'attivo', 'ricollegato', 25000)
      assert.equal(await get(22960), 'pagina interna')
      ok('tunnel ricollegato da solo dopo una caduta')
      for (const t of [L, R, D, X]) await val('tunnelDelete', t)
      await assert.rejects(get(22960))
      web.close()
      ok('tunnel chiusi')
    })
    await part('ai', async () => {
      await val('settings', { claudeCmd: T + '/bin/finto-ai', codexCmd: T + '/bin/finto-ai' })
      await ev('() => { document.querySelector("[title^=\\"Pannello AI\\"]").click() }')
      await click('Avvia Claude Code')
      await until(() => fs.existsSync(T + '/ai.token'), 'avvio AI')
      const args = fs.readFileSync(T + '/ai.args', 'utf8'),
        cfg = JSON.parse(fs.readFileSync(/--mcp-config (\S+)/.exec(args)[1])),
        token = fs.readFileSync(T + '/ai.token', 'utf8').trim(),
        url = cfg.mcpServers.plancia.url
      assert(!JSON.stringify(cfg).includes(token))
      assert.equal(fs.readFileSync('/proc/' + P.app.pid + '/environ', 'utf8').includes(token), false)
      for (const h of [{}, { authorization: 'Bearer ' + token, origin: 'http://male.it' }])
        assert.equal((await fetch(url, { method: 'POST', headers: h, body: '{}' })).status, 401)
      ok('AI avviata; senza gettone o da una pagina web non si entra')
      const { Client } = require('@modelcontextprotocol/sdk/client/index.js'),
        { StreamableHTTPClientTransport } = require('@modelcontextprotocol/sdk/client/streamableHttp.js'),
        mcp = new Client({ name: 't', version: '1' })
      await mcp.connect(
        new StreamableHTTPClientTransport(new URL(url), {
          requestInit: { headers: { authorization: 'Bearer ' + token } },
        }),
      )
      const tool = async (name, a = {}) => {
        const r = await mcp.callTool({ name, arguments: a })
        return (r.isError ? 'ERR ' : '') + r.content[0].text
      }
      assert(mcp.getInstructions().includes('propose_command'))
      assert.equal((await mcp.listTools()).tools.length, 5)
      assert.match(await tool('list_sessions'), /Nessuna sessione/)
      assert.match(await tool('read_terminal', { session_id: a }), /^ERR/)
      const on = val('ai', a, true)
      await click('Accendi AI')
      assert.equal(await on, true)
      assert.match(await tool('list_sessions'), /Prova/)
      assert.match(await tool('read_terminal', { session_id: a, lines: 30 }), /[$#]/)
      ok("l'AI vede solo la sessione accesa")
      let p = tool('propose_command', { session_id: a, command: 'echo password=segreta; seq 3', reason: 'prova' })
      await until(() => has('echo password=segreta; seq 3'), 'proposta')
      shot('p-proposta')
      let l = await ev('() => [...document.querySelectorAll(".props button")].map(b => b.innerText.trim())')
      await click(l.find(x => /Esegui|Approva/.test(x)))
      const out = await p
      assert.match(out, /^APPROVATO ed eseguito[\s\S]*1\n2\n3/)
      assert(!out.includes('segreta;') || out.includes('[nascosto]'))
      assert(!/^password=segreta/m.test(out))
      ok("proposta approvata: uscita all'AI, segreti nascosti")
      assert.match(
        await tool('propose_command', { session_id: a, command: 'rm -rf /tmp/x', reason: 'x' }),
        /^ERR Comando rischioso/,
      )
      p = tool('propose_command', { session_id: a, command: 'uptime', reason: 'x' })
      await until(() => has('uptime'), 'proposta 2')
      await click(
        (await ev('() => [...document.querySelectorAll(".props button")].map(b => b.innerText.trim())')).find(x =>
          /Rifiuta/.test(x),
        ),
      )
      await click('Rifiuta')
      assert.match(await p, /^RIFIUTATO/)
      assert.equal((await val('audit')).broken, -1)
      assert(await val('auditExport'))
      assert(fs.readdirSync(T + '/salva').some(f => f.endsWith('.csv')))
      ok('rifiuto, comando rischioso senza ritorno bloccato, registro integro')
      p = tool('propose_command', { session_id: a, command: 'echo prima', reason: 'x' })
      await until(() => has('echo prima'), 'proposta 3')
      await click('Modifica')
      await until(() => ev('() => !!document.querySelector(".props textarea")'), 'modifica')
      await ev(
        '() => { const c = [...document.querySelectorAll(".props textarea, .props input")].find(i => i.value === "echo prima"); const P = c.tagName === "TEXTAREA" ? HTMLTextAreaElement : HTMLInputElement; Object.getOwnPropertyDescriptor(P.prototype, "value").set.call(c, "echo riser$((1))vato"); c.dispatchEvent(new Event("input", { bubbles: true })) }',
      )
      await sleep(200)
      await click(
        (await ev('() => [...document.querySelectorAll(".props button")].map(b => b.innerText.trim())')).find(x =>
          /Esegui/.test(x),
        ),
      )
      const mod = await p
      assert.match(mod, /^APPROVATO con modifiche/)
      assert.match(mod, /riser1vato/)
      assert(!mod.includes('$((1))'), mod)
      ok("comando cambiato dall'utente: all'AI non torna il testo nuovo")
      // In the pane no files of the PC, other AI sessions or other MCP servers.
      for (const x of ['--strict-mcp-config', '--tools ToolSearch,AskUserQuestion,TodoWrite'])
        assert(args.includes(x), x)
      for (const x of ['Read', 'Glob', 'Grep', 'SendMessage', 'ListAgents'])
        assert(new RegExp(`--disallowedTools \\S*\\b${x}\\b`).test(args), x)
      const press = () => click('Esegui'),
        type = async (t, ms = 700) => {
          await val('write', a, t)
          await sleep(ms)
        }
      for (const c of ['echo "è"; ls', 'echo a # ; ls', "echo 'x!y'", 'x'.repeat(1001)])
        assert.match(await tool('propose_command', { session_id: a, command: c, reason: 'x' }), /^ERR/)
      ok("comandi che cambiano da una shell all'altra: rifiutati")
      // An Esc left in the terminal (or one of its automatic answers) in vi mode would turn the approved text into
      // other keys.
      await type('set -o vi\r')
      await type('\x1b')
      let q = tool('propose_command', { session_id: a, command: 'echo inte$((3+4))ro', reason: 'x' })
      await until(() => has('echo inte$((3+4))ro'), 'proposta vi')
      await press()
      assert.match(await q, /^APPROVATO ed eseguito[\s\S]*inte7ro/)
      await type('set -o emacs\r')
      ok('modalità vi: parte il comando letto')
      // A program redraws the line with a fake prompt: the tab must go back to the real one before anything runs.
      await type("(sleep 1; printf '\\r\\033[Kroot@falso:~# ') &\r", 2500)
      q = tool('propose_command', { session_id: a, command: 'echo do$((1+1))ve', reason: 'x' })
      await until(() => has('root@falso'), 'posto falso')
      await press()
      await until(() => has('Il terminale è cambiato mentre leggevi'), 'avviso')
      assert(!(await P.screen()).includes('do2ve'))
      await until(() => ev('() => !document.querySelector(".props").innerText.includes("root@falso")'), 'posto vero')
      await sleep(900)
      await press()
      assert.match(await q, /do2ve/)
      ok('prompt falso: non parte niente finché non si vede quello vero')
      fs.writeFileSync(
        T + '/finta.txt',
        '-----BEGIN OPENSSH PRIVATE ' +
          'KEY-----\n' +
          'QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo\n'.repeat(12) +
          '-----END OPENSSH PRIVATE ' +
          'KEY-----\n',
      )
      await type(`cat ${T}/finta.txt\r`)
      for (const lines of [3, 6, 80])
        assert(!(await tool('read_terminal', { session_id: a, lines })).includes('QUJD'), String(lines))
      ok('chiave privata nascosta anche leggendo poche righe')
      await val('ai', a, false)
      assert.match(await tool('read_terminal', { session_id: a }), /^ERR/)
    })
    await part('mcp', async () => {
      const { Client } = require('@modelcontextprotocol/sdk/client/index.js'),
        { StdioClientTransport } = require('@modelcontextprotocol/sdk/client/stdio.js'),
        D = T + '/dati',
        BIN = path.join(__dirname, '../src-tauri/target/debug/plancia')
      const link = async name => {
        const c = new Client({ name, version: '1' })
        await c.connect(
          new StdioClientTransport({
            command: BIN,
            args: ['mcp'],
            env: { PATH: process.env.PATH, HOME: os.homedir(), PLANCIA_DATA: D, PLANCIA_LANG: 'it' },
            stderr: 'inherit',
          }),
        )
        return {
          c,
          tool: async (name, a = {}) => {
            const r = await c.callTool({ name, arguments: a })
            return (r.isError ? 'ERR ' : '') + r.content[0].text
          },
        }
      }
      const m = await link('mcp-test')
      const names = ['list_sessions', 'read_terminal']
      assert.deepEqual(
        (await m.c.listTools()).tools.map(t => t.name),
        names,
      )
      assert.match(m.c.getInstructions(), /permessi/)
      assert.match(await m.tool('list_sessions'), /^ERR Plancia non risponde/)
      assert(!fs.existsSync(D + '/mcp.json'))
      await val('settings', { mcp: true })
      assert.equal((await val('state')).settings.mcp, false)
      const on = val('mcpSet', true)
      await click('Apri')
      assert.equal(await on, true)
      assert.equal(fs.statSync(D + '/mcp.json').mode & 0o777, 0o600)
      assert.match(await m.tool('list_sessions'), /Nessuna sessione/)
      assert.match(await m.tool('read_terminal', { session_id: a }), /^ERR/)
      await ev('() => { document.querySelector("[title^=Impostazioni]").click() }')
      await until(() => ev('() => !!document.querySelector("#set-ai")'), 'impostazioni')
      await ev('() => document.querySelector("#set-ai").click()')
      await until(() => has('Leggere il terminale condiviso'), 'permessi MCP')
      shot('p-mcp')
      const toggleRead = () =>
        ev(
          '() => [...document.querySelectorAll(".modal label")].find(l => l.innerText.trim() === "Leggere il terminale condiviso").querySelector("button").click()',
        )
      await toggleRead()
      await until(
        async () => (await val('state')).settings.mcpPermissions?.terminal === false,
        'revoca da impostazioni',
      )
      await toggleRead()
      await until(
        async () => (await val('state')).settings.mcpPermissions?.terminal === true,
        'riabilitazione da impostazioni',
      )
      await ev('() => document.querySelector(".modal header button").click()')
      const share = val('ai', a, true)
      await click('Accendi AI')
      await share
      assert.match(await m.tool('list_sessions'), /Prova/)
      assert.match(await m.tool('read_terminal', { session_id: a, lines: 30 }), /[$#]/)
      const { port, token } = JSON.parse(fs.readFileSync(D + '/mcp.json')),
        url = `http://127.0.0.1:${port}/mcp`,
        auth = { authorization: 'Bearer ' + token }
      const hit = headers => fetch(url, { method: 'POST', headers, body: '{}' }).then(r => r.status)
      assert.equal(await hit({}), 401)
      assert.equal(await hit({ ...auth, origin: 'http://example.test' }), 401)
      const rpc = async (method, params = {}) => {
        const res = await fetch(url, {
          method: 'POST',
          headers: { ...auth, 'x-plancia-client': 'Codex' },
          body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
        })
        assert.equal(res.status, 200)
        return (await res.json()).result
      }
      assert.deepEqual(
        (await rpc('tools/list')).tools.map(t => t.name),
        names,
      )
      await val('settings', { mcpPermissions: { list: false, terminal: false, status: true } })
      assert.deepEqual(
        (await rpc('tools/list')).tools.map(t => t.name),
        names,
      )
      assert.match(await err('mcpPermission', 'write', true), /non valido/)
      await val('mcpPermission', 'terminal', false)
      await val('mcpPermission', 'status', true)
      assert.deepEqual(
        (await rpc('tools/list')).tools.map(t => t.name),
        ['list_sessions', 'read_status'],
      )
      assert.deepEqual(
        (await m.c.listTools()).tools.map(t => t.name),
        ['list_sessions', 'read_status'],
      )
      const revoked = await rpc('tools/call', { name: 'read_terminal', arguments: { session_id: a } })
      assert.equal(revoked.isError, true)
      assert.match(revoked.content[0].text, /non consentita/)
      const metric = await rpc('tools/call', { name: 'read_status', arguments: { session_id: a } })
      if (metric.isError) assert.match(metric.content[0].text, /Nessuna metrica/)
      else assert.equal(typeof JSON.parse(metric.content[0].text).cpu_percent, 'number')
      await val('mcpPermission', 'list', false)
      assert.deepEqual(
        (await rpc('tools/list')).tools.map(t => t.name),
        ['read_status'],
      )
      for (const [key, checked] of Object.entries({ list: true, terminal: true, status: false }))
        await val('mcpPermission', key, checked)
      for (const [name, args] of Object.entries({
        propose_command: { session_id: a, command: 'echo should-not-run', reason: 'permessi MCP' },
        open_session: { name: 'Prova', reason: 'permessi MCP' },
        wait_command: { proposal_id: 'inesistente' },
        write_file: {},
      })) {
        assert.match(await m.tool(name, args), /^ERR .*non consentita/)
        const denied = await rpc('tools/call', { name, arguments: args })
        assert.equal(denied.isError, true)
        assert.match(denied.content[0].text, /non consentita/)
      }
      assert(!(await has('should-not-run')))
      assert(!(await text(a)).includes('should-not-run'))
      await val('ai', a, false)
      assert.match(await m.tool('read_terminal', { session_id: a }), /^ERR/)
      ok('MCP esterno: sola lettura, nessun comando o nuova connessione, neppure via HTTP')
      await val('mcpSet', false)
      assert(!fs.existsSync(D + '/mcp.json'))
      assert.equal(await hit({ authorization: 'Bearer ' + token }), 401)
      assert.match(await m.tool('list_sessions'), /^ERR Plancia non risponde/)
      await val('ai', a, false)
      await m.c.close()
      ok('MCP spento di nuovo: il vecchio gettone non vale più')
    })
    await part('certificati', async () => {
      const valid = '-1m:+1h',
        expired = '-2h:-1h',
        sign = (ca, f, names, when, ...more) =>
          execFileSync('ssh-keygen', [
            ...['-q', '-s', `${T}/${ca}`, '-I', 'prova', '-n', names, '-V', when],
            ...more,
            `${T}/${f}.pub`,
          ]),
        log = p => (fs.existsSync(`${T}/log${p}`) ? fs.readFileSync(`${T}/log${p}`, 'utf8') : ''),
        many = (p, what) => log(p).split(what).length - 1,
        servers = {},
        // Starts the server of a port, or starts it again with other lines.
        server = async (p, more = '') => {
          const n = many(p, 'Server listening')
          servers[p]?.kill()
          await sleep(300)
          conf(p, `TrustedUserCAKeys ${T}/ca.pub\nLogLevel VERBOSE\n${more}`)
          servers[p] = run('/usr/sbin/sshd', ['-D', '-E', `${T}/log${p}`, '-f', `${T}/sshd${p}`])
          await until(() => many(p, 'Server listening') > n, 'server ' + p)
        },
        // Opens a session, says yes to everything and closes it: returns what Plancia asked ("!" = in red) and the
        // error, or nothing if it went straight in.
        says = async name => {
          const n = (await tabs()).length,
            // An earlier part may have left a tab with an error behind.
            cards = await ev('() => document.querySelectorAll(".over-card").length')
          let said = ''
          await open(name)
          for (;;) {
            const [q, end] = await until(async () => {
              const [q, red, error] = await ev(
                'n => { const q = document.querySelector(".modal.ask"); return [q?.innerText, q?.classList.contains("danger"), [...document.querySelectorAll(".over-card")].slice(n).at(-1)?.innerText] }',
                [cards],
              )
              if (q) return !said.endsWith(q) && [(red ? '!' : '') + q]
              const l = await tabs()
              return error ? [error, true] : l.length > n && /[$#>] ?$/.test(await text(l.at(-1))) && ['', true]
            }, name)
            said += q
            if (end) break
            await click('Mi fido, continua')
          }
          await click('Chiudi ' + name)
          await until(async () => (await tabs()).length === n, 'scheda chiusa')
          return said
        }
      for (const f of ['ca', 'hostca', 'utente', 'altra', 'host2'])
        execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', `${T}/${f}`])
      // The certificate next to the key comes along with it. The file is read again at every connection.
      sign('ca', 'utente', me, expired)
      await server(22975)
      fs.writeFileSync(
        T + '/c.mxtsessions',
        `[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nFirmata=#109#0%127.0.0.1%22975%${me}%%-1%-1%%%%%0%0%0%${T}/utente%%-1#x\r\n`,
      )
      await val('testImport', T + '/c.mxtsessions')
      const { keyId } = (await val('state')).sessions.find(s => s.name === 'Firmata')
      assert.match(await says('Firmata'), /^Prima connessione[^]*Accesso rifiutato[^]*"utente" è scaduto il/)
      sign('ca', 'utente', 'qualcunaltro', valid)
      assert.match(await says('Firmata'), /^Accesso rifiutato[^]*vale per: qualcunaltro/)
      sign('ca', 'utente', me, valid)
      assert.equal(await says('Firmata'), '')
      ok('certificato della chiave: scaduto o di un altro lo dice, rinnovato vale senza riavviare')

      const agent = { ...process.env, SSH_AUTH_SOCK: T + '/agente' }
      run('ssh-agent', ['-D', '-a', agent.SSH_AUTH_SOCK])
      await until(() => fs.existsSync(agent.SSH_AUTH_SOCK), 'agente')
      for (const f of ['altra', 'host2', 'utente']) execFileSync('ssh-add', ['-q', `${T}/${f}`], { env: agent })
      await server(22976, 'MaxAuthTries 2\n')
      await add({ name: 'Agente', port: 22976, auth: 'agent' })
      assert.match(await says('Agente'), /^Prima connessione[^]*continua\s*$/)
      ok('agente: i certificati prima delle chiavi, che esaurirebbero i tentativi')

      // The servers' certificates. Without a CA nothing changes: one connection and the usual key.
      const cert = `HostCertificate ${T}/host-cert.pub\n`,
        calls = async (p, f) => {
          const n = many(p, 'Connection from')
          await f()
          return many(p, 'Connection from') - n
        }
      sign('hostca', 'host', '127.0.0.1', expired, '-h')
      await server(22975, cert)
      assert.equal(await calls(22975, async () => assert.equal(await says('Firmata'), '')), 1)
      const trustCa = async o => {
          const l = { name: 'CA', publicKey: fs.readFileSync(T + '/hostca.pub', 'utf8'), hosts: '127.*', ...o },
            saved = val('hostCaSave', l)
          await click('Mi fido')
          return saved
        },
        ca = await trustCa()
      // Not valid, but the key is the one already accepted: once more without certificates, and no question.
      assert.equal(await calls(22975, async () => assert.equal(await says('Firmata'), '')), 2)
      await add({ name: 'Coperto', port: 22977, keyId })
      await server(22977, cert)
      assert.match(await says('Coperto'), /^!Prima connessione[^]*non vale: [^]*è scaduto il/)
      // Signed without -h: russh doesn't even show it to Plancia.
      sign('hostca', 'host', '127.0.0.1', valid)
      await server(22975, cert)
      assert.equal(await calls(22975, async () => assert.equal(await says('Firmata'), '')), 2)
      ok('certificato del server non valido: avviso in rosso, ma non per una chiave già accettata')
      sign('hostca', 'host', '127.0.0.1', valid, '-h')
      await add({ name: 'Garantito', port: 22978, keyId })
      await server(22978, cert)
      assert.equal(await says('Garantito'), '')
      await server(22978)
      assert.match(await says('Garantito'), /^!Prima connessione[^]*non ne ha mandato nessuno[^]*Le altre volte/)
      ok('garantito dalla CA: nessuna domanda; se poi il certificato manca, avviso in rosso')
      sign('hostca', 'host2', '127.0.0.1', valid, '-h')
      const only2 = `HostKey ${T}/host2\nHostKeyAlgorithms ssh-ed25519-cert-v01@openssh.com\nHostCertificate ${T}/host2-cert.pub\n`
      await server(22975, only2)
      assert.match(await says('Firmata'), /^!La CA "CA" garantisce per/)
      assert.equal(await says('Firmata'), '')
      // The key whose place the CA took no longer opens the door by itself: someone may have stolen it.
      await server(22975)
      assert.match(await says('Firmata'), /^!Prima connessione[^]*Le altre volte/)
      await server(22975, only2)
      assert.match(await says('Firmata'), /^!La CA "CA" garantisce per/)
      // The plain key of this one was confirmed by hand after the certificate: that counts too.
      await server(22978, only2)
      assert.match(await says('Garantito'), /^!La CA "CA" garantisce per/)

      // Once the CA counts, a new key needs no question. The earlier one goes all the same, even if it was accepted by hand.
      await add({ name: 'Ruotato', port: 22979, keyId })
      await server(22979)
      assert.match(await says('Ruotato'), /^!Prima connessione/)
      await server(22979, cert)
      assert.equal(await says('Ruotato'), '')
      await server(22979, only2)
      assert.equal(await says('Ruotato'), '')
      await server(22979)
      assert.match(await says('Ruotato'), /^!Prima connessione[^]*Le altre volte/)
      ok('chiave rinnovata con la CA: quella vecchia non vale più')

      // Only for a group: it follows a new name, but not into another group. What stays behind no longer counts.
      const folder = async () => (await val('state')).hostCas[0].folder
      for (const g of ['Uno', 'Altro']) await val('groupSave', '', g)
      await trustCa({ id: ca, folder: 'Uno' })
      await val('groupSave', 'Uno', 'Due')
      assert.equal(await folder(), 'Due')
      await val('groupSave', 'Due', 'Altro')
      assert.equal(await folder(), 'Due')
      await val('groupSave', '', 'Due')
      const gone = val('groupDelete', 'Due')
      await click('Elimina')
      await gone
      assert.equal(await folder(), 'Due')
      ok('la CA di un gruppo lo segue se cambia nome, ma non finisce mai in un gruppo più grande')
      // The same address in another group: a valid certificate doesn't say which of the two answers.
      await trustCa({ id: ca, folder: 'Altro' })
      await add({ name: 'Omonimo', folder: 'Altro', port: 22977, keyId })
      sign('hostca', 'host', '127.0.0.1', valid, '-h')
      await server(22977, cert)
      assert.match(
        await says('Omonimo'),
        /^!ATTENZIONE: sta rispondendo[^]*"Coperto"|^!Prima[^]*sta rispondendo[^]*"Coperto"/,
      )
      assert.equal(await says('Omonimo'), '')
      ok('certificato valido, ma del server salvato altrove: avviso in rosso')
      await val('hostCaDelete', ca)
      assert.match(await says('Firmata'), /aggiungi la sua CA/)
      ok('chiave già accettata ma diversa: la CA la sostituisce solo dopo averlo chiesto')
    })
    await part('step-ca', async () => {
      if (!STEPCA) return console.log('  --  step-ca saltata (manca STEPCA=cartella con step e step-ca)')
      const home = T + '/stepca',
        env = { ...process.env, STEPPATH: home },
        step = (...a) => execFileSync(STEPCA + '/step', a, { env, stdio: ['ignore', 'pipe', 'ignore'] }).toString(),
        pw = f => ['--password-file', `${T}/${f}`],
        log = p => (fs.existsSync(`${T}/log${p}`) ? fs.readFileSync(`${T}/log${p}`, 'utf8') : '')
      fs.writeFileSync(T + '/ca-pw', 'della-ca')
      fs.writeFileSync(T + '/prov-pw', 'del-provisioner')
      // As many set it up: whoever asks, the certificate is only for this principal.
      fs.writeFileSync(
        T + '/fisso.tpl',
        '{"type":"user","keyId":{{ toJson .KeyID }},"principals":["solo-questo"],"extensions":{"permit-pty":""}}',
      )
      step(
        ...['ca', 'init', '--name', 'Prova', '--dns', '127.0.0.1', '--address', '127.0.0.1:22990', '--ssh'],
        ...['--provisioner', 'primo', '--deployment-type', 'standalone', ...pw('ca-pw')],
        ...['--provisioner-password-file', T + '/prov-pw'],
      )
      step(
        ...['ca', 'provisioner', 'add', 'fisso', '--type', 'JWK', '--create', '--ssh', ...pw('prov-pw')],
        ...['--ssh-template', T + '/fisso.tpl', '--ssh-user-default-dur', '30m'],
      )
      run(STEPCA + '/step-ca', [...pw('ca-pw'), home + '/config/ca.json'], { env })
      const ca = {
          url: 'https://127.0.0.1:22990',
          fingerprint: step('certificate', 'fingerprint', home + '/certs/root_ca.crt'),
        },
        list = await until(() => val('stepCaList', ca), 'step-ca')
      assert.deepEqual(
        list.map(p => p.name),
        ['primo', 'fisso'],
      )
      assert.match(await err('stepCaList', { ...ca, fingerprint: '0'.repeat(64) }), /non è la CA con questa impronta/)
      const keyId = await val('stepCaSave', { ...ca, provisioner: 'fisso', name: '' })
      for (const [p, who] of [
        [22991, 'solo-questo'],
        [22992, 'qualcunaltro'],
      ]) {
        fs.writeFileSync(`${T}/chi${p}`, who)
        conf(p, `TrustedUserCAKeys ${home}/certs/ssh_user_ca_key.pub\nAuthorizedPrincipalsFile ${T}/chi${p}\n`)
        // For sshd the first value wins. It takes a password too: after a certificate that isn't wanted nobody must be
        // asked for one.
        const f = `${T}/sshd${p}`
        fs.writeFileSync(f, 'PasswordAuthentication yes\nLogLevel VERBOSE\n' + fs.readFileSync(f, 'utf8'))
        run('/usr/sbin/sshd', ['-D', '-E', `${T}/log${p}`, '-f', f])
        await until(() => log(p).includes('Server listening'), 'server ' + p)
        await add({ name: 'step ' + who, port: p, keyId })
      }
      // Opens a session and closes it: the questions about the certificate, and the error if there is one.
      const says = async (name, answers = []) => {
        const n = (await tabs()).length,
          cards = await ev('() => document.querySelectorAll(".over-card").length'),
          said = []
        await open(name)
        for (;;) {
          const [q, end] = await until(async () => {
            const [q, error] = await ev(
              'n => [document.querySelector(".modal.ask")?.innerText, [...document.querySelectorAll(".over-card")].slice(n).at(-1)?.innerText]',
              [cards],
            )
            if (q) return q !== said.at(-1) && [q]
            const l = await tabs()
            return error ? [error, true] : l.length > n && /[$#>] ?$/.test(await text(l.at(-1))) && ['', true]
          }, name)
          said.push(q)
          if (end) break
          if (q.startsWith('Prima connessione')) await click('Mi fido, continua')
          else {
            assert(answers.length, q)
            await fill('Password', answers.shift())
            await click('Continua')
          }
        }
        await click('Chiudi ' + name)
        await until(async () => (await tabs()).length === n, 'scheda chiusa')
        return said.filter(q => !q.startsWith('Prima connessione'))
      }
      const asks = /^Password del provisioner fisso[^]*Sessione: step solo-questo[^]*CA: 127\.0\.0\.1:22990/,
        good = 'del-provisioner'
      let l = await says('step solo-questo', ['sbagliata', good])
      assert.equal(l.length, 3)
      assert.match(l[0], asks)
      assert.match(l[1], /Password sbagliata/)
      assert.match(log(22991), /Accepted publickey[^\n]*ED25519-CERT/)
      assert.deepEqual(await says('step solo-questo'), [''])
      ok('step-ca: la password si chiede una volta, poi entra con il certificato')
      l = await says('step qualcunaltro')
      assert.equal(l.length, 1)
      assert.match(l[0], /^Accesso rifiutato[^]*vale per: solo-questo/)
      assert.match(log(22992), /Failed publickey[^\n]*ED25519-CERT/)
      assert.doesNotMatch(log(22992), /Failed password|ED25519 SHA256/)
      ok('certificato non accettato: niente password e niente chiave semplice')
      await val('lock')
      await val('unlock', 'password-di-prova')
      // Without a server there is no question: a tunnel must be able to go on trying by itself.
      await add({ name: 'step spento', port: 22993, keyId })
      l = await says('step spento')
      assert.equal(l.length, 1)
      assert.match(l[0], /rifiuta la connessione/)
      ok('server spento: nessuna domanda sul certificato')
      assert.match((await says('step solo-questo', [good]))[0], asks)
      ok('bloccata, Plancia dimentica la chiave del provisioner')
      // Saved in the vault: no more questions, not even after a lock, and the interface doesn't see it.
      const keep = async password => {
        await val('stepCaSave', { ...ca, id: keyId, provisioner: 'fisso', name: '', password })
        await val('lock')
        await val('unlock', 'password-di-prova')
      }
      await keep(good)
      assert.deepEqual(await says('step solo-questo'), [''])
      await keep()
      assert.deepEqual(await says('step solo-questo'), [''])
      const state = await val('state')
      assert.equal(state.keys.find(k => k.id === keyId).hasPassword, true)
      assert(!JSON.stringify(state).includes(good))
      await keep('vecchia')
      assert.match((await says('step solo-questo', [good]))[0], /La password salvata non va più bene/)
      await keep('')
      l = await says('step solo-questo', [good])
      assert.match(l[0], asks)
      assert.doesNotMatch(l[0], /salvata/)
      ok('password del provisioner salvata: nessuna domanda; se non vale più lo dice')
    })
    await part('x11', async () => {
      fs.writeFileSync(
        T + '/x.py',
        "import os,socket,struct,subprocess\nd=os.environ['DISPLAY'];n=int(d.split(':')[1].split('.')[0])\ndef go(c):\n  s=socket.create_connection(('127.0.0.1',6000+n));m=b'MIT-MAGIC-COOKIE-1';s.sendall(struct.pack('<BxHHHHxx',0x6c,11,0,len(m),len(c))+m+b'\\0\\0'+c);r=b''\n  while len(r)<200:\n    x=s.recv(4096)\n    if not x: break\n    r+=x\n  return r[:1]==b'\\1' and b'X.Org' in r\nk=bytes.fromhex(subprocess.check_output(['xauth','list',d]).split()[2].decode())\nprint('GRAFICA',go(k),go(bytes(16)))\n",
      )
      const keyId = (await val('state')).sessions.find(s => s.name === 'ponte').keyId
      await add({ name: 'Grafico', keyId, x11: true })
      const n = (await tabs()).length
      await open('Grafico')
      const g = await until(async () => {
        const l = await tabs()
        return l.length > n && l.at(-1)
      }, 'scheda grafica')
      await ready(g)
      await val('write', g, `python3 ${T}/x.py\r`)
      await until(async () => /GRAFICA True False/.test(await text(g)), 'x11')
      ok('finestre grafiche: programma autorizzato sì, gettone sbagliato no')
    })
    await part('vpn', () =>
      require('./rust-vpn.cjs')({ val, add, open, has, click, last, ready, tabs, conf, ev, err, fill }),
    )
    await part('aggiornamenti', async () => {
      await val('updateCheck')
      const u = (await val('state')).update
      assert.deepEqual([u.state, u.version, u.notes], ['disponibile', '9.9.9', 'Novità'])
      broken = true
      const e = err('updateInstall')
      await click('Aggiorna').catch(() => {})
      assert.match(await e, /non è quello firmato/)
      assert.equal(fs.readFileSync(T + '/Plancia.AppImage', 'utf8'), 'vecchia')
      ok('aggiornamento alterato rifiutato')
      // Without the copy of the vault nothing is installed.
      broken = false
      const before = T + '/dati/archivio.prima-dell-aggiornamento.plancia'
      fs.mkdirSync(before + '/x', { recursive: true })
      const nc = err('updateInstall')
      await click('Aggiorna')
      assert.match(await nc, /non riesco a fare la copia/)
      assert.equal(fs.readFileSync(T + '/Plancia.AppImage', 'utf8'), 'vecchia')
      fs.rmSync(before, { recursive: true })
      ok('niente copia, niente aggiornamento')
      await ev('() => { window.plancia.call("updateInstall") }')
      await until(() => has('Aggiornare adesso?'), 'conferma')
      await ev(
        '() => { [...document.querySelectorAll(".btn")].filter(b => b.innerText.trim() === "Aggiorna").at(-1).click() }',
      )
      await until(() => P.gone, 'uscita', 15000)
      assert(fs.readFileSync(T + '/Plancia.AppImage').equals(file))
      assert(fs.existsSync(T + '/dati/archivio.prima-dell-aggiornamento.plancia'))
      assert(
        !fs.readdirSync(T + '/dati').some(f => f.startsWith('vpn-')) &&
          !execFileSync('ps', ['-eo', 'args'], { encoding: 'utf8' }).includes(T + '/dati/vpn-'),
      )
      ok("aggiornamento firmato installato, copia dell'archivio fatta, nessuna VPN rimasta")
    })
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
