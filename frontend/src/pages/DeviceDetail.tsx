import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Cpu, Disc3, Monitor, Pencil, PlugZap, RefreshCw, Settings2, ShieldCheck, Terminal, Trash2, TriangleAlert } from 'lucide-react'
import { useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router-dom'
import { BootMenu, PowerMenu } from '@/components/DeviceActions'
import { DeviceForm } from '@/components/DeviceForm'
import { PageHeader } from '@/components/Layout'
import { PowerBadge } from '@/components/StatusBadges'
import { Badge, Button, Card, CardHeader, confirmAction, Empty, ErrorBox, Spinner, toast } from '@/components/ui'
import { useDevice } from '@/hooks/queries'
import { api, errorMessage } from '@/lib/api'
import type { AmtEvent, Device, Inventory } from '@/lib/types'
import { AMT_STATE_LABEL, formatDate, POWER_LABEL, timeAgo } from '@/lib/utils'
import { InventoryDetails } from './Inventory'
import { HistoryCard } from '@/features/history/HistoryCard'
import { AmtConfigDialog } from '@/features/amtconfig/AmtConfigDialog'
import { useIsAdmin } from '@/stores/auth'
import { t } from '@/lib/i18n'

function Row({ k, v }: { k: string; v: React.ReactNode }) {
  return (
    <div className="flex justify-between gap-4 py-1 text-sm">
      <span className="text-muted">{k}</span>
      <span className="text-right">{v ?? t('No disponible')}</span>
    </div>
  )
}

const yes = (b: boolean | null | undefined) =>
  b == null ? <span className="text-muted">?</span> : b ? <Badge tone="ok">{t('Sí')}</Badge> : <Badge tone="warn">{t('No')}</Badge>

export function DeviceDetailPage() {
  const { id } = useParams()
  const nav = useNavigate()
  const qc = useQueryClient()
  const dev = useDevice(id)
  const isAdmin = useIsAdmin()
  const [editing, setEditing] = useState(false)
  const [busy, setBusy] = useState<string | null>(null)

  if (dev.isLoading) return <Spinner className="m-6" />
  if (!dev.data) return <div className="p-4 md:p-6"><ErrorBox error={dev.error ?? t('Equipo no encontrado')} /></div>
  const d = dev.data
  const online = d.status.amt_state === 'online'

  const act = async (key: string, fn: () => Promise<unknown>, ok: string) => {
    setBusy(key)
    try {
      await fn()
      toast.ok(ok)
      qc.invalidateQueries({ queryKey: ['devices'] })
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(null)
    }
  }

  const remove = async () => {
    if (!(await confirmAction({ title: t('Eliminar {name}', { name: d.name }), message: t('Se borrarán el equipo y sus credenciales guardadas. La auditoría se conserva.'), confirmLabel: t('Eliminar'), danger: true }))) return
    await act('del', () => api.del(`/devices/${d.id}`), t('Equipo eliminado'))
    nav('/')
  }

  return (
    <div>
      <PageHeader
        title={d.name}
        subtitle={`${d.host} · ${d.model ?? t('modelo desconocido')}`}
        actions={
          <>
            <PowerBadge status={d.status} />
            <Button variant="primary" disabled={!online} onClick={() => nav(`/kvm/${d.id}`)}>
              <Monitor className="h-4 w-4" /> KVM
            </Button>
            <Button disabled={!online} onClick={() => nav(`/sol/${d.id}`)}>
              <Terminal className="h-4 w-4" /> SOL
            </Button>
            <BootMenu device={d} size="md" />
            <PowerMenu device={d} size="md" />
            <Button variant="ghost" size="icon" title={t('Probar conexión')} loading={busy === 'test'} onClick={() => act('test', () => api.post(`/devices/${d.id}/test`), t('Conexión AMT correcta'))}>
              {busy !== 'test' && <PlugZap className="h-4 w-4" />}
            </Button>
            {isAdmin && (
              <>
                <Button variant="ghost" size="icon" title={t('Editar')} onClick={() => setEditing(true)}>
                  <Pencil className="h-4 w-4" />
                </Button>
                <Button variant="ghost" size="icon" title={t('Eliminar')} onClick={remove}>
                  <Trash2 className="h-4 w-4" />
                </Button>
              </>
            )}
          </>
        }
      />
      <div className="grid gap-4 p-4 md:p-6 xl:grid-cols-3">
        <Card>
          <CardHeader title={t('Estado')} />
          <div className="px-4 py-2">
            <Row k="AMT" v={AMT_STATE_LABEL[d.status.amt_state]} />
            <Row k={t('Energía')} v={POWER_LABEL[d.status.power_state]} />
            <Row k={t('Latencia')} v={d.status.latency_ms != null ? `${d.status.latency_ms} ms` : null} />
            <Row k={t('Último sondeo')} v={timeAgo(d.status.last_poll_at)} />
            <Row k={t('Último OK')} v={timeAgo(d.status.last_ok_at)} />
            <Row k={t('Transporte KVM')} v={d.kvm_transport === 'intel' ? t('Intel (redirección)') : 'RFB 5900'} />
            <Row k={t('Teclado')} v={d.keyboard_layout} />
            <Row k="TLS" v={d.tls ? t('Sí') : t('No')} />
            {d.status.error_message && <div className="mt-2 rounded border border-amber-500/30 bg-amber-500/10 p-2 text-xs text-amber-200">{d.status.error_message}</div>}
            {d.notes && <p className="mt-2 text-xs whitespace-pre-wrap text-muted">{d.notes}</p>}
          </div>
        </Card>
        <CapabilitiesCard d={d} />
        <SessionsCard d={d} />
        <div className="xl:col-span-2">
          <HistoryCard id={d.id} />
        </div>
        <EventsCard id={d.id} online={online} />
        <div className="xl:col-span-3">
          <InventoryCard id={d.id} />
        </div>
      </div>
      {editing && <DeviceForm open device={d} onClose={() => setEditing(false)} />}
    </div>
  )
}

function CapabilitiesCard({ d }: { d: Device }) {
  const qc = useQueryClient()
  const [busy, setBusy] = useState<string | null>(null)
  const c = d.capabilities
  const run = async (k: string, fn: () => Promise<unknown>, ok: string) => {
    setBusy(k)
    try {
      await fn()
      toast.ok(ok)
      qc.invalidateQueries({ queryKey: ['devices'] })
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(null)
    }
  }
  const needsEnable = c && (!c.kvm_enabled || !c.redirection_listener)
  const [configuring, setConfiguring] = useState(false)
  const isAdmin = useIsAdmin()
  return (
    <Card>
      <CardHeader
        title={t('Capacidades AMT')}
        icon={<ShieldCheck className="h-4 w-4 text-accent" />}
        actions={
          <Button size="sm" variant="ghost" loading={busy === 'ref'} onClick={() => run('ref', () => api.get(`/devices/${d.id}/capabilities?refresh=true`), t('Capacidades actualizadas'))}>
            {busy !== 'ref' && <RefreshCw className="h-3.5 w-3.5" />}
          </Button>
        }
      />
      {!c ? (
        <Empty>{t('Sin datos. Pulsa refrescar o «Probar conexión».')}</Empty>
      ) : (
        <div className="px-4 py-2">
          <Row k={t('Versión AMT')} v={c.amt_version} />
          <Row k={t('Provisión')} v={c.provisioning_mode_name} />
          <Row k={t('Consentimiento de usuario')} v={c.opt_in_required == null ? '?' : c.opt_in_required === 0 ? t('No requerido') : t('Requerido')} />
          {c.kvm_session_timeout_min != null && <Row k={t('Tiempo de sesión KVM (minutos)')} v={c.kvm_session_timeout_min} />}
          <Row k={t('Listener de redirección')} v={yes(c.redirection_listener)} />
          <Row k="KVM" v={yes(c.kvm_enabled)} />
          <Row k="SOL" v={yes(c.sol_enabled)} />
          <Row k="IDE-R / USB-R" v={yes(c.ider_enabled)} />
          <Row k={t('Arranque a BIOS')} v={yes(c.boot.bios_setup)} />
          <Row k={t('Arranque PXE')} v={yes(c.boot.pxe)} />
          {c.notes.map((n) => (
            <p key={n} className="mt-1 flex gap-1 text-xs text-amber-200">
              <TriangleAlert className="h-3.5 w-3.5 shrink-0" /> {n}
            </p>
          ))}
          {needsEnable && isAdmin && (
            <Button className="mt-2 w-full" variant="primary" loading={busy === 'en'} onClick={() => run('en', () => api.post(`/devices/${d.id}/kvm/enable`), t('KVM y redirección activados'))}>
              {t('Activar KVM y redirección')}
            </Button>
          )}
          {isAdmin && (
            <Button className="mt-2 w-full" variant="outline" onClick={() => setConfiguring(true)}>
              <Settings2 className="h-4 w-4" /> {t('Configurar AMT')}
            </Button>
          )}
          <div className="mt-1 text-[11px] text-muted">{t('Actualizado {when}', { when: timeAgo(d.capabilities_updated_at) })}</div>
        </div>
      )}
      {configuring && <AmtConfigDialog d={d} onClose={() => setConfiguring(false)} />}
    </Card>
  )
}

function SessionsCard({ d }: { d: Device }) {
  const qc = useQueryClient()
  const close = async (sid: string, kind: string) => {
    try {
      await api.del(`/devices/${d.id}/${kind}/sessions/${sid}`)
      qc.invalidateQueries()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  return (
    <Card>
      <CardHeader title={t('Sesiones y medios')} />
      {d.sessions.length === 0 && !d.media ? (
        <Empty>{t('Sin sesiones remotas activas.')}</Empty>
      ) : (
        <div className="space-y-2 px-4 py-3 text-sm">
          {d.sessions.map((s) => (
            <div key={s.id} className="flex items-center gap-2">
              <Badge tone="accent">{s.kind.toUpperCase()}</Badge>
              <span className="flex-1 truncate text-xs text-muted">
                {s.username} · {s.status} · {s.latency_ms} ms
              </span>
              <Button size="sm" variant="danger" onClick={() => close(s.id, s.kind)}>
                {t('Cerrar')}
              </Button>
            </div>
          ))}
          {d.media && (
            <div className="flex items-center gap-2">
              <Disc3 className="h-4 w-4 text-sky-300" />
              <span className="flex-1 truncate text-xs">
                {d.media.image_name} · {d.media.state}
              </span>
              <Link to="/media" className="text-xs text-accent">
                {t('Gestionar')}
              </Link>
            </div>
          )}
        </div>
      )}
    </Card>
  )
}

function InventoryCard({ id }: { id: string }) {
  const qc = useQueryClient()
  const inv = useQuery({
    queryKey: ['inventory', id],
    queryFn: () => api.get<{ data: Inventory | null; updated_at: string | null }>(`/devices/${id}/inventory`),
  })
  const [busy, setBusy] = useState(false)
  const refresh = async () => {
    setBusy(true)
    try {
      const r = await api.get<{ data: Inventory; updated_at: string }>(`/devices/${id}/inventory?refresh=true`)
      qc.setQueryData(['inventory', id], r)
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader
        title={t('Inventario de hardware')}
        icon={<Cpu className="h-4 w-4 text-accent" />}
        actions={
          <>
            <span className="text-[11px] text-muted">{inv.data?.updated_at ? t('Leído {when}', { when: timeAgo(inv.data.updated_at) }) : ''}</span>
            <Button size="sm" variant="ghost" loading={busy} onClick={refresh}>
              {!busy && <RefreshCw className="h-3.5 w-3.5" />} {t('Leer de AMT')}
            </Button>
          </>
        }
      />
      {inv.data?.data ? <InventoryDetails inv={inv.data.data} /> : <Empty>{inv.isLoading ? t('Cargando…') : t('Sin inventario. Pulsa «Leer de AMT».')}</Empty>}
    </Card>
  )
}

function EventsCard({ id, online }: { id: string; online: boolean }) {
  const ev = useQuery({
    queryKey: ['amt-events', id],
    queryFn: () => api.get<AmtEvent[]>(`/devices/${id}/events`),
    enabled: false,
  })
  return (
    <Card>
      <CardHeader
        title={t('Registro de eventos AMT')}
        actions={
          <Button size="sm" variant="ghost" disabled={!online} loading={ev.isFetching} onClick={() => ev.refetch()}>
            {!ev.isFetching && <RefreshCw className="h-3.5 w-3.5" />} {t('Leer')}
          </Button>
        }
      />
      <ErrorBox error={ev.error} />
      {!ev.data ? (
        <Empty>{t('Pulsa «Leer» para consultar el registro del firmware.')}</Empty>
      ) : ev.data.length === 0 ? (
        <Empty>{t('El registro de eventos está vacío.')}</Empty>
      ) : (
        <div className="max-h-96 overflow-auto px-4 py-2">
          {ev.data.map((e, i) => (
            <div key={i} className="border-b border-line/50 py-1.5 text-xs last:border-0">
              <div className="flex gap-2">
                <Badge tone={e.severity === 'critical' || e.severity === 'non_recoverable' ? 'bad' : e.severity === 'non_critical' ? 'warn' : 'off'}>{e.severity}</Badge>
                <span className="text-muted">{formatDate(new Date(e.time * 1000).toISOString())}</span>
              </div>
              <div className="mt-0.5">
                {e.entity}: {e.description}
              </div>
            </div>
          ))}
        </div>
      )}
    </Card>
  )
}
