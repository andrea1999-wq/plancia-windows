import { useEffect, useRef, useState } from 'preact/hooks'
import { tr } from '../../shared/i18n'
import { useDrives } from '../gate'
import { attempt, call, set, useUi } from '../lib'
import { openVault, Spot } from '../vaults'
import { Group, Row, useSettings } from './rows'

export const Vaults = () => (
  <>
    <List />
    <Sync />
  </>
)
function List() {
  const l = useUi().app!.vaults
  return (
    <Group title={tr`I tuoi archivi`} scope={null}>
      {l.length > 1 &&
        l.map(v => (
          <div class="set vault-row" key={v.id}>
            <div class="grow">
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
      <Row
        label={tr`Un altro archivio`}
        hint={tr`Per esempio Lavoro e Privato. Ognuno ha la sua password, la sua finestra e il suo file sul drive: restano separati e possono stare aperti insieme.`}
      >
        <button class="btn" onClick={() => set({ modal: { type: 'vault' } })}>{tr`Aggiungi`}</button>
      </Row>
    </Group>
  )
}
function Sync() {
  const { app } = useUi(),
    s = useSettings(),
    [joining, setJoining] = useState(false),
    pressed = useRef<HTMLElement | null>(null),
    /** One at a time: reading the file takes a moment, and there may be a question. */
    join = async (...a: [string, string?]) => {
      pressed.current = document.activeElement as HTMLElement | null
      setJoining(true)
      await attempt(() => call(...a))
      setJoining(false)
    }
  // A button that is off loses the keyboard, and then Esc no longer closes the settings.
  useEffect(() => {
    if (joining || !pressed.current || (document.activeElement ?? document.body) !== document.body) return
    ;(pressed.current.isConnected ? pressed.current : document.querySelector<HTMLElement>('.modal'))?.focus()
  }, [joining])
  const drives = useDrives(),
    others = drives.filter(d => d.file !== s.syncFile),
    where = app!.vaults.length > 1 || !!s.syncNo?.length || new Set(drives.map(d => d.name)).size < drives.length
  return (
    <Group title={tr`Sincronizzazione`} scope="vault">
      <Row
        label={tr`File condiviso sul drive`}
        hint={
          s.syncFile ||
          tr`Spento. Va bene la cartella di qualsiasi drive: Google Drive, OneDrive, Dropbox, Nextcloud, kDrive e altri. Ci metto un solo file cifrato, lo stesso che apre l'app Android.`
        }
        err={app!.sync.message}
      >
        {s.syncFile && <button class="btn" disabled={joining} onClick={() => join('syncOff')}>{tr`Spegni`}</button>}
        <button
          class={drives.length && !s.syncFile ? 'btn' : 'btn main'}
          disabled={joining}
          onClick={() => join('syncPick')}
        >
          {s.syncFile ? tr`Cambia` : drives.length ? tr`Altra cartella` : tr`Scegli cartella`}
        </button>
      </Row>
      {!!others.length && (
        <div class="set inline drives">
          {others.map(d => (
            <div key={d.file}>
              <button
                class="btn"
                title={d.file}
                disabled={joining}
                onClick={() => join('syncDrive', d.file)}
              >{tr`Usa ${d.name}`}</button>
              {/* With several vaults, or two drives of the same kind, the name alone doesn't say where it leads. */}
              {where && <small>{d.file.replace(/[\\/][^\\/]*$/, '')}</small>}
            </div>
          ))}
        </div>
      )}
    </Group>
  )
}
