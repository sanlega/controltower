import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect } from 'react'
import { confirmAction, toast } from '@/components/ui'
import { api, errorMessage, wsUrl } from '@/lib/api'
import type { BootTarget, Device, Group, MediaImage, Overview, PowerAction, RemoteSessionInfo } from '@/lib/types'
import { ACTION_LABEL, BOOT_LABEL } from '@/lib/utils'
import { t } from '@/lib/i18n'

export const useDevices = () => useQuery({ queryKey: ['devices'], queryFn: () => api.get<Device[]>('/devices') })
export const useDevice = (id: string | undefined) =>
  useQuery({ queryKey: ['devices', id], queryFn: () => api.get<Device>(`/devices/${id}`), enabled: !!id })
export const useOverview = () => useQuery({ queryKey: ['overview'], queryFn: () => api.get<Overview>('/overview') })
export const useGroups = () => useQuery({ queryKey: ['groups'], queryFn: () => api.get<Group[]>('/groups') })
export const useSessions = () =>
  useQuery({ queryKey: ['sessions'], queryFn: () => api.get<RemoteSessionInfo[]>('/sessions'), refetchInterval: 5000 })
export const useImages = () =>
  useQuery({
    queryKey: ['images'],
    queryFn: () => api.get<{ images: MediaImage[]; used_bytes: number; max_bytes: number }>('/images'),
  })
export const useSettings = () =>
  useQuery({ queryKey: ['settings'], queryFn: () => api.get<Record<string, unknown>>('/settings'), staleTime: 60_000 })

/** Subscribes to /ws/events and invalidates cached queries when the backend reports changes. */
export function useLiveEvents(enabled: boolean) {
  const qc = useQueryClient()
  useEffect(() => {
    if (!enabled) return
    let ws: WebSocket | null = null
    let retry: ReturnType<typeof setTimeout>
    let closed = false
    const connect = () => {
      ws = new WebSocket(wsUrl('/api/v1/ws/events'))
      ws.onmessage = (m) => {
        let ev: { type: string; device_id?: string; operation_id?: string }
        try {
          ev = JSON.parse(m.data)
        } catch {
          return
        }
        qc.invalidateQueries({ queryKey: ['devices'] })
        qc.invalidateQueries({ queryKey: ['overview'] })
        if (ev.type === 'bulk') qc.invalidateQueries({ queryKey: ['bulk'] })
        if (ev.type === 'remote_session') qc.invalidateQueries({ queryKey: ['sessions'] })
        if (ev.type === 'media') qc.invalidateQueries({ queryKey: ['images'] })
        if (ev.type === 'resync' || ev.type === 'devices_changed') qc.invalidateQueries()
      }
      ws.onclose = () => {
        if (!closed) retry = setTimeout(connect, 3000)
      }
    }
    connect()
    return () => {
      closed = true
      clearTimeout(retry)
      ws?.close()
    }
  }, [enabled, qc])
}

const DESTRUCTIVE: PowerAction[] = ['off', 'reset', 'power_cycle', 'graceful_off', 'graceful_reset']

/** Power action with confirmation for destructive ones. Returns true if sent. */
export async function powerAction(dev: Pick<Device, 'id' | 'name'>, action: PowerAction): Promise<boolean> {
  const destructive = DESTRUCTIVE.includes(action)
  if (destructive) {
    const ok = await confirmAction({
      title: `${ACTION_LABEL[action]}: ${dev.name}`,
      message: t('El sistema operativo puede perder datos no guardados. ¿Continuar?'),
      confirmLabel: ACTION_LABEL[action],
      danger: true,
    })
    if (!ok) return false
  }
  try {
    await api.post(`/devices/${dev.id}/power`, { action, confirm: destructive })
    toast.ok(t('{action} enviado a {name}', { action: ACTION_LABEL[action], name: dev.name }))
    return true
  } catch (e) {
    toast.error(`${dev.name}: ${errorMessage(e)}`)
    return false
  }
}

export async function bootAction(dev: Pick<Device, 'id' | 'name' | 'status'>, target: BootTarget): Promise<boolean> {
  const on = dev.status.power_state === 'on'
  const ok = await confirmAction({
    title: t('Arrancar en {target}', { target: BOOT_LABEL[target] }),
    message: on
      ? t('{name} está encendido: se configurará el siguiente arranque y se reiniciará ahora.', { name: dev.name })
      : t('{name} se encenderá con el arranque configurado.', { name: dev.name }),
    confirmLabel: on ? t('Configurar y reiniciar') : t('Configurar y encender'),
    danger: on,
  })
  if (!ok) return false
  try {
    await api.post(`/devices/${dev.id}/boot`, { target, apply_power: true, confirm: true })
    toast.ok(t('Arranque «{target}» enviado a {name}', { target: BOOT_LABEL[target], name: dev.name }))
    return true
  } catch (e) {
    toast.error(`${dev.name}: ${errorMessage(e)}`)
    return false
  }
}
