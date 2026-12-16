import { Badge, Dot } from '@/components/ui'
import type { DeviceStatus } from '@/lib/types'
import { AMT_STATE_LABEL, deviceTone, POWER_LABEL } from '@/lib/utils'

export function PowerBadge({ status }: { status: DeviceStatus }) {
  const tone = deviceTone(status.amt_state, status.power_state)
  const label = status.amt_state === 'online' ? POWER_LABEL[status.power_state] : AMT_STATE_LABEL[status.amt_state]
  return (
    <Badge tone={tone} className="gap-1.5">
      <Dot tone={tone} />
      {label}
    </Badge>
  )
}
