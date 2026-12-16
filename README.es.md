<p align="center">
  <img src="docs/assets/brand/banner.png" alt="AMT Control" width="100%">
</p>

<p align="center">
  <a href="README.md">English</a> · <b>Español</b>
</p>

**AMT Control** es una aplicación web autoalojada para gestionar equipos Intel AMT desde el navegador: energía y arranque, KVM remoto (también en mosaico multi-equipo), consola serie (SOL), medios virtuales (IDE-R/USB-R), inventario de hardware, operaciones masivas y auditoría completa. Sin consola del fabricante ni plugins: un único contenedor ligero.

Pensada para homelabs, aulas y flotas pequeñas, accesible solo por una red privada como Tailscale, nunca desde Internet.

<p align="center">
  <img src="docs/assets/screenshots/dashboard.png" alt="Panel de equipos" width="100%">
</p>

## Funciones

| | |
|---|---|
| **Panel de flota** | Estado AMT y de energía en vivo, latencia, grupos, etiquetas, búsqueda y filtros; vista de tarjetas o tabla, actualizada por WebSocket. |
| **Energía** | Encender, apagar, reset, ciclo de energía, apagado y reinicio ordenados; confirmación en acciones destructivas y comprobación del estado final. |
| **Arranque** | Arranque puntual a BIOS/UEFI, PXE, disco local, CD/DVD o medio virtual. |
| **KVM remoto** | Consola noVNC en el navegador, con Ctrl+Alt+Supr y teclas especiales, escalado y pantalla completa. |
| **Multi-KVM** | Varias consolas en vivo a la vez en mosaico, por grupo o elegidas a mano. |
| **Serial-over-LAN** | Terminal xterm.js sobre SOL para consolas de BIOS, cargadores de arranque y `getty` de Linux. |
| **Medios virtuales** | Sube imágenes ISO/IMG, móntalas en un equipo por IDE-R/USB-R y arranca desde ellas. |
| **Inventario** | Modelo, serie, CPU, memoria, BIOS, red y discos leídos de AMT, con exportación CSV. |
| **Operaciones masivas** | Energía, arranque, estado o inventario sobre todos los equipos o un grupo, con resultados por equipo. |
| **Eventos y auditoría** | Log de eventos del firmware y registro de cada acción de usuario, con filtros. |
| **Interfaz bilingüe** | Español e inglés; cambia el idioma desde la barra lateral. |

## Capturas

Capturas reales contra un HP EliteDesk 800 G3 Mini (AMT 11.8); el resto de equipos son entradas de demostración. Número de serie y MAC ocultos.

| Detalle de equipo | Energía y arranque masivos |
|---|---|
| <img src="docs/assets/screenshots/device-detail.png" alt="Detalle de equipo"> | <img src="docs/assets/screenshots/bulk.png" alt="Operaciones masivas"> |

### Mockups conceptuales

Estas imágenes son **mockups de diseño** con datos ficticios, no capturas: muestran la experiencia prevista de las consolas remotas.

| Mosaico Multi-KVM | KVM en la BIOS |
|---|---|
| <img src="docs/assets/mockups/multi-kvm.png" alt="Mockup Multi-KVM"> | <img src="docs/assets/mockups/kvm-bios.png" alt="Mockup KVM BIOS"> |

## Arranque rápido

Necesitas Docker con Compose y equipos con Intel AMT aprovisionado y accesibles desde el host.

```sh
git clone https://github.com/sanlega/controltower.git && cd controltower
cp .env.example .env
# Edita .env: ADMIN_PASSWORD, ENCRYPTION_KEY (openssl rand -base64 32),
# AMT_ALLOWED_CIDRS y, opcionalmente, el primer equipo (AMT_DEFAULT_*).
docker compose up -d --build
tailscale serve --bg --https=443 http://127.0.0.1:8080
```

Dokploy, copias de seguridad y actualizaciones: [docs/deployment.md](docs/deployment.md).

## Seguridad

- Sin acceso anónimo: cookies HttpOnly y SameSite=Strict, y token CSRF en cada cambio.
- Contraseñas AMT cifradas con AES-256-GCM (ligadas al id del equipo); la de administrador, con Argon2id. Nunca aparecen en respuestas, logs ni URLs.
- Destinos AMT limitados a las redes y puertos permitidos, comprobados al guardar y al conectar (tras resolver DNS).
- Cada acción queda en la auditoría. El contenedor corre sin root, con sistema de ficheros de solo lectura y `no-new-privileges`.
- **No expongas AMT Control a Internet.** Úsalo detrás de Tailscale u otra red privada.

## Compatibilidad

Validado en **HP EliteDesk 800 G3 Mini, AMT 11.8.50, ACM**: WS-Man, energía, arranque a BIOS, inventario, eventos, negociación y puente KVM, SOL e IDE-R hasta nivel de dispositivo. Falta ver imagen real por KVM: el equipo de pruebas no tiene monitor, y AMT solo envía vídeo con una pantalla o un emulador HDMI/DP conectado. Más en [docs/compatibility.md](docs/compatibility.md) y [docs/troubleshooting.md](docs/troubleshooting.md).

## Desarrollo

```sh
cd backend && cargo run                       # configuración por entorno (ver .env.example)
cd frontend && npm install && npm run dev     # proxy de /api al backend
```

Verificación completa en la sección *Verify* de [AGENTS.md](AGENTS.md). Para textos de interfaz: escríbelos en español dentro de `t('…')` y añade la traducción en `frontend/src/lib/i18n.en.ts` (un test falla si falta).

## Documentación

- [Arquitectura](docs/architecture.md)
- [Protocolos AMT](docs/amt-protocols.md)
- [Despliegue (Docker, Dokploy, Tailscale)](docs/deployment.md)
- [Resolución de problemas y validación con hardware](docs/troubleshooting.md)
- [Compatibilidad](docs/compatibility.md)
- [Guía de marca](docs/assets/brand/brand.md)
- [Especificación](docs/spec.md)

## Licencia

[MIT](LICENSE). Usa noVNC (MPL-2.0) y xterm.js (MIT); el protocolo de redirección se implementó tomando MeshCentral (Apache-2.0) como referencia. Intel e Intel AMT son marcas de Intel Corporation; proyecto no afiliado a Intel.
