<img src="assets/icon.svg" width="64" height="64" alt="">

# AMT Control

Aplicación web autoalojada para gestionar equipos Intel AMT desde el navegador: estado y energía, arranque a BIOS/PXE/disco, KVM remoto (también en mosaico multi-equipo), consola serie (SOL), medios virtuales (IDE-R), inventario, operaciones masivas y auditoría.

Backend Rust (Axum, Tokio, SQLite) + SPA React (Vite, Tailwind, TanStack Query, noVNC, xterm.js) en un solo contenedor. Pensada para un homelab accesible solo por Tailscale.

## Arranque rápido

```sh
cp .env.example .env    # rellena ADMIN_PASSWORD y ENCRYPTION_KEY (openssl rand -base64 32)
docker compose up -d --build
tailscale serve --bg --https=443 http://127.0.0.1:8080
```

Detalles en [docs/deployment.md](docs/deployment.md).

## Desarrollo

```sh
cd backend && cargo run           # lee la configuración del entorno (ver .env.example)
cd frontend && npm install && npm run dev   # proxy /api → BACKEND_URL (por defecto 127.0.0.1:8099)
```

Verificación completa: ver la sección *Verify* de [AGENTS.md](AGENTS.md).

## Documentación

- [Arquitectura](docs/architecture.md)
- [Protocolos AMT](docs/amt-protocols.md)
- [Despliegue (Docker, Dokploy, Tailscale)](docs/deployment.md)
- [Resolución de problemas y validación con hardware](docs/troubleshooting.md)
- [Compatibilidad](docs/compatibility.md)
- [Especificación](docs/spec.md)

## Seguridad

Sin acceso anónimo; cookies HttpOnly + CSRF; contraseñas AMT cifradas (AES-256-GCM) y de administrador con Argon2id; destinos AMT limitados a las redes y puertos permitidos; nunca exponer a Internet.

## Licencia

MIT. Usa noVNC (MPL-2.0) y xterm.js (MIT); el protocolo de redirección se ha implementado tomando MeshCentral (Apache-2.0) como referencia.
