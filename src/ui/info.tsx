/** About Plancia, and the log of what the assistants did. */
import { useEffect, useState } from 'preact/hooks'
import { getLang, tr, trs } from '../shared/i18n'
import { HOME, OWNER, terms, YEAR } from '../shared/info'
import type { Risk } from '../shared/types'
import { Modal } from './dialogs'
import { attempt, AuditRow, call, saveLog, toast, useUi } from './lib'
import { RISK } from './tools'

/** The log stays written in Italian: it is translated only on the screen. */
const logged = (s: string) => {
  const n = /^(?:invio a )?(\d+) (server|righe)$/.exec(s),
    lost = /^(\d+) righe non verificabili$/.exec(s)
  return lost
    ? tr`${lost[1]} righe non verificabili`
    : n
      ? n[2] === 'server'
        ? tr`invio a ${n[1]} server`
        : tr`${n[1]} righe`
      : trs(s)
}
/** Saves in a file what is needed to understand a fault. */
export const LogButton = () => <button class="btn" onClick={saveLog}>{tr`Raccogli log`}</button>
export function InfoView() {
  const { app } = useUi(),
    [lic, setLic] = useState<string | null>(null),
    a = app!
  return (
    <Modal
      title={tr`Informazioni`}
      icon="info"
      foot={
        <>
          <span class="muted grow">{tr`Se qualcosa non va: il file contiene nomi e indirizzi dei server, non le password.`}</span>
          <LogButton />
        </>
      }
    >
      <dl class="info">
        <dt>{tr`Versione`}</dt>
        <dd>
          <b>Plancia {a.version}</b> · {a.platform === 'win32' ? 'Windows' : 'Linux'}
          {a.update.state === 'aggiornata'
            ? ' · ' + tr`è l'ultima`
            : a.update.state === 'disponibile'
              ? ' · ' + tr`è pronta la ${a.update.version}`
              : ''}
        </dd>
        <dt>{tr`Proprietario`}</dt>
        <dd>
          © {YEAR} {OWNER}. {tr`Tutti i diritti riservati.`}
        </dd>
        <dt>{tr`Licenza`}</dt>
        <dd>{terms()}</dd>
        {HOME && (
          <>
            <dt>{tr`Sito`}</dt>
            <dd>
              <a
                href={HOME}
                onClick={e => {
                  e.preventDefault()
                  void attempt(() => call('openUrl', HOME))
                }}
              >
                {HOME.replace('https://', '')}
              </a>
            </dd>
          </>
        )}
        <dt>{tr`Componenti di altri`}</dt>
        <dd>
          {tr`Plancia contiene programmi liberi di altri autori, ognuno con la sua licenza.`}{' '}
          {lic === null && (
            <button
              class="btn sm"
              onClick={() => attempt(async () => setLic(await call('licenses')))}
            >{tr`Mostra le licenze`}</button>
          )}
        </dd>
      </dl>
      {lic !== null && (
        <pre class="lic-text" tabIndex={0}>
          {lic}
        </pre>
      )}
    </Modal>
  )
}

export function AuditView() {
  const [d, setD] = useState<{ rows: AuditRow[]; broken: number; lost: number; waiting: number } | null>(null),
    [q, setQ] = useState('')
  useEffect(() => {
    void attempt(async () => setD(await call('audit')))
  }, [])
  const rows = d?.rows.filter(r => !q || JSON.stringify(r).toLowerCase().includes(q.toLowerCase()))
  return (
    <Modal
      title={tr`Registro AI`}
      icon="list"
      wide
      foot={
        <>
          <span class={'muted' + (d && d.broken >= 0 ? ' red-t' : '')}>
            {!d ? '' : d.broken < 0 ? tr`Registro integro` : tr`Registro alterato dalla riga ${d.broken + 1}`}
          </span>
          {!!d?.lost && (
            <span class="red-t">{tr`Le prime ${d.lost} righe non sono verificabili: il loro sigillo è sparito`}</span>
          )}
          {!!d?.waiting && <span class="red-t">{tr`${d.waiting} righe solo in memoria: il disco non le accetta`}</span>}
          <span class="grow" />
          <button
            class="btn"
            onClick={() =>
              attempt(async () => {
                if (await call('auditExport')) toast(tr`Registro esportato`)
              })
            }
          >{tr`Esporta per Excel`}</button>
        </>
      }
    >
      <input
        class="filter"
        placeholder={tr`Filtra per server, comando, data…`}
        value={q}
        onInput={e => setQ(e.currentTarget.value)}
      />
      <div class="audit">
        {rows?.map(r => (
          <div class="arow" key={r.hash}>
            <time>{new Date(r.at).toLocaleString(getLang(), { dateStyle: 'short', timeStyle: 'medium' })}</time>
            <div>
              <p>
                <b>{logged(r.action)}</b> · {trs(r.client)} · {r.host}
                {r.risk && <span class={'risk ' + r.risk}>{RISK()[r.risk as Risk] ?? r.risk}</span>}
              </p>
              {r.command && <code>{r.command}</code>}
              {(r.reason || r.outcome) && (
                <small>{[r.reason, r.outcome && logged(r.outcome)].filter(Boolean).join(' · ')}</small>
              )}
            </div>
          </div>
        ))}
        {rows && !rows.length && <p class="empty">{tr`Ancora nessuna attività dell'AI.`}</p>}
      </div>
    </Modal>
  )
}
