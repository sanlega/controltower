# Arquitectura

Un solo contenedor: el backend Rust (Axum/Tokio) sirve la API REST, los WebSockets y la SPA React ya compilada (`STATIC_DIR`). SQLite en `/data` guarda todo el estado persistente.

```
Navegador (tailnet, HTTPS vía Tailscale Serve)
   │  REST /api/v1 · WS /api/v1/ws/{kvm,sol,events}
   ▼
amt-control (Axum)
   ├─ auth/        sesión por cookie HttpOnly + CSRF, Argon2id, rate limit de login
   ├─ devices/     CRUD, credenciales cifradas (AES-256-GCM, AAD = id del equipo)
   ├─ monitoring/  sondeo periódico con concurrencia limitada → device_status + eventos WS
   ├─ amt/         cliente WS-Man (Digest propio), energía, arranque, capacidades, inventario, log de eventos
   ├─ redirection/ protocolo de redirección AMT (16994/16995): KVM, SOL, IDE-R
   ├─ sessions/    sesiones remotas con token efímero de un solo uso (30 s)
   ├─ bulk/        operaciones masivas en paralelo con resultado por equipo
   ├─ media/       biblioteca de imágenes ISO/IMG y montajes IDE-R
   ├─ security/    Crypto + NetPolicy (CIDR y puertos permitidos, se comprueba al conectar)
   └─ audit/       auditoría de cada acción (sin secretos)
   │
   ▼  WS-Man 16992 (HTTP Digest) · redirección 16994
Equipos Intel AMT (LAN 192.168.1.0/24)
```

## Decisiones clave

- **El backend termina RFB en ambos lados.** AMT solo sirve 8/16 bpp y corta la conexión si el cliente pide 32 bpp. noVNC siempre pide 32 bpp. El puente (`redirection/kvm.rs`) habla RFB 3.8 con el navegador (seguridad None, 32 bpp, ZRLE si el cliente lo admite) y con AMT en su formato nativo (Raw + DesktopSize), convirtiendo píxeles.
- **Una petición de framebuffer en vuelo hacia AMT.** Si hay varias pendientes, AMT se bloquea; el puente fusiona las peticiones del navegador.
- **Teclado.** noVNC envía scancodes (extensión QEMU) que el puente traduce a keysyms que AMT entiende según la distribución elegida (`physical`, `es`, `us`). Al cerrar se sueltan las teclas pulsadas.
- **Un dispositivo, una operación.** Cada equipo tiene un mutex de operación: dos acciones de energía/arranque simultáneas sobre el mismo equipo devuelven 409.
- **HTTP 200 de AMT no es éxito.** `WsmanClient::invoke` comprueba faults SOAP y `ReturnValue`.
- **Sin mocks en producción.** Los tests usan fixtures o el binario real sin hardware; la validación con hardware se documenta aparte.

## Datos

Migraciones en `backend/migrations/` (nunca se edita una aplicada). Antes de aplicar migraciones pendientes se hace `VACUUM INTO` de respaldo. Las sesiones remotas y montajes abiertos se marcan como cerrados al reiniciar.

## Frontend

`frontend/src`: `lib/api.ts` (fetch + CSRF), `hooks/queries.ts` (TanStack Query + WS de eventos que invalida cachés), `features/kvm` (noVNC), `pages/*` (una por sección del menú), `stores/` (Zustand: sesión y preferencias de UI persistidas).

## Subida de imágenes por trozos

Para pasar por túneles que limitan el cuerpo de cada petición (Cloudflare: 100 MB), las ISO/IMG se suben en trozos de 50 MB:

1. `POST /api/v1/images/uploads` `{filename, size, sha256}` → `{upload_id, offset, chunk_size}`. Valida el nombre, el tamaño (múltiplo de 2048/512) y la cuota.
2. `PUT /api/v1/images/uploads/{id}?offset=N` con el trozo en bruto. El offset debe coincidir con lo ya guardado (si no: 409). Cada trozo se guarda entero o no se guarda.
3. `GET /api/v1/images/uploads/{id}` → offset actual, para reanudar.
4. `POST /api/v1/images/uploads/{id}/complete` → el servidor recalcula el SHA-256; si no coincide, descarta la subida (422 `hash_mismatch`).
5. `DELETE /api/v1/images/uploads/{id}` → cancelar.

El estado vive en disco (`.upload-{id}` + `.upload-{id}.json` en `MEDIA_STORAGE_PATH`), así que sobrevive a reinicios. El navegador calcula el SHA-256 por partes (`hash-wasm`), reintenta los trozos con espera exponencial y guarda el `upload_id` en `localStorage` para reanudar si se vuelve a elegir el mismo archivo.

## Descarga de imágenes por URL

`POST /api/v1/images/downloads` `{url, filename?, sha256?}` hace que el servidor descargue la imagen en segundo plano (`GET /api/v1/images/downloads` para el progreso, `DELETE …/{id}` para cancelar o quitarla de la lista). Antes de responder abre la conexión, así los errores de URL, DNS o HTTP se ven al momento.

Protección SSRF: se resuelve el host y se conecta solo a la IP comprobada. Se rechazan las direcciones locales (loopback), las link-local (incluido el servicio de metadatos 169.254.169.254) y las no especificadas. Las redirecciones se siguen a mano, comprobando cada salto (máximo 5). Se permiten IP de LAN (por ejemplo, un NAS). En la auditoría y en la interfaz solo aparece `esquema://host[:puerto]/ruta`, sin credenciales ni query. El estado de las descargas vive en memoria: si se reinicia el contenedor, una descarga en curso se pierde y hay que lanzarla de nuevo.
