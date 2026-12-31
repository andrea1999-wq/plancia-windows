import { TEXTS } from './texts'

export type Lang = 'it' | 'en' | 'de'
export const LANGS: [Lang, string][] = [
  ['it', 'Italiano'],
  ['en', 'English'],
  ['de', 'Deutsch'],
]
let lang: Lang = 'it'
/** Accepts codes like "de-CH" too. A language that isn't there becomes English. */
export function setLang(code: string) {
  const c = code.slice(0, 2).toLowerCase()
  lang = LANGS.some(l => l[0] === c) ? (c as Lang) : 'en'
  return lang
}
export const getLang = () => lang
/** Translates a text that is already complete; if it isn't in the dictionary it leaves it as it is. */
export const trs = (s: string) =>
  (lang === 'it' ? undefined : Object.hasOwn(TEXTS, s) ? TEXTS[s][lang === 'en' ? 0 : 1] : undefined) ?? s
/** tr`Chiudi ${name}`: the Italian text stays in the code, the chosen language goes on the screen. */
export function tr(parts: TemplateStringsArray, ...v: unknown[]) {
  const t = trs(parts.reduce((a, p, i) => a + (i ? `{${i - 1}}` : '') + p, ''))
  return v.length ? t.replace(/\{(\d)\}/g, (_m, i) => String(v[Number(i)])) : t
}
