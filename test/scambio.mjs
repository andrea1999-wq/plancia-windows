// Lo stesso archivio deve aprirsi con la versione Electron e con quella in Rust, nei due versi.
import { build } from 'esbuild'
import { execFileSync } from 'node:child_process'
import { scrypt } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import assert from 'node:assert/strict'
import os from 'node:os'
import path from 'node:path'
const { outputFiles: [f] } = await build({ entryPoints: ['src/shared/vault.ts'], bundle: true, format: 'esm', write: false }), V = await import('data:text/javascript;base64,' + Buffer.from(f.contents).toString('base64'))
const kdf = (pw, salt, { N, r, p }) => new Promise((ok, no) => scrypt(pw, salt, 32, { N, r, p, maxmem: 256 * N * r }, (e, k) => e ? no(e) : ok(new Uint8Array(k)))), d = mkdtempSync(path.join(os.tmpdir(), 'scambio-'))
try {
  const items = [{ id: 'a', type: 'session', updatedAt: Date.now(), name: 'Città 日本 "x"', folder: '', port: 22, campoNuovo: [1, { b: null }] }], u = await V.derive('Pässword è ﬁnta', V.newKdf(), kdf); writeFileSync(path.join(d, 'da-electron.plancia'), await V.seal({ items }, u))
  execFileSync('cargo', ['test', '--manifest-path', 'src-tauri/Cargo.toml', 'scambio'], { stdio: 'inherit', env: { ...process.env, PLANCIA_SCAMBIO: d } })
  const e = V.parseEnvelope(readFileSync(path.join(d, 'da-rust.plancia'), 'utf8')), back = await V.unseal(e, await V.derive('Pässword è finta', e.kdf, kdf)); assert.equal(JSON.stringify(back.items), JSON.stringify(items)); console.log('ok  archivio identico nei due versi')
} finally { rmSync(d, { recursive: true, force: true }) }
