/** Names that are already there: what the engine asks, and what the answers mean. */
export type Want = 'both' | 'replace' | 'skip'
/** One of the two. What isn't known is missing. */
export interface Side {
  size?: number
  /** Seconds since 1970. */ time?: number
  /** How many there are in a folder. */ files?: number
}
export interface Clash {
  /** Below the target folder. */ path: string
  dir: boolean
  new: Side
  old: Side
  /** What it will be called if both stay. */ next: string
  /** The new one is newer. Missing if nobody knows. */ newer?: boolean
  /** Why it can't take the other one's place. */ no?: string
}
type Answers = (Want | undefined)[]
const fits = (c: Clash, want: Want) => want !== 'replace' || !c.no
/** For how many of the others this answer would do too. */
export const rest = (list: Clash[], answers: Answers, i: number, want: Want) =>
  list.filter((c, k) => k !== i && answers[k] === undefined && fits(c, want)).length
/** The answers after this one. `all`: also for the others, except where that isn't possible: they are asked about. */
export const settle = (list: Clash[], answers: Answers, i: number, want: Want, all: boolean): Answers =>
  answers.map((a, k) => (k === i || (all && a === undefined && fits(list[k], want)) ? want : a))
