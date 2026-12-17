import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Trash2, UserPlus } from 'lucide-react'
import { useState } from 'react'
import { Badge, Button, Card, CardHeader, confirmAction, ErrorBox, Input, Select, toast } from '@/components/ui'
import { api, errorMessage } from '@/lib/api'
import { t } from '@/lib/i18n'
import type { Role } from '@/stores/auth'
import { useAuth } from '@/stores/auth'

type User = { id: string; username: string; role: Role; created_at: string; totp_enabled: boolean; tailscale_login: string | null }

export const roleLabel = (r: Role) => (r === 'admin' ? t('Administrador') : r === 'operator' ? t('Operador') : t('Solo lectura'))

const RoleSelect = ({ value, onChange }: { value: Role; onChange: (r: Role) => void }) => (
  <Select value={value} onChange={(e) => onChange(e.target.value as Role)}>
    <option value="admin">{roleLabel('admin')}</option>
    <option value="operator">{roleLabel('operator')}</option>
    <option value="viewer">{roleLabel('viewer')}</option>
  </Select>
)

/** Admin-only user management. */
export function UsersCard() {
  const qc = useQueryClient()
  const me = useAuth((s) => s.username)
  const users = useQuery({ queryKey: ['users'], queryFn: () => api.get<User[]>('/users') })
  const [f, setF] = useState({ username: '', password: '', role: 'operator' as Role })
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const refresh = () => qc.invalidateQueries({ queryKey: ['users'] })

  const create = async () => {
    setBusy(true)
    setError(null)
    try {
      await api.post('/users', f)
      toast.ok(t('Usuario creado'))
      setF({ username: '', password: '', role: 'operator' })
      refresh()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }
  const act = async (fn: () => Promise<unknown>, ok: string) => {
    try {
      await fn()
      toast.ok(ok)
      refresh()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  return (
    <Card>
      <CardHeader title={t('Usuarios')} />
      <div className="space-y-3 p-4">
        <p className="text-xs text-muted">
          {t('Operador: maneja los equipos (energía, arranque, KVM, SOL, medios, tareas). Solo lectura: consulta. Solo los administradores gestionan usuarios, equipos, notificaciones y la configuración de AMT.')}
        </p>
        <ErrorBox error={users.error} />
        <ul className="divide-y divide-line rounded-md border border-line">
          {users.data?.map((u) => (
            <li key={u.id} className="flex flex-wrap items-center gap-2 px-3 py-2 text-sm">
              <span className="min-w-32 flex-1 truncate">
                {u.username}
                {u.username === me && <span className="ml-1 text-xs text-muted">({t('tú')})</span>}
                {u.totp_enabled && (
                  <Badge tone="ok" className="ml-2">
                    2FA
                  </Badge>
                )}
              </span>
              {u.totp_enabled && u.username !== me && (
                <Button
                  size="sm"
                  variant="ghost"
                  title={t('Para cuando el usuario pierde el móvil: podrá entrar solo con la contraseña y volver a configurarla.')}
                  onClick={async () => {
                    if (await confirmAction({ title: t('¿Quitar la verificación en dos pasos de {name}?', { name: u.username }), message: t('Podrá entrar solo con la contraseña y volver a configurarla.') }))
                      await act(() => api.patch(`/users/${u.id}`, { reset_2fa: true }), t('Verificación en dos pasos quitada'))
                  }}
                >
                  {t('Quitar 2FA')}
                </Button>
              )}
              <div className="w-40">
                <RoleSelect value={u.role} onChange={(role) => act(() => api.patch(`/users/${u.id}`, { role }), t('Rol cambiado'))} />
              </div>
              <Button
                size="sm"
                variant="ghost"
                title={u.tailscale_login ?? t('Sin Tailscale')}
                onClick={async () => {
                  const tl = window.prompt(t('Login de Tailscale que puede entrar como {name} (p. ej. ana@github). Vacío = ninguno.', { name: u.username }), u.tailscale_login ?? '')
                  if (tl !== null) await act(() => api.patch(`/users/${u.id}`, { tailscale_login: tl }), t('Tailscale actualizado'))
                }}
              >
                {u.tailscale_login ? <span className="text-accent">Tailscale</span> : 'Tailscale'}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onClick={async () => {
                  const pw = window.prompt(t('Nueva contraseña para {name} (mínimo 10 caracteres)', { name: u.username }))
                  if (pw) await act(() => api.patch(`/users/${u.id}`, { password: pw }), t('Contraseña cambiada'))
                }}
              >
                {t('Contraseña')}
              </Button>
              <Button
                size="icon"
                variant="ghost"
                disabled={u.username === me}
                title={t('Borrar')}
                onClick={async () => {
                  if (await confirmAction({ title: t('¿Borrar el usuario {name}?', { name: u.username }), message: t('Se cerrarán sus sesiones abiertas.'), danger: true }))
                    await act(() => api.del(`/users/${u.id}`), t('Usuario borrado'))
                }}
              >
                <Trash2 className="h-4 w-4" />
              </Button>
            </li>
          ))}
        </ul>
        <div className="grid grid-cols-[1fr_1fr_10rem_auto] gap-2">
          <Input placeholder={t('Usuario')} value={f.username} onChange={(e) => setF((s) => ({ ...s, username: e.target.value }))} />
          <Input type="password" autoComplete="new-password" placeholder={t('Contraseña (mín. 10)')} value={f.password} onChange={(e) => setF((s) => ({ ...s, password: e.target.value }))} />
          <RoleSelect value={f.role} onChange={(role) => setF((s) => ({ ...s, role }))} />
          <Button variant="primary" loading={busy} disabled={!f.username || f.password.length < 10} onClick={create}>
            <UserPlus className="h-4 w-4" />
          </Button>
        </div>
        <ErrorBox error={error} />
      </div>
    </Card>
  )
}
