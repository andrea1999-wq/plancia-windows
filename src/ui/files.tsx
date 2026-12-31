import { useEffect, useRef, useState } from 'preact/hooks'
import { attempt, call, on, pathOf, set, size, toast } from './lib'
import { Icon } from './icons'
import { getLang, tr } from '../shared/i18n'

interface Entry {
  name: string
  dir: boolean
  link: boolean
  size: number
  mtime: number
  mode: number
}
const join = (d: string, n: string) => (d === '/' ? '' : d) + '/' + n
const perms = (m: number) =>
  [6, 3, 0].map(s => ((m >> s) & 4 ? 'r' : '-') + ((m >> s) & 2 ? 'w' : '-') + ((m >> s) & 1 ? 'x' : '-')).join('')

const when = (s: number) => new Date(s * 1000).toLocaleString(getLang(), { dateStyle: 'short', timeStyle: 'short' })

/** Without the files' paths (Rust) they are read in here and sent in pieces, folders included. */
async function drop(tabId: string, dir: string, entries: FileSystemEntry[]): Promise<number> {
  if (
    !(await call(
      'sftpDropAsk',
      tabId,
      dir,
      entries.map(e => e.name),
    ))
  )
    return 0
  let n = 0
  const send = window.plancia.piece!
  const one = async (e: FileSystemEntry, to: string): Promise<void> => {
    if (e.isDirectory) {
      await call('sftpDropDir', tabId, to)
      const r = (e as FileSystemDirectoryEntry).createReader()
      for (;;) {
        const l = await new Promise<FileSystemEntry[]>((ok, no) => r.readEntries(ok, no))
        if (!l.length) return
        for (const x of l) await one(x, join(to, x.name))
      }
    }
    const f = await new Promise<File>((ok, no) => (e as FileSystemFileEntry).file(ok, no)),
      id = await call<string>('sftpDropStart', tabId, to, f.size)
    // If a piece can't be read or doesn't leave, the temporary file on the server must be removed.
    try {
      for (let o = 0; o < f.size; o += 1 << 20)
        await send(id, new Uint8Array(await f.slice(o, o + (1 << 20)).arrayBuffer()))
      await call('sftpDropEnd', tabId, id)
    } catch (e) {
      void call('sftpDropCancel', tabId, id).catch(() => {})
      throw e instanceof Error ? e : new Error(String(e))
    }
    n++
  }
  for (const e of entries) await one(e, join(dir, e.name))
  return n
}

export function Files({ tabId, whole }: { tabId: string; whole?: boolean }) {
  const [dir, setDir] = useState(''),
    [rows, setRows] = useState<Entry[] | null>(null),
    [err, setErr] = useState(''),
    [sel, setSel] = useState(''),
    [over, setOver] = useState(false)
  const [move, setMove] = useState<{ name: string; done: number; total: number } | null>(null),
    [name, setName] = useState<{ from?: string; value: string } | null>(null),
    [hidden, setHidden] = useState(false),
    req = useRef(0)
  const go = async (d: string) => {
    const n = ++req.current
    try {
      const p = d || (await call<string>('sftpHome', tabId)),
        r = await call<Entry[]>('sftpList', tabId, p)
      if (n === req.current) {
        setDir(p)
        setRows(r)
        setErr('')
        setSel('')
      }
    } catch (e: any) {
      if (n !== req.current) return
      if (rows) toast(`${d}: ${e.message}`, true)
      else setErr(e.message)
    }
  }
  useEffect(() => {
    void go('')
    return on('transfer', m => {
      if (m.id === tabId) setMove(m.done >= m.total ? null : m)
    })
  }, [])
  const upload = (files?: string[]) => loaded(() => call<number>('sftpUpload', tabId, dir, files)),
    loaded = (f: () => Promise<number>) =>
      attempt(async () => {
        const n = await f()
        setMove(null)
        if (n) {
          toast(n === 1 ? tr`File caricato` : tr`${n} file caricati`)
          await go(dir)
        }
      }).finally(() => setMove(null))
  const download = (n: string) =>
    attempt(async () => {
      if (await call('sftpDownload', tabId, join(dir, n))) toast(tr`Scaricato`)
    }).finally(() => setMove(null))
  const openFile = (e: Entry) =>
    attempt(async () => {
      const path = join(dir, e.name)
      if (e.size > 2 << 20) return download(e.name)
      const r = await call('sftpRead', tabId, path)
      set({ modal: { type: 'file', tabId, path, ...r } })
    })
  const saveName = () =>
    attempt(async () => {
      const v = name!.value.trim()
      if (!v || v.includes('/')) throw new Error(tr`Nome non valido`)
      if (name!.from === undefined) await call('sftpMkdir', tabId, join(dir, v))
      else if (v !== name!.from) await call('sftpRename', tabId, join(dir, name!.from), join(dir, v))
      setName(null)
      await go(dir)
    })
  const parts = dir.split('/').filter(Boolean),
    cur = rows?.find(r => r.name === sel),
    shown = rows?.filter(r => hidden || !r.name.startsWith('.'))
  const field = name && (
    <input
      class="rename"
      autoFocus
      value={name.value}
      onInput={e => setName({ ...name, value: e.currentTarget.value })}
      onKeyDown={e => {
        if (e.key === 'Enter') void saveName()
        if (e.key === 'Escape') setName(null)
      }}
    />
  )
  return (
    <div
      class={'files' + (whole ? ' whole' : '') + (over ? ' dropping' : '')}
      onDragOver={e => {
        e.preventDefault()
        setOver(true)
      }}
      onDragLeave={e => {
        if (!e.currentTarget.contains(e.relatedTarget as Node)) setOver(false)
      }}
      onDrop={e => {
        e.preventDefault()
        setOver(false)
        if (window.plancia.piece) {
          const l = [...e.dataTransfer!.items].map(i => i.webkitGetAsEntry()).filter(x => !!x)
          if (l.length) void loaded(() => drop(tabId, dir, l))
        } else {
          const f = [...e.dataTransfer!.files].map(pathOf).filter(Boolean)
          if (f.length) void upload(f)
        }
      }}
    >
      <div class="files-bar">
        <div class="crumbs">
          <button onClick={() => go('/')}>/</button>
          {parts.map((p, i) => (
            <button key={i} onClick={() => go('/' + parts.slice(0, i + 1).join('/'))}>
              {p}
            </button>
          ))}
        </div>
        <button class="ib" title={tr`Ricarica`} onClick={() => go(dir)}>
          <Icon n="refresh" s={14} />
        </button>
      </div>
      <div class="files-tools">
        <button class="chip" onClick={() => upload()}>
          <Icon n="up" s={13} />
          {tr`Carica`}
        </button>
        <button class="chip" disabled={!cur} onClick={() => download(sel)}>
          <Icon n="down" s={13} />
          {tr`Scarica`}
        </button>
        <span class="grow" />
        <button class="ib" title={tr`Nuova cartella`} onClick={() => setName({ value: '' })}>
          <Icon n="plus" s={14} />
        </button>
        <button class="ib" title={tr`Rinomina`} disabled={!cur} onClick={() => setName({ from: sel, value: sel })}>
          <Icon n="edit" s={14} />
        </button>
        <button
          class="ib"
          title={tr`Elimina`}
          disabled={!cur}
          onClick={() =>
            attempt(async () => {
              if (await call('sftpRemove', tabId, join(dir, sel), cur!.dir && !cur!.link)) await go(dir)
            })
          }
        >
          <Icon n="trash" s={14} />
        </button>
      </div>
      <div class="files-list" onClick={() => setSel('')}>
        {err && <p class="empty">{err}</p>}
        {!rows && !err && <p class="empty">{tr`Carico i file…`}</p>}
        {dir && dir !== '/' && (
          <button class="row" onDblClick={() => go('/' + parts.slice(0, -1).join('/'))}>
            <Icon n="folder" s={15} />
            <span>..</span>
          </button>
        )}
        {name && name.from === undefined && (
          <div class="row">
            <Icon n="folder" s={15} />
            {field}
          </div>
        )}
        {shown?.map(e =>
          name?.from === e.name ? (
            <div class="row" key={e.name}>
              <Icon n={e.dir ? 'folder' : 'file'} s={15} />
              {field}
            </div>
          ) : (
            <button
              key={e.name}
              class={'row' + (sel === e.name ? ' sel' : '') + (e.dir ? ' dir' : '')}
              title={[e.name, [e.mode ? perms(e.mode) : '', e.mtime ? when(e.mtime) : ''].filter(Boolean).join(' · ')]
                .filter(Boolean)
                .join('\n')}
              onClick={x => {
                x.stopPropagation()
                setSel(e.name)
              }}
              onDblClick={() => (e.dir ? go(join(dir, e.name)) : openFile(e))}
            >
              <Icon n={e.dir ? 'folder' : 'file'} s={15} />
              <span>{e.name}</span>
              {whole && <small class="when">{e.mtime ? when(e.mtime) : ''}</small>}
              <small class="size">{e.dir ? '' : size(e.size)}</small>
            </button>
          ),
        )}
        {rows && !shown?.length && <p class="empty">{tr`Cartella vuota`}</p>}
      </div>
      <div class="files-foot">
        {move ? (
          <>
            <div class="prog">
              <i style={{ width: `${move.total ? (move.done / move.total) * 100 : 0}%` }} />
            </div>
            <span>{move.name}</span>
          </>
        ) : (
          <button class="link" onClick={() => setHidden(!hidden)}>
            {hidden ? tr`Nascondi i file nascosti` : tr`Mostra i file nascosti`}
          </button>
        )}
      </div>
      {over && (
        <div class="drop">
          {tr`Rilascia per caricare in`} {dir}
        </div>
      )}
    </div>
  )
}
