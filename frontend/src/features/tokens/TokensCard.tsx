import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, KeyRound, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { Button, Card, CardHeader, confirmAction, ErrorBox, Input, Select, toast } from '@/components/ui'
import { roleLabel } from '@/features/users/UsersCard'
import { api, errorMessage } from '@/lib/api'
import { t } from '@/lib/i18n'
import { timeAgo } from '@/lib/utils'
import { type Role, useAuth } from '@/stores/auth'

type Token = { id: string; name: string; role: Role; created_at: string; last_used_at: string | null }
const ORDER: Role[] = ['viewer', 'operator', 'admin']

const mcpCmd = (token: string) => `claude mcp add --transport http amt-control ${location.origin}/mcp --header "Authorization: Bearer ${token}"`

/** Own API tokens (scripts, Home Assistant). The secret is shown once, right after creating it. */
export function TokensCard() {
  const qc = useQueryClient()
  const myRole = useAuth((s) => s.role) ?? 'viewer'
  const roles = ORDER.slice(0, ORDER.indexOf(myRole) + 1)
  const tokens = useQuery({ queryKey: ['tokens'], queryFn: () => api.get<Token[]>('/tokens') })
  const [name, setName] = useState('')
  const [role, setRole] = useState<Role>(roles.includes('operator') ? 'operator' : 'viewer')
  const [created, setCreated] = useState<string | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)

  const create = async () => {
    setBusy(true)
    setError(null)
    try {
      const r = await api.post<{ token: string }>('/tokens', { name, role })
      setCreated(r.token)
      setName('')
      qc.invalidateQueries({ queryKey: ['tokens'] })
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }
  const remove = async (tk: Token) => {
    if (!(await confirmAction({ title: t('¿Revocar el token {name}?', { name: tk.name }), message: t('Lo que lo use dejará de funcionar al momento.'), danger: true }))) return
    try {
      await api.del(`/tokens/${tk.id}`)
      toast.ok(t('Token revocado'))
      qc.invalidateQueries({ queryKey: ['tokens'] })
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  return (
    <Card>
      <CardHeader title={t('Tokens de API')} icon={<KeyRound className="h-4 w-4 text-accent" />} />
      <div className="space-y-3 p-4">
        <p className="text-xs text-muted">
          {t('Para scripts y Home Assistant: cabecera «Authorization: Bearer <token>». El token actúa como tú, con el rol que elijas (nunca más que el tuyo). Ejemplos en docs/deployment.md.')}
        </p>
        <p className="text-xs text-muted">
          {t('Para agentes de IA (MCP): servidor HTTP en {url} con la misma cabecera. Con un token de operador la IA puede encender, apagar, arrancar y montar imágenes.', { url: `${location.origin}/mcp` })}
        </p>
        {created && (
          <div className="space-y-2 rounded-md border border-amber-500/40 bg-amber-500/10 p-3 text-sm">
            <p>{t('Cópialo ahora: no se volverá a mostrar.')}</p>
            <div className="flex gap-2">
              <code className="flex-1 break-all rounded bg-panel-2 px-2 py-1 font-mono text-xs">{created}</code>
              <Button
                size="icon"
                variant="ghost"
                title={t('Copiar')}
                onClick={() => navigator.clipboard.writeText(created).then(() => toast.ok(t('Copiado')))}
              >
                <Copy className="h-4 w-4" />
              </Button>
            </div>
            <p className="text-xs text-muted">{t('Para conectarlo a Claude Code:')}</p>
            <div className="flex gap-2">
              <code className="flex-1 break-all rounded bg-panel-2 px-2 py-1 font-mono text-xs">{mcpCmd(created)}</code>
              <Button size="icon" variant="ghost" title={t('Copiar')} onClick={() => navigator.clipboard.writeText(mcpCmd(created)).then(() => toast.ok(t('Copiado')))}>
                <Copy className="h-4 w-4" />
              </Button>
            </div>
            <Button size="sm" variant="ghost" onClick={() => setCreated(null)}>
              {t('Hecho')}
            </Button>
          </div>
        )}
        <ErrorBox error={tokens.error} />
        {!!tokens.data?.length && (
          <ul className="divide-y divide-line rounded-md border border-line">
            {tokens.data.map((tk) => (
              <li key={tk.id} className="flex items-center gap-2 px-3 py-2 text-sm">
                <span className="flex-1 truncate">{tk.name}</span>
                <span className="text-xs text-muted">{roleLabel(tk.role)}</span>
                <span className="w-32 text-right text-xs text-muted">
                  {tk.last_used_at ? t('usado {when}', { when: timeAgo(tk.last_used_at) }) : t('sin usar')}
                </span>
                <Button size="icon" variant="ghost" title={t('Revocar')} onClick={() => remove(tk)}>
                  <Trash2 className="h-4 w-4" />
                </Button>
              </li>
            ))}
          </ul>
        )}
        <div className="grid grid-cols-[1fr_10rem_auto] gap-2">
          <Input placeholder={t('Nombre (p. ej. Home Assistant)')} value={name} onChange={(e) => setName(e.target.value)} />
          <Select value={role} onChange={(e) => setRole(e.target.value as Role)}>
            {roles.map((r) => (
              <option key={r} value={r}>
                {roleLabel(r)}
              </option>
            ))}
          </Select>
          <Button variant="primary" loading={busy} disabled={!name.trim()} onClick={create}>
            {t('Crear')}
          </Button>
        </div>
        <ErrorBox error={error} />
      </div>
    </Card>
  )
}
