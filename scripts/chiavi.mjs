// Keys of whoever builds Plancia. Usage:
//   npm run chiavi          creates the missing ones, never touches those already there
//   npm run firma -- FILE.exe  signs a Windows installer
// They are all in firma/, which git ignores: they must be copied to a safe place.
import { execFileSync } from 'node:child_process'
import { createPrivateKey, createPublicKey, generateKeyPairSync, randomBytes } from 'node:crypto'
import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
const F = 'firma',
  KS = `${F}/plancia-windows.p12`,
  PW = `${F}/password.txt`,
  OWN = `${F}/jsign.txt`,
  UP = `${F}/aggiornamenti.pem`,
  SRV = 'src/shared/channel.json',
  bin = n => (existsSync('android/strumenti/jdk/bin/' + n) ? 'android/strumenti/jdk/bin/' + n : n),
  file = process.argv[2]
mkdirSync(F, { recursive: true, mode: 0o700 })
// GitHub only signs the installer: the key of the updates must not be there, and no fake one is made.
if (!process.env.GITHUB_ACTIONS) {
  if (!existsSync(UP)) {
    writeFileSync(UP, generateKeyPairSync('ed25519').privateKey.export({ format: 'pem', type: 'pkcs8' }), {
      mode: 0o600,
    })
    console.log('creata', UP, '(firma degli aggiornamenti)')
  }
  const pub = createPublicKey(createPrivateKey(readFileSync(UP)))
      .export({ format: 'der', type: 'spki' })
      .toString('base64'),
    c = JSON.parse(readFileSync(SRV, 'utf8'))
  if (!c.chiave) {
    c.chiave = pub
    writeFileSync(SRV, JSON.stringify(c, null, 2) + '\n')
    console.log('scritta la chiave pubblica in', SRV)
  } else if (c.chiave !== pub) throw new Error(`La chiave in ${SRV} non è quella di ${UP}`)
}
if (!existsSync(OWN)) {
  if (!existsSync(KS)) {
    writeFileSync(PW, randomBytes(24).toString('hex'), { mode: 0o600 })
    execFileSync(
      bin('keytool'),
      [
        '-genkeypair',
        '-keystore',
        KS,
        '-storetype',
        'PKCS12',
        '-storepass:file',
        PW,
        '-alias',
        'plancia',
        '-keyalg',
        'RSA',
        '-keysize',
        '4096',
        '-sigalg',
        'SHA384withRSA',
        '-validity',
        '1826',
        '-dname',
        'CN=Plancia',
        '-ext',
        'bc:c=ca:false',
        '-ext',
        'ku:c=digitalSignature',
        '-ext',
        'eku:c=codeSigning',
      ],
      { stdio: 'inherit' },
    )
    chmodSync(KS, 0o600)
    console.log('creata', KS, '(firma dei programmi Windows)')
  }
  execFileSync(
    bin('keytool'),
    ['-exportcert', '-keystore', KS, '-storepass:file', PW, '-alias', 'plancia', '-file', `${F}/Plancia.cer`],
    { stdio: 'ignore' },
  )
  mkdirSync('uscita', { recursive: true })
  copyFileSync(`${F}/Plancia.cer`, 'uscita/Plancia.cer')
}
if (file) {
  const who = existsSync(OWN)
    ? readFileSync(OWN, 'utf8')
        .split('\n')
        .map(l => l.trim())
        .filter(Boolean)
    : ['--keystore', KS, '--storetype', 'PKCS12', '--storepass', 'file:' + PW, '--alias', 'plancia']
  execFileSync(
    bin('java'),
    [
      '-jar',
      'build/strumenti/jsign-7.4.jar',
      ...who,
      '--alg',
      'SHA-256',
      '--tsaurl',
      'http://timestamp.digicert.com',
      '--tsmode',
      'RFC3161',
      '--tsretries',
      '5',
      '--tsretrywait',
      '5',
      '--name',
      'Plancia',
      '--quiet',
      file,
    ],
    { stdio: 'inherit' },
  )
  console.log('firmato', file)
}
