/** The entrance: creating the archive, unlocking it, taking the one on a drive. */
import { useEffect, useRef, useState } from 'preact/hooks'
import { LANGS, tr } from '../shared/i18n'
import { Icon, Logo } from './icons'
import { attempt, call, lock, useUi } from './lib'
import { GateVaults, useVault } from './vaults'

/** The drives installed on this PC, with the place of Plancia's vault and whether it is already there. */
interface Drive {
  name: string
  file: string
  here: boolean
  /** Other vaults in the same place, by the name of their folder. Only for a vault that is still empty. */
  more: { name: string; file: string }[]
}
export function useDrives() {
  const [l, setL] = useState<Drive[]>([]),
    s = useUi().app!.settings
  useEffect(() => {
    void call<Drive[]>('drives').then(setL, () => {})
    // After a file was refused another place is offered.
  }, [s.syncFile, JSON.stringify(s.syncNo)])
  return l
}

export function Gate() {
  const { app } = useUi(),
    fresh = app!.status === 'nuovo',
    vault = useVault(),
    [mode, setMode] = useState<'crea' | 'apri'>('crea'),
    [a, setA] = useState(''),
    [b, setB] = useState(''),
    [err, setErr] = useState(''),
    [busy, setBusy] = useState(false)
  const drives = useDrives().flatMap(d => [
      ...(d.here ? [{ label: tr`Apri da ${d.name}`, file: d.file }] : []),
      ...d.more.map(m => ({ label: tr`Apri da ${d.name}: ${m.name}`, file: m.file })),
    ]),
    creating = fresh && mode === 'crea',
    first = useRef<HTMLInputElement>(null)
  // As soon as the window is in front the password can already be typed.
  useEffect(() => {
    const f = () => {
      const e = document.activeElement
      if (!e || e === document.body || e.closest('[inert]')) first.current?.focus()
    }
    f()
    window.addEventListener('focus', f)
    return () => window.removeEventListener('focus', f)
  }, [])
  const hello = !fresh && app!.hello === 'acceso',
    tried = useRef(false),
    byHello = async () => {
      tried.current = true
      setErr('')
      setBusy(true)
      try {
        await call('helloUnlock')
      } catch (x: any) {
        if (x.message !== tr`Annullato`) setErr(x.message)
      }
      setBusy(false)
    }
  // At the start Windows' request appears by itself, but if Plancia started with the PC it waits until it is opened.
  // After a lock it waits for someone to come back to the PC; after a manual lock only the button asks for it.
  useEffect(() => {
    if (!hello || location.hash) return
    const f = () => {
      if (!tried.current) void byHello()
    }
    if (lock.first && !app!.quiet) return f()
    if (lock.hand) return
    const l = ['focus', 'pointermove']
    l.forEach(e => window.addEventListener(e, f))
    return () => l.forEach(e => window.removeEventListener(e, f))
  }, [hello])
  useEffect(
    () => () => {
      lock.first = lock.hand = false
    },
    [],
  )
  const go = async (e: Event, file = '') => {
    e.preventDefault()
    setErr('')
    if (creating && a !== b) return setErr(tr`Le due password non coincidono`)
    setBusy(true)
    lock.half = false
    try {
      await call(!fresh ? 'unlock' : mode === 'crea' ? 'create' : 'adopt', a, file)
    } catch (x: any) {
      setErr(x.message)
    }
    setBusy(false)
  }
  return (
    <div class="gate">
      <form onSubmit={go}>
        <Logo s={56} />
        <h1>
          {vault
            ? fresh
              ? tr`Nuovo archivio: ${vault.name}`
              : tr`${vault.name} è bloccato`
            : fresh
              ? tr`Benvenuto in Plancia`
              : tr`Plancia è bloccata`}
        </h1>
        <p>
          {creating
            ? tr`Scegli la password principale. Protegge server, password e chiavi. Se la perdi non posso recuperarli.`
            : fresh
              ? tr`Scrivi la password principale che usi già, poi scegli il file archivio.plancia nel tuo drive.`
              : tr`Le sessioni aperte sono ancora collegate.`}
        </p>
        <input
          type="password"
          ref={first}
          placeholder={tr`Password principale`}
          aria-label={tr`Password principale`}
          value={a}
          onInput={e => {
            setA(e.currentTarget.value)
            lock.half = !!e.currentTarget.value
          }}
        />
        {creating && (
          <input
            type="password"
            placeholder={tr`Ripeti la password`}
            aria-label={tr`Ripeti la password`}
            value={b}
            onInput={e => setB(e.currentTarget.value)}
          />
        )}
        {err && <p class="err">{err}</p>}
        <button class="btn main big" disabled={busy || !a || (creating && a.length < 10)}>
          {busy ? tr`Un momento…` : creating ? tr`Crea archivio` : fresh ? tr`Scegli il file e apri` : tr`Sblocca`}
        </button>
        {hello && (
          <button type="button" class="btn big" disabled={busy} onClick={() => void byHello()}>
            <Icon n="finger" />
            {tr`Usa Windows Hello`}
          </button>
        )}
        {app!.hello === 'scaduto' && !fresh && (
          <small>{tr`Questa volta serve la password: te la chiedo ogni 30 giorni, così non la dimentichi`}</small>
        )}
        {fresh &&
          !creating &&
          drives.map(d => (
            <button
              type="button"
              class="btn big"
              title={d.file}
              disabled={busy || !a}
              onClick={e => void go(e, d.file)}
            >
              <Icon n="cloud" />
              {d.label}
            </button>
          ))}
        {creating && a.length > 0 && a.length < 10 && <small>{tr`Almeno 10 caratteri`}</small>}
        {fresh && (
          <button
            type="button"
            class="link"
            onClick={() => {
              setMode(mode === 'crea' ? 'apri' : 'crea')
              setErr('')
            }}
          >
            {mode === 'crea' ? tr`Ho già un archivio` : tr`Crea un archivio nuovo`}
          </button>
        )}
        {/* Only in the main window: the desktops' windows can't change the settings. */}
        {!location.hash && (
          <label class="gate-lang">
            <Icon n="globe" s={15} />
            {tr`Lingua`}
            <select
              aria-label={tr`Lingua`}
              value={app!.settings.lang}
              onChange={e => {
                const language = e.currentTarget.value
                void attempt(() => call('lang', language))
              }}
            >
              <option value="auto">{tr`Automatica`}</option>
              {LANGS.map(([code, name]) => (
                <option value={code}>{name}</option>
              ))}
            </select>
          </label>
        )}
      </form>
      {/* The desktops' windows belong to this vault: from there no other is opened. */}
      {!location.hash && <GateVaults />}
    </div>
  )
}
