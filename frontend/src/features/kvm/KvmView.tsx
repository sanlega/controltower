import RFB from '@novnc/novnc'
import { useEffect, useRef, useState } from 'react'
import { api, ApiError, wsUrl } from '@/lib/api'
import type { KeyboardLayout } from '@/lib/types'
import { t } from '@/lib/i18n'

export type KvmState = 'starting' | 'connecting' | 'connected' | 'disconnected' | 'error' | 'busy'

export interface KvmHandle {
  rfb: RFB | null
  sessionId: string | null
}

/**
 * One live KVM console. Creates a backend session (single-use token), opens the WebSocket and
 * hands it to noVNC. The backend speaks plain RFB 3.8 to the browser and does the AMT side.
 * `attempt` changes force a reconnect; `takeover` closes another user's session for this device.
 */
// Per-device promise of the previous session's teardown, so a quick remount (StrictMode,
// reconnect) waits for the old session to be deleted instead of hitting "session_exists".
const releasing = new Map<string, Promise<unknown>>()

export function useKvm(
  deviceId: string,
  opts: { attempt: number; takeover: boolean; layout: KeyboardLayout | null; viewOnly?: boolean; scale: boolean },
) {
  const container = useRef<HTMLDivElement>(null)
  const handle = useRef<KvmHandle>({ rfb: null, sessionId: null })
  const [state, setState] = useState<KvmState>('starting')
  const [message, setMessage] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false
    let rfb: RFB | null = null
    let sid: string | null = null
    setState('starting')
    setMessage(null)

    ;(async () => {
      try {
        await releasing.get(deviceId)
        if (cancelled) return
        const s = await api.post<{ session_id: string; token: string; ws_path: string }>(`/devices/${deviceId}/kvm/sessions`, {
          takeover: opts.takeover,
          ...(opts.layout ? { keyboard_layout: opts.layout } : {}),
        })
        sid = s.session_id
        handle.current.sessionId = sid
        if (cancelled || !container.current) {
          release()
          return
        }
        setState('connecting')
        // Own the socket so we can read the close reason the backend sends.
        const ws = new WebSocket(wsUrl(`${s.ws_path}?token=${encodeURIComponent(s.token)}`))
        ws.binaryType = 'arraybuffer'
        let closeReason = ''
        ws.addEventListener('close', (e) => {
          closeReason = e.reason
        })
        rfb = new RFB(container.current, ws, { shared: true })
        handle.current.rfb = rfb
        rfb.scaleViewport = opts.scale
        rfb.clipViewport = !opts.scale
        rfb.viewOnly = !!opts.viewOnly
        rfb.background = '#000'
        rfb.qualityLevel = 6
        rfb.addEventListener('connect', () => !cancelled && setState('connected'))
        rfb.addEventListener('disconnect', (e) => {
          if (cancelled) return
          const clean = (e as CustomEvent<{ clean: boolean }>).detail?.clean
          // The close event fires before noVNC's disconnect, so the reason is available here.
          setTimeout(() => {
            setMessage(closeReason || (clean ? t('Sesión cerrada') : t('Conexión perdida')))
            setState(clean && !closeReason ? 'disconnected' : 'error')
          }, 0)
          handle.current.rfb = null
        })
      } catch (e) {
        if (cancelled) return
        if (e instanceof ApiError && e.code === 'session_exists') {
          setState('busy')
          setMessage(e.message)
        } else {
          setState('error')
          setMessage(e instanceof Error ? e.message : String(e))
        }
      }
    })()

    function release() {
      if (!sid) return
      // Session may already be gone; ignore errors.
      const p = api.del(`/devices/${deviceId}/kvm/sessions/${sid}`).catch(() => {})
      sid = null
      releasing.set(deviceId, p)
    }

    return () => {
      cancelled = true
      rfb?.disconnect()
      handle.current.rfb = null
      release()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [deviceId, opts.attempt])

  // Live-toggle scale and view-only without reconnecting.
  useEffect(() => {
    const r = handle.current.rfb
    if (!r) return
    r.scaleViewport = opts.scale
    r.clipViewport = !opts.scale
  }, [opts.scale, state])
  useEffect(() => {
    if (handle.current.rfb) handle.current.rfb.viewOnly = !!opts.viewOnly
  }, [opts.viewOnly, state])

  return { container, handle, state, message }
}
