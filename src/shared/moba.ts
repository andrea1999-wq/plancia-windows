/** Legge un export di MobaXterm (.mxtsessions o MobaXterm.ini). Le password non ci sono: Moba non le esporta. */
export interface Imported { kind: 'ssh' | 'rdp'; name: string; folder: string; host: string; port: number; user: string; keyPath?: string; gateways: { host: string; port: number; user: string }[] }

export function parseMoba(text: string): { sessions: Imported[]; skipped: string[] } {
  const sessions: Imported[] = [], skipped: string[] = []
  let folder = '', inside = false
  for (const line of text.split(/\r?\n/)) {
    if (line.startsWith('[')) { inside = /^\[Bookmarks/i.test(line); folder = ''; continue }
    if (!inside) continue
    const eq = line.indexOf('='); if (eq < 1) continue
    const key = line.slice(0, eq), val = line.slice(eq + 1).trim()
    if (key === 'SubRep') { folder = val.replace(/\\/g, '/'); continue }
    if (key === 'ImgNum') continue
    // Il nome può contenere "=": la definizione comincia sempre con #icona#tipo%
    const m = /^(.*?)=\s*#\d+#(\d+)%(.*)$/.exec(line)
    if (!m) { skipped.push(key); continue }
    const [, name, type, rest] = m, f = rest.split('%')
    const user = /^\[.*\]$|^<.*>$/.test(f[2] ?? '') ? '' : f[2] ?? ''
    if ((type !== '0' && type !== '4') || !f[0]) { skipped.push(name); continue }
    const ssh = type === '0', gateways: Imported['gateways'] = []
    if (ssh && f[7]) {
      const h = f[7].split('__PIPE__'), p = (f[8] ?? '').split('__PIPE__'), u = (f[9] ?? '').split('__PIPE__')
      h.forEach((host, i) => host && gateways.push({ host, port: Number(p[i]) || 22, user: u[i] ?? '' }))
    }
    sessions.push({ kind: ssh ? 'ssh' : 'rdp', name: name.trim(), folder, host: f[0], port: Number(f[1]) || (ssh ? 22 : 3389), user, keyPath: ssh && f[13] ? f[13] : undefined, gateways })
  }
  return { sessions, skipped }
}
