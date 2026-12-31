/** The card where the user approves or refuses a command of an assistant. */
import { useEffect, useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import { classify, exposes, lookalikes } from '../shared/risk'
import { attempt, call, Proposal, useUi } from './lib'
import { pves } from './mon'
import { SnapFirst } from './snapshot'
import { RISK } from './tools'

export function ProposalCard({ p }: { p: Proposal }) {
  const [cmd, setCmd] = useState(p.command),
    [edit, setEdit] = useState(false),
    [bak, setBak] = useState(false),
    [note, setNote] = useState<string | null>(null),
    [busy, setBusy] = useState(false),
    [armed, setArmed] = useState(false)
  // If the list moves while you are clicking, the click must not approve the wrong proposal.
  const all = useUi()
    .proposals.map(x => x.id + x.place)
    .join()
  useEffect(() => {
    setArmed(false)
    const t = setTimeout(() => setArmed(true), 800)
    return () => clearTimeout(t)
  }, [all])
  const deny = (
      <>
        {note !== null && (
          <input
            class="note"
            autoFocus
            placeholder={tr`Perché no? (facoltativo, Invio per rifiutare)`}
            value={note}
            onInput={e => setNote(e.currentTarget.value)}
            onKeyDown={e => {
              if (e.key === 'Enter') void send({ approve: false, note })
            }}
          />
        )}
      </>
    ),
    no = (
      <button
        class="btn"
        disabled={busy}
        onClick={() => (note === null ? setNote('') : send({ approve: false, note }))}
      >{tr`Rifiuta`}</button>
    )
  const rows = cmd.trim().split('\n').length,
    strange = lookalikes(cmd),
    leaks = exposes(cmd),
    risk = classify(cmd),
    send = async (d: any) => {
      setBusy(true)
      await attempt(() => call('decide', p.id, { ...d, place: p.place }))
      setBusy(false)
    }
  if (p.open)
    return (
      <div class="prop">
        <div class="prop-top">
          <span class="risk modifica">{tr`Apre un server`}</span>
          <span class="grow">{p.client}</span>
        </div>
        <p>{p.reason}</p>
        <pre>
          {p.tabName}
          {'\n'}
          {p.place}
        </pre>
        <p class="back">{tr`Si apre una scheda nuova con l'AI accesa: leggerà quello che ci compare. Ogni comando lo approvi comunque tu.`}</p>
        {deny}
        <div class="prop-act">
          {no}
          <span class="grow" />
          <button
            class="btn main"
            disabled={busy || !armed}
            onClick={() => send({ approve: true })}
          >{tr`Apri per l'AI`}</button>
        </div>
      </div>
    )
  const look = leaks && risk === 'lettura' ? 'modifica' : risk
  return (
    <div class={'prop ' + look}>
      <div class="prop-top">
        <span class={'risk ' + look}>{leaks && risk !== 'pericoloso' ? tr`Può mostrare segreti` : RISK()[risk]}</span>
        <span class="grow">
          {p.client} {tr`su`} <b>{p.tabName}</b>
        </span>
      </div>
      <p>{p.reason}</p>
      {edit ? (
        <textarea
          autoFocus
          rows={Math.min(8, cmd.split('\n').length + 1)}
          value={cmd}
          spellcheck={false}
          onInput={e => {
            setCmd(e.currentTarget.value)
            setBak(false)
          }}
        />
      ) : (
        <pre>{cmd}</pre>
      )}
      {rows > 1 && (
        <p class="back">
          <b>{tr`${rows} righe`}</b> · {tr`leggile tutte: partono insieme`}
        </p>
      )}
      {!!strange.length && <p class="err">{tr`Contiene caratteri che possono sembrare altri: ${strange.join(' ')}`}</p>}
      <p class="back">
        <b>{tr`Parte qui:`}</b> <code>{p.place || '?'}</code>
      </p>
      {leaks && (
        <p class="err">{tr`Può mostrare password o chiavi: l'uscita va a chi fornisce l'AI. Plancia nasconde solo i segreti che riconosce.`}</p>
      )}
      {p.rollback && (
        <p class="back">
          <b>{tr`Per tornare indietro:`}</b> {p.rollback}
        </p>
      )}
      {risk === 'pericoloso' && (
        <label class="check">
          <input type="checkbox" checked={bak} onChange={e => setBak(e.currentTarget.checked)} />
          {tr`Ho un backup o uno snapshot`}
        </label>
      )}
      {risk !== 'lettura' && !bak && (
        <SnapFirst pves={pves} tabId={p.tabId} place={p.place} done={() => setBak(true)} />
      )}
      {deny}
      <div class="prop-act">
        {no}
        {!edit && <button class="btn" disabled={busy} onClick={() => setEdit(true)}>{tr`Modifica`}</button>}
        <span class="grow" />
        <button
          class={'btn ' + (risk === 'pericoloso' ? 'red' : 'main')}
          disabled={busy || !armed || !cmd.trim() || (risk === 'pericoloso' && !bak)}
          onClick={() => send({ approve: true, command: cmd, backup: bak })}
        >{tr`Esegui`}</button>
      </div>
    </div>
  )
}
