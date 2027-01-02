/**
 * Names of files come from the server as they are. With a line break one can pass for a text of Plancia's, with a
 * direction mark it reads as something else, and with thousands of letters it pushes everything around it out of sight.
 */
const SIGN = '\ufffd',
  // The two joiners (200c, 200d) aren't here: they belong to how some languages, and emojis, are written.
  MARKS = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u200b\u200e\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g

/** Cuts out the middle: a name is recognised by how it begins and how it ends. */
function cut(text: string, most: number) {
  if (text.length <= most) return text
  const l = [...text],
    end = Math.floor(most / 3)
  return l.length <= most ? text : l.slice(0, most - end - 1).join('') + '…' + l.slice(-end).join('')
}
/** A text with names in it: its own line breaks stay. */
export const clear = (text: string, most = Infinity) => cut(text.replace(/\r\n/g, '\n').replace(MARKS, SIGN), most)
/** A name or a path, on one line. */
export const shown = (name: string, most = 300) => clear(name, most).replace(/[\t\n]/g, SIGN)

/**
 * The new name of `was` after typing `text` in its field; null if nothing was changed. The field can't show a line
 * break, and spaces at the ends are most often typed by mistake: neither must rename what was only looked at.
 */
export function renamed(was: string, text: string): string | null {
  const name = was === was.trim() ? text.trim() : text
  return name === was || text === was.replace(/[\r\n]/g, '') ? null : name
}
