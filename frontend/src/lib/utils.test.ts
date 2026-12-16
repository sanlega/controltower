import { describe, expect, it } from 'vitest'
import { KEYSYM } from '@/features/kvm/keys'
import { deviceTone, formatBytes, gridColumns } from './utils'

describe('utils', () => {
  it('formats bytes', () => {
    expect(formatBytes(0)).toBe('0 B')
    expect(formatBytes(1536)).toBe('1.5 KB')
    expect(formatBytes(5 * 1024 ** 3)).toBe('5.0 GB')
    expect(formatBytes(null)).toBe('No disponible')
  })

  it('maps device state to a tone', () => {
    expect(deviceTone('online', 'on')).toBe('ok')
    expect(deviceTone('online', 'off')).toBe('off')
    expect(deviceTone('auth_failed', 'unknown')).toBe('bad')
    expect(deviceTone('timeout', 'unknown')).toBe('warn')
  })
})

describe('multi-kvm grid', () => {
  it('picks columns for each layout', () => {
    expect(gridColumns(1, 5)).toBe(1)
    expect(gridColumns(4, 4)).toBe(2)
    expect(gridColumns(4, 1)).toBe(1)
    expect(gridColumns(6, 6)).toBe(3)
    expect(gridColumns(9, 9)).toBe(3)
    expect(gridColumns(0, 12)).toBe(4) // adaptive
  })
})

describe('kvm keys', () => {
  it('uses X11 keysyms for BIOS keys', () => {
    expect(KEYSYM.F1[0]).toBe(0xffbe)
    expect(KEYSYM.F12[0]).toBe(0xffc9)
    expect(KEYSYM.Del[0]).toBe(0xffff)
    expect(KEYSYM.Esc[0]).toBe(0xff1b)
  })
})
