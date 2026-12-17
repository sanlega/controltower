# Compatibilidad

| Elemento | Estado |
|---|---|
| Intel AMT 11.x (HP EliteDesk 800 G3) | Probado en hardware (ver troubleshooting.md) |
| AMT 6–10, 12–16 | Mismo protocolo; sin probar |
| Provisión ACM | Probado (sin consentimiento de usuario) |
| Provisión CCM | Debería funcionar para energía/inventario; KVM pedirá consentimiento de usuario (código en pantalla), no implementado en la UI |
| TLS en WS-Man (16993) | Implementado (certificados autofirmados aceptados); sin probar |
| TLS en redirección (16995: KVM/SOL/IDE-R) | Implementado: con «Usar TLS» en el equipo, KVM (puerto Intel), SOL e IDE-R van por TLS (rustls, TLS 1.2/1.3). Certificado autofirmado aceptado sin fijar huella (igual que WS-Man). Probado contra un servidor TLS local; **sin probar con AMT**: requiere TLS configurado en AMT, y rustls solo negocia suites ECDHE (si el firmware solo ofrece RSA estático, el handshake falla con «TLS con AMT falló») |
| KVM por puerto 5900 (RFB estándar) | Implementado como transporte `rfb` con contraseña RFB; sin probar |
| Profundidad de color KVM | AMT: 16 bpp nativo; navegador: 32 bpp convertido por el puente |
| USB-R | Implementado como IDE-R (AMT 11 no tiene USB-R nativo); CD (`.iso`) y disco extraíble (`.img`) |
| Navegadores | Chromium/Edge/Firefox recientes (noVNC 1.7, xterm 6) |

Limitación de hardware conocida: sin monitor (o emulador HDMI/DP) conectado, la imagen KVM es negra y AMT corta la sesión.
