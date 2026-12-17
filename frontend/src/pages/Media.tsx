import { useQueryClient } from '@tanstack/react-query'
import { Disc3, Trash2, Upload } from 'lucide-react'
import { useRef, useState } from 'react'
import { PageHeader } from '@/components/Layout'
import { Badge, Button, Card, CardHeader, confirmAction, Empty, Field, Select, toast } from '@/components/ui'
import { useDevices, useImages, withRebootWarnings } from '@/hooks/queries'
import { api, errorMessage } from '@/lib/api'
import type { Device, MediaStatus } from '@/lib/types'
import { cn, formatBytes, formatDate } from '@/lib/utils'
import { DownloadButton, DownloadList } from '@/features/media/Downloads'
import { canResume, uploadImage, type UploadPhase } from '@/lib/upload'
import { t } from '@/lib/i18n'

function Level({ ok, label }: { ok: boolean; label: string }) {
  return <Badge tone={ok ? 'ok' : 'off'}>{label}</Badge>
}

function MountStatus({ d, m }: { d: Device; m: MediaStatus }) {
  const qc = useQueryClient()
  const unmount = async () => {
    try {
      await api.post(`/devices/${d.id}/media/unmount`)
      qc.invalidateQueries()
      toast.ok(t('Imagen desmontada'))
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  return (
    <div className="space-y-1.5 border-b border-line/60 px-4 py-3 last:border-0">
      <div className="flex items-center gap-2">
        <Disc3 className="h-4 w-4 text-sky-300" />
        <span className="font-medium">{d.name}</span>
        <span className="text-sm text-muted">← {m.image_name}</span>
        <Badge tone={m.error ? 'bad' : 'idle'}>{m.state}</Badge>
        <Button size="sm" variant="danger" className="ml-auto" onClick={unmount}>
          {t('Desmontar')}
        </Button>
      </div>
      <div className="flex flex-wrap gap-1.5">
        <Level ok={m.levels.redirection_established} label={t('1. Redirección establecida')} />
        <Level ok={m.levels.firmware_device_enabled} label={t('2. Dispositivo habilitado en firmware')} />
        <Level ok={m.levels.host_accessing_device} label={t('3. El equipo está leyendo')} />
      </div>
      <div className="text-xs text-muted">
        {m.device === 'cdrom' ? 'CD-ROM' : t('Disco extraíble')} · {t('{bytes} enviados · {reads} lecturas · desde {date}', { bytes: formatBytes(m.bytes_sent), reads: m.reads, date: formatDate(m.started_at) })}
        {m.firmware && ` · firmware: ${m.firmware}`}
      </div>
      {(m.error || m.last_firmware_error) && <div className="text-xs text-red-300">{m.error ?? m.last_firmware_error}</div>}
    </div>
  )
}

export function MediaPage() {
  const qc = useQueryClient()
  const images = useImages()
  const devices = useDevices()
  const fileRef = useRef<HTMLInputElement>(null)
  const [progress, setProgress] = useState<{ phase: UploadPhase; p: number } | null>(null)
  const [dev, setDev] = useState('')
  const [img, setImg] = useState('')
  const [start, setStart] = useState('reboot')
  const [boot, setBoot] = useState(true)
  const [useSol, setUseSol] = useState(true)
  const [progressEvents, setProgressEvents] = useState(false)
  const [busy, setBusy] = useState(false)

  const upload = async (f: File) => {
    setProgress({ phase: 'hash', p: 0 })
    try {
      await uploadImage(f, (phase, p) => setProgress({ phase, p }))
      toast.ok(t('{name} subida', { name: f.name }))
      qc.invalidateQueries({ queryKey: ['images'] })
    } catch (e) {
      toast.error(canResume(f) ? `${errorMessage(e)} ${t('Elige el mismo archivo para reanudar.')}` : errorMessage(e))
    } finally {
      setProgress(null)
    }
  }

  const del = async (id: string, name: string) => {
    if (!(await confirmAction({ title: t('Borrar {name}', { name }), message: t('Se eliminará el fichero del servidor.'), danger: true, confirmLabel: t('Borrar') }))) return
    try {
      await api.del(`/images/${id}`)
      qc.invalidateQueries({ queryKey: ['images'] })
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  const mount = async () => {
    const d = devices.data?.find((x) => x.id === dev)
    if (!d) return
    if (boot && !(await confirmAction({ title: t('Montar y arrancar {name}', { name: d.name }), message: withRebootWarnings(t('Se configurará el arranque desde el medio virtual y el equipo se reiniciará (o encenderá).'), d), danger: d.status.power_state === 'on', confirmLabel: t('Montar y arrancar') }))) return
    setBusy(true)
    try {
      await api.post(`/devices/${dev}/media/mount`, { image_id: img, start, boot, confirm: boot, use_sol: boot && useSol && solOk, progress_events: boot && progressEvents })
      toast.ok(t('Imagen montada'))
      qc.invalidateQueries()
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }

  const mounted = devices.data?.filter((d) => d.media) ?? []
  const solOk = devices.data?.find((x) => x.id === dev)?.capabilities?.boot?.sol ?? true
  const data = images.data

  return (
    <div>
      <PageHeader
        title={t('Medios virtuales')}
        subtitle={t('Imágenes ISO/IMG servidas al equipo por USB-R/IDE-R')}
        actions={
          <>
            <DownloadButton />
            <input
              ref={fileRef}
              type="file"
              accept=".iso,.img"
              className="hidden"
              onChange={(e) => {
                const f = e.target.files?.[0]
                if (f) upload(f)
                e.target.value = ''
              }}
            />
            <Button variant="primary" loading={progress != null} onClick={() => fileRef.current?.click()}>
              <Upload className="h-4 w-4" /> {progress == null
                ? t('Subir imagen')
                : progress.phase === 'hash'
                  ? t('Calculando SHA-256 {pct}%', { pct: Math.round(progress.p * 100) })
                  : progress.phase === 'verify'
                    ? t('Verificando…')
                    : t('Subiendo {pct}%', { pct: Math.round(progress.p * 100) })}
            </Button>
          </>
        }
      />
      <div className="grid gap-4 p-4 md:p-6 xl:grid-cols-2">
        <DownloadList />
        <Card>
          <CardHeader title={t('Imágenes')} actions={data && <span className="text-xs text-muted">{t('{used} de {max}', { used: formatBytes(data.used_bytes), max: formatBytes(data.max_bytes) })}</span>} />
          {!data?.images.length ? (
            <Empty>{t('No hay imágenes. Sube una ISO (CD) o IMG (disco).')}</Empty>
          ) : (
            data.images.map((i) => (
              <div key={i.id} className="flex items-center gap-2 border-b border-line/60 px-4 py-2 last:border-0">
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm">{i.filename}</div>
                  <div className="text-xs text-muted" title={`SHA-256 ${i.sha256}`}>
                    {formatBytes(i.size)} · {formatDate(i.created_at)}
                  </div>
                </div>
                {i.mounted_on && <Badge tone="idle">{t('montada')}</Badge>}
                <Button size="icon" variant="ghost" disabled={!!i.mounted_on} onClick={() => del(i.id, i.filename)} title={t('Borrar')}>
                  <Trash2 className="h-4 w-4" />
                </Button>
              </div>
            ))
          )}
        </Card>
        <Card>
          <CardHeader title={t('Montar en un equipo')} />
          <div className="space-y-3 p-4">
            <Field label={t('Equipo')}>
              <Select className="w-full" value={dev} onChange={(e) => setDev(e.target.value)}>
                <option value="">{t('Elige equipo…')}</option>
                {devices.data?.map((d) => (
                  <option key={d.id} value={d.id} disabled={!!d.media || d.status.amt_state !== 'online'}>
                    {d.name} {d.media ? t('(ya tiene medio)') : d.status.amt_state !== 'online' ? t('(sin AMT)') : ''}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label={t('Imagen')} hint={t('.iso se presenta como CD-ROM; .img como disco extraíble.')}>
              <Select className="w-full" value={img} onChange={(e) => setImg(e.target.value)}>
                <option value="">{t('Elige imagen…')}</option>
                {data?.images.map((i) => (
                  <option key={i.id} value={i.id} disabled={!!i.mounted_on}>
                    {i.filename}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label={t('Conexión del dispositivo')}>
              <Select className="w-full" value={start} onChange={(e) => setStart(e.target.value)}>
                <option value="reboot">{t('En el próximo reinicio (recomendado)')}</option>
                <option value="graceful">{t('Cuando el SO lo permita')}</option>
                <option value="now">{t('Ahora (en caliente)')}</option>
              </Select>
            </Field>
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={boot} onChange={(e) => setBoot(e.target.checked)} />
              {t('Arrancar desde este medio (configura el arranque y reinicia)')}
            </label>
            {boot && (
              <div className="space-y-1.5 pl-6 text-sm">
                <label className={cn('flex items-center gap-2', !solOk && 'opacity-40')}>
                  <input type="checkbox" disabled={!solOk} checked={useSol && solOk} onChange={(e) => setUseSol(e.target.checked)} />
                  {t('Mostrar el arranque en la consola SOL (UseSOL)')}
                </label>
                <label className="flex items-center gap-2">
                  <input type="checkbox" checked={progressEvents} onChange={(e) => setProgressEvents(e.target.checked)} />
                  {t('Registrar el progreso del BIOS en los eventos de AMT (ForcedProgressEvents)')}
                </label>
              </div>
            )}
            <Button variant="primary" disabled={!dev || !img} loading={busy} onClick={mount}>
              {t('Montar')}
            </Button>
          </div>
        </Card>
        <Card className="xl:col-span-2">
          <CardHeader title={t('Montajes activos')} />
          {mounted.length === 0 ? <Empty>{t('Ningún equipo tiene medios montados.')}</Empty> : mounted.map((d) => <MountStatus key={d.id} d={d} m={d.media!} />)}
        </Card>
      </div>
    </div>
  )
}
