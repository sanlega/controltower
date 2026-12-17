import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ShieldCheck } from 'lucide-react'
import QRCode from 'qrcode'
import { useState } from 'react'
import { Badge, Button, Card, CardHeader, ErrorBox, Field, Input, toast } from '@/components/ui'
import { api } from '@/lib/api'
import { t } from '@/lib/i18n'

/** Own two-factor (TOTP) setup: QR -> confirm with a code; disable with password + code. */
export function TwoFactorCard() {
  const qc = useQueryClient()
  const me = useQuery({ queryKey: ['me'], queryFn: () => api.get<{ totp_enabled: boolean }>('/auth/me') })
  const [setup, setSetup] = useState<{ secret: string; qr: string } | null>(null)
  const [code, setCode] = useState('')
  const [password, setPassword] = useState('')
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const enabled = me.data?.totp_enabled

  const run = async (fn: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await fn()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }
  const start = () =>
    run(async () => {
      const r = await api.post<{ secret: string; otpauth_uri: string }>('/auth/2fa/setup')
      setSetup({ secret: r.secret, qr: await QRCode.toDataURL(r.otpauth_uri, { margin: 1, width: 200 }) })
      setCode('')
    })
  const enable = () =>
    run(async () => {
      await api.post('/auth/2fa/enable', { code })
      toast.ok(t('Verificación en dos pasos activada'))
      setSetup(null)
      setCode('')
      qc.invalidateQueries({ queryKey: ['me'] })
    })
  const disable = () =>
    run(async () => {
      await api.post('/auth/2fa/disable', { password, code })
      toast.ok(t('Verificación en dos pasos desactivada'))
      setPassword('')
      setCode('')
      qc.invalidateQueries({ queryKey: ['me'] })
    })
  const codeInput = (
    <Field label={t('Código de verificación')}>
      <Input inputMode="numeric" autoComplete="one-time-code" maxLength={6} value={code} onChange={(e) => setCode(e.target.value.replace(/\D/g, ''))} />
    </Field>
  )

  return (
    <Card>
      <CardHeader
        title={t('Verificación en dos pasos')}
        icon={<ShieldCheck className="h-4 w-4 text-accent" />}
        actions={enabled != null && <Badge tone={enabled ? 'ok' : 'off'}>{enabled ? t('Activada') : t('Desactivada')}</Badge>}
      />
      <div className="space-y-3 p-4">
        {enabled ? (
          <>
            <p className="text-sm text-muted">{t('Para desactivarla, confirma con tu contraseña y un código actual.')}</p>
            <Field label={t('Contraseña actual')}>
              <Input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
            </Field>
            {codeInput}
            <Button variant="danger" loading={busy} disabled={!password || code.length !== 6} onClick={disable}>
              {t('Desactivar')}
            </Button>
          </>
        ) : setup ? (
          <>
            <p className="text-sm text-muted">{t('Escanea el código con tu app (Google Authenticator, Aegis, 1Password…) y escribe el código que muestre.')}</p>
            <img src={setup.qr} alt="QR" className="rounded bg-white p-2" width={200} height={200} />
            <p className="text-xs text-muted">
              {t('O introduce esta clave a mano:')} <code className="break-all font-mono text-fg">{setup.secret}</code>
            </p>
            {codeInput}
            <Button variant="primary" loading={busy} disabled={code.length !== 6} onClick={enable}>
              {t('Activar')}
            </Button>
          </>
        ) : (
          <>
            <p className="text-sm text-muted">{t('Además de la contraseña, el inicio de sesión pedirá un código de 6 dígitos de una app del móvil.')}</p>
            <Button variant="primary" loading={busy} onClick={start}>
              {t('Configurar')}
            </Button>
          </>
        )}
        <ErrorBox error={error} />
      </div>
    </Card>
  )
}
