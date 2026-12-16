import { Keyboard, Loader2, MonitorOff, RotateCw, UserRoundX } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type RFB from '@novnc/novnc'
import { Button } from '@/components/ui'
import type { KeyboardLayout } from '@/lib/types'
import { cn, tr } from '@/lib/utils'
import { sendKey } from './keys'
import { useKvm, type KvmState } from './KvmView'
import { t } from '@/lib/i18n'

export const STATE_LABEL: Record<KvmState, string> = tr({
  starting: 'Creando sesión…',
  connecting: 'Conectando con AMT…',
  connected: 'Conectado',
  disconnected: 'Desconectado',
  error: 'Error',
  busy: 'Ocupado',
})

/** The screen plus state overlays. Toolbars are rendered by the parent via the returned handle. */
export function KvmConsole({
  deviceId,
  layout,
  scale,
  viewOnly,
  compact,
  onState,
  onRfb,
  className,
}: {
  deviceId: string
  layout: KeyboardLayout | null
  scale: boolean
  viewOnly?: boolean
  compact?: boolean
  onState?: (s: KvmState, sessionId: string | null) => void
  onRfb?: (r: { get: () => RFB | null; reconnect: (takeover?: boolean) => void }) => void
  className?: string
}) {
  const [attempt, setAttempt] = useState(0)
  const [takeover, setTakeover] = useState(false)
  const { container, handle, state, message } = useKvm(deviceId, { attempt, takeover, layout, viewOnly, scale })
  const reconnect = (t = false) => {
    setTakeover(t)
    setAttempt((a) => a + 1)
  }
  const reconnectRef = useRef(reconnect)
  reconnectRef.current = reconnect

  useEffect(() => onState?.(state, handle.current.sessionId), [state, onState, handle])
  useEffect(() => {
    onRfb?.({ get: () => handle.current.rfb, reconnect: (t) => reconnectRef.current(t) })
  }, [onRfb, handle])
  // Layout change needs a new session (the backend applies it per session).
  const first = useRef(true)
  useEffect(() => {
    if (first.current) {
      first.current = false
      return
    }
    reconnectRef.current(false)
  }, [layout])

  return (
    <div className={cn('relative h-full w-full overflow-hidden bg-black', className)}>
      <div ref={container} className="kvm-screen h-full w-full" />
      {state !== 'connected' && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/80 p-4 text-center">
          {state === 'starting' || state === 'connecting' ? (
            <Loader2 className="h-8 w-8 animate-spin text-accent" />
          ) : state === 'busy' ? (
            <UserRoundX className="h-8 w-8 text-amber-300" />
          ) : (
            <MonitorOff className="h-8 w-8 text-muted" />
          )}
          <div className={cn('font-medium', compact ? 'text-xs' : 'text-sm')}>{STATE_LABEL[state]}</div>
          {message && <div className={cn('max-w-md text-muted', compact ? 'text-[11px]' : 'text-sm')}>{message}</div>}
          {(state === 'error' || state === 'disconnected') && (
            <Button size="sm" onClick={() => reconnect(false)}>
              <RotateCw className="h-3.5 w-3.5" /> {t('Reconectar')}
            </Button>
          )}
          {state === 'busy' && (
            <Button size="sm" variant="primary" onClick={() => reconnect(true)}>
              {t('Tomar el control')}
            </Button>
          )}
        </div>
      )}
    </div>
  )
}

const FKEYS = ['Esc', 'F1', 'F2', 'F9', 'F10', 'F11', 'F12', 'Del']

/** Quick buttons for BIOS / boot-menu keys plus Ctrl+Alt+Del and a full F-key menu. */
export function KeyButtons({ get, small }: { get: () => RFB | null; small?: boolean }) {
  const [open, setOpen] = useState(false)
  const size = small ? 'sm' : 'sm'
  return (
    <div className="relative flex items-center gap-1">
      {FKEYS.map((k) => (
        <Button key={k} size={size} variant="ghost" className="px-1.5 font-mono" onClick={() => sendKey(get(), k)} title={t('Enviar {key}', { key: k })}>
          {k}
        </Button>
      ))}
      <Button size={size} variant="ghost" onClick={() => get()?.sendCtrlAltDel()} title={t('Enviar Ctrl+Alt+Supr')}>
        {t('Ctrl+Alt+Supr')}
      </Button>
      <Button size="sm" variant="ghost" onClick={() => setOpen((o) => !o)} title={t('Más teclas')}>
        <Keyboard className="h-3.5 w-3.5" />
      </Button>
      {open && (
        <div className="absolute top-8 right-0 z-30 grid grid-cols-4 gap-1 rounded-md border border-line bg-panel-2 p-2 shadow-xl" onMouseLeave={() => setOpen(false)}>
          {['F1', 'F2', 'F3', 'F4', 'F5', 'F6', 'F7', 'F8', 'F9', 'F10', 'F11', 'F12', 'Esc', 'Tab', 'Enter', 'Del'].map((k) => (
            <Button key={k} size="sm" variant="secondary" className="font-mono" onClick={() => sendKey(get(), k)}>
              {k}
            </Button>
          ))}
        </div>
      )}
    </div>
  )
}
