// Ogni testo usato in Rust e nell'app Android deve esistere nel dizionario comune, altrimenti in inglese e tedesco resta in italiano.
import { existsSync, readFileSync, readdirSync } from 'node:fs'
const T = JSON.parse(readFileSync('motore/dati/testi.json', 'utf8')), has = new Set(Array.isArray(T) ? T.map(x => x[0]) : Object.keys(T)), out = []
for (const f of ['src-tauri/src/', 'motore/src/', 'motore/android/src/'].filter(existsSync).flatMap(d => readdirSync(d).filter(f => f.endsWith('.rs')).map(f => d + f))) for (const m of readFileSync(f, 'utf8').matchAll(/\btr!\("((?:[^"\\]|\\.)*)"/g)) { const k = JSON.parse(`"${m[1]}"`); if (!has.has(k)) out.push([f, k]) }
for (const f of ['android/kotlin/it/plancia/app/', 'android/java/it/plancia/app/'].filter(existsSync).flatMap(d => readdirSync(d).map(f => d + f))) for (const m of readFileSync(f, 'utf8').matchAll(/\bT\.r\("((?:[^"\\]|\\.)*)"/g)) { const k = JSON.parse(`"${m[1]}"`); if (!has.has(k)) out.push([f, k]) }
if (out.length) { console.log(out.map(x => x.join(': ')).join('\n')); process.exit(1) } console.log('testi Rust e Android: tutti tradotti')
