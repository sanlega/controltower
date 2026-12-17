import { describe, expect, it, vi } from 'vitest'
import { BIOS_FKEYS, createCoalescer, createSolDecoder, decodeCp437 } from './decode'

describe('SOL decoding', () => {
  it('maps CP437 box drawing used by BIOS menus', () => {
    expect(decodeCp437(new Uint8Array([0xda, 0xc4, 0xbf, 0xb3, 0x18, 0x19, 0x41]))).toBe('┌─┐│↑↓A')
  })
  it('keeps UTF-8 (even split across chunks) and switches to CP437 on invalid bytes', () => {
    const d = createSolDecoder()
    const e = new TextEncoder().encode('día ─')
    expect(d.decode(e.slice(0, 2)) + d.decode(e.slice(2))).toBe('día ─')
    // Real HP Startup Menu bytes: a run of 0xC4 (horizontal line) is not valid UTF-8.
    expect(d.decode(new Uint8Array([0x1b, 0x5b, 0x32, 0x4a, 0xc4, 0xc4]))).toBe('\x1b[2J──')
    expect(d.decode(new Uint8Array([0xb3]))).toBe('│')
  })
})

describe('BIOS console helpers', () => {
  it('maps F1–F12 to the SCO-ANSI sequences the HP BIOS expects (F2 = ESC[N, F10 = ESC[V, validated on hardware)', () => {
    expect(BIOS_FKEYS.F1).toBe('\x1b[M')
    expect(BIOS_FKEYS.F2).toBe('\x1b[N')
    expect(BIOS_FKEYS.F10).toBe('\x1b[V')
    expect(BIOS_FKEYS.F12).toBe('\x1b[X')
    expect(Object.keys(BIOS_FKEYS)).toHaveLength(12)
  })
  it('paints a redraw once it goes quiet, not frame by frame', () => {
    vi.useFakeTimers()
    const out: string[] = []
    const c = createCoalescer((s) => out.push(s), 180, 1500)
    // HP redraw: ~7 frames ~100 ms apart.
    for (let i = 0; i < 7; i++) {
      c.push(`f${i}`)
      vi.advanceTimersByTime(100)
    }
    expect(out).toEqual([])
    vi.advanceTimersByTime(200)
    expect(out).toEqual(['f0f1f2f3f4f5f6'])
    // A stream that never goes quiet still paints every maxMs.
    for (let i = 0; i < 20; i++) {
      c.push('x')
      vi.advanceTimersByTime(100)
    }
    expect(out.length).toBeGreaterThan(1)
    vi.useRealTimers()
  })
})
