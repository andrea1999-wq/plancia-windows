/**
 * What the pages of the settings are made of. A setting is one row: name and explanation on the left, what to do about
 * it on the right. `Toggle`, `Choice` and `Text` are for values in `Settings`: they read and save by themselves.
 */
import type { ComponentChildren } from 'preact'
import { useRef } from 'preact/hooks'
import { tr } from '../../shared/i18n'
import type { Settings } from '../../shared/types'
import { attempt, call, useUi } from '../lib'
import { Spot } from '../vaults'

/** The names of the settings with this kind of value. */
type Of<T> = { [K in keyof Settings]-?: NonNullable<Settings[K]> extends T ? K : never }[keyof Settings]
type Words = { label: string; hint?: ComponentChildren }

export const useSettings = () => useUi().app!.settings
export const save = (p: Partial<Settings>) => attempt(() => call('settings', p))

/**
 * Rows that belong together. `scope` says whom they are for, if there are several vaults: all of them (the keys in
 * `SHARED` in src-tauri/src/vaults.rs, and what belongs to the whole PC) or only the one of this window.
 */
export function Group({
  title,
  scope,
  children,
}: {
  title: string
  scope: 'all' | 'vault' | null
  children: ComponentChildren
}) {
  const l = useUi().app!.vaults,
    me = l.find(v => v.me)
  return (
    <section class="set-group">
      <h3>
        {title}
        {scope === 'all' && l.length > 1 && <small>{tr`per tutti gli archivi`}</small>}
        {scope === 'vault' && l.length > 1 && me && (
          <small>
            <Spot v={me} />
            {tr`solo per ${me.name}`}
          </small>
        )}
      </h3>
      <div class="set-card">{children}</div>
    </section>
  )
}
const Name = ({ label, hint }: Words) => (
  <div class="grow">
    <b>{label}</b>
    {hint && <p>{hint}</p>}
  </div>
)
/** With buttons, or whatever is needed. */
export const Row = ({ label, hint, err, children }: Words & { err?: string; children?: ComponentChildren }) => (
  <div class="set">
    <div class="grow">
      <b>{label}</b>
      {hint && <p>{hint}</p>}
      {err && <p class="err">{err}</p>}
    </div>
    {children && <div class="inline">{children}</div>}
  </div>
)
/** On or off, for what isn't simply saved. It shows what is, not what was asked for: a question may come first. */
export function Switch({ label, hint, on, flip }: Words & { on: boolean; flip: (on: boolean) => Promise<unknown> }) {
  const busy = useRef(false)
  const press = async () => {
    if (busy.current) return
    busy.current = true
    await flip(!on)
    busy.current = false
  }
  return (
    <label class="set">
      <Name label={label} hint={hint} />
      <button type="button" class={'switch' + (on ? ' on' : '')} role="switch" aria-checked={on} onClick={press}>
        <i />
      </button>
    </label>
  )
}
export function Toggle({ k, ...words }: Words & { k: Of<boolean> }) {
  return <Switch {...words} on={!!useSettings()[k]} flip={on => save({ [k]: on })} />
}
export function Choice<K extends Of<string | number | boolean>>({
  k,
  options,
  ...words
}: Words & { k: K; options: readonly (readonly [NonNullable<Settings[K]>, string])[] }) {
  const now = useSettings()[k]
  return (
    <label class="set">
      <Name {...words} />
      <select
        value={String(now)}
        onChange={e => void save({ [k]: options[e.currentTarget.selectedIndex][0] } as Partial<Settings>)}
      >
        {options.map(([v, text]) => (
          <option key={String(v)} value={String(v)}>
            {text}
          </option>
        ))}
      </select>
    </label>
  )
}
/** `empty` = what an empty field stands for. */
export function Text({ k, empty = '', ...words }: Words & { k: Of<string>; empty?: string }) {
  return (
    <label class="set">
      <Name {...words} />
      <input
        value={useSettings()[k]}
        onChange={e => void save({ [k]: e.currentTarget.value.trim() || empty } as Partial<Settings>)}
      />
    </label>
  )
}
