/** The vaults of this PC: which one this window is, the others, their names and colours. */
import { useEffect, useRef, useState } from 'preact/hooks'
import { type ColorName, COLORS } from '../shared/colors'
import { tr } from '../shared/i18n'
import type { VaultEntry } from '../shared/types'
import { Field, Modal } from './dialogs'
import { Icon } from './icons'
import { attempt, call, set, tinted, useUi } from './lib'
import { Hues } from './session'

const hue = (v: VaultEntry) => COLORS[v.color as ColorName] as string | undefined
const Spot = ({ v }: { v: VaultEntry }) => <i class="vault-spot" style={tinted(hue(v))} />

/** With one vault its name says nothing: it appears with the second. */
export function useVault(): VaultEntry | undefined {
  const l = useUi().app!.vaults
  return l.length > 1 ? l.find(v => v.me) : undefined
}
export function VaultName() {
  const v = useVault()
  return v ? (
    <span class="vault-name" title={tr`Archivio di questa finestra` + ': ' + v.name}>
      <Spot v={v} />
      <span>{v.name}</span>
    </span>
  ) : null
}

const openVault = (v: VaultEntry) => attempt(() => call('vaultOpen', v.id))

/** On the lock screen: a small folder in the corner, with the other vaults. */
export function GateVaults() {
  const { app } = useUi(),
    others = app!.vaults.filter(v => !v.me),
    [open, setOpen] = useState(false),
    box = useRef<HTMLDivElement>(null),
    button = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (!open) return
    const out = (e: Event) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false)
    }
    // Also when the keyboard goes on to the rest of the page.
    const l = ['mousedown', 'focusin']
    l.forEach(e => window.addEventListener(e, out))
    return () => l.forEach(e => window.removeEventListener(e, out))
  }, [open])
  if (!others.length) return null
  return (
    <div
      class="gate-vaults"
      ref={box}
      onKeyDown={e => {
        if (e.key !== 'Escape' || !open) return
        setOpen(false)
        button.current?.focus()
      }}
    >
      <button
        type="button"
        class="ib"
        ref={button}
        title={tr`Altri archivi`}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Icon n="folder" s={17} />
      </button>
      {/* After the button, so that Tab leads into it; on the screen it is above. */}
      {open && (
        <div class="vault-list" role="group" aria-label={tr`Altri archivi`}>
          {others.map(v => (
            <button
              type="button"
              onClick={() => {
                setOpen(false)
                void openVault(v)
              }}
            >
              <Spot v={v} />
              <span>{v.name}</span>
              {v.open && <small>{tr`già aperto`}</small>}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

/** In the settings. */
export function VaultSettings() {
  const { app } = useUi(),
    l = app!.vaults
  return (
    <>
      <h3>{tr`Archivi`}</h3>
      {l.length > 1 &&
        l.map(v => (
          <div class="set vault-row">
            <div>
              <b>
                <Spot v={v} />
                {v.name}
              </b>
              <p>{v.me ? tr`Questa finestra` : v.open ? tr`Aperto in un'altra finestra` : tr`Chiuso`}</p>
            </div>
            <div class="inline">
              <button
                class="btn"
                aria-label={tr`Modifica` + ' ' + v.name}
                onClick={() => set({ modal: { type: 'vault', vault: v } })}
              >{tr`Modifica`}</button>
              {!v.me && (
                <button
                  class="btn main"
                  aria-label={(v.open ? tr`Mostra` : tr`Apri`) + ' ' + v.name}
                  onClick={() => openVault(v)}
                >
                  {v.open ? tr`Mostra` : tr`Apri`}
                </button>
              )}
            </div>
          </div>
        ))}
      <div class="set">
        <div>
          <b>{tr`Un altro archivio`}</b>
          <p>{tr`Per esempio Lavoro e Privato. Ognuno ha la sua password, la sua finestra e il suo file sul drive: restano separati e possono stare aperti insieme.`}</p>
        </div>
        <button class="btn" onClick={() => set({ modal: { type: 'vault' } })}>{tr`Aggiungi`}</button>
      </div>
    </>
  )
}

export function VaultEditor({ vault: v }: { vault?: VaultEntry }) {
  const [name, setName] = useState(v?.name ?? ''),
    [color, setColor] = useState(v?.color ?? ''),
    [err, setErr] = useState(''),
    [busy, setBusy] = useState(false),
    // It may be closed while this is on the screen.
    open = useUi().app!.vaults.find(x => x.id === v?.id)?.open,
    back = () => set({ modal: { type: 'settings' } })
  const save = async () => {
    if (busy) return
    setBusy(true)
    try {
      await (v ? call('vaultEdit', v.id, name, color) : call('vaultAdd', name, color))
      back()
    } catch (e: any) {
      setErr(e.message)
      setBusy(false)
    }
  }
  return (
    <Modal
      title={v ? tr`Modifica archivio` : tr`Nuovo archivio`}
      icon="folder"
      onClose={back}
      foot={
        <>
          {/* The first one is the program's own folder: it can't be taken away. */}
          {v && !v.me && v.id && (
            <button
              class="btn ghost red-t"
              disabled={open}
              title={open ? tr`Prima chiudi questo archivio` : undefined}
              onClick={() =>
                attempt(async () => {
                  await call('vaultRemove', v.id)
                  back()
                })
              }
            >{tr`Togli dall'elenco`}</button>
          )}
          <span class="grow" />
          <button class="btn main" disabled={busy || !name.trim()} onClick={save}>
            {v ? tr`Salva` : tr`Aggiungi e apri`}
          </button>
        </>
      }
    >
      <Field label={tr`Nome`}>
        <input
          autoFocus
          maxLength={40}
          placeholder={tr`es. Lavoro, Privato`}
          value={name}
          onInput={e => setName(e.currentTarget.value)}
          onKeyDown={e => {
            if (e.key === 'Enter' && name.trim()) void save()
          }}
        />
      </Field>
      <div class="field">
        <span>{tr`Colore`}</span>
        <Hues value={color} onPick={setColor} />
        <small>{tr`Nome e colore si leggono anche con Plancia bloccata. Il nome può diventare quello di una cartella nel tuo drive.`}</small>
      </div>
      {!v && (
        <p class="muted">{tr`Si apre una finestra nuova: lì scegli se creare l'archivio o aprire il file di uno che hai già.`}</p>
      )}
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
