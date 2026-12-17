import { useQuery, useQueryClient } from '@tanstack/react-query'
import { MonitorSmartphone, X } from 'lucide-react'
import { Badge, Button, Card, CardHeader, confirmAction, toast } from '@/components/ui'
import { api, errorMessage } from '@/lib/api'
import { t } from '@/lib/i18n'
import { timeAgo } from '@/lib/utils'

type Session = {
  id: string
  created_at: string
  last_seen_at: string
  ip: string | null
  user_agent: string | null
  method: string | null
  current: boolean
}

/** "Chrome · Windows" from a user agent; enough to recognise a browser. */
export function describeAgent(ua: string | null): string {
  if (!ua) return t('Navegador desconocido')
  const browser = /Edg\//.test(ua)
    ? 'Edge'
    : /Firefox\//.test(ua)
      ? 'Firefox'
      : /Chrome\//.test(ua)
        ? 'Chrome'
        : /Safari\//.test(ua)
          ? 'Safari'
          : /curl\//.test(ua)
            ? 'curl'
            : null
  const os = /Windows/.test(ua)
    ? 'Windows'
    : /iPhone|iPad/.test(ua)
      ? 'iOS'
      : /Android/.test(ua)
        ? 'Android'
        : /Mac OS X/.test(ua)
          ? 'macOS'
          : /Linux/.test(ua)
            ? 'Linux'
            : null
  return [browser, os].filter(Boolean).join(' · ') || ua.slice(0, 40)
}

export function SessionsCard() {
  const qc = useQueryClient()
  const q = useQuery({
    queryKey: ['my-sessions'],
    queryFn: () => api.get<Session[]>('/auth/sessions'),
  })
  const others = (q.data ?? []).filter((s) => !s.current).length
  const refresh = () => qc.invalidateQueries({ queryKey: ['my-sessions'] })

  const end = async (s: Session) => {
    try {
      await api.del(`/auth/sessions/${s.id}`)
      toast.ok(t('Sesión cerrada'))
      refresh()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  const endOthers = async () => {
    if (
      !(await confirmAction({
        title: t('¿Cerrar las demás sesiones?'),
        message: t('Se cerrará la sesión en todos los navegadores menos en este.'),
        danger: true,
      }))
    )
      return
    try {
      const r = await api.post<{ revoked: number }>('/auth/sessions/revoke-others')
      toast.ok(t('{n} sesiones cerradas', { n: r.revoked }))
      refresh()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  return (
    <Card>
      <CardHeader
        title={t('Mis sesiones abiertas')}
        icon={<MonitorSmartphone className="h-4 w-4 text-accent" />}
        actions={
          others > 0 && (
            <Button size="sm" variant="danger" onClick={endOthers}>
              {t('Cerrar las demás')}
            </Button>
          )
        }
      />
      <ul className="divide-y divide-line">
        {(q.data ?? []).map((s) => (
          <li key={s.id} className="flex items-center gap-3 px-4 py-2.5 text-sm">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <span className="truncate">{describeAgent(s.user_agent)}</span>
                {s.current && <Badge tone="accent">{t('Este navegador')}</Badge>}
                {s.method === 'tailscale' && <Badge tone="idle">Tailscale</Badge>}
              </div>
              <div className="text-xs text-muted">
                {s.ip ?? '–'} · {t('activa {ago}', { ago: timeAgo(s.last_seen_at) })} · {t('desde {ago}', { ago: timeAgo(s.created_at) })}
              </div>
            </div>
            {!s.current && (
              <Button size="icon" variant="ghost" title={t('Cerrar esta sesión')} onClick={() => end(s)}>
                <X className="h-4 w-4" />
              </Button>
            )}
          </li>
        ))}
      </ul>
    </Card>
  )
}
