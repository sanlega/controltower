import { ArrowLeft, Camera, Circle, Expand, Eye, EyeOff, Maximize, Minimize, Rocket, RotateCw, Square, X } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useNavigate, useParams } from 'react-router-dom'
import type RFB from '@novnc/novnc'
import { PowerMenu } from '@/components/DeviceActions'
import { Badge, Button, Select, toast } from '@/components/ui'
import { screenshot, startRecording } from '@/features/kvm/capture'
import { KeyButtons, KvmConsole, STATE_LABEL } from '@/features/kvm/KvmConsole'
import type { KvmState } from '@/features/kvm/KvmView'
import { bootAction, useDevice, useSessions } from '@/hooks/queries'
import type { KeyboardLayout } from '@/lib/types'
import { useUi } from '@/stores/ui'
import { t } from '@/lib/i18n'

export function KvmPage() {
  const { id } = useParams()
  const nav = useNavigate()
  const dev = useDevice(id)
  const sessions = useSessions()
  const { keyboardLayout, setKeyboardLayout, prefs } = useUi()
  const [scale, setScale] = useState(prefs.kvmScale)
  const [viewOnly, setViewOnly] = useState(prefs.kvmViewOnly)
  const [state, setState] = useState<KvmState>('starting')
  const [sid, setSid] = useState<string | null>(null)
  const [fs, setFs] = useState(false)
  const rfbApi = useRef<{ get: () => RFB | null; reconnect: (t?: boolean) => void } | null>(null)
  const root = useRef<HTMLDivElement>(null)
  const stopRec = useRef<(() => void) | null>(null)
  const [recSince, setRecSince] = useState<number | null>(null)
  const [, tick] = useState(0)

  const onState = useCallback((s: KvmState, sessionId: string | null) => {
    setState(s)
    setSid(sessionId)
  }, [])
  const onRfb = useCallback((r: { get: () => RFB | null; reconnect: (t?: boolean) => void }) => (rfbApi.current = r), [])

  useEffect(() => {
    const h = () => setFs(!!document.fullscreenElement)
    document.addEventListener('fullscreenchange', h)
    return () => document.removeEventListener('fullscreenchange', h)
  }, [])

  // Keep the recording timer moving; stop (and save) the recording when leaving the page.
  useEffect(() => {
    if (recSince == null) return
    const i = setInterval(() => tick((n) => n + 1), 1000)
    return () => clearInterval(i)
  }, [recSince])
  useEffect(() => () => stopRec.current?.(), [])

  const canvas = () => root.current?.querySelector<HTMLCanvasElement>('.kvm-screen canvas') ?? null
  const shot = () => {
    const c = canvas()
    if (!c || state !== 'connected') return toast.error(t('La consola no está conectada'))
    screenshot(c, dev.data?.name ?? 'kvm')
  }
  const toggleRec = () => {
    if (stopRec.current) {
      stopRec.current()
      stopRec.current = null
      setRecSince(null)
      return
    }
    const c = canvas()
    if (!c || state !== 'connected') return toast.error(t('La consola no está conectada'))
    stopRec.current = startRecording(c, dev.data?.name ?? 'kvm')
    setRecSince(Date.now())
  }
  const recSecs = recSince == null ? 0 : Math.floor((Date.now() - recSince) / 1000)

  if (!id) return null
  const d = dev.data
  const layout: KeyboardLayout | null = keyboardLayout ?? d?.keyboard_layout ?? null
  const live = sessions.data?.find((s) => s.id === sid)
  const toggleFs = () => (document.fullscreenElement ? document.exitFullscreen() : root.current?.requestFullscreen())

  return (
    <div ref={root} className="flex h-full flex-col bg-black">
      <div className="flex flex-wrap items-center gap-1.5 border-b border-line bg-panel px-2 py-1.5">
        <Button size="sm" variant="ghost" onClick={() => nav(`/devices/${id}`)} title={t('Volver')}>
          <ArrowLeft className="h-4 w-4" />
        </Button>
        <span className="font-medium">{d?.name ?? '…'}</span>
        <Badge tone={state === 'connected' ? 'ok' : state === 'error' || state === 'busy' ? 'bad' : 'idle'}>{STATE_LABEL[state]}</Badge>
        {live && state === 'connected' && (
          <span className="text-xs text-muted tabular-nums">
            {live.width}×{live.height} · {live.latency_ms} ms
          </span>
        )}
        <div className="mx-2 hidden h-5 w-px bg-line md:block" />
        <KeyButtons get={() => rfbApi.current?.get() ?? null} layout={layout} />
        <div className="ml-auto flex flex-wrap items-center gap-1.5">
          <Select
            className="h-7 text-xs"
            value={layout ?? 'physical'}
            onChange={(e) => setKeyboardLayout(e.target.value as KeyboardLayout)}
            title={t('Distribución de teclado (reconecta)')}
          >
            <option value="physical">{t('Teclado: físico')}</option>
            <option value="es">{t('Teclado: español')}</option>
            <option value="us">{t('Teclado: inglés EE. UU.')}</option>
          </Select>
          <Button size="sm" variant="ghost" onClick={shot} title={t('Captura de pantalla (PNG)')}>
            <Camera className="h-4 w-4" />
          </Button>
          <Button size="sm" variant={recSince != null ? 'danger' : 'ghost'} onClick={toggleRec} title={recSince != null ? t('Detener y guardar grabación') : t('Grabar sesión (WebM)')}>
            {recSince != null ? (
              <>
                <Square className="h-3.5 w-3.5" />
                <span className="tabular-nums">
                  {Math.floor(recSecs / 60)}:{String(recSecs % 60).padStart(2, '0')}
                </span>
              </>
            ) : (
              <Circle className="h-4 w-4 text-red-400" />
            )}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setViewOnly((v) => !v)} title={viewOnly ? t('Permitir control') : t('Solo ver')}>
            {viewOnly ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setScale((s) => !s)} title={scale ? t('Tamaño real (100%)') : t('Ajustar a la ventana')}>
            {scale ? <Maximize className="h-4 w-4" /> : <Expand className="h-4 w-4" />}
          </Button>
          <Button size="sm" variant="ghost" onClick={toggleFs} title={t('Pantalla completa')}>
            {fs ? <Minimize className="h-4 w-4" /> : <Maximize className="h-4 w-4" />}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => rfbApi.current?.reconnect(false)} title={t('Reconectar')}>
            <RotateCw className="h-4 w-4" />
          </Button>
          {d && (
            <>
              <Button size="sm" onClick={() => bootAction(d, 'bios')} title={t('Configurar arranque a BIOS y reiniciar')}>
                <Rocket className="h-3.5 w-3.5" /> BIOS
              </Button>
              <PowerMenu device={d} />
            </>
          )}
          <Button size="sm" variant="danger" onClick={() => nav(`/devices/${id}`)} title={t('Cerrar sesión KVM')}>
            <X className="h-4 w-4" />
          </Button>
        </div>
      </div>
      <div className="min-h-0 flex-1">
        {/* Wait for the device: its keyboard layout arriving later would restart the session and race AMT. */}
        {d && <KvmConsole deviceId={id} layout={layout} scale={scale} viewOnly={viewOnly} onState={onState} onRfb={onRfb} />}
      </div>
    </div>
  )
}
