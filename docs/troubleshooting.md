# Resolución de problemas

| Síntoma | Causa probable | Qué hacer |
|---|---|---|
| «Credenciales incorrectas» | Usuario/contraseña AMT | Edita el equipo; la contraseña vacía conserva la actual |
| «Tiempo agotado» / «AMT sin conexión» | Equipo sin corriente, red, firewall | Ping a la IP; comprueba 16992 desde el host Docker |
| «fuera de las redes permitidas» | IP fuera de `AMT_ALLOWED_CIDRS` | Amplía la variable y reinicia |
| KVM: «KVM desactivado» | KVM deshabilitado en AMT | Ficha del equipo → «Activar KVM y redirección» |
| KVM negro 800×600 y se corta a ~30 s | **El equipo no tiene monitor**: la iGPU no genera imagen | Conecta un monitor o un emulador HDMI/DisplayPort (dummy plug) |
| KVM: «Ocupado» | AMT admite una sola sesión KVM por equipo | «Tomar el control» cierra la otra sesión |
| SOL conecta pero no muestra nada | Ni la BIOS ni el SO escriben en el puerto serie | Activa la redirección de consola serie en la BIOS o un `getty` en el SO |
| En la consola SOL de la BIOS, F10 o ESC te sacan del menú (acabas en «Start PXE over IPv6») | La BIOS lee las teclas F en formato SCO-ANSI y el `ESC` suelto como «Back/Exit» | Con la consola en modo BIOS (se activa sola al detectar CP437) las teclas F se traducen; evita ESC salvo para volver atrás |
| La BIOS por SOL va muy lenta (~0,75 s por tecla) | Límite del HP: cada tecla repinta la pantalla entera (2.112 bytes) y el puerto serie virtual saca ~3 KB/s. Medido igual con `TxTimeout` de 100 y de 10 ms, así que no depende de la sesión SOL. Con «SOL Terminal Emulation Mode» = VT100 en la BIOS tampoco mejora (mismos 2.112 bytes y ~750 ms) y además dejan de funcionar las teclas F; déjalo en ANSI. No se pierden teclas: se procesan en cola | Pulsa las teclas seguidas y espera a que se pongan al día; para trabajar fluido en la BIOS usa KVM (con monitor o dummy) |
| SOL en negro tras arrancar en la BIOS | El BIOS solo dibuja el menú una vez y no lo repite | Pulsa una flecha para que lo redibuje; arranca en la BIOS con la opción SOL marcada (`UseSOL`) |
| «ya hay otra abierta de este tipo» (estado 2) | AMT solo admite una sesión SOL: otra pestaña, otro servidor o MeshCommander la tiene | Ciérrala o espera a que caduque |
| Medio virtual: nivel 3 nunca se activa | El equipo no está leyendo del dispositivo | Usa «Arrancar desde este medio» o selecciónalo en el menú de arranque |
| Subida de ISO: «Un proxy rechazó la petición por tamaño (HTTP 413)» | Un proxy o túnel delante de la app limita el cuerpo de cada petición por debajo del trozo (50 MB) | Sube el límite del proxy por encima de 64 MB (Cloudflare Tunnel admite 100 MB, así que basta) |
| Subida de ISO cortada a medias | Red o túnel caído | Elige el mismo archivo otra vez: se reanuda desde el último trozo confirmado (las subidas sin terminar se borran a las 48 h) |
| Arranque a BIOS no entra | Override no aplicado por el firmware | Mira la auditoría (`boot.*`) y repite; algunos firmwares requieren apagado completo |
| Live ISO por IDE-R entra en «emergency mode» («Timed out starting DRM module load target») | El driver gráfico se carga desde el CD virtual, que es lento (~1 MB/s), y vence el timeout de systemd | En la shell: `systemctl cancel; modprobe i915; systemctl isolate graphical.target` (o instala y arranca desde disco) |
| PXE: el equipo no recibe nada («PXE-E16 No offer received» o salta al disco) | PXE desactivado, sin asignación para su MAC, servicio `amt-pxe` parado o sin red del host, otro servidor PXE | *Arranque en red*: el aviso rojo dice si `amt-pxe` no corre o no está en la LAN; en el Registro, si no aparece la oferta, revisa que los listeners estén «ok» y que la MAC asignada sea la de la NIC que arranca |
| PXE: iPXE carga pero falla el kernel o la imagen | IP del servidor mal detectada, firewall del host en 8081, Secure Boot | Fija la IP de la LAN en *Arranque en red*; abre TCP 8081 en el host; desactiva Secure Boot |
| PXE: Ubuntu se queda sin memoria al arrancar | casper descarga el ISO entero a RAM | Hace falta RAM > tamaño del ISO + 2 GB |

Los motivos de cierre de KVM/SOL aparecen en la consola y en «Eventos y auditoría» (`kvm.session.end`).

## Validación con hardware

Solo en la LAN del usuario, nunca en CI. Herramientas (`backend/examples/`):

```sh
# Descubrimiento, capacidades y (con `enable`) activación de KVM/redirección
AMT_HOST=192.168.1.105 AMT_PASSWORD=... cargo run --example probe -- [enable] [kvm]
# Volcar una clase WS-Man
ENUM=CIM_KVMRedirectionSAP AMT_HOST=... AMT_PASSWORD=... cargo run --example probe
# Sesión KVM directa contra AMT (sin navegador ni puente) con registro de mensajes
AMT_HOST=... AMT_PASSWORD=... SECS=40 ENC=0,-223 KEEPALIVE=1 MOUSE=1 cargo run --example kvmloop
```

Pasa la contraseña por variable de entorno; no la escribas en ficheros del repo.

### Resultados (HP EliteDesk 800 G3 Mini, AMT 11.8.50, ACM, 2026-12-16)

| Prueba | Resultado |
|---|---|
| Conexión WS-Man Digest, capacidades, estado | ✅ |
| Activar KVM y listener de redirección | ✅ (estaban desactivados) |
| Inventario (modelo, serie, BIOS, CPU, RAM, MAC, disco) | ✅ |
| Log de eventos AMT (vacío) | ✅ |
| Reset con confirmación de estado final | ✅ |
| Arranque a BIOS (override verificado + reset) | ✅ aceptado y verificado en AMT; la imagen no se pudo ver (sin monitor) |
| KVM: autenticación, RFB, primer frame en < 1 s, puente a noVNC | ✅ |
| KVM con imagen real | ✅ con emulador HDMI («dummy plug»): 1920×1080, teclado y texto pegado. Sin pantalla, AMT envía negro y corta a ~28 s |
| SOL: sesión abierta y estable | ✅ (sin datos: el puerto serie no se usa) |
| SOL: BIOS de HP (Startup Menu y BIOS Setup) con `UseSOL` | ✅ ANSI/CP437 en 80×25; flechas, Enter y teclas F (SCO: F1 = `ESC[M` … F10 = `ESC[V`, traducidas por la consola en modo BIOS) |
| IDE-R: arranque desde ISO (CachyOS live, UEFI) | ✅ (2026-12-17) hasta el escritorio por KVM. Hacía falta responder CHECK CONDITION (no «correcto») cuando no hay medio: si no, la BIOS de HP cree que hay disquete y se cuelga antes de mirar el CD. Y enviar heartbeat: AMT cierra la sesión tras ~60 s sin tráfico. Velocidad ~0,7 MB/s vía Tailscale; arranques gráficos pueden caer en «emergency mode» por el timeout de carga del driver DRM (ver tabla de arriba) |
