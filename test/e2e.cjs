// Prova l'app vera: Electron + OpenSSH reale + server con password + MCP + RDP (xrdp locale).
const { _electron } = require('playwright-core'), { spawn, execFileSync } = require('child_process'), fs = require('fs'), path = require('path'), os = require('os'), assert = require('assert/strict'), http = require('http')
const { Server, utils } = require('ssh2')
const { Client } = require('@modelcontextprotocol/sdk/client/index.js'), { StreamableHTTPClientTransport } = require('@modelcontextprotocol/sdk/client/streamableHttp.js')
const T = fs.mkdtempSync(path.join(os.homedir(), '.plancia-e2e-')), SHOTS = process.env.SHOTS || path.join(T, 'shots'); fs.mkdirSync(SHOTS, { recursive: true })
const sleep = ms => new Promise(r => setTimeout(r, ms)), ok = m => console.log('  ok  ' + m)
const until = async (f, what, ms = 15000) => { const t = Date.now(); let e; while (Date.now() - t < ms) { try { const v = await f(); if (v) return v } catch (x) { e = x } await sleep(100) } throw new Error('Tempo scaduto: ' + what + (e ? ' – ' + e.message : '')) }
;(async () => {
  const kid = []; let app, code = 0
  try {
    // --- OpenSSH vero, con chiave
    for (const k of ['host', 'user']) execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', path.join(T, k)])
    fs.copyFileSync(path.join(T, 'user.pub'), path.join(T, 'auth')); fs.chmodSync(path.join(T, 'auth'), 0o600)
    fs.writeFileSync(path.join(T, 'sshd'), `Port 22922\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/auth\nPasswordAuthentication no\nUsePAM no\nPidFile none\nStrictModes no\nSubsystem sftp internal-sftp\nAllowTcpForwarding yes\nX11Forwarding yes\nX11UseLocalhost yes\nXAuthLocation /usr/bin/xauth\n`)
    kid.push(spawn('/usr/sbin/sshd', ['-D', '-e', '-f', path.join(T, 'sshd')], { stdio: 'ignore' }))
    // --- server finto con password e seconda domanda (2FA)
    const hk = utils.generateKeyPairSync('ed25519').private, fake = new Server({ hostKeys: [hk] }, c => { c.on('error', () => { }); c.on('authentication', x => {
      if (x.method === 'password') return x.username === 'pw' && x.password === 'giusta' ? x.accept() : x.reject(['password'])
      if (x.method === 'keyboard-interactive' && x.username === 'due') return x.prompt([{ prompt: 'Password: ', echo: false }, { prompt: 'Codice: ', echo: true }], a => a[0] === 'giusta' && a[1] === '123456' ? x.accept() : x.reject(['keyboard-interactive']))
      x.reject(x.username === 'due' ? ['keyboard-interactive'] : ['password']) }); c.on('ready', () => c.on('session', a => { const s = a(); s.on('pty', f => f && f()); s.on('window-change', f => f && f()); s.on('shell', f => { const ch = f(); ch.write('FINTO$ '); ch.on('data', d => ch.write(d.toString().replace(/\r/g, '\r\nFINTO$ '))) }) })) })
    await new Promise(r => fake.listen(22923, '127.0.0.1', r))
    const work = path.join(T, 'lavoro'); fs.mkdirSync(work); fs.writeFileSync(path.join(work, 'config.txt'), 'riga uno\nriga due\n', { mode: 0o640 }); fs.writeFileSync(path.join(T, 'carica.txt'), 'dal pc')
    fs.writeFileSync(path.join(T, 'bashrc'), 'PS1="mario@prova:\\w\\$ "\n')

    const data = path.join(T, 'dati'); fs.mkdirSync(data); fs.mkdirSync(path.join(T, 'kDrive'))
    fs.writeFileSync(path.join(data, 'impostazioni.json'), JSON.stringify({ claudeCmd: process.env.CLAUDE_CMD || 'claude' }))
    app = await _electron.launch({ executablePath: require('electron'), args: ['--no-sandbox', process.env.APP_DIR || path.join(__dirname, '..')], env: { ...process.env, PLANCIA_DATA: data, PLANCIA_TEST: '1', PLANCIA_LANG: process.env.PLANCIA_LANG || 'it', PLANCIA_XSERVER: '/usr/bin/Xvfb' } })
    const w = await app.firstWindow(); const logs = []; w.on('console', m => logs.push(m.type() + ': ' + m.text())); w.on('pageerror', e => logs.push('ERRORE PAGINA ' + e.stack)); app.process().stderr.on('data', d => { if (process.env.DEBUG) process.stderr.write(d) })
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setContentSize(1440, 900))
    global.logs = logs
    const shot = n => w.screenshot({ path: path.join(SHOTS, n + '.png') }), call = (m, ...a) => w.evaluate(([m, a]) => window.plancia.call(m, ...a), [m, a])
    const val = async (m, ...a) => { const r = await call(m, ...a); if (r.error !== undefined) throw new Error(m + ': ' + r.error); return r.value }
    const screen = i => w.evaluate(i => { const t = Object.entries(window.__terms).filter(([k]) => !k.startsWith('ai-'))[i][1], b = t.buffer.active, o = []; for (let y = 0; y < b.length; y++) o.push(b.getLine(y).translateToString(true)); return o.join('\n').trimEnd() }, i)

    // --- primo avvio
    await w.getByText('Benvenuto in Plancia').waitFor(); await shot('01-benvenuto')
    assert.equal((await call('sessionSave', {})).error, 'Plancia è bloccata'); ok('bloccata: l\'interfaccia non può chiamare il resto')
    await w.getByLabel('Password principale').fill('password-di-prova'); await w.getByLabel('Ripeti la password').fill('password-di-prova'); await w.getByRole('button', { name: 'Crea archivio' }).click()
    await w.getByText('Non hai ancora server.').waitFor(); ok('archivio creato')
    if (process.env.MOBA) { const r = await val('testImport', process.env.MOBA); ok('import MobaXterm reale: ' + JSON.stringify(r)); for (const s of (await val('state')).sessions) await val('sessionDelete', s.id) }

    const add = o => val('sessionSave', { kind: 'ssh', auth: 'password', folder: '', port: 22922, user: os.userInfo().username, host: '127.0.0.1', ...o })
    await app.evaluate(({ dialog }, f) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [f] }) }, path.join(T, 'user')); const keyId = await val('keyImport')
    const main = await add({ name: 'pve', folder: 'Homelab', auth: 'key', keyId }); await add({ name: 'vps', folder: 'Homelab', auth: 'key', keyId, jumpId: main, host: 'localhost' })
    await add({ name: 'Switch ufficio', folder: 'Clienti/Rossi', port: 22923, user: 'pw' }); await add({ name: 'Con 2FA', folder: 'Clienti/Rossi', port: 22923, user: 'due' })
    await add({ name: 'Porta chiusa', folder: 'Clienti/Bianchi', port: 1 }); await add({ name: 'Server Windows', folder: 'Clienti/Bianchi', kind: 'rdp', port: 3389, user: '', password: undefined })
    assert.equal((await call('sessionSave', { host: 'a b', port: 22 })).error, 'Indirizzo del server non valido')
    assert(!JSON.stringify(await val('state')).includes('PRIVATE KEY')); ok('chiavi mai esposte all\'interfaccia')
    await w.getByText('Server Windows').first().waitFor(); await shot('02-home')

    // --- SSH vero
    const connect = async n => { await w.keyboard.press('Control+k'); await w.getByPlaceholder("Cerca un server o un'azione").fill(n); await w.keyboard.press('Enter') }
    await w.locator('.brand').click(); await connect('pve'); await w.getByText('Prima connessione a 127.0.0.1:22922').waitFor(); await shot('03-chiave-host'); await w.getByRole('button', { name: 'Mi fido, continua' }).click()
    await until(async () => /[$#] ?$/.test(await screen(0)), 'prompt ssh'); await w.waitForTimeout(300)
    await w.locator('.xterm-helper-textarea').first().focus(); await w.keyboard.type(`PS1='mario@pve:\\w\\$ '; cd ${work}; clear`); await w.keyboard.press('Enter'); await until(async () => (await screen(0)).trim().endsWith('lavoro$'), 'prompt nuovo')
    await w.keyboard.type('echo perché-€-ok; ls --color=always'); await w.keyboard.press('Enter'); await until(async () => /\nperché-€-ok/.test(await screen(0)), 'utf8'); ok('SSH con chiave, UTF-8')
    await w.keyboard.type('stty size'); await w.keyboard.press('Enter'); await sleep(500); const cols = await w.evaluate(() => { const t = Object.values(window.__terms)[0]; return `${t.rows} ${t.cols}` }); assert((await screen(0)).includes('\n' + cols)); ok('dimensioni terminale corrette ' + cols)

    // --- SFTP
    await w.getByTitle('File sul server (SFTP)').click(); await w.locator('.files .crumbs button').nth(1).waitFor(); const id = await w.evaluate(() => Object.keys(window.__terms)[0])
    for (const p of work.replace(os.homedir() + '/', '').split('/')) { if (p.startsWith('.')) await w.getByText('Mostra i file nascosti').click(); await w.locator('.files .row', { hasText: p }).first().dblclick() }
    await w.locator('.files .row', { hasText: 'config.txt' }).dblclick(); await w.locator('.cm-content').click(); await w.keyboard.press('Control+Home'); await w.keyboard.type('# modificato\n'); await shot('04-editor'); await w.keyboard.press('Control+s'); await w.getByText(/Copia di prima/).waitFor()
    assert.equal(fs.readFileSync(path.join(work, 'config.txt'), 'utf8'), '# modificato\nriga uno\nriga due\n'); const bak = fs.readdirSync(work).find(f => f.includes('.bak-')); assert.equal(fs.readFileSync(path.join(work, bak), 'utf8'), 'riga uno\nriga due\n'); assert.equal(fs.statSync(path.join(work, 'config.txt')).mode & 0o777, 0o640); ok('modifica file: salvato, copia .bak, permessi uguali')
    await w.keyboard.press('Escape'); assert.equal(await val('sftpUpload', id, work, [path.join(T, 'carica.txt')]), 1)
    const again = val('sftpUpload', id, work, [path.join(T, 'carica.txt')]); await w.getByText('Sovrascrivere?').waitFor(); await w.getByRole('button', { name: 'Annulla' }).click(); assert.equal(await again, 0)
    assert.match((await call('sftpWrite', id, work + '/config.txt', 'x', 5)).error, /cambiato sul server/); ok('carica, chiede prima di sovrascrivere, rileva modifiche altrui')
    await app.evaluate(({ dialog, shell }, f) => { dialog.showSaveDialog = async () => ({ filePath: f }); shell.showItemInFolder = () => { } }, path.join(T, 'giu')); assert.equal(await val('sftpDownload', id, work), 3); assert.equal(fs.readFileSync(path.join(T, 'giu', 'carica.txt'), 'utf8'), 'dal pc'); ok('scarica cartella intera')

    // --- AI: un client MCP vero al posto di Claude/Codex
    const token = { v: '' }, stub = path.join(T, 'claude'); fs.writeFileSync(stub, `#!/bin/sh\necho "$PLANCIA_TOKEN" > ${T}/tok\necho "$@" > ${T}/args\necho pronto\nsleep 600\n`, { mode: 0o755 })
    await val('settings', { claudeCmd: stub, codexCmd: stub }); await w.getByTitle('Pannello AI').click(); await w.getByRole('button', { name: 'Avvia Codex' }).click()
    const args = await until(() => fs.readFileSync(T + '/args', 'utf8'), 'avvio codex'); token.v = fs.readFileSync(T + '/tok', 'utf8').trim(); const url = /url=(\S+)/.exec(args)[1]; assert(!args.includes(token.v)); ok('gettone fuori dalla riga di comando')
    const post = h => new Promise(r => { const q = http.request(url, { method: 'POST', headers: { 'content-type': 'application/json', ...h } }, x => r(x.statusCode)); q.end('{}') })
    assert.equal(await post({}), 401); assert.equal(await post({ authorization: 'Bearer x' }), 401); assert.equal(await post({ authorization: 'Bearer ' + token.v, origin: 'http://male.it' }), 401); ok('senza gettone o da un sito web: 401')
    const mcp = new Client({ name: 't', version: '1' }); await mcp.connect(new StreamableHTTPClientTransport(new URL(url), { requestInit: { headers: { authorization: 'Bearer ' + token.v } } }))
    assert(mcp.getInstructions().includes('propose_command')); const tool = async (name, a = {}) => { const r = await mcp.callTool({ name, arguments: a }); return (r.isError ? 'ERR ' : '') + r.content[0].text }
    assert.match(await tool('list_sessions'), /Nessuna sessione/); assert.match(await tool('read_terminal', { session_id: id }), /^ERR .*non ha acceso/); ok('AI spenta di default')
    await w.getByRole('switch').click(); await w.getByText("Accendere l'AI su pve?").waitFor(); await shot('05-accendi-ai'); await w.getByRole('button', { name: 'Accendi AI' }).click(); await w.getByText('Vede: pve').waitFor()
    assert.equal(JSON.parse(await tool('list_sessions'))[0].session_id, id); await w.locator('.xterm-helper-textarea').first().focus(); await w.keyboard.type('echo DB_PASSWORD=segreto99'); await w.keyboard.press('Enter'); await sleep(500)
    const seen = await tool('read_terminal', { session_id: id, lines: 30 }); assert(seen.includes('perché-€-ok') && !seen.includes('segreto99')); ok('lettura con segreti nascosti')
    let run = tool('propose_command', { session_id: id, command: 'printf "%s\\n" uno due; ls | wc -l', reason: 'Conto i file per capire quanto spazio serve alla copia.' }); await w.locator('.prop').waitFor(); await sleep(200); await shot('06-proposta'); await w.locator('.prop').getByRole('button', { name: 'Esegui' }).click()
    let out = await run; assert.match(out, /APPROVATO ed eseguito[\s\S]*\nuno\ndue\n\d+$/); ok('comando approvato, output pulito')
    assert.match(await tool('propose_command', { session_id: id, command: 'rm -rf /tmp/x', reason: 'pulizia' }), /^ERR Comando rischioso: proponi prima un backup/)
    run = tool('propose_command', { session_id: id, command: 'rm carica.txt', reason: 'Tolgo il file di prova.', rollback: 'Copia in /root/backup/carica.txt, si rimette con cp.' }); const card = w.locator('.prop'); await card.waitFor(); const go = card.getByRole('button', { name: 'Esegui' }); assert(await go.isDisabled()); await shot('07-rischioso')
    const pid = await w.evaluate(() => 0); await card.getByText('Ho un backup').click(); assert(!await go.isDisabled()); await card.getByRole('button', { name: 'Rifiuta' }).click(); await card.locator('.note').fill('Lo tengo'); await w.keyboard.press('Enter'); assert.match(await run, /RIFIUTATO.*Lo tengo/); assert(fs.existsSync(work + '/carica.txt')); ok('rischioso: serve la conferma del backup; rifiutato = non eseguito')
    run = tool('propose_command', { session_id: id, command: 'echo prima', reason: 'Prova modifica.' }); await card.waitFor(); await card.getByRole('button', { name: 'Modifica' }).click(); await card.locator('textarea').fill('echo dopo'); await card.getByRole('button', { name: 'Esegui' }).click(); assert.match(await run, /modifiche[\s\S]*echo dopo[\s\S]*\ndopo$/); ok('comando modificato dall\'utente')
    assert.match(await tool('propose_command', { session_id: id, command: 'ls ‮ x', reason: 'x' }), /invisibili/)
    await w.locator('.xterm-helper-textarea').first().focus(); await w.keyboard.type('mezzo comando'); run = tool('propose_command', { session_id: id, command: 'id', reason: 'Chi sono.' }); await card.waitFor(); await card.getByRole('button', { name: 'Esegui' }).click(); await w.getByText(/non è fermo a un prompt/).waitFor(); await w.locator('.xterm-helper-textarea').first().focus(); await w.keyboard.press('Control+c'); await sleep(500); await card.getByRole('button', { name: 'Esegui' }).click(); assert.match(await run, /uid=/); ok('non scrive sopra quello che stai digitando')
    run = tool('propose_command', { session_id: id, command: 'whoami', reason: 'Prova.' }); await card.waitFor(); await w.getByRole('switch').click(); assert.match(await run, /spenta/); assert.match(await tool('read_terminal', { session_id: id }), /^ERR/); ok('spegnere l\'AI annulla le proposte')
    const a = await val('audit'); assert.equal(a.broken, -1); assert(a.rows.some(r => r.action === 'rifiutato') && a.rows.some(r => r.action.includes('modificato'))); await w.getByTitle(/Mostra o nascondi/).waitFor(); await w.locator('.side-foot').getByRole('button', { name: 'Registro AI' }).click(); await w.getByText('Registro integro').waitFor(); await shot('08-registro'); await w.keyboard.press('Escape'); ok('registro completo e integro')

    // --- ponte, password, 2FA, errori
    await w.locator('.brand').click(); await connect('vps'); await w.getByRole('button', { name: 'Mi fido, continua' }).click(); await until(async () => /[$#] ?$/.test(await screen(1)), 'vps via pve'); ok('SSH attraverso server ponte')
    await w.keyboard.press('Control+Shift+KeyD'); await sleep(300)
    await connect2('Switch'); async function connect2(n) { await w.evaluate(() => { const a = document.activeElement; if (a.closest('.rdp')) a.blur() }); await w.keyboard.press('Control+Shift+KeyK'); await w.getByPlaceholder("Cerca un server o un'azione").last().fill(n); await w.keyboard.press('Enter') }
    await w.getByRole('button', { name: 'Mi fido, continua' }).click(); await w.getByRole('textbox', { name: 'Password' }).fill('sbagliata'); await w.keyboard.press('Enter'); await sleep(400); await w.getByRole('textbox', { name: 'Password' }).fill('giusta'); await w.keyboard.press('Enter'); await until(async () => (await screen(2)).includes('FINTO$'), 'password'); ok('password: errata, poi giusta')
    await connect2('2FA'); await w.getByRole('textbox', { name: 'Codice' }).waitFor(); await w.getByRole('textbox', { name: 'Password' }).fill('giusta'); await w.getByRole('textbox', { name: 'Codice' }).fill('123456'); await w.keyboard.press('Enter'); await until(async () => (await screen(3)).includes('FINTO$'), '2fa'); ok('accesso con secondo fattore')
    await shot('09-diviso'); await connect2('Porta chiusa'); await w.getByText(/rifiuta la connessione/).waitFor(); ok('errore di rete spiegato'); await w.getByRole('button', { name: 'Chiudi scheda' }).click()

    // --- tunnel, comandi salvati, più server, finestre grafiche, incolla
    {
      const net = require('net'), web = http.createServer((q, r) => r.end('pagina interna')); await new Promise(r => web.listen(22940, '127.0.0.1', r))
      const get = (port, opt = {}) => new Promise((y, n) => { http.get({ host: '127.0.0.1', port, ...opt }, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => y(b)) }).on('error', n) })
      await w.getByRole('button', { name: /^Tunnel/ }).click(); await w.getByRole('button', { name: 'Nuovo tunnel' }).click(); await w.getByLabel('Passa dal server').selectOption(main); await w.getByLabel('Destinazione vista dal server').fill('localhost'); await w.getByLabel('Porta', { exact: true }).fill('22940'); await w.getByLabel('Porta su questo PC').fill('22941'); await w.getByLabel('Nome').fill('Pagina interna'); await shot('14-tunnel-nuovo'); await w.getByRole('button', { name: 'Salva e accendi' }).click()
      await w.locator('.tag.attivo').waitFor(); assert.equal(await get(22941), 'pagina interna'); assert.equal((await val('state')).tunnels[0].live.state, 'attivo')
      const lan = Object.values(os.networkInterfaces()).flat().find(i => i.family === 'IPv4' && !i.internal); if (lan) await assert.rejects(new Promise((y, n) => net.connect(22941, lan.address, y).on('error', n))); ok('tunnel verso il server, chiuso dalla rete')
      const dyn = await val('tunnelSave', { kind: 'dinamico', sessionId: main, listenPort: 22942, name: 'Proxy ufficio' }); await val('tunnelStart', dyn)
      const viaSocks = await new Promise((y, n) => { const c = net.connect(22942, '127.0.0.1'); let b = ''; c.on('data', d => { b += d.toString('latin1'); if (b.length === 2) c.write(Buffer.from([5, 1, 0, 3, 9, ...Buffer.from('localhost'), 22940 >> 8, 22940 & 255])); else if (b.length === 12) c.write('GET / HTTP/1.0\r\n\r\n') }); c.on('close', () => y(b)); c.on('error', n); c.write(Buffer.from([5, 1, 0])) }); assert(viaSocks.endsWith('pagina interna')); ok('tunnel proxy SOCKS5')
      const rem = await val('tunnelSave', { kind: 'remoto', sessionId: main, listenPort: 22943, host: '127.0.0.1', port: 22940, name: 'Verso il PC' }); await val('tunnelStart', rem); assert.equal(await get(22943), 'pagina interna'); await sleep(200); await shot('15-tunnel'); ok('tunnel dal server al PC')
      const twin = await val('tunnelSave', { kind: 'locale', sessionId: main, listenPort: 22941, host: 'localhost', port: 1, name: 'Doppio' }); assert.match((await call('tunnelStart', twin)).error, /già occupata/); await val('tunnelDelete', twin); assert.match((await call('sessionDelete', main)).error, /Usata dal tunnel/)
      // il server cade e torna: il tunnel si ricollega da solo (secondo sshd, tutto suo)
      fs.writeFileSync(path.join(T, 'sshd2'), fs.readFileSync(path.join(T, 'sshd'), 'utf8').replace('Port 22922', 'Port 22924')); const second = () => { const k = spawn('/usr/sbin/sshd', ['-D', '-e', '-f', path.join(T, 'sshd2')], { stdio: 'ignore' }); kid.push(k); return k }, sshd = second(); await sleep(400)
      const falls = await add({ name: 'Che cade', auth: 'key', keyId, port: 22924 }), ft = await val('tunnelSave', { kind: 'locale', sessionId: falls, listenPort: 22944, host: 'localhost', port: 22940, name: 'Che cade' }), up = call('tunnelStart', ft); await w.getByRole('button', { name: 'Mi fido, continua' }).click(); await up; assert.equal(await get(22944), 'pagina interna')
      const below = p => fs.readFileSync(`/proc/${p}/task/${p}/children`, 'utf8').split(' ').filter(Boolean).flatMap(c => [Number(c), ...below(c)]), victims = below(sshd.pid), live = async () => (await val('state')).tunnels.find(t => t.id === ft).live; assert(victims.length); sshd.kill(); for (const v of victims) try { process.kill(v, 'SIGKILL') } catch { }
      await until(async () => (await live()).state === 'apre', 'caduta'); second(); await until(async () => await get(22944).catch(() => '') === 'pagina interna', 'ritorno', 60000); ok('tunnel ricollegato da solo dopo una caduta')
      for (const t of (await val('state')).tunnels) await val('tunnelStop', t.id); await assert.rejects(get(22941)); await assert.rejects(get(22943)); ok('tunnel spenti: porte chiuse'); await w.keyboard.press('Escape'); web.close()
    }
    {
      // finestre grafiche: programma X vero attraverso sshd
      fs.writeFileSync(T + '/x.py', `import os,socket,struct,subprocess
d=os.environ['DISPLAY'];n=int(d.split(':')[1].split('.')[0]);good='${'$'}{1:-}'
def go(c):
  s=socket.create_connection(('127.0.0.1',6000+n));m=b'MIT-MAGIC-COOKIE-1';s.sendall(struct.pack('<BxHHHHxx',0x6c,11,0,len(m),len(c))+m+b'\\0\\0'+c);r=b''
  while len(r)<200:
    x=s.recv(4096)
    if not x: break
    r+=x
  return r[:1]==b'\\1' and b'X.Org' in r
k=bytes.fromhex(subprocess.check_output(['xauth','list',d]).split()[2].decode())
print('GRAFICA',go(k),go(bytes(16)))
`.replaceAll('\\\\', '\\'))
      await add({ name: 'Grafico', folder: 'Homelab', auth: 'key', keyId, x11: true }); const n0 = await w.evaluate(() => Object.keys(window.__terms).filter(k => !k.startsWith('ai-')).length); await connect2('Grafico'); await until(async () => /[$#] ?$/.test(await screen(n0)), 'sessione grafica'); await w.keyboard.type(`python3 ${T}/x.py`); await w.keyboard.press('Enter'); await until(async () => /GRAFICA True False/.test(await screen(n0)), 'x11', 20000); ok('finestre grafiche: programma autorizzato sì, gettone sbagliato no')
      assert.equal(fs.readdirSync(data).filter(f => f.startsWith('x11-')).length, 1); await w.keyboard.press('Control+Shift+KeyW'); await until(() => !fs.readdirSync(data).some(f => f.startsWith('x11-')), 'pulizia x11'); ok('schermo grafico chiuso con la scheda')
    }
    {
      await val('snippetSave', { name: 'Stato di un servizio', folder: 'Base', command: 'echo servizio {{nome}}' }); await val('snippetSave', { name: 'Spazio dischi', folder: 'Base', command: 'df -h /' }); assert.match((await call('snippetSave', { command: 'ls \u202e x' })).error, /invisibili/)
      await w.locator('.tab', { hasText: 'pve' }).first().click(); await w.locator('.strip').first().getByTitle('Comandi salvati').click(); await w.getByText('Da usare su pve').waitFor(); await shot('16-comandi'); await w.getByText('Stato di un servizio').click(); await w.getByLabel('nome').fill('nginx'); await w.getByRole('button', { name: 'Esegui' }).click(); await until(async () => /\nservizio nginx/.test(await screen(0)), 'comando salvato'); ok('comando salvato con valore da riempire')
      await w.keyboard.press('Control+Shift+KeyM'); await w.getByRole('button', { name: /Esegui su \d server/ }).waitFor(); const area = w.locator('.multi textarea'); await area.fill('echo da-tutti; hostname'); await w.getByRole('button', { name: /Esegui su \d server/ }).click(); await w.getByText(/Finito su \d di \d/).waitFor({ timeout: 20000 }); assert((await w.locator('.results pre').allInnerTexts()).filter(t => t.includes('da-tutti\n' + os.hostname())).length >= 2); await shot('17-piu-server'); ok('comando su più server con risultati affiancati')
      await area.fill('rm -rf /tmp/niente'); assert(await w.getByRole('button', { name: /Esegui su \d server/ }).isDisabled()); assert.match((await call('multi', [id], 'rm -rf /tmp/niente', false)).error, /backup/); assert((await val('audit')).rows.some(r => /^invio a \d server$/.test(r.action))); ok('rischioso su più server: serve il backup; tutto nel registro'); await w.keyboard.press('Escape')
      await app.evaluate(({ clipboard }) => clipboard.writeText('echo a\necho b\u001b[201~\n')); const paste = val('paste', false); await w.getByText('Incollare 2 righe?').waitFor(); await w.getByRole('button', { name: 'Annulla' }).click(); assert.equal(await paste, ''); assert.equal(await val('paste', true), 'echo a\necho b[201~\n'); ok('incolla: chiede per più righe, toglie i caratteri di controllo')
    }
    {
      // apparato vecchio: solo SHA-1 e CBC
      const old = new Server({ hostKeys: [utils.generateKeyPairSync('rsa', { bits: 2048 }).private], algorithms: { kex: ['diffie-hellman-group14-sha1'], serverHostKey: ['ssh-rsa'], cipher: ['aes128-cbc'], hmac: ['hmac-sha1'] } }, c => { c.on('error', () => { }); c.on('authentication', x => x.method === 'password' ? x.accept() : x.reject(['password'])); c.on('ready', () => c.on('session', a => { const s = a(); s.on('pty', f => f && f()); s.on('window-change', f => f && f()); s.on('shell', f => f().write('VECCHIO> ')) })) }); await new Promise(r => old.listen(22950, '127.0.0.1', r))
      const o = await add({ name: 'Vecchio', port: 22950, user: 'x', password: 'x' }); await connect2('Vecchio'); await w.getByText(/usa solo cifrature superate/).waitFor(); await w.getByRole('button', { name: 'Chiudi scheda' }).click(); await add({ id: o, name: 'Vecchio', port: 22950, user: 'x', legacy: true }); await connect2('Vecchio'); await w.getByRole('button', { name: 'Mi fido, continua' }).click(); await w.waitForFunction(() => Object.values(window.__terms).some(t => t.buffer.active.getLine(0)?.translateToString().includes('VECCHIO>'))); ok('cifrature vecchie rifiutate, accettate solo se permesse'); await w.keyboard.press('Control+Shift+KeyW'); old.close()
    }

    // --- VPN WireGuard vera: SSH e RDP ci passano dentro, si accende e si spegne da sola
    if (process.env.WIREPROXY) {
      const pair = () => { const k = require('crypto').generateKeyPairSync('x25519'); return { priv: k.privateKey.export({ format: 'der', type: 'pkcs8' }).subarray(-32).toString('base64'), pub: k.publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('base64') } }, a = pair(), b = pair()
      fs.writeFileSync(T + '/wg.conf', `[Interface]\nPrivateKey = ${b.priv}\nAddress = 10.77.0.1/32\nListenPort = 51873\n[Peer]\nPublicKey = ${a.pub}\nAllowedIPs = 10.77.0.2/32\n[TCPServerTunnel]\nListenPort = 7001\nTarget = 127.0.0.1:22922\n[TCPServerTunnel]\nListenPort = 7003\nTarget = 127.0.0.1:3389\n`); kid.push(spawn(process.env.WIREPROXY, ['-s', '-c', T + '/wg.conf'], { stdio: 'ignore' }))
      fs.writeFileSync(T + '/Cliente Rossi.conf', `[Interface]\nPrivateKey = ${a.priv}\nAddress = 10.77.0.2/32\n[Peer]\nPublicKey = ${b.pub}\nAllowedIPs = 10.77.0.0/24\nEndpoint = 127.0.0.1:51873\n`); const { id: vpnId } = await val('testVpn', T + '/Cliente Rossi.conf'), base = (await val('state')).sessions.find(s => s.id === main), live = async () => (await val('state')).vpns[0].live.state
      assert(!JSON.stringify(await val('state')).includes(a.priv)); await add({ ...base, id: undefined, name: 'Via VPN', host: '10.77.0.1', port: 7001, jumpId: undefined, vpnId }); await connect2('Via VPN'); await w.getByText('Prima connessione a 10.77.0.1:7001').waitFor({ timeout: 20000 }); await w.getByRole('button', { name: 'Mi fido, continua' }).click(); await until(async () => (await val('state')).vpns[0].live.uses === 1 && await live() === 'accesa', 'VPN accesa'); ok('VPN accesa da sola, SSH ci passa dentro')
      await w.locator('.side-foot').getByRole('button', { name: /^VPN/ }).click(); await sleep(300); await shot('16-vpn'); await w.getByTitle('Modifica Cliente Rossi').click(); await sleep(200); await w.keyboard.press('Escape'); await sleep(200); await w.keyboard.press('Escape'); await sleep(200); assert.equal(await w.locator('.veil').count(), 0); assert.match((await call('vpnDelete', vpnId)).error, /Usata dalla sessione/)
      await w.getByRole('button', { name: 'Chiudi Via VPN' }).click(); await until(async () => await live() === 'spenta', 'VPN spenta', 20000); assert(!fs.readdirSync(data).some(f => /^vpn-/.test(f))); ok('VPN spenta da sola con l\'ultima sessione')
      if (!process.env.NO_RDP) { await val('settings', { rdpTabs: true }); await add({ name: 'RDP via VPN', kind: 'rdp', host: '10.77.0.1', port: 7003, user: 'x', password: 'x', vpnId }); await connect2('RDP via VPN'); await w.getByText('Prima connessione a 10.77.0.1:7003').waitFor({ timeout: 20000 }); await w.getByRole('button', { name: 'Mi fido, continua' }).click(); await w.locator('.rdp-bar').waitFor({ timeout: 20000 }); await w.locator('.rdp-bar').getByTitle('Disconnetti').click(); await until(async () => await live() === 'spenta', 'VPN spenta dopo RDP', 20000); ok('RDP attraverso la VPN') }
      await w.getByTitle('Nuova sessione (Ctrl+N)').click(); await sleep(300); await shot('17-sessione-vpn'); await w.keyboard.press('Escape')
    }
    // --- RDP: fino alla schermata di accesso di xrdp (la finestra propria si prova in rdp.cjs)
    await val('settings', { rdpTabs: true })
    if (!process.env.NO_RDP) {
      await connect2('Server Windows'); await w.getByRole('textbox', { name: 'Utente' }).fill('nessuno'); await w.getByRole('textbox', { name: 'Password' }).fill('x'); await w.keyboard.press('Enter'); await w.getByText('Prima connessione a 127.0.0.1:3389').waitFor({ timeout: 15000 }); await w.getByRole('button', { name: 'Mi fido, continua' }).click()
      await w.locator('.rdp-bar').waitFor({ timeout: 20000 }); await sleep(5000); await shot('10-rdp'); ok('RDP collegato')
    }
    // --- certificato come quello di Windows (senza digitalSignature), solo ECDHE: Electron lo rifiuta, il componente Node no
    {
      const tls = require('tls'), net = require('net'); execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', T + '/w.key', '-out', T + '/w.crt', '-days', '100', '-subj', '/CN=WINSRV', '-addext', 'keyUsage=critical,keyEncipherment,dataEncipherment'], { stdio: 'ignore' })
      const seen = []; const win = net.createServer(c => { c.on('error', () => { }); c.once('data', () => { c.write(Buffer.from('030000130ed000001234000209080002000000', 'hex')); const t = new tls.TLSSocket(c, { isServer: true, key: fs.readFileSync(T + '/w.key'), cert: fs.readFileSync(T + '/w.crt'), ciphers: 'ECDHE-RSA-AES256-GCM-SHA384', maxVersion: 'TLSv1.2' }); t.on('error', () => { }); t.on('secure', () => seen.push('tls')); t.on('data', d => { seen.push(d.length); t.write(Buffer.from('300da003020106a4060204c000006d', 'hex')) }) }) }); await new Promise(r => win.listen(22935, '127.0.0.1', r))
      for (const [n, jumpId] of [['Win diretto', undefined], ['Win via ponte', main]]) { seen.length = 0; await add({ name: n, kind: 'rdp', port: 22935, user: 'EXAMPLE\\adm', password: 'x', jumpId, host: jumpId ? 'localhost' : '127.0.0.1' }); await connect2(n); await w.getByText(/Prima connessione a .*:22935/).waitFor({ timeout: 15000 }); await w.getByRole('button', { name: 'Mi fido, continua' }).click(); await until(() => seen.length > 1 && seen[0] === 'tls', 'CredSSP dopo TLS'); await w.locator('.over').filter({ hasNotText: 'Mi collego' }).getByText(/non riuscita|rifiutato|errata/).first().waitFor({ timeout: 15000 }); ok(n + ': TLS riuscito, NLA iniziato (' + seen[1] + ' byte) e risposta del server ricevuta'); await w.keyboard.press('Control+Shift+KeyW'); await sleep(300); const c = w.getByRole('button', { name: 'Chiudi ' + n }); if (await c.count()) await c.click() }
      win.close()
    }
    // --- blocco e sincronizzazione
    await val('testSync', path.join(T, 'kDrive', 'archivio.plancia')); assert.equal((await val('state')).sync.state, 'ok'); assert(!fs.readFileSync(path.join(T, 'kDrive', 'archivio.plancia'), 'utf8').includes('pve')); ok('file kDrive scritto e cifrato')
    await w.getByTitle('Blocca', { exact: true }).click(); await w.getByText('Plancia è bloccata').waitFor(); await shot('11-bloccata'); assert.equal((await call('write', id, 'x')).error, 'Plancia è bloccata'); await w.getByLabel('Password principale').fill('sbagliata-xx'); await w.keyboard.press('Enter'); await w.getByText('Password principale errata').waitFor(); await w.getByLabel('Password principale').fill('password-di-prova'); await w.keyboard.press('Enter'); await w.locator('.side').waitFor(); assert((await screen(0)).includes('uid=')); ok('blocco e sblocco, sessioni ancora vive')
    await val('settings', { theme: 'chiaro' }); await w.getByTitle('Impostazioni').click(); await sleep(300); await shot('12-impostazioni-chiaro'); await w.keyboard.press('Escape'); await sleep(200); await shot('13-chiaro')
    // --- gruppi: creati vuoti, annidati, rinominati, server trascinati, eliminati senza perdere server
    {
      const st = () => val('state'), group = n => w.locator('.node.dir').filter({ has: w.getByText(n, { exact: true }) }), box = w.locator('.modal'), folder = async n => (await st()).sessions.find(s => s.name === n)?.folder
      const make = async (n, into) => { await w.getByTitle('Nuovo gruppo', { exact: true }).click(); await box.getByLabel('Nome').fill(n); if (into) await box.getByLabel('Dentro il gruppo').selectOption(into); await box.getByRole('button', { name: 'Salva' }).click(); await box.waitFor({ state: 'detached' }); await group(n).waitFor() }
      await make('Lavoro'); await make('Italia', 'Lavoro'); await make('Casa'); assert.deepEqual((await st()).groups.filter(g => /Lavoro|Casa/.test(g)).sort(), ['Casa', 'Lavoro', 'Lavoro/Italia'])
      await w.locator('.node').filter({ hasText: 'Vecchio' }).dragTo(group('Italia')); await until(async () => await folder('Vecchio') === 'Lavoro/Italia', 'trascinamento'); await sleep(200); await shot('18-gruppi')
      await group('Lavoro').hover(); await w.getByTitle('Modifica gruppo Lavoro').click(); await box.getByLabel('Nome').fill('Ufficio'); await box.getByRole('button', { name: 'Salva' }).click(); await until(async () => await folder('Vecchio') === 'Ufficio/Italia', 'rinomina'); assert.deepEqual((await st()).groups.filter(g => /Lavoro|Ufficio/.test(g)).sort(), ['Ufficio', 'Ufficio/Italia'])
      assert.match((await call('groupSave', 'Ufficio', 'Ufficio/Italia/x')).error, /dentro se stesso/); await group('Italia').hover(); await w.getByTitle('Modifica gruppo Italia').click(); await box.getByRole('button', { name: 'Elimina' }).click(); await w.locator('.modal.ask').getByRole('button', { name: 'Elimina' }).click(); await until(async () => await folder('Vecchio') === 'Ufficio', 'eliminazione'); await group('Italia').waitFor({ state: 'detached' })
      await w.keyboard.press('Escape'); await w.locator('.node').filter({ hasText: 'Vecchio' }).dragTo(w.locator('.tree'), { targetPosition: { x: 60, y: 4 } }).catch(() => { }); await val('sessionMove', (await st()).sessions.find(s => s.name === 'Vecchio').id, ''); await group('Ufficio').waitFor(); ok('gruppi: vuoti, annidati, rinominati, trascinati, eliminati senza perdere server')
    }
    // --- lingue: si cambiano al volo e non deve restare italiano a schermo
    for (const [lang, S] of [['de', { set: 'Einstellungen', close: 'Schließen', open: ['VPN', 'Tunnel', 'Gespeicherte Befehle', 'An mehrere Server senden', 'KI-Protokoll'], add: 'Neue Sitzung (Strg+N)' }], ['en', { set: 'Settings', close: 'Close', open: ['VPN', 'Tunnels', 'Saved commands', 'Send to several servers', 'AI log'], add: 'New session (Ctrl+N)' }]]) {
      await val('settings', { lang }); await until(() => w.evaluate(l => document.documentElement.lang === l, lang), 'lingua ' + lang); const left = new Set()
      const look = async n => { await sleep(300); await shot(`lingua-${lang}-${n}`); for (const t of await w.evaluate(() => { const o = [], box = document.querySelector('.modal') ?? document.querySelector('.side'); for (const e of box.querySelectorAll('*')) { if (e.closest('.audit')) continue; for (const a of ['title', 'placeholder', 'aria-label']) if (e.getAttribute(a)) o.push(e.getAttribute(a)); for (const c of e.childNodes) if (c.nodeType === 3 && c.data.trim()) o.push(c.data.trim()) } return o })) if (/[àèéìòù]|\b(il|della|del|che|non|per|una|con|sul|dal|questo|scegli|nessun[oa]?|salva|modifica|accendi|spegni)\b/i.test(t.replace(/Con 2FA|Che cade|Verso il PC/g, ''))) left.add(t) }
      await look('barra'); await w.getByTitle(S.set, { exact: true }).click(); await look('impostazioni'); await w.keyboard.press('Escape'); await w.getByTitle(S.add, { exact: true }).click(); await look('sessione'); await w.keyboard.press('Escape')
      for (const [i, b] of S.open.entries()) { await w.locator('.side-foot').getByRole('button', { name: b }).click(); await w.locator('.modal').waitFor(); await look('finestra' + i); await w.locator('.modal > header').getByTitle(S.close, { exact: true }).click() }
      assert.match((await call('sessionSave', { host: '' })).error, lang === 'de' ? /Ungültige Serveradresse/ : /Invalid server address/); if (left.size) console.log('  resta in italiano (' + lang + '):', [...left]); else ok('interfaccia in ' + lang)
    }
    await val('settings', { lang: 'it' })
    const bad = logs.filter(l => /^(error|ERRORE)/.test(l)); console.log(bad.length ? 'ERRORI CONSOLE:\n' + bad.join('\n') : '  ok  nessun errore in console'); void pid
  } catch (e) { code = 1; console.error('FALLITO', e.stack?.slice(0, 1800)); console.error((global.logs || []).slice(-15).join('\n')); try { await (await app.firstWindow()).screenshot({ path: path.join(SHOTS, 'errore.png') }) } catch { } }
  await Promise.race([app?.close().catch(() => { }), sleep(5000)]); kid.forEach(k => k.kill()); if (!process.env.KEEP) fs.rmSync(T, { recursive: true, force: true }); process.exit(code)
})()
