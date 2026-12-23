import { createHash } from 'node:crypto'
import type { Duplex } from 'node:stream'
import * as os from 'node:os'
import { Client, ClientChannel, ConnectConfig, SFTPWrapper, utils } from 'ssh2'
import type { HostKey, Session, SshKey } from '../shared/types'
import type { Store } from './store'
import type { Vpns, VpnUse } from './vpn'
import { tr } from '../shared/i18n'

const { SUPPORTED_CIPHER } = require('ssh2/lib/protocol/constants.js') as { SUPPORTED_CIPHER: string[] }
/** Di norma niente SHA-1. Con "legacy" si aggiungono in fondo le cifrature degli apparati vecchi. */
const algorithms = (legacy?: boolean): any => legacy
  ? { kex: { append: ['diffie-hellman-group-exchange-sha1', 'diffie-hellman-group14-sha1', 'diffie-hellman-group1-sha1'] }, cipher: { append: ['aes256-cbc', 'aes192-cbc', 'aes128-cbc', '3des-cbc'].filter(c => SUPPORTED_CIPHER.includes(c)) } }
  : { serverHostKey: { remove: ['ssh-rsa'] }, hmac: { remove: ['hmac-sha1', 'hmac-sha1-etm@openssh.com'] } }

export type Ask = (q: { title: string; text?: string; danger?: boolean; fields?: { label: string; secret: boolean }[]; ok: string }) => Promise<string[] | null>

/** Verifica l'identità del server al primo accesso e la blocca per i successivi (SSH e RDP). */
export async function trust(store: Store, ask: Ask, id: string, label: string, fingerprint: string, what: string): Promise<boolean> {
  const known = store.get<HostKey>(id)
  if (known?.fingerprint === fingerprint) return true
  const ok = await ask(known ? {
    title: tr`ATTENZIONE: ${what} di ${label} è cambiata`, danger: true, ok: tr`Accetta la nuova identità`,
    text: tr`Prima: ${known.fingerprint}\nAdesso: ${fingerprint}\n\nÈ normale se il server è stato reinstallato o il certificato rinnovato. Altrimenti qualcuno potrebbe essersi messo in mezzo: annulla e controlla.`,
  } : { title: tr`Prima connessione a ${label}`, ok: tr`Mi fido, continua`, text: tr`${what[0].toUpperCase() + what.slice(1)}:\n${fingerprint}\n\nSe puoi, confrontala con quella del server.` })
  if (!ok) return false
  if (store.status === 'aperto') await store.put({ id, type: 'hostkey', updatedAt: 0, fingerprint })
  return true
}

export class SshLink {
  client = new Client(); private hops: Client[] = []; private _sftp?: Promise<SFTPWrapper>
  closed = false; static vpns?: Vpns; private vpn?: VpnUse
  private constructor() { }

  static async open(store: Store, ask: Ask, s: Session, log: (t: string) => void, vpnId?: string): Promise<SshLink> {
    const chain: Session[] = [s]
    while (chain[0].jumpId) {
      const j = store.get<Session>(chain[0].jumpId)
      if (!j || j.kind !== 'ssh') throw new Error(tr`Il server ponte di "${chain[0].name}" non esiste più`)
      if (chain.includes(j) || chain.length > 5) throw new Error(tr`I server ponte formano un giro infinito`)
      chain.unshift(j)
    }
    const link = new SshLink(); let sock: Duplex | undefined
    try {
      // La VPN serve per il primo salto: il resto passa dentro la catena SSH.
      const via = chain[0].vpnId ?? s.vpnId ?? vpnId
      if (via && SshLink.vpns) { log(tr`Accendo la VPN…`); link.vpn = await SshLink.vpns.use(via, ask); if (link.vpn.dial) sock = await link.vpn.dial(chain[0].host, chain[0].port) }
      for (const [i, hop] of chain.entries()) {
        const c = i === chain.length - 1 ? link.client : new Client()
        if (c !== link.client) link.hops.push(c)
        log(`${i ? '↳ ' : ''}${hop.user ? hop.user + '@' : ''}${hop.host}:${hop.port}`)
        await connect(c, store, ask, hop, sock)
        const next = chain[i + 1]
        if (next) sock = await forward(c, next.host, next.port)
      }
    } catch (e) { link.close(); throw e }
    link.client.on('close', () => { link.closed = true; link.hops.forEach(h => h.end()); link.vpn?.release() })
    link.client.on('error', () => { })
    return link
  }
  shell(cols: number, rows: number, extra: object = {}): Promise<ClientChannel> {
    return new Promise((ok, no) => this.client.shell({ term: 'xterm-256color', cols, rows }, extra, (e, ch) => e ? no(e) : ok(ch)))
  }
  sftp(): Promise<SFTPWrapper> {
    return this._sftp ??= new Promise<SFTPWrapper>((ok, no) => this.client.sftp((e, s) => {
      if (e) { this._sftp = undefined; return no(e) }
      s.on('close', () => { this._sftp = undefined }); s.on('error', () => { }); ok(s)
    }))
  }
  forward(host: string, port: number) { return forward(this.client, host, port) }
  close() { this.closed = true; this.client.end(); this.hops.reverse().forEach(h => h.end()); this.vpn?.release() }
}

const forward = (c: Client, host: string, port: number) => new Promise<Duplex>((ok, no) =>
  c.forwardOut('127.0.0.1', 0, host, port, (e, ch) => e ? no(new Error(tr`Il server non raggiunge ${host}:${port} (${e.message})`)) : ok(ch)))

async function connect(c: Client, store: Store, ask: Ask, s: Session, sock?: Duplex) {
  const label = `${s.host}:${s.port}`
  let user = s.user
  if (!user) { const a = await ask({ title: tr`Utente per ${s.name}`, fields: [{ label: tr`Utente`, secret: false }], ok: tr`Continua` }); if (!a?.[0]) throw new Error(tr`Annullato`); user = a[0] }
  const cfg: ConnectConfig = {
    host: s.host, port: s.port, sock: sock as any, username: user, readyTimeout: 90000, keepaliveInterval: 20000, keepaliveCountMax: 4, tryKeyboard: true, algorithms: algorithms(s.legacy),
    hostVerifier: (key: Buffer, cb: (ok: boolean) => void) => {
      const fp = 'SHA256:' + createHash('sha256').update(key).digest('base64').replace(/=+$/, '')
      trust(store, ask, `hk:${label}`, label, fp, tr`la chiave SSH`).then(cb, () => cb(false))
    },
  }
  let password = s.password, cancelled = false
  const askPassword = async () => {
    const a = await ask({ title: tr`Password per ${user}@${s.host}`, fields: [{ label: tr`Password`, secret: true }], ok: tr`Accedi` })
    if (!a) { cancelled = true; return undefined }
    return a[0]
  }
  const methods: any[] = []
  if (s.auth === 'key') {
    const k = store.get<SshKey>(s.keyId); if (!k) throw new Error(tr`La chiave SSH scelta non esiste più: modificala nella sessione`)
    let phrase = k.passphrase, parsed: any = utils.parseKey(k.privateKey, phrase)
    if (parsed instanceof Error && /encrypted|passphrase|decrypt/i.test(parsed.message)) {
      const a = await ask({ title: tr`Passphrase della chiave ${k.name}`, fields: [{ label: tr`Passphrase`, secret: true }], ok: tr`Sblocca` }); if (!a) throw new Error(tr`Annullato`)
      phrase = a[0]; parsed = utils.parseKey(k.privateKey, phrase)
    }
    if (parsed instanceof Error) throw new Error(tr`Chiave "${k.name}" non leggibile: ${parsed.message}`)
    methods.push({ type: 'publickey', username: user, key: k.privateKey, passphrase: phrase })
  } else if (s.auth === 'agent') {
    const agent = os.platform() === 'win32' ? '\\\\.\\pipe\\openssh-ssh-agent' : process.env.SSH_AUTH_SOCK
    if (!agent) throw new Error(tr`Agente SSH non attivo`)
    cfg.agent = agent; methods.push({ type: 'agent', username: user, agent })
  }
  let tries = 0, kbdSaved = false
  cfg.authHandler = ((left: string[] | null, _partial: boolean, next: (m: any) => void) => {
    if (cancelled) return next(false)
    if (methods.length) return next(methods.shift())
    if (left === null) return next({ type: 'none', username: user })
    const pw = left.includes('password'), kbd = left.includes('keyboard-interactive')
    if (tries++ >= 4) return next(false)
    if (pw && password !== undefined) { const p = password; password = undefined; return next({ type: 'password', username: user, password: p }) }
    // Dopo una chiave accettata a metà (2FA) o senza "password" si passa alle domande del server.
    if (kbd && (!pw || tries > 1 && s.auth !== 'password')) return next({
      type: 'keyboard-interactive', username: user,
      prompt: async (name: string, instr: string, _l: string, prompts: { prompt: string; echo?: boolean }[], finish: (a: string[]) => void) => {
        if (!prompts.length) return finish([])
        if (prompts.length === 1 && !kbdSaved && s.password && /pass|kennwort/i.test(prompts[0].prompt)) { kbdSaved = true; return finish([s.password]) }
        const a = await ask({ title: name || tr`Accesso a ${s.host}`, text: instr || undefined, fields: prompts.map(p => ({ label: p.prompt.replace(/:\s*$/, ''), secret: !p.echo })), ok: tr`Accedi` })
        if (!a) cancelled = true
        finish(a ?? prompts.map(() => ''))
      },
    })
    if (pw) return void askPassword().then(p => p === undefined ? next(false) : next({ type: 'password', username: user, password: p }))
    next(false)
  }) as any
  await new Promise<void>((ok, no) => {
    const fail = (e: any) => no(new Error(cancelled ? tr`Annullato` : explain(e, label)))
    c.once('ready', () => { c.off('error', fail); ok() }); c.once('error', fail); c.once('close', () => fail(new Error(tr`Connessione chiusa dal server`)))
    c.connect(cfg)
  })
}

export function explain(e: any, label: string): string {
  const m = String(e?.message ?? e)
  if (e?.code === 'ECONNREFUSED') return tr`${label} rifiuta la connessione: servizio spento o porta sbagliata`
  if (e?.code === 'ENOTFOUND' || e?.code === 'EAI_AGAIN') return tr`Nome non trovato: ${label}`
  if (e?.code === 'ETIMEDOUT' || e?.code === 'EHOSTUNREACH' || e?.code === 'ENETUNREACH' || /Timed out/.test(m)) return tr`${label} non risponde: controlla rete o VPN`
  if (/All configured authentication methods failed/.test(m)) return tr`Accesso rifiutato da ${label}: controlla utente, password o chiave`
  if (/no matching/i.test(m)) return tr`${label} usa solo cifrature superate. Se è un apparato vecchio, attiva "Permetti cifrature vecchie" nella sessione`
  if (/verification failed|Host denied/i.test(m)) return tr`Identità di ${label} non accettata`
  return m
}
