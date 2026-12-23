import { createHash, createHmac } from 'node:crypto'
import * as fs from 'node:fs'
import * as path from 'node:path'
import type { AuditRow } from '../shared/types'

type Body = Omit<AuditRow, 'hash' | 'mac'>
const digest = (r: Body) => createHash('sha256').update(JSON.stringify(r)).digest('hex')
export interface Mark { count: number; last: string }

/**
 * Registro in sola aggiunta: ogni riga contiene l'impronta della precedente e una firma con una chiave
 * che sta solo nell'archivio cifrato. Chi modifica il file non può rifare le firme.
 */
export class Audit {
  private last = '0'.repeat(64); private count = 0; private key?: Buffer; private mark?: Mark
  readonly file: string
  constructor(dir: string, private onAdd: () => void = () => { }) {
    this.file = path.join(dir, 'registro-ai.jsonl')
    const r = this.rows(); this.count = r.length; this.last = r.at(-1)?.hash ?? this.last
  }
  /** Chiave e ultimo punto noto, letti dall'archivio allo sblocco. */
  seal(key: string, mark: Mark) { this.key = Buffer.from(key, 'hex'); this.mark = mark }
  get head(): Mark { return { count: this.count, last: this.last } }
  private sign(hash: string) { return this.key && createHmac('sha256', this.key).update(hash).digest('hex') }
  add(row: Omit<Body, 'at' | 'prev'>) {
    const r = { at: new Date().toISOString(), ...row, prev: this.last }, hash = digest(r)
    fs.appendFileSync(this.file, JSON.stringify({ ...r, hash, mac: this.sign(hash) }) + '\n', { mode: 0o600 })
    this.last = hash; this.count++; this.onAdd()
  }
  rows(): AuditRow[] {
    if (!fs.existsSync(this.file)) return []
    return fs.readFileSync(this.file, 'utf8').split('\n').filter(Boolean).map(l => { try { return JSON.parse(l) } catch { return { at: '', client: '', host: '', action: 'riga illeggibile', prev: '', hash: '' } } })
  }
  /** Indice della prima riga alterata o mancante, -1 se il registro è integro. */
  verify(): number {
    let prev = '0'.repeat(64), signed = false; const rows = this.rows()
    const bad = rows.findIndex(({ hash, mac, ...r }) => { const ok = r.prev === prev && digest(r) === hash && (mac ? !this.key || mac === this.sign(hash) : !signed); signed ||= !!mac; prev = hash; return !ok })
    if (bad >= 0 || !this.mark?.count) return bad
    // Righe tolte in fondo: la catena resta valida, ma non arriva più al punto salvato nell'archivio.
    return rows.length < this.mark.count ? rows.length : rows[this.mark.count - 1].hash !== this.mark.last ? this.mark.count - 1 : -1
  }
  csv(): string {
    const cols = ['at', 'client', 'host', 'action', 'risk', 'command', 'reason', 'rollback', 'outcome'] as const
    // Il prefisso ' evita che Excel esegua come formula un comando che comincia con = + - @
    const cell = (v = '') => `"${v.replace(/^[=+\-@\t\r]/, "'$&").replace(/"/g, '""')}"`
    return '﻿' + [cols.join(';'), ...this.rows().map(r => cols.map(c => cell(r[c])).join(';'))].join('\r\n')
  }
}
