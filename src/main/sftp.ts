import * as fs from 'node:fs'
import * as path from 'node:path'
import type { SFTPWrapper } from 'ssh2'
import { tr } from '../shared/i18n'

export interface Entry { name: string; dir: boolean; link: boolean; size: number; mtime: number; mode: number }
type Progress = (name: string, done: number, total: number) => void
const p = <T>(f: (cb: (e: any, v?: any) => void) => void) => new Promise<T>((ok, no) => f((e, v) => e ? no(say(e)) : ok(v)))
const say = (e: any) => new Error(e.code === 3 ? tr`Permesso negato` : e.code === 2 ? tr`File o cartella non trovati` : e.message)
const join = path.posix.join
const isDir = (m: number) => (m & 0o170000) === 0o040000, isLink = (m: number) => (m & 0o170000) === 0o120000

export const real = (s: SFTPWrapper, d: string) => p<string>(cb => s.realpath(d, cb))
export async function list(s: SFTPWrapper, dir: string): Promise<Entry[]> {
  const rows = await p<any[]>(cb => s.readdir(dir, cb))
  return (await Promise.all(rows.map(async r => {
    let a = r.attrs; const link = isLink(a.mode)
    if (link) try { a = await p<any>(cb => s.stat(join(dir, r.filename), cb)) } catch { /* collegamento interrotto */ }
    return { name: r.filename, dir: isDir(a.mode), link, size: a.size, mtime: a.mtime, mode: a.mode & 0o7777 }
  }))).sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name, 'it', { numeric: true }))
}
const exists = (s: SFTPWrapper, f: string) => new Promise<boolean>(ok => s.lstat(f, e => ok(!e)))

export async function readText(s: SFTPWrapper, file: string): Promise<{ text: string; mtime: number }> {
  const st = await p<any>(cb => s.stat(file, cb))
  if (st.size > 2 << 20) throw new Error(tr`File troppo grande per l'editor (massimo 2 MB): scaricalo`)
  const b = await p<Buffer>(cb => s.readFile(file, cb))
  const text = b.toString('utf8')
  if (b.includes(0) || !Buffer.from(text, 'utf8').equals(b)) throw new Error(tr`Non è un file di testo UTF-8: scaricalo`)
  return { text, mtime: st.mtime }
}
/** Salva mantenendo permessi e proprietario (riscrive lo stesso file) e lascia una copia .bak del contenuto di prima. */
export async function writeText(s: SFTPWrapper, file: string, text: string, mtime: number, backup: boolean): Promise<{ mtime: number; backup?: string }> {
  const st = await p<any>(cb => s.stat(file, cb))
  if (st.mtime !== mtime) throw new Error(tr`Il file è cambiato sul server mentre lo modificavi: riaprilo per non perdere le altre modifiche`)
  let bak: string | undefined
  if (backup) {
    const old = await p<Buffer>(cb => s.readFile(file, cb))
    const d = new Date(), stamp = new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().replace(/[-:]/g, '').replace('T', '-').slice(0, 15)
    bak = `${file}.bak-${stamp}`
    await p(cb => s.writeFile(bak!, old, { mode: st.mode & 0o777, flag: 'wx' } as any, cb as any))
    if ((await p<any>(cb => s.stat(bak!, cb))).size !== old.length) throw new Error(tr`Copia di backup incompleta: file non modificato`)
  }
  await p(cb => s.writeFile(file, Buffer.from(text, 'utf8'), { flag: 'w' } as any, cb as any))
  return { mtime: (await p<any>(cb => s.stat(file, cb))).mtime, backup: bak }
}
export const mkdir = (s: SFTPWrapper, d: string) => p(cb => s.mkdir(d, cb as any))
export async function rename(s: SFTPWrapper, a: string, b: string) { if (await exists(s, b)) throw new Error(tr`Esiste già un elemento con questo nome`); await p(cb => s.rename(a, b, cb as any)) }
/** Solo file o cartelle vuote: niente cancellazioni ricorsive con un clic. */
export const remove = (s: SFTPWrapper, f: string, dir: boolean) => p(cb => dir ? s.rmdir(f, e => cb(e && e.message === 'Failure' ? new Error(tr`La cartella non è vuota`) : e)) : s.unlink(f, cb as any))

export async function upload(s: SFTPWrapper, locals: string[], dir: string, overwrite: (names: string[]) => Promise<boolean>, progress: Progress): Promise<number> {
  const clash: string[] = []
  for (const l of locals) if (await exists(s, join(dir, path.basename(l)))) clash.push(path.basename(l))
  if (clash.length && !await overwrite(clash)) return 0
  let n = 0
  const one = async (l: string, r: string): Promise<void> => {
    const st = fs.statSync(l)
    if (st.isDirectory()) { if (!await exists(s, r)) await mkdir(s, r); for (const f of fs.readdirSync(l)) await one(path.join(l, f), join(r, f)); return }
    await p(cb => s.fastPut(l, r, { step: (t: number) => progress(path.basename(l), t, st.size) }, cb as any)); n++
  }
  for (const l of locals) await one(l, join(dir, path.basename(l)))
  return n
}
/** I nomi arrivano dal server: si puliscono, così non possono uscire dalla cartella scelta né essere non validi su Windows. */
export const safeName = (n: string) => { const c = n.replace(/[<>:"/\\|?*\u0000-\u001f]/g, '_').replace(/[. ]+$/, '_'); return !c || c === '.' || c === '..' || /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(c) ? '_' + c : c }
export async function download(s: SFTPWrapper, remote: string, local: string, progress: Progress): Promise<number> {
  const st = await p<any>(cb => s.stat(remote, cb))
  if (!isDir(st.mode)) {
    const part = local + '.parziale'
    await p(cb => s.fastGet(remote, part, { step: (t: number) => progress(path.basename(local), t, st.size) }, cb as any)); fs.renameSync(part, local); return 1
  }
  fs.mkdirSync(local, { recursive: true }); let n = 0
  for (const e of await list(s, remote)) if (!(e.link && e.dir)) n += await download(s, join(remote, e.name), path.join(local, safeName(e.name)), progress)
  return n
}
