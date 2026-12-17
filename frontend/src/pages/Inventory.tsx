import { useQuery } from '@tanstack/react-query'
import { Download } from 'lucide-react'
import { Link } from 'react-router-dom'
import { PageHeader } from '@/components/Layout'
import { Button, Card, Empty, Spinner } from '@/components/ui'
import { api } from '@/lib/api'
import type { Inventory } from '@/lib/types'
import { timeAgo } from '@/lib/utils'
import { t } from '@/lib/i18n'

const na = (v: unknown) => (v == null || v === '' ? <span className="text-muted">{t('No disponible')}</span> : String(v))

export function InventoryDetails({ inv }: { inv: Inventory }) {
  const kv: [string, unknown][] = [
    [t('Fabricante'), inv.manufacturer],
    [t('Modelo'), inv.model],
    [t('Nº de serie'), inv.serial],
    [t('Placa base'), inv.board],
    ['CPU', inv.cpu],
    [t('Memoria total'), inv.memory_total_mb != null ? `${(inv.memory_total_mb / 1024).toFixed(1)} GB` : null],
    ['BIOS', [inv.bios_vendor, inv.bios_version, inv.bios_date].filter(Boolean).join(' · ') || null],
    ['ME / AMT', [inv.me_version, inv.amt_version].filter(Boolean).join(' / ') || null],
  ]
  return (
    <div className="grid gap-4 p-4 md:grid-cols-2">
      <div>
        {kv.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-1 text-sm">
            <span className="text-muted">{k}</span>
            <span className="text-right">{na(v)}</span>
          </div>
        ))}
      </div>
      <div className="space-y-3 text-sm">
        <div>
          <div className="mb-1 text-xs font-medium text-muted">{t('Memoria')}</div>
          {inv.memory.length ? (
            inv.memory.map((m, i) => (
              <div key={i} className="text-xs">
                {m.slot ?? t('Ranura {n}', { n: i })}: {m.capacity_mb ? `${m.capacity_mb / 1024} GB` : '?'} {m.speed_mhz ? `@ ${m.speed_mhz} MHz` : ''}{' '}
                <span className="text-muted">
                  {m.manufacturer ?? ''} {m.part_number ?? ''}
                </span>
              </div>
            ))
          ) : (
            <span className="text-xs text-muted">{t('No disponible')}</span>
          )}
        </div>
        <div>
          <div className="mb-1 text-xs font-medium text-muted">{t('Red')}</div>
          {inv.network.length ? (
            inv.network.map((n, i) => (
              <div key={i} className="text-xs">
                <span className="font-mono">{n.mac ?? '?'}</span> {n.ip ?? ''} {n.dhcp != null && (n.dhcp ? '(DHCP)' : t('(estática)'))}{' '}
                {n.link_up === false && <span className="text-amber-300">{t('sin enlace')}</span>}
              </div>
            ))
          ) : (
            <span className="text-xs text-muted">{t('No disponible')}</span>
          )}
        </div>
        <div>
          <div className="mb-1 text-xs font-medium text-muted">{t('Discos')}</div>
          {inv.disks.length ? (
            inv.disks.map((dk, i) => (
              <div key={i} className="text-xs">
                {dk.model ?? t('Disco')} {dk.capacity_gb ? `· ${Math.round(dk.capacity_gb)} GB` : ''} <span className="text-muted">{dk.serial ?? ''}</span>
              </div>
            ))
          ) : (
            <span className="text-xs text-muted">{t('No disponible')}</span>
          )}
        </div>
        {inv.unavailable.length > 0 && <div className="text-[11px] text-muted">{t('No expuesto por el firmware: {list}', { list: inv.unavailable.join(', ') })}</div>}
      </div>
    </div>
  )
}

interface Row {
  device_id: string
  name: string
  data: Inventory | null
  updated_at: string
}

export function InventoryPage() {
  const q = useQuery({ queryKey: ['inventory-all'], queryFn: () => api.get<Row[]>('/inventory') })
  const exportCsv = () => {
    const cols = ['Equipo', 'Fabricante', 'Modelo', 'Serie', 'CPU', 'RAM (GB)', 'BIOS', 'AMT', 'MAC', 'Leído'].map((c) => t(c))
    const esc = (v: unknown) => `"${String(v ?? '').replaceAll('"', '""')}"`
    const lines = (q.data ?? []).map((r) => {
      const i = r.data
      return [
        r.name,
        i?.manufacturer,
        i?.model,
        i?.serial,
        i?.cpu,
        i?.memory_total_mb ? (i.memory_total_mb / 1024).toFixed(1) : '',
        i?.bios_version,
        i?.amt_version,
        i?.network.map((n) => n.mac).join(' '),
        r.updated_at,
      ]
        .map(esc)
        .join(',')
    })
    const blob = new Blob([[cols.map(esc).join(','), ...lines].join('\n')], { type: 'text/csv' })
    const a = document.createElement('a')
    a.href = URL.createObjectURL(blob)
    a.download = t('inventario-amt.csv')
    a.click()
    URL.revokeObjectURL(a.href)
  }
  return (
    <div>
      <PageHeader
        title={t('Inventario')}
        subtitle={t('Datos leídos de AMT. Para refrescar en bloque usa «Energía y arranque» → inventario, o la ficha de cada equipo.')}
        actions={
          <Button onClick={exportCsv} disabled={!q.data?.length}>
            <Download className="h-4 w-4" /> {t('Exportar CSV')}
          </Button>
        }
      />
      <div className="p-4 md:p-6">
        {q.isLoading ? (
          <Spinner />
        ) : !q.data?.length ? (
          <Card>
            <Empty>{t('Sin inventario todavía. Abre un equipo y pulsa «Leer de AMT».')}</Empty>
          </Card>
        ) : (
          <Card className="overflow-x-auto">
            <table className="w-full text-sm">
              <thead className="border-b border-line text-left text-xs text-muted">
                <tr>
                  {['Equipo', 'Modelo', 'Serie', 'CPU', 'RAM', 'BIOS', 'MAC', 'Leído'].map((h) => (
                    <th key={h} className="px-3 py-2">
                      {t(h)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {q.data.map((r) => (
                  <tr key={r.device_id} className="border-b border-line/60 last:border-0">
                    <td className="px-3 py-2">
                      <Link to={`/devices/${r.device_id}`} className="hover:text-accent">
                        {r.name}
                      </Link>
                    </td>
                    <td className="px-3 py-2 text-xs">{na(r.data?.model)}</td>
                    <td className="px-3 py-2 font-mono text-xs">{na(r.data?.serial)}</td>
                    <td className="px-3 py-2 text-xs">{na(r.data?.cpu)}</td>
                    <td className="px-3 py-2 text-xs">{r.data?.memory_total_mb ? `${(r.data.memory_total_mb / 1024).toFixed(0)} GB` : na(null)}</td>
                    <td className="px-3 py-2 text-xs">{na(r.data?.bios_version)}</td>
                    <td className="px-3 py-2 font-mono text-xs">{na(r.data?.network[0]?.mac)}</td>
                    <td className="px-3 py-2 text-xs text-muted">{timeAgo(r.updated_at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Card>
        )}
      </div>
    </div>
  )
}
