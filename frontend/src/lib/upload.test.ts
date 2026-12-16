import { sha256 } from 'hash-wasm'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { ProxyTooLargeError, uploadImage } from './upload'

// Minimal in-memory model of the chunked upload API (start / PUT offset / status / complete).
let stored: number[] = []
let declared = { size: 0, sha256: '' }
let completed = false
let failNextPut: null | 'network' | 'proxy413' = null
let puts = 0

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })

beforeEach(() => {
  stored = []
  completed = false
  failNextPut = null
  puts = 0
  const mem = new Map<string, string>()
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => mem.get(k) ?? null,
    setItem: (k: string, v: string) => mem.set(k, v),
    removeItem: (k: string) => mem.delete(k),
  })
  vi.stubGlobal('setTimeout', (f: () => void) => f()) // skip retry backoff
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    const session = () => ({ upload_id: 'u1', offset: stored.length, size: declared.size, chunk_size: 4 })
    if (url.endsWith('/images/uploads') && init.method === 'POST') {
      declared = JSON.parse(init.body as string)
      return json(201, session())
    }
    if (url.endsWith('/images/uploads/u1')) return json(200, session())
    if (url.endsWith('/complete')) {
      const sha = await sha256(Uint8Array.from(stored))
      if (sha !== declared.sha256) return json(422, { error: { code: 'hash_mismatch', message: 'bad' } })
      completed = true
      return json(201, {})
    }
    return json(404, {})
  })
  vi.stubGlobal(
    'XMLHttpRequest',
    class {
      status = 0
      responseText = ''
      upload = { onprogress: (_: { loaded: number }) => {} }
      onload = () => {}
      onerror = () => {}
      private url = ''
      open(_m: string, url: string) {
        this.url = url
      }
      setRequestHeader() {}
      async send(blob: Blob) {
        puts++
        const fail = failNextPut
        failNextPut = null
        if (fail === 'network') return this.onerror()
        if (fail === 'proxy413') {
          this.status = 413
          this.responseText = '<html>413 Request Entity Too Large</html>'
          return this.onload()
        }
        const offset = Number(new URL(this.url, 'http://x').searchParams.get('offset'))
        if (offset !== stored.length) {
          this.status = 409
          this.responseText = JSON.stringify({ error: { code: 'offset_mismatch', message: '' } })
          return this.onload()
        }
        stored.push(...new Uint8Array(await blob.arrayBuffer()))
        this.status = 200
        this.responseText = JSON.stringify({ offset: stored.length })
        this.onload()
      }
    },
  )
})

const file = () => new File([Uint8Array.from({ length: 10 }, (_, i) => i * 7)], 'a.iso', { lastModified: 1 })

describe('uploadImage', () => {
  it('uploads in chunks, survives a dropped chunk and passes the hash check', async () => {
    // Drop the second chunk on the wire once.
    const orig = XMLHttpRequest.prototype.send
    XMLHttpRequest.prototype.send = function (this: XMLHttpRequest, b: Blob) {
      if (puts === 1) failNextPut = 'network'
      return orig.call(this, b)
    }
    const phases: string[] = []
    await uploadImage(file(), (p) => phases.push(p))
    expect(completed).toBe(true)
    expect(stored).toEqual([...new Uint8Array(await file().arrayBuffer())])
    expect(puts).toBe(4) // 3 chunks of ≤4 bytes + 1 retry
    expect(phases).toContain('hash')
    expect(phases.at(-1)).toBe('verify')
  })

  it('reports a proxy 413 clearly and does not retry it', async () => {
    failNextPut = 'proxy413'
    await expect(uploadImage(file(), () => {})).rejects.toBeInstanceOf(ProxyTooLargeError)
    expect(puts).toBe(1)
  })

  it('resumes an interrupted upload when the same file is picked again', async () => {
    const orig = XMLHttpRequest.prototype.send
    XMLHttpRequest.prototype.send = function (this: XMLHttpRequest, b: Blob) {
      if (puts === 1) failNextPut = 'proxy413' // stop after the first chunk
      return orig.call(this, b)
    }
    await expect(uploadImage(file(), () => {})).rejects.toBeInstanceOf(ProxyTooLargeError)
    XMLHttpRequest.prototype.send = orig
    expect(stored.length).toBe(4)
    const phases: string[] = []
    await uploadImage(file(), (p) => phases.push(p))
    expect(completed).toBe(true)
    expect(phases).not.toContain('hash') // resumed: no new session, no re-hash
  })
})
