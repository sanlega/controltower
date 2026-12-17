import { useQuery } from '@tanstack/react-query'
import { LayoutGrid, RefreshCw, X, Zap } from 'lucide-react'
import { useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { PageHeader } from '@/components/Layout'
import { Badge, Button, Card, CardHeader, confirmAction, Empty, Select, toast } from '@/components/ui'
import { rebootWarnings, useDevices, useGroups } from '@/hooks/queries'
import { api, errorMessage } from '@/lib/api'
import type { BootTarget, BulkOperation, Device, PowerAction } from '@/lib/types'
import { ACTION_LABEL, BOOT_LABEL, formatDate } from '@/lib/utils'
import { useUi } from '@/stores/ui'
import { t } from '@/lib/i18n'

const POWER: PowerAction[] = ['on', 'graceful_off', 'graceful_reset', 'off', 'reset', 'power_cycle']
const BOOT: BootTarget[] = ['bios', 'pxe', 'hard_drive', 'optical', 'normal']

type Target = { device_ids?: string[]; group_id?: string }

async function runBulk(target: Target, count: number, kind: 'power' | 'boot' | 'status' | 'wol', value?: string) {
  const what = kind === 'power' ? ACTION_LABEL[value!] : kind === 'boot' ? t('Arranque: {target}', { target: BOOT_LABEL[value!] }) : kind === 'wol' ? t('Wake-on-LAN') : t('Refrescar estado')
  if (kind !== 'status' && kind !== 'wol' && !(kind === 'power' && value === 'on')) {
    // Fresh list so the warning reflects mounts/SOL sessions right now.
    const all = await api.get<Device[]>('/devices').catch(() => [] as Device[])
    const hit = all.filter((d) => target.device_ids?.includes(d.id) || d.groups.some((g) => g.id === target.group_id))
    const warn = hit.flatMap((d) => rebootWarnings(d).map((w) => `${d.name}: ${w}`))
    const ok = await confirmAction({
      title: t('{what} en {count} equipo(s)', { what, count }),
      message: (
        <div className="space-y-2">
          <p>{t('Se ejecutará en paralelo (con límite de concurrencia). Los equipos encendidos pueden perder datos no guardados.')}</p>
          {warn.map((w) => (
            <p key={w} className="rounded border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-amber-300">
              ⚠ {w}
            </p>
          ))}
        </div>
      ),
      confirmLabel: t('Ejecutar'),
      danger: true,
    })
    if (!ok) return null
  }
  try {
    const body = { ...target, confirm: true, ...(kind === 'power' ? { action: value } : kind === 'boot' ? { target: value } : {}) }
    const r = await api.post<{ operation_id: string }>(`/bulk/${kind}`, body)
    toast.info(t('{what}: operación iniciada en {count} equipo(s)', { what, count }))
    return r.operation_id
  } catch (e) {
    toast.error(errorMessage(e))
    return null
  }
}

/** Action bar shown when devices are selected on the dashboard. */
export function BulkBar({ ids, onClear }: { ids: string[]; onClear: () => void }) {
  const nav = useNavigate()
  const setGrid = useUi((s) => s.setGridDevices)
  return (
    <div className="animate-fade-in flex flex-wrap items-center gap-2 rounded-lg border border-accent/40 bg-cyan-500/5 px-3 py-2">
      <span className="text-sm font-medium">{t('{n} seleccionado(s)', { n: ids.length })}</span>
      <Select defaultValue="" onChange={(e) => e.target.value && runBulk({ device_ids: ids }, ids.length, 'power', e.target.value).then(() => (e.target.value = ''))}>
        <option value="">{t('Energía…')}</option>
        {POWER.map((a) => (
          <option key={a} value={a}>
            {ACTION_LABEL[a]}
          </option>
        ))}
      </Select>
      <Select defaultValue="" onChange={(e) => e.target.value && runBulk({ device_ids: ids }, ids.length, 'boot', e.target.value).then(() => (e.target.value = ''))}>
        <option value="">{t('Arranque…')}</option>
        {BOOT.map((b) => (
          <option key={b} value={b}>
            {BOOT_LABEL[b]}
          </option>
        ))}
      </Select>
      <Button size="sm" onClick={() => runBulk({ device_ids: ids }, ids.length, 'wol')}>
        <Zap className="h-3.5 w-3.5" /> {t('Wake-on-LAN')}
      </Button>
      <Button size="sm" onClick={() => runBulk({ device_ids: ids }, ids.length, 'status')}>
        <RefreshCw className="h-3.5 w-3.5" /> {t('Refrescar estado')}
      </Button>
      <Button
        size="sm"
        variant="primary"
        onClick={() => {
          setGrid(ids)
          nav('/multi-kvm')
        }}
      >
        <LayoutGrid className="h-3.5 w-3.5" /> {t('Abrir en Multi-KVM')}
      </Button>
      <Button size="icon" variant="ghost" className="ml-auto" onClick={onClear} title={t('Limpiar selección')}>
        <X className="h-4 w-4" />
      </Button>
    </div>
  )
}

function OperationRow({ op }: { op: BulkOperation }) {
  const [open, setOpen] = useState(false)
  const detail = useQuery({
    queryKey: ['bulk', op.id],
    queryFn: () => api.get<BulkOperation>(`/bulk/operations/${op.id}`),
    enabled: open,
  })
  const tone = op.status === 'running' ? 'idle' : op.failed > 0 ? (op.succeeded > 0 ? 'warn' : 'bad') : 'ok'
  return (
    <>
      <tr className="cursor-pointer border-b border-line/60 hover:bg-panel-2" onClick={() => setOpen((o) => !o)}>
        <td className="px-3 py-2 text-xs text-muted">{formatDate(op.created_at)}</td>
        <td className="px-3 py-2">{op.operation}</td>
        <td className="px-3 py-2 text-xs">{op.username}</td>
        <td className="px-3 py-2">
          <Badge tone={tone}>{op.status}</Badge>
        </td>
        <td className="px-3 py-2 text-xs tabular-nums">
          {op.succeeded}/{op.total} OK{op.failed ? ` · ${t('{n} fallos', { n: op.failed })}` : ''}
        </td>
      </tr>
      {open && (
        <tr className="border-b border-line/60 bg-bg/50">
          <td colSpan={5} className="px-4 md:px-6 py-2">
            {detail.data?.results?.map((r) => (
              <div key={r.device_id} className="flex gap-3 py-0.5 text-xs">
                <Badge tone={r.status === 'success' ? 'ok' : r.status === 'failure' ? 'bad' : 'idle'}>{r.status}</Badge>
                <span className="w-48 truncate">{r.device_name ?? r.device_id}</span>
                <span className="text-muted">{r.message ?? r.error_code ?? ''}</span>
              </div>
            )) ?? <span className="text-xs text-muted">{t('Cargando…')}</span>}
          </td>
        </tr>
      )}
    </>
  )
}

export function BulkPage() {
  const groups = useGroups()
  const devices = useDevices()
  const ops = useQuery({
    queryKey: ['bulk'],
    queryFn: () => api.get<BulkOperation[]>('/bulk/operations'),
    refetchInterval: (q) => (q.state.data?.some((o) => o.status === 'running') ? 2000 : false),
  })
  const [scope, setScope] = useState('all')
  const target: Target = scope === 'all' ? { device_ids: devices.data?.map((d) => d.id) ?? [] } : { group_id: scope }
  const count = scope === 'all' ? (devices.data?.length ?? 0) : (groups.data?.find((g) => g.id === scope)?.device_count ?? 0)
  const run = (k: 'power' | 'boot' | 'status' | 'wol', v?: string) => runBulk(target, count, k, v).then(() => ops.refetch())

  return (
    <div>
      <PageHeader title={t('Energía y arranque')} subtitle={t('Acciones masivas sobre todos los equipos o un grupo')} />
      <div className="space-y-4 p-4 md:p-6">
        <Card>
          <CardHeader title={t('Nueva operación')} />
          <div className="space-y-3 p-4">
            <div className="flex items-center gap-2">
              <span className="text-sm text-muted">{t('Destino:')}</span>
              <Select value={scope} onChange={(e) => setScope(e.target.value)}>
                <option value="all">{t('Todos los equipos ({n})', { n: devices.data?.length ?? 0 })}</option>
                {groups.data?.map((g) => (
                  <option key={g.id} value={g.id}>
                    {t('Grupo {name} ({n})', { name: g.name, n: g.device_count })}
                  </option>
                ))}
              </Select>
            </div>
            <div className="flex flex-wrap gap-2">
              {POWER.map((a) => (
                <Button key={a} disabled={!count} variant={a === 'on' ? 'primary' : a.startsWith('graceful') ? 'secondary' : 'danger'} onClick={() => run('power', a)}>
                  {ACTION_LABEL[a]}
                </Button>
              ))}
            </div>
            <div className="flex flex-wrap gap-2">
              {BOOT.map((b) => (
                <Button key={b} disabled={!count} variant="outline" onClick={() => run('boot', b)}>
                  {BOOT_LABEL[b]}
                </Button>
              ))}
              <Button disabled={!count} variant="outline" onClick={() => run('wol')}>
                <Zap className="h-4 w-4" /> {t('Wake-on-LAN')}
              </Button>
              <Button disabled={!count} variant="ghost" onClick={() => run('status')}>
                <RefreshCw className="h-4 w-4" /> {t('Refrescar estado')}
              </Button>
            </div>
          </div>
        </Card>
        <Card className="overflow-x-auto">
          <CardHeader title={t('Operaciones recientes')} />
          {ops.data?.length ? (
            <table className="w-full text-sm">
              <tbody>
                {ops.data.map((o) => (
                  <OperationRow key={o.id} op={o} />
                ))}
              </tbody>
            </table>
          ) : (
            <Empty>{t('Sin operaciones masivas todavía.')}</Empty>
          )}
        </Card>
      </div>
    </div>
  )
}
