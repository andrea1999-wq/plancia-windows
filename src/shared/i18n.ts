import { TESTI } from './testi'

export type Lang = 'it' | 'en' | 'de'
export const LANGS: [Lang, string][] = [['it', 'Italiano'], ['en', 'English'], ['de', 'Deutsch']]
let lang: Lang = 'it'
/** Accetta anche codici come "de-CH". Una lingua che non c'è diventa inglese. */
export function setLang(code: string) { const c = code.slice(0, 2).toLowerCase(); lang = LANGS.some(l => l[0] === c) ? c as Lang : 'en'; return lang }
export const getLang = () => lang
/** Traduce un testo già pronto; se manca nel dizionario lo lascia com'è. */
export const trs = (s: string) => (lang === 'it' ? undefined : Object.hasOwn(TESTI, s) ? TESTI[s][lang === 'en' ? 0 : 1] : undefined) ?? s
/** tr`Chiudi ${nome}`: nel codice resta il testo italiano, a schermo va la lingua scelta. */
export function tr(parts: TemplateStringsArray, ...v: unknown[]) {
  const t = trs(parts.reduce((a, p, i) => a + (i ? `{${i - 1}}` : '') + p, ''))
  return v.length ? t.replace(/\{(\d)\}/g, (_m, i) => String(v[Number(i)])) : t
}
