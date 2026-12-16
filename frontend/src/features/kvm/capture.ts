// Screenshots and recordings of the KVM canvas, saved as browser downloads.

const stamp = () => new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')
const safe = (s: string) => s.replace(/[^\w.-]+/g, '_')

function download(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob)
  const a = Object.assign(document.createElement('a'), { href: url, download: filename })
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

export function screenshot(canvas: HTMLCanvasElement, name: string) {
  canvas.toBlob((b) => b && download(b, `${safe(name)}-${stamp()}.png`), 'image/png')
}

/** Records the canvas to WebM until the returned stop() is called; then downloads it. */
export function startRecording(canvas: HTMLCanvasElement, name: string): () => void {
  const type = ['video/webm;codecs=vp9', 'video/webm;codecs=vp8', 'video/webm'].find((m) => MediaRecorder.isTypeSupported(m))
  const rec = new MediaRecorder(canvas.captureStream(15), type ? { mimeType: type } : undefined)
  const parts: Blob[] = []
  const file = `${safe(name)}-${stamp()}.webm`
  rec.ondataavailable = (e) => e.data.size && parts.push(e.data)
  rec.onstop = () => download(new Blob(parts, { type: 'video/webm' }), file)
  rec.start(1000)
  return () => rec.state !== 'inactive' && rec.stop()
}
