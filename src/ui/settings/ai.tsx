import { useEffect, useState } from 'preact/hooks'
import { tr } from '../../shared/i18n'
import { attempt, call, toast, useUi } from '../lib'
import { Group, Row, Switch, Text, useSettings } from './rows'

export function Ai() {
  const s = useSettings()
  return (
    <>
      <Group title={tr`Claude Code e Codex`} scope="vault">
        <Row
          label={tr`Cartella di lavoro`}
          hint={
            s.aiDir ||
            tr`Cartella vuota dedicata. Se scegli quella del tuo Second Brain, l'AI legge anche le sue istruzioni.`
          }
        >
          <button class="btn" onClick={() => attempt(() => call('aiDirPick'))}>{tr`Scegli`}</button>
        </Row>
        <Text k="claudeCmd" label={tr`Comando Claude Code`} empty="claude" />
        <Text k="codexCmd" label={tr`Comando Codex`} empty="codex" />
      </Group>
      <Mcp />
    </>
  )
}
/** Connects the AI programs that are outside Plancia. */
function Mcp() {
  const { settings: s } = useUi().app!,
    on = !!s.mcp,
    [t, setT] = useState<{ claude: string; codex: string; json: string } | null>(null)
  useEffect(() => {
    if (on) void call('mcpSetup').then(setT, () => {})
  }, [on])
  const may = (key: 'list' | 'terminal' | 'status', label: string, usual: boolean) => (
    <Switch
      label={label}
      on={s.mcpPermissions?.[key] ?? usual}
      flip={v => attempt(() => call('mcpPermission', key, v))}
    />
  )
  const setup = (name: string, how: string, text: string) => (
    <div class="set">
      <div class="mcp">
        <b>{name}</b>
        <p>{how}</p>
        <pre>{text}</pre>
      </div>
      <button
        class="btn"
        onClick={() =>
          attempt(async () => {
            await call('copy', text)
            toast(tr`Copiato`)
          })
        }
      >{tr`Copia`}</button>
    </div>
  )
  return (
    <Group title={tr`Altri programmi (MCP)`} scope="vault">
      <Switch
        label={tr`Apri Plancia ad altri programmi AI`}
        hint={tr`Nessuna approvazione per le singole letture. I permessi valgono solo per le sessioni SSH con AI attiva.`}
        on={on}
        flip={v => attempt(() => call('mcpSet', v))}
      />
      {may('list', tr`Elencare le sessioni condivise`, true)}
      {may('terminal', tr`Leggere il terminale condiviso`, true)}
      {may('status', tr`Leggere le metriche già raccolte (CPU, memoria, uptime)`, false)}
      {on && t && (
        <>
          {setup('Claude Code', tr`Incolla nel terminale`, t.claude)}
          {setup('Claude Desktop', tr`Aggiungi a ${'claude_desktop_config.json'}`, t.json)}
          {setup('Codex', tr`Aggiungi a ${'~/.codex/config.toml'}`, t.codex)}
        </>
      )}
    </Group>
  )
}
