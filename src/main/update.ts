import { spawn } from 'node:child_process'
import { createHash, createPublicKey, verify } from 'node:crypto'
import * as fs from 'node:fs'
import * as path from 'node:path'
import type { UpdateState } from '../shared/types'
import canale from '../shared/canale.json'
import { tr } from '../shared/i18n'

/** Repository pubblico con i soli installer: il codice sta altrove, qui non serve nessuna chiave. */
export const REPO = 'esempio/plancia-download'
/** Chiave pubblica degli aggiornamenti: quella privata sta solo in firma/, quindi nemmeno chi entra su GitHub può farne uno valido. */
export const KEY = canale.chiave
const CONTEXT = 'plancia-aggiornamento-1\n', MAX = 400 << 20
export type Kind = 'exe' | 'appimage' | 'deb'
/** Ogni tipo di installazione ha la sua scheda firmata: il nome del file impedisce di scambiarle. */
const KINDS: Record<Kind, { card: string; name: RegExp }> = {
  exe: { card: 'aggiornamento.json', name: /^Plancia-Installa-(\d+\.\d+\.\d+)\.exe$/ },
  appimage: { card: 'aggiornamento-appimage.json', name: /^Plancia-(\d+\.\d+\.\d+)\.AppImage$/ },
  deb: { card: 'aggiornamento-deb.json', name: /^plancia_(\d+\.\d+\.\d+)_amd64\.deb$/ },
}
/** Come è installata questa copia. undefined = non sa aggiornarsi (cartella copiata a mano, sviluppo). */
export const installed = (): Kind | undefined => process.platform === 'win32' ? 'exe' : process.env.APPIMAGE ? 'appimage' : process.execPath.startsWith('/opt/') && fs.existsSync('/var/lib/dpkg/info/plancia.list') ? 'deb' : undefined
export interface Manifest { versione: string; file: string; byte: number; sha256: string; note: string }
interface Asset { name: string; url: string }

export const newer = (a: string, b: string) => { const x = a.split('.').map(Number), y = b.split('.').map(Number); for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i]; return false }
/** Il testo firmato si controlla prima di interpretarlo. */
export function readManifest(raw: string, key = KEY, kind: Kind = 'exe'): Manifest {
  const bad = () => new Error(tr`Aggiornamento rifiutato: la firma non è valida`); let m: Manifest
  try {
    const { dati, firma } = JSON.parse(raw); if (typeof dati !== 'string' || typeof firma !== 'string') throw bad()
    if (!verify(null, Buffer.from(CONTEXT + dati), createPublicKey({ key: Buffer.from(key, 'base64'), format: 'der', type: 'spki' }), Buffer.from(firma, 'base64'))) throw bad()
    m = JSON.parse(dati)
  } catch { throw bad() }
  if (KINDS[kind].name.exec(m.file)?.[1] !== m.versione || !/^[0-9a-f]{64}$/.test(m.sha256) || !(m.byte > 0 && m.byte < MAX)) throw bad()
  return m
}

/** Versioni nuove dalle release pubbliche di GitHub. Vale solo ciò che è firmato con la chiave di Plancia. */
export class Updater {
  state: UpdateState = { state: 'spento' }; private found?: { m: Manifest; asset: Asset }; private busy = false; private last = 0; readonly dir: string; readonly kind: Kind | undefined
  constructor(private o: { dir: string; version: string; kind?: Kind; changed: () => void; api?: string; key?: string; hosts?: RegExp }) { this.dir = path.join(o.dir, 'aggiornamenti'); this.kind = o.kind ?? installed() }
  private set(s: UpdateState) { this.state = s; this.o.changed() }

  private async get(url: string, accept: string): Promise<Response> {
    const api = this.o.api ?? 'https://api.github.com'; if (!url.startsWith(api + '/')) throw new Error(tr`Indirizzo inatteso da GitHub`)
    let r: Response
    try {
      r = await fetch(url, { redirect: 'manual', signal: AbortSignal.timeout(20 * 60000), headers: { Accept: accept, 'User-Agent': 'Plancia', 'X-GitHub-Api-Version': '2022-11-28' } })
      // Il file sta su un altro server di GitHub: si segue solo quello.
      if (r.status >= 300 && r.status < 400) { const to = new URL(r.headers.get('location') ?? ''); if (!(this.o.hosts ?? /^https:\/\/[a-z0-9-]+\.githubusercontent\.com$/).test(to.origin)) throw new Error(tr`Indirizzo inatteso da GitHub`); r = await fetch(to, { redirect: 'error', signal: AbortSignal.timeout(20 * 60000) }) }
    } catch (e: any) { throw e.message === tr`Indirizzo inatteso da GitHub` ? e : new Error(tr`GitHub non risponde: controlla la rete`) }
    if (r.status === 403 || r.status === 429) throw new Error(tr`GitHub ha ricevuto troppe richieste da questa rete: riprova tra un'ora`)
    if (!r.ok) throw new Error(tr`GitHub ha risposto con errore ${r.status}`)
    return r
  }
  async check(auto = false) {
    if (this.busy || auto && Date.now() - this.last < 3600000) return
    const card = KINDS[this.kind ?? 'exe'].card; this.busy = true; this.last = Date.now(); if (!auto) this.set({ state: 'cerca' })
    try {
      const list = await (await this.get(`${this.o.api ?? 'https://api.github.com'}/repos/${REPO}/releases?per_page=20`, 'application/vnd.github+json')).json() as { draft: boolean; tag_name: string; assets: Asset[] }[]
      const best = list.filter(r => !r.draft && /^v\d+\.\d+\.\d+$/.test(r.tag_name) && r.assets.some(a => a.name === card)).sort((a, b) => newer(a.tag_name.slice(1), b.tag_name.slice(1)) ? -1 : 1)[0]
      this.found = undefined; if (!best || !newer(best.tag_name.slice(1), this.o.version)) return this.set({ state: 'aggiornata', at: Date.now() })
      const m = readManifest((await (await this.get(best.assets.find(a => a.name === card)!.url, 'application/octet-stream')).text()).slice(0, 20000), this.o.key, this.kind), asset = best.assets.find(a => a.name === m.file)
      if (m.versione !== best.tag_name.slice(1) || !asset) throw new Error(tr`Aggiornamento rifiutato: i file della release non corrispondono`)
      this.found = { m, asset }; this.set({ state: 'disponibile', version: m.versione, notes: String(m.note).slice(0, 4000) })
    } catch (e: any) { this.found = undefined; this.set(auto ? { state: 'spento' } : { state: 'errore', message: e.message }) } finally { this.busy = false }
  }
  /** Scarica e controlla. Restituisce il percorso solo se il file è identico a quello firmato. */
  async download(): Promise<string> {
    if (!this.found || this.busy) throw new Error(tr`Nessun aggiornamento da installare`); const { m, asset } = this.found, notes = m.note; this.busy = true
    try {
      fs.rmSync(this.dir, { recursive: true, force: true }); fs.mkdirSync(this.dir, { recursive: true, mode: 0o700 })
      const file = path.join(this.dir, m.file), out = fs.createWriteStream(file, { flags: 'wx', mode: 0o700 }), hash = createHash('sha256'); let n = 0, shown = -1
      const closed = new Promise<void>((ok, no) => { out.on('close', ok); out.on('error', no) }); closed.catch(() => { })
      try {
        for await (const b of (await this.get(asset.url, 'application/octet-stream')).body as any as AsyncIterable<Uint8Array>) {
          n += b.length; if (n > m.byte) break
          hash.update(b); if (!out.write(b)) await Promise.race([new Promise(r => out.once('drain', r)), closed])
          const p = Math.floor(n / m.byte * 100); if (p !== shown) this.set({ state: 'scarica', version: m.versione, notes, percent: shown = p })
        }
      } finally { out.end(); await closed }
      if (n !== m.byte || hash.digest('hex') !== m.sha256) { fs.rmSync(file, { force: true }); throw new Error(tr`Aggiornamento rifiutato: il file scaricato non è quello firmato`) }
      return file
    } catch (e: any) { this.set({ state: 'disponibile', version: m.versione, notes, message: e.message }); throw e } finally { this.busy = false }
  }
  /** Windows: installer in silenzio, o con la procedura se l'app è fuori dalla cartella dell'utente. Linux: si sostituisce il file, o si installa il pacchetto con la password di amministratore. */
  async install(file: string) {
    const note = path.join(this.o.dir, 'aggiornamento-atteso'); fs.writeFileSync(note, this.found!.m.versione)
    try {
      if (this.kind === 'appimage') {
        const at = process.env.APPIMAGE!, next = `${at}.nuovo`
        try { fs.copyFileSync(file, next); fs.chmodSync(next, 0o755); fs.renameSync(next, at) } catch { fs.rmSync(next, { force: true }); throw new Error(tr`Non posso sostituire ${at}: controlla i permessi della cartella`) }
      } else if (this.kind === 'deb') {
        const code = await new Promise<number | string>(ok => { const k = spawn('pkexec', ['/usr/bin/dpkg', '-i', file], { stdio: 'ignore' }); k.once('error', e => ok(e.message)); k.once('exit', c => ok(c ?? 1)) })
        if (code === 126) throw new Error(tr`Annullato`); if (code) throw new Error(tr`Installazione non riuscita (codice ${code})`)
      } else {
        const mine = process.execPath.toLowerCase().startsWith((process.env.LOCALAPPDATA ?? '\0').toLowerCase() + path.sep)
        spawn(file, mine ? ['/S', '--updated', '--force-run'] : [], { detached: true, stdio: 'ignore' }).unref()
      }
    } catch (e) { fs.rmSync(note, { force: true }); this.set({ state: 'disponibile', version: this.found!.m.versione, notes: this.found!.m.note }); throw e }
  }
  /** Dopo il riavvio: esito, e via il file scaricato (l'installer può tenerlo occupato ancora per poco). */
  outcome(): string | undefined {
    const f = path.join(this.o.dir, 'aggiornamento-atteso'); let v: string | undefined; try { v = fs.readFileSync(f, 'utf8'); fs.rmSync(f) } catch { /* nessun aggiornamento in corso */ }
    setTimeout(() => { if (!this.busy) fs.rm(this.dir, { recursive: true, force: true }, () => { }) }, 60000).unref()
    return v
  }
}
