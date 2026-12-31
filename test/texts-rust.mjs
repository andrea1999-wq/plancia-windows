// Every text used in Rust and in the Android app must exist in the shared dictionary, otherwise in English and German
// it stays in Italian.
import { existsSync, readFileSync, readdirSync } from 'node:fs'

const dictionary = JSON.parse(readFileSync('engine/data/i18n.json', 'utf8'))
const known = new Set(Array.isArray(dictionary) ? dictionary.map(x => x[0]) : Object.keys(dictionary))
const missing = []

/** Looks for the texts in every file of these folders, the folders inside included. */
function look(folders, extensions, call) {
  for (const folder of folders.filter(existsSync)) {
    for (const name of readdirSync(folder, { recursive: true }).filter(f => extensions.some(e => f.endsWith(e)))) {
      for (const m of readFileSync(folder + name, 'utf8').matchAll(call)) {
        const text = JSON.parse(`"${m[1]}"`)
        if (!known.has(text)) missing.push(`${folder}${name}: ${text}`)
        found++
      }
    }
  }
}
let found = 0
look(['src-tauri/src/', 'engine/src/', 'engine/android/src/'], ['.rs'], /\btr!\(\s*"((?:[^"\\]|\\.)*)"/g)
look(
  ['android/kotlin/it/plancia/app/', 'android/java/it/plancia/app/'],
  ['.kt', '.java'],
  /\bT\.r\(\s*"((?:[^"\\]|\\.)*)"/g,
)

if (missing.length) {
  console.log(missing.join('\n'))
  process.exit(1)
}
console.log(`testi Rust e Android: ${found}, tutti tradotti`)
