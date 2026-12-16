<p align="center">
  <img src="docs/assets/brand/banner.png" alt="AMT Control — Intel AMT remote management from your browser" width="100%">
</p>

<p align="center">
  <b>English</b> · <a href="README.es.md">Español</a>
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/backend-Rust%20%C2%B7%20Axum-orange">
  <img alt="React" src="https://img.shields.io/badge/frontend-React%2019%20%C2%B7%20Vite-22d3ee">
  <img alt="SQLite" src="https://img.shields.io/badge/storage-SQLite-0ea5e9">
  <img alt="Docker" src="https://img.shields.io/badge/deploy-single%20container-34d399">
  <img alt="License" src="https://img.shields.io/badge/license-MIT-8a9aab">
</p>

**AMT Control** is a self-hosted web app for managing Intel AMT machines from the browser. It covers power and boot control, remote KVM (also in a multi-machine grid), Serial-over-LAN, virtual media (IDE-R/USB-R), hardware inventory, bulk operations and a full audit trail. It needs no vendor console and no browser plugins, and ships as one small container.

It is built for homelabs, classrooms and small fleets, and is meant to be reached over a private network such as Tailscale, never the public Internet.

<p align="center">
  <img src="docs/assets/screenshots/dashboard.png" alt="Fleet dashboard" width="100%">
</p>

## Features

| | |
|---|---|
| **Fleet dashboard** | Live AMT and power state, latency, groups, tags, search and filters. Card or table view, with live updates over WebSocket. |
| **Power control** | On, off, reset, power cycle, graceful shutdown and restart. Destructive actions require confirmation, and the final state is checked after each one. |
| **Boot control** | One-shot boot to BIOS/UEFI setup, PXE, local disk, CD/DVD or virtual media. |
| **Remote KVM** | Browser console based on noVNC, with Ctrl+Alt+Del and special keys, scaling and full screen. |
| **Multi-KVM** | Watch several live consoles at once in a grid, per group or picked by hand. |
| **Serial-over-LAN** | xterm.js terminal on AMT SOL, for BIOS consoles, bootloaders and Linux `getty`. |
| **Virtual media** | Upload ISO/IMG images and mount them on a machine through IDE-R/USB-R, then boot from them. |
| **Inventory** | Model, serial, CPU, memory, BIOS, NICs and disks read from AMT, plus CSV export. |
| **Bulk operations** | Run power, boot, status or inventory jobs on every machine or one group, and see results per machine. |
| **Events and audit** | Firmware event log, plus an audit trail of every user action with filters. |
| **Bilingual UI** | English and Spanish. Switch the language from the sidebar. |

## Screenshots

These are real captures of the app running against an HP EliteDesk 800 G3 Mini (AMT 11.8). The other machines are demo entries. Serial numbers and MACs are redacted.

| Device detail | Bulk power and boot |
|---|---|
| <img src="docs/assets/screenshots/device-detail.png" alt="Device detail"> | <img src="docs/assets/screenshots/bulk.png" alt="Bulk operations"> |
| **Events and audit** | |
| <img src="docs/assets/screenshots/audit.png" alt="Audit log"> | |

### Concept mockups

The images below are **design mockups** with fictional data, made to show the intended experience of the remote-console features. They are not screenshots.

| Multi-KVM grid | KVM in BIOS setup |
|---|---|
| <img src="docs/assets/mockups/en/multi-kvm.png" alt="Multi-KVM mockup"> | <img src="docs/assets/mockups/en/kvm-bios.png" alt="KVM BIOS mockup"> |

## Quick start

You need Docker with Compose, and one or more machines with Intel AMT provisioned and reachable from the Docker host.

```sh
git clone https://github.com/sanlega/controltower.git && cd controltower
cp .env.example .env
# Edit .env: set ADMIN_PASSWORD, ENCRYPTION_KEY (openssl rand -base64 32),
# AMT_ALLOWED_CIDRS and, optionally, the first machine (AMT_DEFAULT_*).
docker compose up -d --build
```

The app listens on `127.0.0.1:8080`. To publish it privately on your tailnet:

```sh
tailscale serve --bg --https=443 http://127.0.0.1:8080
```

[docs/deployment.md](docs/deployment.md) covers Dokploy, backups and upgrades.

## Architecture

```text
Browser (React SPA, noVNC, xterm.js)
   │  HTTPS + WebSocket (cookie session + CSRF)
   ▼
amt-control (Rust · Axum · Tokio · SQLite)
   ├─ WS-Man client (in-house Digest)   ──► AMT :16992/16993  power · boot · inventory · events
   └─ Redirection protocol bridge       ──► AMT :16994        KVM (RFB) · SOL · IDE-R
```

The KVM bridge terminates RFB on both sides. Upstream it speaks AMT's native 16 bpp format. Downstream it serves noVNC 32 bpp ZRLE, so browsers never send AMT a pixel format it would reject. Details are in [docs/architecture.md](docs/architecture.md) and [docs/amt-protocols.md](docs/amt-protocols.md).

## Security

- There is no anonymous access. Sessions use HttpOnly, SameSite=Strict cookies and every change requires a CSRF token.
- AMT passwords are encrypted with AES-256-GCM, bound to the device id. The admin password is hashed with Argon2id. Secrets never appear in API responses, logs or URLs.
- AMT destinations are limited to the CIDRs and ports you allow. The check runs when a device is saved and again at connect time, after DNS resolution.
- Every action is recorded in the audit log.
- The container runs as a non-root user on a read-only filesystem, with `no-new-privileges`.
- **Do not expose AMT Control to the Internet.** Keep it behind Tailscale or another private network.

## Hardware compatibility

Validated on an **HP EliteDesk 800 G3 Mini, AMT 11.8.50, ACM**. The following work: WS-Man, power, boot-to-BIOS, inventory, events, the KVM handshake and bridge, SOL, and IDE-R up to device level. A real KVM picture is still pending, because the test machine runs headless: AMT only sends video when a display, or an HDMI/DP dummy plug, is attached. See [docs/compatibility.md](docs/compatibility.md) and [docs/troubleshooting.md](docs/troubleshooting.md).

## Development

```sh
cd backend && cargo run                       # reads config from the environment (see .env.example)
cd frontend && npm install && npm run dev     # proxies /api to the backend
```

Run the full check before sending changes:

```sh
cd backend && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd frontend && npm run typecheck && npm run build && npm test
```

To add UI text, write it in Spanish inside `t('…')` and add the English entry to `frontend/src/lib/i18n.en.ts`. A test fails if an entry is missing.

## Documentation

> The in-depth docs are currently written in Spanish.

- [Architecture](docs/architecture.md)
- [AMT protocols](docs/amt-protocols.md)
- [Deployment: Docker, Dokploy, Tailscale](docs/deployment.md)
- [Troubleshooting and hardware validation](docs/troubleshooting.md)
- [Compatibility](docs/compatibility.md)
- [Brand guidelines](docs/assets/brand/brand.md)
- [Original specification](docs/spec.md)

## License

[MIT](LICENSE). AMT Control uses [noVNC](https://github.com/novnc/noVNC) (MPL-2.0) and [xterm.js](https://github.com/xtermjs/xterm.js) (MIT). The redirection protocol was implemented with [MeshCentral](https://github.com/Ylianst/MeshCentral) (Apache-2.0) as a reference. Intel and Intel AMT are trademarks of Intel Corporation. This project is not affiliated with Intel.
