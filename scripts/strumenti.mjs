// Downloads what isn't in the repository, checking the fingerprints. Usage: node scripts/strumenti.mjs [windows]
// [linux] [android] [prove] [jar] [firma]
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { chmodSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
const JARS = [
  ['com/github/mwiede/jsch/2.28.9/jsch-2.28.9.jar', 'c474d2eaebc8b7d9ff019d9bec37ede5d8d9a102ceae5fcec39b79cee0402c98'],
  [
    'org/bouncycastle/bcprov-jdk18on/1.87/bcprov-jdk18on-1.87.jar',
    '12d2d3dd82a9ec15e92ec7c7943ee64f6097c6dc12c07e984f1693b77565b9aa',
  ],
  [
    'org/bouncycastle/bctls-jdk18on/1.87/bctls-jdk18on-1.87.jar',
    '63319e1721859d4c97b11489457aae7823a4f88d70e49ac92058ebae04183ec7',
  ],
  [
    'org/bouncycastle/bcutil-jdk18on/1.87/bcutil-jdk18on-1.87.jar',
    'af46dd381553fdc466cd0c18f8bf2144c7dbcb7337eee3e16cab15e96613ddf0',
  ],
]
const want = process.argv.slice(2),
  all = !want.length
async function get(url, sum, file) {
  if (existsSync(file)) return
  // Maven limits whoever downloads a lot (429): in turn Google's copy is tried. The fingerprint is checked anyway.
  const other = url.replace(
    /^https:\/\/(repo1\.maven\.org|repo\.maven\.apache\.org)\//,
    'https://maven-central.storage-download.googleapis.com/',
  )
  let r
  for (let i = 0; i < 6; i++) {
    r = await fetch(i % 2 ? other : url).catch(e => ({ status: e.message }))
    if (r.ok) break
    await new Promise(f => setTimeout(f, 3000 * (i + 1)))
  }
  if (!r.ok) throw new Error(`Scaricamento non riuscito (${r.status}): ${url}`)
  const b = Buffer.from(await r.arrayBuffer())
  if (createHash('sha256').update(b).digest('hex') !== sum) throw new Error('Impronta errata: ' + url)
  writeFileSync(file, b)
  console.log('ok', file)
}
// Go: it is in android/strumenti, needed by the phone's VPN and by wireproxy.
const T = 'android/strumenti',
  D = resolve(T)
// Python opens the zip archives: `unzip` isn't on every system.
const unzip = f => execFileSync('python3', ['-I', '-m', 'zipfile', '-e', `${T}/${f}`, T]),
  inside = (f, done) =>
    execFileSync(
      'python3',
      [
        '-I',
        '-c',
        'import sys,zipfile\nz=zipfile.ZipFile(sys.argv[1])\nsys.stdout.buffer.write(z.read(next(n for n in z.namelist() if n.endswith(sys.argv[2]))))',
        f,
        done,
      ],
      { maxBuffer: 1 << 28 },
    )
async function go(cwd, os, arch, out, pkg, ld = '', tags = []) {
  const win = process.platform === 'win32'
  mkdirSync(T, { recursive: true })
  if (win)
    await get(
      'https://go.dev/dl/go1.27.5.windows-amd64.zip',
      'd32fac0b088b92c35df5c230fd5e8a71f3b68c5196c5c53dd349cbcb989e1847',
      T + '/go.tgz',
    )
  else
    await get(
      'https://go.dev/dl/go1.27.5.linux-amd64.tar.gz',
      '174b28eaedab04ef98bf14ee72d24122d14f66fcde618c76028b61d9f88fff91',
      T + '/go.tgz',
    )
  if (!existsSync(T + '/go/bin')) execFileSync('tar', ['-xf', 'go.tgz'], { cwd: T })
  execFileSync(
    `${D}/go/bin/go${win ? '.exe' : ''}`,
    ['build', '-tags', tags.join(','), '-trimpath', '-ldflags', '-s -w -buildid=' + ld, '-o', resolve(out), pkg],
    {
      cwd,
      stdio: 'inherit',
      env: {
        ...process.env,
        GOPATH: resolve(T, 'gomod'),
        GOCACHE: resolve(T, 'gocache'),
        GOTOOLCHAIN: 'local',
        GOFLAGS: '-modcacherw',
        CGO_ENABLED: '0',
        GOOS: os,
        GOARCH: arch,
      },
    },
  )
}
// wireproxy: the authors' original code, built here with up-to-date Go and libraries (wireproxy/go.mod, fingerprints in
// go.sum). The authors' ready-made programs lag behind with fixes.
async function wireproxy(os, dir) {
  const v = /windtf\/wireproxy (v\S+)/.exec(readFileSync('wireproxy/go.mod', 'utf8'))[1]
  mkdirSync(dir, { recursive: true })
  await go(
    'wireproxy',
    os,
    'amd64',
    `${dir}/wireproxy${os === 'windows' ? '.exe' : ''}`,
    'github.com/windtf/wireproxy/cmd/wireproxy',
    ` -X main.version=${v}`,
  )
  goLicenses('wireproxy', 'wireproxy', os, 'amd64', 'github.com/windtf/wireproxy/cmd/wireproxy', dir + '/LICENSE')
  console.log('ok', dir)
}
// Headscale engine: Tailscale's original library, without the parts that aren't needed here (logs, SSH, updates, shared
// folders…). Next to it, the licences of everything it contains.
const PATHS =
  'logtail netlog acme advertiseexitnode advertiseroutes appconnectors aws bird capture clientupdate cloud completion completion_scripts conn25 debug debugeventbus debugportmapper desktop_sessions doctor drive flashappliance identityfederation kube linkspeed linuxdnsfight networkmanager oauthkey outboundproxy portlist posture qrcodes relayserver remoteconfig resolved sdnotify serve serviceclientprefs ssh synology syslog systray taildrop tailnetlock tap tpm wakeonlan webbrowser webclient clientmetrics usermetrics c2n'
    .split(' ')
    .map(x => 'ts_omit_' + x)
async function headscale(os, arch, out, licenses) {
  mkdirSync(dirname(out), { recursive: true })
  await go('headscale', os, arch, out, '.', '', PATHS)
  goLicenses('Motore Headscale', 'headscale', os, arch, '.', licenses, PATHS)
  console.log('ok', out)
}
// The licences of all the modules that end up in the program. The same text appears only once, with the list of who
// uses it.
function goLicenses(name, cwd, os, arch, pkg, file, tags = []) {
  const l = execFileSync(
      `${D}/go/bin/go${process.platform === 'win32' ? '.exe' : ''}`,
      [
        'list',
        '-deps',
        '-tags',
        tags.join(','),
        '-f',
        '{{with .Module}}{{if not .Main}}{{.Path}} {{.Version}}\t{{.Dir}}{{end}}{{end}}',
        pkg,
      ],
      {
        cwd,
        encoding: 'utf8',
        maxBuffer: 1 << 26,
        env: {
          ...process.env,
          GOPATH: resolve(T, 'gomod'),
          GOCACHE: resolve(T, 'gocache'),
          GOTOOLCHAIN: 'local',
          GOFLAGS: '-modcacherw',
          CGO_ENABLED: '0',
          GOOS: os,
          GOARCH: arch,
        },
      },
    ),
    texts = new Map()
  for (const r of new Set(
    l
      .split('\n')
      .map(x => x.trim())
      .filter(Boolean),
  )) {
    const [n, d] = r.split('\t'),
      f = readdirSync(d, { withFileTypes: true })
        .filter(f => f.isFile() && /^(licen[sc]e|notice|copying|patents)/i.test(f.name))
        .map(f => f.name)
    if (!f.length) throw new Error('Senza licenza: ' + n)
    for (const x of f) {
      const t = readFileSync(`${d}/${x}`, 'utf8').trim()
      texts.set(t, [...(texts.get(t) ?? []), n])
    }
  }
  {
    const t = readFileSync(`${D}/go/LICENSE`, 'utf8').trim()
    texts.set(t, [...(texts.get(t) ?? []), 'Go'])
  }
  writeFileSync(
    file,
    [...texts]
      .map(([t, n]) => `${'='.repeat(70)}\n${name}: ${[...new Set(n)].sort().join(', ')}\n\n${t}`)
      .join('\n\n') + '\n',
  )
}
const ci = f => existsSync(f)
if ((all && ci('wireproxy')) || want.includes('windows')) {
  await wireproxy('windows', 'build/wireproxy')
  await headscale('windows', 'amd64', 'build/headscale/plancia-headscale.exe', 'build/headscale/LICENSE')
}
if ((all && ci('wireproxy')) || want.includes('linux')) {
  await wireproxy('linux', 'build/linux/wireproxy')
  await headscale('linux', 'amd64', 'build/linux/headscale/plancia-headscale', 'build/linux/headscale/LICENSE')
}
if ((all && ci('src-tauri')) || want.includes('firma')) {
  mkdirSync('build/strumenti', { recursive: true })
  await get(
    'https://github.com/ebourg/jsign/releases/download/7.4/jsign-7.4.jar',
    '2abf2ade9ea322acc2d60c24794eadc465ff9380938fca4c932d09e0b25f1c28',
    'build/strumenti/jsign-7.4.jar',
  )
}
const tel = all && ci('android')
if (tel || want.includes('android') || want.includes('jar')) {
  mkdirSync(T + '/jdk', { recursive: true })
  for (const [p, sum] of JARS) await get('https://repo.maven.apache.org/maven2/' + p, sum, `${T}/${p.split('/').pop()}`)
}
if (tel || want.includes('android')) {
  const G = 'https://dl.google.com/android/repository'
  await get(
    `${G}/platform-36_r02.zip`,
    '37607369a28c5b640b3a7998868d45898ebcb777565a0e85f9acf36f29631d2e',
    T + '/platform.zip',
  )
  await get(
    `${G}/build-tools_r36_linux.zip`,
    '5d9ac77fb6ff43d9da518a337b4fcf8f9097113df531d99ccefe80ef7ce8250b',
    T + '/bt.zip',
  )
  if (!existsSync(T + '/bt/aapt2')) {
    unzip('bt.zip')
    renameSync(`${T}/${readdirSync(T).find(f => /^android-\d+$/.test(f))}`, T + '/bt')
    writeFileSync(T + '/android.jar', inside(T + '/platform.zip', '/android.jar'))
  }
  for (const f of ['aapt2', 'zipalign']) chmodSync(`${T}/bt/${f}`, 0o755)
  if (!existsSync(T + '/jdk/bin/java')) {
    await get(
      'https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_linux_hotspot_21.0.13.1_2.tar.gz',
      'bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e',
      T + '/jdk.tgz',
    )
    execFileSync('tar', ['xzf', T + '/jdk.tgz', '-C', T + '/jdk', '--strip-components=1'])
  }
  if (!existsSync(T + '/kotlinc/build.txt')) {
    await get(
      'https://github.com/JetBrains/kotlin/releases/download/v2.5.0/kotlin-compiler-2.5.0.zip',
      'eed3e0c994d7588d27f74e80c5623a97118006d78ed2c5bb756af97903815a27',
      T + '/kotlinc.zip',
    )
    unzip('kotlinc.zip')
  }
  // VPN engine: built from our code, with modules pinned by go.sum.
  if (!existsSync(T + '/libopenvpn.so')) execFileSync('bash', ['android/vpn/openvpn.sh'], { stdio: 'inherit' })
  if (!['so', 'txt'].every(x => existsSync(`${T}/libheadscale.${x}`)))
    await headscale('android', 'arm64', T + '/libheadscale.so', T + '/libheadscale.txt')
  if (!existsSync(T + '/libvpn.so')) {
    const V = 'android/vpn'
    await go(V, 'linux', 'amd64', T + '/vpn-linux', '.')
    await go(V, 'linux', 'amd64', T + '/rete-prova', './test')
    await go(V, 'android', 'arm64', T + '/libvpn.so', '.')
  }
}
// Robolectric and its libraries, for android/tests/test.sh.
if (want.includes('prove')) {
  const R = T + '/robolectric',
    list = []
  for (const d of ['jar', 'lib']) mkdirSync(`${R}/${d}`, { recursive: true })
  for (const r of readFileSync('android/tests/libraries.txt', 'utf8').trim().split('\n')) {
    const [sum, url] = r.split(' '),
      n = url.split('/').pop(),
      system = n.startsWith('android-all-'),
      f = `${R}/${system ? 'jar' : 'lib'}/${n}`
    await get(url, sum, f)
    if (system) continue
    if (n.endsWith('.aar')) {
      const j = f.replace(/aar$/, 'jar')
      if (!existsSync(j)) writeFileSync(j, inside(f, 'classes.jar'))
      list.push(resolve(j))
    } else list.push(resolve(f))
  }
  writeFileSync(R + '/lista.txt', list.join('\n') + '\n')
}
