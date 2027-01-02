// The VPN part of rust-parts.cjs (SOLO=vpn): WireGuard and OpenVPN with real servers on this PC. Linux only.
const crypto = require('crypto')
const {
  T,
  assert,
  execFileSync,
  fs,
  kids,
  ok,
  path,
  run,
  Server,
  shot,
  sleep,
  spawn,
  until,
  utils,
} = require('./rust-base.cjs')

const OVPN = process.env.OPENVPN

/** The window already open, with its shortcuts: see rust-parts.cjs. */
module.exports = async ({ val, add, open, has, click, last, ready, tabs, conf, ev, err, fill }) => {
  const W = path.join(__dirname, '../build/linux/wireproxy/wireproxy'),
    key = () => {
      const k = crypto.generateKeyPairSync('x25519')
      return {
        priv: k.privateKey.export({ format: 'der', type: 'pkcs8' }).subarray(-32).toString('base64'),
        pub: k.publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('base64'),
      }
    },
    me2 = key(),
    srv = key()
  fs.writeFileSync(
    T + '/wgsrv.conf',
    `[Interface]\nPrivateKey = ${srv.priv}\nAddress = 10.77.0.1/32\nListenPort = 51881\n\n[Peer]\nPublicKey = ${me2.pub}\nAllowedIPs = 10.77.0.2/32\n\n[TCPServerTunnel]\nListenPort = 2222\nTarget = 127.0.0.1:22942\n`,
  )
  run(W, ['-s', '-c', T + '/wgsrv.conf'])
  await sleep(500)
  const wg = pub =>
    `[Interface]\r\nPrivateKey = ${me2.priv}\r\nAddress = 10.77.0.2/24\r\nPostUp = touch ${T}/eseguito\r\n[Peer]\r\nPublicKey = ${pub}\r\nAllowedIPs = 10.77.0.0/24\r\nEndpoint = 127.0.0.1:51881\r\n`
  fs.writeFileSync(T + '/Ufficio.conf', wg(srv.pub))
  fs.writeFileSync(T + '/Rotta.conf', wg(key().pub))
  const { id } = await val('testVpn', T + '/Ufficio.conf'),
    bad = (await val('testVpn', T + '/Rotta.conf')).id,
    live = async i => (await val('state')).vpns.find(v => v.id === i).live,
    st = await val('state')
  assert(!JSON.stringify(st).includes(me2.priv))
  const keyId = st.sessions.find(s => s.name === 'ponte').keyId
  await add({ name: 'ViaVPN', host: '10.77.0.1', port: 2222, keyId, vpnId: id })
  await open('ViaVPN')
  await until(() => has('Prima connessione a 10.77.0.1:2222'), 'SSH dentro la VPN')
  await click('Mi fido, continua')
  const v = await last()
  await ready(await until(async () => (await tabs()).at(-1), 'scheda'))
  assert.equal((await live(id)).state, 'accesa')
  assert(!fs.readdirSync(T + '/dati').some(f => /^vpn-.*conf$/.test(f)) && !fs.existsSync(T + '/eseguito'))
  ok('SSH dentro WireGuard, accesa da sola, chiavi tolte dal disco')
  await val('close', (await tabs()).at(-1))
  await until(async () => (await live(id)).state === 'spenta', 'spegnimento', 70000)
  assert(!fs.readdirSync(T + '/dati').some(f => f.startsWith('vpn-')))
  ok('VPN spenta da sola dopo mezzo minuto')
  // At home: the known server already answers, the VPN stays off. With a stranger at the same address it goes through
  // the VPN without alarms.
  const vpn = async o => {
      const l = (await val('state')).vpns.find(v => v.id === id)
      await val('vpnSave', { id, name: l.name, ...o })
    },
    enter = async n => {
      const k = (await tabs()).length
      await open(n)
      return until(async () => {
        const l = await tabs()
        return l.length > k && l.at(-1)
      }, 'scheda ' + n)
    }
  conf(22973)()
  await sleep(500)
  const home = await add({ name: 'Casa', port: 22973, keyId }),
    k1 = (await tabs()).length
  await open('Casa')
  await click('Mi fido, continua')
  let h = await until(async () => {
    const l = await tabs()
    return l.length > k1 && l.at(-1)
  }, 'scheda Casa')
  await ready(h)
  await val('close', h)
  await add({ id: home, name: 'Casa', port: 22973, keyId, vpnId: id })
  h = await enter('Casa')
  await ready(h)
  assert.equal((await live(id)).state, 'spenta')
  await val('close', h)
  ok('server già raggiungibile: VPN non accesa')
  await vpn({ always: true })
  await open('Casa')
  await until(async () => (await live(id)).state === 'accesa', 'VPN sempre')
  await until(async () => (await live(id)).state === 'spenta', 'spenta di nuovo', 70000)
  await vpn({})
  ok('"Usa sempre la VPN" rispettato')
  const real = conf(22971)()
  await sleep(500)
  await add({ name: 'Noto', port: 22971, keyId })
  const k0 = (await tabs()).length
  await open('Noto')
  await click('Mi fido, continua')
  h = await until(async () => {
    const l = await tabs()
    return l.length > k0 && l.at(-1)
  }, 'scheda Noto')
  await ready(h)
  await val('close', h)
  real.kill()
  await sleep(500)
  const alien = new Server({ hostKeys: [utils.generateKeyPairSync('ed25519').private] }, c =>
    c
      .on('error', () => {})
      .on('authentication', x => {
        alien.asked = true
        x.reject()
      }),
  )
  await new Promise(r => alien.listen(22971, '127.0.0.1', r))
  await add({ name: 'Estraneo', port: 22971, keyId, vpnId: id })
  await open('Estraneo')
  await until(async () => (await live(id)).state === 'accesa', 'VPN con estraneo')
  assert(!alien.asked)
  alien.close()
  await until(async () => (await live(id)).state === 'spenta', 'spenta', 70000)
  ok('un altro computer allo stesso indirizzo: si usa la VPN, nessuna password mandata')
  // Two customers with a server at the same address: A's answers (its VPN is on), but opening B must not end up there.
  conf(22974)()
  await sleep(500)
  await add({ name: 'DC-A', folder: 'Cliente A', port: 22974, keyId })
  const k2 = (await tabs()).length
  await open('DC-A')
  await click('Mi fido, continua')
  h = await until(async () => {
    const l = await tabs()
    return l.length > k2 && l.at(-1)
  }, 'scheda DC-A')
  await ready(h)
  await val('close', h)
  await add({ name: 'DC-B', folder: 'Cliente B', port: 22974, keyId, vpnId: id })
  await open('DC-B')
  await until(async () => (await live(id)).state === 'accesa', 'VPN del secondo cliente')
  await until(async () => (await live(id)).state === 'spenta', 'spenta', 90000)
  ok('due clienti, stesso indirizzo: si usa la VPN giusta')
  await add({ name: 'DC-C', folder: 'Cliente C', port: 22974, keyId })
  await open('DC-C')
  await until(() => has('sta rispondendo il server già salvato come "Cliente A / DC-A"'), 'avviso rete sbagliata')
  await sleep(500)
  shot('v-rete-sbagliata')
  await click('Annulla')
  ok('stesso indirizzo senza VPN: avviso con il nome del cliente che risponde')
  // Known only through a CA: the VPN stays off if a valid certificate has been seen before and is there again.
  const sign = when =>
      execFileSync('ssh-keygen', [
        ...['-q', '-s', `${T}/vpnca`, '-I', 'prova', '-h', '-n', '127.0.0.1', '-V', when],
        `${T}/host.pub`,
      ]),
    restart = async (when, old) => {
      sign(when)
      old?.kill()
      await sleep(500)
      const k = conf(22970, `HostCertificate ${T}/host-cert.pub\n`)()
      await sleep(500)
      return k
    },
    through = async () => {
      await open('Firmato')
      await until(async () => (await live(id)).state === 'accesa', 'VPN per il server con certificato')
      await until(async () => (await live(id)).state === 'spenta', 'spenta', 90000)
    }
  execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', T + '/vpnca'])
  const signed = await restart('-1m:+1h'),
    ca = val('hostCaSave', { name: 'CA', publicKey: fs.readFileSync(T + '/vpnca.pub', 'utf8'), hosts: '127.*' })
  await click('Mi fido')
  await ca
  const firm = await add({ name: 'Firmato', port: 22970, keyId, vpnId: id })
  await through()
  await add({ id: firm, name: 'Firmato', port: 22970, keyId })
  h = await enter('Firmato')
  await ready(h)
  await val('close', h)
  await add({ id: firm, name: 'Firmato', port: 22970, keyId, vpnId: id })
  h = await enter('Firmato')
  await ready(h)
  assert.equal((await live(id)).state, 'spenta')
  await val('close', h)
  await restart('-2h:-1h', signed)
  await through()
  ok('server conosciuto da una CA: VPN spenta solo se ne ha già mostrato il certificato ed è valido')
  if (process.env.RDP !== '0') {
    const sid = async n => (await val('state')).sessions.find(s => s.name === n).id,
      quit = async i => {
        await ev('i => { window.plancia.call("deskCommand", i, "chiudi") }', [i], 'desk-' + i).catch(() => {})
        await until(async () => !(await val('state')).desks.length, 'finestra chiusa')
      }
    const o = { kind: 'rdp', port: 3389, user: 'nessuno', password: 'x', auth: 'password' }
    await add({ ...o, name: 'Fisso' })
    await open('Fisso')
    const f = await sid('Fisso')
    await click('Mi fido, continua', 'desk-' + f)
    await sleep(1500)
    await quit(f)
    await add({ ...o, id: f, name: 'FissoVPN', vpnId: id })
    await open('FissoVPN')
    const g = await sid('FissoVPN')
    await sleep(4000)
    assert.equal((await live(id)).state, 'spenta')
    await quit(g)
    await vpn({ always: true })
    await open('FissoVPN')
    await until(async () => (await live(id)).state === 'accesa', 'VPN per RDP')
    await quit(g)
    await vpn({})
    await until(async () => (await live(id)).state === 'spenta', 'spenta', 70000)
    ok('desktop remoto: stessa regola')
  }
  await add({ name: 'Rotta', host: '10.77.0.1', port: 2222, keyId, vpnId: bad })
  await open('Rotta')
  await until(() => has('La VPN non si collega'), 'errore VPN', 40000)
  assert.match(await err('vpnDelete', bad), /Usata dalla sessione/)
  ok('VPN sbagliata: messaggio chiaro')
  if (!OVPN) return console.log('  --  OpenVPN saltato (manca OPENVPN=programma)')
  const sh = (...x) => execFileSync('openssl', x, { cwd: T, stdio: 'ignore' })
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
  execFileSync(OVPN, ['--genkey', 'tls-crypt', T + '/tc.key'])
  kids.push(
    spawn(
      OVPN,
      [
        '--dev',
        'null',
        '--ifconfig-noexec',
        '--route-noexec',
        '--tls-server',
        '--proto',
        'udp',
        '--local',
        '127.0.0.1',
        '--port',
        '51894',
        '--ca',
        'ca.crt',
        '--cert',
        's.crt',
        '--key',
        's.key',
        '--dh',
        'none',
        '--tls-crypt',
        'tc.key',
        '--data-ciphers',
        'AES-256-GCM',
        '--cipher',
        'AES-256-GCM',
        '--ping',
        '3',
        '--ping-restart',
        '8',
      ],
      { cwd: T, stdio: 'ignore' },
    ),
  )
  await sleep(800)
  fs.writeFileSync(
    T + '/Cliente.ovpn',
    `tls-client\ncipher AES-256-GCM\ndev tun\nproto udp\nremote 127.0.0.1 51894\nnobind\nca ca.crt\ncert c.crt\nkey c.key\ntls-crypt tc.key\nremote-cert-tls server\nup /bin/false\nplugin /tmp/x.so\nblock-outside-dns\n`,
  )
  const o = await val('testVpn', T + '/Cliente.ovpn')
  assert.deepEqual(o.removed, ['plugin', 'up'])
  let s = val('vpnStart', o.id)
  await fill('Password', 'giu sta"1')
  await click('Continua')
  await s
  assert.equal((await live(o.id)).state, 'accesa')
  await val('vpnStop', o.id)
  /* the other test VPN too, which turns off by itself after 30 s */ await until(
    () => !fs.readdirSync(T + '/dati').some(f => f.startsWith('vpn-')),
    'file VPN tolti',
    40000,
  )
  ok('OpenVPN vero: password della chiave, collegata, spenta, niente file rimasti')
  // Second server: user name and password, then a code asked for afterwards (e.g. via SMS).
  fs.writeFileSync(
    T + '/chi',
    '#!/bin/bash\n{ read -r u; read -r p; } < "$1"\ncase "$u:$p" in\n  due:primo) echo "CRV1:R:stato9:$(echo -n due | base64):Codice arrivato via SMS" > "$auth_failed_reason_file"; exit 1;;\n  due:CRV1::stato9::777) exit 0;;\nesac\nexit 1\n',
    { mode: 0o755 },
  )
  kids.push(
    spawn(
      OVPN,
      [
        '--dev',
        'null',
        '--ifconfig-noexec',
        '--route-noexec',
        '--mode',
        'server',
        '--tls-server',
        '--proto',
        'udp',
        '--local',
        '127.0.0.1',
        '--port',
        '51897',
        '--ca',
        'ca.crt',
        '--cert',
        's.crt',
        '--key',
        's.key',
        '--dh',
        'none',
        '--tls-crypt',
        'tc.key',
        '--verify-client-cert',
        'none',
        '--username-as-common-name',
        '--script-security',
        '3',
        '--auth-user-pass-verify',
        T + '/chi',
        'via-file',
        '--tmp-dir',
        T,
        '--keepalive',
        '3',
        '12',
      ],
      { cwd: T, stdio: 'ignore' },
    ),
  )
  await sleep(800)
  fs.writeFileSync(
    T + '/Codice.ovpn',
    'client\ndev tun\nproto udp\nremote 127.0.0.1 51897\nnobind\nca ca.crt\ntls-crypt tc.key\nremote-cert-tls server\nauth-user-pass\n',
  )
  const c2 = await val('testVpn', T + '/Codice.ovpn'),
    signIn = async (u, p, code) => {
      const r = ev('id => window.plancia.call("vpnStart", id).then(r => r.error ?? "fatto")', [c2.id])
      await fill('Utente', u)
      await fill('Password', p)
      await click('Collegati')
      if (code) {
        await until(() => has('Codice arrivato via SMS'), 'seconda domanda')
        await fill('Risposta', code)
        await click('Continua')
      }
      return r
    }
  assert.equal(await signIn('due', 'primo', '777'), 'fatto')
  await val('vpnStop', c2.id)
  await until(async () => (await live(c2.id)).state === 'spenta', 'spenta')
  assert.match(await signIn('due', 'no'), /utente o password errati/)
  assert.match(await signIn('due', 'primo', '1'), /utente o password errati/)
  ok('OpenVPN: codice chiesto dopo la password, password errata')
  s = err('vpnStart', o.id)
  await fill('Password', 'sbagliata')
  await click('Continua')
  assert.match(await s, /password della chiave errata/)
  s = err('vpnStart', o.id)
  await until(() => has('password della chiave'), 'domanda')
  await click('Annulla')
  assert.equal(await s, 'Annullato')
  assert.equal((await live(o.id)).state, 'spenta')
  await val('logExport')
  const log = fs.readFileSync(
    T + '/salva/' + fs.readdirSync(T + '/salva').find(f => f.startsWith('plancia-log-')),
    'utf8',
  )
  assert.match(log, /openvpn: stato CONNECTED/)
  assert.match(log, /openvpn: .*Initialization Sequence Completed/)
  assert(!log.includes('giu sta') && !log.includes('sbagliata'))
  ok('OpenVPN: password errata, annullamento, passaggi nel log senza password')
  // Two OpenVPNs together would both change the PC's routes: the user is asked first.
  s = val('vpnStart', o.id)
  await fill('Password', 'giu sta"1')
  await click('Continua')
  await s
  s = err('vpnStart', c2.id)
  await until(() => has('Accendere anche la VPN Codice?'), 'domanda seconda VPN')
  assert(await has('È già accesa: Cliente'))
  await sleep(300)
  shot('v-due-vpn')
  await click('Annulla')
  assert.equal(await s, 'Annullato')
  assert.equal((await live(o.id)).state, 'accesa')
  assert.equal((await live(c2.id)).state, 'spenta')
  await val('vpnStop', o.id)
  assert.equal(await signIn('due', 'primo', '777'), 'fatto')
  await val('vpnStop', c2.id)
  await until(() => !fs.readdirSync(T + '/dati').some(f => f.startsWith('vpn-')), 'file VPN tolti')
  ok('seconda OpenVPN: solo con un sì; spenta la prima non chiede niente')
  s = val('vpnStart', o.id)
  await fill('Password', 'giu sta"1')
  await click('Continua')
  await s // it stays on to see what happens on leaving
}
