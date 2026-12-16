import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import { en } from './i18n.en'

// Spanish source text is the key; other languages map it. A missing entry falls back to Spanish.
export type Lang = 'es' | 'en'
export const LANGS: { id: Lang; label: string }[] = [
  { id: 'en', label: 'English' },
  { id: 'es', label: 'Español' },
]
const dicts: Record<Lang, Record<string, string> | null> = { es: null, en }

const browserLang = (): Lang =>
  typeof navigator !== 'undefined' && navigator.language?.toLowerCase().startsWith('es') ? 'es' : 'en'

export const useLang = create<{ lang: Lang; setLang: (l: Lang) => void }>()(
  persist((set) => ({ lang: browserLang(), setLang: (lang) => set({ lang }) }), { name: 'amt-control-lang' }),
)

export function translate(lang: Lang, key: string, vars?: Record<string, string | number>): string {
  let s = dicts[lang]?.[key] ?? key
  if (vars) for (const [k, v] of Object.entries(vars)) s = s.replaceAll(`{${k}}`, String(v))
  return s
}

/** Translate with the current language. The app root remounts on language change, so this is safe in render. */
export const t = (key: string, vars?: Record<string, string | number>) => translate(useLang.getState().lang, key, vars)

export const locale = () => (useLang.getState().lang === 'es' ? 'es-ES' : 'en-GB')
