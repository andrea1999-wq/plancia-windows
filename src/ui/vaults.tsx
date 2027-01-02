/** The vaults of this PC: which one this window is, the others, their names and colours. */
import type { ComponentChildren } from 'preact'
import { useEffect, useRef, useState } from 'preact/hooks'
import { type ColorName, tintOf } from '../shared/colors'
import { tr } from '../shared/i18n'
import type { VaultEntry } from '../shared/types'
import { close, Field, Modal } from './dialogs'
import { Icon } from './icons'
import { attempt, call, set, tinted, useUi } from './lib'
import { Hues } from './session'

const hue = (v: VaultEntry) => tintOf(v.color)
const Spot = ({ v }: { v: VaultEntry }) => <i class="vault-spot" style={tinted(hue(v))} />

/** With one vault its name says nothing: it appears with the second. */
export function useVault(): VaultEntry | undefined {
  const l = useUi().app?.vaults ?? []
  return l.length > 1 ? l.find(v => v.me) : undefined
}
/** The colour of this window, along the top edge: two windows can be told apart at a glance. */
export function useVaultHue() {
  const v = useVault()
  return v && tinted(hue(v))
}

/**
 * Until the other window is in front, what is typed may already be meant for it, its password above all: here it would
 * end up in a server's terminal. If that window never comes, a click gives the keyboard back. Returns how to end it.
 */
function silence() {
  const began = Date.now(),
    keys = ['keydown', 'keypress', 'beforeinput', 'paste'],
    stop = (e: Event) => {
      e.preventDefault()
      e.stopImmediatePropagation()
    },
    // The second half of a double click is no click here.
    click = (e: MouseEvent) => (e.detail > 1 || Date.now() - began < 600 ? stop(e) : end()),
    away = () => {
      left = Date.now()
      clearTimeout(timer)
    },
    // On the way to the other window this one can get the keyboard back for a moment.
    here = () => {
      if (Date.now() - left > 300) end()
      else timer = window.setTimeout(end, 250)
    },
    end = () => {
      clearTimeout(timer)
      keys.forEach(k => window.removeEventListener(k, stop, true))
      window.removeEventListener('mousedown', click, true)
      window.removeEventListener('blur', away)
      window.removeEventListener('focus', here)
    }
  let left = began,
    timer = 0
  keys.forEach(k => window.addEventListener(k, stop, true))
  window.addEventListener('mousedown', click, true)
  window.addEventListener('blur', away)
  window.addEventListener('focus', here)
  return end
}
let silent = () => {}
const openVault = (v: VaultEntry) =>
  attempt(async () => {
    silent()
    const end = (silent = silence())
    try {
      await call('vaultOpen', v.id)
    } catch (e) {
      end()
      throw e
    }
  })

/** A button that opens the list of the vaults. `children` is what is written on it. */
function VaultMenu({ kind, title, children }: { kind: 'corner' | 'name'; title: string; children: ComponentChildren }) {
  const { app } = useUi(),
    others = app!.vaults.filter(v => !v.me),
    [open, setOpen] = useState(false),
    box = useRef<HTMLDivElement>(null),
    button = useRef<HTMLButtonElement>(null),
    // Where the keyboard was: whoever comes back to this window goes on typing there.
    was = useRef<Element | null>(null),
    back = () => {
      setOpen(false)
      const e = was.current
      ;(e?.isConnected && e !== document.body ? (e as HTMLElement) : button.current)?.focus()
    }
  useEffect(() => {
    if (!open) return
    const inside = (n: EventTarget | null) => !!box.current?.contains(n as Node)
    const press = (e: Event) => {
      if (!inside(e.target)) setOpen(false)
    }
    // On the whole window: after the last entry the keyboard is no longer in here.
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Tab')
        setTimeout(() => {
          if (!inside(document.activeElement)) setOpen(false)
        })
      if (e.key !== 'Escape') return
      e.stopPropagation()
      // Otherwise the terminal, which has the keyboard again, would get this key too.
      e.preventDefault()
      back()
    }
    window.addEventListener('mousedown', press)
    window.addEventListener('keydown', key, true)
    return () => {
      window.removeEventListener('mousedown', press)
      window.removeEventListener('keydown', key, true)
    }
  }, [open])
  if (!others.length) return null
  const pick = (f: () => void) => () => {
    back()
    f()
  }
  return (
    <div class={'vault-menu ' + kind} ref={box}>
      <button
        type="button"
        class={kind === 'name' ? 'vault-name' : 'ib'}
        ref={button}
        title={title}
        aria-expanded={open}
        // The mouse takes the keyboard away before the click.
        onMouseDown={() => {
          if (!open) was.current = document.activeElement
        }}
        onClick={e => {
          if (open) return back()
          if (!e.detail) was.current = button.current
          setOpen(true)
        }}
      >
        {children}
      </button>
      {/* After the button, so that Tab leads into it. */}
      {open && (
        <div class="vault-list" role="group" aria-label={tr`Altri archivi`}>
          {others.map(v => (
            <button type="button" onClick={pick(() => void openVault(v))}>
              <Spot v={v} />
              <span>{v.name}</span>
              {v.open && <small>{tr`già aperto`}</small>}
            </button>
          ))}
          {/* On the lock screen the settings are closed. */}
          {app!.status === 'aperto' && (
            <button type="button" class="more" onClick={pick(() => set({ modal: { type: 'settings', vaults: true } }))}>
              <Icon n="gear" s={14} />
              <span>{tr`Gestisci gli archivi`}</span>
            </button>
          )}
        </div>
      )}
    </div>
  )
}
/** In the bar on top: which vault this is, and the way to the others. */
export function VaultName() {
  const v = useVault(),
    open = useUi().app!.status === 'aperto'
  return v ? (
    <VaultMenu kind="name" title={tr`Archivio di questa finestra` + ': ' + v.name}>
      <Spot v={v} />
      <span>{v.name}</span>
      {/* On the lock screen the way to the others is the folder in the corner. */}
      {open && <Icon n="chevron" s={12} />}
    </VaultMenu>
  ) : null
}
/** On the lock screen, small in the corner: the other vaults, and one more. */
export const GateVaults = () => (
  <div class="gate-vaults">
    {useUi().app!.status === 'bloccato' && (
      <button
        type="button"
        class="ib"
        title={tr`Nuovo archivio`}
        onClick={() => set({ modal: { type: 'vault', gate: true } })}
      >
        <Icon n="folderPlus" s={17} />
      </button>
    )}
    <VaultMenu kind="corner" title={tr`Altri archivi`}>
      <Icon n="folder" s={17} />
    </VaultMenu>
  </div>
)
/** For the quick search. */
export const vaultActions = (l: VaultEntry[]) =>
  l
    .filter(v => !v.me)
    .map(v => ({
      hue: hue(v),
      icon: 'folder',
      label: tr`Passa a ${v.name}`,
      sub: v.open ? tr`Archivio aperto in un'altra finestra` : tr`Apre l'archivio in una finestra sua`,
      run: () => {
        close()
        void openVault(v)
      },
    }))

/** In the settings. */
export function VaultSettings({ first }: { first?: boolean }) {
  const { app } = useUi(),
    l = app!.vaults,
    title = useRef<HTMLHeadingElement>(null)
  // Whoever comes from the list of the vaults doesn't have to look for them here.
  useEffect(() => {
    if (first) title.current?.scrollIntoView({ block: 'start' })
  }, [])
  return (
    <>
      <h3 ref={title}>{tr`Archivi`}</h3>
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
      {l.length > 1 && (
        <p class="muted">{tr`Lingua, tema e carattere valgono per tutti gli archivi. Tutto il resto qui vale solo per quello di questa finestra.`}</p>
      )}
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

/** In the order in which they are proposed: next to each other they are easy to tell apart. */
const PROPOSED: ColorName[] = ['blu', 'verde', 'arancio', 'viola', 'acqua', 'rosa', 'giallo', 'rosso']
/** `gate` = on the lock screen, where there are no settings to go back to. */
export function VaultEditor({ vault: v, gate }: { vault?: VaultEntry; gate?: boolean }) {
  const l = useUi().app!.vaults,
    // With the second vault the first needs a name too. Until then it was just "Plancia".
    first = !v && l.length === 1 ? l[0] : undefined,
    free = PROPOSED.filter(c => !l.some(x => x.color === c) && !(first && !first.color && c === PROPOSED[0])),
    [name, setName] = useState(v?.name ?? ''),
    [mine, setMine] = useState(first?.name ?? ''),
    [color, setColor] = useState<string>(v ? v.color : (free[0] ?? '')),
    [err, setErr] = useState(''),
    [busy, setBusy] = useState(false),
    // It may be closed while this is on the screen.
    open = l.find(x => x.id === v?.id)?.open,
    ready = !busy && !!name.trim() && (!first || !!mine.trim()),
    back = () => (gate ? close() : set({ modal: { type: 'settings', vaults: true } }))
  const save = async () => {
    if (!ready) return
    setBusy(true)
    let end = () => {}
    try {
      if (v) {
        await call('vaultEdit', v.id, name, color)
        return back()
      }
      end = silence()
      await call('vaultAdd', name, color, ...(first ? [mine, first.color || PROPOSED[0]] : []))
      // What comes next is in the new window.
      close()
    } catch (e: any) {
      end()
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
          <button class="btn main" disabled={!ready} onClick={save}>
            {v ? tr`Salva` : tr`Aggiungi e apri`}
          </button>
        </>
      }
    >
      <Field label={first ? tr`Nome del nuovo archivio` : tr`Nome`}>
        <input
          autoFocus
          maxLength={40}
          placeholder={tr`es. Lavoro, Privato`}
          value={name}
          onInput={e => setName(e.currentTarget.value)}
          onKeyDown={e => {
            if (e.key === 'Enter') void save()
          }}
        />
      </Field>
      <div class="field">
        <span>{tr`Colore`}</span>
        <Hues value={color} onPick={setColor} />
        <small>{tr`Nome e colore sono gli stessi su tutti i tuoi dispositivi e si leggono anche con Plancia bloccata. Il nome può diventare quello di una cartella nel tuo drive.`}</small>
      </div>
      {first && (
        <Field label={tr`Nome dell'archivio di questa finestra`}>
          <input
            maxLength={40}
            value={mine}
            onInput={e => setMine(e.currentTarget.value)}
            onKeyDown={e => {
              if (e.key === 'Enter') void save()
            }}
          />
        </Field>
      )}
      {!v && (
        <p class="muted">{tr`Si apre una finestra nuova: lì scegli se creare l'archivio o aprire il file di uno che hai già.`}</p>
      )}
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
