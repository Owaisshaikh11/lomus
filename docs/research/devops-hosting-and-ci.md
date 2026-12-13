# DevOps, Hosting & CI/CD Research Report (December 2026)

> **Scope:** Primary-source evaluation of free and hobbyist-tier backend compute, managed PostgreSQL, S3-compatible object storage, and GitHub Actions CI/CD patterns for `lomus` (Rust Axum HTTP + WebSocket/long-lived-connection server `lomus-server`, SQLx + Postgres, S3-compatible blob/cache storage, and future Kotlin/Android client).  
> **Note on Sources:** All limits, pricing, and policies below reflect official provider pricing pages and documentation as of December 2026.

---

## 1. Backend Compute Hosting (Free / Hobbyist Tier Alternatives to Koyeb)

A compiled Rust Axum server (`lomus-server`) typically consumes **~15–50 MB of RAM** at rest/light load, meaning memory limits of 256–512 MB are ample. The primary constraint for `lomus-server` is **idle sleep / scale-to-zero behavior**: aggressive inactivity timeouts drop long-lived WebSocket connections and introduce cold-start latency.

### 1.1 Koyeb Status Verification
- **Free Tier Status:** Koyeb **has not completely removed** its free tier, but it **removed card-free sign-up**. New accounts must provide a credit card for fraud/abuse verification (triggering a temporary **$29 pre-authorization hold** that is immediately canceled). ([Koyeb](https://www.koyeb.com))
- **Free Web Service Limits:** 1 free instance per organization (**512 MB RAM**, **0.1 vCPU**, **2–2.5 GB SSD**), restricted to **Frankfurt** or **Washington, D.C.** regions. ([Koyeb](https://www.koyeb.com))
- **Sleep / Scale-to-Zero:** Automatically scales to zero ("deep sleep") after **1 hour of inactivity** (no traffic, active WebSockets, or deployments). Scale-to-zero cannot be disabled or customized on the free instance; wake-up takes **1–5 seconds**. ([Koyeb](https://www.koyeb.com))
- **Restrictions & Paid Jump:** No worker services, no persistent storage volumes, and paid plans jump to **Pro ($29/mo + compute, includes $10 compute credit)** for team/production features, alongside a strategic pivot toward GPU/AI workloads following Mistral AI's acquisition. ([Koyeb](https://www.koyeb.com))

### 1.2 Compute Provider Comparison

| Provider | Price / Tier | RAM & CPU | Idle / Sleep Behavior | WebSockets & Custom Domains | Docker / Dockerfile | Credit Card Required? |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Koyeb** | $0/mo (1 Free Instance) | 512 MB RAM, 0.1 vCPU, 2 GB SSD | Sleeps after **1 hr** idle (1–5s cold start; cannot disable) | WebSockets supported (keepalive prevents sleep); custom domains on Pro ($29/mo) | Yes | **Yes** ($29 temp hold) |
| **Render** | $0/mo (Free Web Service) | 512 MB RAM, ~0.1 CPU, ephemeral FS | Spins down after **15 min** idle (**30–60s** cold start); **750 hrs/mo** pool | `wss://` WebSockets supported (no max duration, needs keepalive); **free custom domains + TLS** | Yes (`PORT` env, default `10000`) | **No** |
| **Railway** | Trial: $5 (30d); Free: $1/mo credit; Hobby: **$5/mo** floor | Free: max 0.5 GB RAM, 3 services; Hobby: 48 GB RAM/48 vCPU max | Free: sleeps after **5–10 min** outbound idle; Hobby: **24/7 always-on** (sleep optional) | WebSockets supported; Hobby includes 2 custom domains | Yes | Trial/Free: **No**; Hobby: **Yes** |
| **Fly.io** | Free Plan ($5/mo usage allowance w/ card); Legacy Hobby grandfathered | Up to 3 non-performance Machines, 5 GB/volume | No-card trial: $1 credit (7d), auto-stops after **5 min**; w/ card: configurable auto-stop/start | WebSockets supported; 10 free single-hostname SSL certs | Yes | **Yes** for $5/mo allowance (converts to PAYG if >$5) |
| **Back4app Containers** | $0/mo (Free Plan) | **256 MB RAM**, 0.25 shared CPU, 100 GB/mo transfer | **Does NOT sleep** when idle | WebSockets & custom domains supported | Yes | **No** |
| **Northflank** | $0/mo (Sandbox Free Tier) | Up to **2 services**, 2 jobs, 1 addon (~$20/mo compute equiv.) | **Does NOT sleep** | WebSockets & custom domains supported | Yes | **Yes** (mandatory at signup) |
| **Oracle Cloud (OCI)** | Always Free | **ARM Ampere A1:** up to **2 OCPUs + 12 GB RAM** 24/7 (1,500 OCPU-hrs + 9,000 GB-hrs/mo); **AMD:** 2× `E2.1.Micro` (1 vCPU, 1 GB RAM) | **Never sleeps** (full VM) | Full control (run Caddy/Nginx/Traefik for TLS + `wss://`) | Full Docker / Podman | **Yes** (verification; ARM A1 often hits "out of host capacity") |
| **Leapcell** | $0/mo (Hobby Serverless) | Shared serverless compute pool (up to 20 projects) | Scales to zero (**<250ms** cold start) | **Not suited for 24/7 WebSockets** on free serverless tier | Native Rust/Axum & container builds | Verification may require card |
| **Hugging Face Spaces** | $0/mo (CPU Basic) | 2 vCPU, 16 GB RAM | Sleeps after **48 hrs** idle (30–60s cold start) | WebSockets & custom domains (Public/Protected spaces) | **Custom Docker Spaces often require PRO ($9/mo+)** | No (for CPU Basic; Yes for PRO) |
| **Shuttle (`shuttle.dev`)** | $0/mo (Community Tier) | **0.5 GB RAM**, 0.25 vCPU, 1 project, 100 build mins/mo | Runs on **Spot Instances** (may occasionally restart) | Custom domains supported | Native Rust (`cargo shuttle`), not generic Docker | **No** |
| **Cloudflare Containers** | **No Free Tier** (requires Workers Paid **$5/mo**) | Paid includes 25 GiB-hrs RAM, 375 vCPU-mins, 200 GB-hrs disk/mo | Scales to zero; billed per 10ms active | WebSockets route via Workers + Durable Objects (keeps container awake & billing) | Yes | **Yes** ($5/mo base) |

### 1.3 Key Takeaways for `lomus-server`
- **Best Zero-Cost Always-On (No Card):** **Back4app Containers** (256 MB RAM fits a 15–50 MB Axum binary comfortably, never sleeps, 100 GB transfer). ([Back4app](https://www.back4app.com))
- **Best Zero-Cost Always-On (Card OK):** **Oracle Cloud Always Free** (2 OCPUs / 12 GB RAM ARM or 1 GB AMD VMs) or **Northflank Sandbox** (2 services + 1 DB addon, no sleep). ([Oracle](https://www.oracle.com), [Northflank](https://www.northflank.com))
- **Best $0/mo PaaS with Card-Free DX (Accepting Sleep):** **Render Free Web Service** (750 hrs/mo, 512 MB RAM, `wss://` + custom domain + Dockerfile, but **5 GB/mo** workspace egress cap and 15-min idle spin-down). ([Render](https://render.com))
- **Best Low-Cost Production Path (~$5/mo):** **Fly.io** ($5/mo allowance covers a small shared-cpu-1x 256 MB Machine 24/7) or **Railway Hobby** ($5/mo floor; note that 24/7 512 MB RAM + CPU can slightly exceed $5/mo). ([Fly.io](https://fly.io), [Railway](https://railway.com))

---

## 2. Managed Postgres Hosting (Free Tier)

| Provider | Free Storage | Compute / RAM | Idle / Expiry Behavior | Projects / Connections | Credit Card Required? |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Neon** | **1 GB/project** (20 GB total) | **100 CU-hrs/project/mo** (scales up to 2 CU / 8 GB RAM) | **Auto-suspends after 5 min** idle (few hundred ms cold start); **free forever** | Up to **100 projects**, **10 branches/project**, 5 GB egress/project | **No** |
| **Supabase** | **500 MB** DB size | Shared compute | **Pauses after 7 days** of inactivity (restorable for 1 yr; paused projects don't count toward limit) | **2 active projects** per org | **No** |
| **Aiven** | **1 GB** disk | **1 CPU, 1 GB RAM** (single-node) | Free indefinitely; may power off after prolonged inactivity (manual restart) | `max_connections = 20` | **No** |
| **CockroachDB Cloud Basic** | **10 GiB/mo** free (via $15/mo credit) | **50M Request Units (RUs)/mo** free; scales to zero | Scales to zero on idle | Postgres wire-compatible (distributed SQL) | **Yes** (for recurring $15/mo credit) |
| **Render Postgres** | **1 GB** | **256 MB RAM**, shared CPU | **Expires 30 days after creation** (updated from 90 days in May 2024) + 14-day grace period before deletion | Ephemeral/trial use only | **No** |
| **Koyeb Postgres** | **1 GB** | **5 active compute hrs/mo** | Sleeps after **5 min** idle | 1 free DB | **Yes** ($29 temp hold on account) |
| **Railway Postgres** | **0.5 GB** volume (Free); **5 GB** (Hobby $5/mo) | Free: $1/mo credit (after $5/30d trial), max 0.5 GB RAM | Free: sleeps after **5–10 min** idle; Hobby: 24/7 (~$2–5/mo for small always-on DB) | 1 project (Free); $0.05/GB external egress | Free: **No**; Hobby: **Yes** |
| **Turso** *(SQLite/libSQL)* | **5 GB** total | 500M row reads/mo, 10M row writes/mo | Always available | 100–500 databases *(Note: SQLite/libSQL, not Postgres)* | **No** |

**Recommendation for `lomus`:** **Neon** is the strongest free-forever PostgreSQL option (1 GB/project, 100 CU-hrs/mo, 10 branches for PR/staging workflows, no credit card, never expires). **Aiven** is the best choice if you need a non-serverless always-on 1 GB Postgres without auto-suspend. Avoid **Render Postgres** for anything persistent due to the **30-day hard expiration**. ([Neon](https://neon.tech), [Supabase](https://supabase.com), [Aiven](https://aiven.io), [Render](https://render.com), [Cockroach Labs](https://www.cockroachlabs.com), [Turso](https://turso.tech))

---

## 3. S3-Compatible Object Storage (Free Tier)

For `lomus` audio file / blob caching and backups:

| Provider | Free Storage | Free Egress | Free Operations | S3-Compatible? | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Cloudflare R2** | **10 GB-month** | **$0 / Unlimited** | **1M Class A** (writes/lists), **10M Class B** (reads) / mo | **Yes** | Always Free tier; beyond free tier: $0.015/GB-mo (scheduled $0.0185/GB-mo in Jan 2027), $4.50/M Class A, $0.36/M Class B. ([Cloudflare](https://www.cloudflare.com)) |
| **Backblaze B2** | **10 GB** | **3× average monthly storage** free ($0.01/GB above); **$0 via partner CDNs** (Cloudflare, Fastly, Bunny) | Free ingress | **Yes** | Always Free 10 GB; paid storage $6.95/TB-mo. ([Backblaze](https://www.backblaze.com)) |
| **Tigris** | **5 GB** Standard | **$0 / Unlimited** | **10,000 Class A**, **100,000 Class B** / mo | **Yes** | Globally distributed S3-compatible storage; zero egress fees. ([Tigris](https://www.tigrisdata.com)) |
| **Supabase Storage** | **1 GB** per project | **5 GB/mo** | Included in project | **Yes** (S3 protocol supported) | **50 MB** max single file upload on Free plan; pauses with project after 7 days idle. ([Supabase](https://supabase.com)) |
| **AWS S3** | **5 GB** Standard | Limited free tier / credit-backed | Limited GET/PUT allotment | **Native S3** | New AWS accounts receive **$100 sign-up credit + up to $100 learning credits** valid for up to **6 months** (Free Plan). ([AWS](https://aws.amazon.com)) |

**Recommendation for `lomus`:** **Cloudflare R2** (10 GB free, 10M free reads, $0 egress) is ideal for audio blob caching/streaming; **Backblaze B2** (10 GB free, $0 egress through Cloudflare CDN) is a strong backup alternative.

---

## 4. GitHub Actions CI/CD for Rust + SQLx + Postgres + S3 + Kotlin/Android

### 4.1 GitHub Actions Free Tier Minutes & Multipliers
- **Public Repositories:** **Unlimited and completely free** on standard GitHub-hosted runners. (Larger runners are always billed.) ([GitHub Docs](https://docs.github.com))
- **Private Repositories (GitHub Free):** **2,000 CI/CD minutes/month** ($12 USD equivalent) on standard Linux runners. Once exhausted, jobs are blocked until the next billing cycle unless a payment method and spending limit are configured. ([GitHub Docs](https://docs.github.com))
- **OS Minute Multipliers:** Linux = **1×** ($0.006/min), Windows = **2×** ($0.010/min), macOS = **10×** ($0.062/min). Self-hosted runners are always free. ([GitHub Docs](https://docs.github.com))
- **Cache Limit:** **10 GB** per repository.

### 4.2 Caching & Test Execution
- **`Swatinem/rust-cache@v2` vs `actions/cache`:** `Swatinem/rust-cache` wraps `actions/cache` with Cargo-aware key hashing (`Cargo.lock`, `Cargo.toml`, `rust-toolchain`) and automatically prunes transient build artifacts to avoid hitting the 10 GB repo cache limit. It is the default recommendation for single-target workflows. ([Swatinem/rust-cache](https://github.com/Swatinem/rust-cache))
- **`sccache` (`mozilla-actions/sccache-action`):** Sets `RUSTC_WRAPPER=sccache` to cache individual crate/object compilations rather than the entire `target/` directory. Best for **matrix builds** (multiple OS/targets/MSRVs) or remote S3/GCS cache backends. ([mozilla-actions/sccache-action](https://github.com/mozilla-actions/sccache-action))
- **`cargo-nextest`:** Runs each test binary in parallel, typically **2×–3× faster** than `cargo test` on multi-core CI runners. Install quickly via `taiki-e/install-action@cargo-nextest`. ([cargo-nextest](https://nexte.st))
- **Kotlin / Android (Future):** Use `gradle/actions/setup-gradle@v6` (official Gradle action) with `actions/setup-java@v4` (JDK 17, `temurin`). It automatically caches Gradle User Home, validates wrappers, and pairs with `--no-daemon --build-cache` and `echo "sdk.dir=$ANDROID_SDK_ROOT" > local.properties`. ([Gradle](https://gradle.org))

### 4.3 SQLx (`SQLX_OFFLINE=true`) & Service Containers (Postgres + S3)
- **Fast Lint / Build Jobs (`SQLX_OFFLINE=true`):** Set `SQLX_OFFLINE: "true"` in `clippy`, `check`, and Docker build jobs so SQLx reads checked-in `.sqlx/` metadata without needing a live Postgres container. ([launchbadge/sqlx](https://github.com/launchbadge/sqlx))
- **Integration Test Job (Live Postgres + S3):**
  - **Postgres (`postgres:16-alpine` or `postgres:15-alpine`):** Define under `services:` with `ports: [5432:5432]` and a `--health-cmd "pg_isready -U ... -d ..."` health check so steps wait until Postgres accepts connections. Run `sqlx migrate run` and `cargo sqlx prepare --workspace --check` to catch stale `.sqlx/` metadata in PRs. ([launchbadge/sqlx](https://github.com/launchbadge/sqlx))
  - **S3 (`minio/minio:latest` or RustFS):** Define under `services:` on port `9000` with `--health-cmd "curl --silent --fail http://localhost:9000/minio/health/live || exit 1"` (or equivalent RustFS health check) and set `AWS_FORCE_PATH_STYLE=true` + `S3_ENDPOINT=http://localhost:9000`.

### 4.4 Rust Lint, Security, Coverage & Binary Optimization Tooling
- **Formatting & Lints:** `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
- **Dependency & Security:**
  - `cargo-deny` (`EmbarkStudios/cargo-deny-action@v2`): Enforces `deny.toml` rules for **advisories** (RustSec), **licenses**, **bans** (duplicate/disallowed crates), and **sources**. ([EmbarkStudios/cargo-deny](https://github.com/EmbarkStudios/cargo-deny))
  - `cargo-audit`: Standalone RustSec lockfile vulnerability scanner (useful for dedicated security JSON reports). ([RustSec](https://github.com/rustsec/rustsec))
- **Unused Dependencies & Workspace Compile Speed:**
  - `cargo-machete`: Fast, stable-compatible unused dependency detector (unlike `cargo-udeps`, which requires nightly). ([cargo-machete](https://github.com/bnjbvr/cargo-machete))
  - `cargo-hakari` (`cargo hakari --check`): Keeps workspace-hack feature unification in sync for multi-crate workspaces.
- **Code Coverage:** `cargo-llvm-cov` (`taiki-e/install-action@cargo-llvm-cov` + `llvm-tools-preview` component) for accurate LLVM source-based LCOV/JSON coverage (cross-platform, unlike Linux-only `cargo-tarpaulin`). ([taiki-e/cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov))
- **Release Binary Size / LTO (`Cargo.toml` `[profile.release]`):**
  - `lto = true` (or `"thin"` for faster builds / lower RAM), `codegen-units = 1`, `strip = true`, `panic = "abort"`, and `opt-level = "s"` / `"z"` (if prioritizing binary size over max throughput). ([The Cargo Book](https://doc.rust-lang.org))

### 4.5 Docker Image Build & Push (`ghcr.io` + `cargo-chef` + `distroless`)
- **Multi-Stage `cargo-chef` Pattern:**
  1. `planner`: `cargo chef prepare --recipe-path recipe.json`
  2. `builder`: `cargo chef cook --release --recipe-path recipe.json` (cached layer that only rebuilds when `Cargo.toml`/`Cargo.lock` change), then `SQLX_OFFLINE=true cargo build --release --bin lomus-server`.
  3. `runtime`: **`gcr.io/distroless/cc-debian12`** (`USER 65532:65532`)—provides `glibc`, `libgcc`, and SSL roots without a shell or package manager, producing ~20–40 MB images while avoiding `musl` DNS/allocator issues seen on `alpine`. Use `debian:bookworm-slim` only if shell debugging is required. ([cargo-chef](https://crates.io/crates/cargo-chef))
- **GitHub Container Registry (`ghcr.io`):** Use `docker/setup-buildx-action@v3`, `docker/login-action@v3` (with `secrets.GITHUB_TOKEN` and `packages: write` permission), `docker/metadata-action@v5`, and `docker/build-push-action@v5` with `cache-from: type=gha` / `cache-to: type=gha,mode=max`. ([GitHub Docs](https://docs.github.com))
