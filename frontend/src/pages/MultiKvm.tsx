import { ChevronLeft, ChevronRight, Maximize2, Minimize2, PanelTopClose, PanelTopOpen, Plus, X } from 'lucide-react'
import { useCallback, useRef, useState } from 'react'
import type RFB from '@novnc/novnc'
import { Badge, Button, Card, Empty, Select } from '@/components/ui'
import { KeyButtons, KvmConsole, STATE_LABEL } from '@/features/kvm/KvmConsole'
import type { KvmState } from '@/features/kvm/KvmView'
import { useDevices } from '@/hooks/queries'
import type { Device } from '@/lib/types'
import { cn, gridColumns } from '@/lib/utils'
import { useUi, type GridSize } from '@/stores/ui'
import { t } from '@/lib/i18n'

function Tile({
  d,
  focused,
  hideControls,
  maximized,
  onFocus,
  onClose,
  onMove,
  onMaximize,
  hidden,
}: {
  hidden: boolean
  d: Device
  focused: boolean
  hideControls: boolean
  maximized: boolean
  onFocus: () => void
  onClose: () => void
  onMove: (dir: -1 | 1) => void
  onMaximize: () => void
}) {
  const [state, setState] = useState<KvmState>('starting')
  const rfb = useRef<{ get: () => RFB | null } | null>(null)
  const onState = useCallback((s: KvmState) => setState(s), [])
  const onRfb = useCallback((r: { get: () => RFB | null }) => (rfb.current = r), [])
  return (
    <div
      className={cn('flex min-h-0 flex-col overflow-hidden rounded-md border-2 bg-black', focused ? 'border-accent' : 'border-line', hidden && 'hidden')}
      onMouseDown={onFocus}
    >
      {!hideControls && (
        <div className="flex items-center gap-1 bg-panel px-2 py-1 text-xs">
          <span className="truncate font-medium">{d.name}</span>
          <Badge tone={state === 'connected' ? 'ok' : state === 'error' || state === 'busy' ? 'bad' : 'idle'}>{STATE_LABEL[state]}</Badge>
          {focused && <Badge tone="accent">{t('teclado')}</Badge>}
          <div className="ml-auto flex items-center">
            {focused && maximized && <KeyButtons get={() => rfb.current?.get() ?? null} small layout={d.keyboard_layout} />}
            <Button size="icon" variant="ghost" className="h-6 w-6" onClick={() => onMove(-1)} title={t('Mover a la izquierda')}>
              <ChevronLeft className="h-3.5 w-3.5" />
            </Button>
            <Button size="icon" variant="ghost" className="h-6 w-6" onClick={() => onMove(1)} title={t('Mover a la derecha')}>
              <ChevronRight className="h-3.5 w-3.5" />
            </Button>
            <Button size="icon" variant="ghost" className="h-6 w-6" onClick={onMaximize} title={maximized ? t('Restaurar') : t('Maximizar')}>
              {maximized ? <Minimize2 className="h-3.5 w-3.5" /> : <Maximize2 className="h-3.5 w-3.5" />}
            </Button>
            <Button size="icon" variant="ghost" className="h-6 w-6" onClick={onClose} title={t('Cerrar esta consola')}>
              <X className="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
      )}
      <div className="min-h-0 flex-1">
        {/* Only the focused tile receives keyboard and mouse; the rest are view-only. */}
        <KvmConsole deviceId={d.id} layout={null} scale viewOnly={!focused} compact={!maximized} onState={onState} onRfb={onRfb} />
      </div>
    </div>
  )
}

export function MultiKvmPage() {
  const devices = useDevices()
  const { gridDevices, setGridDevices, gridSize, setGridSize, gridHideControls, setGridHideControls } = useUi()
  const [focus, setFocus] = useState<string | null>(null)
  const [maximized, setMaximized] = useState<string | null>(null)
  const [adding, setAdding] = useState('')

  const byId = new Map(devices.data?.map((d) => [d.id, d]))
  const ids = gridDevices.filter((id) => byId.has(id))
  // Keep every tile mounted while maximized so other sessions are not dropped.
  const visible = gridSize === 0 || maximized ? ids : ids.slice(0, gridSize)
  const cols = maximized ? 1 : gridColumns(gridSize, ids.length)

  const move = (id: string, dir: -1 | 1) => {
    const i = ids.indexOf(id)
    const j = i + dir
    if (j < 0 || j >= ids.length) return
    const n = [...ids]
    ;[n[i], n[j]] = [n[j], n[i]]
    setGridDevices(n)
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <h1 className="mr-2 font-semibold">Multi-KVM</h1>
        <Select value={gridSize} onChange={(e) => setGridSize(Number(e.target.value) as GridSize)}>
          {[1, 2, 4, 6, 9].map((n) => (
            <option key={n} value={n}>
              {n === 1 ? t('{n} pantalla', { n }) : t('{n} pantallas', { n })}
            </option>
          ))}
          <option value={0}>{t('Adaptativo')}</option>
        </Select>
        <Select value={adding} onChange={(e) => {
          const v = e.target.value
          if (v) setGridDevices([...ids, v])
          setAdding('')
        }}>
          <option value="">{t('Añadir equipo…')}</option>
          {devices.data
            ?.filter((d) => !ids.includes(d.id))
            .map((d) => (
              <option key={d.id} value={d.id} disabled={d.status.amt_state !== 'online'}>
                {d.name}
              </option>
            ))}
        </Select>
        <Button size="sm" variant="ghost" onClick={() => setGridHideControls(!gridHideControls)} title={t('Ocultar/mostrar controles')}>
          {gridHideControls ? <PanelTopOpen className="h-4 w-4" /> : <PanelTopClose className="h-4 w-4" />}
        </Button>
        {ids.length > 0 && (
          <Button size="sm" variant="danger" onClick={() => setGridDevices([])}>
            {t('Cerrar todas')}
          </Button>
        )}
        <span className="ml-auto text-xs text-muted">
          {t('Haz clic en una pantalla para darle el teclado.')} {gridSize !== 0 && ids.length > gridSize && t('Mostrando {shown} de {total}.', { shown: gridSize, total: ids.length })}
        </span>
      </div>
      {ids.length === 0 ? (
        <div className="p-4 md:p-6">
          <Card>
            <Empty>
              <Plus className="mx-auto mb-2 h-6 w-6" />
              {t('Añade equipos con el selector de arriba, o selecciónalos en el panel y pulsa «Abrir en Multi-KVM».')}
            </Empty>
          </Card>
        </div>
      ) : (
        <div className="grid min-h-0 flex-1 gap-1.5 p-1.5" style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`, gridAutoRows: 'minmax(0, 1fr)' }}>
          {visible.map((id) => (
            <Tile
              key={id}
              hidden={!!maximized && maximized !== id}
              d={byId.get(id)!}
              focused={focus === id}
              maximized={maximized === id}
              hideControls={gridHideControls}
              onFocus={() => setFocus(id)}
              onClose={() => {
                setGridDevices(ids.filter((x) => x !== id))
                if (maximized === id) setMaximized(null)
              }}
              onMove={(dir) => move(id, dir)}
              onMaximize={() => setMaximized(maximized === id ? null : id)}
            />
          ))}
        </div>
      )}
    </div>
  )
}
