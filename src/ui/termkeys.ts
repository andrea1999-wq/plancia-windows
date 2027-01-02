/**
 * Copying and pasting in the terminal, in the way one is used to (Settings → Terminal):
 *
 *                 mobaxterm          windows                          linux
 *   marking       copies             -                                for the middle button
 *   right button  pastes             copies, or pastes if unmarked    menu
 *   middle button -                  -                                pastes what was marked last
 *   Ctrl+C        to the program     copies, or to the program        to the program
 *   Ctrl+V        to the program     pastes                           to the program
 *
 * Ctrl+Shift+C and Ctrl+Shift+V copy and paste in all of them.
 */
import type { Terminal } from '@xterm/xterm'
import { tr } from '../shared/i18n'
import { attempt, call, set, toast, ui } from './lib'

const way = () => ui.app?.settings.terminalKeys ?? 'mobaxterm'
/** Marked last, in any terminal of this window. */
let marked = ''

interface Actions {
  /** `text` = this one, and not that of the clipboard. */
  paste(text?: string): unknown
  search(): unknown
  /** The link under the mouse, or ''. */
  link(): string
}
/** Returns what the terminal asks for every key: false = it is not for the program. */
export function copyAndPaste(term: Terminal, box: HTMLElement, act: Actions) {
  const copy = async (x = term.getSelection(), say = true) => {
    if (!x) return
    const done = await attempt(() => call<boolean>('copy', x))
    if (done === false) toast(tr`Gli appunti sono occupati da un altro programma: copia di nuovo`, true, 'copy')
    else if (done && say) toast(tr`Copiato`, false, 'copy')
  }
  /** Copies and unmarks: the next time the same key or button does its other job. */
  const take = () => {
    if (!term.hasSelection()) return false
    void copy()
    term.clearSelection()
    return true
  }
  const picked = () => {
    const x = term.getSelection()
    if (!x) return
    marked = x
    if (way() === 'mobaxterm') void copy(x, false)
    else if (way() === 'linux') void call('marked', x)
  }
  const el = term.element!
  // The button can also be released outside the terminal.
  el.addEventListener('mousedown', e => {
    if (e.button === 0) document.addEventListener('mouseup', picked, { once: true })
  })
  // Programs that follow the mouse, like htop, don't get the buttons that work for Plancia.
  let middle = false
  box.addEventListener(
    'mousedown',
    e => {
      middle = e.button === 1 && way() === 'linux'
      if (!middle && !(e.button === 2 && way() !== 'mobaxterm')) return
      e.stopPropagation()
      // The others, for example the pane that comes to the front, still have to know.
      box.parentElement?.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: e.button }))
      if (!middle) return
      e.preventDefault()
      term.focus()
      act.paste(marked)
    },
    true,
  )
  // Shift+Insert, and on Linux the system's own middle button: that one has already been dealt with.
  box.addEventListener(
    'paste',
    e => {
      e.preventDefault()
      e.stopPropagation()
      if (!middle) act.paste()
      middle = false
    },
    true,
  )
  const menu = (x: number, y: number) => {
    const u = act.link()
    set({
      menu: {
        x,
        y,
        keyboard: false,
        back: term.textarea!,
        items: [
          {
            icon: 'copy',
            label: tr`Copia`,
            keys: tr`Ctrl+Maiusc+C`,
            off: !term.hasSelection(),
            run: () => void copy(),
          },
          { icon: 'paste', label: tr`Incolla`, keys: tr`Ctrl+Maiusc+V`, run: () => act.paste() },
          {
            icon: 'list',
            label: tr`Seleziona tutto`,
            keys: '',
            run: () => {
              term.selectAll()
              picked()
            },
          },
          ...(u
            ? [
                {
                  icon: 'globe',
                  label: tr`Apri il link`,
                  keys: tr`Ctrl+clic`,
                  line: true,
                  run: () => void window.open(u),
                },
                { icon: 'copy', label: tr`Copia il link`, keys: '', run: () => void copy(u) },
              ]
            : []),
          {
            icon: 'search',
            label: tr`Cerca nel terminale`,
            keys: tr`Ctrl+Maiusc+F`,
            line: true,
            run: () => act.search(),
          },
        ],
      },
    })
  }
  el.addEventListener('contextmenu', e => {
    e.preventDefault()
    if (way() === 'linux') return menu(e.clientX, e.clientY)
    if (way() === 'windows' && take()) return term.focus()
    act.paste()
  })
  /** Ctrl+C has just copied and is still held down: now it would interrupt the program. */
  let held = false
  return (e: KeyboardEvent) => {
    if (e.type !== 'keydown') return true
    middle = false
    const mine = (f: () => unknown) => {
      f()
      e.preventDefault()
      return false
    }
    if (e.ctrlKey && e.shiftKey && e.code === 'KeyC') return mine(copy)
    if (e.ctrlKey && e.shiftKey && e.code === 'KeyV') return mine(act.paste)
    if (way() !== 'windows' || !e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return true
    const k = e.key.toLowerCase()
    if (k === 'v') return mine(act.paste)
    if (k !== 'c') return true
    if (held && e.repeat) return mine(() => {})
    held = take()
    return held ? mine(() => {}) : true
  }
}
