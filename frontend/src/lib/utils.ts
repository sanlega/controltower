import { clsx, type ClassValue } from 'clsx'
import { twMerge } from 'tailwind-merge'
import type { GridSize } from '@/stores/ui'
import { locale, t } from './i18n'
import type { AmtState, PowerState } from './types'

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}

export function formatBytes(n: number | null | undefined): string {
  if (n == null) return t('No disponible')
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  let v = n
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`
}

export function timeAgo(iso: string | null | undefined): string {
  if (!iso) return t('nunca')
  const s = Math.round((Date.now() - new Date(iso).getTime()) / 1000)
  if (s < 5) return t('ahora')
  if (s < 60) return t('hace {n} s', { n: s })
  if (s < 3600) return t('hace {n} min', { n: Math.round(s / 60) })
  if (s < 86400) return t('hace {n} h', { n: Math.round(s / 3600) })
  return new Date(iso).toLocaleString(locale())
}

export function formatDate(iso: string | null | undefined): string {
  return iso ? new Date(iso).toLocaleString(locale()) : t('No disponible')
}

/** Label maps hold Spanish source text and translate on read. */
export const LABEL_MAPS: Record<string, string>[] = []
export const tr = <K extends string>(m: Record<K, string>): Record<K, string> => {
  LABEL_MAPS.push(m)
  return new Proxy(m, { get: (o, k) => (typeof k === 'string' && k in o ? t(o[k as K]) : undefined) })
}

export const AMT_STATE_LABEL: Record<AmtState, string> = tr({
  online: 'AMT en línea',
  offline: 'AMT sin conexión',
  timeout: 'Tiempo agotado',
  auth_failed: 'Credenciales incorrectas',
  protocol_error: 'Error de protocolo',
  incompatible: 'Configuración incompatible',
  unknown: 'Desconocido',
})

export const POWER_LABEL: Record<PowerState, string> = tr({
  on: 'Encendido',
  off: 'Apagado',
  sleep: 'Suspendido',
  hibernate: 'Hibernado',
  restarting: 'Reiniciando',
  unknown: 'Desconocido',
})

export const ACTION_LABEL: Record<string, string> = tr({
  on: 'Encender',
  off: 'Apagar',
  reset: 'Reiniciar (reset)',
  power_cycle: 'Ciclo de energía',
  graceful_off: 'Apagado ordenado',
  graceful_reset: 'Reinicio ordenado',
})

export const BOOT_LABEL: Record<string, string> = tr({
  normal: 'Arranque normal (limpiar overrides)',
  bios: 'BIOS / UEFI setup',
  pxe: 'Red (PXE)',
  hard_drive: 'Disco local',
  optical: 'CD/DVD',
  virtual_media: 'Medio virtual (CD)',
  virtual_floppy: 'Medio virtual (disco)',
})

/** The live state to show for a device, combining AMT reachability and power. */
export function deviceTone(amt: AmtState, power: PowerState): 'ok' | 'off' | 'warn' | 'bad' | 'idle' {
  if (amt === 'auth_failed' || amt === 'protocol_error' || amt === 'incompatible') return 'bad'
  if (amt !== 'online') return 'warn'
  if (power === 'on') return 'ok'
  if (power === 'restarting') return 'warn'
  if (power === 'off') return 'off'
  return 'idle'
}

/** Columns for the multi-KVM grid; size 0 = adaptive. */
export function gridColumns(size: GridSize, n: number): number {
  const count = size === 0 ? n : Math.min(size, n)
  if (count <= 1) return 1
  if (count <= 4) return 2
  if (count <= 9) return 3
  return Math.ceil(Math.sqrt(count))
}
