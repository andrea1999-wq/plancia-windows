/** Colori dei gruppi. Nell'archivio va solo il nome; la tinta è scelta per vedersi sia sul tema scuro sia su quello chiaro. */
export const COLORI = { rosso: '#e5484d', arancio: '#ee7a2f', giallo: '#cf9a12', verde: '#3fa45b', acqua: '#17a2a6', blu: '#3e7bfa', viola: '#8e5cf0', rosa: '#dc4f9b' } as const
export type Colore = keyof typeof COLORI
/** Tinta di un gruppo: la sua o quella del gruppo che lo contiene. */
export function tinta(colors: Record<string, string>, folder: string): string | undefined {
  for (let p = folder; p; p = p.slice(0, Math.max(0, p.lastIndexOf('/')))) { const c = COLORI[colors[p] as Colore]; if (c) return c }
}
