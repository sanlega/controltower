import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import type { KeyboardLayout } from '@/lib/types'

export type GridSize = 1 | 2 | 4 | 6 | 9 | 0 // 0 = adaptive

interface UiState {
  dashboardView: 'cards' | 'table'
  setDashboardView: (v: 'cards' | 'table') => void
  /** Device ids open in the multi-KVM grid, in display order. */
  gridDevices: string[]
  setGridDevices: (ids: string[]) => void
  gridSize: GridSize
  setGridSize: (n: GridSize) => void
  gridHideControls: boolean
  setGridHideControls: (v: boolean) => void
  keyboardLayout: KeyboardLayout | null
  setKeyboardLayout: (l: KeyboardLayout | null) => void
  /** Personal preferences (Settings → Preferencias), kept in this browser. */
  prefs: Prefs
  setPrefs: (p: Partial<Prefs>) => void
}

export type Theme = 'dark' | 'light' | 'system'
export interface Prefs {
  theme: Theme
  /** Route opened when the app starts at "/". */
  startPage: string
  kvmScale: boolean
  kvmViewOnly: boolean
  /** 0 = fit the window. */
  solFontSize: number
}
export const DEFAULT_PREFS: Prefs = {
  theme: 'dark',
  startPage: '/',
  kvmScale: true,
  kvmViewOnly: false,
  solFontSize: 0,
}

export const useUi = create<UiState>()(
  persist(
    (set) => ({
      dashboardView: 'cards',
      setDashboardView: (dashboardView) => set({ dashboardView }),
      gridDevices: [],
      setGridDevices: (gridDevices) => set({ gridDevices }),
      gridSize: 4,
      setGridSize: (gridSize) => set({ gridSize }),
      gridHideControls: false,
      setGridHideControls: (gridHideControls) => set({ gridHideControls }),
      keyboardLayout: null,
      setKeyboardLayout: (keyboardLayout) => set({ keyboardLayout }),
      prefs: DEFAULT_PREFS,
      setPrefs: (p) => set((s) => ({ prefs: { ...s.prefs, ...p } })),
    }),
    {
      name: 'amt-control-ui',
      // Fill in preferences added after the user's stored state was written.
      merge: (stored, cur) => {
        const s = (stored ?? {}) as Partial<UiState>
        return { ...cur, ...s, prefs: { ...DEFAULT_PREFS, ...s.prefs } }
      },
    },
  ),
)
