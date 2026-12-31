// Tests in Rust what is different on Windows: Files and tunnels towards Windows' OpenSSH, AI from .cmd, VcXsrv,
// WireGuard, serial ports, WSL. Each part is independent. On Linux it runs with sshd and the test X server.
const {
    launch,
    T,
    WIN,
    kids,
    sleep,
    ok,
    run,
    shot,
    until,
    execFileSync,
    fs,
    os,
    path,
    assert,
    Server,
    utils,
  } = require('./rust-base.cjs'),
  http = require('http'),
  crypto = require('crypto')
const only = process.env.SOLO ? process.env.SOLO.split(',') : undefined,
  bad = [],
  part = async (n, f) => {
    if (only && !only.includes(n)) return
    console.log(n)
    try {
      await f()
    } catch (e) {
      bad.push(n)
      console.log('  NO  ' + n + ':', e.stack?.split('\n').slice(0, 4).join('\n'))
      shot('errore-' + n)
      try {
        console.log(
          fs
            .readFileSync(path.join(T, 'dati', 'log.txt'), 'utf8')
            .split('\n')
            .slice(-60)
            .join('\n'),
        )
      } catch {}
      await tidy().catch(() => {})
    }
  }
let tidy = async () => {}
const ps = c =>
  execFileSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', "$ErrorActionPreference='Stop';" + c], {
    encoding: 'utf8',
  }).trim()
;(async () => {
  try {
    const S = path.join(T, 'con spazio'),
      save = path.join(T, 'salva'),
      load = path.join(T, 'carica.txt')
    for (const d of [S, save]) fs.mkdirSync(d)
    fs.writeFileSync(load, 'dal PC')
    // Like "C:\Users\Name Surname": the command is found from the PATH.
    if (WIN)
      fs.writeFileSync(
        path.join(S, 'finto-ai.cmd'),
        `@echo off\r\necho ARG %*> "${path.join(T, 'arg.txt')}"\r\necho %PLANCIA_TOKEN%> "${path.join(T, 'tok.txt')}"\r\necho avviato\r\npause > nul\r\n`,
      )
    else
      fs.writeFileSync(
        path.join(S, 'finto-ai'),
        `#!/bin/sh\necho "$@" > ${T}/arg.txt\necho "$PLANCIA_TOKEN" > ${T}/tok.txt\nexec cat\n`,
        { mode: 0o755 },
      )
    process.env.PATH = S + path.delimiter + process.env.PATH
    const W = path.join(__dirname, WIN ? '../build/wireproxy/wireproxy.exe' : '../build/linux/wireproxy/wireproxy'),
      P = await launch({
        PLANCIA_SALVA: save,
        PLANCIA_CARICA: load,
        WIREPROXY: W,
        PLANCIA_SCHERMI: JSON.stringify([
          { id: 1, x: 0, y: 100, width: 480, height: 500, scale: 1, primary: true },
          { id: 2, x: 480, y: 0, width: 480, height: 600, scale: 1, primary: false },
        ]),
      }),
      { ev, val, err, has, click, fill, open } = P
    await until(() => Promise.race([has('Benvenuto in Plancia'), sleep(400)]), 'avvio', 60000)
    await val('create', 'password-di-prova')
    await until(() => has('Non hai ancora server.'), 'archivio')
    const tabs = () => ev('() => Object.keys(window.__terms ?? {}).filter(k => !k.startsWith("ai-"))'),
      text = id =>
        ev(
          'i => { const b = window.__terms[i].buffer.active, o = []; for (let y = 0; y < b.length; y++) o.push(b.getLine(y).translateToString(true)); return o.join("\\n").trimEnd() }',
          [id],
        )
    let who
    const port = WIN ? 22 : 22942
    if (WIN) who = { auth: 'password', user: process.env.RDP_USER, password: process.env.RDP_PASS }
    else {
      for (const k of ['host', 'id']) execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', `${T}/${k}`])
      fs.writeFileSync(
        T + '/sshd',
        `Port ${port}\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/id.pub\nUsePAM no\nPidFile none\nStrictModes no\nSubsystem sftp internal-sftp\n`,
      )
      run('/usr/sbin/sshd', ['-D', '-f', T + '/sshd'])
      const me = os.userInfo().username
      fs.writeFileSync(
        T + '/m.mxtsessions',
        `[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nChiave=#109#0%127.0.0.1%${port}%${me}%%-1%-1%%%%%0%0%0%${T}/id%%-1#x\r\n`,
      )
      await val('testImport', T + '/m.mxtsessions')
      who = { auth: 'key', user: me, keyId: (await val('state')).sessions[0].keyId }
    }
    // A question left open must not block the parts after it.
    tidy = () =>
      ev(
        '() => { [...document.querySelectorAll("button")].filter(b => b.innerText.trim() === "Annulla").forEach(b => b.click()) }',
      )
    const add = o => val('sessionSave', { kind: 'ssh', folder: '', host: '127.0.0.1', port, ...who, ...o }),
      enter = async (name, trust) => {
        const n = (await tabs()).length
        await open(name)
        if (trust) await click('Mi fido, continua')
        return until(
          async () => {
            const l = await tabs()
            return l.length > n && l.at(-1)
          },
          'scheda ' + name,
          30000,
        )
      },
      sid = async n => (await val('state')).sessions.find(s => s.name === n).id
    let a
    await part('ssh', async () => {
      await add({ name: 'Prova' })
      a = await enter('Prova', true)
      await until(async () => /[$#>] ?$/.test(await text(a)), 'prompt', 30000)
      await val('write', a, 'echo som%RANDOM:~9%ma perché\r')
      await until(async () => /ma perché/.test(await text(a)), 'eco')
      ok('SSH verso OpenSSH di questo PC')
      shot('w-ssh')
    })
    await part('stato', async () => {
      const bar = () =>
        ev(
          '() => [...document.querySelectorAll(".monbar")].find(b => b.innerText.trim())?.innerText.replace(/\\s+/g, " ") ?? ""',
        )
      await until(async () => /CPU \d+% RAM [\d.,]+ .B \/ .*Disco /.test(await bar()), 'barra di stato', 90000).catch(
        async e => {
          throw new Error(e.message + ' | ' + (await bar()))
        },
      )
      console.log('  ' + (await bar()))
      await click('Dashboard')
      await until(() => ev('() => document.querySelectorAll(".procs tbody tr").length > 3'), 'processi', 60000)
      await sleep(1500)
      shot('stato')
      await click('Chiudi')
      ok('barra e dashboard con processore, memoria, dischi e processi')
    })
    await part('linux', async () => {
      // A Linux server as strict as the real ones: if the script contains even a single Windows carriage return, it
      // answers with an error and that's it.
      const tick = n =>
        `@@tick\n@up ${100 + n * 3}.0 9\n@load 0.50 0.40 0.30 1/9 9\n@cpu\ncpu ${n * 30} 0 0 ${n * 70} 0 0 0 0 0 0\ncpu0 ${n * 30} 0 0 ${n * 70} 0 0 0 0 0 0\n@mem\nMemTotal: 8000000 kB\nMemAvailable: 2000000 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n@temp\ncoretemp|Package id 0|52000|\n@@end\n`
      let got = ''
      const srv = new Server({ hostKeys: [utils.generateKeyPairSync('ed25519').private] }, c => {
        c.on('error', () => {})
        c.on('authentication', a =>
          a.method === 'password' && a.password === 'pw' ? a.accept() : a.reject(['password']),
        )
        c.on('session', acc => {
          const s = acc()
          s.on('pty', a => a?.())
          s.on('window-change', a => a?.())
          s.on('env', a => a?.())
          s.on('shell', a => {
            a().write('linux$ ')
          })
          s.on('exec', (a, _r, i) => {
            const ch = a()
            let all = '',
              timer
            if (i.command !== 'sh') {
              ch.exit(127)
              return ch.end()
            }
            ch.on('close', () => clearInterval(timer))
            ch.on('data', d => (all += d))
            ch.on('end', () => {
              got = all
              if (all.includes('\r') || !/\nbase < /.test(all)) {
                ch.stderr.write('sh: 5: Syntax error\n')
                ch.exit(2)
                return ch.end()
              }
              let n = 0
              ch.write('@@info\nhost=pinguino\nos=Debian\n')
              const go = () => ch.write(tick(++n))
              go()
              timer = setInterval(go, 700)
            })
          })
        })
      })
      await new Promise(r => srv.listen(22937, '127.0.0.1', r))
      await add({ name: 'Pinguino', port: 22937, user: 'a', auth: 'password', password: 'pw', keyId: undefined })
      await enter('Pinguino', true)
      const bar = () =>
        ev(
          '() => [...document.querySelectorAll(".monbar")].map(b => b.innerText.replace(/\\s+/g, " ").trim()).find(Boolean) ?? ""',
        )
      await until(async () => /CPU 30% RAM .*52 °C/.test(await bar()), 'stato di un server Linux', 20000).catch(
        async e => {
          throw new Error(`${e.message} | ${await bar()} | ${JSON.stringify(got.slice(0, 80))}`)
        },
      )
      shot('w-linux')
      console.log('  ' + (await bar()))
      ok('stato di un server Linux')
      srv.close()
    })
    await part('file', async () => {
      const home = await val('sftpHome', a)
      console.log('  cartella iniziale:', home)
      const F = home.replace(/\/$/, '') + '/plancia prova é',
        here = WIN ? F.replace(/^\//, '') : F
      await val('sftpMkdir', a, F)
      try {
        fs.writeFileSync(here + '/uno.txt', 'però\n')
        const t = await val('sftpRead', a, F + '/uno.txt')
        assert.equal(t.text, 'però\n')
        const w = await val('sftpWrite', a, F + '/uno.txt', 'nuovo\n', t.mtime)
        assert.equal(fs.readFileSync(here + '/uno.txt', 'utf8'), 'nuovo\n')
        assert(w.backup)
        ok('modifica con copia .bak')
        assert.equal(await val('sftpUpload', a, F, null), 1)
        assert.equal(fs.readFileSync(here + '/carica.txt', 'utf8'), 'dal PC')
        ok('caricamento')
        fs.mkdirSync(here + '/giù')
        const big = crypto.randomBytes(20 << 20)
        fs.writeFileSync(here + '/giù/grande', big)
        await ev('async (...a) => { window.__p = window.plancia.call(...a); return 1 }', [
          'sftpDownload',
          a,
          F + '/giù',
        ])
        await until(
          () =>
            fs.existsSync(path.join(save, 'giù', 'grande')) &&
            !fs.existsSync(path.join(save, 'giù', 'grande.parziale')),
          'scaricamento',
          60000,
        )
        await sleep(300)
        assert(big.equals(fs.readFileSync(path.join(save, 'giù', 'grande'))))
        ok('cartella con 20 MB scaricata')
        await ev(
          `async (id, to) => { const c = (...a) => window.plancia.call(...a).then(r => { if (r.error) throw new Error(r.error); return r.value }); const b = new Uint8Array(3 << 20).map((_, i) => i * 7); const k = await c('sftpDropStart', id, to, b.length); for (let o = 0; o < b.length; o += 1 << 20) await window.plancia.piece(k, b.slice(o, o + (1 << 20))); await c('sftpDropEnd', id, k) }`,
          [a, F + '/trascinato'],
        )
        assert.equal(fs.statSync(here + '/trascinato').size, 3 << 20)
        ok('trascinamento')
        await until(() => has('Mostra i file nascosti'), 'pannello File aperto da solo')
        shot('w-file')
      } finally {
        fs.rmSync(here, { recursive: true, force: true })
      }
    })
    await part('tunnel', async () => {
      const web = http.createServer((q, r) => r.end('pagina interna'))
      await new Promise(r => web.listen(22951, '127.0.0.1', r))
      const L = await val('tunnelSave', {
        sessionId: await sid('Prova'),
        kind: 'locale',
        host: '127.0.0.1',
        port: 22951,
        listenPort: 22960,
      })
      await val('tunnelStart', L)
      assert.equal(await (await fetch('http://127.0.0.1:22960')).text(), 'pagina interna')
      await val('tunnelDelete', L)
      web.close()
      ok('tunnel')
    })
    await part('ai', async () => {
      await val('settings', { claudeCmd: 'finto-ai', codexCmd: 'finto-ai' })
      await ev('() => { document.querySelector("[title^=\\"Pannello AI\\"]").click() }')
      for (const b of ['Avvia Claude Code', 'Codex']) {
        fs.rmSync(T + '/arg.txt', { force: true })
        await click(b)
        const arg = await until(() => fs.readFileSync(T + '/arg.txt', 'utf8'), 'avvio ' + b)
        assert.match(arg, /mcp-config|mcp_servers\.plancia\.url/)
        assert.match(fs.readFileSync(T + '/tok.txt', 'utf8'), /[0-9a-f]{64}/)
      }
      ok('Claude Code e Codex avviati dal PATH, in una cartella con spazi')
      shot('w-ai')
    })
    await part('x11', async () => {
      const NAME = 'MIT-MAGIC-COOKIE-1',
        seen = { good: 0, bad: 0 },
        pad = b => Buffer.concat([b, Buffer.alloc((4 - (b.length % 4)) % 4)])
      const client = (ch, cookie) =>
        new Promise(done => {
          const h = Buffer.alloc(12)
          h[0] = 0x6c
          h.writeUInt16LE(11, 2)
          h.writeUInt16LE(NAME.length, 6)
          h.writeUInt16LE(cookie.length, 8)
          ch.write(Buffer.concat([h, pad(Buffer.from(NAME)), pad(cookie)]))
          let b = Buffer.alloc(0),
            up = false
          ch.on('error', () => {})
          ch.on('close', () => done(up))
          ch.on('data', d => {
            b = Buffer.concat([b, d])
            if (up || b.length < 8) return
            if (b[0] !== 1) {
              console.log('  risposta X:', b[0], b.subarray(8).toString('latin1').slice(0, 120))
              return
            }
            if (b.length < 8 + b.readUInt16LE(6) * 4) return
            up = true
            const id = b.readUInt32LE(12),
              s = 40 + ((b.readUInt16LE(24) + 3) & ~3) + b[29] * 8,
              title = Buffer.from('Finestra Linux'),
              c = Buffer.alloc(36)
            c[0] = 1
            c.writeUInt16LE(9, 2)
            c.writeUInt32LE(id, 4)
            c.writeUInt32LE(b.readUInt32LE(s), 8)
            c.writeInt16LE(80, 12)
            c.writeInt16LE(80, 14)
            c.writeUInt16LE(420, 16)
            c.writeUInt16LE(240, 18)
            c.writeUInt16LE(1, 22)
            c.writeUInt32LE(2, 28)
            c.writeUInt32LE(0x7cc4ff, 32)
            const t = Buffer.alloc(24)
            t[0] = 18
            t.writeUInt16LE(6 + pad(title).length / 4, 2)
            t.writeUInt32LE(id, 4)
            t.writeUInt32LE(39, 8)
            t.writeUInt32LE(31, 12)
            t[16] = 8
            t.writeUInt32LE(title.length, 20)
            const m = Buffer.alloc(8)
            m[0] = 8
            m.writeUInt16LE(2, 2)
            m.writeUInt32LE(id, 4)
            ch.write(Buffer.concat([c, t, pad(title), m]))
            done(true)
            // Real programs change their title over and over: this one says it again too, in case the first time came too early.
            let again = 5
            const timer = setInterval(() => {
              if (!again-- || !ch.writable) clearInterval(timer)
              else ch.write(Buffer.concat([t, pad(title), m]))
            }, 1500)
            ch.on('close', () => clearInterval(timer))
          })
        })
      const srv = new Server({ hostKeys: [utils.generateKeyPairSync('ed25519').private] }, c => {
        c.on('error', () => {})
        c.on('authentication', a =>
          a.method === 'password' && a.password === 'pw' ? a.accept() : a.reject(['password']),
        )
        c.on('session', acc => {
          const s = acc()
          let x
          s.on('pty', a => a?.())
          s.on('window-change', a => a?.())
          s.on('env', a => a?.())
          s.on('x11', (a, _r, i) => {
            x = i
            a?.()
          })
          s.on('shell', a => {
            a().write('server$ ')
            if (!x) return
            const go = (k, n) =>
              c.x11('127.0.0.1', n, (e, ch) => {
                if (e) {
                  seen[k] = -2
                  return
                }
                void client(ch, k === 'good' ? Buffer.from(String(x.cookie), 'hex') : Buffer.alloc(16, 7)).then(v => {
                  seen[k] = v ? 1 : -1
                })
              })
            go('good', 1)
            go('bad', 2)
          })
        })
      })
      await new Promise(r => srv.listen(22936, '127.0.0.1', r))
      const look = () => {
        try {
          console.log(
            '  vcxsrv:',
            ps(
              "@(Get-Process vcxsrv -ErrorAction SilentlyContinue | ForEach-Object { \"$($_.Id) '$($_.MainWindowTitle)'\" }) -join '; '",
            ),
          )
          for (const f of fs.readdirSync(os.tmpdir()).filter(f => /^vcxsrv.*\.log$/i.test(f)))
            console.log(f + '\n' + fs.readFileSync(path.join(os.tmpdir(), f), 'utf8').slice(-3500))
        } catch (e) {
          console.log('  vcxsrv non letto:', e.message.slice(0, 200))
        }
      }
      try {
        await add({
          name: 'Grafico',
          port: 22936,
          user: 'a',
          auth: 'password',
          password: 'pw',
          keyId: undefined,
          x11: true,
        })
        const g = await enter('Grafico', true)
        await until(() => seen.good && seen.bad, 'finestra X11', 30000)
        assert.deepEqual(seen, { good: 1, bad: -1 })
        ok('programma grafico collegato, gettone sbagliato rifiutato')
        if (!WIN) return
        await until(
          () => ps("(Get-Process vcxsrv | ForEach-Object MainWindowTitle) -join '|'").includes('Finestra Linux'),
          'finestra sul desktop',
        )
        shot('w-x11')
        ok('finestra Linux sul desktop')
        await val('close', g)
        await until(() => ps('@(Get-Process vcxsrv -ErrorAction SilentlyContinue).Count') === '0', 'chiusura VcXsrv')
        ok('VcXsrv chiuso con la scheda')
      } catch (e) {
        if (WIN) {
          console.log(
            '  esito:',
            JSON.stringify(seen),
            await ev('() => document.body.innerText.slice(-600)').catch(() => ''),
          )
          look()
        }
        throw e
      } finally {
        srv.close()
      }
    })
    await part('vpn', async () => {
      const key = () => {
          const k = crypto.generateKeyPairSync('x25519')
          return {
            priv: k.privateKey.export({ format: 'der', type: 'pkcs8' }).subarray(-32).toString('base64'),
            pub: k.publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('base64'),
          }
        },
        me = key(),
        srv = key()
      fs.writeFileSync(
        T + '/wgsrv.conf',
        `[Interface]\nPrivateKey = ${srv.priv}\nAddress = 10.77.0.1/32\nListenPort = 51881\n\n[Peer]\nPublicKey = ${me.pub}\nAllowedIPs = 10.77.0.2/32\n\n[TCPServerTunnel]\nListenPort = 2222\nTarget = 127.0.0.1:${port}\n`,
      )
      run(W, ['-s', '-c', T + '/wgsrv.conf'])
      await sleep(1000)
      fs.writeFileSync(
        T + '/Ufficio.conf',
        `[Interface]\r\nPrivateKey = ${me.priv}\r\nAddress = 10.77.0.2/24\r\n[Peer]\r\nPublicKey = ${srv.pub}\r\nAllowedIPs = 10.77.0.0/24\r\nEndpoint = 127.0.0.1:51881\r\n`,
      )
      const { id } = await val('testVpn', T + '/Ufficio.conf'),
        live = async () => (await val('state')).vpns.find(v => v.id === id).live.state
      await add({ name: 'ViaVPN', host: '10.77.0.1', port: 2222, vpnId: id })
      const v = await enter('ViaVPN', true)
      await until(async () => /[$#>] ?$/.test(await text(v)), 'prompt', 30000)
      assert.equal(await live(), 'accesa')
      assert(!fs.readdirSync(T + '/dati').some(f => /^vpn-.*conf$/.test(f)))
      ok('SSH dentro WireGuard')
      await val('close', v)
      await until(async () => (await live()) === 'spenta', 'spegnimento', 45000)
      ok('VPN spenta da sola')
    })
    await part('openvpn', async () => {
      // A real OpenVPN, started by its Windows service as the app does. The server uses a second virtual card.
      const O = path.join(process.env.ProgramFiles || '', 'OpenVPN', 'bin', 'openvpn.exe')
      if (!WIN || !fs.existsSync(O)) return console.log('  --  saltato: solo su Windows con OpenVPN')
      const sh = (...x) =>
          execFileSync(path.join(process.env.ProgramFiles, 'Git', 'usr', 'bin', 'openssl.exe'), x, {
            cwd: T,
            stdio: 'ignore',
          }),
        log = T + '/srv.log',
        addr = () =>
          Object.values(os.networkInterfaces())
            .flat()
            .some(x => x?.address === '10.9.0.2'),
        route = () => execFileSync('route', ['print', '-4'], { encoding: 'latin1' }).includes('10.99.0.0'),
        left = () => fs.readdirSync(T + '/dati').filter(f => f.startsWith('vpn-'))
      sh(
        'req',
        '-x509',
        '-newkey',
        'rsa:2048',
        '-nodes',
        '-keyout',
        'ca.key',
        '-out',
        'ca.crt',
        '-days',
        '9',
        '-subj',
        '/CN=ca',
      )
      fs.writeFileSync(T + '/ext', 'extendedKeyUsage=serverAuth\nkeyUsage=digitalSignature,keyEncipherment\n')
      sh('req', '-newkey', 'rsa:2048', '-nodes', '-keyout', 's.key', '-out', 's.csr', '-subj', '/CN=srv')
      sh(
        'x509',
        '-req',
        '-in',
        's.csr',
        '-CA',
        'ca.crt',
        '-CAkey',
        'ca.key',
        '-CAcreateserial',
        '-out',
        's.crt',
        '-days',
        '9',
        '-extfile',
        'ext',
      )
      sh(
        'req',
        '-newkey',
        'rsa:2048',
        '-passout',
        'pass:giu sta"1',
        '-keyout',
        'c.key',
        '-out',
        'c.csr',
        '-subj',
        '/CN=mario',
      )
      sh(
        'x509',
        '-req',
        '-in',
        'c.csr',
        '-CA',
        'ca.crt',
        '-CAkey',
        'ca.key',
        '-CAcreateserial',
        '-out',
        'c.crt',
        '-days',
        '9',
      )
      execFileSync(O, ['--genkey', 'tls-crypt', T + '/tc.key'])
      fs.writeFileSync(
        T + '/srv.ovpn',
        'dev tun\ntopology subnet\nserver 10.9.0.0 255.255.255.0\npush "route 10.99.0.0 255.255.255.0"\nproto udp\nlocal 127.0.0.1\nport 51894\nca ca.crt\ncert s.crt\nkey s.key\ndh none\ntls-crypt tc.key\nkeepalive 3 12\nverb 3\n',
      )
      const up = async extra => {
        const k = require('child_process').spawn(O, ['--config', 'srv.ovpn', ...extra], {
          cwd: T,
          stdio: ['ignore', fs.openSync(log, 'w'), 'ignore'],
        })
        let out
        k.once('exit', c => {
          out = c
        })
        kids.push(k)
        for (let i = 0; i < 80 && out === undefined; i++) {
          if (/Initialization Sequence Completed/.test(fs.readFileSync(log, 'utf8'))) return true
          await sleep(500)
        }
        console.log('  server di prova', extra.join(' '), out, fs.readFileSync(log, 'utf8').slice(-1200))
        k.kill()
        await sleep(1500)
        return false
      }
      const tap = ['--dev-node', 'plancia-srv', '--windows-driver', 'tap-windows6']
      if (!(await up([...tap, '--ip-win32', 'netsh'])) && !(await up(tap)) && !(await up([])))
        throw new Error('il server di prova non parte')
      try {
        fs.writeFileSync(
          T + '/Cliente.ovpn',
          'client\ndev tun\nproto udp\nremote 127.0.0.1 51894\nnobind\nca ca.crt\ncert c.crt\nkey c.key\ntls-crypt tc.key\nremote-cert-tls server\n',
        )
        const { id } = await val('testVpn', T + '/Cliente.ovpn'),
          live = async () => (await val('state')).vpns.find(v => v.id === id).live.state
        // Connecting may take longer than the 4 seconds allowed for an answer: it is started and then the state is
        // looked at.
        await ev(
          'id => { window.__vpn = ""; window.plancia.call("vpnStart", id).then(r => { window.__vpn = r.error ?? "fatto" }) }',
          [id],
        )
        const said = () => ev('() => window.__vpn'),
          stop = async () => {
            const m = await said()
            if (m && m !== 'fatto') throw new Error('vpnStart: ' + m)
          }
        await until(async () => (await said()) || (await has('password della chiave')), 'domanda della password', 40000)
        await stop()
        await fill('Password', 'giu sta"1')
        await click('Continua')
        await until(said, 'collegamento', 60000)
        await stop()
        await sleep(1500)
        assert.equal(await live(), 'accesa')
        assert(addr(), 'indirizzo assente')
        assert(route(), 'rotta assente')
        assert(!left().some(f => f.endsWith('conf')))
        ok('OpenVPN dal servizio di Windows: collegata, indirizzo e rotta presenti')
        shot('w-openvpn')
        await val('vpnStop', id)
        await until(() => !addr() && !route() && !left().length, 'rete come prima', 15000)
        assert.equal(await live(), 'spenta')
        ok('OpenVPN spenta, rete come prima')
      } catch (e) {
        console.log(fs.readFileSync(log, 'utf8').slice(-1500))
        throw e
      }
    })
    await part('schermi', async () => {
      // Two fake monitors, smaller than the real screen and of different heights. Clicks and mouse are real: without
      // them the page can't go full screen.
      await val('sessionSave', {
        kind: 'rdp',
        name: 'Muro',
        folder: '',
        host: '127.0.0.1',
        port: 3389,
        user: process.env.RDP_USER || 'nessuno',
        password: process.env.RDP_PASS || 'x',
      })
      await open('Muro')
      const id = await sid('Muro'),
        D = 'desk-' + id
      const mouse = (x, y, click) =>
          WIN
            ? ps(
                `Add-Type -Name M -Namespace W -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y); [DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);'; [void][W.M]::SetCursorPos(${x - 3},${y}); Start-Sleep -Milliseconds 60; [void][W.M]::SetCursorPos(${x},${y}); [W.M]::mouse_event(1,1,0,0,0); Start-Sleep -Milliseconds 60; [W.M]::mouse_event(1,-1,0,0,0); ${click ? '[W.M]::mouse_event(2,0,0,0,0); [W.M]::mouse_event(4,0,0,0,0)' : ''}`,
              )
            : (x11('mousemove', x, y + 60),
              x11('sleep', 0.03),
              x11('mousemove', x, y + 30),
              x11('sleep', 0.03),
              x11('mousemove', x, y),
              click && x11('click', 1)),
        x11 = (...a) => execFileSync('xdotool', a.map(String), { env: { ...process.env, DISPLAY: ':97' } })
      const see = () =>
          ev(
            '() => { const b = document.querySelector(".rdp-bar"), r = b?.getBoundingClientRect(); return { w: innerWidth, h: innerHeight, x: screenX, y: screenY, fullPage: !!document.fullscreenElement, screenBar: b ? { x: Math.round(r.x + r.width / 2), y: Math.round(r.y), away: b.classList.contains("away") } : null } }',
            [],
            D,
          ),
        alive = () =>
          ev(
            '() => { const e = document.querySelector("iron-remote-desktop"), c = (e?.shadowRoot ?? e)?.querySelector("canvas"); return !document.querySelector(".over") && c && c.width > 300 ? [c.width, c.height] : null }',
            [],
            D,
          )
      await until(async () => (await has('Prima connessione a 127.0.0.1:3389', D)) || (await alive()), 'desktop', 30000)
      if (await has('Prima connessione', D)) {
        await click('Mi fido, continua', D)
        if (!WIN) await click('Continua lo stesso', D)
      }
      await until(alive, 'desktop remoto', 40000)
      await click('Su quali schermi', D)
      await until(() => ev('() => document.querySelectorAll(".screens .map button").length === 2', [], D), 'mappa')
      await ev(
        '() => document.querySelectorAll(".screens .map button").forEach(b => b.getAttribute("aria-pressed") !== "true" && b.click())',
        [],
        D,
      )
      await sleep(300)
      const b = await ev(
        '() => { const r = document.querySelector(".screens .hot").getBoundingClientRect(); return { t: document.querySelector(".screens .hot").innerText, x: Math.round(screenX + r.x + r.width / 2), y: Math.round(screenY + r.y + r.height / 2) } }',
        [],
        D,
      )
      assert.match(b.t, /2/)
      mouse(b.x, b.y, true)
      await until(async () => (await see()).screenBar && (await alive()), 'ricollegato su due schermi', 40000)
      await sleep(1500)
      let s = await see()
      console.log('  ', JSON.stringify(s), 'desktop', JSON.stringify(await alive()))
      shot('w-schermi')
      assert.deepEqual([s.w, s.h], [960, 600], 'la finestra non copre i due schermi')
      if (WIN) assert(s.fullPage, 'pagina non a schermo intero')
      assert.equal(s.screenBar.x, 240)
      /* it hides after 3 seconds: on a slow PC it has already gone up here */ assert(
        s.screenBar.away ? s.screenBar.y < 100 && s.screenBar.y > 0 : s.screenBar.y === 100,
        'barra fuori posto',
      )
      ok('finestra su due schermi, barra sul principale')
      mouse(300, 400)
      await until(async () => (await see()).screenBar.away, 'barra a scomparsa', 9000)
      mouse(240, 101)
      await until(async () => !(await see()).screenBar.away, 'barra di ritorno', 5000)
      mouse(300, 400)
      await until(async () => (await see()).screenBar.away, 'barra via', 9000)
      mouse(720, 1)
      await until(
        async () => {
          const { screenBar } = await see()
          return !screenBar.away && screenBar.x === 720 && screenBar.y === 0
        },
        'barra sul secondo schermo',
        5000,
      ).catch(async e => {
        throw new Error(e.message + ' ' + JSON.stringify(await see()))
      })
      ok('barra: scompare e torna sullo schermo dove porti il mouse')
      shot('w-schermi-2')
      // A single screen: same bar, same edge at the top.
      const one = await ev('() => [innerWidth, innerHeight]', [], D)
      await click('Esci da schermo intero', D)
      await until(async () => !(await see()).screenBar, 'uscita', 8000)
      await sleep(800)
      await click('Schermo intero', D)
      await until(async () => (await see()).screenBar, 'schermo intero', 9000)
      await sleep(1500)
      const f = await see(),
        W1 = f.w,
        seat = f.x + Math.round(W1 / 2)
      console.log('  ', JSON.stringify(f), one)
      mouse(seat, f.y + 300)
      await until(async () => (await see()).screenBar.away, 'barra via, uno schermo', 9000)
      mouse(seat, f.y)
      await until(async () => !(await see()).screenBar.away, 'barra di ritorno, uno schermo', 5000)
      ok('schermo intero semplice: la barra torna dal bordo')
      shot('w-schermi-3')
      await click('Esci da schermo intero', D)
      await until(
        async () => {
          const s = await see()
          return !s.screenBar && !s.fullPage && (s.w !== 960 || s.h !== 600)
        },
        'ritorno in finestra',
        8000,
      )
      ok('ritorno in finestra')
      // The remote desktop takes the window's size without reconnecting. Minimised it sends no images; on coming back
      // it must be visible again, alive and whole.
      const fit = () =>
          ev(
            '() => { const e = document.querySelector("iron-remote-desktop"), c = (e?.shadowRoot ?? e)?.querySelector("canvas"), b = document.querySelector(".rdp-box").getBoundingClientRect(), k = Math.min(devicePixelRatio || 1, 2); if (document.querySelector(".over")) throw new Error(document.querySelector(".over").innerText); return [c.width, c.height, Math.round(b.width * k), Math.round(b.height * k)] }',
            [],
            D,
          ),
        same = async () => {
          const m = await fit()
          if (Math.abs(m[0] - m[2]) < 4 && Math.abs(m[1] - m[3]) < 4) return m
          throw new Error(JSON.stringify(m))
        }
      console.log('   misura', JSON.stringify(await until(same, 'misura della finestra', 20000)))
      assert(!(await has('Adatta', D)), 'compare Adatta')
      ok('il desktop remoto segue la finestra')
      await ev('i => window.plancia.call("deskCommand", i, "riduci")', [id], D)
      const paused = () => ev('() => document.querySelector(".rdp-box").dataset.paused', [], D)
      await until(async () => (await paused()) === 'true', 'pausa', 8000)
      await sleep(1500)
      await val('deskOpen', id)
      await until(async () => (await paused()) === 'false', 'di nuovo davanti', 8000)
      await sleep(1500)
      await until(same, 'desktop dopo la pausa', 20000)
      shot('w-dopo-pausa')
      ok('ridotto a icona si ferma, riaperto è ancora vivo')
    })
    await part('altro', async () => {
      console.log(
        '  porte seriali:',
        JSON.stringify(await val('serialPorts')),
        ' WSL:',
        JSON.stringify(await val('wslList')),
      )
      ok('elenco porte e WSL senza errori')
    })
    if (P.gone) bad.push('Plancia si è chiusa da sola')
  } catch (e) {
    bad.push('avvio')
    console.error('FALLITO', e)
    shot('errore')
  }
  for (const k of kids.reverse()) k.kill()
  await sleep(800)
  try {
    fs.rmSync(T, { recursive: true, force: true, maxRetries: 5 })
  } catch {}
  console.log(bad.length ? 'NON RIUSCITE: ' + bad.join(', ') : 'tutto riuscito')
  process.exit(bad.length ? 1 : 0)
})()
