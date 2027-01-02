/**
 * Files pasted or dropped in Explorer. It has shown Plancia the folder, and the download runs here like every other
 * operation of the tab the files come from.
 */
import { tr } from '../shared/i18n'
import { shown } from '../shared/names'
import { attempt, call, hush, jobOf, locked, on, type Outcome, patchTab, ui, when } from './lib'
import { nameIn, said, say, tell } from './news'

/** One after the other in every tab: outside nobody sees that it is busy, so nothing is refused. */
const queue = new Map<string, Promise<void>>()
on('landed', ({ id, tab, folder }: Record<'id' | 'tab' | 'folder', string>) => {
  const next = (queue.get(tab) ?? Promise.resolve()).then(() => land(id, tab, folder)).catch(() => {})
  queue.set(tab, next)
  void next.then(() => queue.get(tab) === next && queue.delete(tab))
})

async function land(id: string, tab: string, folder: string) {
  const here = () => ui.tabs.some(t => t.id === tab)
  if (jobOf(tab)) {
    say(tab, tr`Comincia appena finisce quello che è già in corso qui`)
    await when(() => !here() || !jobOf(tab))
  }
  if (!here()) return
  const job = crypto.randomUUID(),
    /** Explorer is in front. */ away = () => locked() || !document.hasFocus()
  hush(tab)
  patchTab(tab, { job: { id: job, name: '', done: 0, total: 0 } })
  const o = await attempt(
      () => call<Outcome | null>('sftpLand', tab, id),
      (text, bad) => say(tab, text, bad, away()),
    ),
    now = jobOf(tab)
  if (now?.id === job) patchTab(tab, { job: undefined })
  if (!o) {
    if (now?.id === job && now.stopping) say(tab, tr`Annullato`, true)
    return
  }
  const { names } = o,
    where = shown(folder.split('\\').filter(Boolean).at(-1) ?? folder, 40)
  tell(
    tab,
    said(
      names.length,
      tr`«${nameIn(names)}» scaricato in «${where}»`,
      tr`${names.length} elementi scaricati in «${where}»`,
    ),
    o,
    away(),
  )
}
