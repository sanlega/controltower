import type RFB from '@novnc/novnc'

// X11 keysyms for keys the browser may swallow (F-keys, Esc, Del…).
export const KEYSYM: Record<string, [number, string]> = {
  Esc: [0xff1b, 'Escape'],
  Del: [0xffff, 'Delete'],
  Tab: [0xff09, 'Tab'],
  Enter: [0xff0d, 'Enter'],
  ...Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`F${i + 1}`, [0xffbe + i, `F${i + 1}`]])),
}

export function sendKey(rfb: RFB | null, name: string) {
  const k = KEYSYM[name]
  if (!rfb || !k) return
  rfb.sendKey(k[0], k[1], true)
  rfb.sendKey(k[0], k[1], false)
}
