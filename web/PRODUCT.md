# Lomus Website — Product Context (`web/`)

This is the thin website-scoped product brief for `web/`.
For shipped Lomus product capabilities, architecture, and canonical domain terminology, defer to the repo root:

- [`../PRODUCT.md`](../PRODUCT.md) — product capabilities and platform scope (single source of truth)
- [`../GLOSSARY.md`](../GLOSSARY.md) — canonical domain terminology (`seq <n>`, `Track`, `Playlist`, `Device`, `Seed Reconciliation`; never `Catalog rev`)
- [`../docs/adr/0011-website-tech-and-motion-stack.md`](../docs/adr/0011-website-tech-and-motion-stack.md) — locked tech stack, motion runtime, and performance budgets

## Audience

- **Open-source evaluators** deciding whether Lomus fits their lossless/bit-exact multi-device music library workflow.
- **Self-hosters** deploying the backend (`Render Free` / Postgres + `R2` ack-gated staging) and pairing devices over LAN P2P.
- **Contributors** reading CLI reference, sync invariants, and ADRs.

## Surfaces

- **Showcase (`/`)** — flagship single-page _Persuade / Experience_ surface with quiet editorial motion, real `.lomus-dev/` Desktop TUI plates, and two cobalt bands.
- **Docs (`/docs`)** — _Read_ surface powered by Astro Starlight (Pagefind WASM search, Expressive Code AA syntax themes, zero `/` motion/Lenis/canvas runtime).

## Positioning & Guardrails

- **$0/month static-first** hosting on Cloudflare Workers Static Assets.
- Open-source showcase + docs only: **no** fake SaaS pricing, **no** fake waitlists, **no** fake social tiles, and **no** unshipped feature claims.
- Label Android companion honestly as **`Planned`** (upper bands / CLI context only; never fabricate Android screenshots).
- Verified technical facts: `MIT` (`Cargo.toml`); `FLAC STREAMINFO MD5` (decoded PCM `SHA-256` fallback) + container-stripped `SHA-256` (not BLAKE3); LAN P2P via TLS-pinned HTTP/1.1 `rustls` + `hyper` + `mdns-sd` + `Range` resume (not QUIC/HTTP/3); Linux `x86_64-unknown-linux-musl` + Windows `x86_64-pc-windows-msvc` releases only.
- Canonical tagline: `"Your music, bit-exact across every device."`
