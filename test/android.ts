// Prova l'APK in un emulatore: archivio dal selettore file, SSH verso un OpenSSH vero, comando digitato, scrittura del file condiviso.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { Store } from '../src/main/store'
const T = fs.mkdtempSync(path.join(os.tmpdir(), 'plancia-a-')), OUT = 'uscita/schermate', sleep = (n: number) => new Promise(r => setTimeout(r, n))
const adb = (...a: string[]) => execFileSync('adb', a, { maxBuffer: 1 << 26 }), sh = (c: string) => adb('shell', c).toString(); let shots = 0
const shot = (n: string) => fs.writeFileSync(`${OUT}/a${++shots}-${n}.png`, adb('exec-out', 'screencap', '-p'))
/** Schermata tutta nera o di un solo colore: succede quando Android la vieta. Un PNG così si comprime a pochissimo. */
const blank = (png: Buffer) => png.length < 30000
interface N { text: string; desc: string; hint: string; cls: string; x: number; y: number; b: number[] }
function nodes(): N[] { let x: string; try { sh('uiautomator dump /sdcard/ui.xml >/dev/null 2>&1'); x = sh('cat /sdcard/ui.xml') } catch { return [] } return [...x.matchAll(/<node [^>]*>/g)].map(m => { const g = (k: string) => (new RegExp(` ${k}="([^"]*)"`).exec(m[0])?.[1] ?? '').replace(/&#10;/g, '\n').replace(/&apos;/g, "'").replace(/&amp;/g, '&'), b = g('bounds').match(/\d+/g)!.map(Number); return { text: g('text'), desc: g('content-desc'), hint: g('hint'), cls: g('class'), x: (b[0] + b[2]) >> 1, y: (b[1] + b[3]) >> 1, b } }) }
async function find(re: RegExp, ms = 40000, cls?: string): Promise<N> { const t = Date.now(); let l: N[] = []; while (Date.now() - t < ms) { l = nodes(); const n = l.find(n => (re.test(n.text) || re.test(n.desc) || re.test(n.hint)) && (!cls || n.cls.endsWith(cls)) && n.b[3] > n.b[1]); if (n) return n; await sleep(600) } throw new Error(`Non trovo ${re}. Sullo schermo: ${l.map(n => n.text || n.desc || n.hint).filter(Boolean).join(' | ')}`) }
const tap = async (re: RegExp, cls?: string) => { const n = await find(re, 40000, cls); sh(`input tap ${n.x} ${n.y}`); await sleep(700); return n }, ok = (m: string) => console.log('  ok  ' + m)
void (async () => {
  fs.mkdirSync(OUT, { recursive: true }); let d
  try {
    for (const k of ['host', 'user']) execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', path.join(T, k)]); fs.copyFileSync(T + '/user.pub', T + '/auth'); fs.chmodSync(T + '/auth', 0o600)
    fs.writeFileSync(T + '/c', `Port 22922\nListenAddress 127.0.0.1\nHostKey ${T}/host\nAuthorizedKeysFile ${T}/auth\nPasswordAuthentication no\nUsePAM no\nPidFile none\nStrictModes no\n`); d = spawn('/usr/sbin/sshd', ['-D', '-e', '-f', T + '/c'], { stdio: ['ignore', 'ignore', fs.openSync(T + '/log', 'w')] })
    const shared = T + '/archivio.plancia', pc = new Store(T + '/pc', () => shared); await pc.create('password-di-prova')
    await pc.put({ id: 'k', type: 'key', updatedAt: 0, name: 'chiave', privateKey: fs.readFileSync(T + '/user', 'utf8') }, { id: 's', type: 'session', updatedAt: 0, kind: 'ssh', name: 'serverprova', folder: '', host: '10.0.2.2', port: 22922, user: os.userInfo().username, auth: 'key', keyId: 'k' }, { id: 'r', type: 'session', updatedAt: 0, kind: 'rdp', name: 'desktopremoto', folder: '', host: '10.0.2.2', port: 3389, user: 'nessuno', auth: 'password', password: 'x' }, { id: 'p', type: 'session', updatedAt: 0, kind: 'rdp', name: 'desktopviaponte', folder: '', host: '127.0.0.1', port: 3389, user: 'nessuno', auth: 'password', password: 'x', jumpId: 's' }); await pc.syncNow()
    adb('push', shared, '/sdcard/Download/archivio.plancia'); adb('install', '-r', fs.readdirSync('uscita').filter(f => f.endsWith('.apk')).map(f => 'uscita/' + f)[0]); sh('logcat -c'); sh('am start -W -n it.plancia.app/.MainActivity'); await find(/I tuoi server/); shot('protetta'); assert(blank(adb('exec-out', 'screencap', '-p')), 'le schermate devono essere vietate'); ok('l\'app si avvia, schermate vietate')
    await tap(/^/, 'EditText'); sh('input text password-di-prova'); await sleep(500); await tap(/Scegli il file su kDrive/); await sleep(2500); shot('selettore')
    for (let i = 0; i < 4 && !nodes().some(n => /^archivio\.plancia$/.test(n.text)); i++) { await tap(/Show roots|Mostra/); await sleep(1500); const d = nodes().find(n => /^Downloads?$/.test(n.text)); if (d) sh(`input tap ${d.x} ${d.y}`); await sleep(3000) } await tap(/^archivio\.plancia$/); await find(/serverprova/, 60000); await tap(/Permetti le schermate/); await sleep(1500); shot('elenco'); ok('archivio aperto dal selettore file di Android')
    await tap(/^serverprova/); await find(/Mi fido/); shot('fiducia'); await tap(/Mi fido/); await tap(/^(Allow|Consenti)$/)
    await sleep(3000); await find(/^Esc$/); sh('input tap 500 900'); await sleep(2000); shot('terminale'); sh(`input text 'touch%s${T}/fatto'`); sh('input keyevent 66'); for (let i = 0; i < 40 && !fs.existsSync(T + '/fatto'); i++) await sleep(250); assert(fs.existsSync(T + '/fatto')); shot('comando'); ok('SSH con chiave ed25519, comando eseguito sul server')
    // Tastiera a schermo: due tocchi sulla prima fila di lettere, poi Invio. Il server deve ricevere proprio quelle lettere.
    fs.writeFileSync(T + '/size', sh('wm size') + sh('dumpsys window InputMethod | grep -iE "frame|touchable" | head -8')); console.log(fs.readFileSync(T + '/size', 'utf8'))
    if (process.env.TASTI) { sh(`input text 'cat%s>%s${T}/tasti'`); sh('input keyevent 66'); await sleep(400); const taps = process.env.TASTI.split(' ').map(k => 'input tap ' + k.replace(',', ' ')).join('; '); for (let i = 0; i < 6; i++) { sh(taps); await sleep(300) } await sleep(800); shot('tastiera'); const got = fs.readFileSync(T + '/tasti', 'utf8'); console.log('tastiera a schermo:', JSON.stringify(got)); assert.equal(got, (process.env.ATTESO + '\n').repeat(6)); sh('input keycombination 113 32'); await sleep(500); ok('tastiera a schermo senza lettere doppie o corrette') }
    sh('input keyevent 3'); await sleep(4000); assert.match(sh('dumpsys activity services it.plancia.app'), /isForeground=true/); sh('am start -n it.plancia.app/.MainActivity'); await sleep(1500); ok('sessione viva in secondo piano')
    // Desktop remoto dentro l'app: xrdp vero, diretto e poi attraverso il server SSH.
    sh('input keyevent 4'); await sleep(800); if (!nodes().some(n => /^desktopremoto/.test(n.text))) { sh('input keyevent 4'); await sleep(800) }
    for (const n of ['desktopremoto', 'desktopviaponte']) {
      await tap(new RegExp('^' + n)); if (n === 'desktopremoto') { await find(/Prima connessione a 10\.0\.2\.2:3389/); shot('rdp-fiducia'); await tap(/Mi fido/) } else { await find(/Prima connessione a 127\.0\.0\.1:3389/); await tap(/Mi fido/) }
      await find(/^(Win|Maiusc)$/); await sleep(6000); shot(n); assert(!nodes().some(x => /Ricollega/.test(x.text)), 'desktop remoto caduto'); const a = adb('exec-out', 'screencap', '-p'); assert(!blank(a), 'desktop remoto vuoto')
      const ime = () => /mInputShown=true/.test(sh('dumpsys input_method')); assert(!ime(), 'la tastiera non deve aprirsi da sola')
      if (n === 'desktopremoto') {
        // Due lettere nel campo password, poi Invio: xrdp prova l'accesso e mostra il suo registro.
        sh('input tap 540 1180'); await sleep(800); await tap(/^Tastiera$/); await sleep(2000); assert(ime(), 'tastiera aperta dal pulsante'); shot('rdp-tastiera'); if (process.env.TASTI) for (const k of process.env.TASTI.split(' ')) { const [x, y] = k.split(','); sh(`input tap ${x} ${y}`); await sleep(250) } await sleep(3500); shot('rdp-digitato'); sh('input keyevent 4'); await sleep(1500); assert(!ime()); shot('rdp-tocco'); assert.match(sh('dumpsys activity services it.plancia.app'), /isForeground=true/) }
      await tap(/^Altro$/); await tap(/Chiudi sessione/); ok(n === 'desktopremoto' ? 'desktop remoto dentro l\'app' : 'desktop remoto attraverso il server SSH')
    }
    adb('pull', '/sdcard/Download/archivio.plancia', shared); await pc.syncNow(); assert.equal(pc.sync.state, 'ok'); assert.deepEqual(pc.items('hostkey').map(x => x.id).sort(), ['hk:10.0.2.2:22922', 'rdp:10.0.2.2:3389', 'rdp:127.0.0.1:3389']); ok('modifica del telefono scritta nel file condiviso e letta dal PC')
    const log = sh('logcat -d'); assert(!/FATAL EXCEPTION/.test(log)); ok('nessun arresto anomalo'); pc.lock(); d.kill(); process.exit(0)
  } catch (e) { console.error('FALLITO', e); try { shot('errore'); console.error(sh('logcat -d').split('\n').filter(l => / E AndroidRuntime|INFO:CONSOLE|it\.plancia/i.test(l)).slice(-15).join('\n')); console.error(fs.readFileSync(T + '/log', 'utf8').slice(-1500)) } catch { } d?.kill(); process.exit(1) }
})()
