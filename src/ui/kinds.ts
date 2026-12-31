import { tr } from '../shared/i18n'
import type { Session } from '../shared/types'

export type Kind = Session['kind']
/** Kinds of session. `as` says where it opens: terminal, files only, remote desktop, another program. */
export const KINDS: Record<
  Kind,
  { icon: string; port: number; as: 'term' | 'file' | 'desk' | 'ext'; name: () => string; clear?: boolean }
> = {
  ssh: { icon: 'terminal', port: 22, as: 'term', name: () => 'SSH' },
  mosh: { icon: 'terminal', port: 22, as: 'term', name: () => 'Mosh' },
  telnet: { icon: 'terminal', port: 23, as: 'term', name: () => 'Telnet', clear: true },
  rsh: { icon: 'terminal', port: 513, as: 'term', name: () => 'RSH', clear: true },
  seriale: { icon: 'plug', port: 1, as: 'term', name: () => tr`Seriale` },
  wsl: { icon: 'terminal', port: 1, as: 'term', name: () => 'WSL' },
  rdp: { icon: 'monitor', port: 3389, as: 'desk', name: () => 'RDP' },
  vnc: { icon: 'monitor', port: 5900, as: 'desk', name: () => 'VNC', clear: true },
  xdmcp: { icon: 'monitor', port: 177, as: 'ext', name: () => 'XDMCP', clear: true },
  sftp: { icon: 'folder', port: 22, as: 'file', name: () => 'SFTP' },
  ftp: { icon: 'folder', port: 21, as: 'file', name: () => 'FTP' },
  s3: { icon: 'cloud', port: 443, as: 'file', name: () => 'S3' },
  browser: { icon: 'globe', port: 443, as: 'ext', name: () => tr`Pagina web` },
}
export const kindOf = (k: string) => KINDS[k as Kind] ?? KINDS.ssh
/** The Electron version only knows SSH and RDP. */
export const available = (platform: string) =>
  (window.plancia.piece
    ? (Object.keys(KINDS) as Kind[]).filter(k => k !== 'wsl' || platform === 'win32')
    : ['ssh', 'rdp']) as Kind[]
/** Where the session leads, in short. */
export const target = (s: { kind: string; user?: string; host: string; port: number; url?: string }, port = false) =>
  s.url ?? (s.user ? s.user + '@' : '') + s.host + (port && s.port > 1 ? ':' + s.port : '')
