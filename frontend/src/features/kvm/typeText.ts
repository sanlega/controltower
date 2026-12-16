// Turn text into AMT key events. AMT maps every keysym onto a US keyboard (it adds Shift itself
// for shifted characters), so for a remote with a Spanish layout we send the US keysym that sits
// on the physical key the Spanish character needs, plus AltGr or a dead key when required.

export type RemoteLayout = 'us' | 'es'
/** [keysym, down] */
export type KeyEvent = [number, boolean]

const SHIFT = 0xffe1
const ALTGR = 0xffea // AMT accepts Alt_R; Windows treats it as AltGr on an ES layout
const EU_102 = 0x1717_0056 // Intel extra keysym: the ISO <> key
const RETURN = 0xff0d
const TAB = 0xff09

const tap = (k: number): KeyEvent[] => [
  [k, true],
  [k, false],
]
const withMod = (mod: number, k: number): KeyEvent[] => [[mod, true], ...tap(k), [mod, false]]
const ch = (c: string) => c.charCodeAt(0)

// Spanish character -> US keysym on the same key (shifted US keysym = Shift on that key).
const ES_DIRECT: Record<string, string> = {
  º: '`', ª: '~', "'": '-', '?': '_', '¡': '=', '¿': '+', '+': ']', '*': '}', ç: '\\', Ç: '|',
  ñ: ';', Ñ: ':', '-': '/', _: '?', ';': '<', ':': '>', '"': '@', '·': '#', '&': '^', '/': '&',
  '(': '*', ')': '(', '=': ')', '!': '!', $: '$', '%': '%', ',': ',', '.': '.',
}
// AltGr + US key.
const ES_ALTGR: Record<string, string> = {
  '\\': '`', '|': '1', '@': '2', '#': '3', '~': '4', '¬': '6', '[': '[', ']': ']', '{': "'", '}': '\\',
}
// Dead keys on the ES layout: ´ (US '), ` (US [), ^ (Shift+[ = US {), ¨ (Shift+' = US ").
const DEAD = { acute: "'", grave: '[', circ: '{', diaer: '"' }
const ACCENTED: Record<string, [string, string]> = {
  á: [DEAD.acute, 'a'], é: [DEAD.acute, 'e'], í: [DEAD.acute, 'i'], ó: [DEAD.acute, 'o'], ú: [DEAD.acute, 'u'],
  Á: [DEAD.acute, 'A'], É: [DEAD.acute, 'E'], Í: [DEAD.acute, 'I'], Ó: [DEAD.acute, 'O'], Ú: [DEAD.acute, 'U'],
  à: [DEAD.grave, 'a'], è: [DEAD.grave, 'e'], ì: [DEAD.grave, 'i'], ò: [DEAD.grave, 'o'], ù: [DEAD.grave, 'u'],
  ü: [DEAD.diaer, 'u'], Ü: [DEAD.diaer, 'U'], '´': [DEAD.acute, ' '], '`': [DEAD.grave, ' '], '^': [DEAD.circ, ' '], '¨': [DEAD.diaer, ' '],
}

function esKeys(c: string): KeyEvent[] | null {
  if (/^[a-zA-Z0-9 ]$/.test(c)) return tap(ch(c))
  if (c in ES_DIRECT) return tap(ch(ES_DIRECT[c]))
  if (c in ES_ALTGR) return withMod(ALTGR, ch(ES_ALTGR[c]))
  if (c in ACCENTED) return ACCENTED[c].flatMap((x) => tap(ch(x)))
  if (c === '<') return tap(EU_102)
  if (c === '>') return withMod(SHIFT, EU_102)
  if (c === '€') return withMod(ALTGR, ch('e'))
  return null
}

const usKeys = (c: string): KeyEvent[] | null => (/^[\x20-\x7e]$/.test(c) ? tap(ch(c)) : null)

/** Key events for `text`, plus the characters that cannot be typed on that layout. */
export function textToKeys(text: string, layout: RemoteLayout): { events: KeyEvent[]; skipped: string[] } {
  const events: KeyEvent[] = []
  const skipped: string[] = []
  for (const c of text.replace(/\r\n?/g, '\n')) {
    const k = c === '\n' ? tap(RETURN) : c === '\t' ? tap(TAB) : layout === 'es' ? esKeys(c) : usKeys(c)
    if (k) events.push(...k)
    else skipped.push(c)
  }
  return { events, skipped: [...new Set(skipped)] }
}
