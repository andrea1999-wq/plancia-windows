import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import { renamed, shown as visibly } from '../shared/names'
import * as S from '../shared/select'
import { useBand } from './band'
import { drop } from './drops'
import { type Aim, type Dragged, dragging, items, useDrag } from './filedrag'
import { type Actions, menuFor, useKeys } from './filekeys'
import { useFresh } from './fresh'
import { Icon } from './icons'
import {
  attempt,
  call,
  covered,
  hush,
  type Job,
  jobOf,
  locked,
  on,
  type Outcome,
  patchTab,
  pathOf,
  report,
  set,
  size,
  type TabUi,
  toast,
  ui,
} from './lib'
import { nameIn, said, say, tell } from './news'
import { type Entry, idOf, join, NameRow, Row, rowId } from './rows'

/** Which rows are marked once the folder has been read again. */
type Pick = (m: S.Marks, before: string[], after: string[]) => S.Marks

const NOWHERE = { back: [] as string[], ahead: [] as string[] }
const PLAIN: S.Mods = { ctrl: false, shift: false }
const visible = (rows: Entry[], hidden: boolean) => rows.filter(r => hidden || !r.name.startsWith('.'))
/** Folders first, then as the language sorts: "Übungen" comes near "U", and "file2" before "file10". */
const sorted = (rows: Entry[]) => {
  const { compare } = new Intl.Collator(getLang(), { numeric: true })
  return rows.sort((a, b) => Number(b.dir) - Number(a.dir) || compare(a.name, b.name))
}
/** The row that leads to the folder above. The keys can go there, but it is never marked. */
const UP = '..'
/** What the keys go through in the folder `dir`. */
const walk = (dir: string, rows: Entry[]) => [...(dir && dir !== '/' ? [UP] : []), ...rows.map(idOf)]
const parent = (dir: string) => dir.slice(0, dir.lastIndexOf('/')) || '/'
const rowOf = (e: Event) => (e.target as HTMLElement).closest<HTMLElement>('[data-id]')?.dataset.id
const inField = (e: Event) => (e.target as HTMLElement).matches('input')

/**
 * A list read again, with the same objects for what hasn't changed: only the other rows are drawn again, and if there are
 * none the list itself is the one from before.
 */
const kept = (was: Entry[], now: Entry[]) => {
  const old = new Map(was.map(e => [idOf(e), e])),
    l = now.map(e => {
      const o = old.get(idOf(e))
      return o && (Object.keys(e) as (keyof Entry)[]).every(k => e[k] === o[k]) ? o : e
    })
  return l.length === was.length && l.every((e, i) => e === was[i]) ? was : l
}

/** The names an operation left in the folder. With S3 a file and a folder can share one: then it isn't known which. */
const arrived =
  (names: string[]): Pick =>
  (m, before, after) => {
    const there = new Set(after),
      ids = names.map(n => [n, n + '/'].filter(id => there.has(id))).filter(x => x.length === 1)
    return ids.length ? S.choose(after, new Set(ids.flat())) : S.relisted(m, before, after)
  }
/** What an operation leaves to do on the screen: in which folder something has arrived, and the good news. */
interface Done {
  at: string
  pick: Pick
  /** `long`: after such a time hardly anybody is still watching. */ news?: (long: boolean) => void
}

/** How a folder comes on the screen. */
interface Way {
  /** What goes wrong isn't said. */ quiet?: boolean
  /** Nobody has asked for it: it must not even be noticed. */ unasked?: boolean
  /** Back or forward along the folders already seen. */ step?: -1 | 1
}
/** `visible`: it is on the screen. `active`: this tab is the one in front in the pane being used. */
export function Files({
  t,
  whole = false,
  visible: seen,
  active = false,
}: {
  t: TabUi
  whole?: boolean
  visible: boolean
  active?: boolean
}) {
  const [dir, setDir] = useState(''),
    [rows, setRows] = useState<Entry[] | null>(null),
    [err, setErr] = useState(''),
    [hidden, setHidden] = useState(false),
    [marks, setRaw] = useState(S.NOTHING),
    /** The folder asked for isn't there yet: 1 = it takes a moment, 2 = the server doesn't answer. */
    [late, setLate] = useState<0 | 1 | 2>(0),
    [name, setName] = useState<{ dir: string; from?: Entry } | null>(null),
    [held, setHeld] = useState<{ tab: string; paths: string[]; cut: boolean } | null>(null)
  const panel = useRef<HTMLDivElement>(null),
    list = useRef<HTMLDivElement>(null),
    trail = useRef<HTMLDivElement>(null),
    req = useRef(0),
    /** The folder asked for last: it may still be on its way. */ wanted = useRef(''),
    /** The new marks don't come from the mouse: the list has to follow them. */ follow = useRef(false),
    /** The list read last was another one than before. */ other = useRef(false)
  const shown = useMemo(() => visible(rows ?? [], hidden), [rows, hidden]),
    ids = useMemo(() => walk(dir, shown), [dir, shown]),
    chosen = useMemo(() => shown.filter(e => marks.marked.has(idOf(e))), [shown, marks]),
    cut = useMemo(() => new Set(held?.cut && held.tab === t.id ? held.paths : []), [held]),
    now = useRef({ dir, rows, ids, hidden, marks, trail: t.trail ?? NOWHERE })
  now.current = { dir, rows, ids, hidden, marks, trail: t.trail ?? NOWHERE }
  const parts = dir.split('/').filter(Boolean),
    above = dir && dir !== '/' ? parent(dir) : undefined,
    job = t.job,
    { back, ahead } = now.current.trail

  /** The keyboard goes to the list, but never away from someone who is typing somewhere else. */
  const focusList = (fromName = false) => {
    const a = document.activeElement
    if (covered() || (a?.matches('input') && !fromName)) return
    if (panel.current?.contains(a) || (whole && a === document.body)) list.current?.focus({ preventScroll: true })
  }
  const setMarks = (m: S.Marks) =>
    setRaw(m.marked.has(UP) ? { ...m, marked: new Set([...m.marked].filter(id => id !== UP)) } : m)
  const mark = (m: S.Marks) => {
    follow.current = true
    setMarks(m)
  }
  /** True = the folder is on the screen. */
  const go = async (d: string, pick: Pick = S.relisted, { quiet, unasked, step }: Way = {}): Promise<boolean> => {
    const n = ++req.current
    wanted.current = d
    // Nearly always it is there at once, and then nothing flickers.
    const waiting = unasked
      ? []
      : [
          setTimeout(() => n === req.current && setLate(1), 250),
          setTimeout(() => n === req.current && setLate(2), 5000),
        ]
    try {
      const p = d || (await call<string>('sftpHome', t.id)),
        r = sorted(await call<Entry[]>('sftpList', t.id, p))
      if (n !== req.current) return false
      const was = now.current,
        after = walk(p, visible(r, was.hidden)),
        // Going up, the folder just left is the marked one.
        top = join(p, ''),
        left = was.dir.startsWith(top) ? was.dir.slice(top.length).split('/')[0] + '/' : '',
        next = p === was.dir ? pick(was.marks, was.ids, after) : S.choose(after, new Set([left]))
      wanted.current = p
      const l = p === was.dir && was.rows ? kept(was.rows, r) : r
      other.current = l !== was.rows
      if (unasked && l === was.rows) return true
      if (p !== was.dir) {
        const from = was.dir ? [was.dir] : [],
          { back, ahead } = was.trail
        patchTab(t.id, {
          dir: p,
          trail: !step
            ? { back: [...back, ...from].slice(-50), ahead: [] }
            : step < 0
              ? { back: back.slice(0, -1), ahead: [...ahead, ...from] }
              : { back: [...back, ...from], ahead: ahead.slice(0, -1) },
        })
      }
      setDir(p)
      setRows(l)
      setErr('')
      setMarks(next)
      // If nothing has changed for the cursor, the list stays where the mouse wheel has taken it.
      follow.current ||= p !== was.dir || (!unasked && next.cursor !== was.marks.cursor)
      setName(f => (f && f.dir === p && (!f.from || r.some(e => idOf(e) === idOf(f.from!))) ? f : null))
      // A menu that is still open would speak of rows that are no longer there: it closes when it loses the keyboard.
      if (ui.menu?.back === list.current) list.current?.focus({ preventScroll: true })
      if (!unasked) focusList()
      return true
    } catch (e: any) {
      if (n !== req.current) return false
      const here = now.current.dir
      wanted.current = here
      const gone = e.message === tr`File o cartella non trovati`
      // Nobody gets there any more: the next step goes past it.
      if (step && gone) {
        const { back, ahead } = now.current.trail
        patchTab(t.id, { trail: step < 0 ? { back: back.slice(0, -1), ahead } : { back, ahead: ahead.slice(0, -1) } })
      }
      // The folder where one was the last time may have gone meanwhile.
      if (!here && d) return go('')
      if (!here) setErr(e.message)
      else if (d === here && d !== '/' && gone) {
        // Its rows would look as if they were still there: up to the nearest folder that is.
        say(t.id, tr`La cartella ${visibly(d)} non c'è più`, true)
        for (
          let up = parent(d);
          !(await go(up, S.relisted, { quiet: true })) && up !== '/' && wanted.current === d;
          up = parent(up)
        );
      } else if (!quiet && !unasked) say(t.id, `${visibly(d)}: ${e.message}`, true)
      return false
    } finally {
      waiting.forEach(clearTimeout)
      if (n === req.current) setLate(0)
    }
  }
  /** Whoever doesn't want to wait for a server that doesn't answer stays in the folder on the screen. */
  const letGo = () => {
    req.current++
    wanted.current = now.current.dir
    setLate(0)
    if (!now.current.dir) setErr(tr`Il server non risponde`)
    focusList()
  }

  const free = () => {
    if (!now.current.dir) return false
    // The folder on the screen is the one just left: whatever began now would happen in there.
    if (wanted.current !== now.current.dir) {
      say(t.id, tr`La cartella non è ancora arrivata`, true)
      return false
    }
    if (!jobOf(t.id)) return true
    say(t.id, tr`Qui è già in corso un'operazione: aspetta che finisca o interrompila`, true)
    return false
  }
  /**
   * One operation at a time in every tab. Whatever comes of it, the folder on the screen is read again: part of the work
   * may have been done. If something has arrived in a folder that is no longer on the screen, the screen stays as it is.
   */
  const work = async (f: () => Promise<Done | void>, from?: string) => {
    if (!free()) return
    const id = crypto.randomUUID(),
      began = Date.now()
    focusList()
    hush(t.id)
    if (from) hush(from)
    patchTab(t.id, { job: { id, name: '', done: 0, total: 0, from } })
    const long = () => Date.now() - began > 60_000
    // What went wrong must not pass unseen.
    const r = await attempt(f, (text, bad) => say(t.id, text, bad, locked() || long()))
    const job = jobOf(t.id)
    if (job?.id === id) patchTab(t.id, { job: undefined })
    // Stopped before anything had happened: whoever has pressed the button sees that it has worked.
    if (!r && job?.id === id && job.stopping) say(t.id, tr`Annullato`, true)
    const past = long(),
      again = go(wanted.current, r?.at === wanted.current ? r.pick : undefined, { quiet: true })
    // The good news comes together with the files it speaks of, unless the line makes it wait too long.
    await Promise.race([again, new Promise(ok => setTimeout(ok, 1500))])
    r?.news?.(past)
  }
  /** The operations on several files, which all answer in the same way. */
  const many = (
    at: string,
    f: () => Promise<Outcome | null>,
    text: (o: Outcome) => string,
    { pick, from }: { pick?: Pick; from?: string } = {},
  ) =>
    work(async () => {
      const o = await f()
      if (!o) return
      return { at, pick: pick ?? arrived(o.names), news: long => tell(t.id, text(o), o, long) }
    }, from)

  const upload = (to = dir, files?: string[]) =>
    work(async () => {
      const n = await call<number>('sftpUpload', t.id, to, files)
      if (n)
        return { at: to, pick: S.relisted, news: () => say(t.id, said(n, tr`File caricato`, tr`${n} file caricati`)) }
    })
  const send = (from: Dragged, { to, what }: Aim) =>
    many(
      to,
      () => call('sftpSend', t.id, to, from.tab, from.items, what === 'move'),
      ({ names, copied }) =>
        what === 'move' && !copied
          ? said(names.length, tr`«${nameIn(names)}» spostato`, tr`${names.length} elementi spostati`)
          : said(names.length, tr`«${nameIn(names)}» copiato`, tr`${names.length} elementi copiati`),
      { from: from.tab },
    )
  const receive = (to: string, data: DataTransfer) => {
    if (!window.plancia.piece) {
      const f = [...data.files].map(pathOf).filter(Boolean)
      if (f.length) void upload(to, f)
      return
    }
    const l = [...data.items].map(i => i.webkitGetAsEntry()).filter(x => !!x)
    // WebKit on Linux announces files dragged in from other programs, but then it doesn't hand them over.
    if (!l.length)
      say(t.id, tr`Trascinati così i file non arrivano: usa "Carica", oppure copiali e incollali qui`, true)
    else
      void work(async () => {
        const o = await drop(t.id, to, l)
        if (!o) return
        const text = said(o.done, tr`File caricato`, tr`${o.done} file caricati`)
        return { at: to, pick: arrived(o.names), news: long => tell(t.id, text, o, long) }
      })
  }
  const saveName = (text: string, leaving = false) => {
    const { dir: at, from } = name!,
      v = from ? renamed(from.name, text) : text.trim()
    if (v === null || leaving) setName(null)
    if (v === null) return
    if (!v.trim() || v.includes('/')) return say(t.id, tr`Il nome non può essere vuoto né contenere /`, true)
    if (new TextEncoder().encode(v).length > 255) return say(t.id, tr`Il nome è troppo lungo`, true)
    void work(async () => {
      if (from) await call('sftpRename', t.id, join(at, from.name), join(at, v))
      else await call('sftpMkdir', t.id, join(at, v))
      setName(null)
      const is = v + (from && !from.dir ? '' : '/')
      return {
        at,
        pick: (m, before, after) =>
          leaving ? S.called(m, before, after, from && idOf(from), is) : S.choose(after, new Set([is])),
      }
    })
  }
  const field = { save: saveName, close: () => setName(null), back: () => focusList(true) }
  const download = (l: Entry[]) =>
    l.length > 1
      ? many(
          dir,
          () => call('sftpDownloadMany', t.id, items(dir, l)),
          o => said(o.done, tr`1 file scaricato`, tr`${o.done} file scaricati`),
          { pick: S.relisted },
        )
      : work(async () => {
          if (await call('sftpDownload', t.id, join(dir, l[0].name)))
            return { at: dir, pick: S.relisted, news: () => say(t.id, tr`«${nameIn([l[0].name])}» scaricato`) }
        })
  const read = async (path: string) => {
    const r = await call<{ text: string; mtime: number }>('sftpRead', t.id, path)
    // Another file may have been opened in the meantime, and changed.
    if (!ui.modal) set({ modal: { type: 'file', tabId: t.id, path, ...r } })
  }
  const openMenu = (l: Entry[], x: number, y: number, keyboard = false) =>
    dir && set({ menu: { x, y, keyboard, back: list.current!, items: menuFor(l, acts, !!job) } })
  const acts: Actions = {
    open: e =>
      e.dir ? go(join(dir, e.name)) : e.size > 2 << 20 ? download([e]) : attempt(() => read(join(dir, e.name))),
    download,
    // Nothing travels yet, and nothing else on the screen would say that the keys have been heard.
    hold: (l, cut) =>
      attempt(async () => {
        await call('sftpCopy', t.id, items(dir, l), cut)
        // Whoever is quick has already pasted it.
        if (jobOf(t.id)) return
        say(
          t.id,
          cut
            ? said(
                l.length,
                tr`«${nameIn([l[0].name])}» pronto da spostare`,
                tr`${l.length} elementi pronti da spostare`,
              )
            : said(
                l.length,
                tr`«${nameIn([l[0].name])}» pronto da incollare`,
                tr`${l.length} elementi pronti da incollare`,
              ),
        )
      }),
    paste: () => {
      const moving = cut.size > 0
      return many(
        dir,
        () => call('sftpPaste', t.id, dir),
        ({ done, names }) =>
          !moving
            ? said(names.length, tr`«${nameIn(names)}» incollato`, tr`${names.length} elementi incollati`)
            : // Back to where it was: nothing has happened.
              said(done && names.length, tr`«${nameIn(names)}» spostato`, tr`${names.length} elementi spostati`),
        { from: held?.tab === t.id ? undefined : held?.tab },
      )
    },
    // A link to a folder goes as a link: what it leads to stays.
    remove: (l, unasked = false) =>
      many(
        dir,
        () =>
          call(
            'sftpDeleteMany',
            t.id,
            l.map(e => ({ path: join(dir, e.name), dir: e.dir && !e.link })),
            ...(unasked ? [true] : []),
          ),
        // As many as were marked. If something is left, what counts is how much has gone.
        ({ done, skipped, note, hint }) => {
          const n = skipped.length || note || hint ? done : l.length
          return said(n, tr`«${nameIn([l[0].name])}» eliminato`, tr`${n} elementi eliminati`)
        },
        { pick: S.deleted },
      ),
    rename: from => free() && setName({ dir, from }),
    newFolder: () => free() && setName({ dir }),
    reload: () => go(wanted.current),
    markAll: () => setMarks(S.all(marks, ids)),
    up: () => above && go(above),
    step: by => {
      const to = (by < 0 ? back : ahead).at(-1)
      return to && go(to, undefined, { step: by })
    },
    home: () => go(''),
    giveUp: () => {
      if (!cut.size) return setMarks(S.none(marks))
      hush(t.id)
      return attempt(() => call('sftpUnhold', t.id))
    },
    menu: () => {
      const box = list.current!.getBoundingClientRect(),
        row = marks.cursor !== null && document.getElementById(rowId(t.id, marks.cursor))
      openMenu(chosen, box.left + 30, row ? Math.min(row.getBoundingClientRect().bottom, box.bottom) : box.top, true)
    },
  }
  const onKey = useKeys({ list, shown, ids, marks, chosen, mark }, acts)
  /** For the menu and for dragging: a row that isn't marked becomes the only marked one. */
  const take = (id: string) => {
    if (marks.marked.has(id)) return chosen
    setMarks(S.click(marks, ids, id, PLAIN))
    return shown.filter(e => idOf(e) === id)
  }
  const { aim, onDragStart, ...dropping } = useDrag(t, dir, { take, send, receive }),
    { band, beside, onMouseDown } = useBand(list, marks, setMarks)
  useFresh(
    t.id,
    dir,
    seen,
    // A list that changes now would take something away from under the hand.
    () =>
      wanted.current === dir &&
      !(
        jobOf(t.id) ||
        name ||
        aim ||
        band ||
        late ||
        dragging() ||
        covered() ||
        locked() ||
        ui.menu?.back === list.current
      ),
    async () => {
      other.current = false
      await go(dir, undefined, { unasked: true })
      return other.current
    },
  )

  useEffect(() => {
    void go(t.dir ?? '')
    const own = list.current
    let told = false
    void call('sftpHeld', t.id).then(
      h => told || setHeld(h),
      () => {},
    )
    const off = on('held', h => {
      told = true
      setHeld(h)
    })
    return () => {
      off()
      if (ui.menu?.back === own) set({ menu: null })
    }
  }, [])
  // The panel can be closed and opened again while something is running: at the end what it shows is out of date.
  const inherited = useRef(!!job)
  useEffect(() => {
    if (job || !inherited.current) return
    inherited.current = false
    void go(wanted.current, undefined, { quiet: true })
  }, [!job])
  // A locked Plancia lists no folder: what has ended meanwhile shows only when it is opened again.
  const shut = locked(),
    was = useRef(shut)
  useEffect(() => {
    if (was.current && !shut) void go(wanted.current, undefined, { quiet: true })
    was.current = shut
  }, [shut])
  const started = useRef(false)
  useEffect(() => {
    // Connecting takes a while: by then someone may be typing somewhere else.
    const typing = !started.current && document.activeElement?.matches('input,textarea')
    started.current = true
    if (!active) return
    // Not at once: the click on the tab isn't over yet, and at its end the browser takes the keyboard away again.
    let timer = 0
    const toList = () => {
      clearTimeout(timer)
      timer = window.setTimeout(() => {
        if (!covered() && !panel.current!.contains(document.activeElement)) list.current!.focus({ preventScroll: true })
      })
    }
    // A click on the tab that is in front already changes nothing, but takes the keyboard away all the same.
    const onTab = (e: MouseEvent) => {
      if ((e.target as Element).closest<HTMLElement>('[data-tab]')?.dataset.tab === t.id) toList()
    }
    if (!typing) toList()
    window.addEventListener('click', onTab)
    return () => {
      clearTimeout(timer)
      window.removeEventListener('click', onTab)
    }
  }, [active])
  useLayoutEffect(() => {
    list.current!.scrollTop = 0
  }, [dir])
  // In a narrow panel a long path doesn't fit: its end is what says where one is.
  useLayoutEffect(() => {
    const el = trail.current!,
      toEnd = () => {
        el.scrollLeft = el.scrollWidth
        el.classList.toggle('cut', el.scrollWidth > el.clientWidth)
      },
      watch = new ResizeObserver(toEnd)
    toEnd()
    watch.observe(el)
    return () => watch.disconnect()
  }, [dir])
  useLayoutEffect(() => {
    // Not after a click: the second one of a double click would land on another row.
    if (!follow.current) return
    follow.current = false
    if (marks.cursor === ids[0]) list.current!.scrollTop = 0
    else if (marks.cursor !== null)
      document.getElementById(rowId(t.id, marks.cursor))?.scrollIntoView({ block: 'nearest' })
  }, [marks])

  const drawn = useMemo(
    () => (
      <>
        {shown.map(e => {
          const id = idOf(e)
          return name?.from && idOf(name.from) === id ? (
            <NameRow key={id} dir={e.dir} from={e.name} {...field} />
          ) : (
            <Row
              key={id}
              e={e}
              tab={t.id}
              dir={dir}
              whole={whole}
              marked={marks.marked.has(id)}
              cursor={marks.cursor === id}
              cut={cut.has(join(dir, e.name))}
              aimed={e.dir && aim?.to === join(dir, e.name)}
              lang={getLang()}
            />
          )
        })}
      </>
    ),
    [shown, dir, marks, cut, name, aim?.to, getLang()],
  )
  const crumb = (path: string, text: string) => (
    <button key={path} data-dir={path} class={aim?.to === path ? 'drop-in' : ''} onClick={() => go(path)}>
      {visibly(text)}
    </button>
  )
  return (
    <div
      ref={panel}
      class={'files' + (whole ? ' whole' : '') + (aim ? ' dropping' : '') + (late ? ' slow' : '')}
      onKeyDown={onKey}
      onContextMenu={e => {
        if (!inField(e)) e.preventDefault()
      }}
      // The two buttons on the side of a mouse. The page itself has nowhere to go back to.
      onMouseDown={e => {
        if (e.button > 2) e.preventDefault()
      }}
      onMouseUp={e => {
        if (e.button < 3) return
        e.preventDefault()
        if (!covered()) void acts.step(e.button === 3 ? -1 : 1)
      }}
      {...dropping}
    >
      <div class="files-bar">
        <button class="ib" title={tr`Indietro`} disabled={!back.length} onClick={() => acts.step(-1)}>
          <Icon n="back" s={14} />
        </button>
        <button class="ib" title={tr`In avanti`} disabled={!ahead.length} onClick={() => acts.step(1)}>
          <Icon n="chevron" s={14} />
        </button>
        <button class="ib" title={tr`Cartella personale`} onClick={acts.home}>
          ~
        </button>
        <div class="crumbs" ref={trail}>
          {crumb('/', '/')}
          {parts.map((p, i) => crumb('/' + parts.slice(0, i + 1).join('/'), p))}
        </div>
        <button class="ib" title={tr`Ricarica`} onClick={acts.reload}>
          <Icon n="refresh" s={14} />
        </button>
      </div>
      <div class="files-tools">
        <button class="chip" disabled={!dir || !!job} onClick={() => upload()}>
          <Icon n="up" s={13} />
          {tr`Carica`}
        </button>
        <button class="chip" disabled={!chosen.length || !!job} onClick={() => download(chosen)}>
          <Icon n="down" s={13} />
          {tr`Scarica`}
        </button>
        <span class="grow" />
        <button class="ib" title={tr`Nuova cartella`} disabled={!!job} onClick={acts.newFolder}>
          <Icon n="plus" s={14} />
        </button>
        <button
          class="ib"
          title={tr`Rinomina`}
          disabled={chosen.length !== 1 || !!job}
          onClick={() => acts.rename(chosen[0])}
        >
          <Icon n="edit" s={14} />
        </button>
        <button class="ib" title={tr`Elimina`} disabled={!chosen.length || !!job} onClick={() => acts.remove(chosen)}>
          <Icon n="trash" s={14} />
        </button>
      </div>
      <div
        ref={list}
        class="files-list"
        role="listbox"
        aria-multiselectable
        aria-label={dir}
        aria-busy={!!late}
        aria-activedescendant={marks.cursor === null ? undefined : rowId(t.id, marks.cursor)}
        tabIndex={0}
        onClick={e => {
          const id = rowOf(e),
            k = { ctrl: e.ctrlKey, shift: e.shiftKey }
          if (inField(e)) return
          if (id && id !== UP) setMarks(S.click(marks, ids, id, k))
          else if (!k.ctrl && !k.shift) setMarks({ ...S.none(marks), cursor: id ?? marks.cursor })
        }}
        onDblClick={e => {
          const id = rowOf(e),
            row = shown.find(x => idOf(x) === id)
          if (row && !e.ctrlKey && !e.shiftKey) acts.open(row)
        }}
        onContextMenu={e => {
          const id = rowOf(e)
          if (!covered() && !inField(e)) openMenu(id && id !== UP ? take(id) : [], e.clientX, e.clientY)
        }}
        onMouseDown={onMouseDown}
        onDragStart={e => (beside.current ? e.preventDefault() : onDragStart(e))}
      >
        {band && <div class="band" style={band} />}
        {err && <p class="empty">{err}</p>}
        {!rows && !err && <p class="empty">{tr`Carico i file…`}</p>}
        {above && (
          <div
            id={rowId(t.id, UP)}
            class={'row' + (marks.cursor === UP ? ' cur' : '') + (aim?.to === above ? ' drop-in' : '')}
            role="option"
            aria-selected={false}
            aria-label={tr`Cartella superiore`}
            data-id={UP}
            data-dir={above}
            onDblClick={acts.up}
          >
            <Icon n="folder" s={15} />
            <span>..</span>
          </div>
        )}
        {name && !name.from && <NameRow dir {...field} />}
        {drawn}
        {rows && !shown.length && !job && !name && <p class="empty">{tr`Cartella vuota`}</p>}
      </div>
      <Foot
        tab={t.id}
        job={job}
        silent={late === 2}
        letGo={letGo}
        chosen={chosen}
        hidden={hidden}
        toggle={() => {
          setHidden(!hidden)
          setMarks(S.relisted(marks, ids, walk(dir, visible(rows ?? [], !hidden))))
          focusList()
        }}
      />
      {aim && (
        <div class="drop">
          {aim.what === 'move'
            ? tr`Rilascia per spostare in`
            : aim.what === 'copy'
              ? tr`Rilascia per copiare in`
              : tr`Rilascia per caricare in`}{' '}
          <b>{visibly(aim.to)}</b>
        </div>
      )}
    </div>
  )
}

/** Below the list: what is marked, or what is running and how to stop it. */
function Foot({
  tab,
  job,
  silent,
  letGo,
  chosen,
  hidden,
  toggle,
}: {
  tab: string
  job?: Job
  /** The server doesn't answer. */ silent: boolean
  letGo: () => void
  chosen: Entry[]
  hidden: boolean
  toggle: () => void
}) {
  const [slow, setSlow] = useState(false),
    [stuck, setStuck] = useState(false)
  // Most operations are over at once: nothing flashes up for them.
  useEffect(() => {
    if (!job) return
    const timer = setTimeout(() => setSlow(true), 400)
    return () => {
      clearTimeout(timer)
      setSlow(false)
    }
  }, [job?.id])
  useEffect(() => {
    if (!job?.stopping) return
    const timer = setTimeout(() => setStuck(true), 4000)
    return () => {
      clearTimeout(timer)
      setStuck(false)
    }
  }, [job?.stopping])
  // The button can be pressed again: a connection that hangs may take long to stop, and nobody should have to wonder.
  const stop = () => {
    const now = jobOf(tab)
    if (now) patchTab(tab, { job: { ...now, stopping: true } })
    void attempt(() => call('sftpStop', tab))
  }
  if (job && (job.name || slow)) {
    const part = job.total ? job.done / job.total : 0,
      // With several files the bar is for all of them: one that is full at the second of thirty says nothing.
      all = job.of && job.of > 1 ? ((job.n ?? 1) - 1 + part) / job.of : job.total ? part : undefined
    return (
      <div class="files-foot">
        <div class={'prog' + (all === undefined ? ' waiting' : '')}>
          <i style={all === undefined ? {} : { width: `${all * 100}%` }} />
        </div>
        <div class="files-job">
          <span class="grow">
            {!job.stopping
              ? visibly(job.name) || tr`Un momento…`
              : stuck
                ? tr`Interrompo… il server non risponde`
                : tr`Interrompo…`}
          </span>
          {!!job.of && job.of > 1 && <small>{`${job.n}/${job.of}`}</small>}
          <button class="ib" title={tr`Interrompi`} onClick={stop}>
            <Icon n="x" s={13} />
          </button>
        </div>
      </div>
    )
  }
  if (silent)
    return (
      <div class="files-foot">
        <div class="files-job">
          <span class="grow">{tr`Il server non risponde`}</span>
          <button class="ib" title={tr`Non aspettare`} onClick={letGo}>
            <Icon n="x" s={13} />
          </button>
        </div>
      </div>
    )
  return (
    <div class="files-foot">
      <div class="files-info">
        {!!chosen.length && (
          <span>
            {chosen.length === 1 ? tr`1 selezionato` : tr`${chosen.length} selezionati`}
            {!chosen.some(e => e.dir) && ' · ' + size(chosen.reduce((n, e) => n + e.size, 0))}
          </span>
        )}
        <button class="link" onClick={toggle}>
          {hidden ? tr`Nascondi i file nascosti` : tr`Mostra i file nascosti`}
        </button>
      </div>
    </div>
  )
}
