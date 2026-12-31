import { tr } from '../shared/i18n'
import type { Risk } from '../shared/types'
import { on, set, ui } from './lib'

export const close = () => set({ modal: null })
export const activeSsh = () =>
  ui.tabs.find(t => t.id === ui.active[ui.focus] && t.kind === 'ssh' && t.state === 'aperta')
export const RISK = () => ({ lettura: tr`Solo lettura`, modifica: tr`Fa modifiche`, pericoloso: tr`Rischioso` })
export const Backup = ({ risk, on, set }: { risk: Risk; on: boolean; set: (v: boolean) => void }) =>
  risk === 'pericoloso' ? (
    <label class="check">
      <input type="checkbox" checked={on} onChange={e => set(e.currentTarget.checked)} />
      {tr`Comando rischioso: ho un backup o uno snapshot`}
    </label>
  ) : null
