// Testi delle licenze che i pacchetti di altri non portano con sé: in ogni file di licenses/ la prima riga dice per chi vale.
import { readdirSync, readFileSync } from 'node:fs'
const altri = new Map(readdirSync('licenses').flatMap(f => { const [nomi, ...t] = readFileSync('licenses/' + f, 'utf8').split(/\r?\n/); return nomi.split(' ').map(n => [n, t.join('\n').trim()]) }))
export const testo = n => { const t = altri.get(n); if (!t) throw new Error(`Senza licenza: ${n}. Il testo va messo in licenses/`); return t }
