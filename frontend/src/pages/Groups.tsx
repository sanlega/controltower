import { useQueryClient } from '@tanstack/react-query'
import { LayoutGrid, Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { PageHeader } from '@/components/Layout'
import { Button, Card, confirmAction, Dialog, Empty, ErrorBox, Field, Input, toast } from '@/components/ui'
import { useDevices, useGroups } from '@/hooks/queries'
import { api, errorMessage } from '@/lib/api'
import type { Group } from '@/lib/types'
import { useUi } from '@/stores/ui'
import { t } from '@/lib/i18n'

function GroupForm({ group, onClose }: { group?: Group; onClose: () => void }) {
  const qc = useQueryClient()
  const devices = useDevices()
  const [name, setName] = useState(group?.name ?? '')
  const [description, setDescription] = useState(group?.description ?? '')
  const [color, setColor] = useState(group?.color ?? '#22d3ee')
  const [members, setMembers] = useState<string[]>(group?.device_ids ?? [])
  const [error, setError] = useState<unknown>(null)

  const save = async () => {
    try {
      const body = { name, description, color }
      const gid = group ? group.id : (await api.post<{ id: string }>('/groups', body)).id
      if (group) await api.patch(`/groups/${gid}`, body)
      // Membership lives on the device side: update devices whose membership changed.
      for (const d of devices.data ?? []) {
        const has = d.groups.some((g) => g.id === gid)
        const want = members.includes(d.id)
        if (has !== want) {
          const ids = d.groups.map((g) => g.id).filter((x) => x !== gid)
          await api.patch(`/devices/${d.id}`, { group_ids: want ? [...ids, gid] : ids })
        }
      }
      qc.invalidateQueries()
      toast.ok(t('Grupo guardado'))
      onClose()
    } catch (e) {
      setError(e)
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title={group ? t('Editar grupo {name}', { name: group.name }) : t('Nuevo grupo')}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t('Cancelar')}
          </Button>
          <Button variant="primary" onClick={save} disabled={!name.trim()}>
            {t('Guardar')}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <div className="flex gap-3">
          <Field label={t('Nombre')}>
            <Input value={name} onChange={(e) => setName(e.target.value)} autoFocus />
          </Field>
          <Field label="Color">
            <input type="color" value={color} onChange={(e) => setColor(e.target.value)} className="h-9 w-12 rounded border border-line bg-bg" />
          </Field>
        </div>
        <Field label={t('Descripción')}>
          <Input value={description} onChange={(e) => setDescription(e.target.value)} />
        </Field>
        <div>
          <div className="mb-1 text-xs font-medium text-muted">{t('Equipos')}</div>
          <div className="max-h-60 space-y-1 overflow-auto rounded border border-line p-2">
            {devices.data?.map((d) => (
              <label key={d.id} className="flex items-center gap-2 text-sm">
                <input
                  type="checkbox"
                  checked={members.includes(d.id)}
                  onChange={(e) => setMembers((m) => (e.target.checked ? [...m, d.id] : m.filter((x) => x !== d.id)))}
                />
                {d.name} <span className="text-xs text-muted">{d.host}</span>
              </label>
            ))}
          </div>
        </div>
        <ErrorBox error={error} />
      </div>
    </Dialog>
  )
}

export function GroupsPage() {
  const groups = useGroups()
  const qc = useQueryClient()
  const nav = useNavigate()
  const setGrid = useUi((s) => s.setGridDevices)
  const [editing, setEditing] = useState<Group | 'new' | null>(null)

  const remove = async (g: Group) => {
    if (!(await confirmAction({ title: t('Eliminar grupo {name}', { name: g.name }), message: t('Los equipos no se borran, solo se quitan del grupo.'), danger: true, confirmLabel: t('Eliminar') }))) return
    try {
      await api.del(`/groups/${g.id}`)
      qc.invalidateQueries()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  return (
    <div>
      <PageHeader
        title={t('Grupos')}
        actions={
          <Button variant="primary" onClick={() => setEditing('new')}>
            <Plus className="h-4 w-4" /> {t('Nuevo grupo')}
          </Button>
        }
      />
      <div className="grid gap-3 p-4 md:p-6 md:grid-cols-2 xl:grid-cols-3">
        {groups.data?.length === 0 && (
          <Card className="md:col-span-2 xl:col-span-3">
            <Empty>{t('No hay grupos. Crea uno para agrupar equipos (aula, planta…).')}</Empty>
          </Card>
        )}
        {groups.data?.map((g) => (
          <Card key={g.id} className="p-4">
            <div className="flex items-center gap-2">
              <span className="h-3 w-3 rounded-full" style={{ background: g.color }} />
              <span className="flex-1 font-medium">{g.name}</span>
              <Button size="icon" variant="ghost" onClick={() => setEditing(g)} title={t('Editar')}>
                <Pencil className="h-4 w-4" />
              </Button>
              <Button size="icon" variant="ghost" onClick={() => remove(g)} title={t('Eliminar')}>
                <Trash2 className="h-4 w-4" />
              </Button>
            </div>
            {g.description && <p className="mt-1 text-sm text-muted">{g.description}</p>}
            <div className="mt-3 flex items-center justify-between text-sm">
              <span className="text-muted">{t('{n} equipo(s)', { n: g.device_count })}</span>
              <Button
                size="sm"
                disabled={!g.device_count}
                onClick={() => {
                  setGrid(g.device_ids)
                  nav('/multi-kvm')
                }}
              >
                <LayoutGrid className="h-3.5 w-3.5" /> Multi-KVM
              </Button>
            </div>
          </Card>
        ))}
      </div>
      {editing && <GroupForm group={editing === 'new' ? undefined : editing} onClose={() => setEditing(null)} />}
    </div>
  )
}
