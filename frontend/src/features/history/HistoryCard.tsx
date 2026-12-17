import { useQuery } from '@tanstack/react-query'
import { Activity } from 'lucide-react'
import { useState } from 'react'
import { Button, Card, CardHeader, Empty } from '@/components/ui'
import { api } from '@/lib/api'
import { locale, t } from '@/lib/i18n'
import { AMT_STATE_LABEL, cn, POWER_LABEL } from '@/lib/utils'
import type { AmtState, PowerState } from '@/lib/types'

interface Bucket {
  t: number
  samples: number
  amt_online: number
  power_on: number
  latency_ms: number | null
}
interface History {
  from: number
  to: number
  bucket_secs: number
  summary: { samples: number; amt_online_pct: number | null; power_on_pct: number | null; avg_latency_ms: number | null }
  buckets: Bucket[]
  changes: { at: number; amt_state: AmtState; power_state: PowerState }[]
}

const RANGES = [
  { h: 24, label: '24 h' },
  { h: 168, label: '7 d' },
  { h: 720, label: '30 d' },
]
// Status colours (app palette): good / partial / bad. Bad also gets a hatch so it never relies on colour.
// Theme variables, so the chart follows the light/dark theme.
const GOOD = 'var(--color-ok)'
const PARTIAL = 'var(--color-warn)'
const BAD = 'var(--color-bad)'
const OFF = 'var(--color-line)'
const LINE = 'var(--color-accent)'
const W = 600

const fmtTime = (s: number, hours: number) =>
  new Date(s * 1000).toLocaleString(locale(), hours <= 24 ? { hour: '2-digit', minute: '2-digit' } : { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' })

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-md border border-line bg-panel-2 px-3 py-2">
      <div className="text-xs text-muted">{label}</div>
      <div className="text-lg font-semibold tabular-nums">{value}</div>
    </div>
  )
}

function Band({ h, label, value, color }: { h: History; label: string; value: (b: Bucket) => number; color: (v: number) => string }) {
  const span = h.to - h.from
  const bw = Math.max(1, (h.bucket_secs / span) * W - 0.5)
  return (
    <div className="flex items-center gap-2">
      <span className="w-20 shrink-0 text-xs text-muted">{label}</span>
      <svg viewBox={`0 0 ${W} 10`} preserveAspectRatio="none" className="h-3 w-full rounded-sm bg-panel-2" role="img" aria-label={label}>
        {h.buckets.map((b) => {
          const v = value(b)
          return (
            <rect key={b.t} x={((b.t - h.from) / span) * W} width={bw} height={10} fill={color(v) === 'hatch' ? 'url(#hatch-bad)' : color(v)}>
              <title>{`${fmtTime(b.t, 1)} · ${Math.round(v * 100)}%`}</title>
            </rect>
          )
        })}
      </svg>
    </div>
  )
}

/** Uptime and latency over time for one device, from the poller's samples. */
export function HistoryCard({ id }: { id: string }) {
  const [hours, setHours] = useState(24)
  const [hover, setHover] = useState<Bucket | null>(null)
  const q = useQuery({
    queryKey: ['history', id, hours],
    queryFn: () => api.get<History>(`/devices/${id}/history?hours=${hours}`),
    refetchInterval: 60_000,
  })
  const h = q.data
  const pct = (v: number | null) => (v == null ? '—' : `${v.toLocaleString(locale())} %`)

  let chart = null
  if (h && h.buckets.length) {
    const span = h.to - h.from
    const lat = h.buckets.filter((b) => b.latency_ms != null)
    const max = Math.max(50, ...lat.map((b) => b.latency_ms!)) * 1.15
    const H = 90
    const x = (s: number) => ((s - h.from + h.bucket_secs / 2) / span) * W
    const y = (ms: number) => H - (ms / max) * H
    // Break the line where buckets are missing (no samples) instead of bridging the gap.
    let d = ''
    let prev: number | null = null
    for (const b of lat) {
      d += `${prev != null && b.t - prev > h.bucket_secs ? 'M' : d ? 'L' : 'M'}${x(b.t).toFixed(1)},${y(b.latency_ms!).toFixed(1)}`
      prev = b.t
    }
    const onMove = (e: React.MouseEvent<SVGSVGElement>) => {
      const r = e.currentTarget.getBoundingClientRect()
      const s = h.from + ((e.clientX - r.left) / r.width) * span
      setHover(lat.reduce<Bucket | null>((best, b) => (!best || Math.abs(b.t - s) < Math.abs(best.t - s) ? b : best), null))
    }
    chart = (
      <div className="space-y-2">
        <svg width="0" height="0" className="absolute">
          <defs>
            <pattern id="hatch-bad" width="4" height="4" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
              <rect width="4" height="4" fill={BAD} />
              <line x1="0" y1="0" x2="0" y2="4" stroke="var(--color-panel)" strokeWidth="1.5" />
            </pattern>
          </defs>
        </svg>
        <Band h={h} label={t('AMT')} value={(b) => b.amt_online} color={(v) => (v >= 0.99 ? GOOD : v <= 0.01 ? 'hatch' : PARTIAL)} />
        <Band h={h} label={t('Encendido')} value={(b) => b.power_on} color={(v) => (v >= 0.5 ? GOOD : OFF)} />
        <div className="flex flex-wrap gap-x-4 gap-y-1 pl-22 text-[11px] text-muted">
          <span className="flex items-center gap-1"><i className="h-2 w-3 rounded-sm" style={{ background: GOOD }} />{t('Disponible / encendido')}</span>
          <span className="flex items-center gap-1"><i className="h-2 w-3 rounded-sm" style={{ background: PARTIAL }} />{t('Intermitente')}</span>
          <span className="flex items-center gap-1"><svg className="h-2 w-3"><rect width="12" height="8" fill="url(#hatch-bad)" /></svg>{t('Sin respuesta')}</span>
          <span className="flex items-center gap-1"><i className="h-2 w-3 rounded-sm" style={{ background: OFF }} />{t('Apagado o desconocido')}</span>
        </div>
        <div className="relative pt-2">
          <div className="mb-1 text-xs text-muted">{t('Latencia de AMT (ms)')}</div>
          <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="h-28 w-full" onMouseMove={onMove} onMouseLeave={() => setHover(null)}>
            {[0.5, 1].map((f) => (
              <line key={f} x1={0} x2={W} y1={H - f * H * (1 / 1.15)} y2={H - f * H * (1 / 1.15)} stroke="var(--color-line)" strokeWidth={1} vectorEffect="non-scaling-stroke" />
            ))}
            <path d={d} fill="none" stroke={LINE} strokeWidth={2} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
            {hover && <line x1={x(hover.t)} x2={x(hover.t)} y1={0} y2={H} stroke="var(--color-muted)" strokeWidth={1} vectorEffect="non-scaling-stroke" />}
          </svg>
          <span className="absolute top-6 right-0 text-[10px] text-muted tabular-nums">{Math.round(max / 1.15)} ms</span>
          {/* Markers as HTML so they stay round (the SVG stretches). Only when sparse, plus the hovered one. */}
          <div className="pointer-events-none absolute inset-x-0 top-7 h-28">
            {(lat.length <= 40 ? lat : hover ? [hover] : []).map((b) => (
              <i
                key={b.t}
                className={cn('absolute h-2 w-2 -translate-x-1/2 -translate-y-1/2 rounded-full ring-2 ring-panel', hover?.t === b.t && 'h-2.5 w-2.5')}
                style={{ left: `${(x(b.t) / W) * 100}%`, top: `${(y(b.latency_ms!) / H) * 100}%`, background: LINE }}
              />
            ))}
          </div>
          {hover && (
            <div
              className="pointer-events-none absolute top-0 z-10 rounded border border-line bg-panel-2 px-2 py-1 text-xs shadow-lg"
              style={{ left: `${Math.min(80, Math.max(0, (x(hover.t) / W) * 100 - 10))}%` }}
            >
              <div className="text-muted">{fmtTime(hover.t, hours)}</div>
              <div className="tabular-nums">{t('{ms} ms · AMT {pct}%', { ms: hover.latency_ms ?? '—', pct: Math.round(hover.amt_online * 100) })}</div>
            </div>
          )}
          <div className="flex justify-between text-[10px] text-muted tabular-nums">
            <span>{fmtTime(h.from, 720)}</span>
            <span>{fmtTime(h.to, 720)}</span>
          </div>
        </div>
      </div>
    )
  }

  return (
    <Card>
      <CardHeader
        title={t('Historial')}
        icon={<Activity className="h-4 w-4 text-accent" />}
        actions={RANGES.map((r) => (
          <Button key={r.h} size="sm" variant={hours === r.h ? 'secondary' : 'ghost'} onClick={() => setHours(r.h)}>
            {r.label}
          </Button>
        ))}
      />
      <div className="space-y-4 px-4 py-3">
        <div className="grid grid-cols-3 gap-2">
          <Stat label={t('AMT disponible')} value={pct(h?.summary.amt_online_pct ?? null)} />
          <Stat label={t('Encendido')} value={pct(h?.summary.power_on_pct ?? null)} />
          <Stat label={t('Latencia media')} value={h?.summary.avg_latency_ms != null ? `${h.summary.avg_latency_ms} ms` : '—'} />
        </div>
        {chart ?? <Empty>{q.isLoading ? t('Cargando…') : t('Aún no hay muestras: se guarda una por cada sondeo.')}</Empty>}
        {!!h?.changes.length && (
          <div>
            <div className="mb-1 text-xs font-medium text-muted">{t('Cambios de estado')}</div>
            <table className="w-full text-xs">
              <tbody>
                {h.changes.slice(0, 8).map((c) => (
                  <tr key={c.at} className="border-t border-line/60">
                    <td className="py-1 text-muted tabular-nums">{fmtTime(c.at, 720)}</td>
                    <td className={cn('py-1', c.amt_state === 'online' ? 'text-emerald-300' : 'text-red-300')}>{AMT_STATE_LABEL[c.amt_state]}</td>
                    <td className="py-1">{POWER_LABEL[c.power_state]}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </Card>
  )
}
