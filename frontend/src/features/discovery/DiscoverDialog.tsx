import { useState } from 'react'
import { Link } from 'react-router-dom'
import { DeviceForm } from '@/components/DeviceForm'
import { Badge, Button, Dialog, Empty, ErrorBox, Field, Input } from '@/components/ui'
import { useSettings } from '@/hooks/queries'
import { api } from '@/lib/api'
import { t } from '@/lib/i18n'

type Found = {
  ip: string
  http: boolean
  tls: boolean
  amt_version: string | null
  device?: { id: string; name: string }
}
type ScanResult = { scanned: number; elapsed_ms: number; found: Found[] }

/** Scan the allowed networks for AMT endpoints and add them as devices. */
export function DiscoverDialog({ onClose }: { onClose: () => void }) {
  const settings = useSettings()
  const allowed = (settings.data?.allowed_cidrs as string[] | undefined) ?? []
  const [cidr, setCidr] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const [res, setRes] = useState<ScanResult | null>(null)
  const [adding, setAdding] = useState<Found | null>(null)

  const scan = async () => {
    setBusy(true)
    setError(null)
    try {
      setRes(await api.post<ScanResult>('/discovery/scan', { cidr: cidr.trim() || undefined }))
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }

  if (adding)
    return (
      <DeviceForm
        open
        initial={{ name: adding.ip, host: adding.ip, tls: !adding.http, wsman_port: adding.http ? 16992 : 16993 }}
        onClose={() => {
          setAdding(null)
          void scan()
        }}
      />
    )

  return (
    <Dialog
      open
      wide
      onClose={onClose}
      title={t('Buscar equipos AMT en la red')}
      footer={
        <Button variant="ghost" onClick={onClose}>
          {t('Cerrar')}
        </Button>
      }
    >
      <div className="flex items-end gap-2">
        <div className="flex-1">
          <Field
            label={t('Red a escanear')}
            hint={t('Vacío = todas las redes permitidas ({cidrs}). Solo se prueban los puertos 16992/16993, sin enviar credenciales.', {
              cidrs: allowed.join(', ') || '—',
            })}
          >
            <Input value={cidr} onChange={(e) => setCidr(e.target.value)} placeholder={allowed[0] ?? '192.168.1.0/24'} />
          </Field>
        </div>
        <Button variant="primary" loading={busy} onClick={scan}>
          {t('Buscar')}
        </Button>
      </div>
      <ErrorBox error={error} />
      {res && (
        <div className="mt-4">
          <p className="mb-2 text-sm text-muted">
            {t('{n} direcciones en {s} s', { n: res.scanned, s: (res.elapsed_ms / 1000).toFixed(1) })}
          </p>
          {res.found.length === 0 ? (
            <Empty>{t('No se ha encontrado ningún equipo AMT.')}</Empty>
          ) : (
            <ul className="divide-y divide-line rounded-md border border-line">
              {res.found.map((f) => (
                <li key={f.ip} className="flex items-center gap-3 px-3 py-2 text-sm">
                  <span className="font-mono">{f.ip}</span>
                  <span className="text-muted">{f.amt_version ? `AMT ${f.amt_version}` : t('AMT (versión desconocida)')}</span>
                  {f.tls && <Badge tone="ok">TLS</Badge>}
                  <span className="ml-auto">
                    {f.device ? (
                      <Link className="hover:text-accent hover:underline" to={`/devices/${f.device.id}`} onClick={onClose}>
                        {t('Ya añadido: {name}', { name: f.device.name })}
                      </Link>
                    ) : (
                      <Button size="sm" variant="outline" onClick={() => setAdding(f)}>
                        {t('Añadir')}
                      </Button>
                    )}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </Dialog>
  )
}
