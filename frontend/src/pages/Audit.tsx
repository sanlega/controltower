import { useInfiniteQuery } from '@tanstack/react-query'
import { Search } from 'lucide-react'
import { useState } from 'react'
import { PageHeader } from '@/components/Layout'
import { Badge, Button, Card, Empty, Input, Select, Spinner } from '@/components/ui'
import { useDevices } from '@/hooks/queries'
import { api } from '@/lib/api'
import type { AuditEvent } from '@/lib/types'
import { formatDate } from '@/lib/utils'
import { t } from '@/lib/i18n'

const PAGE = 100

export function AuditPage() {
  const devices = useDevices()
  const [q, setQ] = useState('')
  const [device, setDevice] = useState('')
  const [result, setResult] = useState('')
  const audit = useInfiniteQuery({
    queryKey: ['audit', q, device, result],
    initialPageParam: 0,
    queryFn: ({ pageParam }) => {
      const p = new URLSearchParams({ limit: String(PAGE) })
      if (q) p.set('q', q)
      if (device) p.set('device_id', device)
      if (result) p.set('result', result)
      if (pageParam) p.set('before', String(pageParam))
      return api.get<AuditEvent[]>(`/audit?${p}`)
    },
    getNextPageParam: (last) => (last.length === PAGE ? last[last.length - 1].id : undefined),
  })
  const rows = audit.data?.pages.flat() ?? []

  return (
    <div>
      <PageHeader title={t('Eventos y auditoría')} subtitle={t('Quién hizo qué, sobre qué equipo y con qué resultado')} />
      <div className="space-y-3 p-4 md:p-6">
        <div className="flex flex-wrap gap-2">
          <div className="relative w-72">
            <Search className="absolute top-2.5 left-2.5 h-4 w-4 text-muted" />
            <Input className="pl-8" placeholder={t('Acción, usuario, equipo, correlación…')} value={q} onChange={(e) => setQ(e.target.value)} />
          </div>
          <Select value={device} onChange={(e) => setDevice(e.target.value)}>
            <option value="">{t('Todos los equipos')}</option>
            {devices.data?.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
              </option>
            ))}
          </Select>
          <Select value={result} onChange={(e) => setResult(e.target.value)}>
            <option value="">{t('Cualquier resultado')}</option>
            <option value="success">{t('Éxito')}</option>
            <option value="failure">{t('Fallo')}</option>
          </Select>
        </div>
        <Card className="overflow-x-auto">
          {audit.isLoading ? (
            <Spinner className="m-4" />
          ) : rows.length === 0 ? (
            <Empty>{t('Sin eventos.')}</Empty>
          ) : (
            <table className="w-full text-sm">
              <thead className="border-b border-line text-left text-xs text-muted">
                <tr>
                  <th className="px-3 py-2">{t('Fecha')}</th>
                  <th className="px-3 py-2">{t('Usuario')}</th>
                  <th className="px-3 py-2">{t('Equipo')}</th>
                  <th className="px-3 py-2">{t('Acción')}</th>
                  <th className="px-3 py-2">{t('Resultado')}</th>
                  <th className="px-3 py-2">{t('Detalle')}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((e) => (
                  <tr key={e.id} className="border-b border-line/60 align-top last:border-0">
                    <td className="px-3 py-1.5 text-xs whitespace-nowrap text-muted">{formatDate(e.ts)}</td>
                    <td className="px-3 py-1.5 text-xs">{e.username ?? '—'}</td>
                    <td className="px-3 py-1.5 text-xs">{e.device_name ?? '—'}</td>
                    <td className="px-3 py-1.5 font-mono text-xs">{e.action}</td>
                    <td className="px-3 py-1.5">
                      <Badge tone={e.result === 'success' ? 'ok' : e.result === 'failure' ? 'bad' : 'off'}>{e.result}</Badge>
                    </td>
                    <td className="max-w-md px-3 py-1.5 text-xs break-words text-muted" title={e.correlation_id}>
                      {e.error_code && <span className="text-red-300">{e.error_code} </span>}
                      {e.details}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Card>
        {audit.hasNextPage && (
          <Button onClick={() => audit.fetchNextPage()} loading={audit.isFetchingNextPage}>
            {t('Cargar más')}
          </Button>
        )}
      </div>
    </div>
  )
}
