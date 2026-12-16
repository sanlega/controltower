import { createSHA256 } from 'hash-wasm'
import { api, ApiError } from '@/lib/api'
import { t } from '@/lib/i18n'
import { useAuth } from '@/stores/auth'

export type UploadPhase = 'hash' | 'upload' | 'verify'
type OnProgress = (phase: UploadPhase, fraction: number) => void
type Session = { upload_id: string; offset: number; size: number; chunk_size: number }

const MAX_RETRIES = 5
const resumeKey = (f: File) => `amt-upload:${f.name}:${f.size}:${f.lastModified}`
/** True when picking this file again would resume an unfinished upload. */
export const canResume = (f: File) => localStorage.getItem(resumeKey(f)) != null

/** Streaming SHA-256 of the file, read in slices (WebCrypto can't hash incrementally). */
async function sha256(file: File, onProgress: OnProgress): Promise<string> {
  const h = await createSHA256()
  const step = 16 * 1024 * 1024
  for (let off = 0; off < file.size; off += step) {
    h.update(new Uint8Array(await file.slice(off, off + step).arrayBuffer()))
    onProgress('hash', Math.min(1, (off + step) / file.size))
  }
  return h.digest('hex')
}

/** A proxy (e.g. Cloudflare Tunnel, 100 MB cap) answered 413 before the request reached us. */
export class ProxyTooLargeError extends Error {
  constructor() {
    super(t('Un proxy rechazó la petición por tamaño (HTTP 413) antes de llegar al servidor. Si usas un túnel (Cloudflare limita a 100 MB por petición), revisa su límite de cuerpo.'))
  }
}

function putChunk(id: string, offset: number, blob: Blob, onBytes: (n: number) => void): Promise<number> {
  return new Promise((resolve, reject) => {
    const x = new XMLHttpRequest()
    x.open('PUT', `/api/v1/images/uploads/${id}?offset=${offset}`)
    x.setRequestHeader('x-csrf-token', useAuth.getState().csrf ?? '')
    x.setRequestHeader('content-type', 'application/octet-stream')
    x.upload.onprogress = (e) => onBytes(e.loaded)
    x.onload = () => {
      let body: { offset?: number; error?: { code?: string; message?: string } } | null = null
      try {
        body = JSON.parse(x.responseText)
      } catch {
        /* proxies answer with HTML */
      }
      if (x.status < 300 && body?.offset != null) return resolve(body.offset)
      if (x.status === 413 && body?.error?.code !== 'storage_full') return reject(new ProxyTooLargeError())
      reject(new ApiError(x.status, body?.error?.code ?? 'http_error', body?.error?.message ?? `HTTP ${x.status}`))
    }
    x.onerror = () => reject(new ApiError(0, 'network', t('Error de red durante la subida')))
    x.send(blob)
  })
}

/** Errors worth retrying: network drops, gateway hiccups, offset races (we re-sync). */
const retryable = (e: unknown) => e instanceof ApiError && (e.status === 0 || e.status === 409 || e.status >= 500)

async function openSession(file: File, onProgress: OnProgress): Promise<Session> {
  const saved = localStorage.getItem(resumeKey(file))
  if (saved) {
    try {
      return await api.get<Session>(`/images/uploads/${saved}`)
    } catch {
      localStorage.removeItem(resumeKey(file))
    }
  }
  const sha = await sha256(file, onProgress)
  const s = await api.post<Session>('/images/uploads', { filename: file.name, size: file.size, sha256: sha })
  localStorage.setItem(resumeKey(file), s.upload_id)
  return s
}

/**
 * Chunked, resumable upload: start (declares size + SHA-256), PUT chunks at an offset,
 * complete (server re-hashes). Picking the same file again resumes where it stopped.
 */
export async function uploadImage(file: File, onProgress: OnProgress): Promise<void> {
  let s = await openSession(file, onProgress)
  let offset = s.offset
  let failures = 0
  while (offset < file.size) {
    const end = Math.min(file.size, offset + s.chunk_size)
    try {
      offset = await putChunk(s.upload_id, offset, file.slice(offset, end), (n) => onProgress('upload', (offset + n) / file.size))
      failures = 0
      onProgress('upload', offset / file.size)
    } catch (e) {
      if (!retryable(e) || ++failures > MAX_RETRIES) throw e
      await new Promise((r) => setTimeout(r, 1000 * 2 ** failures))
      s = await api.get<Session>(`/images/uploads/${s.upload_id}`)
      offset = s.offset
    }
  }
  onProgress('verify', 1)
  try {
    await api.post(`/images/uploads/${s.upload_id}/complete`)
  } catch (e) {
    // On a hash mismatch the server discards the upload; anything else stays resumable.
    if (e instanceof ApiError && e.code === 'hash_mismatch') localStorage.removeItem(resumeKey(file))
    throw e
  }
  localStorage.removeItem(resumeKey(file))
}
