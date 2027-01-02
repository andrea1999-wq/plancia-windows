/*
 * The names in the code are English. Some *values* are Italian because they are saved in people's archives or travel
 * between the engine, the phone and this page: changing them would make existing archives unreadable.
 *
 *   seriale = serial          locale / remoto / dinamico = local / remote / dynamic tunnel
 *   gruppo = group            spento, spenta = off         apre = opening
 *   gettone = token           attivo, accesa = on          errore = error
 *   sigillo = seal            corso = running              fatto = done        lungo = taking long
 *   lettura / modifica / pericoloso = reads / changes / is dangerous
 *   cerca / aggiornata / disponibile / scarica = checking / up to date / available / downloading
 *   scuro / chiaro = dark / light theme
 *   aperta / chiusa = open / closed (tabs, in src/ui/lib.ts)
 */
export interface Base {
  id: string
  type: string
  updatedAt: number
  deleted?: boolean
}
export interface Session extends Base {
  type: 'session'
  kind:
    'ssh' | 'sftp' | 'mosh' | 'rdp' | 'vnc' | 'xdmcp' | 'telnet' | 'rsh' | 'seriale' | 'wsl' | 'ftp' | 's3' | 'browser'
  name: string
  folder: string
  host: string
  port: number
  user: string
  domain?: string
  auth: 'password' | 'key' | 'agent'
  password?: string
  keyId?: string
  jumpId?: string
  notes?: string
  /** Allows outdated ciphers: only for devices that have no others. */
  legacy?: boolean
  x11?: boolean
  x11Clipboard?: boolean
  /** SSH: the terminal lives inside tmux and is resumed if the line drops. */
  tmux?: boolean
  /** Address of the network card, to turn on the machine when it is off. */
  mac?: string
  /** RDP and VNC: this PC's clipboard stays out of the remote desktop. */
  noClip?: boolean
  /** VPN to use when the server can't be reached directly. */
  vpnId?: string
  /** RDP only: fixed size "1920x1080". Missing = follows the window. */
  size?: string
  /** Serial: speed, format ("8N1") and flow control. The port (COM3) is in host. */
  baud?: number
  line?: string
  flow?: 'rts' | 'xon'
  /** FTP: missing = TLS if the server can do it, otherwise the user is asked. S3: none = http. */
  tls?: 'implicit' | 'none'
  region?: string
  bucket?: string
  /** Web page. */
  url?: string
}
export interface SshKey extends Base {
  type: 'key'
  name: string
  privateKey: string
  passphrase?: string
  /** The -cert.pub signed by a CA. This PC's file, if there is one (Settings.certFiles), comes first. */
  certificate?: string
  /** No certificate of its own: Plancia asks this step-ca for short-lived ones. The key was made for this only. */
  stepCa?: StepCa
  /** Of the step-ca provisioner. Missing = it is asked once until Plancia locks. */
  password?: string
}
export interface StepCa {
  url: string
  /** SHA-256 of the root CA. Empty = the address has a certificate this PC already trusts. */
  fingerprint: string
  provisioner: string
}
/**
 * A CA whose word is enough for the servers in hosts ("*.example.com, !db.example.com"). Old versions ignore this entry
 * and ask as usual.
 */
export interface HostCa extends Base {
  type: 'hostca'
  name: string
  publicKey: string
  hosts: string
  /** Only for this group and those inside it. Missing = all. */
  folder?: string
}
/** An accepted identity. The id says which session it belongs to (src-tauri/src/ident.rs). */
export interface HostKey extends Base {
  type: 'hostkey'
  fingerprint: string
}
export interface Tunnel extends Base {
  type: 'tunnel'
  name: string
  sessionId: string
  kind: 'locale' | 'remoto' | 'dinamico'
  listenPort: number
  host: string
  port: number
  auto: boolean
}
export interface Snippet extends Base {
  type: 'snippet'
  name: string
  folder: string
  command: string
}
/** Seal of a PC's AI log: the key and the point it had reached. */
export interface Seal extends Base {
  type: 'sigillo'
  key: string
  count: number
  last: string
  /** Line from which the signature is mandatory. */ from?: number
  /** Initial lines that aren't guaranteed. */ lost?: number
  /** The PC's name. */ pc?: string
}
/**
 * VPN profile: config contains the keys (Headscale: the one that encrypts the device's identity; password = access key)
 * and never goes out to the interface. split = internet outside the VPN (OpenVPN only).
 */
export interface Vpn extends Base {
  type: 'vpn'
  kind: 'wireguard' | 'openvpn' | 'headscale'
  name: string
  server: string
  config: string
  login?: boolean
  user?: string
  password?: string
  split?: boolean
  /** Never without a VPN, not even when the server already answers. */ always?: boolean
}
export interface VpnState {
  state: 'spenta' | 'apre' | 'accesa' | 'errore'
  message?: string
  uses: number
}
export type PublicVpn = Omit<Vpn, 'config' | 'password'> & { hasPassword: boolean; live: VpnState }
/** GitHub key used up to 0.3.0: no longer needed, it only stays in the vaults that have it. */
export interface UpdateToken extends Base {
  type: 'gettone'
  token: string
}
/**
 * Group of servers created by the user: needed to keep it even when it is empty. Membership is in Session.folder
 * ("Lavoro/Italia").
 */
export interface Group extends Base {
  type: 'gruppo'
  path: string
  /** Name of the colour (src/shared/colors.ts). Missing = that of the group that contains it. */ color?: string
}
export type Item = Group | Session | SshKey | HostCa | HostKey | Tunnel | Snippet | Seal | UpdateToken | Vpn
export interface Doc {
  items: Item[]
}

/** What the interface sees: no passwords and no keys. */
export type PublicSession = Omit<Session, 'password'> & { hasPassword: boolean }
export interface PublicKey {
  id: string
  name: string
  certificate: boolean
  stepCa?: StepCa | null
  /** Of the step-ca provisioner. */
  hasPassword: boolean
}

export interface TunnelState {
  state: 'spento' | 'apre' | 'attivo' | 'errore'
  message?: string
  connections: number
}
export type PublicTunnel = Tunnel & { live: TunnelState }
export interface MultiResult {
  run: string
  tabId: string
  state: 'corso' | 'fatto' | 'lungo' | 'errore'
  output: string
}

export interface UpdateState {
  state: 'spento' | 'cerca' | 'aggiornata' | 'disponibile' | 'scarica' | 'errore'
  version?: string
  notes?: string
  percent?: number
  message?: string
  at?: number
  /** When the latest version came out, written in the signed card: 2026-12-28. */ day?: string
}

export type Risk = 'lettura' | 'modifica' | 'pericoloso'
export interface Proposal {
  id: string
  tabId: string
  tabName: string
  client: string
  command: string
  reason: string
  rollback: string
  risk: Risk
  at: number
  /** Prompt of the terminal it would run in, or user@server to open. */
  place?: string
  /** The AI is asking to open this saved session, not to run a command. */
  open?: string
}
export interface AuditRow {
  at: string
  client: string
  host: string
  action: string
  command?: string
  reason?: string
  risk?: string
  rollback?: string
  outcome?: string
  prev: string
  hash: string
  mac?: string
}
/** A vault of this PC. */
export interface VaultEntry {
  /** Empty = the first one. */ id: string
  name: string
  /** Name of the colour (src/shared/colors.ts). */ color: string
  /** The one of this window. */ me: boolean
  open: boolean
}
export interface Settings {
  lang: 'auto' | 'it' | 'en' | 'de'
  syncFile: string
  /** Files of other vaults that aren't offered again. */
  syncNo?: { file: string; salt: string }[]
  lockMinutes: number
  theme: 'scuro' | 'chiaro'
  fontSize: number
  /** Copying and pasting in the terminal as in MobaXterm, in Windows or in Linux: see src/ui/termkeys.ts. */
  terminalKeys: 'mobaxterm' | 'windows' | 'linux'
  claudeCmd: string
  codexCmd: string
  aiDir: string
  shell: string
  backupOnEdit: boolean
  /** What was copied in another vault is pasted in this one without asking. */
  pasteFromVaults?: boolean
  /** Remote desktops in a window of their own (default) or in a tab. */
  rdpTabs?: boolean
  /** Bar and dashboard with the status of the SSH servers. Missing = on. */
  monitor?: boolean
  /** Experimental post-quantum methods. The established ones are always on. */
  pqc?: boolean
  /** The AI programs outside Plancia can connect (`plancia mcp`). */
  mcp?: boolean
  mcpPermissions?: { list: boolean; terminal: boolean; status: boolean }
  /** Position and screens of the last time, per session: valid only on this PC. */
  desks?: Record<string, { bounds?: { x: number; y: number; width: number; height: number }; full?: number[] | null }>
  /** Certificate file of each key, by its id: valid only on this PC, read again at every connection. */
  certFiles?: Record<string, string>
}
