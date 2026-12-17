// BIOS consoles (HP, AMI…) draw menus in CP437; Linux consoles send UTF-8.
const CP437_HIGH =
  'ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■ '
// Low glyphs BIOS help lines use (↑↓ "Change Items"); other control bytes stay as they are.
const CP437_LOW: Record<number, string> = { 0x18: '↑', 0x19: '↓' }

export function decodeCp437(b: Uint8Array): string {
  let s = ''
  for (const c of b) s += c >= 0x80 ? CP437_HIGH[c - 0x80] : (CP437_LOW[c] ?? String.fromCharCode(c))
  return s
}

/** UTF-8 until the stream proves it is not (a byte sequence invalid in UTF-8), then CP437 for the rest of the session. */
export function createSolDecoder() {
  let cp437 = false
  const utf8 = new TextDecoder('utf-8', { fatal: true })
  return {
    /** CP437 output means a BIOS console (keys and redraws are handled differently). */
    isBios: () => cp437,
    decode(b: Uint8Array): string {
      if (!cp437) {
        try {
          return utf8.decode(b, { stream: true })
        } catch {
          cp437 = true
        }
      }
      return decodeCp437(b)
    },
  }
}

/**
 * Function keys as BIOS serial consoles in "ANSI" mode read them (SCO: F1 = ESC[M … F12 = ESC[X).
 * xterm sends its own (F10 = ESC[21~); the BIOS takes the leading ESC as "Back/Exit".
 */
export const BIOS_FKEYS: Record<string, string> = Object.fromEntries(
  Array.from({ length: 12 }, (_, i) => [`F${i + 1}`, `\x1b[${'MNOPQRSTUVWX'[i]}`]),
)

/**
 * Buffers output and writes it once the stream goes quiet. A BIOS repaints the whole screen per
 * key and AMT delivers it in ~100 ms frames, so painting frame by frame shows a sweeping cursor.
 */
export function createCoalescer(write: (s: string) => void, quietMs = 180, maxMs = 1500) {
  let buf = ''
  let first = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  const flush = () => {
    clearTimeout(timer)
    timer = undefined
    if (buf) {
      const s = buf
      buf = ''
      write(s)
    }
  }
  return {
    push(s: string) {
      if (!buf) first = Date.now()
      buf += s
      clearTimeout(timer)
      if (Date.now() - first >= maxMs) flush()
      else timer = setTimeout(flush, quietMs)
    },
    flush,
  }
}
