import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Bell, Pencil, Plus, Send, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { Badge, Button, Card, CardHeader, confirmAction, Dialog, Empty, ErrorBox, Field, Input, Select, toast } from '@/components/ui'
import { api, errorMessage } from '@/lib/api'
import { t } from '@/lib/i18n'
import { tr } from '@/lib/utils'

type Kind = 'ntfy' | 'telegram' | 'webhook'
interface Channel {
  id: string
  kind: Kind
  name: string
  target: string
  events: string[]
  enabled: boolean
  has_secret: boolean
}

const EVENT_LABEL: Record<string, string> = tr({
  device_down: 'Un equipo deja de responder (AMT)',
  device_up: 'Un equipo vuelve a responder',
  power_change: 'Cambio de energía (encendido/apagado)',
  bulk_failed: 'Fallos en una operación masiva',
  task_failed: 'Fallos en una tarea programada',
})
const KIND_LABEL: Record<Kind, string> = { ntfy: 'ntfy', telegram: 'Telegram', webhook: 'Webhook' }
const TARGET = (k: Kind) =>
  k === 'ntfy'
    ? { label: t('URL del tema'), hint: t('Por ejemplo https://ntfy.sh/mi-tema-secreto'), placeholder: 'https://ntfy.sh/…' }
    : k === 'telegram'
      ? { label: t('chat_id'), hint: t('Tu id de usuario o el de un grupo donde esté el bot.'), placeholder: '123456789' }
      : { label: t('URL'), hint: t('Recibe un POST JSON {event, title, message, at}.'), placeholder: 'https://…' }
const SECRET = (k: Kind) => (k === 'telegram' ? t('Token del bot') : t('Token de acceso (opcional, Bearer)'))

function ChannelForm({ ch, events, onClose }: { ch: Channel | null; events: string[]; onClose: () => void }) {
  const qc = useQueryClient()
  const [kind, setKind] = useState<Kind>(ch?.kind ?? 'ntfy')
  const [name, setName] = useState(ch?.name ?? '')
  const [target, setTarget] = useState(ch?.target ?? '')
  const [secret, setSecret] = useState('')
  const [sel, setSel] = useState<string[]>(ch?.events ?? events)
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const save = async () => {
    setBusy(true)
    setError(null)
    const body: Record<string, unknown> = { name, target, events: sel }
    if (secret) body.secret = secret
    try {
      if (ch) await api.patch(`/notifications/channels/${ch.id}`, body)
      else await api.post('/notifications/channels', { ...body, kind })
      qc.invalidateQueries({ queryKey: ['notify'] })
      onClose()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }
  const tg = TARGET(kind)
  return (
    <Dialog
      open
      onClose={onClose}
      title={ch ? t('Editar canal') : t('Nuevo canal de notificación')}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t('Cancelar')}
          </Button>
          <Button variant="primary" loading={busy} disabled={!name || !target} onClick={save}>
            {t('Guardar')}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        {!ch && (
          <Field label={t('Tipo')}>
            <Select className="w-full" value={kind} onChange={(e) => setKind(e.target.value as Kind)}>
              {(Object.keys(KIND_LABEL) as Kind[]).map((k) => (
                <option key={k} value={k}>
                  {KIND_LABEL[k]}
                </option>
              ))}
            </Select>
          </Field>
        )}
        <Field label={t('Nombre')}>
          <Input value={name} onChange={(e) => setName(e.target.value)} placeholder={t('Mi móvil')} autoFocus />
        </Field>
        <Field label={tg.label} hint={tg.hint}>
          <Input value={target} onChange={(e) => setTarget(e.target.value)} placeholder={tg.placeholder} />
        </Field>
        <Field label={SECRET(kind)} hint={ch?.has_secret ? t('Vacío = mantener el actual. Se guarda cifrado.') : t('Se guarda cifrado y nunca se muestra.')}>
          <Input type="password" autoComplete="off" value={secret} onChange={(e) => setSecret(e.target.value)} />
        </Field>
        <div>
          <span className="text-xs font-medium text-muted">{t('Avisar cuando…')}</span>
          <div className="mt-1 space-y-1">
            {events.map((e) => (
              <label key={e} className="flex items-center gap-2 text-sm">
                <input type="checkbox" checked={sel.includes(e)} onChange={(x) => setSel((s) => (x.target.checked ? [...s, e] : s.filter((y) => y !== e)))} />
                {EVENT_LABEL[e] ?? e}
              </label>
            ))}
          </div>
        </div>
        <ErrorBox error={error} />
      </div>
    </Dialog>
  )
}

/** Notification channels: list, enable/disable, test, edit. */
export function NotificationsCard() {
  const qc = useQueryClient()
  const q = useQuery({ queryKey: ['notify'], queryFn: () => api.get<{ channels: Channel[]; events: string[] }>('/notifications/channels') })
  const [editing, setEditing] = useState<Channel | null | 'new'>(null)
  const [testing, setTesting] = useState<string | null>(null)
  const run = async (fn: () => Promise<unknown>, ok?: string) => {
    try {
      await fn()
      if (ok) toast.ok(ok)
      qc.invalidateQueries({ queryKey: ['notify'] })
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  const test = async (c: Channel) => {
    setTesting(c.id)
    await run(() => api.post(`/notifications/channels/${c.id}/test`), t('Notificación de prueba enviada a {name}', { name: c.name }))
    setTesting(null)
  }
  const del = async (c: Channel) => {
    if (await confirmAction({ title: t('Borrar {name}', { name: c.name }), message: t('Dejarás de recibir avisos en este canal.'), danger: true, confirmLabel: t('Borrar') }))
      run(() => api.del(`/notifications/channels/${c.id}`))
  }
  const list = q.data?.channels ?? []
  return (
    <Card className="lg:col-span-2">
      <CardHeader
        title={t('Notificaciones')}
        icon={<Bell className="h-4 w-4 text-accent" />}
        actions={
          <Button size="sm" onClick={() => setEditing('new')}>
            <Plus className="h-3.5 w-3.5" /> {t('Añadir canal')}
          </Button>
        }
      />
      {!list.length ? (
        <Empty>{t('Sin canales. Añade ntfy, Telegram o un webhook para recibir avisos cuando un equipo cae o falla una operación.')}</Empty>
      ) : (
        list.map((c) => (
          <div key={c.id} className="flex flex-wrap items-center gap-2 border-b border-line/60 px-4 py-2.5 last:border-0">
            <Badge tone="accent">{KIND_LABEL[c.kind]}</Badge>
            <span className="font-medium">{c.name}</span>
            <span className="truncate text-xs text-muted">{c.target}</span>
            <span className="text-xs text-muted">· {t('{n} evento(s)', { n: c.events.length })}</span>
            <div className="ml-auto flex items-center gap-1">
              <label className="mr-2 flex items-center gap-1.5 text-xs">
                <input type="checkbox" checked={c.enabled} onChange={(e) => run(() => api.patch(`/notifications/channels/${c.id}`, { enabled: e.target.checked }))} />
                {t('Activo')}
              </label>
              <Button size="sm" variant="ghost" loading={testing === c.id} onClick={() => test(c)} title={t('Enviar prueba')}>
                <Send className="h-3.5 w-3.5" /> {t('Probar')}
              </Button>
              <Button size="icon" variant="ghost" onClick={() => setEditing(c)} title={t('Editar')}>
                <Pencil className="h-3.5 w-3.5" />
              </Button>
              <Button size="icon" variant="ghost" onClick={() => del(c)} title={t('Borrar')}>
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
        ))
      )}
      {editing && <ChannelForm ch={editing === 'new' ? null : editing} events={q.data?.events ?? []} onClose={() => setEditing(null)} />}
    </Card>
  )
}
