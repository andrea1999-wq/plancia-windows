// Installer per Windows, creato e firmato qui su Linux: la chiave di firma non lascia mai questo computer.
// Versione Electron 0.4.0. Uso: npm run vecchio:win   (con --senza-firma per una prova senza chiave)
import { Arch, build, Platform } from 'electron-builder'
import { controlla } from './controlla.mjs'
import { execFileSync } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
const require = createRequire(import.meta.url), JAR = 'build/strumenti/jsign-7.4.jar', JDK = 'android/strumenti/jdk/bin/', bin = n => existsSync(JDK + n) ? JDK + n : n, sign = !process.argv.includes('--senza-firma')
const F = 'firma', KS = `${F}/plancia-windows.p12`, PW = `${F}/password.txt`, CER = `${F}/Plancia.cer`, OWN = `${F}/jsign.txt`

// Certificato creato in casa, solo per firmare programmi (non può emettere altri certificati). Un certificato comprato
// si usa scrivendo in firma/jsign.txt le opzioni di jsign, una per riga: vedi README.
if (sign && !existsSync(OWN) && !existsSync(KS)) {
  mkdirSync(F, { recursive: true, mode: 0o700 }); writeFileSync(PW, randomBytes(24).toString('hex'), { mode: 0o600 })
  execFileSync(bin('keytool'), ['-genkeypair', '-keystore', KS, '-storetype', 'PKCS12', '-storepass:file', PW, '-alias', 'plancia', '-keyalg', 'RSA', '-keysize', '4096', '-sigalg', 'SHA384withRSA', '-validity', '1826', '-dname', 'CN=Plancia', '-ext', 'bc:c=ca:false', '-ext', 'ku:c=digitalSignature', '-ext', 'eku:c=codeSigning'], { stdio: 'inherit' }); chmodSync(KS, 0o600)
}
if (sign && existsSync(KS)) execFileSync(bin('keytool'), ['-exportcert', '-keystore', KS, '-storepass:file', PW, '-alias', 'plancia', '-file', CER], { stdio: 'ignore' })
const identity = () => existsSync(OWN) ? readFileSync(OWN, 'utf8').split('\n').map(l => l.trim()).filter(Boolean) : ['--keystore', KS, '--storetype', 'PKCS12', '--storepass', 'file:' + PW, '--alias', 'plancia']

/** Vero se il file ha già una firma di qualcun altro (Node.js, Microsoft): la loro vale più della nostra e non si tocca. */
function signed(file) { const b = readFileSync(file), pe = b.readUInt32LE(0x3c); if (b.toString('latin1', pe, pe + 2) !== 'PE') return false; const o = pe + 24, dir = o + (b.readUInt16LE(o) === 0x20b ? 112 : 96) + 4 * 8; return b.readUInt32LE(dir + 4) > 0 }
const done = []
async function jsign({ path: file }) {
  if (signed(file)) { done.push(['già firmato', file]); return }
  execFileSync(bin('java'), ['-jar', JAR, ...identity(), '--alg', 'SHA-256', '--tsaurl', 'http://timestamp.digicert.com', '--tsmode', 'RFC3161', '--tsretries', '5', '--tsretrywait', '5', '--name', 'Plancia', '--quiet', file], { stdio: 'inherit' })
  if (!signed(file)) throw new Error('Firma non riuscita: ' + file); done.push(['firmato', file])
}

// Per firmare anche il disinstallatore electron-builder avvia l'installer con Wine: qui lo si estrae direttamente.
if (process.platform !== 'win32') {
  const at = p => require(path.resolve('node_modules/app-builder-lib/out', p)), { WineVmManager } = at('vm/WineVm.js'), { UninstallerReader } = at('targets/nsis/nsisUtil.js')
  WineVmManager.prototype.exec = async installer => { await UninstallerReader.exec(installer, path.join(path.dirname(installer), `${path.basename(installer, 'exe')}__uninstaller.exe`)); return '' }
}
await build({ targets: Platform.WINDOWS.createTarget('nsis', Arch.x64), publish: 'never', config: sign ? { forceCodeSigning: true, win: { signtoolOptions: { sign: jsign, signingHashAlgorithms: ['sha256'] } } } : { win: { signExecutable: false } } })
if (sign) { if (existsSync(CER)) copyFileSync(CER, 'uscita/Plancia.cer'); console.log(done.map(([a, f]) => `  ${a}: ${path.relative('uscita', f)}`).join('\n')) }
controlla('uscita/win-unpacked')
