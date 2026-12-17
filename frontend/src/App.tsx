import { useEffect, useRef } from 'react'
import { Navigate, Route, Routes, useLocation, useNavigate } from 'react-router-dom'
import { Layout } from '@/components/Layout'
import { ConfirmHost, Spinner, ToastHost } from '@/components/ui'
import { useLiveEvents } from '@/hooks/queries'
import { api } from '@/lib/api'
import { AuditPage } from '@/pages/Audit'
import { BulkPage } from '@/pages/Bulk'
import { DashboardPage } from '@/pages/Dashboard'
import { DeviceDetailPage } from '@/pages/DeviceDetail'
import { GroupsPage } from '@/pages/Groups'
import { InventoryPage } from '@/pages/Inventory'
import { KvmPage } from '@/pages/Kvm'
import { LoginPage } from '@/pages/Login'
import { MediaPage } from '@/pages/Media'
import { MultiKvmPage } from '@/pages/MultiKvm'
import { PxePage } from '@/pages/Pxe'
import { SettingsPage } from '@/pages/Settings'
import { SolPage } from '@/pages/Sol'
import { TasksPage } from '@/pages/Tasks'
import { useLang } from '@/lib/i18n'
import { type Role, useAuth } from '@/stores/auth'
import { useUi } from '@/stores/ui'

export function App() {
  const { username, checked, set, markChecked } = useAuth()
  const lang = useLang((s) => s.lang)
  useEffect(() => {
    document.documentElement.lang = lang
  }, [lang])
  useTheme()
  useStartPage(!!username)

  useEffect(() => {
    api
      .get<{ username: string; csrf_token: string; role: Role }>('/auth/me')
      .then((r) => set(r.username, r.csrf_token, r.role))
      .catch(() => markChecked())
  }, [set, markChecked])

  useLiveEvents(!!username)

  if (!checked) {
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner className="h-6 w-6" />
      </div>
    )
  }

  // Remount the whole tree on language change so every t() call re-renders.
  return (
    <div key={lang} className="contents">
      {!username ? (
        <LoginPage />
      ) : (
        <Routes>
          {/* Full-screen consoles live outside the sidebar layout. */}
          <Route path="/kvm/:id" element={<KvmPage />} />
          <Route path="/sol/:id" element={<SolPage />} />
          <Route element={<Layout />}>
            <Route index element={<DashboardPage />} />
            <Route path="/devices/:id" element={<DeviceDetailPage />} />
            <Route path="/groups" element={<GroupsPage />} />
            <Route path="/multi-kvm" element={<MultiKvmPage />} />
            <Route path="/bulk" element={<BulkPage />} />
            <Route path="/tasks" element={<TasksPage />} />
            <Route path="/media" element={<MediaPage />} />
            <Route path="/pxe" element={<PxePage />} />
            <Route path="/inventory" element={<InventoryPage />} />
            <Route path="/audit" element={<AuditPage />} />
            <Route path="/settings" element={<SettingsPage />} />
            <Route path="*" element={<Navigate to="/" replace />} />
          </Route>
        </Routes>
      )}
      <ConfirmHost />
      <ToastHost />
    </div>
  )
}

function useTheme() {
  const theme = useUi((s) => s.prefs.theme)
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: light)')
    const apply = () => {
      const light = theme === 'light' || (theme === 'system' && mq.matches)
      document.documentElement.classList.toggle('light', light)
      document.querySelector('meta[name="theme-color"]')?.setAttribute('content', light ? '#f4f6f9' : '#0b0f14')
    }
    apply()
    mq.addEventListener('change', apply)
    return () => mq.removeEventListener('change', apply)
  }, [theme])
}

/** Once per page load, open the preferred start page instead of the dashboard. */
function useStartPage(signedIn: boolean) {
  const nav = useNavigate()
  const loc = useLocation()
  const done = useRef(false)
  useEffect(() => {
    if (!signedIn || done.current) return
    done.current = true
    const start = useUi.getState().prefs.startPage
    if (loc.pathname === '/' && start !== '/') nav(start, { replace: true })
  }, [signedIn, loc.pathname, nav])
}
