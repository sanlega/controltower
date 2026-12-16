import {
  Activity,
  Boxes,
  Cpu,
  Disc3,
  FolderTree,
  LayoutDashboard,
  LayoutGrid,
  LogOut,
  Monitor,
  Power,
  ScrollText,
  Settings,
} from 'lucide-react'
import { NavLink, Outlet } from 'react-router-dom'
import { useOverview, useSessions } from '@/hooks/queries'
import { api } from '@/lib/api'
import { cn } from '@/lib/utils'
import { useAuth } from '@/stores/auth'

const nav = [
  { to: '/', label: 'Panel', icon: LayoutDashboard, end: true },
  { to: '/groups', label: 'Grupos', icon: FolderTree },
  { to: '/multi-kvm', label: 'Multi-KVM', icon: LayoutGrid },
  { to: '/bulk', label: 'Energía y arranque', icon: Power },
  { to: '/media', label: 'Medios virtuales', icon: Disc3 },
  { to: '/inventory', label: 'Inventario', icon: Cpu },
  { to: '/audit', label: 'Eventos y auditoría', icon: ScrollText },
  { to: '/settings', label: 'Configuración', icon: Settings },
]

export function Layout() {
  const { username, clear } = useAuth()
  const ov = useOverview()
  const sessions = useSessions()
  const logout = async () => {
    await api.post('/auth/logout').catch(() => {})
    clear()
  }
  return (
    <div className="flex h-full">
      <aside className="flex w-56 shrink-0 flex-col border-r border-line bg-panel">
        <div className="flex items-center gap-2 px-4 py-4">
          <Monitor className="h-5 w-5 text-accent" />
          <span className="font-semibold tracking-tight">AMT Control</span>
        </div>
        <nav className="flex-1 space-y-0.5 px-2">
          {nav.map((n) => (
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
              {n.label}
            </NavLink>
          ))}
        </nav>
        <div className="space-y-1.5 border-t border-line px-4 py-3 text-xs text-muted">
          <div className="flex items-center gap-1.5">
            <Boxes className="h-3.5 w-3.5" /> {ov.data?.total ?? '–'} equipos · {ov.data?.powered_on ?? '–'} encendidos
          </div>
          <div className="flex items-center gap-1.5">
            <Activity className="h-3.5 w-3.5" /> {sessions.data?.length ?? 0} sesiones remotas
          </div>
          <div className="flex items-center justify-between pt-1">
            <span className="truncate text-fg/80">{username}</span>
            <button onClick={logout} className="cursor-pointer text-muted hover:text-fg" title="Cerrar sesión">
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

export function PageHeader({ title, subtitle, actions }: { title: string; subtitle?: string; actions?: React.ReactNode }) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-3 border-b border-line px-6 py-4">
      <div>
        <h1 className="text-lg font-semibold">{title}</h1>
        {subtitle && <p className="text-sm text-muted">{subtitle}</p>}
      </div>
      <div className="flex flex-wrap items-center gap-2">{actions}</div>
    </div>
  )
}
