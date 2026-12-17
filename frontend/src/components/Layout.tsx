import {
  Activity,
  Boxes,
  CalendarClock,
  Cpu,
  Disc3,
  FolderTree,
  LayoutDashboard,
  LayoutGrid,
  LogOut,
  Menu,
  Monitor,
  Network,
  Power,
  ScrollText,
  Settings,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { NavLink, Outlet, useLocation } from 'react-router-dom'
import { useOverview, useSessions } from '@/hooks/queries'
import { api } from '@/lib/api'
import { cn } from '@/lib/utils'
import { LANGS, t, useLang } from '@/lib/i18n'
import { useAuth } from '@/stores/auth'
import { roleLabel } from '@/features/users/UsersCard'

export const nav = [
  { to: '/', label: 'Panel', icon: LayoutDashboard, end: true },
  { to: '/groups', label: 'Grupos', icon: FolderTree },
  { to: '/multi-kvm', label: 'Multi-KVM', icon: LayoutGrid },
  { to: '/bulk', label: 'Energía y arranque', icon: Power },
  { to: '/tasks', label: 'Tareas programadas', icon: CalendarClock },
  { to: '/media', label: 'Medios virtuales', icon: Disc3 },
  { to: '/pxe', label: 'Arranque en red', icon: Network },
  { to: '/inventory', label: 'Inventario', icon: Cpu },
  { to: '/audit', label: 'Eventos y auditoría', icon: ScrollText, admin: true },
  { to: '/settings', label: 'Configuración', icon: Settings },
]

export function Layout() {
  const { username, role, clear } = useAuth()
  const ov = useOverview()
  const sessions = useSessions()
  const logout = async () => {
    await api.post('/auth/logout').catch(() => {})
    clear()
  }
  // Phones: the sidebar becomes a drawer behind a top bar; it closes on every navigation.
  const [open, setOpen] = useState(false)
  const loc = useLocation()
  useEffect(() => setOpen(false), [loc.pathname, loc.search])
  return (
    <div className="flex h-full flex-col md:flex-row">
      <header className="flex shrink-0 items-center gap-2 border-b border-line bg-panel px-2 py-1.5 md:hidden">
        <button onClick={() => setOpen(true)} className="cursor-pointer rounded-md p-2 text-muted hover:text-fg" aria-label={t('Menú')}>
          <Menu className="h-5 w-5" />
        </button>
        <Monitor className="h-5 w-5 text-accent" />
        <span className="font-semibold tracking-tight">AMT Control</span>
      </header>
      {open && <div className="fixed inset-0 z-40 bg-black/50 md:hidden" onClick={() => setOpen(false)} />}
      <aside
        className={cn(
          'fixed inset-y-0 left-0 z-50 flex w-64 shrink-0 flex-col border-r border-line bg-panel transition-transform md:static md:w-56 md:translate-x-0',
          open ? 'translate-x-0' : '-translate-x-full',
        )}
      >
        <div className="flex items-center gap-2 px-4 py-4">
          <Monitor className="h-5 w-5 text-accent" />
          <span className="font-semibold tracking-tight">AMT Control</span>
        </div>
        <nav className="flex-1 space-y-0.5 overflow-y-auto px-2">
          {nav.filter((n) => !n.admin || role === 'admin').map((n) => (
            <NavLink
              key={n.to}
              to={n.to}
              end={n.end}
              className={({ isActive }) =>
                cn(
                  'flex items-center gap-2.5 rounded-md px-2.5 py-2 text-sm text-muted hover:bg-panel-2 hover:text-fg',
                  isActive && 'bg-cyan-500/10 text-accent hover:text-accent',
                )
              }
            >
              <n.icon className="h-4 w-4" />
              {t(n.label)}
            </NavLink>
          ))}
        </nav>
        <div className="space-y-1.5 border-t border-line px-4 py-3 text-xs text-muted">
          <div className="flex items-center gap-1.5">
            <Boxes className="h-3.5 w-3.5" /> {t('{total} equipos · {on} encendidos', { total: ov.data?.total ?? '–', on: ov.data?.powered_on ?? '–' })}
          </div>
          <div className="flex items-center gap-1.5">
            <Activity className="h-3.5 w-3.5" /> {t('{n} sesiones remotas', { n: sessions.data?.length ?? 0 })}
          </div>
          <div className="flex items-center justify-between pt-1">
            <span className="truncate text-fg/80" title={role ? roleLabel(role) : undefined}>
              {username}
            </span>
            <LangSwitch />
            <button onClick={logout} className="cursor-pointer text-muted hover:text-fg" title={t('Cerrar sesión')}>
              <LogOut className="h-4 w-4" />
            </button>
          </div>
        </div>
      </aside>
      <main className="min-w-0 flex-1 overflow-auto">
        <Outlet />
      </main>
    </div>
  )
}

export function LangSwitch() {
  const { lang, setLang } = useLang()
  return (
    <select
      value={lang}
      onChange={(e) => setLang(e.target.value as typeof lang)}
      className="ml-auto mr-2 cursor-pointer rounded border border-line bg-bg px-1 py-0.5 text-[11px] text-muted"
      aria-label="Language"
    >
      {LANGS.map((l) => (
        <option key={l.id} value={l.id}>
          {l.label}
        </option>
      ))}
    </select>
  )
}

export function PageHeader({ title, subtitle, actions }: { title: string; subtitle?: string; actions?: React.ReactNode }) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-3 border-b border-line px-4 md:px-6 py-4">
      <div>
        <h1 className="text-lg font-semibold">{title}</h1>
        {subtitle && <p className="text-sm text-muted">{subtitle}</p>}
      </div>
      <div className="flex flex-wrap items-center gap-2">{actions}</div>
    </div>
  )
}
