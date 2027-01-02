/** Files dragged in from the PC. Their paths don't reach the engine: they are read in here and sent in pieces. */
import { tr } from '../shared/i18n'
import { call, jobOf, locked, type Outcome, patchTab } from './lib'
import { type Entry, join } from './rows'

/** Something dragged in, or found inside a dragged folder. `path` starts from the target folder. */
interface Found {
  e: FileSystemEntry
  path: string
}
const unreadable = () => {
  throw new Error(tr`File non leggibile`)
}
const fileOf = (e: FileSystemFileEntry) => new Promise<File>((ok, no) => e.file(ok, no))

/** Returns null if the user prefers to leave what is on the server as it is. */
export async function drop(tab: string, dir: string, entries: FileSystemEntry[]): Promise<Outcome | null> {
  const job = jobOf(tab)?.id,
    stopped = () => jobOf(tab)?.id !== job || !!jobOf(tab)?.stopping,
    skipped: Outcome['skipped'] = []
  let found: Found[] = []
  const walk = async (e: FileSystemEntry, path: string) => {
    found.push({ e, path })
    if (!e.isDirectory) return
    const r = (e as FileSystemDirectoryEntry).createReader()
    while (!stopped()) {
      const l = await new Promise<FileSystemEntry[]>((ok, no) => r.readEntries(ok, no)).catch(() => {
        skipped.push([join(dir, path), tr`File non leggibile`])
        return []
      })
      if (!l.length) return
      for (const x of l) await walk(x, `${path}/${x.name}`)
    }
  }
  for (const e of entries) await walk(e, e.name)

  // What is already there, inside the folders that will be merged too: the question names all of it.
  const dirs = new Set<string>(),
    files = new Set<string>(),
    look = async (at: string) => {
      for (const x of await call<Entry[]>('sftpList', tab, at ? join(dir, at) : dir).catch(() => []))
        (x.dir ? dirs : files).add(at ? `${at}/${x.name}` : x.name)
    }
  await look('')
  for (const { e, path } of found) if (e.isDirectory && dirs.has(path) && !stopped()) await look(path)
  const coming: { path: string; dir: boolean; size: number; time: number; files: number }[] = []
  for (const { e, path } of found) {
    // Folders in a folder become one with it: only the first one is asked about.
    if (e.isDirectory && path.includes('/')) continue
    if ((!files.has(path) && !dirs.has(path)) || coming.some(c => c.path === path)) continue
    const f = e.isDirectory ? undefined : await fileOf(e as FileSystemFileEntry).catch(() => undefined),
      inside = found.filter(x => !x.e.isDirectory && x.path.startsWith(path + '/')).length
    coming.push({
      path,
      dir: e.isDirectory,
      size: f?.size ?? 0,
      time: f ? Math.floor(f.lastModified / 1000) : 0,
      files: inside,
    })
  }
  if (stopped()) return null
  const wants = await call<{ called: Record<string, string>; left: string[] } | null>('sftpDropAsk', tab, dir, coming)
  if (!wants || stopped()) return null
  const below = (p: string, d: string) => p === d || p.startsWith(d + '/')
  /** Nothing of what stays here, and the others under the names they get. */
  found = found
    .filter(f => !wants.left.some(l => below(f.path, l)))
    .map(f => {
      const from = Object.keys(wants.called).find(c => below(f.path, c))
      return from ? { ...f, path: wants.called[from] + f.path.slice(from.length) } : f
    })
  const names = [...new Set(found.map(f => f.path.split('/')[0]))],
    left = wants.left.length

  const of = found.filter(f => !f.e.isDirectory).length,
    /** The folders with files in them. */ filled = new Set<string>(),
    /** What the question has named may be replaced, once: two files with the same name can arrive together. */
    agreed = new Set(files),
    /** The folders that can't go where they should, and with them what they contain. */ shut: string[] = []
  for (const { e, path } of found)
    if (!e.isDirectory)
      for (let i = path.indexOf('/'); i > 0; i = path.indexOf('/', i + 1)) filled.add(path.slice(0, i))
  const empty = ({ e, path }: Found) => e.isDirectory && !filled.has(path)
  let n = 0,
    done = 0
  // A folder appears on the server together with its first file: whatever stops the rest, it doesn't stay there empty.
  // Only those that are empty here too are made by themselves, at the end.
  for (const f of [...found.filter(f => !empty(f)), ...found.filter(empty)]) {
    const { e, path } = f,
      to = join(dir, path)
    if (stopped()) break
    if (!e.isDirectory) n++
    if (shut.some(p => path.startsWith(p))) continue
    try {
      if (e.isDirectory) {
        if (files.has(path) && !dirs.has(path)) throw new Error(tr`Esiste già un elemento con questo nome`)
        if (empty(f)) await call('sftpDropDir', tab, to)
      } else {
        if (dirs.has(path) && !files.has(path)) throw new Error(tr`Esiste già una cartella con questo nome`)
        patchTab(tab, { job: { ...jobOf(tab)!, n, of } })
        await send(tab, to, e as FileSystemFileEntry, agreed.delete(path), stopped)
        done++
      }
    } catch (x: any) {
      if (stopped()) break
      skipped.push([to, x.message])
      if (e.isDirectory) shut.push(path + '/')
      // A file that is refused doesn't stop the others. A connection that is gone does, but a locked Plancia, which
      // lists no folder, can't tell.
      if (!locked() && !(await call('sftpList', tab, dir).then(Array.isArray, () => false))) break
    }
  }
  // Stopping before anything has arrived leaves nothing to tell.
  if (stopped() && !done && !skipped.length) return null
  return { done, names, skipped, left, note: done < of ? tr`File caricati: ${done} di ${of}` : undefined }
}

/** `replace`: the user has agreed. A file that is there without having been in the question stays. */
async function send(tab: string, to: string, e: FileSystemFileEntry, replace: boolean, stopped: () => boolean) {
  const f = await fileOf(e).catch(unreadable),
    id = await call<string>('sftpDropStart', tab, to, f.size, replace, f.lastModified)
  try {
    for (let o = 0; o < f.size; o += 1 << 20) {
      if (stopped()) throw new Error(tr`Annullato`)
      const piece = await f
        .slice(o, o + (1 << 20))
        .arrayBuffer()
        .catch(unreadable)
      await window.plancia.piece!(id, new Uint8Array(piece))
    }
    await call('sftpDropEnd', tab, id)
  } catch (x) {
    // If a piece can't be read or doesn't leave, the temporary file on the server must be removed.
    await call('sftpDropCancel', tab, id).catch(() => {})
    throw x instanceof Error ? x : new Error(String(x))
  }
}
