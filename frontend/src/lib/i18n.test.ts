import { describe, expect, it } from 'vitest'
import { en } from './i18n.en'
import { LABEL_MAPS } from './utils'
import './utils'

// Every literal passed to t() and every label-map value must have an English entry.
const sources = import.meta.glob<string>(['../**/*.{ts,tsx}', '!../**/*.test.ts'], {
  query: '?raw',
  import: 'default',
  eager: true,
})

function keys(): Set<string> {
  const out = new Set<string>()
  for (const src of Object.values(sources)) {
    for (const m of src.matchAll(/\bt\(\s*(['"`])((?:\\.|(?!\1).)*)\1/g)) out.add(m[2].replace(/\\(.)/g, '$1'))
  }
  for (const map of LABEL_MAPS) for (const v of Object.values(map)) out.add(v)
  return out
}

describe('i18n', () => {
  it('has an English translation for every key', () => {
    expect(keys().size).toBeGreaterThan(200)
    const missing = [...keys()].filter((k) => !(k in en))
    expect(missing).toEqual([])
  })
  it('keeps placeholders in translations', () => {
    for (const [k, v] of Object.entries(en)) {
      const ph = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort().join()
      expect(ph(v), k).toBe(ph(k))
    }
  })
})
