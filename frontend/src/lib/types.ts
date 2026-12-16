export type AmtState = 'online' | 'offline' | 'timeout' | 'auth_failed' | 'protocol_error' | 'incompatible' | 'unknown'
export type PowerState = 'on' | 'off' | 'sleep' | 'hibernate' | 'restarting' | 'unknown'
export type PowerAction = 'on' | 'off' | 'reset' | 'power_cycle' | 'graceful_off' | 'graceful_reset'
export type BootTarget = 'normal' | 'bios' | 'pxe' | 'hard_drive' | 'optical' | 'virtual_media' | 'virtual_floppy'
export type KeyboardLayout = 'physical' | 'us' | 'es'

export interface DeviceStatus {
  amt_state: AmtState
  power_state: PowerState
  available_actions: PowerAction[]
  error_message?: string | null
  latency_ms?: number | null
  last_poll_at?: string | null
  last_ok_at?: string | null
}

export interface Capabilities {
  amt_version: string | null
  provisioning_mode_name: string
  opt_in_required: number | null
  redirection_listener: boolean
  sol_enabled: boolean
  ider_enabled: boolean
  kvm_enabled: boolean
  kvm_enabled_by_mebx: boolean | null
  kvm_port_5900: boolean | null
  kvm_session_timeout_min: number | null
  boot: { bios_setup: boolean; pxe: boolean; hard_drive: boolean; optical: boolean; ider: boolean; sol: boolean }
  notes: string[]
}

export interface RemoteSessionInfo {
  id: string
  device_id: string
  kind: 'kvm' | 'sol'
  transport: string
  status: string
  username: string
  created_at: string
  latency_ms: number
  bytes_down: number
  bytes_up: number
  width: number
  height: number
}

export interface MediaStatus {
  mount_id: string
  image_id: string
  image_name: string
  device: 'cdrom' | 'removable_disk'
  state: string
  error: string | null
  started_at: string
  bytes_sent: number
  reads: number
  levels: { redirection_established: boolean; firmware_device_enabled: boolean; host_accessing_device: boolean }
  firmware: string | null
  last_firmware_error: string | null
}

export interface Device {
  id: string
  name: string
  host: string
  username: string
  wsman_port: number
  redirection_port: number
  tls: boolean
  kvm_transport: 'intel' | 'rfb'
  keyboard_layout: KeyboardLayout
  amt_version: string | null
  model: string | null
  notes: string
  source: string
  created_at: string
  updated_at: string
  status: DeviceStatus
  tags: string[]
  groups: { id: string; name: string; color: string }[]
  capabilities: Capabilities | null
  capabilities_updated_at: string | null
  sessions: RemoteSessionInfo[]
  has_rfb_password: boolean
  settings?: { wol_mac?: string }
  media: MediaStatus | null
}

export interface Group {
  id: string
  name: string
  description: string
  color: string
  device_count: number
  device_ids: string[]
}

export interface Overview {
  total: number
  powered_on: number
  powered_off: number
  sleeping: number
  amt_unreachable: number
  auth_errors: number
  other_errors: number
  kvm_sessions: number
  kvm_max_sessions: number
  last_update: string | null
}

export interface BulkOperation {
  id: string
  username: string | null
  operation: string
  status: string
  total: number
  succeeded: number
  failed: number
  created_at: string
  finished_at?: string | null
  results?: { device_id: string; device_name: string | null; status: string; error_code: string | null; message: string | null; finished_at: string | null }[]
}

export interface AuditEvent {
  id: number
  ts: string
  username: string | null
  device_id: string | null
  device_name: string | null
  action: string
  result: string
  error_code: string | null
  correlation_id: string
  details: string | null
}

export interface MediaImage {
  id: string
  filename: string
  size: number
  sha256: string
  created_at: string
  mounted_on: string | null
}

export interface Inventory {
  manufacturer: string | null
  model: string | null
  serial: string | null
  board: string | null
  cpu: string | null
  cpu_max_mhz: number | null
  memory: { slot: string | null; capacity_mb: number | null; speed_mhz: number | null; manufacturer: string | null; part_number: string | null }[]
  memory_total_mb: number | null
  bios_vendor: string | null
  bios_version: string | null
  bios_date: string | null
  me_version: string | null
  amt_version: string | null
  network: { name: string | null; mac: string | null; ip: string | null; dhcp: boolean | null; link_up: boolean | null }[]
  disks: { model: string | null; serial: string | null; capacity_gb: number | null }[]
  unavailable: string[]
}

export interface AmtEvent {
  time: number
  severity: string
  entity: string
  description: string
  data: string
}
