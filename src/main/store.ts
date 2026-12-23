import { scrypt } from 'node:crypto'
import { EventEmitter } from 'node:events'
import * as fs from 'node:fs'
import * as path from 'node:path'
import type { Doc, Item } from '../shared/types'
import { derive, merge, newKdf, parseEnvelope, same, seal, tombstone, unseal, Unlocked, WrongPassword, Kdf } from '../shared/vault'
import { tr } from '../shared/i18n'

export const nodeKdf: Kdf = (pw, salt, { N, r, p }) => new Promise((ok, no) =>
  scrypt(pw, salt, 32, { N, r, p, maxmem: 256 * N * r }, (e, k) => e ? no(e) : ok(new Uint8Array(k))))

function writeAtomic(file: string, text: string) {
  const tmp = path.join(path.dirname(file), `.${path.basename(file)}.${process.pid}.tmp`)
  const fd = fs.openSync(tmp, 'w', 0o600)
  try { fs.writeSync(fd, text); fs.fsyncSync(fd) } finally { fs.closeSync(fd) }
  fs.renameSync(tmp, file)
}

export type SyncState = { state: 'off' | 'ok' | 'errore' | 'password'; message?: string; at?: number }

/** Copia locale sempre utilizzabile + file condiviso (kDrive) unito elemento per elemento. */
export class Store extends EventEmitter {
  private doc: Doc = { items: [] }
  private u: Unlocked | null = null
  private password = ''
  private timer?: NodeJS.Timeout; private poll?: NodeJS.Timeout
  private lastSeen = ''; private busy: Promise<void> = Promise.resolve()
  sync: SyncState = { state: 'off' }
  readonly file: string; private readonly backups: string

  constructor(private dir: string, private syncFile: () => string) {
    super()
    this.file = path.join(dir, 'archivio.plancia'); this.backups = path.join(dir, 'backup')
    fs.mkdirSync(this.backups, { recursive: true })
  }
  get status(): 'nuovo' | 'bloccato' | 'aperto' { return this.u ? 'aperto' : fs.existsSync(this.file) ? 'bloccato' : 'nuovo' }

  async create(password: string) {
    if (this.status !== 'nuovo') throw new Error(tr`Esiste già un archivio su questo PC`)
    if (password.length < 10) throw new Error(tr`Usa almeno 10 caratteri`)
    const u = await derive(password, newKdf(), nodeKdf)
    await this.opened(password, u, { items: [] }); await this.saveLocal()
  }
  /** Primo avvio su un altro PC: parte dal file già presente su kDrive. */
  async adopt(file: string, password: string) {
    if (this.status !== 'nuovo') throw new Error(tr`Esiste già un archivio su questo PC`)
    const e = parseEnvelope(fs.readFileSync(file, 'utf8'))
    const u = await derive(password, e.kdf, nodeKdf)
    await this.opened(password, u, await unseal(e, u)); await this.saveLocal()
  }
  async unlock(password: string) {
    const e = parseEnvelope(fs.readFileSync(this.file, 'utf8'))
    const u = await derive(password, e.kdf, nodeKdf)
    await this.opened(password, u, await unseal(e, u))
  }
  private async opened(password: string, u: Unlocked, doc: Doc) {
    this.password = password; this.u = u; this.doc = doc; this.lastSeen = ''
    clearInterval(this.poll); this.poll = setInterval(() => void this.syncNow(), 5000)
    void this.syncNow()
  }
  lock() { clearInterval(this.poll); clearTimeout(this.timer); this.u = null; this.password = ''; this.doc = { items: [] } }

  async changePassword(old: string, next: string) {
    if (!this.u || old !== this.password) throw new WrongPassword()
    if (next.length < 10) throw new Error(tr`Usa almeno 10 caratteri`)
    await this.syncNow()
    const previous = { u: this.u, password: this.password }
    this.u = await derive(next, newKdf(), nodeKdf); this.password = next
    try { await this.saveLocal(); await this.writeSync() }
    catch (e) { this.u = previous.u; this.password = previous.password; await this.saveLocal(); throw e }
  }

  items<T extends Item>(type: T['type']): T[] { return this.doc.items.filter(i => i.type === type && !i.deleted) as T[] }
  get<T extends Item>(id?: string): T | undefined { return this.doc.items.find(i => i.id === id && !i.deleted) as T | undefined }
  async put(...items: Item[]) {
    if (!this.u) throw new Error(tr`Archivio bloccato`)
    for (const it of items) {
      const old = this.doc.items.find(i => i.id === it.id)
      it.updatedAt = Math.max(Date.now(), (old?.updatedAt ?? 0) + 1)
      this.doc.items = this.doc.items.filter(i => i.id !== it.id).concat(it)
    }
    await this.changed()
  }
  async remove(id: string) {
    const it = this.get(id); if (!it) return
    this.doc.items = this.doc.items.filter(i => i.id !== id).concat(tombstone(it))
    await this.changed()
  }
  private async changed() {
    await this.saveLocal(); this.emit('change')
    clearTimeout(this.timer); this.timer = setTimeout(() => void this.syncNow(), 400)
  }
  private saving: Promise<void> = Promise.resolve()
  /** In coda, con lo stato del momento della chiamata: due salvataggi ravvicinati non si scavalcano. */
  private saveLocal(): Promise<void> {
    const doc: Doc = { items: [...this.doc.items] }, u = this.u!
    const p = this.saving.then(() => this.writeLocal(doc, u)); this.saving = p.catch(() => { }); return p
  }
  private async writeLocal(doc: Doc, u: Unlocked) {
    const text = await seal(doc, u)
    // Una copia al giorno, ultime 14: si può sempre tornare indietro.
    const copy = path.join(this.backups, `archivio-${new Date().toISOString().slice(0, 10)}.plancia`)
    if (fs.existsSync(this.file) && !fs.existsSync(copy)) {
      fs.copyFileSync(this.file, copy)
      for (const f of fs.readdirSync(this.backups).filter(f => /^archivio-\d/.test(f)).sort().slice(0, -14)) fs.unlinkSync(path.join(this.backups, f))
    }
    writeAtomic(this.file, text)
  }

  syncNow(): Promise<void> { return this.busy = this.busy.then(() => this.doSync()).catch(() => { }) }
  private set(s: SyncState) { const old = this.sync; this.sync = s; if (old.state !== s.state || old.message !== s.message) this.emit('sync') }

  private async readShared(file: string): Promise<Doc> {
    const e = parseEnvelope(fs.readFileSync(file, 'utf8'))
    if (JSON.stringify(e.kdf) === JSON.stringify(this.u!.kdf)) return unseal(e, this.u!)
    // Creato da un altro dispositivo con un altro "sale": la password è la stessa, la chiave no.
    return unseal(e, await derive(this.password, e.kdf, nodeKdf))
  }
  private async writeSync() {
    const f = this.syncFile(); if (!f || !this.u) return
    writeAtomic(f, await seal(this.doc, this.u)); this.lastSeen = this.stamp(f)
  }
  private stamp(f: string) { try { const s = fs.statSync(f); return `${s.mtimeMs}:${s.size}` } catch { return '' } }

  private async doSync() {
    const f = this.syncFile()
    if (!this.u) return
    if (!f) return this.set({ state: 'off' })
    try {
      const dir = path.dirname(f), ext = path.extname(f), stem = path.basename(f, ext)
      if (!fs.existsSync(dir)) return this.set({ state: 'errore', message: tr`Cartella di sincronizzazione non trovata` })
      const now = this.stamp(f)
      const conflicts = fs.readdirSync(dir).filter(n => n !== path.basename(f) && n.startsWith(stem) && n.endsWith(ext) && /conflict|conflitto|konflikt/i.test(n.slice(stem.length))).map(n => path.join(dir, n))
      const before = this.doc
      if (now && now === this.lastSeen && !conflicts.length && this.synced === JSON.stringify(before)) return this.set({ state: 'ok', at: Date.now() })
      const shared = now ? await this.readShared(f) : { items: [] }
      const extra: Doc[] = [], used: string[] = []
      for (const c of conflicts) try { extra.push(await this.readShared(c)); used.push(c) } catch { /* non è nostro: non si tocca */ }
      if (!this.u) return
      const merged = merge(this.doc, shared, ...extra)
      if (!same(merged, this.doc)) { this.doc = merged; await this.saveLocal(); this.emit('change') } else this.doc = merged
      if (!now || !same(merged, shared)) await this.writeSync(); else this.lastSeen = now
      // Le copie in conflitto già unite si spostano nel backup locale, non si perdono.
      for (const c of used) { fs.copyFileSync(c, path.join(this.backups, `conflitto-${Date.now()}-${path.basename(c)}`)); fs.unlinkSync(c) }
      this.synced = JSON.stringify(this.doc)
      this.set({ state: 'ok', at: Date.now() })
    } catch (e: any) {
      this.set(e instanceof WrongPassword ? { state: 'password', message: tr`Il file su kDrive usa una password principale diversa` } : { state: 'errore', message: e.message })
    }
  }
  private synced = ''
}
