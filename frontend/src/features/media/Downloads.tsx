import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link2, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Badge, Button, Card, CardHeader, Dialog, Field, Input, toast } from '@/components/ui'
import { api, errorMessage } from '@/lib/api'
import { t } from '@/lib/i18n'
import { formatBytes, tr } from '@/lib/utils'

export interface MediaDownload {
  id: string
  filename: string
  source: string
  started_at: string
  state: 'running' | 'done' | 'error' | 'cancelled'
  error: string | null
  received: number
  total: number | null
}

const useDownloads = () =>
  useQuery({
    queryKey: ['downloads'],
    queryFn: () => api.get<{ downloads: MediaDownload[] }>('/images/downloads'),
    // Poll only while something is downloading.
    refetchInterval: (q) => (q.state.data?.downloads.some((d) => d.state === 'running') ? 1500 : false),
  })

/** "Download from URL" button + dialog. */
export function DownloadButton() {
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)
  const [url, setUrl] = useState('')
  const [filename, setFilename] = useState('')
  const [sha, setSha] = useState('')
  const [busy, setBusy] = useState(false)
  const submit = async () => {
    setBusy(true)
    try {
      await api.post('/images/downloads', { url, filename: filename || null, sha256: sha || null })
      toast.ok(t('Descarga iniciada en el servidor'))
      qc.invalidateQueries({ queryKey: ['downloads'] })
      setOpen(false)
      setUrl('')
      setFilename('')
      setSha('')
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <Button onClick={() => setOpen(true)}>
        <Link2 className="h-4 w-4" /> {t('Descargar desde URL')}
      </Button>
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title={t('Descargar imagen desde URL')}
        footer={
          <>
            <Button variant="ghost" onClick={() => setOpen(false)}>
              {t('Cancelar')}
            </Button>
            <Button variant="primary" loading={busy} disabled={!url.trim()} onClick={submit}>
              {t('Descargar')}
            </Button>
          </>
        }
      >
        <div className="space-y-3">
          <p className="text-sm text-muted">{t('El servidor descarga el archivo directamente: no pasa por tu navegador ni por el túnel.')}</p>
          <Field label="URL">
            <Input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://releases.ubuntu.com/…/ubuntu.iso" autoFocus />
          </Field>
          <Field label={t('Nombre del archivo (opcional)')} hint={t('Por defecto, el final de la URL. Debe acabar en .iso o .img.')}>
            <Input value={filename} onChange={(e) => setFilename(e.target.value)} placeholder="ubuntu-24.04.iso" />
          </Field>
          <Field label={t('SHA-256 esperado (opcional)')} hint={t('Si lo indicas, la imagen se descarta si no coincide.')}>
            <Input value={sha} onChange={(e) => setSha(e.target.value)} className="font-mono" />
          </Field>
        </div>
      </Dialog>
    </>
  )
}

const TONE = { running: 'accent', done: 'ok', error: 'bad', cancelled: 'off' } as const
const STATE = tr({ running: 'Descargando', done: 'Completada', error: 'Error', cancelled: 'Cancelada' })

/** Running and recent server-side downloads. Hidden when there are none. */
export function DownloadList() {
  const qc = useQueryClient()
  const q = useDownloads()
  const list = q.data?.downloads ?? []
  // Refresh the image library when a download finishes.
  const done = list.filter((d) => d.state === 'done').length
  const lastDone = useRef(done)
  useEffect(() => {
    if (done > lastDone.current) qc.invalidateQueries({ queryKey: ['images'] })
    lastDone.current = done
  }, [done, qc])

  if (!list.length) return null
  const remove = async (id: string) => {
    try {
      await api.del(`/images/downloads/${id}`)
      qc.invalidateQueries({ queryKey: ['downloads'] })
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  return (
    <Card className="xl:col-span-2">
      <CardHeader title={t('Descargas en el servidor')} />
      {list.map((d) => {
        const pct = d.total ? Math.min(100, (d.received / d.total) * 100) : null
        return (
          <div key={d.id} className="space-y-1.5 border-b border-line/60 px-4 py-3 last:border-0">
            <div className="flex items-center gap-2">
              <span className="font-medium">{d.filename}</span>
              <Badge tone={TONE[d.state]}>{STATE[d.state]}</Badge>
              <span className="ml-auto text-xs text-muted tabular-nums">
                {formatBytes(d.received)}
                {d.total ? ` / ${formatBytes(d.total)}` : ''}
              </span>
              <Button size="icon" variant="ghost" className="h-6 w-6" onClick={() => remove(d.id)} title={d.state === 'running' ? t('Cancelar descarga') : t('Quitar de la lista')}>
                <X className="h-3.5 w-3.5" />
              </Button>
            </div>
            {d.state === 'running' && (
              <div className="h-1.5 overflow-hidden rounded bg-panel-2">
                <div className={pct == null ? 'h-full w-1/3 animate-pulse bg-accent' : 'h-full bg-accent transition-all'} style={pct == null ? undefined : { width: `${pct}%` }} />
              </div>
            )}
            <div className="truncate text-xs text-muted" title={d.source}>
              {d.source}
            </div>
            {d.error && <div className="text-xs text-red-300">{d.error}</div>}
          </div>
        )
      })}
    </Card>
  )
}
