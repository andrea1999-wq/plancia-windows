/**
 * Colours of the groups and of the vaults. Only the name goes in the vault; the tint is chosen to be visible on both the
 * dark and the light theme. The user's own are written as they are, `#rrggbb`.
 */
export const COLORS = {
  rosso: '#e5484d',
  arancio: '#ee7a2f',
  giallo: '#cf9a12',
  verde: '#3fa45b',
  acqua: '#17a2a6',
  blu: '#3e7bfa',
  viola: '#8e5cf0',
  rosa: '#dc4f9b',
} as const
export type ColorName = keyof typeof COLORS
/** What a saved colour looks like; undefined = none, or one this version doesn't know. */
export const tintOf = (c?: string): string | undefined =>
  COLORS[c as ColorName] ?? (/^#[0-9a-f]{6}$/i.test(c ?? '') ? c : undefined)
/** A group's tint: its own or that of the group that contains it. */
export function folderColor(colors: Record<string, string>, folder: string): string | undefined {
  for (let p = folder; p; p = p.slice(0, Math.max(0, p.lastIndexOf('/')))) {
    const c = tintOf(colors[p])
    if (c) return c
  }
}
