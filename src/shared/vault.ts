import type { Doc, Item } from './types'
import { tr } from './i18n'

/** Archivio cifrato: scrypt + AES-256-GCM. Stesso formato su PC e Android. */
export interface KdfParams { name: 'scrypt'; N: number; r: number; p: number; salt: string }
export interface Envelope { app: 'plancia'; v: 1; kdf: KdfParams; iv: string; data: string }
export type Kdf = (password: string, salt: Uint8Array, p: { N: number; r: number; p: number }) => Promise<Uint8Array>
export interface Unlocked { key: CryptoKey; kdf: KdfParams }

export class WrongPassword extends Error { constructor() { super(tr`Password principale errata`) } }

export const b64 = (u: Uint8Array) => { let s = ''; for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192)); return btoa(s) }
export const unb64 = (s: string) => Uint8Array.from(atob(s), c => c.charCodeAt(0))
const random = (n: number) => crypto.getRandomValues(new Uint8Array(n))
const aad = (k: KdfParams) => new TextEncoder().encode(['plancia', 1, k.name, k.N, k.r, k.p, k.salt].join('|'))

/** Due parametri uguali scritti in ordine diverso restano uguali. */
export const kdfId = (k: KdfParams) => [k.name, k.N, k.r, k.p, k.salt].join('|')
export const newKdf = (): KdfParams => ({ name: 'scrypt', N: 131072, r: 8, p: 1, salt: b64(random(16)) })

/** La chiave in chiaro: serve solo a chi la mette da parte per lo sblocco con l'impronta. */
export async function deriveRaw(password: string, params: KdfParams, kdf: Kdf): Promise<Uint8Array> {
  const { N, r, p } = params
  // Un file manomesso non deve poter indebolire la chiave né esaurire la memoria.
  if (params.name !== 'scrypt' || N < 65536 || N > 1048576 || (N & (N - 1)) || r !== 8 || p < 1 || p > 4) throw new Error(tr`Parametri di cifratura non validi`)
  return kdf(password.normalize('NFKC'), unb64(params.salt), { N, r, p })
}
export const withKey = async (raw: Uint8Array, params: KdfParams): Promise<Unlocked> => ({ key: await crypto.subtle.importKey('raw', raw as BufferSource, 'AES-GCM', false, ['encrypt', 'decrypt']), kdf: params })
export const derive = async (password: string, params: KdfParams, kdf: Kdf) => withKey(await deriveRaw(password, params, kdf), params)

export function parseEnvelope(text: string): Envelope {
  let e: any
  try { e = JSON.parse(text) } catch { throw new Error(tr`Il file non è un archivio Plancia (o è incompleto)`) }
  if (e?.app !== 'plancia' || !e.kdf || !e.iv || !e.data) throw new Error(tr`Il file non è un archivio Plancia`)
  if (e.v !== 1) throw new Error(tr`Archivio creato con una versione più nuova di Plancia`)
  return e
}

export async function seal(doc: Doc, u: Unlocked): Promise<string> {
  const iv = random(12)
  const plain = new TextEncoder().encode(JSON.stringify(doc))
  const data = await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData: aad(u.kdf) }, u.key, plain)
  return JSON.stringify({ app: 'plancia', v: 1, kdf: u.kdf, iv: b64(iv), data: b64(new Uint8Array(data)) } satisfies Envelope)
}

export async function unseal(e: Envelope, u: Unlocked): Promise<Doc> {
  let plain: ArrayBuffer
  try { plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: unb64(e.iv) as BufferSource, additionalData: aad(e.kdf) }, u.key, unb64(e.data) as BufferSource) }
  catch { throw new WrongPassword() }
  const doc = JSON.parse(new TextDecoder().decode(plain))
  if (!Array.isArray(doc?.items)) throw new Error(tr`Contenuto dell'archivio non valido`)
  return doc
}

const KEEP_TOMBSTONES = 180 * 864e5
/** Unione per elemento: vince la modifica più recente, anche se è una cancellazione. */
export function merge(...docs: Doc[]): Doc {
  const m = new Map<string, Item>()
  for (const d of docs) for (const it of d.items) {
    const o = m.get(it.id)
    if (!o || it.updatedAt > o.updatedAt || (it.updatedAt === o.updatedAt && JSON.stringify(it) > JSON.stringify(o))) m.set(it.id, it)
  }
  const limit = Date.now() - KEEP_TOMBSTONES
  return { items: [...m.values()].filter(i => !i.deleted || i.updatedAt > limit).sort((a, b) => a.id < b.id ? -1 : 1) }
}
export const same = (a: Doc, b: Doc) => JSON.stringify(merge(a)) === JSON.stringify(merge(b))
export const tombstone = (i: Item): Item => ({ id: i.id, type: i.type, updatedAt: Math.max(Date.now(), i.updatedAt + 1), deleted: true } as Item)
