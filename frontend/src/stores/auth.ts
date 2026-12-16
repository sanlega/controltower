import { create } from 'zustand'

interface AuthState {
  username: string | null
  csrf: string | null
  checked: boolean
  set: (username: string, csrf: string) => void
  clear: () => void
  markChecked: () => void
}

// The session itself lives in an HttpOnly cookie; only the CSRF token is kept in memory.
export const useAuth = create<AuthState>((set) => ({
  username: null,
  csrf: null,
  checked: false,
  set: (username, csrf) => set({ username, csrf, checked: true }),
  clear: () => set({ username: null, csrf: null, checked: true }),
  markChecked: () => set({ checked: true }),
}))
