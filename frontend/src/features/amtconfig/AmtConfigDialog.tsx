import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Button, Dialog, ErrorBox, Field, Input, Select, toast } from '@/components/ui'
import { api } from '@/lib/api'
import { t } from '@/lib/i18n'
import type { Device } from '@/lib/types'

const optInName = (v: number | null) => (v === 0 ? 'none' : v === 1 ? 'kvm' : 'all')

/** Edit AMT's own settings: redirection features, KVM, user consent, KVM session timeout. */
export function AmtConfigDialog({ d, onClose }: { d: Device; onClose: () => void }) {
  const c = d.capabilities!
  const qc = useQueryClient()
  const [f, setF] = useState({
    sol: c.sol_enabled,
    ider: c.ider_enabled,
    kvm: c.kvm_enabled,
    opt_in: optInName(c.opt_in_required),
    kvm_session_timeout_min: c.kvm_session_timeout_min ?? 3,
  })
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const ccm = c.provisioning_mode_name === 'CCM'

  const save = async () => {
    setBusy(true)
    setError(null)
    // Send only what changed, so AMT is not touched for settings left alone.
    const body: Record<string, unknown> = {}
    if (f.sol !== c.sol_enabled) body.sol = f.sol
    if (f.ider !== c.ider_enabled) body.ider = f.ider
    if (f.kvm !== c.kvm_enabled) body.kvm = f.kvm
    if (f.opt_in !== optInName(c.opt_in_required)) body.opt_in = f.opt_in
    if (Number(f.kvm_session_timeout_min) !== c.kvm_session_timeout_min) body.kvm_session_timeout_min = Number(f.kvm_session_timeout_min)
    try {
      if (Object.keys(body).length) await api.patch(`/devices/${d.id}/amt-config`, body)
      toast.ok(t('Configuración de AMT aplicada'))
      qc.invalidateQueries({ queryKey: ['devices'] })
      onClose()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }

  const check = (k: 'sol' | 'ider' | 'kvm', label: string, hint: string) => (
    <label className="flex items-start gap-2 text-sm">
      <input type="checkbox" className="mt-1" checked={f[k]} onChange={(e) => setF((s) => ({ ...s, [k]: e.target.checked }))} />
      <span>
        {label}
        <span className="block text-xs text-muted">{hint}</span>
      </span>
    </label>
  )

  return (
    <Dialog
      open
      onClose={onClose}
      title={t('Configurar AMT en {name}', { name: d.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t('Cancelar')}
          </Button>
          <Button variant="primary" loading={busy} onClick={save}>
            {t('Aplicar')}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        {check('kvm', 'KVM', t('Escritorio remoto (pantalla, teclado y ratón).'))}
        {check('sol', 'SOL', t('Consola serie: BIOS y consolas de texto.'))}
        {check('ider', 'IDE-R / USB-R', t('Montar imágenes ISO/IMG como unidad virtual.'))}
        <Field
          label={t('Consentimiento de usuario')}
          hint={ccm ? t('En modo CCM AMT lo exige siempre; solo se puede cambiar en ACM.') : t('Si se exige, alguien junto al equipo debe leer un código en pantalla para cada sesión.')}
        >
          <Select value={f.opt_in} disabled={ccm} onChange={(e) => setF((s) => ({ ...s, opt_in: e.target.value }))}>
            <option value="none">{t('No requerido')}</option>
            <option value="kvm">{t('Solo para KVM')}</option>
            <option value="all">{t('Para toda la redirección')}</option>
          </Select>
        </Field>
        <Field label={t('Tiempo de sesión KVM (minutos)')} hint={t('AMT corta la sesión KVM tras este tiempo sin actividad.')}>
          <Input type="number" min={1} max={65535} value={f.kvm_session_timeout_min} onChange={(e) => setF((s) => ({ ...s, kvm_session_timeout_min: Number(e.target.value) }))} />
        </Field>
        <ErrorBox error={error} />
      </div>
    </Dialog>
  )
}
