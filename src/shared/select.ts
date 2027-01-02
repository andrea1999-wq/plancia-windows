/**
 * Which rows of the file panel are marked, as file managers do it: a click marks one row, Ctrl adds, Shift stretches
 * from a fixed row. Every row has an id, and `ids` are the rows on the screen in their order.
 */
export interface Marks {
  marked: ReadonlySet<string>
  /** The row Shift stretches from. */ anchor: string | null
  /** The row the keys start from. */ cursor: string | null
}
/** The keys held down during a click or a movement. */
export interface Mods {
  ctrl: boolean
  shift: boolean
}
export const NOTHING: Marks = { marked: new Set(), anchor: null, cursor: null }
const only = (id: string): Marks => ({ marked: new Set([id]), anchor: id, cursor: id })

function toggle(m: Marks, id: string): Marks {
  const marked = new Set(m.marked)
  if (!marked.delete(id)) marked.add(id)
  return { marked, anchor: id, cursor: id }
}
function stretch(m: Marks, ids: string[], to: string, add: boolean): Marks {
  const from = m.anchor ?? m.cursor ?? to,
    [a, b] = [ids.indexOf(from), ids.indexOf(to)].sort((x, y) => x - y)
  // A row that is no longer there must not turn into "from the first row".
  if (a < 0) return only(to)
  return { marked: new Set([...(add ? m.marked : []), ...ids.slice(a, b + 1)]), anchor: from, cursor: to }
}

export const click = (m: Marks, ids: string[], id: string, k: Mods): Marks =>
  k.shift ? stretch(m, ids, id, k.ctrl) : k.ctrl ? toggle(m, id) : only(id)

/**
 * A rectangle has touched these rows, from the one where it began. As in Explorer it replaces what was marked before; with
 * Shift it adds to that, and with Ctrl it turns every row it touches round.
 */
export function band(m: Marks, rows: string[], k: Mods): Marks {
  const marked = new Set(k.ctrl || k.shift ? m.marked : [])
  for (const id of rows) k.ctrl && m.marked.has(id) ? marked.delete(id) : marked.add(id)
  return rows.length ? { marked, anchor: rows[0], cursor: rows.at(-1)! } : { ...m, marked }
}

/** Where a movement key leads; undefined if there are no rows or the key is another one. */
export function target(ids: string[], cursor: string | null, key: string, page: number): string | undefined {
  const at = cursor === null ? -1 : ids.indexOf(cursor),
    last = ids.length - 1,
    leads: Record<string, number> = {
      ArrowUp: at < 0 ? last : at - 1,
      ArrowDown: at + 1,
      PageUp: at < 0 ? last : at - page,
      PageDown: at < 0 ? 0 : at + page,
      Home: 0,
      End: last,
    },
    to = leads[key]
  return to === undefined ? undefined : ids[Math.max(0, Math.min(to, last))]
}
export const move = (m: Marks, ids: string[], to: string, k: Mods): Marks =>
  k.shift ? stretch(m, ids, to, k.ctrl) : k.ctrl ? { ...m, cursor: to } : only(to)

/** The space bar on the row of the cursor. */
export function space(m: Marks, ids: string[], k: Mods): Marks {
  const id = m.cursor
  if (id === null) return m
  if (k.ctrl) return toggle(m, id)
  return k.shift ? stretch(m, ids, id, false) : { marked: new Set([...m.marked, id]), anchor: id, cursor: id }
}
export const all = (m: Marks, ids: string[]): Marks => ({ ...m, marked: new Set(ids) })
export const none = (m: Marks): Marks => ({ ...m, marked: new Set() })

/** Marks these rows, or none if they aren't on the screen; the keys start from the first one. */
export function choose(ids: string[], wanted: ReadonlySet<string>): Marks {
  const marked = ids.filter(id => wanted.has(id)),
    first = marked[0] ?? null
  return { marked: new Set(marked), anchor: first, cursor: first }
}

/** The row at this place, or the next one that is still there; after the last one, the one before it. */
const nearest = (before: string[], at: number, left: ReadonlySet<string>) =>
  before.slice(at).find(id => left.has(id)) ??
  before
    .slice(0, at)
    .reverse()
    .find(id => left.has(id)) ??
  null

/** The same folder read again, or the hidden files shown or hidden: a row that has gone can't stay marked. */
export function relisted(m: Marks, before: string[], after: string[]): Marks {
  const left = new Set(after)
  return {
    marked: new Set(after.filter(id => m.marked.has(id))),
    anchor: m.anchor !== null && left.has(m.anchor) ? m.anchor : null,
    cursor: m.cursor === null ? null : nearest(before, before.indexOf(m.cursor), left),
  }
}
/**
 * The same folder after a click elsewhere has given a row another name: that row stays marked only if it still was, and
 * what has been clicked keeps its mark.
 */
export function called(m: Marks, before: string[], after: string[], was: string | undefined, is: string): Marks {
  const now = (id: string) => (id === was ? is : id),
    or = (id: string | null) => (id === null ? null : now(id))
  return relisted(
    { marked: new Set([...m.marked].map(now)), anchor: or(m.anchor), cursor: or(m.cursor) },
    before.map(now),
    after,
  )
}
/**
 * After a deletion only what couldn't be deleted stays marked. The cursor goes to where the first deleted row was, but
 * that row isn't marked: pressing Del twice must not delete the neighbour.
 */
export function deleted(m: Marks, before: string[], after: string[]): Marks {
  const left = new Set(after),
    first = before.findIndex(id => m.marked.has(id) && !left.has(id)),
    now = relisted(m, before, after)
  return first < 0 ? now : { ...now, anchor: null, cursor: nearest(before, first, left) }
}

/**
 * The next row whose name begins with what was typed, starting from the row `at`; -1 if there is none. The same letter
 * typed again goes on to the following one.
 */
export function typed(names: string[], text: string, at: number): number {
  const letters = [...text.toLowerCase()],
    again = letters.every(c => c === letters[0]),
    start = again ? at + 1 : Math.max(at, 0),
    begins = again ? letters[0] : letters.join('')
  for (let i = 0; i < names.length; i++) {
    const k = (start + i) % names.length
    if (names[k].toLowerCase().startsWith(begins)) return k
  }
  return -1
}
