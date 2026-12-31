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
    /** The same tests for every remote store. */
    const all = async (t, dir, o = {}) => {
      const j = (...a) => a.join('/').replace(/\/+/g, '/')
      await val('sftpMkdir', t, j(dir, 'nuova cartella'))
      assert.equal(await val('sftpUpload', t, dir, null), 1)
      {
        const p = val('sftpUpload', t, dir, null)
        await click('Sovrascrivi')
        assert.equal(await p, 1)
      }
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
