# Despliegue

## Requisitos

- Host Docker con ruta directa a la LAN de los equipos AMT (por defecto `192.168.1.0/24`, puertos 16992–16995).
- Tailscale en el host para acceder desde la tailnet. **Nunca** exponer a Internet ni usar Funnel.

## 1. Configuración

```sh
cp .env.example .env
openssl rand -base64 32        # → ENCRYPTION_KEY
```

Edita `.env`: `ADMIN_PASSWORD` (≥ 10 caracteres, solo se usa en el primer arranque), `ENCRYPTION_KEY`, `APP_BASE_URL` (la URL HTTPS de la tailnet: activa cookies `Secure`), `AMT_ALLOWED_CIDRS`, y opcionalmente el equipo inicial (`AMT_DEFAULT_*`, `AMT_PASSWORD`).

> Guarda `ENCRYPTION_KEY` fuera del servidor: sin ella no se pueden descifrar las contraseñas AMT guardadas.

El servidor valida la configuración al arrancar y termina con código 2 y un mensaje claro si falta algo.

## 2. Docker Compose

```sh
docker compose up -d --build
docker compose ps          # STATUS debe pasar a (healthy)
```

El puerto se publica solo en `127.0.0.1:8080` (cámbialo con `HOST_PORT`). Datos en el volumen `amt-data` (`/data`: base SQLite, respaldos de migración e imágenes). Límites con `AMT_CPU_LIMIT` y `AMT_MEMORY_LIMIT`.

## 3. Acceso por Tailscale

```sh
tailscale serve --bg --https=443 http://127.0.0.1:8080
```

Abre `https://<host>.<tailnet>.ts.net` y pon esa URL en `APP_BASE_URL`.

## 4. Dokploy

1. Crea una aplicación tipo *Docker Compose* apuntando a este repositorio (rama `master`).
2. Define las variables del `.env` en la sección *Environment* de Dokploy (no las subas al repo).
3. No asignes dominio público. Si Dokploy publica a través de su proxy, restringe el acceso a la interfaz de Tailscale o usa `tailscale serve` en el host como arriba.
4. Comprueba que el contenedor llega a la LAN AMT: en la app, ficha del equipo → «Probar conexión». Si da timeout, revisa rutas y firewall entre la red Docker y `192.168.1.0/24`.

## Copias de seguridad

Para el contenedor y copia el volumen:

```sh
docker compose stop
docker run --rm -v amt-control_amt-data:/data -v "$PWD":/backup debian:bookworm-slim tar czf /backup/amt-data.tgz -C /data .
docker compose start
```

(El nombre del volumen lleva el prefijo del proyecto Compose; compruébalo con `docker volume ls`.) Guarda también `ENCRYPTION_KEY`.

## Actualizar

```sh
git pull && docker compose up -d --build
```

Las migraciones se aplican solas al arrancar (con respaldo previo `VACUUM INTO`).
