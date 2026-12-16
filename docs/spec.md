# AMT Control
## Especificación técnica completa — Plataforma web de gestión remota Intel AMT

**Versión:** 1.0  
**Estado:** Especificación lista para desarrollo  
**Tecnologías:** Rust · Axum · Tokio · React · TypeScript · SQLite · Docker  
**Despliegue:** Dokploy, Linux y Tailscale  
**Licencia prevista:** Open source, sujeta a la compatibilidad de las dependencias.

---

# 1. Visión general

AMT Control será una aplicación web autoalojada para gestionar y controlar simultáneamente múltiples ordenadores compatibles con Intel Active Management Technology (Intel AMT).

El objetivo es disponer de una alternativa moderna, ligera y rápida a MeshCommander y otras herramientas de administración Intel vPro, orientada a homelabs, racks domésticos y pequeñas infraestructuras.

La aplicación debe permitir administrar equipos incluso cuando:

- No tienen sistema operativo instalado.
- Están apagados, pero Intel AMT permanece alimentado.
- Están arrancando y mostrando POST.
- Se encuentran en la BIOS/UEFI.
- El sistema operativo está bloqueado o no responde.
- No tienen monitor, teclado ni ratón conectados.

Todo el control se realizará desde el navegador, mediante un servidor Rust situado en la misma red local que los dispositivos.

**Requisito central:** poder registrar múltiples ordenadores, visualizar varias pantallas KVM simultáneamente, controlar cada máquina de forma independiente y realizar operaciones individuales o masivas.

La aplicación no debe requerir ningún agente instalado en los equipos administrados.

# 2. Equipo de referencia

El primer dispositivo sobre el que se desarrollará y validará la aplicación es:

| Parámetro | Valor |
|---|---|
| Modelo | HP EliteDesk 800 G3 Mini |
| Dirección IP | 192.168.1.105 |
| Intel AMT | 11.8 |
| Intel ME | 11.8.50 |
| Usuario AMT | admin |
| Contraseña | Variable `AMT_PASSWORD` |
| WS-Man HTTP | TCP 16992 |
| WS-Man HTTPS | TCP 16993 |
| Redirección AMT | TCP 16994 |
| Redirección TLS | TCP 16995 |
| VNC estándar | TCP 5900, si está soportado |
| Sistema operativo | No instalado |
| Conectividad | Ethernet LAN |

La contraseña nunca debe aparecer en código fuente, respuestas HTTP, registros o archivos versionados.

El modo de aprovisionamiento ACM/CCM y la configuración efectiva de consentimiento deben descubrirse durante la conexión. No asumir que una configuración previa garantiza que todas las capacidades están disponibles.

La aplicación deberá permitir registrar posteriormente cualquier cantidad de equipos Intel AMT compatibles, sin vincular su arquitectura al HP inicial.

# 3. Objetivos fundamentales

La aplicación debe ofrecer:

1. Gestión de múltiples equipos Intel AMT desde un único panel.
2. Encendido, apagado, reinicio y consulta de energía.
3. KVM remoto desde POST y BIOS.
4. Control independiente de teclado y ratón.
5. Visualización simultánea de varias consolas KVM.
6. Arranque directo a BIOS, PXE o dispositivos compatibles.
7. Gestión segura de credenciales.
8. Acceso privado mediante Tailscale.
9. Despliegue reproducible mediante Docker Compose y Dokploy.
10. Bajo consumo de CPU y RAM.
11. Funcionamiento sin conexión a servicios externos.
12. Arquitectura preparada para USB-R, SOL, TLS e inventario.

No se aceptarán implementaciones simuladas como sustitución de funcionalidades reales.

# 4. Stack tecnológico

## 4.1 Backend

Lenguaje: **Rust stable**.

Framework y bibliotecas recomendadas:

- Axum: API REST y WebSockets.
- Tokio: ejecución asíncrona.
- reqwest: conexiones HTTP y autenticación Digest.
- quick-xml: codificación y decodificación XML/SOAP.
- serde: serialización de datos.
- SQLx: SQLite.
- tracing: observabilidad.
- argon2: hash de contraseñas.
- aes-gcm: cifrado de credenciales.
- rustls: conexiones TLS.
- uuid: identificadores.
- tower / tower-http: middleware, CORS y límites.
- thiserror: gestión de errores.

Si alguna biblioteca no soporta correctamente el comportamiento requerido por Intel AMT, implementar el componente necesario en Rust, documentando la decisión.

Evitar dependencias innecesariamente pesadas y operaciones bloqueantes en el runtime asíncrono.

## 4.2 Frontend

- React.
- TypeScript.
- Vite.
- Tailwind CSS.
- shadcn/ui.
- TanStack Query.
- Zustand para estado de interfaz cuando sea necesario.
- noVNC.
- xterm.js.
- Lucide Icons.

La aplicación será una SPA servida por el backend Rust.

No será necesario desplegar un servicio Node.js en producción.

## 4.3 Base de datos

SQLite, con almacenamiento persistente en Docker.

Características:

- WAL habilitado.
- Migraciones versionadas.
- Claves foráneas.
- Índices para consultas frecuentes.
- Transacciones.
- Credenciales cifradas.
- Persistencia tras reinicios.

## 4.4 Despliegue

- Docker multi-stage.
- Docker Compose.
- Dokploy.
- Acceso privado por Tailscale.
- Persistencia en `/data`.
- Usuario no-root.
- Healthchecks.
- Un contenedor principal para frontend y backend.

# 5. Arquitectura de comunicaciones

Flujo:

```text
                        USUARIO
                           |
                   Navegador web
                           |
                    HTTPS privado
                           |
                       Tailscale
                           |
                 AMT CONTROL - RUST
                 Docker / Dokploy
                           |
             +-------------+-------------+
             |             |             |
           WS-Man       KVM/SOL        USB-R
             |             |             |
          RED LOCAL / ETHERNET
             |             |             |
      +------+------+------+------+
      |             |             |
   Intel AMT     Intel AMT     Intel AMT
    Mini PC 1     Mini PC 2     Mini PC 3
```

Los navegadores no deben acceder directamente a las IP de Intel AMT.

Todas las conexiones con los dispositivos serán iniciadas y administradas por el backend.

La aplicación actuará como:

- Cliente WS-Man.
- Gestor de energía.
- Gestor de arranque.
- Proxy de redirección KVM.
- Proxy de SOL.
- Gestor USB-R.
- Gestor de sesiones y autenticación.

# 6. Gestión multi-PC

Esta funcionalidad es obligatoria desde el MVP.

## 6.1 Dispositivos

Permitir registrar, editar y eliminar múltiples dispositivos.

Cada dispositivo tendrá:

- UUID.
- Nombre.
- IP o hostname.
- Usuario AMT.
- Contraseña cifrada.
- Puerto WS-Man.
- Puerto de redirección.
- Configuración TLS.
- Versión de AMT.
- Modelo de hardware.
- Estado de conexión.
- Estado de energía.
- Capacidades detectadas.
- Último sondeo.
- Etiquetas.
- Grupos.
- Configuraciones específicas.

Los dispositivos tendrán credenciales, sesiones y conexiones independientes.

Se podrá importar el primer equipo desde variables de entorno durante la configuración inicial, sin sobrescribir posteriormente los cambios efectuados en el panel.

## 6.2 Dashboard general

La pantalla principal mostrará:

- Total de equipos.
- Equipos encendidos.
- Equipos apagados.
- Equipos desconectados de AMT.
- Equipos con error de autenticación.
- Sesiones KVM activas.
- Última actualización de estado.

Ofrecer dos modos:

**Vista de tarjetas:** información visual, acciones rápidas y estado.

**Vista de tabla:** listado compacto, filtros, ordenación y selección múltiple.

Cada equipo dispondrá de botones para:

- Abrir consola.
- Encender.
- Apagar.
- Reiniciar.
- Arrancar a BIOS.
- Consultar información.
- Abrir configuración.

## 6.3 Grupos y etiquetas

Permitir organizar equipos mediante grupos y etiquetas.

Ejemplos:

- Rack.
- Mini PCs.
- Servidores.
- Laboratorio.
- Desarrollo.
- Producción.

Los dispositivos podrán pertenecer a varios grupos lógicos.

Se podrán filtrar las operaciones masivas por grupo o selección manual.

## 6.4 Operaciones masivas

Permitir seleccionar varios equipos y ejecutar:

- Encendido.
- Apagado.
- Reinicio.
- Actualización de estado.
- Actualización de inventario.
- Preparación de arranque BIOS/PXE compatible.

Cada operación debe ejecutarse independientemente por dispositivo.

Mostrar:

- Número de equipos seleccionados.
- Operación solicitada.
- Estado de ejecución.
- Resultado de cada dispositivo.
- Errores individuales.
- Resumen final.

Las acciones destructivas deben exigir confirmación.

No detener toda la operación cuando uno de los dispositivos falle.

## 6.5 Concurrencia

Tokio gestionará varias conexiones simultáneas mediante tareas independientes.

Requisitos:

- No bloquear el runtime.
- Control de concurrencia global.
- Control de concurrencia por dispositivo.
- Cancelación de tareas.
- Timeouts.
- Backoff.
- Backpressure.
- Limpieza de recursos.
- Reconexión.
- Cola de operaciones incompatibles por dispositivo.

Una sesión KVM con problemas no debe interrumpir las de otros equipos.

No imponer un límite artificial al número de dispositivos almacenados. Los límites de sesiones activas serán configurables según los recursos del servidor y las restricciones del firmware.

# 7. Monitorización y estado

La aplicación debe distinguir:

## Estado de Intel AMT

- Online.
- Offline.
- Timeout.
- Credenciales incorrectas.
- Error de protocolo.
- Configuración incompatible.

## Estado de alimentación

- Encendido.
- Apagado.
- Suspendido, cuando sea detectable.
- Reiniciando.
- Desconocido.

Un PC puede estar apagado y continuar siendo accesible mediante AMT.

Consultar periódicamente el estado mediante WS-Man.

Intervalo predeterminado: 30 segundos, configurable.

Permitir actualización manual.

Implementar límite de sondeos simultáneos para evitar saturación cuando haya muchos dispositivos.

# 8. Cliente WS-Man

Desarrollar un cliente WS-Management completo en Rust.

Requisitos:

- HTTP Digest.
- SOAP.
- WS-Addressing.
- WS-Management.
- Enumeración de instancias.
- Consulta de propiedades.
- Invocación de métodos.
- Escritura de propiedades.
- Manejo de referencias CIM.
- Interpretación de errores.
- Timeouts y reintentos controlados.

Debe soportar los recursos CIM, AMT e IPS requeridos por los dispositivos Intel AMT compatibles.

No asumir que un HTTP 200 implica que una operación de gestión se completó.

Validar también los códigos de retorno incluidos en SOAP.

Las operaciones deben poder inspeccionarse mediante logs de diagnóstico sanitizados, sin almacenar credenciales ni secretos.

# 9. Control de energía

Implementar:

- Encender.
- Apagar inmediatamente.
- Ciclo de energía.
- Reiniciar.
- Apagado graceful.
- Reinicio graceful.

Utilizar `CIM_PowerManagementService.RequestPowerStateChange`.

Valores CIM habituales:

| Acción | PowerState |
|---|---|
| Encender | 2 |
| Power cycle | 5 |
| Soft off | 8 |
| Reset | 10 |
| Graceful shutdown | 12 |
| Graceful restart | 14 |

Comprobar el soporte real de cada estado en el firmware antes de ofrecer la operación.

Las acciones graceful pueden depender del sistema operativo y de la plataforma, por lo que no deben garantizarse en un equipo sin SO.

Después de cada operación:

1. Recibir y validar respuesta.
2. Consultar el estado.
3. Esperar una transición durante un periodo configurable.
4. Actualizar la interfaz.
5. Registrar resultado.

Gestionar conflictos con sesiones de redirección existentes.

No enviar operaciones simultáneas incompatibles al mismo dispositivo.

# 10. KVM remoto

**Funcionalidad de máxima prioridad.**

Debe permitir utilizar el ordenador sin sistema operativo y visualizar POST/BIOS cuando Intel AMT y el firmware proporcionen esa capacidad.

## 10.1 Capacidades mínimas

- Visualización de vídeo remoto.
- Teclado.
- Ratón.
- Scroll.
- Pantalla completa.
- Escalado.
- Reconexión.
- Indicador de estado.
- Latencia aproximada.
- Liberación de teclas atascadas.
- Cierre correcto de la sesión.
- Compatibilidad con varios dispositivos simultáneos.

## 10.2 Protocolo principal

Usar Intel AMT Redirection por TCP 16994.

El backend debe implementar la negociación de redirección, autenticación Digest y selección del servicio KVM.

Después debe exponer al frontend el flujo RFB resultante por WebSocket.

El navegador utilizará noVNC para renderizar la consola.

No asumir que Intel AMT 16994 equivale directamente a VNC TCP.

Crear una abstracción:

```rust
trait KvmTransport
```

Implementaciones previstas:

```text
IntelRedirectionKvmTransport
StandardRfbKvmTransport
```

## 10.3 Compatibilidad VNC

Como alternativa, implementar conexión RFB estándar mediante TCP 5900.

Solo utilizarla cuando el firmware admita ese modo y esté correctamente habilitado.

Intel retiró el soporte del VNC estándar en determinadas versiones posteriores de AMT 11.8 para plataformas Kaby Lake; por ello, el modo nativo será el principal.

La interfaz debe permitir seleccionar el transporte de KVM y mostrar el motivo de incompatibilidad cuando no se pueda establecer una conexión.

## 10.4 Activación de KVM

Inspeccionar los recursos:

- `IPS_KVMRedirectionSettingData`.
- `AMT_RedirectionService`.
- `CIM_KVMRedirectionSAP`.
- Otros recursos exigidos por cada plataforma.

Permitir activar KVM mediante WS-Man si el firmware y el modo de aprovisionamiento lo permiten.

Verificar su estado tras realizar el cambio.

Si es necesaria una modificación presencial de MEBx, mostrar instrucciones específicas.

## 10.5 Teclado y ratón

Permitir:

- Ctrl+Alt+Del.
- F1-F12.
- Esc.
- Enter.
- Tab.
- Flechas.
- Combinaciones Ctrl/Alt/Shift.
- Ratón.
- Scroll.

Incluir un menú de atajos de BIOS.

Distribuciones de teclado:

- Español.
- Inglés estadounidense.
- Modo físico/scancodes.

Las teclas especiales deben enviarse como eventos, no como texto.

## 10.6 Sesiones simultáneas

La aplicación deberá permitir abrir múltiples consolas KVM desde la misma interfaz.

Cada sesión tendrá:

- Identificador propio.
- Conexión independiente.
- Estado.
- Gestión de recursos.
- Token efímero.
- Reconexión individual.
- Dispositivo asociado.

Al desconectarse un PC, las demás consolas continuarán funcionando.

# 11. Vista multi-KVM en mosaico

Una de las funciones diferenciadoras del producto.

Permitir visualizar simultáneamente varias pantallas remotas.

Modos de visualización:

- Una consola.
- Dos consolas.
- Cuatro consolas.
- Seis consolas.
- Nueve consolas.
- Cuadrícula adaptable.

Cada consola mostrará:

- Nombre del dispositivo.
- Estado de conexión.
- Pantalla KVM.
- Acceso a pantalla completa.
- Botón de reconexión.
- Botón de energía.
- Indicador de foco.

Por defecto, teclado y ratón se envían únicamente a la consola seleccionada.

La consola activa debe tener un borde o indicador claramente visible.

Cuando el usuario cambie de equipo, deben liberarse correctamente las teclas activas de la sesión anterior.

La distribución debe adaptarse al tamaño de la ventana.

Ofrecer la posibilidad de ocultar los controles para maximizar el espacio disponible.

No mantener múltiples conexiones de vídeo innecesarias cuando sus sesiones estén completamente cerradas.

Para evitar conflictos, el backend debe aplicar las restricciones de sesiones concurrentes que imponga cada firmware.

# 12. Gestión de arranque remoto

Implementar un `BootManager`.

Operaciones:

- Arranque normal.
- Arranque en BIOS/UEFI.
- Arranque PXE.
- Arranque desde disco local.
- Arranque desde medio óptico/USB compatible.
- Cancelar opciones de arranque pendientes.

Utilizar los recursos Intel AMT y CIM correspondientes, incluyendo:

- `AMT_BootSettingData`.
- `CIM_BootService`.
- `CIM_BootConfigSetting`, cuando corresponda.

Flujo:

1. Leer configuración actual.
2. Detectar capacidades.
3. Validar opción solicitada.
4. Configurar override.
5. Activar la configuración de siguiente arranque mediante `SetBootConfigRole`, según corresponda.
6. Solicitar encendido o reinicio.
7. Comprobar la operación.
8. Limpiar overrides no deseados.

El botón "Boot to BIOS" debe ejecutar toda la secuencia automáticamente.

No combinar opciones incompatibles de BIOS, PXE o medios virtuales.

La aceptación de la petición por AMT no debe presentarse como confirmación de que el dispositivo ya ha completado el arranque.

# 13. Montaje remoto de ISOs

Funcionalidad extendida de alta prioridad.

El objetivo es instalar sistemas operativos sin necesidad de conectar un pendrive.

En Intel AMT 11.8, la implementación debe contemplar **USB-R**, sucesor de IDE-R.

No asumir que el antiguo protocolo IDE-R será compatible sin modificaciones.

## 13.1 Biblioteca de imágenes

Permitir:

- Subir ISO.
- Subir IMG compatible.
- Listar imágenes.
- Eliminar imágenes.
- Ver tamaño.
- Ver checksum.
- Identificar imagen montada.
- Mostrar espacio utilizado.

Almacenamiento:

`/data/images`

Establecer límites de tamaño y espacio disponible.

Validar cargas, nombres de archivo y rutas para impedir traversal o sobrescrituras arbitrarias.

## 13.2 Redirección de almacenamiento

El backend debe:

1. Seleccionar una imagen local.
2. Negociar redirección de almacenamiento con AMT.
3. Establecer la sesión USB-R.
4. Mantener el servicio activo.
5. Proporcionar los bloques de almacenamiento requeridos.
6. Permitir el arranque desde el dispositivo virtual cuando sea soportado.
7. Mostrar errores y estado.
8. Desmontar correctamente.

Una sesión de almacenamiento no dependerá de que el navegador permanezca abierto.

El backend mantendrá el montaje hasta que se solicite desmontarlo, se produzca un error irrecuperable o finalice conforme a la política configurada.

Debe distinguirse entre:

- Firmware que permite establecer USB-R.
- Firmware que reconoce el dispositivo virtual.
- Firmware que permite arrancar desde él.
- Imagen que efectivamente arranca.

Estos cuatro casos no son equivalentes.

# 14. Serial over LAN

Implementar SOL mediante Intel AMT Redirection.

Frontend: xterm.js.

Funciones:

- Abrir terminal.
- Enviar teclado.
- Recibir datos serie.
- Reconectar.
- Limpiar terminal.
- Ajustar tamaño.
- Cerrar sesión.

Soportar secuencias ANSI habituales cuando el flujo las emita.

Informar cuando no exista redirección serie configurada o el equipo no produzca salida.

SOL no debe presentarse como sustituto universal del KVM.

# 15. Información de hardware

Recuperar mediante CIM/AMT cuando el firmware lo permita:

- Fabricante.
- Modelo.
- Número de serie.
- CPU.
- RAM.
- BIOS.
- Versión Intel ME.
- Versión Intel AMT.
- Interfaces de red.
- MAC.
- Discos y unidades.
- Configuración de red.
- Capacidades de redirección.
- Estado de aprovisionamiento.

Cuando una propiedad no esté disponible sin sistema operativo, mostrar "No disponible".

No generar valores ficticios.

El inventario debe almacenarse con fecha de última actualización.

# 16. Logs y auditoría

Separar:

## Eventos AMT

Consultar los eventos proporcionados por el firmware.

## Auditoría de la aplicación

Registrar:

- Usuario.
- Dispositivo.
- Acción.
- Fecha UTC.
- Resultado.
- Código de error sanitizado.
- ID de correlación.

Incluir acciones masivas, registrando la operación global y los resultados individuales.

No registrar:

- Contraseñas.
- Tokens.
- Cabeceras de autenticación.
- Contenido KVM.
- Pulsaciones.
- Datos sensibles de SOL.

Permitir búsqueda y filtrado.

# 17. Autenticación y seguridad

La aplicación tendrá inicialmente un administrador local.

## 17.1 Primera ejecución

Permitir configurar:

- `ADMIN_USERNAME`.
- `ADMIN_PASSWORD`.
- `ENCRYPTION_KEY`.

Crear la cuenta de forma segura e idempotente.

Las contraseñas del administrador se almacenarán mediante Argon2id.

Las credenciales Intel AMT se cifrarán mediante AES-256-GCM.

La clave de cifrado no se guardará en la base de datos.

## 17.2 Sesiones

Implementar:

- Cookies HttpOnly.
- Cookies Secure con HTTPS.
- SameSite.
- Protección CSRF.
- Sesiones con expiración.
- Revocación.
- Logout.
- Rate limiting.
- Tokens efímeros para KVM.
- Protección de WebSockets.

No debe existir ningún endpoint operativo accesible sin autenticación.

## 17.3 Restricción de red

La aplicación tendrá una lista de redes autorizadas para conexiones AMT.

Ejemplo:

`192.168.1.0/24`

Bloquear destinos fuera de las redes permitidas.

Validar también los puertos para evitar utilizar el backend como proxy genérico hacia otros servicios.

Aplicar estas restricciones tanto en el alta del equipo como al establecer nuevas conexiones, incluyendo la resolución de hostnames.

## 17.4 Tailscale

El acceso web se realizará exclusivamente desde la tailnet privada.

No utilizar exposición pública, Funnel ni dominios accesibles desde Internet.

Usar HTTPS entre navegador y aplicación, preferiblemente a través de Tailscale Serve o de un reverse proxy privado.

El tráfico entre el servidor y los dispositivos Intel AMT seguirá utilizando HTTP sin TLS inicialmente, por lo que debe permanecer en una LAN confiable y segregada cuando sea posible.

## 17.5 Secretos

Nunca incluir secretos reales en:

- Repositorio Git.
- Dockerfile.
- Logs.
- Respuestas JSON.
- URLs.
- Capturas de error.
- Archivos de ejemplo.

El archivo `.env.example` contendrá solo marcadores de posición.

# 18. Modelo de datos

Tablas SQLite mínimas:

```text
users
sessions
devices
device_credentials
device_capabilities
device_status
device_groups
device_group_members
device_tags
device_tag_members
remote_sessions
audit_events
bulk_operations
bulk_operation_results
media_images
media_mounts
app_settings
```

Cada dispositivo tendrá un UUID que utilizarán las APIs y relaciones.

No almacenar tráfico de KVM en SQLite.

Aplicar migraciones automáticas con respaldo previo recomendado en actualizaciones.

# 19. API REST

Base:

`/api/v1`

## Autenticación

```text
POST   /auth/login
POST   /auth/logout
GET    /auth/me
POST   /auth/change-password
```

## Dispositivos

```text
GET    /devices
POST   /devices
GET    /devices/:id
PATCH  /devices/:id
DELETE /devices/:id

POST   /devices/:id/test
GET    /devices/:id/status
GET    /devices/:id/capabilities
GET    /devices/:id/inventory
GET    /devices/:id/events
```

## Energía

```text
POST /devices/:id/power
POST /devices/:id/boot
```

## KVM

```text
POST /devices/:id/kvm/enable
POST /devices/:id/kvm/sessions
GET  /devices/:id/kvm/sessions
DELETE /devices/:id/kvm/sessions/:sessionId
```

## SOL

```text
POST /devices/:id/sol/sessions
DELETE /devices/:id/sol/sessions/:sessionId
```

## Grupos

```text
GET    /groups
POST   /groups
PATCH  /groups/:id
DELETE /groups/:id
```

## Operaciones masivas

```text
POST /bulk/power
POST /bulk/status
POST /bulk/inventory
POST /bulk/boot

GET /bulk/operations/:id
```

## Imágenes

```text
GET    /images
POST   /images
DELETE /images/:id

POST /devices/:id/media/mount
POST /devices/:id/media/unmount
GET  /devices/:id/media/status
```

## Auditoría

```text
GET /audit
```

## WebSockets

```text
/api/v1/ws/kvm/:sessionId
/api/v1/ws/sol/:sessionId
/api/v1/ws/events
```

Todos los WebSockets deberán autenticar la sesión y comprobar la autorización de la conexión.

Los tokens de redirección tendrán duración limitada y estarán asociados a una única sesión.

# 20. Diseño de interfaz

La interfaz debe ser moderna, rápida y orientada a administración de infraestructura.

Inspiración visual:

- Proxmox.
- Portainer.
- Cockpit.
- Herramientas modernas de observabilidad.

No copiar directamente sus interfaces.

## 20.1 Diseño

- Modo oscuro por defecto.
- Colores neutros.
- Azul/cian como acento.
- Bordes sutiles.
- Interfaz densa pero legible.
- Barra lateral.
- Tarjetas y tablas.
- Iconografía consistente.
- Diseño responsive.
- Animaciones discretas.
- Estados claros.
- Accesibilidad mediante teclado.

## 20.2 Navegación

```text
AMT Control
|
+-- Dashboard
|
+-- Devices
|   +-- All devices
|   +-- Groups
|   +-- Device details
|
+-- Remote Console
|   +-- Single KVM
|   +-- Multi-KVM Grid
|   +-- SOL
|
+-- Power & Boot
|   +-- Individual operations
|   +-- Bulk operations
|
+-- Virtual Media
|
+-- Inventory
|
+-- Events & Audit
|
+-- Settings
```

## 20.3 Consola

La pantalla KVM deberá disponer de una barra de herramientas que incluya:

- Selección de dispositivo.
- Estado de conexión.
- Pantalla completa.
- Ajustar a ventana.
- Escala 100 %.
- Atajos.
- Reinicio.
- Arranque BIOS.
- Cerrar sesión.

La vista multi-KVM añadirá:

- Selector de cuadrícula.
- Selección de foco.
- Reordenación de consolas.
- Maximizar una pantalla.
- Cerrar una consola sin afectar a las demás.

No mostrar ventanas modales innecesarias mientras se utiliza KVM.

# 21. Docker y Dokploy

Crear Dockerfile multi-stage:

1. Instalar dependencias de compilación.
2. Compilar frontend React.
3. Compilar backend Rust en release.
4. Copiar frontend al runtime.
5. Preparar directorio persistente.
6. Crear usuario no-root.
7. Configurar healthcheck.
8. Ejecutar backend.

La imagen final debe ser lo más ligera posible sin comprometer compatibilidad, TLS o diagnóstico.

Crear `docker-compose.yml` con:

- Servicio principal.
- Volumen persistente.
- Variables de entorno.
- Política de reinicio.
- Healthcheck.
- Red Docker.
- Límites de recursos configurables.

El servicio escuchará en el puerto interno 8080.

No publicar `0.0.0.0:8080` en el host por defecto.

En Dokploy, usar una ruta privada o un proxy accesible exclusivamente por Tailscale.

El servidor deberá poder acceder directamente a los dispositivos Intel AMT de la LAN.

Comprobar rutas y reglas de firewall entre Docker y la subred `192.168.1.0/24`.

# 22. Variables de entorno

Crear `.env.example` con:

```dotenv
APP_BIND=0.0.0.0:8080
APP_BASE_URL=https://amt.example.ts.net
DATABASE_URL=sqlite:///data/amt.db

ADMIN_USERNAME=admin
ADMIN_PASSWORD=CHANGE_ME
ENCRYPTION_KEY=BASE64_32_BYTE_KEY

AMT_DEFAULT_HOST=192.168.1.105
AMT_DEFAULT_NAME=HP EliteDesk 800 G3 Mini
AMT_DEFAULT_USERNAME=admin
AMT_PASSWORD=CHANGE_ME

AMT_DEFAULT_TLS=false
AMT_ALLOWED_CIDRS=192.168.1.0/24
AMT_POLL_INTERVAL_SECONDS=30

KVM_MAX_SESSIONS=12
KVM_CONNECT_TIMEOUT_SECONDS=15
KVM_IDLE_TIMEOUT_SECONDS=900

MEDIA_STORAGE_PATH=/data/images
MEDIA_MAX_STORAGE_GB=30

RUST_LOG=info
```

Los parámetros de sesiones son configurables y no representan el máximo de dispositivos registrados.

El servidor debe validar la configuración al iniciarse y mostrar errores claros cuando falten secretos obligatorios.

# 23. Estructura del repositorio

```text
amt-control/
|
+-- backend/
|   +-- Cargo.toml
|   +-- src/
|   |   +-- main.rs
|   |   +-- config.rs
|   |   +-- app.rs
|   |   +-- api/
|   |   +-- auth/
|   |   +-- db/
|   |   +-- devices/
|   |   +-- amt/
|   |   |   +-- wsman/
|   |   |   +-- digest/
|   |   |   +-- power/
|   |   |   +-- boot/
|   |   |   +-- capabilities/
|   |   |   +-- inventory/
|   |   +-- redirection/
|   |   |   +-- protocol/
|   |   |   +-- kvm/
|   |   |   +-- sol/
|   |   |   +-- usbr/
|   |   +-- sessions/
|   |   +-- bulk/
|   |   +-- security/
|   |   +-- audit/
|   |   +-- monitoring/
|   +-- migrations/
|   +-- tests/
|
+-- frontend/
|   +-- src/
|   |   +-- components/
|   |   +-- pages/
|   |   +-- features/
|   |   |   +-- devices/
|   |   |   +-- dashboard/
|   |   |   +-- kvm/
|   |   |   +-- multi-kvm/
|   |   |   +-- power/
|   |   |   +-- boot/
|   |   |   +-- media/
|   |   +-- hooks/
|   |   +-- lib/
|   |   +-- stores/
|   +-- package.json
|
+-- docs/
|   +-- architecture.md
|   +-- amt-protocols.md
|   +-- deployment.md
|   +-- troubleshooting.md
|   +-- compatibility.md
|
+-- Dockerfile
+-- docker-compose.yml
+-- .env.example
+-- .gitignore
+-- README.md
+-- LICENSE
```

# 24. Plan de implementación

## Fase 1 — Núcleo Intel AMT

Implementar:

- Proyecto Rust.
- Cliente WS-Man.
- HTTP Digest.
- SOAP.
- Descubrimiento.
- Estado.
- Energía.
- Pruebas contra el HP.

Entregable: API funcional capaz de consultar y controlar energía.

## Fase 2 — KVM

Implementar:

- Intel AMT Redirection.
- Autenticación.
- Selección del servicio KVM.
- Transporte RFB.
- Proxy WebSocket.
- noVNC.
- Atajos.

Entregable: visualizar y controlar la BIOS del HP desde un navegador.

## Fase 3 — Arranque

Implementar:

- BIOS boot.
- PXE boot.
- Next boot overrides.
- Reinicio.
- Cancelación de overrides.

Entregable: arrancar directamente en BIOS desde un botón.

## Fase 4 — Plataforma multi-PC

Implementar:

- CRUD.
- SQLite.
- Credenciales cifradas.
- Login.
- Dashboard.
- Grupos y etiquetas.
- Monitorización.
- Sesiones independientes.

Entregable: gestionar varios equipos desde una única interfaz.

## Fase 5 — Multi-KVM

Implementar:

- Varias consolas simultáneas.
- Vista de mosaico.
- Foco de teclado.
- Cambio rápido.
- Gestión concurrente.
- Reconexión.
- Limitación de recursos.

Entregable: controlar al menos cuatro PCs simultáneamente, sujeto a disponer de cuatro equipos compatibles para la validación física.

## Fase 6 — Operaciones masivas

Implementar:

- Selección múltiple.
- Encendido masivo.
- Apagado masivo.
- Reinicio masivo.
- Resultados individuales.
- Auditoría.

Entregable: controlar grupos de equipos con operaciones paralelas.

## Fase 7 — USB-R y SOL

Implementar:

- Biblioteca ISO.
- Montaje remoto.
- USB-R.
- Boot desde medios compatibles.
- Consola serie.

Entregable: instalar un sistema operativo remotamente cuando la combinación firmware/imagen lo permita.

## Fase 8 — Robustez y despliegue

Implementar:

- Docker definitivo.
- Dokploy.
- Tailscale.
- Hardening.
- Tests.
- Documentación.
- Monitorización.
- Compatibilidad TLS.

Entregable: versión estable para uso personal y homelab.

# 25. Pruebas de aceptación

## A. Conectividad

- La aplicación conecta al HP.
- Autentica mediante Digest.
- Detecta Intel AMT 11.8.
- Recupera capacidades.
- Muestra errores reales.

## B. Energía

- Enciende el HP.
- Detecta su estado.
- Reinicia.
- Apaga.
- Maneja estados desconocidos.
- No envía operaciones incompatibles simultáneamente.

## C. BIOS

- Configura arranque BIOS.
- Reinicia.
- Muestra POST/BIOS por KVM.
- Envía F10.
- Permite navegar.
- Limpia opciones de arranque pendientes cuando sea necesario.

## D. KVM

- Funciona sin sistema operativo.
- Utiliza la redirección nativa Intel AMT.
- Envía teclado.
- Envía ratón.
- Soporta pantalla completa.
- Reconecta.
- No expone el servicio directamente al navegador.

## E. Multi-PC

- Se registran cinco equipos con credenciales distintas.
- Todos aparecen en el dashboard.
- Se consultan estados independientemente.
- Se abren cuatro KVM simultáneos.
- El control de teclado afecta únicamente al seleccionado.
- Reiniciar un equipo no interrumpe los demás.
- La desconexión de un dispositivo no afecta al resto.

Las pruebas que requieran varios ordenadores físicos deben quedar identificadas como pendientes hasta disponer del hardware.

## F. Operaciones masivas

- Se seleccionan varios dispositivos.
- Se ejecuta encendido masivo.
- Cada operación se registra.
- Los errores son independientes.
- La interfaz muestra el resultado individual.

## G. Seguridad

- No se permite acceso anónimo.
- Los WebSockets están protegidos.
- Las sesiones caducan.
- Las contraseñas se cifran o hashean según corresponda.
- No se registran secretos.
- No se permiten destinos fuera de las redes autorizadas.

## H. USB-R

- Se sube una ISO.
- Se establece una sesión USB-R.
- Se identifica el medio virtual cuando el firmware lo permite.
- Se arranca una imagen compatible.
- El montaje persiste durante su utilización.
- Se desmonta correctamente.

# 26. Criterios de calidad

El código debe:

- Compilar sin errores.
- Superar cargo fmt.
- Superar cargo clippy.
- Incluir tests unitarios.
- Incluir tests de integración.
- Evitar bloqueos de Tokio.
- Tener manejo explícito de errores.
- No registrar secretos.
- Utilizar módulos y tipos bien definidos.
- Evitar duplicación innecesaria.
- Documentar decisiones de protocolo.
- Mantener una arquitectura modular.

Los errores de protocolo deben ser interpretables y no limitarse a mensajes genéricos.

No utilizar mocks en los caminos de producción.

Los tests podrán utilizar fixtures y servidores simulados, pero deben distinguirse de la validación sobre hardware real.

# 27. Referencias de código abierto

Consultar como referencias técnicas:

**MeshCentral**  
https://github.com/Ylianst/MeshCentral

Implementación madura de Intel AMT, KVM, SOL y redirección.

**MeshManager**  
https://github.com/emaspa/MeshManager

Referencia de arquitectura y funcionalidades para gestión remota.

**Intel Device Management Toolkit**  
https://github.com/device-management-toolkit/console

Implementación de referencia Intel.

**Go WS-Man Messages**  
https://github.com/device-management-toolkit/go-wsman-messages

Modelos y mensajes WS-Man.

**noVNC**  
https://github.com/novnc/noVNC

Cliente RFB para navegador.

**MeshCommander**

Referencia de comportamiento para redirección Intel AMT, SOL y almacenamiento.

Consultar también la documentación oficial de Intel AMT para validar la compatibilidad con el firmware específico.

El código de referencia no debe copiarse sin verificar su licencia y obligaciones.

# 28. Funcionalidades futuras

Una vez completada la versión inicial:

- Soporte completo de TLS para Intel AMT.
- Certificados personalizados.
- Capturas de KVM.
- Grabación de sesiones.
- Programación de encendido.
- Alarm clock de Intel AMT.
- Notificaciones.
- Descubrimiento de dispositivos LAN.
- Exportación e importación de configuraciones.
- Backup cifrado.
- Usuarios y roles adicionales.
- API tokens.
- Integración con otros sistemas de homelab.
- Perfiles de arranque.
- Automatización programada de operaciones.
- Control de ancho de banda por sesión.

Estas funcionalidades no deben retrasar el MVP.

# 29. Instrucciones de ejecución para el agente desarrollador

Implementa esta especificación mediante entregas funcionales e incrementales.

Prioridades:

1. Verificar los protocolos y capacidades reales de Intel AMT 11.8.
2. Construir un cliente WS-Man fiable.
3. Conseguir KVM nativo funcional.
4. Implementar arranque directo a BIOS.
5. Crear la interfaz y persistencia multi-PC.
6. Añadir KVM simultáneo.
7. Añadir operaciones masivas.
8. Incorporar USB-R y SOL.
9. Completar seguridad, pruebas y despliegue.

En cada etapa:

- Consultar las implementaciones y documentación de referencia.
- Desarrollar funcionalidad real.
- Añadir tests.
- Compilar el proyecto.
- Verificar los errores.
- Documentar las limitaciones.
- No declarar una funcionalidad terminada sin la validación correspondiente.

No sacrificar compatibilidad de protocolo por velocidad de implementación.

El producto debe conservar su arquitectura Rust y ser lo suficientemente eficiente para ejecutarse en un mini PC Linux.

**El MVP se considerará funcional cuando pueda gestionar múltiples dispositivos, controlar su energía, establecer conexiones KVM independientes y permitir entrar en la BIOS del HP EliteDesk 800 G3 Mini desde el navegador sin monitor ni teclado.**

La validación de hardware solo podrá declararse superada cuando se hayan realizado las pruebas reales en la red del usuario.

---

# Resultado esperado

Una plataforma web privada, rápida, extensible y autoalojada para administrar un conjunto de ordenadores Intel AMT desde cualquier dispositivo autorizado en Tailscale.

El producto final debe permitir encender varios PCs, observar sus pantallas en mosaico, acceder individualmente a sus BIOS, cambiar opciones de arranque, reiniciar equipos y gestionar medios de instalación compatibles, todo desde una única interfaz web.