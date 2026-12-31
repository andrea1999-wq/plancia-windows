// Licence texts that other people's packages don't carry with them: in each file of licenses/ the first line says who
// it applies to.
import { readdirSync, readFileSync } from 'node:fs'
const others = new Map(
  readdirSync('licenses').flatMap(f => {
    const [names, ...t] = readFileSync('licenses/' + f, 'utf8').split(/\r?\n/)
    return names.split(' ').map(n => [n, t.join('\n').trim()])
  }),
)
export const licenceText = n => {
  const t = others.get(n)
  if (!t) throw new Error(`Senza licenza: ${n}. Il testo va messo in licenses/`)
  return t
}
