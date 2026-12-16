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
    }),
    { name: 'amt-control-ui' },
  ),
)
