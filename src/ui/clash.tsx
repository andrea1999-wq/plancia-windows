/** Something with this name is already there. One question for each of them, or one answer for all the others. */
import { useLayoutEffect, useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import { type Clash, rest, settle, type Side, type Want } from '../shared/clash'
import { clear, shown } from '../shared/names'
import { goRound, useKeyboardBack, useUnasked } from './dialogs'
import { Icon } from './icons'
import { type AskQ, call, set, size, ui } from './lib'
import { when } from './rows'

const count = (n: number) => (n === 1 ? tr`1 file` : tr`${n.toLocaleString(getLang())} file`)
const Card = ({ title, side, newer }: { title: string; side: Side; newer?: boolean }) => {
  const lines = [
    side.files === undefined ? '' : count(side.files),
    side.size === undefined ? '' : size(side.size),
    side.time === undefined ? '' : when(side.time),
  ].filter(Boolean)
  return (
    <div class={newer ? 'newer' : ''}>
      <small>{title}</small>
      <span>{lines[0] ?? '–'}</span>
      <small>{lines.slice(1).join(' · ')}</small>
      {newer && <em>{tr`più recente`}</em>}
    </div>
  )
}

export function ClashDialog({ q }: { q: AskQ }) {
  const { at, list } = q.clash!,
    [answers, setAnswers] = useState<(Want | undefined)[]>(() => list.map(() => undefined)),
    [want, setWant] = useState<Want>('both'),
    [all, setAll] = useState(false),
    box = useKeyboardBack<HTMLFormElement>(),
    guard = useUnasked(q.id),
    i = answers.indexOf(undefined),
    c = list[i]
  // Both stay: whoever presses Enter without reading loses nothing.
  useLayoutEffect(() => box.current!.querySelector<HTMLElement>('footer button:last-child')!.focus(), [i])
  const done = (a: Want[] | null) => {
    set({ asks: ui.asks.filter(x => x.id !== q.id) })
    void call('answer', q.id, a).catch(() => {})
  }
  const go = () => {
    const next = settle(list, answers, i, want, all)
    if (!next.includes(undefined)) return done(next as Want[])
    setAnswers(next)
    setWant('both')
    setAll(false)
  }
  const // On a Windows PC the folders are separated the other way.
    slash = at.includes('\\') ? '\\' : '/',
    cut = c.path.lastIndexOf(slash),
    where = cut < 0 ? at : (at.endsWith(slash) ? at : at + slash) + c.path.slice(0, cut),
    others = rest(list, answers, i, want),
    n = all ? others + 1 : 1,
    red = want === 'replace' && !c.dir,
    wants: [Want, string][] = [
      ['both', tr`Tieni entrambi`],
      ...(c.no ? [] : ([['replace', c.dir ? tr`Unisci` : tr`Sovrascrivi`]] as [Want, string][])),
      ['skip', tr`Salta`],
    ],
    step = (by: number) => setWant(wants[(wants.findIndex(w => w[0] === want) + by + wants.length) % wants.length][0])
  return (
    <div
      class="veil top"
      onMouseDown={e => {
        // As in `AskDialog`: a click beside it answers nothing.
        if (e.target === e.currentTarget) e.preventDefault()
      }}
    >
      <form
        ref={box}
        {...({ role: 'alertdialog' } as any)}
        class="modal ask clash"
        aria-label={`${q.title}: ${shown(c.path)}`}
        aria-describedby="clash-so"
        {...guard}
        onSubmit={e => {
          e.preventDefault()
          go()
        }}
        onKeyDown={e => {
          goRound(e, box.current!)
          if (e.key === 'ArrowRight') step(1)
          else if (e.key === 'ArrowLeft') step(-1)
          else if (e.key === 'Escape') done(null)
          else return
          e.preventDefault()
        }}
      >
        <header>
          <Icon n="copy" s={18} />
          <h2>{q.title}</h2>
          <small>{c.dir ? tr`Cartella ${i + 1} di ${list.length}` : tr`File ${i + 1} di ${list.length}`}</small>
        </header>
        <div class="body">
          <div class="what">
            <Icon n={c.dir ? 'folder' : 'file'} s={18} />
            <div>
              <b>{shown(c.path.slice(cut + 1))}</b>
              <small>{shown(where, 200)}</small>
            </div>
          </div>
          <div class="two">
            <Card title={tr`Nuovo`} side={c.new} newer={c.newer === true} />
            <Card title={tr`Già presente`} side={c.old} newer={c.newer === false} />
          </div>
          <div class="seg" role="radiogroup" aria-label={q.title}>
            {wants.map(([w, text]) => (
              <button
                type="button"
                {...({ role: 'radio' } as any)}
                aria-checked={want === w}
                tabIndex={-1}
                class={want === w ? (w === 'replace' && !c.dir ? 'on red' : 'on') : ''}
                onClick={() => setWant(w)}
              >
                {text}
              </button>
            ))}
          </div>
          <p class="so" id="clash-so">
            {want === 'both' ? (
              <>
                {c.dir ? tr`La nuova cartella si chiamerà` : tr`Il nuovo file si chiamerà`} <b>{shown(c.next)}</b>
              </>
            ) : want === 'skip' ? (
              tr`Resta tutto com'è`
            ) : c.dir ? (
              tr`Le due diventano una. Per i file con lo stesso nome te lo chiedo dopo`
            ) : n > 1 ? (
              tr`${n} file presenti vengono sostituiti`
            ) : (
              tr`Il file presente viene sostituito`
            )}
            {c.no && <small>{clear(c.no)}</small>}
          </p>
          {others > 0 && (
            <label class="check">
              <input type="checkbox" checked={all} onChange={e => setAll(e.currentTarget.checked)} />
              {c.dir
                ? others === 1
                  ? tr`Anche per l'altra cartella`
                  : tr`Anche per le altre ${others} cartelle`
                : others === 1
                  ? tr`Anche per l'altro file`
                  : tr`Anche per gli altri ${others} file`}
            </label>
          )}
        </div>
        <footer>
          <button type="button" class="btn" onClick={() => done(null)}>{tr`Annulla`}</button>
          <button class={'btn ' + (red ? 'red' : 'main')}>
            {red ? (n > 1 ? tr`Sovrascrivi ${n}` : tr`Sovrascrivi`) : q.ok}
          </button>
        </footer>
      </form>
    </div>
  )
}
