import { useQueryClient } from '@tanstack/react-query'
import { RotateCcw, Server } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Button, Card, CardHeader, ErrorBox, Field, Input, toast } from '@/components/ui'
import { useSettings } from '@/hooks/queries'
import { api } from '@/lib/api'
import { t } from '@/lib/i18n'
import { useIsAdmin } from '@/stores/auth'

type Key =
  | 'poll_interval_seconds'
  | 'max_concurrent_polls'
  | 'kvm_max_sessions'
  | 'kvm_idle_timeout_seconds'
  | 'session_ttl_hours'
  | 'media_max_bytes'
  | 'history_retention_days'
type Values = Record<Key, number>
export type ServerSettings = {
  values: Values
  defaults: Values
  overrides: Record<Key, number | null>
  allowed_cidrs: string[]
  allowed_ports: number[]
  secure_cookies: boolean
  tailscale_login: boolean
  version: string
}

const GB = 1024 ** 3
// Field, label, unit shown, factor from the shown unit to the API unit, hint.
const FIELDS: [Key, string, string, number, string][] = [
  ['poll_interval_seconds', 'Intervalo de sondeo', 's', 1, 'Cada cuánto se pregunta a cada equipo su estado (5–3600 s).'],
  ['max_concurrent_polls', 'Sondeos simultáneos', '', 1, 'Equipos consultados a la vez (1–256).'],
  ['kvm_max_sessions', 'Máx. sesiones KVM', '', 1, 'Consolas KVM abiertas a la vez en todo el servidor (1–64).'],
  ['kvm_idle_timeout_seconds', 'Cierre KVM/SOL por inactividad', 'min', 60, 'Se aplica a las consolas que se abran a partir de ahora (1–1440 min).'],
  ['session_ttl_hours', 'Duración de sesión web', 'h', 1, 'Se aplica a los próximos inicios de sesión (1–720 h).'],
  ['media_max_bytes', 'Espacio para imágenes', 'GB', GB, 'Límite total de las ISO e imágenes guardadas (mín. 1 GB).'],
  ['history_retention_days', 'Retención del historial', 'días', 1, 'Días de historial de estado que se guardan (1–365).'],
]

const shown = (k: Key, v: number) => String(Math.round((v / FIELDS.find((f) => f[0] === k)![3]) * 100) / 100)

/** Server settings: admins change them live; env variables give the defaults. */
export function ServerCard() {
  const isAdmin = useIsAdmin()
  const qc = useQueryClient()
  const s = useSettings().data as ServerSettings | undefined
  const [form, setForm] = useState<Partial<Record<Key, string>>>({})
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!s) return
    const f: Partial<Record<Key, string>> = {}
    for (const [k] of FIELDS) f[k] = s.overrides[k] == null ? '' : shown(k, s.overrides[k]!)
    setForm(f)
  }, [s])

  if (!s) return null
  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      const body: Record<string, number | null> = {}
      for (const [k, , , factor] of FIELDS) {
        const v = form[k]?.trim()
        body[k] = v ? Math.round(Number(v.replace(',', '.')) * factor) : null
      }
      await api.put('/settings', body)
      toast.ok(t('Ajustes guardados y aplicados'))
      qc.invalidateQueries({ queryKey: ['settings'] })
      qc.invalidateQueries({ queryKey: ['overview'] })
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader title={t('Servidor')} icon={<Server className="h-4 w-4 text-accent" />} />
      <div className="space-y-3 p-4">
        <p className="text-xs text-muted">
          {isAdmin
            ? t('Vacío = valor de las variables de entorno. Los cambios se aplican al momento, sin reiniciar.')
            : t('Solo un administrador puede cambiar estos valores.')}
        </p>
        <div className="grid gap-3 sm:grid-cols-2">
          {FIELDS.map(([k, label, unit, , hint]) => (
            <Field key={k} label={unit ? `${t(label)} (${t(unit)})` : t(label)} hint={t(hint)}>
              <div className="flex gap-1">
                <Input
                  inputMode="decimal"
                  disabled={!isAdmin}
                  value={form[k] ?? ''}
                  placeholder={`${shown(k, s.defaults[k])} · ${t('por defecto')}`}
                  onChange={(e) => setForm((f) => ({ ...f, [k]: e.target.value }))}
                />
                {isAdmin && form[k] && (
                  <Button size="sm" variant="ghost" title={t('Volver al valor por defecto')} onClick={() => setForm((f) => ({ ...f, [k]: '' }))}>
                    <RotateCcw className="h-4 w-4" />
                  </Button>
                )}
              </div>
            </Field>
          ))}
        </div>
        <ErrorBox error={error} />
        {isAdmin && (
          <Button variant="primary" loading={busy} onClick={save}>
            {t('Guardar')}
          </Button>
        )}
        <div className="border-t border-line pt-3">
          <p className="mb-1 text-xs text-muted">{t('Solo con variables de entorno (por seguridad):')}</p>
          {(
            [
              [t('Redes AMT permitidas'), s.allowed_cidrs.join(', ')],
              [t('Puertos AMT permitidos'), s.allowed_ports.join(', ')],
              [t('Cookies seguras (HTTPS)'), s.secure_cookies ? t('Sí') : t('No')],
              [t('Inicio de sesión con Tailscale'), s.tailscale_login ? t('Sí') : t('No')],
              [t('Versión'), s.version],
            ] as const
          ).map(([k, v]) => (
            <div key={k} className="flex justify-between gap-4 py-1 text-sm">
              <span className="text-muted">{k}</span>
              <span className="text-right">{v}</span>
            </div>
          ))}
        </div>
      </div>
    </Card>
  )
}
