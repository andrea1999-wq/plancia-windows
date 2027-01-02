import { EditorState } from '@codemirror/state'
import { oneDark } from '@codemirror/theme-one-dark'
import { basicSetup, EditorView } from 'codemirror'
import { useEffect, useRef, useState } from 'preact/hooks'
import { close, Modal, type OpenFile } from './dialogs'
import { attempt, call, toast, useUi } from './lib'
import { tr } from '../shared/i18n'
import { shown } from '../shared/names'

/** Editor of a file on the server. */
export function FileEditor({ m }: { m: OpenFile }) {
  const { app } = useUi(),
    box = useRef<HTMLDivElement>(null),
    v = useRef<EditorView | undefined>(undefined),
    [dirty, setDirty] = useState(!!m.dirty),
    [busy, setBusy] = useState(false),
    [ask, setAsk] = useState(false)
  const saveRef = useRef<() => void>(() => {})
  useEffect(() => {
    v.current = new EditorView({
      parent: box.current!,
      state: EditorState.create({
        doc: m.text,
        extensions: [
          basicSetup,
          ...(app!.settings.theme === 'scuro' ? [oneDark] : []),
          EditorState.lineSeparator.of(m.text.includes('\r\n') ? '\r\n' : '\n'),
          EditorView.updateListener.of(u => {
            if (u.docChanged) setDirty((m.dirty = true))
          }),
          EditorView.domEventHandlers({
            keydown: e => {
              if (e.ctrlKey && e.key === 's') {
                e.preventDefault()
                saveRef.current()
                return true
              }
              return false
            },
          }),
        ],
      }),
    })
    v.current.focus()
    return () => {
      // Locking takes the window off the screen, not away: what was typed has to be there when it comes back.
      m.text = v.current!.state.sliceDoc()
      v.current!.destroy()
    }
  }, [])
  const save = async () => {
    if (busy || !dirty) return
    setBusy(true)
    await attempt(async () => {
      const text = v.current!.state.sliceDoc(),
        r = await call('sftpWrite', m.tabId, m.path, text, m.mtime)
      m.mtime = r.mtime
      // What was typed while it was being saved isn't on the server.
      setDirty((m.dirty = v.current!.state.sliceDoc() !== text))
      toast(r.backup ? tr`Salvato. Copia di prima: ${r.backup.split('/').pop()}` : tr`Salvato`)
    })
    setBusy(false)
  }
  saveRef.current = save
  return (
    <Modal
      title={shown(m.path)}
      icon="file"
      wide
      onClose={() => (dirty ? setAsk(true) : close())}
      foot={
        ask ? (
          <>
            <span class="grow">{tr`Hai modifiche non salvate.`}</span>
            <button class="btn red" onClick={close}>{tr`Chiudi senza salvare`}</button>
            <button
              class="btn main"
              onClick={() => {
                setAsk(false)
                void save()
              }}
            >{tr`Salva`}</button>
          </>
        ) : (
          <>
            <span class="muted grow">
              {app!.settings.backupOnEdit ? tr`Prima di salvare lascio una copia .bak accanto al file` : ''}
            </span>
            <button class="btn main" disabled={!dirty || busy} onClick={save}>
              {busy ? tr`Salvo…` : tr`Salva (Ctrl+S)`}
            </button>
          </>
        )
      }
    >
      <div class="cm" ref={box} />
    </Modal>
  )
}
