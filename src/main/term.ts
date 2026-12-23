import { Terminal } from '@xterm/headless'
import type { ClientChannel } from 'ssh2'
import type { SshLink } from './ssh'
import { tr } from '../shared/i18n'

export interface Pipe { write(d: string): void; resize(c: number, r: number): void; close(): void }

/** Un terminale aperto. Lo specchio "headless" dà all'AI testo pulito, uguale a quello sullo schermo. */
export class Tab {
  readonly mirror: Terminal
  ai = false; alive = true; running = false; lastOutput = Date.now()
  constructor(readonly id: string, readonly name: string, readonly host: string, readonly kind: 'ssh' | 'local' | 'agent', private pipe: Pipe, cols: number, rows: number, readonly link?: SshLink) {
    this.mirror = new Terminal({ cols, rows, scrollback: 3000, allowProposedApi: true })
  }
  feed(d: string) { this.lastOutput = Date.now(); this.mirror.write(d) }
  write(d: string) { if (this.alive) this.pipe.write(d) }
  resize(c: number, r: number) { if (c > 1 && r > 0) { this.mirror.resize(c, r); if (this.alive) this.pipe.resize(c, r) } }
  close() { this.alive = false; this.pipe.close(); this.link?.close() }

  private line(y: number) { return this.mirror.buffer.active.getLine(y)?.translateToString(true) ?? '' }
  /** Righe logiche: quelle andate a capo per la larghezza tornano unite. */
  text(from: number, to: number): string {
    const b = this.mirror.buffer.active, out: string[] = []
    for (let y = Math.max(0, from); y < to; y++) {
      const l = b.getLine(y); if (!l) continue
      const wraps = b.getLine(y + 1)?.isWrapped && y + 1 < to
      const t = l.translateToString(!wraps)
      if (l.isWrapped && out.length) out[out.length - 1] += t; else out.push(t)
    }
    while (out.length && !out.at(-1)!.trim()) out.pop()
    return out.join('\n')
  }
  tail(lines: number): string { const b = this.mirror.buffer.active, end = b.baseY + this.mirror.rows; const t = this.text(0, end).split('\n'); return t.slice(-lines).join('\n') }
  private flush() { return new Promise<void>(ok => this.mirror.write('', ok)) }
  private promptNow() { const b = this.mirror.buffer.active; let y = b.baseY + b.cursorY, t = this.line(y); while (b.getLine(y)?.isWrapped && y > 0) t = this.line(--y) + t; return t }

  /** Scrive il comando approvato nel terminale visibile e raccoglie l'output finché torna il prompt. */
  async run(command: string, maxMs = 40000): Promise<{ output: string; finished: boolean }> {
    if (!this.alive) throw new Error(tr`La sessione è chiusa`)
    if (this.running) throw new Error(tr`In questo terminale c'è già un comando in corso`)
    await this.flush()
    const b = this.mirror.buffer.active
    if (b.type === 'alternate') throw new Error(tr`Il terminale è occupato da un programma a schermo intero (es. nano, htop)`)
    const prompt = this.promptNow().trimEnd()
    if (!/[$#>%»❯➜)\]]$/.test(prompt) || /(password|passphrase|passwort|kennwort)[^$#>]*$/i.test(prompt)) throw new Error(tr`Il terminale non è fermo a un prompt vuoto: finisci o annulla quello che c'è scritto`)
    this.running = true
    const marker = this.mirror.registerMarker(0), start = Date.now(), last = prompt.at(-1)!, head = prompt.slice(0, 3)
    try {
      this.lastOutput = Date.now(); this.write(command.replace(/\r?\n/g, '\r') + '\r')
      let finished = false
      while (this.alive && Date.now() - start < maxMs) {
        await new Promise(r => setTimeout(r, 120))
        if (Date.now() - this.lastOutput < 600) continue
        await this.flush()
        const p = this.promptNow().trimEnd(), a = this.mirror.buffer.active
        if (a.type === 'normal' && a.baseY + a.cursorY !== marker?.line && (p === prompt || (p.endsWith(last) && p.slice(0, 3) === head && p.length < 200))) { finished = true; break }
      }
      await this.flush()
      const a = this.mirror.buffer.active; let end = a.baseY + a.cursorY
      // Un prompt lungo può occupare più righe: non fa parte del risultato.
      if (finished) while (end > 0 && a.getLine(end)?.isWrapped) end--; else end++
      return { output: this.text(marker && marker.line >= 0 ? marker.line : 0, end), finished }
    } finally { this.running = false; marker?.dispose() }
  }
}

export const sshPipe = (ch: ClientChannel): Pipe => ({ write: d => ch.write(d), resize: (c, r) => ch.setWindow(r, c, 0, 0), close: () => ch.end() })
