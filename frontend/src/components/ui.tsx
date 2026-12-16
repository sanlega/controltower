import { Loader2, X } from 'lucide-react'
import { useEffect, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes } from 'react'
import { create } from 'zustand'
import { cn } from '@/lib/utils'
import { t } from '@/lib/i18n'

// Small shadcn-style primitives, hand-written to keep the bundle lean.

type Variant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'outline'
const variants: Record<Variant, string> = {
  primary: 'bg-accent text-black hover:bg-cyan-300 font-medium',
  secondary: 'bg-panel-2 text-fg hover:bg-line border border-line',
  outline: 'border border-line text-fg hover:bg-panel-2',
  ghost: 'text-muted hover:text-fg hover:bg-panel-2',
  danger: 'bg-red-500/15 text-red-300 border border-red-500/40 hover:bg-red-500/25',
}

export function Button({
  variant = 'secondary',
  size = 'md',
  loading,
  className,
  children,
  disabled,
  ...p
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; size?: 'sm' | 'md' | 'icon'; loading?: boolean }) {
  return (
    <button
      {...p}
      disabled={disabled || loading}
      className={cn(
        'inline-flex items-center justify-center gap-1.5 rounded-md transition-colors disabled:opacity-50 disabled:pointer-events-none whitespace-nowrap cursor-pointer',
        size === 'sm' && 'h-7 px-2.5 text-xs',
        size === 'md' && 'h-9 px-3.5 text-sm',
        size === 'icon' && 'h-8 w-8',
        variants[variant],
        className,
      )}
    >
      {loading && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
      {children}
    </button>
  )
}

export function Card({ className, children, ...p }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div {...p} className={cn('rounded-lg border border-line bg-panel', className)}>
      {children}
    </div>
  )
}

export function CardHeader({ title, actions, icon }: { title: ReactNode; actions?: ReactNode; icon?: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-2 border-b border-line px-4 py-2.5">
      <h3 className="flex items-center gap-2 text-sm font-semibold">
        {icon}
        {title}
      </h3>
      <div className="flex items-center gap-1.5">{actions}</div>
    </div>
  )
}

const tones = {
  ok: 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30',
  off: 'bg-slate-500/15 text-slate-300 border-slate-500/30',
  warn: 'bg-amber-500/15 text-amber-300 border-amber-500/30',
  bad: 'bg-red-500/15 text-red-300 border-red-500/30',
  idle: 'bg-sky-500/15 text-sky-300 border-sky-500/30',
  accent: 'bg-cyan-500/15 text-cyan-300 border-cyan-500/30',
}
export type Tone = keyof typeof tones

export function Badge({ tone = 'off', children, className }: { tone?: Tone; children: ReactNode; className?: string }) {
  return (
    <span className={cn('inline-flex items-center gap-1 rounded border px-1.5 py-0.5 text-[11px] font-medium', tones[tone], className)}>
      {children}
    </span>
  )
}

export function Dot({ tone }: { tone: Tone }) {
  const c = { ok: 'bg-emerald-400', off: 'bg-slate-500', warn: 'bg-amber-400', bad: 'bg-red-400', idle: 'bg-sky-400', accent: 'bg-cyan-400' }[tone]
  return <span className={cn('inline-block h-2 w-2 shrink-0 rounded-full', c)} />
}

export function Input({ className, ...p }: InputHTMLAttributes<HTMLInputElement>) {
  return (
    <input
      {...p}
      className={cn(
        'h-9 w-full rounded-md border border-line bg-bg px-3 text-sm placeholder:text-muted/60 focus:border-accent focus:outline-none',
        className,
      )}
    />
  )
}

export function Select({ className, children, ...p }: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <select
      {...p}
      className={cn('h-9 rounded-md border border-line bg-bg px-2 text-sm focus:border-accent focus:outline-none', className)}
    >
      {children}
    </select>
  )
}

export function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="block space-y-1">
      <span className="text-xs font-medium text-muted">{label}</span>
      {children}
      {hint && <span className="block text-[11px] text-muted/80">{hint}</span>}
    </label>
  )
}

export function Spinner({ className }: { className?: string }) {
  return <Loader2 className={cn('h-4 w-4 animate-spin text-muted', className)} />
}

export function Empty({ children }: { children: ReactNode }) {
  return <div className="px-4 py-10 text-center text-sm text-muted">{children}</div>
}

export function ErrorBox({ error }: { error: unknown }) {
  if (!error) return null
  const msg = error instanceof Error ? error.message : String(error)
  return <div className="rounded-md border border-red-500/40 bg-red-500/10 px-3 py-2 text-sm text-red-300">{msg}</div>
}

export function Dialog({
  open,
  onClose,
  title,
  children,
  footer,
  wide,
}: {
  open: boolean
  onClose: () => void
  title: ReactNode
  children: ReactNode
  footer?: ReactNode
  wide?: boolean
}) {
  useEffect(() => {
    if (!open) return
    const h = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', h)
    return () => window.removeEventListener('keydown', h)
  }, [open, onClose])
  if (!open) return null
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4" onMouseDown={onClose}>
      <div
        role="dialog"
        aria-modal="true"
        className={cn('animate-fade-in w-full rounded-lg border border-line bg-panel shadow-2xl', wide ? 'max-w-2xl' : 'max-w-md')}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-line px-4 py-3">
          <h2 className="font-semibold">{title}</h2>
          <Button variant="ghost" size="icon" onClick={onClose} aria-label={t('Cerrar')}>
            <X className="h-4 w-4" />
          </Button>
        </div>
        <div className="max-h-[70vh] overflow-auto p-4">{children}</div>
        {footer && <div className="flex justify-end gap-2 border-t border-line px-4 py-3">{footer}</div>}
      </div>
    </div>
  )
}

// ---------- Global confirm dialog ----------

interface ConfirmReq {
  title: string
  message: ReactNode
  confirmLabel?: string
  danger?: boolean
  resolve: (ok: boolean) => void
}
const useConfirmStore = create<{ req: ConfirmReq | null; set: (r: ConfirmReq | null) => void }>((set) => ({
  req: null,
  set: (req) => set({ req }),
}))

export function confirmAction(o: Omit<ConfirmReq, 'resolve'>): Promise<boolean> {
  return new Promise((resolve) => useConfirmStore.getState().set({ ...o, resolve }))
}

export function ConfirmHost() {
  const { req, set } = useConfirmStore()
  const done = (ok: boolean) => {
    req?.resolve(ok)
    set(null)
  }
  return (
    <Dialog
      open={!!req}
      onClose={() => done(false)}
      title={req?.title}
      footer={
        <>
          <Button variant="ghost" onClick={() => done(false)}>
            {t('Cancelar')}
          </Button>
          <Button variant={req?.danger ? 'danger' : 'primary'} onClick={() => done(true)} autoFocus>
            {req?.confirmLabel ?? t('Confirmar')}
          </Button>
        </>
      }
    >
      <div className="text-sm text-fg/90">{req?.message}</div>
    </Dialog>
  )
}

// ---------- Toasts ----------

interface Toast {
  id: number
  text: string
  tone: 'ok' | 'bad' | 'idle'
}
const useToasts = create<{ list: Toast[]; push: (t: Omit<Toast, 'id'>) => void; drop: (id: number) => void }>((set) => ({
  list: [],
  push: (t) => {
    const id = Date.now() + Math.random()
    set((s) => ({ list: [...s.list.slice(-4), { ...t, id }] }))
    setTimeout(() => set((s) => ({ list: s.list.filter((x) => x.id !== id) })), t.tone === 'bad' ? 8000 : 4000)
  },
  drop: (id) => set((s) => ({ list: s.list.filter((x) => x.id !== id) })),
}))

export const toast = {
  ok: (text: string) => useToasts.getState().push({ text, tone: 'ok' }),
  error: (text: string) => useToasts.getState().push({ text, tone: 'bad' }),
  info: (text: string) => useToasts.getState().push({ text, tone: 'idle' }),
}

export function ToastHost() {
  const { list, drop } = useToasts()
  return (
    <div className="fixed right-4 bottom-4 z-[60] flex w-80 flex-col gap-2">
      {list.map((t) => (
        <div
          key={t.id}
          onClick={() => drop(t.id)}
          className={cn(
            'animate-fade-in cursor-pointer rounded-md border px-3 py-2 text-sm shadow-lg',
            t.tone === 'ok' && 'border-emerald-500/40 bg-emerald-950 text-emerald-200',
            t.tone === 'bad' && 'border-red-500/40 bg-red-950 text-red-200',
            t.tone === 'idle' && 'border-cyan-500/40 bg-slate-900 text-cyan-100',
          )}
        >
          {t.text}
        </div>
      ))}
    </div>
  )
}
