import { describe, expect, it } from 'vitest'
import { textToKeys } from './typeText'

const c = (s: string) => s.charCodeAt(0)
const tap = (k: number) => [
  [k, true],
  [k, false],
]

describe('textToKeys', () => {
  it('types US text as plain keysyms, with Enter for newlines', () => {
    expect(textToKeys('a@\n', 'us').events).toEqual([...tap(c('a')), ...tap(c('@')), ...tap(0xff0d)])
    expect(textToKeys('ñ', 'us').skipped).toEqual(['ñ'])
  })

  it('maps Spanish characters to the US key at the same position', () => {
    expect(textToKeys('"', 'es').events).toEqual(tap(c('@'))) // Shift+2 on ES
    expect(textToKeys('Ñ', 'es').events).toEqual(tap(c(':')))
    expect(textToKeys('-', 'es').events).toEqual(tap(c('/')))
  })

  it('uses AltGr and dead keys where the Spanish layout needs them', () => {
    expect(textToKeys('@', 'es').events).toEqual([[0xffea, true], ...tap(c('2')), [0xffea, false]])
    expect(textToKeys('á', 'es').events).toEqual([...tap(c("'")), ...tap(c('a'))])
    expect(textToKeys('>', 'es').events).toEqual([[0xffe1, true], ...tap(0x17170056), [0xffe1, false]])
  })

  it('reports characters it cannot type', () => {
    expect(textToKeys('ok 😀 ok', 'es').skipped).toEqual(['😀'])
  })
})
