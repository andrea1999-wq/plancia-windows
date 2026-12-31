// A real, private Linux desktop (Xorg with xorgxrdp + xrdp, port 33892, display :35) seen by Plancia: size that follows
// the window, burst of sizes, colours, pause when it isn't visible, keyboard. Linux only, without administrator rights.
// It needs xrdp and xorgxrdp installed, with /run/xrdp/sockdir writable: the PC's xrdp session isn't touched. TAB=1
// tests the tab instead of the window.
const { launch, T, D, kids, sleep, ok, run, x, shot, until, execFileSync, fs, assert } = require('./rust-base.cjs'),
  { _electron } = require('playwright-core'),
  N = 35,
  PORT = 33892,
  DOOR = 33893,
  TAB = !!process.env.TAB
;(async () => {
  let code = 0,
    far
  try {
    if (fs.existsSync('/tmp/.X11-unix/X' + N)) throw new Error('schermo :' + N + ' già occupato')
    const env = { ...process.env, DISPLAY: ':' + N },
      log = n => ({ stdio: ['ignore', fs.openSync(`${T}/${n}.log`, 'a'), fs.openSync(`${T}/${n}.log`, 'a')] })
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
    run(
      '/usr/lib/xorg/Xorg',
      [':' + N, '-config', 'xrdp/xorg.conf', '-noreset', '-nolisten', 'tcp', '-ac', '-logfile', T + '/xorg.log'],
      { cwd: T, ...log('xorg-out') },
    )
    await until(() => fs.existsSync('/run/xrdp/sockdir/xrdp_display_' + N), 'schermo remoto')
    // Without the channel manager xrdp doesn't listen to requests to change size.
    run('/usr/sbin/xrdp-chansrv', [], { env: { ...env, XRDP_SOCKET_PATH: '/run/xrdp/sockdir', CHANSRV_LOG_PATH: T } })
    fs.mkdirSync(T + '/run/sockdir', { recursive: true })
    fs.writeFileSync(
      T + '/xrdp.ini',
      `[Globals]\nini_version=1\nfork=false\nport=tcp://127.0.0.1:${PORT}\nsecurity_layer=tls\ncrypt_level=high\ncertificate=${T}/c.pem\nkey_file=${T}/k.pem\nssl_protocols=TLSv1.2, TLSv1.3\nautorun=prova\nallow_channels=true\nallow_multimon=true\nbitmap_cache=true\nbitmap_compression=true\nbulk_compression=true\nmax_bpp=32\nnew_cursors=true\nuse_fastpath=both\n[Logging]\nLogFile=${T}/xrdp-file.log\nLogLevel=INFO\nEnableSyslog=false\n[Channels]\nrdpdr=true\nrdpsnd=true\ndrdynvc=true\ncliprdr=true\n[prova]\nname=prova\nlib=libxup.so\nport=/run/xrdp/sockdir/xrdp_display_${N}\ncode=20\nusername=x\npassword=x\nip=127.0.0.1\nchansrvport=DISPLAY(${N})\n`,
    )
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
    run('xfwm4', [], { env })
    fs.mkdirSync(T + '/far')
    fs.writeFileSync(T + '/far/package.json', '{"name":"far","main":"m.js"}')
    fs.writeFileSync(
      T + '/far/m.js',
      `const{app,BrowserWindow}=require('electron');app.whenReady().then(()=>new BrowserWindow({x:20,y:20,width:900,height:560,frame:false}).loadURL('data:text/html,<body style="margin:0;background:linear-gradient(90deg,red,lime,blue);height:100vh"><div id=d style="position:absolute;left:300px;top:180px;width:200px;height:200px;background:radial-gradient(white,black)"></div><p style="color:white;font:20px sans-serif">Prova dei colori e del testo'))`,
    )
    far = await _electron.launch({
      executablePath: require('electron'),
      args: ['--no-sandbox', '--disable-gpu', T + '/far'],
      env,
    })
    const page = await far.firstWindow()
    const move = on =>
      page.evaluate(on => {
        clearInterval(window.t)
        const d = document.getElementById('d')
        if (on)
          window.t = setInterval(() => {
            const a = performance.now() / 300
            d.style.left = 300 + 250 * Math.cos(a) + 'px'
          }, 30)
        else d.style.left = '300px'
      }, on)

    // Plancia goes through here: this way the test can drop the connection whenever it wants.
    const net = require('net'),
      wires = []
    await new Promise(r =>
      net
        .createServer(c => {
          const s = net.connect(PORT, '127.0.0.1')
          wires.push([c, s])
          c.pipe(s).on('error', () => c.destroy())
          s.pipe(c).on('error', () => s.destroy())
        })
        .listen(DOOR, '127.0.0.1', r),
    )
    const cut = () => wires.at(-1).forEach(s => s.destroy())
    const P = await launch(),
      { ev, val, click, open } = P
    await until(() => P.has('Benvenuto in Plancia'), 'avvio', 30000)
    await val('create', 'password-di-prova')
    if (TAB) await val('settings', { rdpTabs: true })
    execFileSync('setxkbmap', ['de'], { env: { ...process.env, DISPLAY: D } })
    const id = await val('sessionSave', {
        kind: 'rdp',
        name: 'Linux',
        folder: '',
        host: '127.0.0.1',
        port: DOOR,
        user: 'x',
        password: 'x',
        auth: 'password',
      }),
      w = TAB ? 'main' : 'desk-' + id
    await open('Linux')
    await click('Mi fido, continua', w)
    await click('Continua lo stesso', w)
    const C =
        '(document.querySelector("iron-remote-desktop")?.shadowRoot ?? document.querySelector("iron-remote-desktop"))?.querySelector("canvas")',
      near = () =>
        ev(
          `() => { const c = ${C}, b = document.querySelector(".rdp-box")?.getBoundingClientRect(), o = document.querySelector(".over"); if (o) throw new Error(o.innerText); return [c.width, c.height, Math.round(b.width), Math.round(b.height)] }`,
          [],
          w,
        ),
      there = () =>
        execFileSync('xrandr', { env, encoding: 'utf8' })
          .match(/current (\d+) x (\d+)/)
          .slice(1)
          .map(Number)
    const same = (what, ms = 12000) =>
      until(
        async () => {
          const p = await near(),
            s = there()
          if (Math.abs(p[0] - p[2]) < 4 && Math.abs(p[1] - p[3]) < 4 && p[0] === s[0] && p[1] === s[1]) return p
          throw new Error(JSON.stringify([p, s]))
        },
        what,
        ms,
      )
    const xorg = r => fs.readFileSync(T + '/xorg.log', 'utf8').match(r) ?? [],
      sizes = () => xorg(/ScreenSizeMsg: set width \d+ height \d+ bpp \d+/g),
      wire = () =>
        Number(
          /bytes_sent:(\d+)/.exec(execFileSync('ss', ['-tniH', `sport = :${PORT}`], { encoding: 'utf8' }))?.[1] ?? 0,
        ),
      rate = async ms => {
        const a = wire()
        await sleep(ms)
        return Math.round((wire() - a) / 1.024 / ms)
      }
    /** Average and maximum difference between the page and the picture of the remote screen, out of 255. */
    const diff = async () => {
      await move(false)
      await sleep(1500)
      execFileSync('scrot', ['-o', T + '/far.png'], { env })
      const b = await ev(
        `() => new Promise(r => ${C}.toBlob(b => { const f = new FileReader(); f.onload = () => r(f.result.split(",")[1]); f.readAsDataURL(b) }))`,
        [],
        w,
      )
      return page.evaluate(
        async l => {
          const px = async s => {
              const i = new Image()
              i.src = 'data:image/png;base64,' + s
              await i.decode()
              const c = document.createElement('canvas')
              c.width = i.width
              c.height = i.height
              const g = c.getContext('2d')
              g.drawImage(i, 0, 0)
              return [i.width + 'x' + i.height, g.getImageData(0, 0, i.width, i.height).data]
            },
            [m, p] = await px(l[0]),
            [n, q] = await px(l[1])
          if (m !== n) return [m, n]
          let sum = 0,
            bad = 0
          for (let i = 0; i < p.length; i++) {
            const d = Math.abs(p[i] - q[i])
            sum += d
            if (d > 40) bad++
          }
          return [+(sum / p.length).toFixed(2), bad]
        },
        [fs.readFileSync(T + '/far.png').toString('base64'), b],
      )
    }
    const clean = async what => {
      const [a, b] = await diff()
      assert(a < 1 && b < 200, `${what}: differenza ${a}, punti sbagliati ${b}`)
      return a
    }

    await same('collegamento')
    await sleep(1500)
    const q = await clean('appena entrati')
    assert.match(sizes().at(-1), /bpp (24|32)/)
    assert.equal(xorg(/keylayout 0x\w+/g).at(-1), 'keylayout 0x00000407')
    ok(`desktop Linux: colori pieni (differenza media ${q} su 255), tastiera del PC`)
    const win = x('search', '--onlyvisible', '--name', TAB ? '^Plancia$' : '^Linux – Plancia$')
        .split('\n')
        .at(-1),
      was = sizes().length
    await sleep(1000)
    x('windowsize', win, '1100', '720')
    await same('la finestra più piccola', 5000)
    await sleep(4000)
    assert.equal(sizes().length, was + 1, 'una sola richiesta al server')
    assert(!(await P.has('Adatta', w)))
    await clean('dopo il cambio di misura')
    ok('il desktop segue la finestra con una richiesta sola, senza ricollegarsi')
    await move(true)
    for (let i = 0; i < 25; i++) {
      x('windowsize', win, String(900 + ((i * 137) % 480)), String(600 + ((i * 91) % 300)))
      await sleep([40, 350, 700, 1200][i % 4])
    }
    const end = await same('dopo la raffica')
    await clean('dopo la raffica')
    ok(`25 misure di fila mentre qualcosa si muove: resta collegato (${end[0]} × ${end[1]})`)
    await move(false)
    {
      const n = wires.length,
        k = sizes().length
      x('windowsize', win, '1200', '760')
      await until(() => sizes().length > k, 'richiesta di misura')
      cut()
      await same('ricollegato da solo', 25000)
      assert.equal(wires.length, n + 1)
      await clean('ricollegato da solo')
      ok('il server chiude mentre cambia misura: si ricollega da solo, una volta')
      const j = sizes().length
      x('windowsize', win, '1100', '720')
      await until(() => sizes().length > j, 'altra misura')
      cut()
      await until(() => P.has('Connessione RDP non riuscita', w), 'niente giri infiniti')
      await sleep(1500)
      assert.equal(wires.length, n + 1)
      await click('Ricollega', w)
      await same('ricollegato a mano', 25000)
      ok('se chiude di nuovo subito dopo, lo dice e aspetta')
    }
    await move(true)
    await sleep(800)
    const busy = await rate(2500)
    assert(busy > 20, 'immagini in arrivo: ' + busy)
    x('windowminimize', win)
    await sleep(1500)
    const quiet = await rate(2500)
    assert(quiet < 3, 'KB/s da ridotto a icona: ' + quiet)
    x('windowmap', win)
    x('windowactivate', '--sync', win)
    await sleep(1500)
    assert((await rate(2500)) > 20, 'immagini riprese')
    await clean('di nuovo davanti')
    shot('desktop-linux')
    ok(`ridotto a icona non arriva niente (prima ${busy} KB/s), poi riprende intero`)
    if (TAB) {
      await move(true)
      await val('sessionSave', { kind: 'telnet', name: 'Altra', folder: '', host: '127.0.0.1', port: 1 })
      await open('Altra')
      await sleep(1500)
      const back = await rate(2500)
      assert(back < 3, 'KB/s da scheda dietro: ' + back)
      await ev(
        '() => { const t = [...document.querySelectorAll(".tab")].find(t => t.innerText.includes("Linux")); for (const k of ["pointerdown", "mousedown", "mouseup", "click"]) t.dispatchEvent(new MouseEvent(k, { bubbles: true, button: 0 })) }',
      )
      await until(() => ev('() => document.querySelector(".tab.on").innerText.includes("Linux")'), 'scheda davanti')
      await sleep(1500)
      assert((await rate(2500)) > 20, 'immagini riprese')
      ok('scheda dietro: niente immagini, tornando davanti riprendono')
    }
    console.log('Tutto bene')
  } catch (e) {
    code = 1
    console.log('FALLITO', e.message)
    shot('desktop-linux-errore')
    for (const f of ['/dati/log.txt', '/xrdp-file.log'])
      try {
        console.log(
          fs
            .readFileSync(T + f, 'utf8')
            .trim()
            .split('\n')
            .slice(-6)
            .join('\n'),
        )
      } catch {}
  }
  await far?.close().catch(() => {})
  for (const k of kids.reverse()) k.kill()
  await sleep(500)
  if (!process.env.TIENI) fs.rmSync(T, { recursive: true, force: true })
  process.exit(code)
})()
