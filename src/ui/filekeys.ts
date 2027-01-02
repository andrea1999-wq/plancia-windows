/** The keys and the menu of the file panel: two ways to the same actions. */
import type { RefObject } from 'preact'
import { useRef } from 'preact/hooks'
import { tr } from '../shared/i18n'
import * as S from '../shared/select'
import { covered, type MenuItem } from './lib'
import { type Entry, idOf } from './rows'

export interface Actions {
  open(e: Entry): unknown
  download(l: Entry[]): unknown
  /** Remembers these for pasting. */ hold(l: Entry[], cut: boolean): unknown
  paste(): unknown
  /** `unasked`: without the question. */ remove(l: Entry[], unasked?: boolean): unknown
  rename(e: Entry): unknown
  newFolder(): unknown
  reload(): unknown
  markAll(): unknown
  up(): unknown
  /** Back or forward along the folders already seen. */ step(by: -1 | 1): unknown
  home(): unknown
  /** Forgets a cut; with none, the marks. */ giveUp(): unknown
  menu(): unknown
}

/** For these rows, or for the folder itself if there are none. `busy`: whatever would change the server has to wait. */
export function menuFor(l: Entry[], a: Actions, busy: boolean): MenuItem[] {
  const several = l.length > 1,
    first: MenuItem[] = [
      { icon: l[0]?.dir ? 'folder' : 'eye', label: tr`Apri`, keys: tr`Invio`, off: several, run: () => a.open(l[0]) },
      { icon: 'down', label: tr`Scarica`, keys: '', off: busy, run: () => a.download(l) },
      { icon: 'copy', label: tr`Copia`, keys: tr`Ctrl+C`, line: true, run: () => a.hold(l, false) },
      { icon: 'cut', label: tr`Taglia`, keys: tr`Ctrl+X`, run: () => a.hold(l, true) },
    ],
    then: MenuItem[] = [
      { icon: 'edit', label: tr`Rinomina`, keys: 'F2', line: true, off: busy || several, run: () => a.rename(l[0]) },
      { icon: 'trash', label: tr`Elimina`, keys: tr`Canc`, off: busy, run: () => a.remove(l) },
    ]
  return [
    ...(l.length ? first : []),
    { icon: 'paste', label: tr`Incolla`, keys: tr`Ctrl+V`, off: busy, run: a.paste },
    ...(l.length ? then : []),
    {
      icon: 'folderPlus',
      label: tr`Nuova cartella`,
      keys: tr`Ctrl+Maiusc+N`,
      line: true,
      off: busy,
      run: a.newFolder,
    },
    { icon: 'list', label: tr`Seleziona tutto`, keys: tr`Ctrl+A`, run: a.markAll },
    { icon: 'refresh', label: tr`Ricarica`, keys: 'F5', run: a.reload },
  ]
}

/** What the keys work on: the rows on the screen and the marked ones. */
interface Rows {
  list: RefObject<HTMLDivElement | null>
  shown: Entry[]
  ids: string[]
  marks: S.Marks
  chosen: Entry[]
  /** New marks, with the list following the cursor. */ mark(m: S.Marks): void
}
/** Returns the handler for the whole panel: from its buttons too, F5 or Ctrl+V mean the files. */
export function useKeys({ list, shown, ids, marks, chosen, mark }: Rows, a: Actions) {
  const typing = useRef({ text: '', at: 0 }),
    searching = () => typing.current.text !== '' && Date.now() - typing.current.at < 1000
  /** The letters typed one after the other within a second search together. */
  const search = (letter: string) => {
    const text = (searching() ? typing.current.text : '') + letter,
      names = shown.map(e => e.name),
      i = S.typed(
        names,
        text,
        shown.findIndex(e => idOf(e) === marks.cursor),
      )
    typing.current = { text, at: Date.now() }
    if (i >= 0) mark(S.move(marks, ids, idOf(shown[i]), { ctrl: false, shift: false }))
  }
  /** Where a movement key leads. */
  const target = (key: string) => {
    const row = list.current!.querySelector<HTMLElement>('.row')?.offsetHeight ?? 29,
      // The row that leads upwards is reached step by step only: a start or a jump means the files.
      files = shown.map(idOf),
      jump = marks.cursor === null || key === 'Home' || (key === 'PageUp' && files.includes(marks.cursor)),
      l = files.length && jump ? files : ids
    return S.target(l, marks.cursor, key, Math.max(1, Math.floor(list.current!.clientHeight / row) - 1))
  }
  const withCtrl: Record<string, () => unknown> = {
      a: a.markAll,
      c: () => chosen.length && a.hold(chosen, false),
      x: () => chosen.length && a.hold(chosen, true),
      v: a.paste,
    },
    withShift: Record<string, () => unknown> = {
      F10: a.menu,
      Delete: () => chosen.length && a.remove(chosen, true),
    },
    withAlt: Record<string, () => unknown> = {
      ArrowUp: a.up,
      ArrowLeft: () => a.step(-1),
      ArrowRight: () => a.step(1),
      Home: a.home,
    },
    alone: Record<string, () => unknown> = {
      ContextMenu: a.menu,
      Backspace: a.up,
      Escape: a.giveUp,
      F2: () => chosen.length === 1 && a.rename(chosen[0]),
      Delete: () => chosen.length && a.remove(chosen),
    }
  /** `onList`: a button that has the keyboard keeps Enter and the space bar for itself. */
  const action = (e: KeyboardEvent, onList: boolean): (() => unknown) | undefined => {
    const k = e.key.length === 1 ? e.key.toLowerCase() : e.key
    if (k === 'F5') return a.reload
    // AltGr arrives as Ctrl+Alt on Windows.
    if (e.altKey) return e.ctrlKey ? undefined : withAlt[k]
    if (k === ' ') return onList ? () => mark(S.space(marks, ids, { ctrl: e.ctrlKey, shift: e.shiftKey })) : undefined
    if (e.ctrlKey && e.shiftKey) return k === 'n' ? a.newFolder : undefined
    if (e.ctrlKey || e.shiftKey || k !== 'Enter') return (e.ctrlKey ? withCtrl : e.shiftKey ? withShift : alone)[k]
    const row = shown.find(e => idOf(e) === marks.cursor)
    return onList ? () => (row ? chosen.length < 2 && a.open(row) : marks.cursor !== null && a.up()) : undefined
  }
  return (e: KeyboardEvent) => {
    if (covered() || e.metaKey || (e.target as HTMLElement).matches('input')) return
    const onList = e.target === list.current,
      to = onList && !e.altKey ? target(e.key) : undefined
    if (to !== undefined) {
      e.preventDefault()
      typing.current.text = ''
      return mark(S.move(marks, ids, to, { ctrl: e.ctrlKey, shift: e.shiftKey }))
    }
    const letter = e.key.length === 1 && (e.key !== ' ' || searching())
    if (onList && letter && (e.getModifierState('AltGraph') || !(e.ctrlKey || e.altKey))) {
      e.preventDefault()
      return search(e.key)
    }
    const f = action(e, onList)
    if (!f) return
    e.preventDefault()
    // A key held down moves and searches, but it doesn't paste or open ten times.
    if (!e.repeat) f()
  }
}
