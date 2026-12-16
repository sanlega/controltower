import { useState } from 'react'
import { PageHeader } from '@/components/Layout'
import { Button, Card, CardHeader, ErrorBox, Field, Input, toast } from '@/components/ui'
import { useSettings } from '@/hooks/queries'
import { api } from '@/lib/api'
import { formatBytes } from '@/lib/utils'
import { useAuth } from '@/stores/auth'

export function SettingsPage() {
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
    if (next !== rep) return setError(new Error('Las contraseñas nuevas no coinciden'))
    setBusy(true)
    setError(null)
    try {
      await api.post('/auth/change-password', { current_password: cur, new_password: next })
      toast.ok('Contraseña cambiada. Vuelve a iniciar sesión.')
      clear()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }

  const rows: [string, React.ReactNode][] = s
    ? [
        ['Versión', s.version],
        ['Redes AMT permitidas', s.allowed_cidrs.join(', ')],
        ['Puertos AMT permitidos', s.allowed_ports.join(', ')],
        ['Intervalo de sondeo', `${s.poll_interval_seconds} s`],
        ['Sondeos simultáneos', s.max_concurrent_polls],
        ['Máx. sesiones KVM', s.kvm_max_sessions],
        ['Cierre KVM por inactividad', `${Math.round(s.kvm_idle_timeout_seconds / 60)} min`],
        ['Duración de sesión web', `${s.session_ttl_hours} h`],
        ['Cookies seguras (HTTPS)', s.secure_cookies ? 'Sí' : 'No'],
        ['Espacio para imágenes', formatBytes(s.media_max_bytes)],
      ]
    : []

  return (
    <div>
      <PageHeader title="Configuración" subtitle="Los parámetros del servidor se cambian con variables de entorno (ver docs/deployment.md)." />
      <div className="grid gap-4 p-6 lg:grid-cols-2">
        <Card>
          <CardHeader title="Servidor" />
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
          <CardHeader title="Cambiar contraseña de administrador" />
          <div className="space-y-3 p-4">
            <Field label="Contraseña actual">
              <Input type="password" autoComplete="current-password" value={cur} onChange={(e) => setCur(e.target.value)} />
            </Field>
            <Field label="Nueva contraseña" hint="Mínimo 10 caracteres.">
              <Input type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
            </Field>
            <Field label="Repite la nueva contraseña">
              <Input type="password" autoComplete="new-password" value={rep} onChange={(e) => setRep(e.target.value)} />
            </Field>
            <ErrorBox error={error} />
            <Button variant="primary" loading={busy} disabled={!cur || next.length < 10} onClick={change}>
              Cambiar contraseña
            </Button>
          </div>
        </Card>
      </div>
    </div>
  )
}
