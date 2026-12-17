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

Desde **Configuración → Servidor**, un admin puede cambiar en caliente (sin reiniciar) el intervalo de sondeo, los sondeos simultáneos, el máximo de sesiones KVM, el cierre por inactividad de KVM/SOL, la duración de la sesión web, el espacio para imágenes y los días de historial. Las variables de entorno son los valores por defecto; lo cambiado se guarda en la base de datos (`app_settings`, clave `tunables`) y se puede devolver al valor por defecto. Las redes y puertos AMT permitidos **solo** se cambian con variables de entorno, a propósito.

**Configuración → Seguridad** muestra tus sesiones abiertas (IP, navegador, último uso) y permite cerrar una o todas las demás. **Configuración → Cuenta** tiene las preferencias de este navegador: tema claro/oscuro/sistema, idioma, página de inicio y opciones por defecto de KVM y SOL.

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

## Wake-on-LAN

El paquete mágico se envía por broadcast UDP (puerto 9) a `255.255.255.255` y al broadcast de la red de `AMT_ALLOWED_CIDRS` que contiene al equipo (p. ej. `192.168.1.255`). La MAC sale de la ficha del equipo o, si no se indica, del inventario de AMT.

Con la red *bridge* por defecto de Docker los broadcasts **no salen a la LAN**. Opciones:

- Ejecutar el contenedor con `network_mode: host` (y quitar `ports:`; la app escucha entonces en el `APP_BIND` del host).
- O permitir el reenvío del broadcast dirigido en el host: `sysctl -w net.ipv4.conf.all.bc_forwarding=1 net.ipv4.conf.<interfaz-lan>.bc_forwarding=1` (y `net.ipv4.conf.docker0.bc_forwarding=1`).

Además, el equipo debe tener Wake-on-LAN activado en la BIOS (en HP: «S5 Wake on LAN») y estar conectado por cable.

## Arranque en red (PXE)

La página **Arranque en red** sirve por red las imágenes de *Medios virtuales* (mucho más rápido que USB-R/IDE-R, que AMT limita a ~1 MB/s). Cómo funciona:

1. **proxyDHCP** (UDP 67 y 4011): el router sigue dando las IPs; AMT Control solo añade «arranca desde aquí». Responde únicamente a las MAC con una asignación (o a todas si activas el menú). No puede haber otro servidor PXE en la LAN.
2. **TFTP** (UDP 69): entrega iPXE (`undionly.kpxe` en BIOS, `snponly.efi`/`ipxe.efi` en UEFI).
3. **HTTP** (`PXE_HTTP_BIND`, por defecto `:8081`): iPXE descarga el script y luego el kernel, el initrd y la imagen raíz **directamente desde dentro del ISO**, sin extraerlo.

Distribuciones detectadas solas (igual que netboot.xyz): Arch/CachyOS/EndeavourOS/SystemRescue (archiso), Ubuntu y derivadas (casper, descarga el ISO entero a RAM: necesita RAM > tamaño del ISO + 2 GB), Debian/Kali live, Fedora live, instaladores RHEL/Rocky/Alma/Fedora, openSUSE, Alpine y Windows PE (wimboot). El resto arranca con `sanboot` del ISO completo (funciona sobre todo en BIOS). En cada imagen puedes fijar kernel, initrd y parámetros a mano.

Despliegue: el PXE necesita la red del host para ver los broadcasts DHCP, pero la web debe seguir en la red de Docker (Traefik/Dokploy la enruta por nombre). Por eso `docker-compose.yml` levanta dos servicios con la misma imagen:

- `amt-control`: la web, como siempre (`PXE_LISTEN=false`).
- `amt-pxe`: `APP_MODE=pxe`, `network_mode: host`; solo escucha UDP 67, 4011, 69, TCP 8081 (`PXE_HTTP_PORT`) y TCP 10809 (NBD, el ISO entero como disco de solo lectura para live de archiso que leen su medio después del arranque, como Omarchy) y comparte la base de datos. Lee los ajustes que guardas en la web cada 5 s y publica su estado, que la página *Arranque en red* muestra.

En Dokploy basta con redesplegar: el dominio sigue configurado en el servicio `amt-control`. Si el firewall del host filtra, abre UDP 67, 69, 4011 y TCP 8081 y 10809 hacia la LAN. Con UFW: `sudo ufw allow in on <iface> proto udp to any port 67,69,4011` y `sudo ufw allow in on <iface> from <lan>/24 to any port 8081,10809 proto tcp`. Síntoma si falta el TCP 8081: el log muestra la oferta con la URL `boot.ipxe` pero ninguna petición HTTP, e iPXE acaba arrancando del disco.

- El servidor HTTP de PXE **no pide sesión** (los equipos que arrancan no pueden iniciarla): solo responde con PXE activado, solo a IPs de `AMT_ALLOWED_CIDRS`, solo GET, y cada imagen va bajo una clave aleatoria en la URL. No lo publiques fuera de la LAN.
- Si la IP detectada no es la de la LAN, fíjala en *Arranque en red → IP del servidor en la LAN*.
- Secure Boot debe estar desactivado (iPXE no está firmado).

## Usuarios y roles

El primer arranque crea el administrador de `ADMIN_USERNAME`/`ADMIN_PASSWORD`. Los demás usuarios se crean en **Configuración → Usuarios**, con uno de estos roles:

| Rol | Puede |
|---|---|
| Administrador | Todo: usuarios, equipos (alta, edición, baja), grupos, notificaciones, auditoría, configuración de AMT, búsqueda en la red |
| Operador | Manejar equipos: energía, arranque, KVM, SOL, medios virtuales, operaciones masivas, Wake-on-LAN, tareas programadas |
| Solo lectura | Consultar estado, inventario, historial y eventos |

El servidor comprueba el rol en cada petición; la interfaz solo oculta lo que no se puede usar. Cambiar el rol o la contraseña de un usuario cierra sus sesiones. No se puede borrar ni degradar al último administrador.

### Verificación en dos pasos (TOTP)

Cada usuario la activa en **Configuración → Verificación en dos pasos**: escanea el QR con una app (Google Authenticator, Aegis, 1Password…) y confirma con un código. Desde entonces el inicio de sesión pide el código de 6 dígitos. El secreto se guarda cifrado (AES-256-GCM, como las contraseñas de AMT), cada código vale una sola vez y se aceptan ±30 s de desfase. Si alguien pierde el móvil, un administrador pulsa **Quitar 2FA** en la lista de usuarios.

### Entrar con Tailscale

Con `TAILSCALE_SOCKET` definido, la pantalla de inicio muestra **Entrar con Tailscale**. La app pregunta al `tailscaled` local (LocalAPI `whois`) de quién es la IP de la tailnet que conecta y entra como el usuario de la app asociado a ese login. La asociación la pone un administrador en **Configuración → Usuarios → Tailscale** (p. ej. `ana@github`). Tailscale ya autentica a la persona y al dispositivo, así que este acceso no pide el código de 2FA.

- Solo funciona entrando **directamente por la tailnet** (`http://<ip-100.x>:8080` o el nombre MagicDNS). Detrás de un proxy (Cloudflare, `tailscale serve`) la app ve la IP del proxy y lo rechaza: las cabeceras de identidad nunca se aceptan, porque se pueden falsificar.
- Linux/Docker: `TAILSCALE_SOCKET=/var/run/tailscale/tailscaled.sock` y monta ese socket en el contenedor (línea comentada en `docker-compose.yml`). El contenedor debe poder leerlo (el usuario sin privilegios necesita permiso sobre el socket).
- Windows: `TAILSCALE_SOCKET=\\.\pipe\ProtectedPrefix\Administrators\Tailscale\tailscaled`.
- Para escuchar en la tailnet, `APP_BIND` debe incluir esa interfaz (p. ej. `0.0.0.0:8080`) y el puerto publicado.

### Tokens de API y Home Assistant

En **Configuración → Tokens de API** cada usuario crea tokens para scripts. El token se muestra una sola vez (solo se guarda su hash), actúa como su dueño con el rol elegido (nunca más que el del dueño, también si después lo degradan) y no puede gestionar la cuenta ni otros tokens. Se usa con la cabecera `Authorization: Bearer amtc_…`; sin cookies, así que no hace falta CSRF.

```sh
curl -H "Authorization: Bearer $TOKEN" https://ssm.example/api/v1/devices
curl -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
     -d '{"action":"on","confirm":true}' https://ssm.example/api/v1/devices/<id>/power
```

### Agentes de IA (MCP)

`POST /mcp` es un servidor MCP (Streamable HTTP, sin estado) con el mismo token de API. Cada herramienta es una llamada a la API REST con ese token, así que aplican el rol, las redes permitidas, los `confirm` y la auditoría. Herramientas: `list_devices`, `device_status`, `device_inventory`, `device_events`, `power`, `boot`, `wake_on_lan`, `list_images`, `mount_image`, `unmount_image`, `pxe_status`, `pxe_assign`, `pxe_log` y `api` (cualquier otra ruta de `/api/v1`). Con un token de **Lector** la IA solo consulta; con **Operador** también enciende, apaga, arranca y monta imágenes.

```sh
claude mcp add --transport http amt-control https://ssm.example/mcp --header "Authorization: Bearer amtc_…"
```

Si el dominio pasa por Cloudflare Access u otra autenticación delante, el cliente MCP también tiene que superarla (o conéctalo por la LAN/Tailscale).

Acciones de energía: `on`, `off`, `reset`, `power_cycle`, `graceful_off`, `graceful_reset`. El estado está en `status.power_state` de `GET /devices/<id>` (`on`, `off`, `sleep`, `hibernate`, `unknown`).

Home Assistant (`configuration.yaml`; crea un token de rol **Operador** y guárdalo en `secrets.yaml` como `amt_token: "Bearer amtc_…"`):

```yaml
switch:
  - platform: rest
    name: PC aula 1
    resource: https://ssm.example/api/v1/devices/<id>/power
    state_resource: https://ssm.example/api/v1/devices/<id>
    method: post
    headers:
      Authorization: !secret amt_token
      Content-Type: application/json
    body_on: '{"action":"on","confirm":true}'
    body_off: '{"action":"graceful_off","confirm":true}'
    is_on_template: "{{ value_json.status.power_state == 'on' }}"
    scan_interval: 30

sensor:
  - platform: rest
    name: PC aula 1 AMT
    resource: https://ssm.example/api/v1/devices/<id>
    headers:
      Authorization: !secret amt_token
    value_template: "{{ value_json.status.power_state }}"
    json_attributes_path: "$.status"
    json_attributes: [amt_state, latency_ms, last_ok_at]
```

`graceful_off` pide al sistema operativo que se apague; usa `off` para un corte inmediato.

## Instalar como app (PWA)

Servida por HTTPS (o en `localhost`), el navegador ofrece instalarla: Chrome/Edge con el icono de instalar en la barra de direcciones, Android con «Añadir a pantalla de inicio», iPhone desde Safari → Compartir → «Añadir a pantalla de inicio». Se abre en su propia ventana. El service worker guarda solo la interfaz (HTML, JS, CSS e iconos); la API, KVM y SOL van siempre a la red, así que sin conexión verás la pantalla de inicio de sesión o un error, nunca datos viejos.

## Buscar equipos en la red

**Panel → Buscar en la red** escanea `AMT_ALLOWED_CIDRS` (o una subred dentro de ellas, como máximo 4096 direcciones) buscando los puertos 16992/16993 permitidos. De cada puerto abierto lee solo la cabecera `Server` de `GET /`, que trae la versión de AMT; no envía credenciales. Los equipos ya registrados salen enlazados; el resto se añade con un clic (el formulario llega con la IP rellena y falta la contraseña). Cada escaneo queda en la auditoría (`discovery.scan`).

## Notificaciones

En **Ajustes → Notificaciones** se añaden canales; cada uno elige qué eventos recibe (equipo deja de responder / vuelve, cambio de energía, fallos en operaciones masivas o tareas programadas). "Probar" envía un mensaje de prueba.

| Tipo | Destino | Secreto |
|---|---|---|
| ntfy | URL del tema, p. ej. `https://ntfy.sh/mi-tema-largo-y-dificil` (o tu servidor ntfy) | token de acceso opcional |
| Telegram | `chat_id` (habla con el bot y mira `getUpdates`) | token del bot (obligatorio) |
| Webhook | URL que recibe `POST {event, title, message, at}` en JSON | token opcional, se envía como `Authorization: Bearer` |

Los secretos se guardan cifrados (AES-256-GCM) y la API nunca los devuelve. El servidor necesita salida a Internet hacia esos servicios. Los avisos de caída/recuperación salen del sondeo periódico, así que llegan con hasta un intervalo de sondeo de retraso.

## Tareas programadas

**Tareas programadas** repite una operación masiva (encender, Wake-on-LAN, apagar, reiniciar, comprobar estado, inventario) unos días de la semana a una hora. La hora se guarda con la zona horaria del navegador que crea la tarea (p. ej. `Europe/Madrid`) y respeta los cambios de horario. Si el servidor estaba parado y la ejecución llega más de 10 minutos tarde, se omite y queda anotado en la tarea. Los fallos avisan por el evento «Fallos en una tarea programada» de las notificaciones.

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
