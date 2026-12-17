import { useState } from 'react'
import { PageHeader } from '@/components/Layout'
import { Button, Card, CardHeader, ErrorBox, Field, Input, toast } from '@/components/ui'
import { useSettings } from '@/hooks/queries'
import { api } from '@/lib/api'
import { formatBytes } from '@/lib/utils'
import { useAuth, useIsAdmin } from '@/stores/auth'
import { UsersCard } from '@/features/users/UsersCard'
import { TwoFactorCard } from '@/features/twofa/TwoFactorCard'
import { TokensCard } from '@/features/tokens/TokensCard'
import { t } from '@/lib/i18n'
import { NotificationsCard } from '@/features/notify/NotificationsCard'

export function SettingsPage() {
  const isAdmin = useIsAdmin()
  const s = useSettings().data as
    | {
        allowed_cidrs: string[]
        allowed_ports: number[]
        kvm_idle_timeout_seconds: number
        kvm_max_sessions: number
        max_concurrent_polls: number
        media_max_bytes: number
        poll_interval_seconds: number
        secure_cookies: boolean
        session_ttl_hours: number
        version: string
      }
    | undefined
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
      await api.post('/auth/change-password', { current_password: cur, new_password: next })
      toast.ok(t('Contraseña cambiada. Vuelve a iniciar sesión.'))
      clear()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }

  const rows: [string, React.ReactNode][] = s
    ? [
        [t('Versión'), s.version],
        [t('Redes AMT permitidas'), s.allowed_cidrs.join(', ')],
        [t('Puertos AMT permitidos'), s.allowed_ports.join(', ')],
        [t('Intervalo de sondeo'), `${s.poll_interval_seconds} s`],
        [t('Sondeos simultáneos'), s.max_concurrent_polls],
        [t('Máx. sesiones KVM'), s.kvm_max_sessions],
        [t('Cierre KVM por inactividad'), `${Math.round(s.kvm_idle_timeout_seconds / 60)} min`],
        [t('Duración de sesión web'), `${s.session_ttl_hours} h`],
        [t('Cookies seguras (HTTPS)'), s.secure_cookies ? t('Sí') : t('No')],
        [t('Espacio para imágenes'), formatBytes(s.media_max_bytes)],
      ]
    : []

  return (
    <div>
      <PageHeader title={t('Configuración')} subtitle={t('Los parámetros del servidor se cambian con variables de entorno (ver docs/deployment.md).')} />
      <div className="grid gap-4 p-6 lg:grid-cols-2">
        <TwoFactorCard />
        <TokensCard />
        {isAdmin && <UsersCard />}
        {isAdmin && <NotificationsCard />}
        <Card>
          <CardHeader title={t('Servidor')} />
          <div className="px-4 py-2">
            {rows.map(([k, v]) => (
              <div key={k} className="flex justify-between gap-4 py-1 text-sm">
                <span className="text-muted">{k}</span>
                <span className="text-right">{v}</span>
              </div>
            ))}
          </div>
        </Card>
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
      </div>
    </div>
  )
}
