// The remote desktop's clipboard in the Rust version: text in both directions against a real, private xrdp, images only
// on the PC's side. Linux only. XVNC = path of Xtigervnc. TAB=1 tests the tab instead of the window.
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
    execFileSync,
    fs,
    path,
    assert,
  } = require('./rust-base.cjs'),
  { _electron } = require('playwright-core'),
  N = 34
;(async () => {
  let code = 0,
    far,
    near
  try {
    execFileSync(
      'openssl',
      [
        'req',
        '-x509',
        '-newkey',
        'rsa:2048',
        '-nodes',
        '-keyout',
        T + '/k.pem',
        '-out',
        T + '/c.pem',
        '-days',
        '30',
        '-subj',
        '/CN=prova',
      ],
      { stdio: 'ignore' },
    )
    fs.writeFileSync(
      T + '/xrdp.ini',
      `[Globals]\nini_version=1\nfork=false\nport=tcp://127.0.0.1:33891\nsecurity_layer=tls\ncrypt_level=high\ncertificate=${T}/c.pem\nkey_file=${T}/k.pem\nssl_protocols=TLSv1.2, TLSv1.3\nautorun=prova\nallow_channels=true\nmax_bpp=32\nuse_fastpath=both\n[Logging]\nLogFile=${T}/xrdp-file.log\nLogLevel=INFO\nEnableSyslog=false\n[Channels]\nrdpdr=true\nrdpsnd=true\ndrdynvc=true\ncliprdr=true\n[prova]\nname=prova\nlib=libvnc.so\nport=${5900 + N}\ncode=10\nusername=x\npassword=x\nip=127.0.0.1\nchansrvport=DISPLAY(${N})\n`,
    )
    const LIB = path.join(path.dirname(process.env.XVNC), '../lib/x86_64-linux-gnu'),
      log = n => ({ stdio: ['ignore', fs.openSync(`${T}/${n}.log`, 'a'), fs.openSync(`${T}/${n}.log`, 'a')] })
    run(
      process.env.XVNC,
      [
        ':' + N,
        '-localhost',
        '-SecurityTypes',
        'None',
        '-geometry',
        '1024x768',
        '-depth',
        '24',
        '-ac',
        '-AlwaysShared',
      ],
      { env: { ...process.env, LD_LIBRARY_PATH: LIB } },
    )
    await until(() => fs.existsSync('/tmp/.X11-unix/X' + N), 'schermo remoto')
    run('/usr/sbin/xrdp-chansrv', [], {
      env: { ...process.env, XRDP_SOCKET_PATH: '/run/xrdp/sockdir', DISPLAY: ':' + N, CHANSRV_LOG_PATH: T },
    })
    fs.mkdirSync(T + '/run/sockdir', { recursive: true })
    run(
      'unshare',
      [
        '-rm',
        'sh',
        '-c',
        `mount --bind /run/xrdp/sockdir ${T}/run/sockdir && mount --rbind ${T}/run /run/xrdp && exec /usr/sbin/xrdp --nodaemon --config ${T}/xrdp.ini`,
      ],
      log('xrdp'),
    )
    const P = await launch(),
      { ev, val, click, open } = P
    await until(() => P.has('Benvenuto in Plancia'), 'avvio', 30000)
    await val('create', 'password-di-prova')
    if (process.env.TAB) await val('settings', { rdpTabs: true })
    const id = await val('sessionSave', {
        kind: 'rdp',
        name: 'Muro',
        folder: '',
        host: '127.0.0.1',
        port: 33891,
        user: 'x',
        password: 'x',
        auth: 'password',
      }),
      w = process.env.TAB ? 'main' : 'desk-' + id
    const app = async (dir, display) => {
      fs.mkdirSync(T + '/' + dir)
      fs.writeFileSync(`${T}/${dir}/package.json`, `{"name":"${dir}","main":"m.js"}`)
      fs.writeFileSync(
        `${T}/${dir}/m.js`,
        `const{app,BrowserWindow}=require('electron');app.whenReady().then(()=>new BrowserWindow({x:0,y:0,width:200,height:120,show:${dir === 'far'}}).loadURL('data:text/html,prova'))`,
      )
      return _electron.launch({
        executablePath: require('electron'),
        args: ['--no-sandbox', T + '/' + dir],
        env: { ...process.env, DISPLAY: display },
      })
    }
    far = await app('far', ':' + N)
    near = await app('near', D)
    await open('Muro')
    await click('Mi fido, continua', w)
    await click('Continua lo stesso', w)
    await until(
      () =>
        ev(
          '() => { const e = document.querySelector("iron-remote-desktop"), c = (e?.shadowRoot ?? e)?.querySelector("canvas"); return c && c.width > 300 }',
          [],
          w,
        ),
      'desktop remoto',
    )
    const win = x('search', '--onlyvisible', '--name', process.env.TAB ? '^Plancia$' : '^Muro – Plancia$')
      .split('\n')
      .at(-1)
    x('windowactivate', '--sync', win)
    x('mousemove', '--window', win, '500', '500', 'click', '1')
    await sleep(2500)
    x('key', 'Return')
    await sleep(3000)
    shot('appunti')
    const put = (a, t) => a.evaluate(({ clipboard }, t) => clipboard.writeText(t), t),
      get = async a =>
        (await a.evaluate(({ clipboard }) => clipboard.readText())).replace(
          /\r\n/g,
          '\n',
        ) /* lines reach the remote the way Windows wants them */,
      img = a =>
        a.evaluate(async ({ clipboard, nativeImage }) => {
          for (const c of await clipboard.read())
            if (c.types.includes('image/png')) {
              const i = nativeImage.createFromBuffer(Buffer.from(await (await c.getType('image/png')).arrayBuffer()))
              return [i.getSize().width, i.getSize().height, i.toBitmap().subarray(0, 3).toString('hex')]
            }
          return null
        })
    const paint = (a, wd, c) =>
      a.evaluate(
        ({ clipboard, nativeImage, ClipboardItem }, [wd, c]) =>
          clipboard.write([
            new ClipboardItem({
              'image/png': new Blob(
                [
                  nativeImage
                    .createFromBitmap(Buffer.alloc(wd * 20 * 4, Buffer.from(c, 'hex')), { width: wd, height: 20 })
                    .toPNG(),
                ],
                { type: 'image/png' },
              ),
            }),
          ]),
        [wd, c],
      )
    const same = async (a, t, what) =>
      until(
        async () => {
          const g = await get(a)
          if (g !== t) throw new Error(JSON.stringify(g))
          return true
        },
        what,
        8000,
      )
    await put(near, 'dal pc è\nseconda riga')
    await same(far, 'dal pc è\nseconda riga', 'dal PC al remoto')
    ok('testo dal PC al remoto')
    await put(far, 'dal remoto €\nfine')
    await same(near, 'dal remoto €\nfine', 'dal remoto al PC')
    await sleep(1500)
    assert.equal(await get(far), 'dal remoto €\nfine')
    ok('testo dal remoto al PC, senza rimbalzi')
    await put(near, 'ancora')
    await same(far, 'ancora', 'secondo giro')
    await put(near, 'dal pc è\nseconda riga')
    await same(far, 'dal pc è\nseconda riga', 'testo già usato')
    ok('avanti e indietro più volte')
    x('windowminimize', win)
    await sleep(400)
    await put(near, 'copiato altrove')
    x('windowmap', win)
    x('windowactivate', '--sync', win)
    await same(far, 'copiato altrove', 'copiato con la finestra ridotta')
    ok('copiato in un altro programma, poi tornato qui')
    // xrdp 0.9 doesn't take images from the PC in this format: here it is checked that Plancia reads it and gives it to
    // the library.
    await paint(near, 40, '2060a0ff')
    await until(async () => (await val('clipGet', id, ''))?.png, 'immagine letta', 8000)
    ok('immagine del PC letta')
    const png = await far.evaluate(({ nativeImage }) =>
      nativeImage
        .createFromBitmap(Buffer.alloc(60 * 20 * 4, Buffer.from('a06020ff', 'hex')), { width: 60, height: 20 })
        .toPNG()
        .toString('base64'),
    )
    await val('clipSet', id, { png })
    await until(async () => JSON.stringify(await img(near)) === '[60,20,"a06020"]', 'immagine scritta', 8000)
    ok('immagine messa negli appunti del PC')
    console.log('Tutto bene')
  } catch (e) {
    code = 1
    console.log('FALLITO', e.message)
    shot('appunti-errore')
  }
  await far?.close().catch(() => {})
  await near?.close().catch(() => {})
  for (const k of kids.reverse()) k.kill()
  await sleep(500)
  if (!process.env.TIENI) fs.rmSync(T, { recursive: true, force: true })
  process.exit(code)
})()
