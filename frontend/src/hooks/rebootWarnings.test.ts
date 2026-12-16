import { describe, expect, it } from 'vitest'
import { rebootWarnings } from './queries'
import type { Device } from '@/lib/types'

describe('rebootWarnings', () => {
  it('flags an active mount and open SOL sessions only', () => {
    const media = { image_name: 'debian.iso', state: 'active' } as Device['media']
    const sol = [{ kind: 'sol', username: 'admin' }, { kind: 'kvm', username: 'x' }] as Device['sessions']
    expect(rebootWarnings({})).toEqual([])
    expect(rebootWarnings({ media: { ...media!, state: 'failed' }, sessions: [sol[1]] })).toEqual([])
    const w = rebootWarnings({ media, sessions: sol })
    expect(w).toHaveLength(2)
    expect(w[0]).toContain('debian.iso')
    expect(w[1]).toContain('admin')
  })
})
