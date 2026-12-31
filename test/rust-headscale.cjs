// Tests Headscale inside Plancia with a real server started here. Linux only. BANCO = folder with `headscale` (the
// official program) and `peer` (headscale/test, built). XRDP=1 also tests that xrdp on this PC receives the request to
// sign in by itself.
const {
    launch,
    T,
    kids,
    sleep,
    ok,
    run,
    shot,
    until,
    spawn,
    execFileSync,
    fs,
    os,
    path,
    assert,
  } = require('./rust-base.cjs'),
  B = process.env.BANCO
;(async () => {
  let code = 0
  try {
    if (!B) throw new Error('Manca BANCO=cartella')
    fs.writeFileSync(
      T + '/hs.yaml',
      `server_url: http://127.0.0.1:18080\nlisten_addr: 127.0.0.1:18080\ngrpc_listen_addr: 127.0.0.1:18081\nnoise: {private_key_path: ${T}/noise.key}\nprefixes: {v4: 100.99.0.0/24, allocation: sequential}\nderp: {server: {enabled: true, region_id: 999, region_code: prova, region_name: prova, stun_listen_addr: "127.0.0.1:13478", private_key_path: ${T}/derp.key, automatically_add_embedded_derp_region: true, ipv4: 127.0.0.1}, urls: [], paths: [], auto_update_enabled: false}\ndatabase: {type: sqlite, sqlite: {path: ${T}/db.sqlite}}\ndns: {magic_dns: true, base_domain: prova.internal, override_local_dns: false, nameservers: {global: []}}\npolicy: {mode: file, path: ${T}/hs.json}\nunix_socket: ${T}/hs.sock\n`,
    )
    fs.writeFileSync(
      T + '/hs.json',
      '{"acls":[{"action":"accept","src":["*"],"dst":["*:*"]}],"autoApprovers":{"routes":{"10.55.0.0/24":["a@"]}}}',
    )
    run(B + '/headscale', ['-c', T + '/hs.yaml', 'serve'])
    const hs = (...a) =>
      execFileSync(B + '/headscale', ['-c', T + '/hs.yaml', ...a], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'ignore'],
      })
    await until(() => {
      hs('users', 'list')
      return true
    }, 'headscale')
    hs('users', 'create', 'a')
    const key = JSON.parse(hs('preauthkeys', 'create', '--user', '1', '--reusable', '-o', 'json')).key
    for (const f of ['host', 'id']) execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', `${T}/${f}`])
    fs.copyFileSync(T + '/id.pub', T + '/auth')
    fs.writeFileSync(
      T + '/sshd',
      `Port 22981\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/auth\nPasswordAuthentication no\nUsePAM no\nPidFile none\nStrictModes no\n`,
    )
    run('/usr/sbin/sshd', ['-D', '-f', T + '/sshd'])
    const far = spawn(
      B + '/peer',
      ['http://127.0.0.1:18080', key, T + '/peer', '2222', '127.0.0.1:22981', '10.55.0.0/24'],
      { stdio: ['ignore', 'pipe', 'ignore'] },
    )
    kids.push(far)
    await new Promise((y, n) => {
      far.stdout.on('data', d => /pronto/.test(d) && y())
      setTimeout(() => n(new Error('banco non pronto')), 25000)
    })
    // The fake browser writes the address Plancia wants to open.
    fs.mkdirSync(T + '/bin')
    fs.writeFileSync(T + '/bin/xdg-open', `#!/bin/sh\necho "$1" >> ${T}/aperti\n`, { mode: 0o755 })
    const P = await launch({
        PATH: T + '/bin:' + process.env.PATH,
        HEADSCALE: process.env.ENGINE || path.join(__dirname, '../build/linux/headscale/plancia-headscale'),
      }),
      { ev, val, err, has, click, fill, open } = P
    await until(() => Promise.race([has('Benvenuto in Plancia'), sleep(400)]), 'avvio', 30000)
    await val('create', 'password-di-prova')
    await until(() => has('Non hai ancora server.'), 'archivio')
    const vpn = async i => (await val('state')).vpns.find(v => v.id === i),
      live = async i => (await vpn(i)).live,
      start = async i => {
        await ev(
          'id => { window.__r = ""; window.plancia.call("vpnStart", id).then(r => { window.__r = r.error ?? "fatto" }) }',
          [i],
        )
        return until(() => ev('() => window.__r'), 'accensione', 30000)
      },
      tabs = () => ev('() => Object.keys(window.__terms ?? {})')
    const me = os.userInfo().username
    fs.writeFileSync(
      T + '/m.mxtsessions',
      `[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nbase=#109#0%127.0.0.1%22981%${me}%%-1%-1%%%%%0%0%0%${T}/id%%-1#x\r\n`,
    )
    await val('testImport', T + '/m.mxtsessions')
    const keyId = (await val('state')).sessions[0].keyId,
      add = o => val('sessionSave', { kind: 'ssh', auth: 'key', folder: '', port: 2222, user: me, keyId, ...o })

    // From the window, without a key: the approval page opens, then it connects.
    await click('VPN')
    await click('Aggiungi Headscale')
    await fill('Indirizzo del server', 'http://127.0.0.1:18080')
    await fill('Nome', 'Casa')
    await sleep(300)
    shot('h-nuovo')
    await click('Collegati')
    const url = await until(
        () => fs.existsSync(T + '/aperti') && fs.readFileSync(T + '/aperti', 'utf8').trim(),
        'pagina di approvazione',
      ),
      id = (await val('state')).vpns[0].id
    assert.match(url, /^http:\/\/127\.0\.0\.1:18080\/register\//)
    assert.equal((await live(id)).state, 'apre')
    await until(() => has('Approva questo dispositivo'), 'avviso')
    shot('h-approva')
    hs('auth', 'register', '--auth-id', url.split('/').pop(), '--user', 'a')
    await until(async () => (await live(id)).state === 'accesa', 'approvato')
    await sleep(300)
    shot('h-accesa')
    assert(!JSON.stringify(await val('state')).includes('"config"'))
    ok('dispositivo nuovo: pagina aperta, approvato, collegato')
    await ev('() => dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))')
    for (const [n, host] of [
      ['Nome', 'banco'],
      ['Rete', '10.55.0.9'],
      ['Numero', '100.99.0.1'],
    ]) {
      const k = (await tabs()).length
      await add({ name: n, host, vpnId: id })
      await open(n)
      await click('Mi fido, continua').catch(() => {})
      await until(async () => (await tabs()).length > k, 'SSH verso ' + host, 30000)
    }
    ok('SSH con nome, indirizzo e rete annunciata')
    await add({ name: 'Fuori', host: '192.0.2.9', vpnId: id })
    await open('Fuori')
    await until(() => has('non fa parte della rete "Casa"'), 'fuori dalla rete', 30000)
    ok('un indirizzo fuori dalla rete non passa')
    await val('vpnStop', id)
    await until(async () => (await live(id)).state === 'spenta', 'spenta')
    fs.rmSync(T + '/aperti')
    assert.equal(await start(id), 'fatto')
    assert.equal((await live(id)).state, 'accesa')
    assert(!fs.existsSync(T + '/aperti'))
    ok('riaccesa senza chiedere niente')
    const D = `${T}/dati/headscale-${id}`
    assert(!/nodekey|privkey/i.test(fs.readFileSync(D + '/device', 'latin1')))
    assert.equal(fs.statSync(D + '/device').mode & 0o777, 0o600)
    assert.deepEqual(
      fs.readdirSync(D).filter(f => /log/.test(f)),
      [],
    )
    ok('identità cifrata su disco, nessun registro')
    const node = JSON.parse(hs('nodes', 'list', '-o', 'json')).find(n => n.given_name.startsWith('plancia-'))
    hs('nodes', 'delete', '-i', String(node.id), '--force')
    await until(async () => (await live(id)).state === 'errore', 'tolto')
    assert.match((await live(id)).message, /tolto dalla rete/)
    ok('tolto dal server: lo dice')

    // With the key it gets in by itself; a wrong key is explained.
    const k2 = await val('vpnHeadscale', { server: 'http://127.0.0.1:18080', password: key, name: 'Con chiave' })
    assert.equal(await start(k2), 'fatto')
    assert.equal((await live(k2)).state, 'accesa')
    assert(!fs.existsSync(T + '/aperti'))
    assert(!JSON.stringify(await val('state')).includes(key))
    assert.equal((await vpn(k2)).hasPassword, true)
    ok('con la chiave di accesso entra da solo')
    await val('vpnDelete', k2)
    await until(() => !fs.existsSync(`${T}/dati/headscale-${k2}`), 'cartella tolta')
    const k3 = await val('vpnHeadscale', { server: 'http://127.0.0.1:18080', password: 'tskey-sbagliata', name: '' })
    assert.match(await start(k3), /rifiuta l'accesso/)
    assert.match(await err('vpnHeadscale', { server: 'ftp://x', password: '', name: '' }), /non valido/)
    assert.match(await err('vpnHeadscale', { server: 'x.example', password: 'a b', name: '' }), /non valida/)
    ok('chiave o indirizzo sbagliati: errori chiari')
    await click('VPN')
    await until(() => has('Headscale, solo per Plancia'), 'elenco')
    await sleep(300)
    shot('h-elenco')
    await ev('() => dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))')

    if (process.env.XRDP) {
      await val('sessionSave', {
        kind: 'rdp',
        name: 'xrdp',
        host: '127.0.0.1',
        port: 3389,
        user: 'utente-inventato',
        password: 'x',
        folder: '',
      })
      await open('xrdp')
      const w = 'desk-' + (await val('state')).sessions.find(s => s.name === 'xrdp').id
      await click('Mi fido, continua', w)
      await click('Continua lo stesso', w)
      await sleep(7000)
      shot('h-xrdp')
      ok('xrdp: guardare la foto h-xrdp')
    }
    assert(!fs.readdirSync(T + '/dati').some(f => /^vpn-.*conf$/.test(f)))
  } catch (e) {
    code = 1
    console.error('FALLITO', e)
    shot('errore')
  }
  for (const k of kids.reverse()) k.kill()
  await sleep(300)
  fs.rmSync(T, { recursive: true, force: true })
  process.exit(code)
})()
