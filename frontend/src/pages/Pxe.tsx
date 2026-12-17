import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Network, Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { PageHeader } from '@/components/Layout'
import { Badge, Button, Card, CardHeader, confirmAction, Dialog, Empty, ErrorBox, Field, Input, Select, toast } from '@/components/ui'
import { useDevices } from '@/hooks/queries'
import { api, errorMessage } from '@/lib/api'
import { t } from '@/lib/i18n'
import { formatBytes, timeAgo, tr } from '@/lib/utils'
import { useIsAdmin } from '@/stores/auth'

interface Settings {
  enabled: boolean
  server_ip: string | null
  unknown_clients: 'ignore' | 'menu'
  efi_binary: 'ipxe.efi' | 'snponly.efi'
  menu_timeout_seconds: number
}
interface PxeState {
  settings: Settings
  running: boolean
  service: { listeners: Record<string, string>; lan_ip: string | null; server_ip: string | null; http_url: string | null; at: string } | null
  ipxe_files: { name: string; present: boolean }[]
  ipxe_dir: string
}
interface Boot {
  kind: string
  kernel: string
  initrds: string[]
  cmdline: string
}
interface PxeImage {
  id: string
  filename: string
  size: number
  mode: 'auto' | 'sanboot' | 'custom'
  detected: Boot
  effective: Boot
}
interface Assignment {
  id: string
  mac: string
  device_id: string | null
  device_name: string | null
  image_id: string
  image_name: string | null
  once: boolean
  consumed_at: string | null
  created_by: string
  created_at: string
}
interface LogRow {
  id: number
  ts: string
  mac: string | null
  ip: string | null
  kind: string
  detail: string
}

const KIND_LABEL: Record<string, string> = tr({
  arch: 'Arch / CachyOS (archiso)',
  ubuntu: 'Ubuntu y derivadas (casper)',
  'debian-live': 'Debian live (live-boot)',
  'fedora-live': 'Fedora live (dracut)',
  'rhel-installer': 'Instalador RHEL/Fedora (anaconda)',
  opensuse: 'Instalador openSUSE',
  alpine: 'Alpine',
  windows: 'Windows (wimboot)',
  sanboot: 'ISO completo (sanboot)',
  custom: 'Personalizado',
})
const kindLabel = (k: string) => KIND_LABEL[k] ?? k

function SettingsCard({ s }: { s: PxeState }) {
  const qc = useQueryClient()
  const isAdmin = useIsAdmin()
  const [f, setF] = useState<Settings>(s.settings)
  const [busy, setBusy] = useState(false)
  const save = async (next: Settings) => {
    setBusy(true)
    try {
      await api.put('/pxe/settings', next)
      setF(next)
      toast.ok(t('Guardado'))
      qc.invalidateQueries({ queryKey: ['pxe'] })
    } catch (e) {
      toast.error(errorMessage(e))
    }
    setBusy(false)
  }
  const missing = s.ipxe_files.filter((x) => !x.present).map((x) => x.name)
  return (
    <Card>
      <CardHeader
        icon={<Network className="h-4 w-4 text-accent" />}
        title={t('Servidor de arranque')}
        actions={<Badge tone={s.settings.enabled ? 'ok' : 'off'}>{s.settings.enabled ? t('Activo') : t('Desactivado')}</Badge>}
      />
      <div className="space-y-3 p-4 text-sm">
        <div className="grid gap-1 text-xs sm:grid-cols-2">
          {Object.entries(s.service?.listeners ?? {}).map(([k, v]) => (
            <div key={k} className="flex items-center gap-2">
              <Badge tone={v.startsWith('ok') ? 'ok' : 'bad'}>{k}</Badge>
              <span className="truncate text-muted" title={v}>
                {v}
              </span>
            </div>
          ))}
          <div className="text-muted">
            {t('IP del servidor')}: <span className="text-fg">{s.service?.server_ip ?? t('desconocida')}</span>
          </div>
          <div className="text-muted">
            HTTP: <span className="text-fg">{s.service?.http_url ?? t('desactivado')}</span>
          </div>
        </div>
        {!s.running ? (
          <p className="text-xs text-red-300">{t('El servicio PXE (amt-pxe) no está en marcha: redespliega con el docker-compose.yml actual.')}</p>
        ) : (
          !s.service?.lan_ip && (
            <p className="text-xs text-red-300">{t('El servicio PXE no está en la red de la LAN (necesita network_mode: host): los equipos no lo verán.')}</p>
          )
        )}
        {missing.length > 0 && (
          <p className="text-xs text-amber-300">{t('Faltan binarios de iPXE en {dir}: {files}', { dir: s.ipxe_dir, files: missing.join(', ') })}</p>
        )}
        <p className="text-xs text-muted">
          {t(
            'Funciona como proxyDHCP: el router sigue dando las IPs y este servidor solo añade el arranque. No debe haber otro servidor PXE en la red. Con Secure Boot activado, iPXE (sin firmar) no arranca.',
          )}
        </p>
        <fieldset disabled={!isAdmin || busy} className="grid gap-3 sm:grid-cols-2">
          <label className="flex items-center gap-2 sm:col-span-2">
            <input type="checkbox" checked={f.enabled} onChange={(e) => save({ ...f, enabled: e.target.checked })} />
            {t('Responder a los equipos que arrancan por red')}
          </label>
          <Field label={t('IP del servidor en la LAN')} hint={t('Vacío = detectarla automáticamente')}>
            <Input
              value={f.server_ip ?? ''}
              placeholder={s.service?.server_ip ?? '192.168.1.10'}
              onChange={(e) => setF({ ...f, server_ip: e.target.value.trim() || null })}
            />
          </Field>
          <Field label={t('Equipos sin asignación')}>
            <Select
              className="w-full"
              value={f.unknown_clients}
              onChange={(e) => setF({ ...f, unknown_clients: e.target.value as Settings['unknown_clients'] })}
            >
              <option value="ignore">{t('Ignorarlos (arrancan desde disco)')}</option>
              <option value="menu">{t('Mostrarles un menú con todas las imágenes')}</option>
            </Select>
          </Field>
          <Field label={t('iPXE para UEFI')} hint={t('snponly.efi usa el driver de red del firmware (más compatible); ipxe.efi trae sus propios drivers.')}>
            <Select className="w-full" value={f.efi_binary} onChange={(e) => setF({ ...f, efi_binary: e.target.value as Settings['efi_binary'] })}>
              <option value="snponly.efi">snponly.efi</option>
              <option value="ipxe.efi">ipxe.efi</option>
            </Select>
          </Field>
          <Field label={t('Espera del menú (segundos)')}>
            <Input
              type="number"
              min={0}
              max={600}
              value={f.menu_timeout_seconds}
              onChange={(e) => setF({ ...f, menu_timeout_seconds: Number(e.target.value) })}
            />
          </Field>
          <div className="sm:col-span-2">
            <Button variant="primary" onClick={() => save(f)} loading={busy}>
              {t('Guardar')}
            </Button>
          </div>
        </fieldset>
      </div>
    </Card>
  )
}

function ProfileDialog({ img, onClose }: { img: PxeImage; onClose: () => void }) {
  const qc = useQueryClient()
  const base = img.mode === 'custom' ? img.effective : img.detected
  const [mode, setMode] = useState(img.mode)
  const [kernel, setKernel] = useState(base.kernel)
  const [initrds, setInitrds] = useState(base.initrds.join(' '))
  const [cmdline, setCmdline] = useState(base.cmdline)
  const [error, setError] = useState<unknown>(null)
  const save = async () => {
    try {
      await api.put(`/pxe/images/${img.id}`, { mode, kernel, initrds, cmdline })
      qc.invalidateQueries({ queryKey: ['pxe-images'] })
      onClose()
    } catch (e) {
      setError(e)
    }
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('Arranque de {name}', { name: img.filename })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t('Cancelar')}
          </Button>
          <Button variant="primary" onClick={save}>
            {t('Guardar')}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <p className="text-xs text-muted">{t('Detectado: {kind}', { kind: kindLabel(img.detected.kind) })}</p>
        <Field label={t('Modo')}>
          <Select className="w-full" value={mode} onChange={(e) => setMode(e.target.value as PxeImage['mode'])}>
            <option value="auto">{t('Automático (lo detectado)')}</option>
            <option value="custom">{t('Personalizado: kernel, initrd y parámetros')}</option>
            <option value="sanboot">{t('ISO completo (sanboot)')}</option>
          </Select>
        </Field>
        {mode === 'custom' && (
          <>
            <Field label={t('Kernel (ruta dentro del ISO)')}>
              <Input value={kernel} onChange={(e) => setKernel(e.target.value)} placeholder="casper/vmlinuz" />
            </Field>
            <Field label={t('Initrds (separados por espacios)')}>
              <Input value={initrds} onChange={(e) => setInitrds(e.target.value)} placeholder="casper/initrd" />
            </Field>
            <Field label={t('Parámetros del kernel')} hint={t('{base} = carpeta raíz del ISO por HTTP, {iso} = el ISO entero')}>
              <textarea
                className="h-24 w-full rounded-md border border-line bg-panel-2 p-2 font-mono text-xs"
                value={cmdline}
                onChange={(e) => setCmdline(e.target.value)}
              />
            </Field>
          </>
        )}
        <ErrorBox error={error} />
      </div>
    </Dialog>
  )
}

function ImagesCard() {
  const isAdmin = useIsAdmin()
  const q = useQuery({ queryKey: ['pxe-images'], queryFn: () => api.get<PxeImage[]>('/pxe/images') })
  const [edit, setEdit] = useState<PxeImage | null>(null)
  return (
    <Card>
      <CardHeader title={t('Imágenes')} />
      {!q.data?.length ? (
        <Empty>{t('No hay imágenes. Súbelas en Medios virtuales.')}</Empty>
      ) : (
        q.data.map((i) => (
          <div key={i.id} className="flex flex-wrap items-center gap-3 border-b border-line/60 px-4 py-3 last:border-0">
            <div className="min-w-0 flex-1">
              <div className="truncate font-medium">{i.filename}</div>
              <div className="truncate font-mono text-[11px] text-muted" title={i.effective.cmdline}>
                {i.effective.kernel ? `${i.effective.kernel} · ${i.effective.cmdline}` : formatBytes(i.size)}
              </div>
            </div>
            <Badge tone={i.effective.kind === 'sanboot' ? 'warn' : 'accent'}>{kindLabel(i.effective.kind)}</Badge>
            {i.mode !== 'auto' && <Badge tone="idle">{t('Ajustado a mano')}</Badge>}
            {isAdmin && (
              <Button size="icon" variant="ghost" onClick={() => setEdit(i)} title={t('Editar')}>
                <Pencil className="h-3.5 w-3.5" />
              </Button>
            )}
          </div>
        ))
      )}
      {edit && <ProfileDialog img={edit} onClose={() => setEdit(null)} />}
    </Card>
  )
}

function AssignDialog({ images, onClose }: { images: PxeImage[]; onClose: () => void }) {
  const qc = useQueryClient()
  const devices = useDevices()
  const [imageId, setImageId] = useState(images[0]?.id ?? '')
  const [ids, setIds] = useState<string[]>([])
  const [macs, setMacs] = useState('')
  const [once, setOnce] = useState(true)
  const [bootNow, setBootNow] = useState(true)
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const macList = macs.split(/[\s,;]+/).filter(Boolean)
  const save = async () => {
    if (bootNow && ids.length) {
      const ok = await confirmAction({
        title: t('Arrancar por red ahora'),
        message: t('Se reiniciarán o encenderán {n} equipos para que arranquen desde la red.', { n: ids.length }),
        danger: true,
        confirmLabel: t('Arrancar'),
      })
      if (!ok) return
    }
    setBusy(true)
    setError(null)
    try {
      const r = await api.post<{ results: { ok: boolean; mac?: string; device_id?: string; error?: string }[] }>('/pxe/assignments', {
        image_id: imageId,
        device_ids: ids,
        macs: macList,
        once,
        boot_now: bootNow,
      })
      const bad = r.results.filter((x) => !x.ok)
      if (bad.length) toast.error(bad.map((x) => `${devices.data?.find((d) => d.id === x.device_id)?.name ?? x.mac ?? ''}: ${x.error}`).join('\n'))
      else toast.ok(t('Asignado'))
      qc.invalidateQueries({ queryKey: ['pxe-assignments'] })
      onClose()
    } catch (e) {
      setError(e)
    }
    setBusy(false)
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('Asignar imagen')}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t('Cancelar')}
          </Button>
          <Button variant="primary" onClick={save} loading={busy} disabled={!imageId || (!ids.length && !macList.length)}>
            {t('Asignar')}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label={t('Imagen')}>
          <Select className="w-full" value={imageId} onChange={(e) => setImageId(e.target.value)}>
            {images.map((i) => (
              <option key={i.id} value={i.id}>
                {i.filename} — {kindLabel(i.effective.kind)}
              </option>
            ))}
          </Select>
        </Field>
        <div>
          <div className="mb-1 text-xs font-medium text-muted">{t('Equipos AMT')}</div>
          <div className="max-h-48 space-y-1 overflow-auto rounded border border-line p-2">
            {devices.data?.map((d) => (
              <label key={d.id} className="flex items-center gap-2 text-sm">
                <input
                  type="checkbox"
                  checked={ids.includes(d.id)}
                  onChange={(e) => setIds((m) => (e.target.checked ? [...m, d.id] : m.filter((x) => x !== d.id)))}
                />
                {d.name} <span className="text-xs text-muted">{d.host}</span>
              </label>
            ))}
          </div>
        </div>
        <Field label={t('Otras MAC (sin AMT)')} hint={t('Separadas por espacios o comas')}>
          <Input value={macs} onChange={(e) => setMacs(e.target.value)} placeholder="aa:bb:cc:dd:ee:ff" />
        </Field>
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={once} onChange={(e) => setOnce(e.target.checked)} />
          {t('Solo una vez (el siguiente arranque vuelve al disco)')}
        </label>
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={bootNow} onChange={(e) => setBootNow(e.target.checked)} />
          {t('Arrancar ahora por red los equipos AMT (reinicia o enciende)')}
        </label>
        <ErrorBox error={error} />
      </div>
    </Dialog>
  )
}

function AssignmentsCard() {
  const qc = useQueryClient()
  const q = useQuery({ queryKey: ['pxe-assignments'], queryFn: () => api.get<Assignment[]>('/pxe/assignments'), refetchInterval: 10_000 })
  const images = useQuery({ queryKey: ['pxe-images'], queryFn: () => api.get<PxeImage[]>('/pxe/images') })
  const [open, setOpen] = useState(false)
  const del = async (a: Assignment) => {
    try {
      await api.del(`/pxe/assignments/${a.id}`)
      qc.invalidateQueries({ queryKey: ['pxe-assignments'] })
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  return (
    <Card>
      <CardHeader
        title={t('Asignaciones')}
        actions={
          <Button size="sm" variant="primary" onClick={() => setOpen(true)} disabled={!images.data?.length}>
            <Plus className="h-3.5 w-3.5" /> {t('Asignar imagen')}
          </Button>
        }
      />
      {!q.data?.length ? (
        <Empty>{t('Ningún equipo tiene imagen asignada.')}</Empty>
      ) : (
        q.data.map((a) => (
          <div key={a.id} className="flex flex-wrap items-center gap-3 border-b border-line/60 px-4 py-3 text-sm last:border-0">
            <div className="min-w-0 flex-1">
              <div className="font-medium">
                {a.device_name ?? a.mac} <span className="font-mono text-xs text-muted">{a.device_name ? a.mac : ''}</span>
              </div>
              <div className="truncate text-xs text-muted">
                {a.image_name ?? a.image_id} · {a.created_by} · {timeAgo(a.created_at)}
              </div>
            </div>
            {a.consumed_at ? (
              <Badge tone="off">{t('Usada {ago}', { ago: timeAgo(a.consumed_at) })}</Badge>
            ) : (
              <Badge tone="ok">{a.once ? t('Pendiente (una vez)') : t('Siempre')}</Badge>
            )}
            <Button size="icon" variant="ghost" onClick={() => del(a)} title={t('Quitar')}>
              <Trash2 className="h-3.5 w-3.5" />
            </Button>
          </div>
        ))
      )}
      {open && images.data && <AssignDialog images={images.data} onClose={() => setOpen(false)} />}
    </Card>
  )
}

function LogCard() {
  const q = useQuery({ queryKey: ['pxe-log'], queryFn: () => api.get<LogRow[]>('/pxe/log'), refetchInterval: 4_000 })
  return (
    <Card>
      <CardHeader title={t('Registro')} />
      {!q.data?.length ? (
        <Empty>{t('Todavía no ha arrancado nadie por red.')}</Empty>
      ) : (
        <div className="max-h-96 overflow-auto font-mono text-xs">
          {q.data.map((r) => (
            <div key={r.id} className="flex gap-3 border-b border-line/40 px-4 py-1.5 last:border-0">
              <span className="shrink-0 text-muted">{new Date(r.ts).toLocaleTimeString()}</span>
              <span className="w-10 shrink-0 text-accent">{r.kind}</span>
              <span className="shrink-0 text-muted">{r.mac ?? r.ip ?? ''}</span>
              <span className="min-w-0 break-all">{r.detail}</span>
            </div>
          ))}
        </div>
      )}
    </Card>
  )
}

export function PxePage() {
  const q = useQuery({ queryKey: ['pxe'], queryFn: () => api.get<PxeState>('/pxe'), refetchInterval: 15_000 })
  return (
    <>
      <PageHeader title={t('Arranque en red')} subtitle={t('Sirve las imágenes por PXE a los equipos de la LAN')} />
      <div className="grid gap-4 p-4 md:p-6 xl:grid-cols-2">
        <div className="space-y-4">
          {q.data ? <SettingsCard key={JSON.stringify(q.data.settings)} s={q.data} /> : <ErrorBox error={q.error} />}
          <ImagesCard />
        </div>
        <div className="space-y-4">
          <AssignmentsCard />
          <LogCard />
        </div>
      </div>
    </>
  )
}
