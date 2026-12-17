import { Monitor } from 'lucide-react'
import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { Button, ErrorBox, Field, Input } from '@/components/ui'
import { api, ApiError } from '@/lib/api'
import { LangSwitch } from '@/components/Layout'
import { type Role, useAuth } from '@/stores/auth'
import { t } from '@/lib/i18n'

export function LoginPage() {
  const set = useAuth((s) => s.set)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [code, setCode] = useState('')
  const [needCode, setNeedCode] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const methods = useQuery({ queryKey: ['auth-methods'], queryFn: () => api.get<{ tailscale: boolean }>('/auth/methods') })
  const tailscale = async () => {
    setBusy(true)
    setError(null)
    try {
      const r = await api.post<{ username: string; csrf_token: string; role: Role }>('/auth/tailscale', {})
      set(r.username, r.csrf_token, r.role)
    } catch (err) {
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      const r = await api.post<{ username: string; csrf_token: string; role: Role }>('/auth/login', {
        username,
        password,
        code: needCode ? code : undefined,
      })
      set(r.username, r.csrf_token, r.role)
    } catch (err) {
      // Password accepted, second factor needed: ask for the code instead of an error.
      if (err instanceof ApiError && err.code === 'totp_required') setNeedCode(true)
      else setError(err)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="flex h-full items-center justify-center p-4">
      <form onSubmit={submit} className="w-full max-w-sm space-y-4 rounded-lg border border-line bg-panel p-6">
        <div className="flex items-center gap-2">
          <Monitor className="h-6 w-6 text-accent" />
          <h1 className="text-lg font-semibold">AMT Control</h1>
          <LangSwitch />
        </div>
        <Field label={t('Usuario')}>
          <Input autoFocus autoComplete="username" value={username} onChange={(e) => setUsername(e.target.value)} />
        </Field>
        <Field label={t('Contraseña')}>
          <Input
            type="password"
            autoComplete="current-password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </Field>
        {needCode && (
          <Field label={t('Código de verificación')} hint={t('Los 6 dígitos de tu app de autenticación.')}>
            <Input
              autoFocus
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={6}
              value={code}
              onChange={(e) => setCode(e.target.value.replace(/\D/g, ''))}
            />
          </Field>
        )}
        <ErrorBox error={error} />
        <Button type="submit" variant="primary" className="w-full" loading={busy} disabled={!username || !password || (needCode && code.length !== 6)}>
          {t('Iniciar sesión')}
        </Button>
        {methods.data?.tailscale && (
          <Button type="button" variant="outline" className="w-full" loading={busy} onClick={tailscale}>
            {t('Entrar con Tailscale')}
          </Button>
        )}
      </form>
    </div>
  )
}
