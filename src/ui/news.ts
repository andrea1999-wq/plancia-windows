/** What the file operations say when they are over. */
import { tr } from '../shared/i18n'
import { shown } from '../shared/names'
import { hush, locked, type Outcome, report, toast, ui } from './lib'

/** A notice goes away by itself: whoever isn't there to see it finds a window that waits. */
export const say = (tab: string, news: string, bad = false, away = locked()) => {
  const t = ui.tabs.find(t => t.id === tab),
    // About a tab nobody is looking at, it has to say which one.
    text = t && ui.active[t.group] !== tab ? `${t.title}: ${news}` : news
  away ? report({ text, skipped: [] }) : toast(text, bad, tab)
}
/** Tells what came of an operation. `done`: the good news, unless there is something else to say. */
export const tell = (tab: string, done: string, { skipped, note, hint, left }: Outcome, long = false) => {
  const kept = !left ? '' : left === 1 ? tr`1 elemento lasciato com'era` : tr`${left} elementi lasciati com'erano`,
    text = [[note, hint].filter(Boolean).join('. ') || done, kept].filter(Boolean).join('. ')
  if (!skipped.length && !note) return text ? say(tab, text, !!hint) : undefined
  // The only thing there was to do: one sentence is enough.
  if (skipped.length === 1 && !text) {
    const [[path, why]] = skipped
    return say(tab, `${nameIn([path.split('/').at(-1)!])}: ${why}`, true, locked() || long)
  }
  hush(tab)
  report({ text, skipped })
}
export const said = (n: number, one: string, several: string) => (!n ? '' : n === 1 ? one : several)
/** In a notice a single thing is called by its name. */
export const nameIn = (names: string[]) => shown(names[0] ?? '', 60)
