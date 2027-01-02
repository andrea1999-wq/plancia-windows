// Tests in Rust the protocols other than SSH against real servers. Linux only. SERVER = folder with the programs
// (usr/bin, usr/sbin…), S3GW = versitygw.
const {
    launch,
    T,
    D,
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
  } = require('./rust-base.cjs'),
  net = require('net'),
  http = require('http'),
  dgram = require('dgram'),
  crypto = require('crypto')
const S = process.env.SERVER,
  only = process.env.SOLO?.split(','),
  part = async (n, f) => {
    if (!only || only.includes(n)) {
      console.log(n)
      await f()
    }
  },
  LIB = `${S}/usr/lib/x86_64-linux-gnu`,
  env = { ...process.env, LD_LIBRARY_PATH: LIB },
  bin = n => `${S}/usr/bin/${n}`,
  sbin = n => `${S}/usr/sbin/${n}`
const port = p =>
  until(
    () =>
      new Promise(y => {
        const c = net
          .connect(p, '127.0.0.1', () => {
            c.destroy()
            y(true)
          })
          .on('error', () => y(false))
      }),
    'porta ' + p,
  )
;(async () => {
  let code = 0
  try {
    fs.mkdirSync(T + '/salva')
    fs.mkdirSync(T + '/bin')
    for (const n of ['mosh-server', 'mosh-client', 'Xephyr'])
      fs.writeFileSync(`${T}/bin/${n}`, `#!/bin/sh\nLD_LIBRARY_PATH=${LIB} exec ${bin(n)} "$@"\n`, { mode: 0o755 })
    execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', T + '/host'])
    execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', T + '/id'])
    fs.writeFileSync(
      T + '/sshd',
      `Port 22942\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/id.pub\nPasswordAuthentication no\nUsePAM no\nPidFile none\nStrictModes no\nSubsystem sftp internal-sftp\nAllowTcpForwarding yes\nMaxStartups 50\nSetEnv PATH=${T}/bin:/usr/bin:/bin\n`,
    )
    const sshd = run('/usr/sbin/sshd', ['-D', '-e', '-f', T + '/sshd'])
    const P = await launch({
        PLANCIA_SALVA: T + '/salva',
        PLANCIA_CARICA: T + '/carica.txt',
        PLANCIA_S3_PARTE: String(6 << 20),
        PATH: `${T}/bin:${process.env.PATH}`,
      }),
      { ev, val, err, has, click, fill, open } = P
    fs.writeFileSync(T + '/carica.txt', 'dal PC')
    await until(() => Promise.race([has('Benvenuto in Plancia'), sleep(400)]), 'avvio', 30000)
    await val('create', 'password-di-prova')
    await until(() => has('Non hai ancora server.'), 'archivio')
    await val('settings', { fontSize: 12 })
    const me = os.userInfo().username
    fs.writeFileSync(
      T + '/m.mxtsessions',
      `[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nPonte=#109#0%127.0.0.1%22942%${me}%%-1%-1%%%%%0%0%0%${T}/id%%-1#x\r\n`,
    )
    await val('testImport', T + '/m.mxtsessions')
    const bridge = (await val('state')).sessions[0]
    const add = o => val('sessionSave', { folder: '', host: '127.0.0.1', user: '', auth: 'password', ...o }),
      tabs = () => ev('() => Object.keys(window.__terms ?? {})'),
      text = id =>
        ev(
          'i => { const b = window.__terms[i].buffer.active, o = []; for (let y = 0; y < b.length; y++) o.push(b.getLine(y).translateToString(true)); return o.join("\\n").trimEnd() }',
          [id],
        )
    /** Opens from the window as the user would and waits for the new terminal. */
    const term = async (name, extra) => {
        const was = await tabs()
        await open(name)
        await extra?.()
        return until(async () => (await tabs()).find(t => !was.includes(t)), 'terminale ' + name)
      },
      says = (id, re, w) => until(async () => re.test(await text(id)), w ?? String(re))
    /** Connects a file session without going through the tab, to test every operation. */
    const files = async (id, during) => {
      const t = 'f-' + crypto.randomUUID(),
        j = ev(
          '(t, id) => { window.__r = null; window.plancia.call("openFiles", t, id).then(r => { window.__r = r }); return 1 }',
          [t, id],
        )
      await j
      await during?.()
      const r = await until(() => ev('() => window.__r'), 'collegamento file')
      if (r.error) throw new Error(r.error)
      return t
    }
    /** Answers what is asked about names that are already there until `p` is over: the folders first, then the files. */
    const answered = async (p, file = 'Sovrascrivi', folder = 'Unisci', seen = []) => {
      let over = false
      const end = () => (over = true)
      p.then(end, end)
      while (!over) {
        const now = await ev(
          '(f, d) => { const q = document.querySelector(".clash"); if (!q) return null; const head = q.querySelector("header small").innerText; const all = q.querySelector("input[type=checkbox]"); if (all && !all.checked) all.click(); [...q.querySelectorAll(".seg button")].find(b => b.innerText.trim() === (/Cartella/.test(head) ? d : f)).click(); return head + ": " + q.querySelector(".what b").innerText }',
          [file, folder],
        )
        if (now) {
          seen.push(now)
          await sleep(120)
          if (seen.length === 1) shot('q-esiste-gia')
          await ev('() => { document.querySelector(".clash footer button:last-child")?.click(); return 1 }')
        }
        await sleep(120)
      }
      return p
    }
    /** The same tests for every remote store. */
    const all = async (t, dir, o = {}) => {
      const j = (...a) => a.join('/').replace(/\/+/g, '/')
      await val('sftpMkdir', t, j(dir, 'nuova cartella'))
      assert.equal(await val('sftpUpload', t, dir, null), 1)
      assert.equal(await answered(val('sftpUpload', t, dir, null)), 1)
      // Both stay: the new one gets a number.
      assert.equal(await answered(val('sftpUpload', t, dir, null), 'Tieni entrambi'), 1)
      const twin = val('sftpRemove', t, j(dir, 'carica (2).txt'), false)
      await click('Elimina')
      assert.equal(await twin, true)
      let l = await val('sftpList', t, dir)
      assert.deepEqual(
        l.map(e => e.name + (e.dir ? '/' : '')),
        ['nuova cartella/', 'carica.txt'],
      )
      assert.equal(l[1].size, 6)
      assert(Math.abs(l[1].mtime - Date.now() / 1000) < 90, 'ora del file ' + l[1].mtime)
      const f = j(dir, 'carica.txt'),
        r = await val('sftpRead', t, f)
      assert.equal(r.text, 'dal PC')
      const w = await val('sftpWrite', t, f, 'però €\n', r.mtime)
      assert.match(w.backup, /\.bak-/)
      assert.equal((await val('sftpRead', t, f)).text, 'però €\n')
      assert.equal((await val('sftpRead', t, w.backup)).text, 'dal PC')
      assert.match(await err('sftpWrite', t, f, 'x', r.mtime - 5), /cambiato sul server/)
      assert.match(await err('sftpRead', t, j(dir, 'no')), /non trovati/)
      await val('sftpRename', t, f, j(dir, 'nuova cartella', 'più & <b>.txt'))
      assert.match(await err('sftpRename', t, w.backup, j(dir, 'nuova cartella')), /Esiste già/)
      const no = err('sftpRemove', t, j(dir, 'nuova cartella'), true)
      await click('Elimina')
      assert.match(await no, /non è vuota/)
      const big = crypto.randomBytes(o.big ?? 30 << 20)
      await ev(
        `async (id, to, n) => { const c = (...a) => window.plancia.call(...a).then(r => { if (r.error) throw new Error(r.error); return r.value }); window.__d = 0; (async () => { const b = new Uint8Array(n).map((_, i) => i * 7 + (i >> 9)); const k = await c('sftpDropStart', id, to, b.length); for (let o = 0; o < b.length; o += 1 << 20) await window.plancia.piece(k, b.slice(o, o + (1 << 20))); await c('sftpDropEnd', id, k) })().then(() => { window.__d = 1 }, e => { window.__d = String(e) }) }`,
        [t, j(dir, 'nuova cartella', 'grande'), big.length],
      )
      const d = await until(() => ev('() => window.__d'), 'caricamento', 60000)
      assert.equal(d, 1)
      await ev(
        '(...a) => { window.__d = 0; window.plancia.call(...a).then(r => { window.__d = r.error ?? r.value }) }',
        ['sftpDownload', t, j(dir, 'nuova cartella')],
      )
      assert.equal(await until(() => ev('() => window.__d'), 'scaricamento', 60000), 2)
      const got = fs.readFileSync(T + '/salva/nuova cartella/grande')
      assert.equal(got.length, big.length)
      for (let i = 0; i < got.length; i += 997) assert.equal(got[i], (i * 7 + (i >> 9)) & 255)
      assert.equal(fs.readFileSync(T + '/salva/nuova cartella/più & _b_.txt', 'utf8'), 'però €\n')
      fs.rmSync(T + '/salva/nuova cartella', { recursive: true })
      for (const [n, isDir] of [
        ['nuova cartella/grande', false],
        ['nuova cartella/più & <b>.txt', false],
        ['nuova cartella', true],
        [path.basename(w.backup), false],
      ]) {
        const y = val('sftpRemove', t, j(dir, n), isDir)
        await click('Elimina')
        assert.equal(await y, true)
      }
      assert.deepEqual(await val('sftpList', t, dir), [])
      await val('close', t)
    }
    await part('sftp', async () => {
      const id = await add({ kind: 'sftp', name: 'Solo file', port: 22942, user: me, auth: 'key', keyId: bridge.keyId })
      fs.mkdirSync(T + '/r-sftp')
      const t = await files(id, () => click('Mi fido, continua'))
      await all(t, T + '/r-sftp')
      ok('SFTP a sé')
      await open('Solo file')
      await until(() => has('Mostra i file nascosti'), 'scheda di soli file')
      await sleep(700)
      shot('q-sftp')
    })
    await part('ftp', async () => {
      let t, py
      if (!process.env.SOLOTLS) {
        // A server with MLSD, user name and password, without TLS.
        fs.mkdirSync(T + '/r-ftp')
        py = run(
          'python3',
          [
            '-c',
            `import sys\nfrom pyftpdlib.authorizers import DummyAuthorizer as A\nfrom pyftpdlib.handlers import FTPHandler as H\nfrom pyftpdlib.servers import FTPServer as S\na=A();a.add_user('bob','se greta',sys.argv[1],perm='elradfmwMT');H.authorizer=a;H.permit_foreign_addresses=True;S(('127.0.0.1',22921),H).serve_forever()`,
            T + '/r-ftp',
          ],
          { env: { ...process.env, PYTHONPATH: S + '/usr/lib/python3/dist-packages' } },
        )
        await port(22921)
        const id = await add({ kind: 'ftp', name: 'Ftp', port: 22921, user: 'bob', password: 'se greta' })
        t = await files(id, async () => {
          await until(() => has('senza cifratura?'), 'avviso in chiaro')
          shot('q-ftp-chiaro')
          await click('Continua lo stesso')
        })
        await all(t, '/')
        ok('FTP con utente e password: avviso in chiaro, tutte le operazioni')
        const wrong = await add({ kind: 'ftp', name: 'FtpNo', port: 22921, user: 'bob', password: 'no', tls: 'none' })
        await assert.rejects(files(wrong), /Accesso rifiutato/)
        const route = await add({
          kind: 'ftp',
          name: 'FtpPonte',
          port: 22921,
          user: 'bob',
          password: 'se greta',
          tls: 'none',
          jumpId: bridge.id,
        })
        t = await files(route, () => click('Mi fido, continua').catch(() => {}))
        await all(t, '/')
        ok('FTP attraverso un server ponte, password errata spiegata')
      }
      // vsftpd: "ls" style listing, mandatory TLS and the same TLS session for the data.
      execFileSync(
        'openssl',
        [
          'req',
          '-x509',
          '-newkey',
          'rsa:2048',
          '-nodes',
          '-keyout',
          T + '/f.pem',
          '-out',
          T + '/f.crt',
          '-days',
          '9',
          '-subj',
          '/CN=ftp',
        ],
        { stdio: 'ignore' },
      )
      fs.appendFileSync(T + '/f.pem', fs.readFileSync(T + '/f.crt'))
      fs.mkdirSync(T + '/vuota')
      fs.mkdirSync(T + '/r-vs')
      const vs = (p, more) => {
        const f = `${T}/vs${p}`
        fs.writeFileSync(
          f,
          `listen=YES\nlisten_address=127.0.0.1\nlisten_port=${p}\nrun_as_launching_user=YES\nanonymous_enable=YES\nlocal_enable=NO\nwrite_enable=YES\nanon_root=${T}/r-vs\nanon_upload_enable=YES\nanon_mkdir_write_enable=YES\nanon_other_write_enable=YES\nanon_umask=022\nsecure_chroot_dir=${T}/vuota\nseccomp_sandbox=NO\nbackground=NO\nftp_username=${me}\nssl_enable=YES\nallow_anon_ssl=YES\nforce_anon_logins_ssl=YES\nforce_anon_data_ssl=YES\nssl_tlsv1=YES\nrequire_ssl_reuse=YES\nssl_ciphers=HIGH\nrsa_cert_file=${T}/f.pem\nxferlog_enable=NO\n${more}`,
        )
        fs.chmodSync(f, 0o600)
        run(sbin('vsftpd'), [f], { env })
        return port(p)
      }
      await vs(22922, '')
      await vs(22923, 'implicit_ssl=YES\n')
      t = await files(await add({ kind: 'ftp', name: 'Ftps', port: 22922 }), () => click('Mi fido, continua'))
      await all(t, T + '/r-vs')
      ok('FTPS con ripresa della sessione TLS')
      t = await files(await add({ kind: 'ftp', name: 'Ftps2', port: 22923, tls: 'implicit' }), () =>
        click('Mi fido, continua'),
      )
      await all(t, T + '/r-vs')
      ok('FTPS implicito')
      await val('settings', { pqc: true })
      t = await files(await add({ kind: 'ftp', name: 'FtpsPq', port: 22922 }))
      await all(t, T + '/r-vs')
      await val('settings', { pqc: false })
      ok('FTPS con i metodi post-quantistici sperimentali: TLS 1.3 per primo, sessione ripresa anche dopo gli invii')
      py?.kill()
      // Same address, but now someone in the middle says there is no encryption: the password must not leave.
      kids.find(k => k.spawnargs.includes(`${T}/vs22922`)).kill()
      await sleep(400)
      const got = []
      const fake = net
        .createServer(c => {
          c.on('error', () => {})
          c.write('220 ciao\r\n')
          c.on('data', d => {
            got.push(String(d))
            c.write(/^AUTH/.test(d) ? '500 no\r\n' : '230 ok\r\n')
          })
        })
        .listen(22922, '127.0.0.1')
      await assert.rejects(
        files(await add({ kind: 'ftp', name: 'Ftps3', port: 22922, user: 'bob', password: 'segretissima' })),
        /prima cifrava/,
      )
      assert.deepEqual(got, ['AUTH TLS\r\n'])
      fake.close()
      ok('FTPS: se la cifratura sparisce ci si ferma prima della password')
    })
    await part('s3', async () => {
      fs.mkdirSync(T + '/s3/dati', { recursive: true })
      const gw = spawn(
        process.env.S3GW,
        [
          '--access',
          'chiave',
          '--secret',
          'segreto/+x',
          '--port',
          '127.0.0.1:22930',
          '--region',
          'eu-central-1',
          'posix',
          T + '/s3',
        ],
        { stdio: 'ignore' },
      )
      kids.push(gw)
      await port(22930)
      const o = { kind: 's3', port: 22930, tls: 'none', region: 'eu-central-1', user: 'chiave', password: 'segreto/+x' }
      const t = await files(await add({ ...o, name: 'S3' }))
      assert.deepEqual(
        (await val('sftpList', t, '/')).map(e => e.name),
        ['dati'],
      )
      await all(t, '/dati', { big: 20 << 20 })
      ok('S3: elenco dei bucket e tutte le operazioni, file a parti')
      await assert.rejects(files(await add({ ...o, name: 'S3no', password: 'x' })), /controlla chiave e segreto/)
      const p = await files(await add({ ...o, name: 'S3ponte', bucket: 'dati', jumpId: bridge.id }), () =>
        click('Mi fido, continua').catch(() => {}),
      )
      assert.equal(await val('sftpHome', p), '/dati')
      assert.deepEqual(await val('sftpList', p, '/dati'), [])
      await val('close', p)
      ok('S3: segreto errato spiegato, e attraverso un server ponte')
    })
    // Copying, moving and deleting between folders, disks and servers. /dev/shm is another disk than the home folder.
    await part('copie', async () => {
      const F = T + '/copie',
        SHM = fs.mkdtempSync('/dev/shm/plancia-'),
        W = (n, x, mode) => fs.writeFileSync(`${F}/${n}`, x, { mode }),
        read = f => fs.readFileSync(f, 'utf8'),
        items = (...l) => l.map(p => ({ path: p, dir: fs.existsSync(p) && fs.statSync(p).isDirectory() })),
        litter = () =>
          [F, SHM]
            .flatMap(d => fs.readdirSync(d, { recursive: true }))
            .filter(f => /\.(parziale|prima)$|\.bak-/.test(f)),
        /** Is an operation still written down that nobody has looked at yet? Those found after an interruption stay for
         * ten minutes more, and so does what the editor has saved over FTP. */
        noted = () => {
          try {
            return JSON.parse(read(T + '/dati/in-corso.json')).some(e => !e.since)
          } catch {
            return false
          }
        },
        /** Starts a command and presses a button of the question it asks. */
        yes = async (button, ...a) => {
          const p = val(...a)
          await click(button)
          return p
        }
      let tree = {}
      for (const d of ['a/sito/privata', 'b', 'c']) fs.mkdirSync(`${F}/${d}`, { recursive: true })
      W('a/sito/index', '<html>', 0o644)
      W('a/sito/privata/chiave', 'segreta', 0o600)
      W('a/sito/grande', crypto.randomBytes(40 << 20))
      W('a/uno', '1111')
      fs.chmodSync(F + '/a/sito/privata', 0o700)
      fs.utimesSync(F + '/a/sito/privata/chiave', 1e9, 1e9)
      // SFTP knows times only in seconds.
      const look = (d, times = true) =>
          Object.fromEntries(
            fs.readdirSync(d, { recursive: true }).map(f => {
              const s = fs.statSync(`${d}/${f}`),
                text =
                  s.isFile() &&
                  crypto
                    .createHash('md5')
                    .update(fs.readFileSync(`${d}/${f}`))
                    .digest('hex')
              return [f, times ? [s.mode, text && Math.floor(s.mtimeMs / 1000), text] : text]
            }),
          ),
        same = (d, o) => assert.deepEqual(look(d), o)
      tree = look(F + '/a/sito')
      const id = await add({ kind: 'sftp', name: 'Copie', port: 22942, user: me, auth: 'key', keyId: bridge.keyId }),
        /** Alone this part meets the server for the first time, after the others it is already known. */
        trust = async () => {
          const there = () => ev('() => !!window.__r')
          await until(async () => (await there()) || has('Mi fido, continua'), 'identità')
          if (!(await there())) await click('Mi fido, continua')
        },
        t = await files(id, trust)
      assert.equal(await val('sftpHeld', t), null)
      assert.match(await err('sftpPaste', t, F + '/b'), /niente da incollare/)
      await val('sftpCopy', t, items(F + '/a/sito', F + '/a/uno'), false)
      assert.deepEqual(await val('sftpHeld', t), { tab: t, paths: [F + '/a/sito', F + '/a/uno'], cut: false })
      assert.deepEqual(await val('sftpPaste', t, F + '/b'), { done: 4, names: ['sito', 'uno'], skipped: [] })
      same(F + '/b/sito', tree)
      // A second time there is something to replace; a copy next to its original gets another name.
      fs.writeFileSync(F + '/b/sito/index', 'vecchio')
      const seen = []
      assert.equal((await answered(val('sftpPaste', t, F + '/b'), 'Sovrascrivi', 'Unisci', seen)).done, 4)
      assert.deepEqual(seen, ['Cartella 1 di 1: sito', 'File 1 di 4: uno'])
      same(F + '/b/sito', tree)
      // Both stay, or nothing is done.
      const both = await answered(val('sftpPaste', t, F + '/b'), 'Tieni entrambi', 'Tieni entrambi')
      assert.deepEqual([both.done, both.names], [4, ['sito (2)', 'uno (2)']])
      same(F + '/b/sito (2)', tree)
      assert.deepEqual(await answered(val('sftpPaste', t, F + '/b'), 'Salta', 'Salta'), {
        done: 0,
        names: [],
        skipped: [],
        left: 2,
      })
      for (const n of ['sito (2)', 'uno (2)']) fs.rmSync(`${F}/b/${n}`, { recursive: true })
      assert.deepEqual((await val('sftpPaste', t, F + '/a')).names, ['sito (2)', 'uno (2)'])
      same(F + '/a/sito (2)', tree)
      ok('copia sullo stesso server: permessi, orari, domanda unica, nome nuovo accanto')
      const l = items(F + '/a/sito (2)', F + '/a/uno (2)', F + '/b/sito', F + '/b/uno')
      assert.deepEqual(await yes('Elimina', 'sftpDeleteMany', t, l), { done: 12, names: [], skipped: [] })
      assert.deepEqual([fs.readdirSync(F + '/a').sort(), fs.readdirSync(F + '/b')], [['sito', 'uno'], []])
      ok('eliminazione di più cartelle con una domanda')
      // Cut: the first paste uses it up. To another disk and back.
      await val('sftpCopy', t, items(F + '/a/sito', F + '/a/uno'), true)
      const { hint, ...moved } = await val('sftpPaste', t, SHM)
      assert.deepEqual(moved, { done: 2, names: ['sito', 'uno'], skipped: [] })
      assert.match(hint, /Attributi estesi/)
      same(SHM + '/sito', tree)
      assert.deepEqual([fs.readdirSync(F + '/a'), await val('sftpHeld', t)], [[], null])
      assert.deepEqual(
        (await yes('Sposta', 'sftpSend', t, F + '/c', t, items(SHM + '/sito', SHM + '/uno'), true)).done,
        2,
      )
      same(F + '/c/sito', tree)
      assert.deepEqual(fs.readdirSync(SHM), [])
      ok('spostamento su un altro disco e ritorno: tutto uguale, originali tolti')
      // Another tab is another connection, even to the same server: there it copies.
      const u = await files(id)
      await val('sftpCopy', t, items(F + '/c/uno'), true)
      assert.match((await val('sftpPaste', u, F + '/a')).hint, /non spostato: gli originali sono ancora in/)
      assert.deepEqual([read(F + '/a/uno'), read(F + '/c/uno')], ['1111', '1111'])
      await val('sftpCopy', u, items(F + '/a/uno'), false)
      await val('close', u)
      assert.equal(await val('sftpHeld', t), null)
      ok('fra due schede si copia, e chiudendone una si dimentica')
      assert.equal((await val('sftpDownloadMany', t, items(F + '/c/sito', F + '/c/uno'))).done, 4)
      assert.deepEqual(look(T + '/salva/sito', false), look(F + '/c/sito', false))
      assert.equal((await answered(val('sftpDownloadMany', t, items(F + '/c/uno')))).done, 1)
      const twice = await answered(val('sftpDownloadMany', t, items(F + '/c/uno')), 'Tieni entrambi')
      assert.deepEqual([twice.done, twice.names], [1, ['uno (2)']])
      fs.rmSync(T + '/salva/uno (2)')
      ok('scaricamento di più elementi, con domanda')
      // Files copied in the file manager.
      fs.mkdirSync(T + '/dal pc/dentro', { recursive: true })
      fs.writeFileSync(T + '/dal pc/dentro/è.txt', 'dal file manager')
      fs.symlinkSync('/', T + '/dal pc/tutto')
      fs.mkdirSync(T + '/gestore')
      fs.writeFileSync(T + '/gestore/package.json', '{"name":"gestore","main":"m.js"}')
      fs.writeFileSync(T + '/gestore/m.js', "require('electron').app.whenReady()")
      const manager = await require('playwright-core')._electron.launch({
        executablePath: require('electron'),
        args: ['--no-sandbox', T + '/gestore'],
        env: { ...process.env, DISPLAY: D },
      })
      try {
        await val('sftpCopy', t, items(F + '/c/uno'), false)
        await manager.evaluate(
          ({ clipboard, ClipboardItem }, l) => clipboard.write([new ClipboardItem({ 'text/uri-list': l })]),
          `file://${encodeURI(T + '/dal pc')}\r\n`,
        )
        // Something was copied here before: any program could have taken its place, so this once it is asked.
        assert(await val('sftpHeld', t))
        const asked = val('sftpPaste', t, F + '/b')
        await until(() => has('dal pc'), 'domanda')
        // The panel has a button with the same name.
        await ev('() => [...document.querySelectorAll(".btn.main")].find(b => b.innerText.trim() === "Carica").click()')
        const o = await asked
        assert.deepEqual([o.done, o.names, o.skipped.length], [1, ['dal pc'], 1])
        fs.rmSync(F + '/b/dal pc', { recursive: true })
        assert.equal((await val('sftpPaste', t, F + '/b')).done, 1)
        assert.equal(read(F + '/b/dal pc/dentro/è.txt'), 'dal file manager')
        assert(!fs.existsSync(F + '/b/dal pc/tutto'))
      } finally {
        await manager.close()
      }
      ok('incolla i file copiati nel gestore file, senza seguire i collegamenti')
      // The line drops halfway: the next opening of the session puts everything in order.
      const list = () => fs.readdirSync(F + '/b').length
      fs.writeFileSync(F + '/c/enorme', '')
      fs.truncateSync(F + '/c/enorme', 3e9)
      const v = await files(id)
      await val('sftpCopy', t, items(F + '/c/enorme'), false)
      const n = list(),
        cut = err('sftpPaste', v, F + '/b')
      await until(() => litter().length === 1, 'copia in corso')
      const under = p =>
        execFileSync('ps', ['-eo', 'pid,ppid'], { encoding: 'utf8' })
          .split('\n')
          .map(l => l.trim().split(/\s+/).map(Number))
          .filter(l => l[1] === p)
          .flatMap(l => [l[0], ...under(l[0])])
      for (const p of under(sshd.pid)) process.kill(p, 'SIGKILL')
      assert.doesNotMatch(await cut, /^$|nessuna risposta/)
      assert.equal(litter().length, 1)
      // The session leads another way by now: that could be another server, and nothing is touched there.
      const here = (await val('state')).sessions.find(s => s.id === id)
      await val('sessionSave', { ...here, jumpId: bridge.id })
      const elsewhere = await files(id, () => click('Mi fido, continua').catch(() => {}))
      await val('sftpList', elsewhere, F)
      await until(() => has('portava a un altro server'), 'avviso')
      assert.equal(litter().length, 1)
      await val('close', elsewhere)
      await val('sessionSave', here)
      const z = await files(id)
      await val('sftpList', z, F)
      await until(() => !litter().length && !noted(), 'pulizia alla riapertura')
      assert.deepEqual([list(), noted()], [n, false])
      ok('linea caduta a metà copia: alla riapertura nessun avanzo')
      // Stopped by hand, or by closing the tab: nothing is left at once.
      for (const [how, w] of [
        ['sftpStop', await files(id)],
        ['close', await files(id)],
      ]) {
        await val('sftpCopy', z, items(F + '/c/enorme'), false)
        const stopped = val('sftpPaste', w, F + '/b')
        await until(() => litter().length === 1, 'copia in corso')
        await val(how, w)
        assert.equal(await stopped, null)
        assert.deepEqual([litter(), list(), noted()], [[], n, false])
      }
      // The tab it reads from has a button too, but that one is for what was started there. Closing it ends the copy, and
      // then nobody must believe that it has finished.
      const [from, to] = [await files(id), await files(id)]
      await val('sftpCopy', from, items(F + '/c/enorme'), false)
      const lost = err('sftpPaste', to, F + '/b')
      await until(() => litter().length === 1, 'copia in corso')
      await val('sftpStop', from)
      await sleep(300)
      assert.equal(litter().length, 1)
      await val('close', from)
      assert.match(await lost, /non è più aperta/)
      assert.deepEqual([litter(), list(), noted()], [[], n, false])
      await val('close', to)
      fs.rmSync(F + '/c/enorme')
      ok('fermata a mano o chiudendo una scheda: nessun avanzo, e non in silenzio')
      // Names that end with a line break, like those macOS gives, and one that is taken.
      fs.writeFileSync(F + '/c/Icon\r', 'mac')
      await val('sftpCopy', z, [{ path: F + '/c/Icon\r', dir: false }, ...items(F + '/c/uno')], false)
      fs.mkdirSync(F + '/d')
      assert.equal((await val('sftpPaste', z, F + '/d')).done, 2)
      assert.equal(read(F + '/d/Icon\r'), 'mac')
      assert.match(await err('sftpMkdir', z, F + '/d'), /Esiste già/)
      for (const p of [F + '/d', F + '/c/Icon\r']) fs.rmSync(p, { recursive: true })
      // Locking forgets what was copied, but what is running goes on to the end.
      const o = await files(id)
      fs.writeFileSync(F + '/c/lungo', crypto.randomBytes(300 << 20))
      await val('sftpCopy', z, items(F + '/c/lungo'), false)
      await ev('(...a) => { window.__d = 0; window.plancia.call(...a).then(r => { window.__d = r }) }', [
        'sftpPaste',
        o,
        F + '/b',
      ])
      await until(() => litter().length === 1, 'copia in corso')
      await val('lock')
      assert.equal(litter().length, 1, 'troppo veloce: la prova non dice niente')
      assert.deepEqual(await until(() => ev('() => window.__d'), 'copia', 60000), {
        value: { done: 1, names: ['lungo'], skipped: [] },
      })
      await val('unlock', 'password-di-prova')
      assert.equal(await val('sftpHeld', z), null)
      assert(fs.readFileSync(F + '/b/lungo').equals(fs.readFileSync(F + '/c/lungo')))
      fs.rmSync(F + '/b/lungo')
      fs.rmSync(F + '/c/lungo')
      // So does what is being dragged into the window, with the files that follow. A drag that begins now doesn't.
      const start = (tab, n) => val('sftpDropStart', tab, `${F}/b/tirata/${n}`, 3, false, Date.now()),
        end = async k => {
          await ev('async k => { await window.plancia.piece(k, new Uint8Array([100, 97, 10])); return 1 }', [k])
          await val('sftpDropEnd', o, k)
        }
      const first = await start(o, 'uno')
      await val('lock')
      await end(first)
      await end(await start(o, 'due'))
      assert.match(await err('sftpDropStart', z, F + '/b/tre', 3), /bloccata/)
      assert.match(await err('sftpList', o, F), /bloccata/)
      await val('unlock', 'password-di-prova')
      assert.deepEqual(
        ['uno', 'due'].map(n => read(`${F}/b/tirata/${n}`).trim()),
        ['da', 'da'],
      )
      fs.rmSync(F + '/b/tirata', { recursive: true })
      // What was in the question may be replaced, but only as it was then.
      const drag = async (shown, meanwhile) => {
        const f = `${F}/b/sopra`
        fs.writeFileSync(f, 'vecchio')
        const l = [{ path: 'sopra', dir: false, size: 3, time: 1 }]
        if (shown) assert.deepEqual(await answered(val('sftpDropAsk', o, F + '/b', l)), { called: {}, left: [] })
        meanwhile?.(f)
        const why = await (async () => end(await val('sftpDropStart', o, f, 3, true, Date.now())))().then(
          () => '',
          e => e.message,
        )
        return [why, read(f)]
      }
      assert.deepEqual(await drag(true), ['', 'da\n'])
      const [why, kept] = await drag(true, f => fs.writeFileSync(f, 'lavoro altrui'))
      assert.match(why, /cambiato sul server/)
      assert.equal(kept, 'lavoro altrui')
      const [unasked, still] = await drag(false)
      assert.match(unasked, /Esiste già/)
      assert.equal(still, 'vecchio')
      assert.deepEqual(await answered(val('sftpDropAsk', o, F + '/b', [{ path: 'sopra' }]), 'Tieni entrambi'), {
        called: { sopra: 'sopra (2)' },
        left: [],
      })
      fs.rmSync(F + '/b/sopra')
      assert.deepEqual(litter(), [])
      ok('trascinamento sopra un file: solo quello della domanda, com’era allora')
      assert.deepEqual([litter(), noted()], [[], false])
      // While something is under way the password stays: what is written down is encrypted with its key.
      const late = await start(o, 'uno')
      assert.match(await err('password', 'password-di-prova', 'un-altra-password'), /trasferimenti/)
      await val('sftpDropCancel', o, late)
      await until(() => !noted() && !litter().length, 'annullato')
      assert(!fs.existsSync(F + '/b/tirata'))
      ok('blocco durante il trascinamento: i file arrivano, uno nuovo no')
      for (const x of [z, o]) await val('close', x)
      ok('blocco a metà copia: la copia finisce, gli appunti si dimenticano')
      // Between protocols: SFTP → FTP → S3 → SFTP.
      fs.mkdirSync(T + '/r-ftp2')
      fs.mkdirSync(T + '/s3b/dati', { recursive: true })
      const py = run(
        'python3',
        [
          '-c',
          `import sys\nfrom pyftpdlib.authorizers import DummyAuthorizer as A\nfrom pyftpdlib.handlers import FTPHandler as H\nfrom pyftpdlib.servers import FTPServer as S\na=A();a.add_user('bob','x',sys.argv[1],perm='elradfmwMT');H.authorizer=a;S(('127.0.0.1',22926),H).serve_forever()`,
          T + '/r-ftp2',
        ],
        { env: { ...process.env, PYTHONPATH: S + '/usr/lib/python3/dist-packages' } },
      )
      const gw = run(process.env.S3GW, [
        '--access',
        'chiave',
        '--secret',
        'segreto',
        '--port',
        '127.0.0.1:22931',
        '--region',
        'eu-central-1',
        'posix',
        T + '/s3b',
      ])
      await port(22926)
      await port(22931)
      const a = await files(id),
        f = await files(await add({ kind: 'ftp', name: 'Ftp2', port: 22926, user: 'bob', password: 'x', tls: 'none' })),
        s = await files(
          await add({
            kind: 's3',
            name: 'S32',
            port: 22931,
            tls: 'none',
            region: 'eu-central-1',
            user: 'chiave',
            password: 'segreto',
          }),
        ),
        send = (to, dir, from, l) => val('sftpSend', to, dir, from, l, false),
        content = d => look(d, false),
        want = content(F + '/c/sito')
      assert.equal((await send(f, '/', a, items(F + '/c/sito'))).done, 3)
      assert.deepEqual(content(T + '/r-ftp2/sito'), want)
      assert.match(await err('sftpSend', s, '/', f, [{ path: '/sito', dir: true }], false), /Scegli prima un bucket/)
      assert.equal((await send(s, '/dati', f, [{ path: '/sito', dir: true }])).done, 3)
      assert.deepEqual((await val('sftpList', s, '/dati/sito')).map(e => e.name).sort(), ['grande', 'index', 'privata'])
      assert.equal((await send(a, F + '/a', s, [{ path: '/dati/sito', dir: true }])).done, 3)
      assert.deepEqual(content(F + '/a/sito'), want)
      // On each of them: a copy next to the original, a move to a free name and one in place of a file, deleting it all.
      for (const [q, d, there] of [
        [f, '/', T + '/r-ftp2'],
        [s, '/dati/', T + '/s3b/dati'],
      ]) {
        const it = (n, dir) => ({ path: d + n, dir })
        await val('sftpMkdir', q, d + 'altra')
        assert.deepEqual((await send(q, d + 'sito', q, [it('sito/index', false)])).names, ['index (2)'])
        fs.writeFileSync(there + '/altra/index', 'vecchio')
        const move = (button, n) => yes(button, 'sftpSend', q, d + 'altra', q, [it(n, false)], true)
        // In place of a file only a server that does it in one step: here it isn't even offered.
        const go = val('sftpSend', q, d + 'altra', q, [it('sito/index', false)], true)
        await until(() => has('copialo invece di spostarlo'), 'perché no')
        assert(!(await has('Sovrascrivi')))
        const no = await answered(go, 'Salta')
        assert.deepEqual([no.done, no.left, read(there + '/altra/index')], [0, 1, 'vecchio'])
        fs.rmSync(there + '/altra/index')
        assert.deepEqual(await move('Sposta', 'sito/index'), { done: 1, names: ['index'], skipped: [] })
        assert.deepEqual(await move('Sposta', 'sito/index (2)'), { done: 1, names: ['index (2)'], skipped: [] })
        assert.deepEqual([read(there + '/altra/index'), read(there + '/altra/index (2)')], ['<html>', '<html>'])
        assert.deepEqual(fs.readdirSync(there + '/sito').sort(), ['grande', 'privata'])
        // This FTP server describes the link as if it were the folder: deleting must not go through it.
        fs.mkdirSync(there + '/.altrove')
        fs.writeFileSync(there + '/.altrove/mio', 'resta')
        if (q === f) fs.symlinkSync('../.altrove', there + '/sito/fuori')
        assert.deepEqual((await yes('Elimina', 'sftpDeleteMany', q, [it('sito', true), it('altra', true)])).skipped, [])
        assert.equal(read(there + '/.altrove/mio'), 'resta')
        assert.deepEqual(
          fs.readdirSync(there).filter(n => !n.startsWith('.')),
          [],
        )
        await val('close', q)
      }
      py.kill()
      gw.kill()
      assert.deepEqual(litter(), [])
      await val('close', a)
      await val('close', t)
      fs.rmSync(SHM, { recursive: true })
      ok("da un protocollo all'altro: SFTP, FTP, S3 e ritorno")
    })
    await part('telnet', async () => {
      fs.writeFileSync(
        T + '/bin/entra',
        '#!/bin/bash\nread -p "srv login: " u; read -s -p "Password: " p; echo; [ "$u:$p" = "bob:segreta" ] && PS1="dentro$ " exec bash --norc -i || echo NO\n',
        { mode: 0o755 },
      )
      run(
        bin('socat'),
        [
          'TCP-LISTEN:22923,bind=127.0.0.1,reuseaddr,fork'.replace('22923', '22924'),
          `EXEC:${sbin('telnetd')} -h -E ${T}/bin/entra,nofork`,
        ],
        { env },
      )
      await port(22924)
      await add({ kind: 'telnet', name: 'Telnet', port: 22924, user: 'bob', password: 'segreta' })
      const t = await term('Telnet')
      await says(t, /dentro\$ ?$/, 'accesso automatico')
      await val('write', t, 'stty size; echo però $TERM\r')
      await says(t, /però xterm-256color/)
      const z = await ev('i => { const t = window.__terms[i]; return t.rows + " " + t.cols }', [t])
      assert((await text(t)).includes(z), 'misura ' + z)
      shot('q-telnet')
      await val('write', t, 'exit\r')
      await until(() => has('Sessione terminata'), 'fine')
      ok('Telnet vero: accesso automatico, misura, accenti')
      const web = http.createServer((q, r) => r.end('ciao da ' + q.url))
      await new Promise(r => web.listen(22951, '127.0.0.1', r))
      await add({ kind: 'telnet', name: 'Porta', port: 22951 })
      const w = await term('Porta')
      await sleep(400)
      await val('write', w, 'GET /xz\x7f HTTP/1.0\r')
      await val('write', w, '\r')
      await says(w, /ciao da \/x$/m)
      assert.match(await text(w), /^GET \/x HTTP\/1\.0/)
      web.close()
      ok('Telnet su una porta qualunque: eco e correzione in locale')
      // A server that no longer reads: the queue has a ceiling, a notice appears and the tab closes at once all the
      // same.
      const deaf = net.createServer(c => {
        c.on('error', () => {})
        c.write(Buffer.from([255, 251, 1]))
        c.pause()
      })
      await new Promise(r => deaf.listen(22952, '127.0.0.1', r))
      await add({ kind: 'telnet', name: 'Sordo', port: 22952 })
      const s = await term('Sordo')
      await sleep(400)
      for (let i = 0; i < 8; i++)
        await ev('i => window.plancia.call("write", i, "x".repeat(3 << 20)).then(() => 1)', [s])
      await until(() => has('Sordo non sta ricevendo'), 'avviso')
      const t0 = Date.now()
      await val('close', s)
      await until(
        () => !execFileSync('ss', ['-tnpH', 'dport', '=', ':22952'], { encoding: 'utf8' }).includes('plancia'),
        'chiusura',
        3000,
      )
      assert(Date.now() - t0 < 2500)
      deaf.close()
      ok('server che non legge: coda limitata, avviso, chiusura immediata')
    })
    await part('rsh', async () => {
      let head = '',
        got = Buffer.alloc(0)
      const s = net.createServer(c => {
        let first = true
        c.on('data', d => {
          if (first) {
            head = d.toString('latin1')
            first = false
            c.write('\0benvenuto$ ')
          } else {
            got = Buffer.concat([got, d])
            if (d.includes(13)) c.write('\r\nfatto$ ')
          }
        }).on('error', () => {})
      })
      await new Promise(r => s.listen(22913, '127.0.0.1', r))
      await add({ kind: 'rsh', name: 'Rsh', port: 22913, user: 'bob' })
      const t = await term('Rsh')
      await says(t, /benvenuto\$/)
      assert.equal(head.split('\0')[2], 'bob')
      assert.match(head, /xterm-256color\/38400\0$/)
      await val('write', t, 'ls\r')
      await says(t, /fatto\$/)
      assert.equal(got.subarray(0, 4).toString('latin1'), '\xff\xffss')
      ok('RSH (rlogin): saluto, utente, misura')
      s.close()
    })
    await part('seriale', async () => {
      run(bin('socat'), [`PTY,link=${T}/ttyA,raw,echo=0`, 'EXEC:bash --norc -i,pty,setsid,ctty,stderr'], {
        env: { ...env, PS1: 'console$ ' },
      })
      await until(() => fs.existsSync(T + '/ttyA'), 'seriale finta')
      await add({ kind: 'seriale', name: 'Console', host: T + '/ttyA', baud: 9600, line: '8N1' })
      const t = await term('Console')
      await sleep(500)
      await val('write', t, 'echo $((6*7))però\r')
      await says(t, /42però/)
      shot('q-seriale')
      const x1 = await add({ kind: 'seriale', name: 'Manca', host: '/dev/ttyNO' })
      assert.match(await err('openSession', 'z', x1, 80, 24), /non c'è/)
      ok('seriale: scrive, legge, porta mancante spiegata')
    })
    await part('mosh', async () => {
      await add({ kind: 'mosh', name: 'Mosh', port: 22942, user: me, auth: 'key', keyId: bridge.keyId })
      const t = await term('Mosh', () => click('Mi fido, continua').catch(() => {}))
      await says(t, /[$#>] ?$/, 'prompt')
      await val('write', t, 'echo però-$((6*7))\r')
      await says(t, /però-42/)
      shot('q-mosh')
      const p = execFileSync('ps', ['-eo', 'args'], { encoding: 'utf8' })
        .split('\n')
        .filter(l => /mosh-client .*127/.test(l))
      assert(p.length && !p.some(l => /[A-Za-z0-9+/]{22}$/.test(l)))
      await val('write', t, 'exit\r')
      await until(() => has('Terminato'), 'fine')
      ok('Mosh vero, chiave mai negli argomenti')
    })
    await part('vnc', async () => {
      fs.writeFileSync(T + '/vp', execFileSync(bin('tigervncpasswd'), ['-f'], { input: 'segreta\n', env }))
      const V = (n, p, ...a) => {
        run(
          bin('Xtigervnc'),
          [':' + n, '-geometry', '1024x700', '-rfbport', String(p), '-localhost', '-AcceptSetDesktopSize=1', ...a],
          { env },
        )
        return port(p)
      }
      await V(96, 22996, '-SecurityTypes', 'VncAuth', '-PasswordFile', T + '/vp')
      const id = await add({ kind: 'vnc', name: 'Vnc', port: 22996 }),
        w = 'desk-' + id
      await open('Vnc')
      const state = () =>
        ev(
          '() => { const c = document.querySelector(".rdp canvas"); return c && !document.querySelector(".over") ? [c.width, c.height] : null }',
          [],
          w,
        ).catch(() => null)
      await fill('Password', 'segreta', w)
      await click('Collegati', w)
      await until(state, 'desktop VNC')
      const vx = (...a) =>
        execFileSync('xdotool', a, { env: { ...process.env, DISPLAY: ':96' }, encoding: 'utf8' }).trim()
      const g = await until(async () => {
        const z = vx('getdisplaygeometry').split(' ').map(Number),
          b = await ev(
            '() => { const r = document.querySelector(".rdp-box").getBoundingClientRect(); return [r.width, r.height].map(Math.floor) }',
            [],
            w,
          )
        return Math.abs(z[0] - b[0]) < 3 && Math.abs(z[1] - b[1]) < 3 && z
      }, 'misura che segue la finestra')
      const wid = x('search', '--name', '^Vnc – Plancia$').split('\n')[0]
      x('windowactivate', '--sync', wid)
      x('mousemove', '--window', wid, '400', '400')
      await sleep(300)
      const m1 = vx('getmouselocation')
      x('mousemove', '--window', wid, '500', '430')
      await sleep(400)
      const m2 = vx('getmouselocation'),
        n = m => /x:(\d+) y:(\d+)/.exec(m).slice(1).map(Number)
      assert.deepEqual([n(m2)[0] - n(m1)[0], n(m2)[1] - n(m1)[1]], [100, 30])
      execFileSync('xsetroot', ['-solid', '#2060a0'], { env: { ...process.env, DISPLAY: ':96' } })
      await until(
        async () =>
          (await ev(
            '() => [...document.querySelector(".rdp canvas").getContext("2d").getImageData(60, 60, 1, 1).data].join()',
            [],
            w,
          )) === '32,96,160,255',
        'colori',
      )
      await sleep(300)
      shot('q-vnc')
      ok(`VNC in finestra propria: password, ${g.join(' × ')}, mouse`)
      // Clipboard: nothing leaves by itself, the text goes with the Incolla (paste) button, and what is typed right
      // after stays after.
      fs.mkdirSync(T + '/far')
      fs.writeFileSync(T + '/far/package.json', '{"name":"far","main":"m.js"}')
      fs.writeFileSync(
        T + '/far/m.js',
        `const{app,BrowserWindow}=require('electron');app.whenReady().then(()=>new BrowserWindow({x:0,y:0,width:700,height:500}).loadURL('data:text/html,<title>lontano</title><textarea autofocus style="position:fixed;inset:0;width:100vw;height:100vh"></textarea>'))`,
      )
      const far = await require('playwright-core')._electron.launch({
          executablePath: require('electron'),
          args: ['--no-sandbox', T + '/far'],
          env: { ...process.env, DISPLAY: ':96' },
        }),
        page = await far.firstWindow(),
        there = () => far.evaluate(({ clipboard }) => clipboard.readText()),
        box = () => page.evaluate(() => document.querySelector('textarea').value)
      try {
        const F = await until(() => vx('search', '--name', '^lontano$').split('\n').at(-1), 'finestra lontana')
        vx('windowfocus', F)
        await val('copy', 'segreto del PC')
        x('mousemove', '--window', wid, '20', '10')
        await sleep(300)
        x('mousemove', '--window', wid, '300', '300', 'click', '1')
        await sleep(1200)
        assert.notEqual(await there(), 'segreto del PC')
        x('key', 'a')
        await until(async () => (await box()) === 'a', 'tastiera')
        x('key', 'ctrl+v')
        x('type', '--delay', '5', 'dopo')
        await until(async () => (await box()) === 'asegreto del PCdopo', 'incolla, poi il resto')
        await val('copy', 'secondo')
        x('key', 'shift+Insert')
        await until(async () => (await box()) === 'asegreto del PCdoposecondo', 'Maiusc+Ins')
        x('key', 'ctrl+v')
        x('key', 'b')
        await until(async () => (await box()) === 'asegreto del PCdoposecondosecondob', 'di nuovo lo stesso')
        ok("VNC: gli appunti partono solo incollando, nell'ordine giusto")
        await val('copy', 'col pulsante')
        await click('Invia appunti', w)
        await until(async () => (await there()) === 'col pulsante', 'pulsante')
        await far.evaluate(({ clipboard }) => clipboard.writeText('da lontano'))
        x('mousemove', '--window', wid, '310', '310', 'click', '1')
        await until(async () => (await val('paste', true)) === 'da lontano', 'dal remoto al PC')
        shot('q-vnc-appunti')
        const old = (await val('state')).sessions.find(s => s.id === id)
        await val('sessionSave', { ...old, noClip: true })
        await val('copy', 'riservato')
        assert.equal(await ev('async i => (await window.plancia.call("vncPaste", i)).value', [id], w), null)
        await until(
          async () =>
            !(await ev(
              '() => [...document.querySelectorAll("button")].some(b => b.innerText.trim() === "Invia appunti")',
              [],
              w,
            )),
          'pulsante tolto',
        )
        x('key', 'ctrl+v')
        await sleep(700)
        assert(!(await box()).includes('riservato'))
        assert(!(await there()).includes('riservato'))
        await far.evaluate(({ clipboard }) => clipboard.writeText('non deve arrivare'))
        await sleep(1000)
        assert.equal(await val('paste', true), 'riservato')
        ok('VNC: appunti spenti nella sessione, nei due versi')
      } finally {
        await far.close().catch(() => {})
      }
      assert.match(
        await ev('async id => (await window.plancia.call("sessionDelete", id)).error', [id], w),
        /Non consentito/,
      )
      await val('deskCommand', id, 'chiudi').catch(() => {})
      await ev('id => { void window.plancia.call("deskCommand", id, "chiudi") }', [id], w).catch(() => {})
      await until(async () => !(await val('state')).desks.length, 'chiusura')
      await val('settings', { rdpTabs: true })
      await V(95, 22995, '-SecurityTypes', 'None')
      await add({ kind: 'vnc', name: 'VncPonte', port: 22995, jumpId: bridge.id })
      await open('VncPonte')
      await click('Mi fido, continua').catch(() => {})
      await until(
        () =>
          ev(
            '() => { const c = document.querySelector(".rdp canvas"); return c && c.width > 300 && !document.querySelector(".over") }',
          ),
        'VNC in scheda',
      )
      shot('q-vnc-scheda')
      ok('VNC in scheda, attraverso un server ponte')
      const no = await add({ kind: 'vnc', name: 'VncNo', port: 22996, password: 'errata' })
      void no
      await open('VncNo')
      await until(() => has('Password VNC errata'), 'password errata')
      ok('VNC: password errata spiegata')
    })
    // Someone in the middle chooses what to offer: here a fake VNC server states its types and notes what it receives
    // afterwards.
    await part('vnc-finto', async () => {
      let types = [],
        got = []
      const s = net.createServer(c => {
        let step = 0
        c.on('error', () => {}).on('data', d => {
          if (step++ === 0) c.write(Buffer.from([types.length, ...types]))
          else got.push(...d)
        })
        c.write('RFB 003.008\n')
      })
      await new Promise(r => s.listen(22997, '127.0.0.1', r))
      await val('settings', { rdpTabs: true })
      const go = async (name, offer, more = {}) => {
        types = offer
        got = []
        const id = await add({ kind: 'vnc', name, port: 22997, password: 'segreta', ...more })
        await open(name)
        return id
      }
      await go('Scelta', [2, 1, 19, 6])
      await until(() => got.length, 'scelta')
      assert.deepEqual(got, [6])
      await go('Scelta2', [1, 2, 19])
      await until(() => got.length, 'scelta')
      assert.deepEqual(got, [2])
      await go('Chiaro', [19], { user: 'bob' })
      await until(() => has('Mandare la password a Chiaro senza cifratura?'), 'avviso in chiaro')
      await click('Annulla')
      await sleep(500)
      assert.deepEqual(got, [])
      await go('Ignoto', [77])
      await until(() => has('che Plancia non conosce (77)'), 'tipo ignoto')
      assert.deepEqual(got, [])
      await go('Anonimo', [30], { user: 'bob' })
      await until(() => has('senza sapere chi risponde?'), 'avviso senza identità')
      await click('Annulla')
      await sleep(400)
      assert.deepEqual(got, [])
      s.close()
      const seen = [],
        z = net.createServer(c => {
          c.on('error', () => {}).on('data', d => seen.push(...d))
          c.write('RFB 000.000\n')
        })
      await new Promise(r => z.listen(22998, '127.0.0.1', r))
      await open(await add({ kind: 'vnc', name: 'Zero', port: 22998, password: 'segreta' }).then(() => 'Zero'))
      await sleep(2500)
      assert.deepEqual(seen, [])
      z.close()
      ok('VNC: versione inventata rifiutata, tipi senza identità solo dopo conferma')
      ok('VNC: vince il tipo più sicuro, password in chiaro solo dopo conferma')
    })
    await part('aspetto', async () => {
      await click('Nuova sessione (Ctrl+N)')
      await sleep(600)
      for (const k of ['Seriale', 'FTP', 'S3', 'VNC', 'Pagina web']) {
        await click(k)
        await sleep(500)
        shot('e-' + k.replace(' ', ''))
      }
    })
    await part('xdmcp', async () => {
      const u = dgram.createSocket('udp4'),
        got = new Promise(r => u.on('message', r))
      await new Promise(r => u.bind(22977, '127.0.0.1', r))
      await val('openExternal', await add({ kind: 'xdmcp', name: 'Xdm', port: 22977 }))
      const m = await Promise.race([got, sleep(8000)])
      assert(m && m.readUInt16BE(0) === 1 && m.readUInt16BE(2) === 2, 'richiesta Query')
      shot('q-xdmcp')
      execFileSync('pkill', ['-x', 'Xephyr'])
      await until(() => has('non risponde a XDMCP'), 'avviso')
      u.close()
      ok('XDMCP: Xephyr interroga il server, avviso se non risponde')
    })
    await part('browser', async () => {
      const hits = [],
        web = http.createServer((q, r) => {
          hits.push(q.headers.host)
          r.end('<title>interna</title>')
        })
      await new Promise(r => web.listen(22952, '127.0.0.1', r))
      assert.match(
        await err('sessionSave', { kind: 'browser', url: 'javascript:alert(1)', name: 'x', folder: '' }),
        /non valido/,
      )
      const id = await add({ kind: 'browser', name: 'Pagina', url: 'http://localhost:22952/x', jumpId: bridge.id })
      const j = val('openExternal', id)
      await click('Mi fido, continua').catch(() => {})
      await j
      await until(() => hits.length, 'pagina', 30000)
      const args = execFileSync('ps', ['-eo', 'pid,args'], { encoding: 'utf8' })
        .split('\n')
        .filter(l => l.includes(id))
      assert(args.some(l => /--proxy-server=socks5:\/\/127\.0\.0\.1:\d+/.test(l)))
      sshd.kill('SIGSTOP')
      sshd.kill('SIGCONT')
      const main = args.find(l => !l.includes('--type='))
      process.kill(Number(main.trim().split(' ')[0]))
      web.close()
      ok('pagina web interna attraverso un server ponte')
    })
    assert(!P.gone, 'Plancia si è chiusa')
    console.log('Tutto bene')
  } catch (e) {
    code = 1
    shot('errore')
    console.log('FALLITO', e)
  }
  for (const k of kids.reverse())
    try {
      k.kill('SIGKILL')
    } catch {}
  try {
    execFileSync('pkill', ['-x', 'mosh-server'])
  } catch {}
  await sleep(300)
  fs.rmSync(T, { recursive: true, force: true })
  process.exit(code)
})()
