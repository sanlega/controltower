# AGENTS.md — AMT Control

Self-hosted web app to manage Intel AMT machines (power, boot, KVM, SOL, USB-R) from the browser.
Rust (Axum/Tokio/SQLx-SQLite) backend serves a React SPA. Spec: `docs/spec.md`.

## Layout
- `backend/` — Rust crate `amt-control` (lib + bin).
  - `src/amt/` WS-Man client (`wsman.rs`, in-house Digest in `digest.rs`, XML tree in `xml.rs`), power, boot, capabilities/KVM enable, inventory, events.
  - `src/redirection/` AMT redirection protocol (`protocol.rs`), KVM RFB bridge (`kvm.rs`, `rfb.rs`, `keymap.rs`), SOL (`sol.rs`), USB-R/IDE-R (`ider.rs`).
  - `src/mcp.rs` MCP server at `POST /mcp` (API token auth; each tool = one REST call).
  - `src/api/` routes; `src/devices/` CRUD + ops; `src/auth/`, `src/security/`, `src/sessions/`, `src/bulk/`, `src/media/`, `src/monitoring/`, `src/audit/`.
  - `migrations/` versioned SQLite migrations (never edit an applied one; add a new file).
  - `examples/probe.rs`, `examples/kvmloop.rs` — manual probes against real hardware (not tests).
  - `tests/api.rs` — integration tests: runs the real binary on a temp DB (no hardware).
- `frontend/` — Vite + React + TS + Tailwind; built into `frontend/dist`, served by the backend (`STATIC_DIR`).
- `docs/` — architecture, protocols, deployment, troubleshooting, compatibility.
- `Dockerfile`, `docker-compose.yml` — single image (node build → rust release → debian-slim, non-root, `/data`).

## Verify
Run all of these before saying a change is done:

```sh
cd backend && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd frontend && npm run typecheck && npm run build && npm test
```

Hardware checks (only on the user's LAN, never in CI): see `docs/troubleshooting.md` → "Validación con hardware".

## Rules
- Never put secrets in code, logs, JSON responses, URLs or committed files. AMT passwords are AES-256-GCM encrypted (`security::Crypto`, AAD = device id); admin passwords are Argon2id.
- Every AMT connection goes through `NetPolicy::resolve` (allowed CIDRs + ports) at connect time.
- HTTP 200 from AMT is not success: check SOAP faults and `ReturnValue` (`WsmanClient::invoke` does).
- AMT KVM only serves 8/16 bpp; it drops the connection on a 32 bpp SetPixelFormat. The bridge converts — do not forward the browser's SetPixelFormat upstream.
- No mocks in production paths. Tests may use fixtures; real-hardware validation is documented separately.
- UI is localized (en/es): write user-facing text in Spanish inside `t('…')` (`frontend/src/lib/i18n.ts`) and add the English entry to `frontend/src/lib/i18n.en.ts` (a test enforces it). English for code and comments.
- Commit and push to `master` after each big change.
