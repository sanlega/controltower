# Protocolos Intel AMT

Notas de implementación verificadas contra un HP EliteDesk 800 G3 (AMT 11.8.50, ACM). Referencia: MeshCommander/MeshCentral (`amt-redir-ws`, `amt-desktop`, `amt-ider-ws`, `amt-terminal`).

## WS-Man (16992 HTTP / 16993 TLS)

- SOAP sobre HTTP con Digest (implementación propia en `amt/digest.rs`): se reutiliza el nonce con `nc` creciente y se reintenta una vez ante 401.
- Operaciones: Get, Enumerate+Pull, Put, Invoke. Prefijos de recurso: `CIM_` (DMTF), `AMT_`, `IPS_` (Intel).
- Un 200 puede llevar un SOAP Fault o `ReturnValue != 0`: se trata como error con código interpretable.
- `PositionToFirstRecord` del log de eventos devuelve `ReturnValue = 2` cuando el log está vacío: no es error.

## Energía

`CIM_PowerManagementService.RequestPowerStateChange` con `PowerState` 2 (on), 8 (off), 10 (reset), 5 (power cycle), 12 (graceful off), 14 (graceful reset). Se valida contra `AvailableRequestedPowerStates` y un vigilante en segundo plano confirma el estado final.

## Arranque

1. `Put AMT_BootSettingData` (sin campos de solo lectura): `BIOSSetup`, `UseIDER`, `IDERBootDevice` (1 CD, 0 disquete)…
   - `UseSOL` (opción `use_sol` en `POST /devices/{id}/boot` y en el montaje con arranque): redirige el texto del BIOS/arranque a la consola SOL. Por defecto `true` al arrancar en la BIOS o desde medio virtual si el equipo tiene SOL; `false` en el resto. Pedirlo sin SOL disponible devuelve error.
   - `ForcedProgressEvents` (opción `progress_events`, por defecto `false`): el BIOS registra su progreso en el registro de eventos de AMT.
   - Ambos se releen tras el `Put`; si AMT no los guardó, la operación falla. Validado en AMT 11.8 (HP EliteDesk 800 G3).
2. `CIM_BootConfigSetting.ChangeBootOrder` con la fuente (`Intel(r) AMT: Force PXE Boot`, `…Hard-drive…`, `…CD/DVD…`) o vacía.
3. `CIM_BootService.SetBootConfigRole` (Role 1; para «normal» 32768, su error se ignora).
4. Verificación leyendo de nuevo, y reset/encendido.

«Normal» solo limpia el override: no reinicia.

## Redirección (16994 / 16995 TLS)

| Mensaje | Bytes |
|---|---|
| StartRedirectionSession | `10 01 00 00 "KVMR"` (KVM) · `10 00 00 00 "SOL "` · `10 00 00 00 "IDER"` |
| Reply | `11 status …` (13 + oemlen) |
| Auth query | `13 00 00 00 00 …` → `14` con tipos disponibles |
| Digest (tipo 4) | authuri `/RedirectionService`, nc `00000002`, qop |
| Auth OK | `14 00 …` |

### KVM

Tras autenticar: `40` + 7 ceros → `41` (8 bytes) y a partir de ahí RFB crudo (`RFB 004.000`, seguridad 1/128). Codificaciones de AMT: Raw (0), RLE Intel (16, cada rect lleva longitud u32), DesktopSize (-223), canal de datos KVM (1092). Comportamientos observados:

- Cliente a 32 bpp → AMT cierra. Hay que trabajar a 16 bpp (RGB565) u 8 bpp.
- Solo debe haber una `FramebufferUpdateRequest` pendiente.
- **Sin monitor conectado** la iGPU no genera imagen: AMT envía un 800×600 negro y corta la sesión a los ~28 s. Reproducible con `examples/kvmloop.rs`. Solución: monitor o emulador HDMI/DisplayPort.

### SOL

`20` (ajustes) → `21` (23 bytes) → `27` ack. Datos: salida `28`, entrada `2A`; keepalive `2B`.

### IDE-R (USB-R en AMT 11)

`OPEN_SESSION 40` → `41`; habilitación del dispositivo `48` (tipo 3: reboot `09`, graceful `11`, ahora `19`); comandos SCSI `50` → respuestas `51/54`. CD de solo lectura (sectores 2048) o disco extraíble (512). Niveles mostrados en la UI: 1) redirección establecida, 2) dispositivo habilitado por el firmware, 3) el equipo está leyendo.
