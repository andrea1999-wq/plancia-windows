// Ogni testo usato in Rust deve esistere nel dizionario comune, altrimenti in inglese e tedesco resta in italiano.
import { readFileSync, readdirSync } from 'node:fs'
const T = JSON.parse(readFileSync('src-tauri/gen/testi.json', 'utf8')), has = new Set(Array.isArray(T) ? T.map(x => x[0]) : Object.keys(T)), out = []
for (const f of readdirSync('src-tauri/src').filter(f => f.endsWith('.rs'))) for (const m of readFileSync('src-tauri/src/' + f, 'utf8').matchAll(/\btr!\("((?:[^"\\]|\\.)*)"/g)) { const k = JSON.parse(`"${m[1]}"`); if (!has.has(k)) out.push([f, k]) }
if (out.length) { console.log(out.map(x => x.join(': ')).join('\n')); process.exit(1) } console.log('testi Rust: tutti tradotti')
