// Scarica ciò che non sta nel repository, controllando le impronte. Uso: node scripts/strumenti.mjs [windows] [linux] [android] [jar] [firma]
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { chmodSync, existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
const JARS = [
  ['com/github/mwiede/jsch/2.28.9/jsch-2.28.9.jar', 'c474d2eaebc8b7d9ff019d9bec37ede5d8d9a102ceae5fcec39b79cee0402c98'], ['org/bouncycastle/bcprov-jdk18on/1.87/bcprov-jdk18on-1.87.jar', '12d2d3dd82a9ec15e92ec7c7943ee64f6097c6dc12c07e984f1693b77565b9aa'],
  ['org/bouncycastle/bctls-jdk18on/1.87/bctls-jdk18on-1.87.jar', '63319e1721859d4c97b11489457aae7823a4f88d70e49ac92058ebae04183ec7'], ['org/bouncycastle/bcutil-jdk18on/1.87/bcutil-jdk18on-1.87.jar', 'af46dd381553fdc466cd0c18f8bf2144c7dbcb7337eee3e16cab15e96613ddf0'],
]
const want = process.argv.slice(2), all = !want.length
async function get(url, algo, sum, file) {
  if (existsSync(file)) return
  let r; for (let i = 0; i < 4; i++) { r = await fetch(url).catch(e => ({ status: e.message })); if (r.ok) break; await new Promise(f => setTimeout(f, 3000 * (i + 1))) }
  if (!r.ok) throw new Error(`Scaricamento non riuscito (${r.status}): ${url}`)
  const b = Buffer.from(await r.arrayBuffer()); if (createHash(algo).update(b).digest('hex') !== sum) throw new Error('Impronta errata: ' + url)
  writeFileSync(file, b); console.log('ok', file)
}
if (all || want.includes('windows')) {
  const v = 'v24.24.0'; mkdirSync('build/node', { recursive: true })
  await get(`https://nodejs.org/dist/${v}/win-x64/node.exe`, 'sha256', '48d1892809ac34d21aed7b21b3fbf6d6a4273b34a6637215e02f2d8fcefcb38e', 'build/node/node.exe')
  mkdirSync('build/wireproxy', { recursive: true }); mkdirSync('build/strumenti', { recursive: true }); await get('https://github.com/windtf/wireproxy/releases/download/v1.1.3/wireproxy_windows_amd64.tar.gz', 'sha256', 'bce041ea9fe0f8a3351301dcbe29cdf6a523bb25cf9c62f17ebb5699a8051d0f', 'build/strumenti/wireproxy.tar.gz')
  execFileSync('tar', ['-xzf', 'build/strumenti/wireproxy.tar.gz', '-C', 'build/wireproxy', 'wireproxy.exe']); writeFileSync('build/wireproxy/LICENSE', await (await fetch('https://raw.githubusercontent.com/windtf/wireproxy/v1.1.3/LICENSE')).text())
  writeFileSync('build/node/LICENSE', await (await fetch(`https://raw.githubusercontent.com/nodejs/node/${v}/LICENSE`)).text())
}
if (all || want.includes('linux')) {
  const v = 'v24.24.0', L = 'build/linux'; mkdirSync(L + '/node', { recursive: true }); mkdirSync(L + '/wireproxy', { recursive: true }); mkdirSync('build/strumenti', { recursive: true })
  await get(`https://nodejs.org/dist/${v}/node-${v}-linux-x64.tar.xz`, 'sha256', 'e18f625c59096773a08eabc889e41a9b44a265478ca3ad36441b66f8216dde17', 'build/strumenti/node-linux.tar.xz')
  execFileSync('tar', ['-xJf', 'build/strumenti/node-linux.tar.xz', '-C', L + '/node', '--strip-components=2', `node-${v}-linux-x64/bin/node`]); execFileSync('tar', ['-xJf', 'build/strumenti/node-linux.tar.xz', '-C', L + '/node', '--strip-components=1', `node-${v}-linux-x64/LICENSE`])
  await get('https://github.com/windtf/wireproxy/releases/download/v1.1.3/wireproxy_linux_amd64.tar.gz', 'sha256', 'e88c1d090740373fc606c1bafd81d9a5eadc642cce5667616e20e9d7a444f51c', 'build/strumenti/wireproxy-linux.tar.gz')
  execFileSync('tar', ['-xzf', 'build/strumenti/wireproxy-linux.tar.gz', '-C', L + '/wireproxy', 'wireproxy']); writeFileSync(L + '/wireproxy/LICENSE', await (await fetch('https://raw.githubusercontent.com/windtf/wireproxy/v1.1.3/LICENSE')).text())
}
if (all || want.includes('firma')) { mkdirSync('build/strumenti', { recursive: true }); await get('https://github.com/ebourg/jsign/releases/download/7.4/jsign-7.4.jar', 'sha256', '2abf2ade9ea322acc2d60c24794eadc465ff9380938fca4c932d09e0b25f1c28', 'build/strumenti/jsign-7.4.jar') }
const T = 'android/strumenti'
if (all || want.includes('android') || want.includes('jar')) { mkdirSync(T + '/jdk', { recursive: true }); for (const [p, sum] of JARS) await get('https://repo.maven.apache.org/maven2/' + p, 'sha256', sum, `${T}/${p.split('/').pop()}`) }
if (all || want.includes('android')) {
  const G = 'https://dl.google.com/android/repository'
  await get(`${G}/platform-36_r02.zip`, 'sha1', '2c1a80dd4d9f7d0e6dd336ec603d9b5c55a6f576', T + '/platform.zip'); await get(`${G}/build-tools_r36_linux.zip`, 'sha1', 'b0b6376977657e8ad9b969bacf4093601da2c6fb', T + '/bt.zip')
  if (!existsSync(T + '/bt/aapt2')) execFileSync('sh', ['-c', `cd ${T} && unzip -qoj platform.zip '*/android.jar' && unzip -qo bt.zip && mv android-*/ bt`]); for (const f of ['aapt2', 'zipalign']) chmodSync(`${T}/bt/${f}`, 0o755)
  if (!existsSync(T + '/jdk/bin/java')) { await get('https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_linux_hotspot_21.0.13.1_2.tar.gz', 'sha256', 'bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e', T + '/jdk.tgz'); execFileSync('tar', ['xzf', T + '/jdk.tgz', '-C', T + '/jdk', '--strip-components=1']) }
  // Motore VPN: si compila dal nostro codice, con moduli fissati da go.sum.
  if (!existsSync(T + '/libopenvpn.so')) execFileSync('bash', ['android/vpn/openvpn.sh'], { stdio: 'inherit' })
  if (!existsSync(T + '/libvpn.so')) {
    await get('https://go.dev/dl/go1.27.5.linux-amd64.tar.gz', 'sha256', '174b28eaedab04ef98bf14ee72d24122d14f66fcde618c76028b61d9f88fff91', T + '/go.tgz'); if (!existsSync(T + '/go/bin/go')) execFileSync('tar', ['xzf', T + '/go.tgz', '-C', T])
    const D = resolve(T), go = (os, arch, out, pkg = '.') => execFileSync(D + '/go/bin/go', ['build', '-trimpath', '-ldflags', '-s -w -buildid=', '-o', `${D}/${out}`, pkg], { cwd: 'android/vpn', stdio: 'inherit', env: { ...process.env, GOPATH: D + '/gomod', GOCACHE: D + '/gocache', GOTOOLCHAIN: 'local', GOFLAGS: '-modcacherw', CGO_ENABLED: '0', GOOS: os, GOARCH: arch } })
    go('linux', 'amd64', 'vpn-linux'); go('linux', 'amd64', 'rete-prova', './prova'); go('android', 'arm64', 'libvpn.so')
  }
}
