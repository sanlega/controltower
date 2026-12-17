import { ChevronDown, Power, Rocket } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Button, toast } from '@/components/ui'
import { api, errorMessage } from '@/lib/api'
import { bootAction, powerAction } from '@/hooks/queries'
import type { BootTarget, Device, PowerAction } from '@/lib/types'
import { ACTION_LABEL, BOOT_LABEL, cn } from '@/lib/utils'
import { t } from '@/lib/i18n'

function Menu({ label, icon, children, size = 'sm' }: { label: string; icon: React.ReactNode; children: (close: () => void) => React.ReactNode; size?: 'sm' | 'md' }) {
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const h = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false)
    document.addEventListener('mousedown', h)
    return () => document.removeEventListener('mousedown', h)
  }, [open])
  return (
    <div className="relative" ref={ref}>
      <Button size={size} onClick={() => setOpen((o) => !o)}>
        {icon}
        {label}
        <ChevronDown className="h-3 w-3" />
      </Button>
      {open && (
        <div className="animate-fade-in absolute right-0 z-40 mt-1 min-w-52 rounded-md border border-line bg-panel-2 py-1 shadow-xl">
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  )
}

function Item({ onClick, children, disabled }: { onClick: () => void; children: React.ReactNode; disabled?: boolean }) {
  return (
    <button
      disabled={disabled}
      onClick={onClick}
      className="block w-full cursor-pointer px-3 py-1.5 text-left text-sm hover:bg-line disabled:cursor-default disabled:opacity-40 disabled:hover:bg-transparent"
    >
      {children}
    </button>
  )
}

/** Works without AMT: a broadcast magic packet to the device's MAC. */
async function wakeOnLan(device: Device) {
  try {
    const r = await api.post<{ mac: string }>(`/devices/${device.id}/wol`)
    toast.ok(t('Wake-on-LAN enviado a {name} ({mac})', { name: device.name, mac: r.mac }))
  } catch (e) {
    toast.error(errorMessage(e))
  }
}

const ALL_ACTIONS: PowerAction[] = ['on', 'graceful_off', 'graceful_reset', 'off', 'reset', 'power_cycle']

export function PowerMenu({ device, size }: { device: Device; size?: 'sm' | 'md' }) {
  const avail = new Set(device.status.available_actions)
  const online = device.status.amt_state === 'online'
  return (
    <Menu label={t('Energía')} icon={<Power className="h-3.5 w-3.5" />} size={size}>
      {(close) => (
        <>
          {ALL_ACTIONS.map((a) => (
            <Item
              key={a}
              disabled={!online || !avail.has(a)}
              onClick={() => {
                close()
                powerAction(device, a)
              }}
            >
              {ACTION_LABEL[a]}
            </Item>
          ))}
          <div className="my-1 border-t border-line" />
          <Item
            onClick={() => {
              close()
              wakeOnLan(device)
            }}
          >
            {t('Wake-on-LAN')}
          </Item>
        </>
      )}
    </Menu>
  )
}

export function BootMenu({ device, size }: { device: Device; size?: 'sm' | 'md' }) {
  const b = device.capabilities?.boot
  const ok: Record<string, boolean> = {
    normal: true,
    bios: b?.bios_setup ?? true,
    pxe: b?.pxe ?? true,
    hard_drive: b?.hard_drive ?? true,
    optical: b?.optical ?? true,
  }
  const online = device.status.amt_state === 'online'
  const [solPick, setSol] = useState<boolean | null>(null)
  const sol = solPick ?? !!b?.sol
  return (
    <Menu label={t('Arranque')} icon={<Rocket className="h-3.5 w-3.5" />} size={size}>
      {(close) => (
        <>
          {(['bios', 'pxe', 'hard_drive', 'optical', 'normal'] as BootTarget[]).map((target) => (
            <Item
              key={target}
              disabled={!online || !ok[target]}
              onClick={() => {
                close()
                bootAction(device, target, sol && target !== 'normal')
              }}
            >
              {BOOT_LABEL[target]}
            </Item>
          ))}
          <div className="my-1 border-t border-line" />
          <label className={cn('flex items-center gap-2 px-3 py-1.5 text-sm', !b?.sol && 'opacity-40')} title={t('Redirige el texto del BIOS y del arranque a la consola SOL (UseSOL)')}>
            <input type="checkbox" disabled={!b?.sol} checked={sol} onChange={(e) => setSol(e.target.checked)} />
            {t('Mostrar en consola SOL')}
          </label>
        </>
      )}
    </Menu>
  )
}
