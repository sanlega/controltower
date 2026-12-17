import { FitAddon } from '@xterm/addon-fit'
import { Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import { ArrowLeft, RotateCw } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useNavigate, useParams } from 'react-router-dom'
import { Badge, Button } from '@/components/ui'
import { createSolDecoder } from '@/features/sol/decode'
import { useDevice } from '@/hooks/queries'
import { api, ApiError, errorMessage, wsUrl } from '@/lib/api'
import { t } from '@/lib/i18n'

export function SolPage() {
  const { id } = useParams()
  const nav = useNavigate()
  const dev = useDevice(id)
  const box = useRef<HTMLDivElement>(null)
  const [state, setState] = useState<'connecting' | 'connected' | 'closed' | 'busy'>('connecting')
  const [attempt, setAttempt] = useState(0)
  const [takeover, setTakeover] = useState(false)

  useEffect(() => {
    if (!id || !box.current) return
    const term = new Terminal({ fontFamily: 'JetBrains Mono, Cascadia Code, Consolas, monospace', fontSize: 14, cursorBlink: true, theme: { background: '#000000' } })
    const fit = new FitAddon()
    term.loadAddon(fit)
    term.open(box.current)
    fit.fit()
    const onResize = () => fit.fit()
    window.addEventListener('resize', onResize)
    let ws: WebSocket | null = null
    let sid: string | null = null
    let cancelled = false
    setState('connecting')
    term.writeln(`\x1b[36m[AMT Control] ${t('Abriendo Serial-over-LAN…')}\x1b[0m`)
    ;(async () => {
      try {
        const s = await api.post<{ session_id: string; token: string; ws_path: string }>(`/devices/${id}/sol/sessions`, { takeover })
        sid = s.session_id
        if (cancelled) {
          api.del(`/devices/${id}/sol/sessions/${sid}`).catch(() => {})
          return
        }
        ws = new WebSocket(wsUrl(`${s.ws_path}?token=${encodeURIComponent(s.token)}`))
        ws.binaryType = 'arraybuffer'
        const enc = new TextEncoder()
        const dec = createSolDecoder()
        ws.onopen = () => {
          setState('connected')
          term.writeln(`\x1b[36m[AMT Control] ${t('Conectado. La consola muestra lo que el BIOS/SO envíe al puerto serie.')}\x1b[0m`)
          term.writeln(`\x1b[36m[AMT Control] ${t('¿Pantalla en negro? Pulsa una flecha: el BIOS solo redibuja su menú al recibir una tecla. Para que salga el BIOS, arranca con la opción SOL activada.')}\x1b[0m`)
          term.focus()
        }
        ws.onmessage = (m) => term.write(typeof m.data === 'string' ? m.data : dec.decode(new Uint8Array(m.data)))
        ws.onclose = (e) => {
          if (cancelled) return
          setState('closed')
          term.writeln(`\r\n\x1b[33m[AMT Control] ${t('Sesión cerrada')}${e.reason ? `: ${e.reason}` : ''}\x1b[0m`)
        }
        term.onData((data) => ws?.readyState === WebSocket.OPEN && ws.send(enc.encode(data)))
      } catch (e) {
        if (cancelled) return
        setState(e instanceof ApiError && e.code === 'session_exists' ? 'busy' : 'closed')
        term.writeln(`\x1b[31m[AMT Control] ${errorMessage(e)}\x1b[0m`)
      }
    })()
    return () => {
      cancelled = true
      window.removeEventListener('resize', onResize)
      ws?.close()
      if (sid) api.del(`/devices/${id}/sol/sessions/${sid}`).catch(() => {})
      term.dispose()
    }
  }, [id, attempt, takeover])

  return (
    <div className="flex h-full flex-col bg-black">
      <div className="flex items-center gap-2 border-b border-line bg-panel px-2 py-1.5">
        <Button size="sm" variant="ghost" onClick={() => nav(`/devices/${id}`)}>
          <ArrowLeft className="h-4 w-4" />
        </Button>
        <span className="font-medium">SOL · {dev.data?.name ?? '…'}</span>
        <Badge tone={state === 'connected' ? 'ok' : state === 'connecting' ? 'idle' : 'bad'}>
          {{ connecting: t('Conectando…'), connected: t('Conectado'), closed: t('Cerrado'), busy: t('Ocupado') }[state]}
        </Badge>
        <div className="ml-auto flex gap-1.5">
          {state === 'busy' && (
            <Button size="sm" variant="primary" onClick={() => setTakeover(true)}>
              {t('Tomar el control')}
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={() => setAttempt((a) => a + 1)}>
            <RotateCw className="h-4 w-4" /> {t('Reconectar')}
          </Button>
        </div>
      </div>
      <div ref={box} className="min-h-0 flex-1 p-1" />
    </div>
  )
}
