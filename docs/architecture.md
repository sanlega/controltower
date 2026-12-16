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
