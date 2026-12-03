# Hybrid Trigger-First Sync Topology

Lomus v1 separates **Catalog** coordination from audio blob transport: a lightweight $0/month hosted control plane (**Koyeb Free** + **Neon Free Postgres** or **Turso Free**) holds the authoritative **Catalog**, while 30–150 MB **Track** files move via **LocalSend-style LAN P2P** (mDNS/DNS-SD discovery + direct HTTPS with `Range` resume and control-plane-verified TLS fingerprints) when **Devices** are online together, falling back to **Cloudflare R2 Free** transient staging (with automatic delete-after-delivery) when a target **Device** is offline. All **Devices** run pure trigger-first sync sessions (no 24/7 background daemons) with a user-selectable **Sync Mode** (**Auto**, **Local-Only**, or **Cloud-Only**) and optional Tailscale Free fallback for remote P2P.

## Considered Options

- **Pure P2P / always-on Tailscale mesh**: Fails on Android due to single-`VpnService` exclusivity, 24/7 battery drain, and inability to deliver changes when the source **Device** is offline.
- **Serverless Catalog in cloud storage**: Eliminates hosted API cold starts, but complicates atomic multi-**Device** **Catalog** updates, staging cleanup, and LAN TLS fingerprint exchange.
- **Google Drive (`drive.file`) staging**: Avoids R2's credit-card-on-file requirement, but requires OAuth "In Production" / Workspace setup to avoid 7-day token expiry and lacks R2's native S3 presigned URL simplicity.
