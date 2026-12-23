// VPN vere in locale, senza diritti di amministratore. WIREPROXY = programma; OPENVPN = programma (facoltativo).
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { generateKeyPairSync } from 'node:crypto'
import * as fs from 'node:fs'
import * as net from 'node:net'
import * as os from 'node:os'
import * as path from 'node:path'
import { elevated, OPENVPN, Vpns } from '../src/main/vpn'
import { cleanOvpn } from '../src/main/vpnconf'

const T = fs.mkdtempSync(path.join(os.tmpdir(), 'plancia-vpn-')), kids: any[] = [], ok = (m: string) => console.log('  ok  ' + m), sleep = (ms: number) => new Promise(r => setTimeout(r, ms)), W = process.env.WIREPROXY!, win = process.platform === 'win32', O = win ? undefined : process.env.OPENVPN
const pair = () => { const k = generateKeyPairSync('x25519'); return { priv: k.privateKey.export({ format: 'der', type: 'pkcs8' }).subarray(-32).toString('base64'), pub: k.publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('base64') } }
const items = new Map<string, any>(), store: any = { get: (id: string) => items.get(id) }, left = () => fs.readdirSync(T).filter(f => /^vpn-/.test(f))
const talk = (s: net.Socket, t: string) => new Promise<string>((y, n) => { s.once('data', d => y(d.toString())); s.once('error', n); s.write(t); s.resume() })
const certs = (program: string) => {
  const sh = (...x: string[]) => execFileSync('openssl', x, { cwd: T, stdio: 'ignore' }); sh('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', 'ca.key', '-out', 'ca.crt', '-days', '9', '-subj', '/CN=ca')
  fs.writeFileSync(T + '/ext', 'extendedKeyUsage=serverAuth\nkeyUsage=digitalSignature,keyEncipherment\n'); sh('req', '-newkey', 'rsa:2048', '-nodes', '-keyout', 's.key', '-out', 's.csr', '-subj', '/CN=srv'); sh('x509', '-req', '-in', 's.csr', '-CA', 'ca.crt', '-CAkey', 'ca.key', '-CAcreateserial', '-out', 's.crt', '-days', '9', '-extfile', 'ext')
  sh('req', '-newkey', 'rsa:2048', '-passout', 'pass:giu sta"1', '-keyout', 'c.key', '-out', 'c.csr', '-subj', '/CN=mario'); sh('x509', '-req', '-in', 'c.csr', '-CA', 'ca.crt', '-CAkey', 'ca.key', '-CAcreateserial', '-out', 'c.crt', '-days', '9'); execFileSync(program, ['--genkey', 'tls-crypt', T + '/tc.key'])
}
void (async () => {
  let code = 0
  try {
    const echo = net.createServer(c => { c.on('error', () => { }); c.on('data', d => c.write('eco:' + d)) }); await new Promise<void>(r => echo.listen(0, '127.0.0.1', r)); const E = (echo.address() as net.AddressInfo).port
    // Due "clienti" con la stessa rete 10.77.0.0/24: devono restare separati.
    const a = pair(), b = pair(), c = pair()
    for (const [i, srv, port] of [[1, b, 51871], [2, c, 51872]] as const) { fs.writeFileSync(`${T}/srv${i}.conf`, `[Interface]\nPrivateKey = ${srv.priv}\nAddress = 10.77.0.1/32\nListenPort = ${port}\n\n[Peer]\nPublicKey = ${a.pub}\nAllowedIPs = 10.77.0.2/32\n\n[TCPServerTunnel]\nListenPort = ${7000 + i}\nTarget = 127.0.0.1:${E}\n`); kids.push(spawn(W, ['-s', '-c', `${T}/srv${i}.conf`], { stdio: 'ignore' })) }
    const conf = (srv: { pub: string }, port: number) => `[Interface]\r\nPrivateKey = ${a.priv}\r\nAddress = 10.77.0.2/24\r\nPostUp = touch ${T}/eseguito\r\n\r\n[Peer]\r\nPublicKey = ${srv.pub}\r\nAllowedIPs = 10.77.0.0/24\r\nEndpoint = 127.0.0.1:${port}\r\n`
    items.set('a', { id: 'a', type: 'vpn', kind: 'wireguard', name: 'Rossi', config: conf(b, 51871) }); items.set('b', { id: 'b', type: 'vpn', kind: 'wireguard', name: 'Bianchi', config: conf(c, 51872) }); items.set('rotta', { id: 'rotta', type: 'vpn', kind: 'wireguard', name: 'Rotta', config: conf(pair(), 51871) })
    const no: any = async () => { throw new Error('nessuna domanda attesa') }, v = new Vpns({ dir: T, store, changed: () => { }, wireproxy: W, linger: 700 }); await sleep(500)
    const [u, u2] = await Promise.all([v.use('a', no), v.use('b', no)]); assert.equal(await talk(await u.dial!('10.77.0.1', 7001), 'ciao'), 'eco:ciao'); assert.equal(await talk(await u2.dial!('10.77.0.1', 7002), 'x'), 'eco:x'); ok('WireGuard: due clienti con la stessa rete, insieme')
    assert(!left().some(f => f.endsWith('.conf')) && !fs.existsSync(T + '/eseguito')); ok('WireGuard: chiavi tolte dal disco, script ignorati')
    const u3 = await v.use('a', no); assert.equal(v.state('a').uses, 2); u.release(); u.release(); await sleep(1100); assert.equal(v.state('a').state, 'accesa'); u3.release(); await sleep(1300); assert.equal(v.state('a').state, 'spenta'); assert.equal(v.state('b').state, 'accesa'); ok('si spegne quando finisce l\'ultima sessione')
    await v.start('a', no); (await v.use('a', no)).release(); await sleep(1100); assert.equal(v.state('a').state, 'accesa'); v.stop('a'); ok('accesa a mano: resta accesa')
    await assert.rejects((await v.use('b', no)).dial!('10.77.0.1', 9), /non risponde attraverso la VPN/); await assert.rejects((await v.use('rotta', no)).dial!('10.77.0.1', 7001), /non si collega/); ok('errori distinti: VPN giù o server giù')
    v.stopAll(); await sleep(400); assert.deepEqual(left(), []); ok('tutto spento, niente file rimasti')
    if (O) {
      certs(O)
      // Senza schede di rete virtuali il server va solo in modalità punto a punto: niente verifica dell'utente (la fa la prova su Windows).
      kids.push(spawn(O, ['--dev', 'null', '--ifconfig-noexec', '--route-noexec', '--tls-server', '--proto', 'udp', '--local', '127.0.0.1', '--port', '51894', '--ca', 'ca.crt', '--cert', 's.crt', '--key', 's.key', '--dh', 'none', '--tls-crypt', 'tc.key', '--data-ciphers', 'AES-256-GCM', '--cipher', 'AES-256-GCM', '--ping', '3', '--ping-restart', '8'], { cwd: T, stdio: ['ignore', fs.openSync(T + '/srv.log', 'a'), 'ignore'] })); await sleep(800); if (process.env.DEBUG) console.log(fs.readFileSync(T + '/srv.log', 'utf8').slice(-700))
      const text = 'tls-client\ncipher AES-256-GCM\ndev tun\nproto udp\nremote 127.0.0.1 51894\nnobind\nca ca.crt\ncert c.crt\nkey c.key\ntls-crypt tc.key\nauth-user-pass\nremote-cert-tls server\nsetenv opt up "/bin/touch ' + T + '/eseguito"\nscript-security 2\nup /bin/false\nplugin /tmp/x.so\nlog /tmp/registro\n', o = cleanOvpn(text, n => fs.readFileSync(path.join(T, n))); assert.deepEqual(o.removed.sort(), ['plugin', 'up']); assert(o.login && !/up |plugin|log /.test(o.config)); ok('OpenVPN: profilo ripulito, file incorporati')
      const run = async (conf: string, args: string[], stdin: string) => { fs.writeFileSync(T + '/gestione', stdin, { mode: 0o600 }); const k = spawn(O, [...args.map(a => a === 'stdin' ? T + '/gestione' : a), // qui, senza terminale, la password di gestione non si legge da stdin
         '--dev', 'null', '--ifconfig-noexec', '--route-noexec'], { stdio: ['ignore', process.env.DEBUG ? 'inherit' : 'ignore', 'ignore'] }); return { kill: () => k.kill(), ended: new Promise<string>(r => k.once('exit', () => r(''))) } }
      const vo = new Vpns({ dir: T, store, changed: () => { }, wireproxy: W, linger: 500, patience: 6000, openvpn: run }), item = (id: string, x: any) => items.set(id, { id, type: 'vpn', kind: 'openvpn', name: id, config: o.config, ...x })
      const plain = o.config.replace('auth-user-pass\n', ''); let asked = ''; const key: any = async (q: any) => { asked = q.title; return ['giu sta"1'] }
      item('chiave', { config: plain }); const x = await vo.use('chiave', key); assert.match(asked, /password della chiave/); assert.equal(x.dial, undefined); assert.equal(vo.state('chiave').state, 'accesa'); assert(!left().some(f => f.endsWith('.conf'))); x.release(); await sleep(2500); assert.equal(vo.state('chiave').state, 'spenta'); assert.deepEqual(left(), []); ok('OpenVPN vero: si collega, chiede la password della chiave, si spegne da solo')
      // Strada di Linux: "pkexec" finto che aggiunge solo ciò che serve senza schede virtuali.
      fs.mkdirSync(T + '/bin'); fs.writeFileSync(T + '/bin/pkexec', '#!/bin/sh\n[ -f ' + T + '/nega ] && exit 126\nexec "$@" --dev null --ifconfig-noexec --route-noexec\n', { mode: 0o755 }); const PATH = process.env.PATH; process.env.PATH = T + '/bin:' + PATH
      const vl = new Vpns({ dir: T, store, changed: () => { }, wireproxy: W, linger: 500, openvpn: (c, a, i) => elevated(c, a, i, O) }); item('linux', { config: plain + '\nblock-outside-dns\nip-win32 dynamic\n' }); const l = await vl.use('linux', key); assert.equal(vl.state('linux').state, 'accesa'); assert(!left().some(f => /conf$|gestione$/.test(f))); l.release(); await sleep(2500); assert.equal(vl.state('linux').state, 'spenta'); assert.deepEqual(left(), [])
      fs.writeFileSync(T + '/nega', ''); await assert.rejects(vl.use('linux', key), /Annullato/); assert.equal(vl.state('linux').state, 'spenta'); assert.deepEqual(left(), []); process.env.PATH = PATH; ok('OpenVPN su Linux: parte con pkexec, si spegne da solo, rifiuto gestito')
      // Programma finto. Come visto su Windows, una riga arrivata subito dopo un'altra diventa la copia della prima.
      const said: string[] = [], fake = async (_c: string, args: string[], stdin: string) => { const srv = net.createServer(c => {
        c.on('error', () => { }); c.write('ENTER PASSWORD:'); let last = 0, before = ''
        const line = (t: string) => {
          if (Date.now() - last < 15) t = before; last = Date.now(); before = t; said.push(t + '\n')
          if (t === stdin.trim()) return c.write('SUCCESS: password is correct\r\n>INFO:OpenVPN\r\n>HOLD:Waiting for hold release:0\r\n'); const m = /^(username|password) "Auth"/.exec(t)
          c.write(m ? `SUCCESS: 'Auth' ${m[1]} entered, but not yet verified\r\n` : 'SUCCESS: fatto\r\n'); if (t === 'hold release' && !need) { need = true; c.write(">PASSWORD:Need 'Auth' username/password\r\n") }
          if (m?.[1] === 'password') c.write(t.includes('CRV1::stato::987') ? '>STATE:1,CONNECTED,SUCCESS,10.9.0.2,1.2.3.4,1194,,\r\n' : t.includes('codice') ? ">PASSWORD:Verification Failed: 'Auth' ['CRV1:R,E:stato:bWFyaW8=:Codice via SMS']\r\n>PASSWORD:Need 'Auth' username/password\r\n" : ">PASSWORD:Verification Failed: 'Auth'\r\n>STATE:1,EXITING,auth-failure,,,,,\r\n")
        }; let need = false; c.on('data', d => { const all = d.toString().split('\n').filter(Boolean); setTimeout(() => all.forEach(line), 20) }) }); await new Promise<void>(r => srv.listen(Number(args[args.indexOf('--management') + 2]), '127.0.0.1', r)); return { kill: () => srv.close(), ended: new Promise<string>(() => { }) } }
      const vf = new Vpns({ dir: T, store, changed: () => { }, wireproxy: W, linger: 300, openvpn: fake }); item('errata', { user: 'an"drea', password: 'no\\' }); await assert.rejects(vf.use('errata', no), /utente o password errati/); assert(said.join('').includes('username "Auth" "an\\"drea"\npassword "Auth" "no\\\\"'))
      item('codice', { user: 'mario', password: 'codice' }); (await vf.use('codice', async q => { assert.equal(q.text, 'Codice via SMS'); return ['987'] })).release(); vf.stopAll()
      item('sc', {}); let f: any; const sc = new Vpns({ dir: T, store, changed: () => { }, wireproxy: W, openvpn: async (c, a, i) => { const p = await fake(c, a, i); return p } }); await assert.rejects(sc.use('sc', async q => { f = q.fields!.map((x: any) => x.label); return null }), /Annullato/); assert.deepEqual(f, ['Utente', 'Password']); assert.equal(sc.state('sc').state, 'spenta')
      item('giu', { config: plain.replace('51894', '51895') }); await assert.rejects(vo.use('giu', key), /non risponde/); ok('OpenVPN: password errata, annullamento e server spento')
      await sleep(1500); assert.deepEqual(left(), []); assert(!fs.existsSync(T + '/eseguito')); ok('OpenVPN: niente file rimasti, script mai eseguiti')
    }
    if (win) {
      // OpenVPN vero, avviato dal suo servizio di Windows come fa l'app. Il server usa una seconda scheda virtuale.
      certs(OPENVPN); const slash = (x: string) => x.replace(/\\/g, '/'), pw = 'giù sta"1\\', log = T + '/srv.log', addr = () => Object.values(os.networkInterfaces()).flat().some(x => x?.address === '10.9.0.2'), route = () => execFileSync('route', ['print', '-4'], { encoding: 'latin1' }).includes('10.99.0.0')
      fs.writeFileSync(T + '/verifica.js', `const [u, p] = require('fs').readFileSync(process.argv[2], 'utf8').split(/\\r?\\n/); process.exit(u === 'mario' && p === ${JSON.stringify(pw)} ? 0 : 1)`)
      fs.writeFileSync(T + '/srv.ovpn', `dev tun\ntopology subnet\nserver 10.9.0.0 255.255.255.0\npush "route 10.99.0.0 255.255.255.0"\nproto udp\nlocal 127.0.0.1\nport 51894\nca ca.crt\ncert s.crt\nkey s.key\ndh none\ntls-crypt tc.key\nkeepalive 3 12\nverb 3\nscript-security 2\nauth-user-pass-verify '"${slash(process.execPath)}" "${slash(T)}/verifica.js"' via-file\n`)
      const up = async (extra: string[]) => {
        const k = spawn(OPENVPN, ['--config', 'srv.ovpn', ...extra], { cwd: T, stdio: ['ignore', fs.openSync(log, 'w'), fs.openSync(log + '.err', 'w')] }); let out: number | null | undefined; k.once('exit', c => { out = c }); kids.push(k)
        for (let i = 0; i < 80 && out === undefined; i++) { if (/Initialization Sequence Completed/.test(fs.readFileSync(log, 'utf8'))) return true; await sleep(500) }
        console.log(`server di prova con [${extra.join(' ')}]: uscita ${out}\n${fs.readFileSync(log, 'utf8').slice(-2500)}${fs.readFileSync(log + '.err', 'utf8').slice(-800)}`); k.kill(); await sleep(1500); return false
      }
      const tap = ['--dev-node', 'plancia-srv', '--windows-driver', 'tap-windows6']; if (!await up([...tap, '--ip-win32', 'netsh']) && !await up(tap) && !await up([])) throw new Error('il server di prova non parte')
      const o = cleanOvpn('client\ndev tun\nproto udp\nremote 127.0.0.1 51894\nnobind\nca ca.crt\ncert c.crt\nkey c.key\ntls-crypt tc.key\nauth-user-pass\nremote-cert-tls server\n', n => fs.readFileSync(path.join(T, n))), vo = new Vpns({ dir: T, store, changed: () => { }, wireproxy: W, linger: 500 }), key: any = async () => ['giu sta"1']
      items.set('vera', { id: 'vera', type: 'vpn', kind: 'openvpn', name: 'vera', config: o.config + `\nlog "${slash(T)}/cli.log"\n`, user: 'mario', password: pw }); items.set('errata', { ...items.get('vera'), id: 'errata', name: 'errata', password: 'no' })
      try {
        const x = await vo.use('vera', key); await sleep(1500); assert(addr(), 'indirizzo assente'); assert(route(), 'rotta assente'); assert(!left().some(f => f.endsWith('.conf'))); ok('OpenVPN dal servizio di Windows: collegata, indirizzo e rotta presenti')
        x.release(); await sleep(6000); assert.equal(vo.state('vera').state, 'spenta'); assert(!addr() && !route(), 'rete rimasta'); assert.deepEqual(left(), []); ok('OpenVPN: spenta da sola, rete come prima')
        await assert.rejects(vo.use('errata', key), /utente o password errati/); ok('OpenVPN: password errata riconosciuta')
      } catch (e) { for (const f of [log, T + '/cli.log']) console.error('--- ' + path.basename(f) + '\n' + (fs.existsSync(f) ? fs.readFileSync(f, 'utf8').slice(-4000) : 'assente')); throw e }
    }
  } catch (e: any) { code = 1; console.error('FALLITO', e.stack?.slice(0, 900)) }
  kids.forEach(k => k.kill()); await sleep(500); try { fs.rmSync(T, { recursive: true, force: true }) } catch { /* registro ancora aperto */ } process.exit(code)
})()
