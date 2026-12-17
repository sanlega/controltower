import { useQuery, useQueryClient } from '@tanstack/react-query'
import { CalendarClock, Pencil, Play, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { PageHeader } from '@/components/Layout'
import { Badge, Button, Card, confirmAction, Dialog, Empty, ErrorBox, Field, Input, Select, toast } from '@/components/ui'
import { useDevices, useGroups } from '@/hooks/queries'
import { api, errorMessage } from '@/lib/api'
import { t } from '@/lib/i18n'
import { ACTION_LABEL, cn, timeAgo, tr } from '@/lib/utils'

interface Task {
  id: string
  name: string
  action: string
  device_ids: string[]
  group_id: string | null
  group_name: string | null
  time: string
  days: number[]
  tz: string
  enabled: boolean
  next_run: string | null
  last_run: string | null
  last_error: string | null
  last_result: { status: string; total: number; succeeded: number; failed: number } | null
}

const EXTRA_LABEL: Record<string, string> = tr({
  wol: 'Wake-on-LAN',
  status: 'Comprobar estado',
  inventory: 'Actualizar inventario',
})
const ACTIONS = ['power.on', 'wol', 'power.graceful_off', 'power.off', 'power.graceful_reset', 'power.reset', 'status', 'inventory']
const DESTRUCTIVE = ['power.off', 'power.graceful_off', 'power.reset', 'power.graceful_reset', 'power.power_cycle']
const actionLabel = (a: string) => (a.startsWith('power.') ? ACTION_LABEL[a.slice(6)] : EXTRA_LABEL[a]) ?? a
const DAY_SHORT = tr({ 1: 'L', 2: 'M', 3: 'X', 4: 'J', 5: 'V', 6: 'S', 7: 'D' } as Record<string, string>)
const daysLabel = (d: number[]) =>
  d.length === 7 ? t('Todos los días') : [1, 2, 3, 4, 5].every((x) => d.includes(x)) && d.length === 5 ? t('Lunes a viernes') : d.map((x) => DAY_SHORT[x]).join(' ')

function TaskForm({ task, onClose }: { task: Task | null; onClose: () => void }) {
  const qc = useQueryClient()
  const devices = useDevices()
  const groups = useGroups()
  const [name, setName] = useState(task?.name ?? '')
  const [action, setAction] = useState(task?.action ?? 'power.on')
  const [time, setTime] = useState(task?.time ?? '08:00')
  const [days, setDays] = useState<number[]>(task?.days ?? [1, 2, 3, 4, 5])
  const [groupId, setGroupId] = useState(task?.group_id ?? '')
  const [ids, setIds] = useState<string[]>(task?.device_ids ?? [])
  const [error, setError] = useState<unknown>(null)
  const tz = task?.tz ?? Intl.DateTimeFormat().resolvedOptions().timeZone
  const save = async () => {
    setError(null)
    const body = { name, action, time, days, tz, group_id: groupId || null, device_ids: ids, enabled: task?.enabled ?? true, confirm: DESTRUCTIVE.includes(action) }
    try {
      if (task) await api.patch(`/tasks/${task.id}`, body)
      else await api.post('/tasks', body)
      qc.invalidateQueries({ queryKey: ['tasks'] })
      onClose()
    } catch (e) {
      setError(e)
    }
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title={task ? t('Editar tarea') : t('Nueva tarea programada')}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t('Cancelar')}
          </Button>
          <Button variant="primary" onClick={save} disabled={!name.trim() || !days.length || (!groupId && !ids.length)}>
            {t('Guardar')}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label={t('Nombre')}>
          <Input value={name} onChange={(e) => setName(e.target.value)} placeholder={t('Encender la oficina')} autoFocus />
        </Field>
        <div className="flex gap-3">
          <Field label={t('Acción')}>
            <Select value={action} onChange={(e) => setAction(e.target.value)}>
              {ACTIONS.map((a) => (
                <option key={a} value={a}>
                  {actionLabel(a)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('Hora')} hint={tz}>
            <Input type="time" value={time} onChange={(e) => setTime(e.target.value)} />
          </Field>
        </div>
        <div>
          <div className="mb-1 text-xs font-medium text-muted">{t('Días')}</div>
          <div className="flex gap-1">
            {[1, 2, 3, 4, 5, 6, 7].map((d) => (
              <button
                key={d}
                type="button"
                onClick={() => setDays((s) => (s.includes(d) ? s.filter((x) => x !== d) : [...s, d].sort()))}
                className={cn('h-8 w-8 rounded border text-sm', days.includes(d) ? 'border-accent bg-accent/20 text-accent' : 'border-line text-muted')}
              >
                {DAY_SHORT[d]}
              </button>
            ))}
          </div>
        </div>
        <Field label={t('Grupo')} hint={t('Se resuelve al ejecutar: los equipos que tenga el grupo en ese momento.')}>
          <Select className="w-full" value={groupId} onChange={(e) => setGroupId(e.target.value)}>
            <option value="">{t('— ninguno —')}</option>
            {groups.data?.map((g) => (
              <option key={g.id} value={g.id}>
                {g.name}
              </option>
            ))}
          </Select>
        </Field>
        <div>
          <div className="mb-1 text-xs font-medium text-muted">{t('Equipos sueltos')}</div>
          <div className="max-h-48 space-y-1 overflow-auto rounded border border-line p-2">
            {devices.data?.map((d) => (
              <label key={d.id} className="flex items-center gap-2 text-sm">
                <input type="checkbox" checked={ids.includes(d.id)} onChange={(e) => setIds((m) => (e.target.checked ? [...m, d.id] : m.filter((x) => x !== d.id)))} />
                {d.name} <span className="text-xs text-muted">{d.host}</span>
              </label>
            ))}
          </div>
        </div>
        {DESTRUCTIVE.includes(action) && <p className="text-xs text-amber-300">{t('Acción destructiva: se ejecutará sin pedir confirmación a la hora programada.')}</p>}
        <ErrorBox error={error} />
      </div>
    </Dialog>
  )
}

export function TasksPage() {
  const qc = useQueryClient()
  const q = useQuery({ queryKey: ['tasks'], queryFn: () => api.get<Task[]>('/tasks'), refetchInterval: 15_000 })
  const devices = useDevices()
  const [editing, setEditing] = useState<Task | 'new' | null>(null)
  const run = async (fn: () => Promise<unknown>, ok?: string) => {
    try {
      await fn()
      if (ok) toast.ok(ok)
    } catch (e) {
      toast.error(errorMessage(e))
    }
    qc.invalidateQueries({ queryKey: ['tasks'] })
  }
  const toggle = (k: Task) =>
    run(() => api.patch(`/tasks/${k.id}`, { ...k, enabled: !k.enabled, confirm: DESTRUCTIVE.includes(k.action) }))
  const runNow = async (k: Task) => {
    if (DESTRUCTIVE.includes(k.action) && !(await confirmAction({ title: t('Ejecutar {name} ahora', { name: k.name }), message: actionLabel(k.action), danger: true, confirmLabel: t('Ejecutar') })))
      return
    run(() => api.post(`/tasks/${k.id}/run`), t('Tarea lanzada'))
  }
  const del = async (k: Task) => {
    if (await confirmAction({ title: t('Borrar {name}', { name: k.name }), message: t('La tarea dejará de ejecutarse.'), danger: true, confirmLabel: t('Borrar') }))
      run(() => api.del(`/tasks/${k.id}`))
  }
  const names = (k: Task) => {
    const d = k.device_ids.map((id) => devices.data?.find((x) => x.id === id)?.name ?? id)
    return [k.group_name && t('grupo {name}', { name: k.group_name }), ...d].filter(Boolean).join(', ')
  }
  return (
    <>
      <PageHeader
        title={t('Tareas programadas')}
        subtitle={t('Operaciones que se repiten cada semana a una hora')}
        actions={
          <Button variant="primary" onClick={() => setEditing('new')}>
            <Plus className="h-4 w-4" /> {t('Nueva tarea')}
          </Button>
        }
      />
      <div className="p-4 md:p-6">
        <Card>
          {!q.data?.length ? (
            <Empty>{t('Sin tareas. Por ejemplo: encender los equipos de lunes a viernes a las 8:00 y apagarlos a las 20:00.')}</Empty>
          ) : (
            q.data.map((k) => (
              <div key={k.id} className={cn('flex flex-wrap items-center gap-3 border-b border-line/60 px-4 py-3 last:border-0', !k.enabled && 'opacity-60')}>
                <CalendarClock className="h-4 w-4 text-accent" />
                <div className="min-w-0">
                  <div className="font-medium">
                    {k.name} <Badge tone="accent">{actionLabel(k.action)}</Badge>
                  </div>
                  <div className="text-xs text-muted">
                    {k.time} · {daysLabel(k.days)} · {names(k)}
                  </div>
                </div>
                <div className="ml-auto text-right text-xs">
                  {k.next_run && <div>{t('Próxima: {when}', { when: new Date(k.next_run).toLocaleString() })}</div>}
                  {k.last_error ? (
                    <Badge tone="bad">{k.last_error}</Badge>
                  ) : k.last_result ? (
                    <span className="text-muted">
                      {t('Última: {ago}', { ago: timeAgo(k.last_run) })} ·{' '}
                      <Badge tone={k.last_result.failed ? 'bad' : k.last_result.status === 'completed' ? 'ok' : 'idle'}>
                        {k.last_result.succeeded}/{k.last_result.total} {t('OK')}
                      </Badge>
                    </span>
                  ) : null}
                </div>
                <div className="flex items-center gap-1">
                  <label className="mr-1 flex items-center gap-1.5 text-xs">
                    <input type="checkbox" checked={k.enabled} onChange={() => toggle(k)} />
                    {t('Activa')}
                  </label>
                  <Button size="sm" variant="ghost" onClick={() => runNow(k)} title={t('Ejecutar ahora')}>
                    <Play className="h-3.5 w-3.5" />
                  </Button>
                  <Button size="icon" variant="ghost" onClick={() => setEditing(k)} title={t('Editar')}>
                    <Pencil className="h-3.5 w-3.5" />
                  </Button>
                  <Button size="icon" variant="ghost" onClick={() => del(k)} title={t('Borrar')}>
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </div>
              </div>
            ))
          )}
        </Card>
      </div>
      {editing && <TaskForm task={editing === 'new' ? null : editing} onClose={() => setEditing(null)} />}
    </>
  )
}
