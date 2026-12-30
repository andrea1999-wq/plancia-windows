export interface Base { id: string; type: string; updatedAt: number; deleted?: boolean }
export interface Session extends Base {
  type: 'session'; kind: 'ssh' | 'sftp' | 'mosh' | 'rdp' | 'vnc' | 'xdmcp' | 'telnet' | 'rsh' | 'seriale' | 'wsl' | 'ftp' | 's3' | 'browser'; name: string; folder: string
  host: string; port: number; user: string; domain?: string
  auth: 'password' | 'key' | 'agent'
  password?: string; keyId?: string; jumpId?: string; notes?: string
  /** Permette cifrature superate: solo per apparati che non ne hanno altre. */
  legacy?: boolean
  x11?: boolean; x11Clipboard?: boolean
  /** SSH: il terminale vive dentro tmux e si riprende se cade la linea. */
  tmux?: boolean
  /** Indirizzo della scheda di rete, per accendere la macchina da spenta. */
  mac?: string
  /** RDP e VNC: gli appunti di questo PC restano fuori dal desktop remoto. */
  noClip?: boolean
  /** VPN da usare quando il server non si raggiunge direttamente. */
  vpnId?: string
  /** Solo RDP: misura fissa "1920x1080". Assente = segue la finestra. */
  size?: string
  /** Seriale: velocità, formato ("8N1") e controllo di flusso. La porta (COM3) sta in host. */
  baud?: number; line?: string; flow?: 'rts' | 'xon'
  /** FTP: assente = TLS se il server lo sa fare, altrimenti chiede. S3: none = http. */
  tls?: 'implicit' | 'none'
  region?: string; bucket?: string
  /** Pagina web. */
  url?: string
}
export interface SshKey extends Base { type: 'key'; name: string; privateKey: string; passphrase?: string }
/** Identità accettata. L'id dice di quale sessione è (src/shared/identita.ts). */
export interface HostKey extends Base { type: 'hostkey'; fingerprint: string }
export interface Tunnel extends Base { type: 'tunnel'; name: string; sessionId: string; kind: 'locale' | 'remoto' | 'dinamico'; listenPort: number; host: string; port: number; auto: boolean }
export interface Snippet extends Base { type: 'snippet'; name: string; folder: string; command: string }
/** Sigillo del registro AI di un PC: la chiave e il punto a cui era arrivato. */
export interface Seal extends Base { type: 'sigillo'; key: string; count: number; last: string; /** Riga da cui la firma è obbligatoria. */ from?: number; /** Righe iniziali non garantite. */ lost?: number; /** Nome del PC. */ pc?: string }
/** Profilo VPN: config contiene le chiavi (Headscale: quella che cifra l'identità del dispositivo; password = chiave di accesso) e non esce mai verso l'interfaccia. split = internet fuori dalla VPN (solo OpenVPN). */
export interface Vpn extends Base { type: 'vpn'; kind: 'wireguard' | 'openvpn' | 'headscale'; name: string; server: string; config: string; login?: boolean; user?: string; password?: string; split?: boolean; /** Mai senza VPN, nemmeno quando il server risponde già. */ always?: boolean }
export interface VpnState { state: 'spenta' | 'apre' | 'accesa' | 'errore'; message?: string; uses: number }
export type PublicVpn = Omit<Vpn, 'config' | 'password'> & { hasPassword: boolean; live: VpnState }
/** Chiave GitHub usata fino alla 0.3.0: non serve più, resta solo negli archivi che ce l'hanno. */
export interface UpdateToken extends Base { type: 'gettone'; token: string }
/** Gruppo di server creato dall'utente: serve per tenerlo anche quando è vuoto. L'appartenenza sta in Session.folder ("Lavoro/Italia"). */
export interface Group extends Base { type: 'gruppo'; path: string; /** Nome del colore (src/shared/colors.ts). Assente = quello del gruppo che lo contiene. */ color?: string }
export type Item = Group | Session | SshKey | HostKey | Tunnel | Snippet | Seal | UpdateToken | Vpn
export interface Doc { items: Item[] }

/** Quello che l'interfaccia vede: niente password né chiavi. */
export type PublicSession = Omit<Session, 'password'> & { hasPassword: boolean }
export interface PublicKey { id: string; name: string }

export interface TunnelState { state: 'spento' | 'apre' | 'attivo' | 'errore'; message?: string; connections: number }
export type PublicTunnel = Tunnel & { live: TunnelState }
export interface MultiResult { run: string; tabId: string; state: 'corso' | 'fatto' | 'lungo' | 'errore'; output: string }

export interface UpdateState { state: 'spento' | 'cerca' | 'aggiornata' | 'disponibile' | 'scarica' | 'errore'; version?: string; notes?: string; percent?: number; message?: string; at?: number; /** Quando è uscita l'ultima versione, scritto nella scheda firmata: 2026-12-28. */ day?: string }

export type Risk = 'lettura' | 'modifica' | 'pericoloso'
export interface Proposal {
  id: string; tabId: string; tabName: string; client: string
  command: string; reason: string; rollback: string; risk: Risk; at: number
  /** Prompt del terminale dove partirebbe, o utente@server da aprire. */
  place?: string
  /** L'AI chiede di aprire questa sessione salvata, non di eseguire un comando. */
  open?: string
}
export interface AuditRow {
  at: string; client: string; host: string; action: string
  command?: string; reason?: string; risk?: string; rollback?: string; outcome?: string
  prev: string; hash: string; mac?: string
}
export interface Settings {
  lang: 'auto' | 'it' | 'en' | 'de'; syncFile: string; lockMinutes: number; theme: 'scuro' | 'chiaro'; fontSize: number
  claudeCmd: string; codexCmd: string; aiDir: string; shell: string; backupOnEdit: boolean
  /** Desktop remoti in una finestra propria (predefinito) o in una scheda. */
  rdpTabs?: boolean
  /** Barra e dashboard con lo stato dei server SSH. Assente = accesa. */
  monitor?: boolean
  /** I programmi AI fuori da Plancia possono collegarsi (`plancia mcp`). */
  mcp?: boolean
  mcpPermissions?: { list: boolean; terminal: boolean; status: boolean }
  /** Posizione e schermi dell'ultima volta, per sessione: valgono solo su questo PC. */
  desks?: Record<string, { bounds?: { x: number; y: number; width: number; height: number }; full?: number[] | null }>
}
