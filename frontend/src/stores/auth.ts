import { create } from 'zustand'

export type Role = 'admin' | 'operator' | 'viewer'

interface AuthState {
  username: string | null
  csrf: string | null
  role: Role | null
  checked: boolean
  set: (username: string, csrf: string, role: Role) => void
  clear: () => void
  markChecked: () => void
}

// The session itself lives in an HttpOnly cookie; only the CSRF token is kept in memory.
export const useAuth = create<AuthState>((set) => ({
  username: null,
  csrf: null,
  role: null,
  checked: false,
  set: (username, csrf, role) => set({ username, csrf, role, checked: true }),
  clear: () => set({ username: null, csrf: null, role: null, checked: true }),
  markChecked: () => set({ checked: true }),
}))

/** UI hints only: the server enforces every role check. */
export const useIsAdmin = () => useAuth((s) => s.role === 'admin')
export const useCanOperate = () => useAuth((s) => s.role === 'admin' || s.role === 'operator')
