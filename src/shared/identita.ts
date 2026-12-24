import type { HostKey, Session } from './types'

/** Di quale server è un'identità già accettata. Stesse regole di src-tauri/src/ident.rs: ogni sessione ha la sua, perché due clienti possono avere un server allo stesso indirizzo. */
type Print = (id: string) => string | undefined
const family = (x: Session) => x.kind === 'ssh' || x.kind === 'sftp' || x.kind === 'mosh' ? 'hk' : x.kind
/** Fino alla 0.5.8 contava solo l'indirizzo. */
const oldId = (x: Session) => `${family(x)}:${x.host}:${x.port}`
export const ownId = (x: Session) => `${oldId(x)}#${x.id}`
/** Stesso gruppo e stessa strada: è lo stesso server salvato due volte (per esempio SSH e SFTP). */
const together = (a: Session, b: Session) => (['folder', 'vpnId', 'jumpId'] as const).every(k => (a[k] || '') === (b[k] || ''))
const same = (all: Session[], x: Session) => all.filter(y => y.id !== x.id && oldId(y) === oldId(x))
export const printOf = (get: (id: string) => HostKey | undefined): Print => id => get(id)?.fingerprint
/** Impronta già accettata per questa sessione. Quella vecchia, legata al solo indirizzo, vale se nessun altro server salvato ce l'ha uguale. */
export function known(all: Session[], print: Print, x: Session): string | undefined {
  const l = same(all, x), near = l.filter(y => together(x, y))
  return print(ownId(x)) ?? near.map(y => print(ownId(y))).find(Boolean) ?? (near.length === l.length ? print(oldId(x)) : undefined)
}
/** Un altro server salvato, allo stesso indirizzo ma altrove, che ha proprio questa identità. */
export function twin(all: Session[], print: Print, x: Session, now: string): string | undefined {
  const y = same(all, x).find(y => !together(x, y) && print(ownId(y)) === now); return y && (y.folder ? `${y.folder.replaceAll('/', ' / ')} / ${y.name}` : y.name)
}
