import { useState } from 'react'
import { useSearchParams } from 'react-router-dom'
import { PageHeader } from '@/components/Layout'
import { Button, Card, CardHeader, ErrorBox, Field, Input, toast } from '@/components/ui'
import { api } from '@/lib/api'
import { cn } from '@/lib/utils'
import { useAuth, useIsAdmin } from '@/stores/auth'
import { UsersCard } from '@/features/users/UsersCard'
import { TwoFactorCard } from '@/features/twofa/TwoFactorCard'
import { TokensCard } from '@/features/tokens/TokensCard'
import { PreferencesCard } from '@/features/settings/PreferencesCard'
import { ServerCard } from '@/features/settings/ServerCard'
import { SessionsCard } from '@/features/settings/SessionsCard'
import { t } from '@/lib/i18n'
import { NotificationsCard } from '@/features/notify/NotificationsCard'

const TABS = [
  { id: 'account', label: 'Cuenta', admin: false },
  { id: 'security', label: 'Seguridad', admin: false },
  { id: 'server', label: 'Servidor', admin: false },
  { id: 'users', label: 'Usuarios', admin: true },
  { id: 'notifications', label: 'Notificaciones', admin: true },
] as const

export function SettingsPage() {
  const isAdmin = useIsAdmin()
  const [params, setParams] = useSearchParams()
  const tabs = TABS.filter((x) => !x.admin || isAdmin)
  const tab = tabs.find((x) => x.id === params.get('tab'))?.id ?? 'account'

  return (
    <div>
      <PageHeader title={t('Configuración')} />
      <div role="tablist" className="flex gap-1 overflow-x-auto border-b border-line px-4 md:px-6">
        {tabs.map((x) => (
          <button
            key={x.id}
            role="tab"
            aria-selected={tab === x.id}
            onClick={() => setParams({ tab: x.id }, { replace: true })}
            className={cn(
              '-mb-px cursor-pointer whitespace-nowrap border-b-2 px-3 py-2.5 text-sm',
              tab === x.id ? 'border-accent text-fg' : 'border-transparent text-muted hover:text-fg',
            )}
          >
            {t(x.label)}
          </button>
        ))}
      </div>
      <div className="grid items-start gap-4 p-4 md:p-6 lg:grid-cols-2">
        {tab === 'account' && (
          <>
            <PreferencesCard />
            <PasswordCard />
          </>
        )}
        {tab === 'security' && (
          <>
            <TwoFactorCard />
            <SessionsCard />
            <TokensCard />
          </>
        )}
        {tab === 'server' && <ServerCard />}
        {tab === 'users' && <UsersCard />}
        {tab === 'notifications' && <NotificationsCard />}
      </div>
    </div>
  )
}

function PasswordCard() {
  const clear = useAuth((x) => x.clear)
  const [cur, setCur] = useState('')
  const [next, setNext] = useState('')
  const [rep, setRep] = useState('')
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)

  const change = async () => {
    if (next !== rep) return setError(new Error(t('Las contraseñas nuevas no coinciden')))
    setBusy(true)
    setError(null)
    try {
      await api.post('/auth/change-password', {
        current_password: cur,
        new_password: next,
      })
      toast.ok(t('Contraseña cambiada. Vuelve a iniciar sesión.'))
      clear()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader title={t('Cambiar mi contraseña')} />
      <div className="space-y-3 p-4">
        <Field label={t('Contraseña actual')}>
          <Input type="password" autoComplete="current-password" value={cur} onChange={(e) => setCur(e.target.value)} />
        </Field>
        <Field label={t('Nueva contraseña')} hint={t('Mínimo 10 caracteres.')}>
          <Input type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
        </Field>
        <Field label={t('Repite la nueva contraseña')}>
          <Input type="password" autoComplete="new-password" value={rep} onChange={(e) => setRep(e.target.value)} />
        </Field>
        <ErrorBox error={error} />
        <Button variant="primary" loading={busy} disabled={!cur || next.length < 10} onClick={change}>
          {t('Cambiar contraseña')}
        </Button>
      </div>
    </Card>
  )
}
