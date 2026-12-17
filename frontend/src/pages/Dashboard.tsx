import { LayoutGrid, List, Monitor, Plus, Radar, RefreshCw, Search, Terminal } from 'lucide-react'
import { useMemo, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { BootMenu, PowerMenu } from '@/components/DeviceActions'
import { DeviceForm } from '@/components/DeviceForm'
import { PageHeader } from '@/components/Layout'
import { DiscoverDialog } from '@/features/discovery/DiscoverDialog'
import { PowerBadge } from '@/components/StatusBadges'
import { Badge, Button, Card, Empty, ErrorBox, Input, Select, Spinner } from '@/components/ui'
import { useDevices, useGroups, useOverview } from '@/hooks/queries'
import type { Device } from '@/lib/types'
import { cn, timeAgo } from '@/lib/utils'
import { useUi } from '@/stores/ui'
import { useIsAdmin } from '@/stores/auth'
import { BulkBar } from './Bulk'
import { t } from '@/lib/i18n'

function Stat({ label, value, tone }: { label: string; value: React.ReactNode; tone?: string }) {
  return (
    <Card className="px-4 py-3">
      <div className="text-xs text-muted">{label}</div>
      <div className={cn('mt-0.5 text-2xl font-semibold tabular-nums', tone)}>{value}</div>
    </Card>
  )
}

export function DashboardPage() {
  const devices = useDevices()
  const groups = useGroups()
  const ov = useOverview().data
  const { dashboardView, setDashboardView } = useUi()
  const [q, setQ] = useState('')
  const [group, setGroup] = useState('')
  const [state, setState] = useState('')
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [adding, setAdding] = useState(false)
  const [discovering, setDiscovering] = useState(false)
  const isAdmin = useIsAdmin()

  const list = useMemo(() => {
    const s = q.trim().toLowerCase()
    return (devices.data ?? []).filter((d) => {
      if (s && ![d.name, d.host, d.model ?? '', ...d.tags].some((x) => x.toLowerCase().includes(s))) return false
      if (group && !d.groups.some((g) => g.id === group)) return false
      if (state === 'on' && d.status.power_state !== 'on') return false
      if (state === 'off' && d.status.power_state !== 'off') return false
      if (state === 'error' && d.status.amt_state === 'online') return false
      return true
    })
  }, [devices.data, q, group, state])

  const toggle = (id: string) =>
    setSelected((s) => {
      const n = new Set(s)
      if (n.has(id)) n.delete(id)
      else n.add(id)
      return n
    })
  const allSelected = list.length > 0 && list.every((d) => selected.has(d.id))

  return (
    <div>
      <PageHeader
        title={t('Panel')}
        subtitle={ov?.last_update ? t('Última actualización {when}', { when: timeAgo(ov.last_update) }) : undefined}
        actions={
          <>
            <Button onClick={() => devices.refetch()} variant="ghost" size="icon" title={t('Refrescar')}>
              <RefreshCw className={cn('h-4 w-4', devices.isFetching && 'animate-spin')} />
            </Button>
            {isAdmin && (
              <>
                <Button variant="outline" onClick={() => setDiscovering(true)}>
                  <Radar className="h-4 w-4" /> {t('Buscar en la red')}
                </Button>
                <Button variant="primary" onClick={() => setAdding(true)}>
                  <Plus className="h-4 w-4" /> {t('Añadir equipo')}
                </Button>
              </>
            )}
          </>
        }
      />
      <div className="space-y-4 p-4 md:p-6">
        <div className="grid grid-cols-2 gap-3 md:grid-cols-4 xl:grid-cols-7">
          <Stat label={t('Equipos')} value={ov?.total ?? '–'} />
          <Stat label={t('Encendidos')} value={ov?.powered_on ?? '–'} tone="text-emerald-300" />
          <Stat label={t('Apagados')} value={ov?.powered_off ?? '–'} />
          <Stat label={t('Suspendidos')} value={ov?.sleeping ?? '–'} tone="text-sky-300" />
          <Stat label={t('AMT inaccesible')} value={ov?.amt_unreachable ?? '–'} tone={ov?.amt_unreachable ? 'text-amber-300' : ''} />
          <Stat label={t('Errores de credenciales')} value={ov?.auth_errors ?? '–'} tone={ov?.auth_errors ? 'text-red-300' : ''} />
          <Stat label={t('Sesiones KVM')} value={ov ? `${ov.kvm_sessions}/${ov.kvm_max_sessions}` : '–'} tone="text-cyan-300" />
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative w-64">
            <Search className="absolute top-2.5 left-2.5 h-4 w-4 text-muted" />
            <Input className="pl-8" placeholder={t('Buscar nombre, IP, etiqueta…')} value={q} onChange={(e) => setQ(e.target.value)} />
          </div>
          <Select value={group} onChange={(e) => setGroup(e.target.value)}>
            <option value="">{t('Todos los grupos')}</option>
            {groups.data?.map((g) => (
              <option key={g.id} value={g.id}>
                {g.name}
              </option>
            ))}
          </Select>
          <Select value={state} onChange={(e) => setState(e.target.value)}>
            <option value="">{t('Cualquier estado')}</option>
            <option value="on">{t('Encendidos')}</option>
            <option value="off">{t('Apagados')}</option>
            <option value="error">{t('Con error AMT')}</option>
          </Select>
          <label className="ml-2 flex items-center gap-1.5 text-sm text-muted">
            <input
              type="checkbox"
              checked={allSelected}
              onChange={() => setSelected(allSelected ? new Set() : new Set(list.map((d) => d.id)))}
            />
            {t('Seleccionar todos')}
          </label>
          <div className="ml-auto flex rounded-md border border-line">
            <Button variant={dashboardView === 'cards' ? 'secondary' : 'ghost'} size="icon" onClick={() => setDashboardView('cards')} title={t('Tarjetas')}>
              <LayoutGrid className="h-4 w-4" />
            </Button>
            <Button variant={dashboardView === 'table' ? 'secondary' : 'ghost'} size="icon" onClick={() => setDashboardView('table')} title={t('Tabla')}>
              <List className="h-4 w-4" />
            </Button>
          </div>
        </div>

        {selected.size > 0 && <BulkBar ids={[...selected]} onClear={() => setSelected(new Set())} />}

        <ErrorBox error={devices.error} />
        {devices.isLoading ? (
          <Spinner />
        ) : list.length === 0 ? (
          <Card>
            <Empty>{devices.data?.length ? t('Ningún equipo coincide con el filtro.') : t('Aún no hay equipos. Añade el primero.')}</Empty>
          </Card>
        ) : dashboardView === 'cards' ? (
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
            {list.map((d) => (
              <DeviceCard key={d.id} d={d} selected={selected.has(d.id)} onToggle={() => toggle(d.id)} />
            ))}
          </div>
        ) : (
          <DeviceTable list={list} selected={selected} onToggle={toggle} />
        )}
      </div>
      {adding && <DeviceForm open onClose={() => setAdding(false)} />}
      {discovering && <DiscoverDialog onClose={() => setDiscovering(false)} />}
    </div>
  )
}

function ConsoleButtons({ d }: { d: Device }) {
  const nav = useNavigate()
  const online = d.status.amt_state === 'online'
  return (
    <>
      <Button size="sm" variant="outline" disabled={!online} onClick={() => nav(`/kvm/${d.id}`)} title={t('Abrir KVM')}>
        <Monitor className="h-3.5 w-3.5" /> KVM
      </Button>
      <Button size="sm" variant="ghost" disabled={!online} onClick={() => nav(`/sol/${d.id}`)} title={t('Consola serie (SOL)')}>
        <Terminal className="h-3.5 w-3.5" />
      </Button>
    </>
  )
}

function DeviceCard({ d, selected, onToggle }: { d: Device; selected: boolean; onToggle: () => void }) {
  return (
    <Card className={cn('flex flex-col', selected && 'border-accent/60')}>
      <div className="flex items-start gap-2 px-4 pt-3">
        <input type="checkbox" className="mt-1" checked={selected} onChange={onToggle} aria-label={t('Seleccionar {name}', { name: d.name })} />
        <div className="min-w-0 flex-1">
          <Link to={`/devices/${d.id}`} className="block truncate font-medium hover:text-accent">
            {d.name}
          </Link>
          <div className="truncate text-xs text-muted">
            {d.host} · {d.model ?? t('Modelo desconocido')}
          </div>
        </div>
        <PowerBadge status={d.status} />
      </div>
      <div className="flex flex-wrap gap-1 px-4 pt-2 text-[11px] text-muted">
        <span>AMT {d.amt_version ?? '?'}</span>
        {d.status.latency_ms != null && <span>· {d.status.latency_ms} ms</span>}
        {d.capabilities && !d.capabilities.kvm_enabled && <Badge tone="warn">{t('KVM desactivado')}</Badge>}
        {d.sessions.length > 0 && <Badge tone="accent">{t('{n} sesión(es)', { n: d.sessions.length })}</Badge>}
        {d.media && <Badge tone="idle">{t('Medio: {name}', { name: d.media.image_name })}</Badge>}
        {d.groups.map((g) => (
          <Badge key={g.id}>{g.name}</Badge>
        ))}
      </div>
      {d.status.error_message && !['online', 'offline', 'timeout'].includes(d.status.amt_state) && (
        <div className="mx-4 mt-2 truncate text-xs text-amber-300" title={d.status.error_message}>
          {d.status.error_message}
        </div>
      )}
      <div className="mt-auto flex flex-wrap items-center gap-1.5 px-4 py-3">
        <ConsoleButtons d={d} />
        <div className="ml-auto flex gap-1.5">
          <BootMenu device={d} />
          <PowerMenu device={d} />
        </div>
      </div>
    </Card>
  )
}

function DeviceTable({ list, selected, onToggle }: { list: Device[]; selected: Set<string>; onToggle: (id: string) => void }) {
  return (
    <Card className="overflow-x-auto">
      <table className="w-full text-sm">
        <thead className="border-b border-line text-left text-xs text-muted">
          <tr>
            <th className="w-8 px-3 py-2" />
            <th className="px-3 py-2">{t('Nombre')}</th>
            <th className="px-3 py-2">Host</th>
            <th className="px-3 py-2">{t('Estado')}</th>
            <th className="px-3 py-2">AMT</th>
            <th className="px-3 py-2">{t('Latencia')}</th>
            <th className="px-3 py-2">{t('Visto')}</th>
            <th className="px-3 py-2" />
          </tr>
        </thead>
        <tbody>
          {list.map((d) => (
            <tr key={d.id} className={cn('border-b border-line/60 last:border-0 hover:bg-panel-2', selected.has(d.id) && 'bg-cyan-500/5')}>
              <td className="px-3 py-2">
                <input type="checkbox" checked={selected.has(d.id)} onChange={() => onToggle(d.id)} />
              </td>
              <td className="px-3 py-2">
                <Link to={`/devices/${d.id}`} className="font-medium hover:text-accent">
                  {d.name}
                </Link>
                <div className="text-xs text-muted">{d.model ?? ''}</div>
              </td>
              <td className="px-3 py-2 font-mono text-xs">{d.host}</td>
              <td className="px-3 py-2">
                <PowerBadge status={d.status} />
              </td>
              <td className="px-3 py-2 text-xs">{d.amt_version ?? '–'}</td>
              <td className="px-3 py-2 text-xs tabular-nums">{d.status.latency_ms != null ? `${d.status.latency_ms} ms` : '–'}</td>
              <td className="px-3 py-2 text-xs text-muted">{timeAgo(d.status.last_ok_at)}</td>
              <td className="px-3 py-2">
                <div className="flex justify-end gap-1.5">
                  <ConsoleButtons d={d} />
                  <BootMenu device={d} />
                  <PowerMenu device={d} />
                </div>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </Card>
  )
}
