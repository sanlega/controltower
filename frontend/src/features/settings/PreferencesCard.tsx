import { SlidersHorizontal } from 'lucide-react'
import { Button, Card, CardHeader, Field, Select } from '@/components/ui'
import { nav } from '@/components/Layout'
import { LANGS, t, useLang } from '@/lib/i18n'
import { useIsAdmin } from '@/stores/auth'
import { DEFAULT_PREFS, type Theme, useUi } from '@/stores/ui'

/** Personal preferences, stored in this browser only. */
export function PreferencesCard() {
  const { prefs, setPrefs } = useUi()
  const { lang, setLang } = useLang()
  const isAdmin = useIsAdmin()
  const pages = nav.filter((n) => !n.admin || isAdmin)
  const yesNo = (v: boolean, set: (v: boolean) => void) => (
    <Select className="w-full" value={v ? '1' : '0'} onChange={(e) => set(e.target.value === '1')}>
      <option value="1">{t('Sí')}</option>
      <option value="0">{t('No')}</option>
    </Select>
  )

  return (
    <Card>
      <CardHeader title={t('Preferencias')} icon={<SlidersHorizontal className="h-4 w-4 text-accent" />} />
      <div className="space-y-3 p-4">
        <p className="text-xs text-muted">{t('Se guardan en este navegador.')}</p>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label={t('Tema')}>
            <Select className="w-full" value={prefs.theme} onChange={(e) => setPrefs({ theme: e.target.value as Theme })}>
              <option value="dark">{t('Oscuro')}</option>
              <option value="light">{t('Claro')}</option>
              <option value="system">{t('Como el sistema')}</option>
            </Select>
          </Field>
          <Field label={t('Idioma')}>
            <Select className="w-full" value={lang} onChange={(e) => setLang(e.target.value as typeof lang)}>
              {LANGS.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.label}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('Página al abrir la app')}>
            <Select className="w-full" value={prefs.startPage} onChange={(e) => setPrefs({ startPage: e.target.value })}>
              {pages.map((n) => (
                <option key={n.to} value={n.to}>
                  {t(n.label)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('Letra de la consola SOL')}>
            <Select className="w-full" value={String(prefs.solFontSize)} onChange={(e) => setPrefs({ solFontSize: Number(e.target.value) })}>
              <option value="0">{t('Ajustar a la ventana')}</option>
              {[12, 14, 16, 18, 20, 24].map((n) => (
                <option key={n} value={n}>
                  {n} px
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('KVM: ajustar a la ventana al abrir')}>{yesNo(prefs.kvmScale, (kvmScale) => setPrefs({ kvmScale }))}</Field>
          <Field label={t('KVM: abrir en modo «solo ver»')}>{yesNo(prefs.kvmViewOnly, (kvmViewOnly) => setPrefs({ kvmViewOnly }))}</Field>
        </div>
        <Button size="sm" variant="ghost" onClick={() => setPrefs(DEFAULT_PREFS)}>
          {t('Restablecer preferencias')}
        </Button>
      </div>
    </Card>
  )
}
