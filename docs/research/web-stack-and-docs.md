# Website Tech Stack, Motion Engines & Starlight-Style Docs Research Report (December 2026)

> **Scope:** Primary-source evaluation of frameworks, documentation engines, motion/scroll/graphics stacks, `$0/month` static hosting platforms, and package managers for the **Lomus public website** (`/` flagship single-page showcase + `/docs` open-source documentation surface) inside an isolated `web/` directory of the Rust monorepo.  
> **Decision Status:** Research input for grilling ticket **#154** under map **#144**. This report presents structured trade-offs and option packages without locking the final stack.  
> **Note on Sources:** All versions, browser support baselines, limits, pricing, and licensing terms reflect primary-source documentation and repositories as of December 2026.

---

## 1. Framework + Docs Architecture Comparison

The core architectural challenge is combining two distinct surfaces inside one `web/` project while sharing design tokens, typography, header/footer chrome, and smooth `/` ↔ `/docs` transitions:
- **`/` (Persuade / Experience):** A single flagship showcase page with bespoke typography, scroll choreography, and optional interactive islands or shaders.
- **`/docs` (Read):** A fast, accessible, Astro Starlight-caliber open-source documentation site with full-text search, sidebar/TOC, syntax highlighting, MDX callouts, and versioning-readiness.

### 1.1 Candidate Comparison

| Criterion | **Astro 6 + Starlight** (`src/pages/index.astro` + `src/content/docs/`) | **Vite + React/Svelte SPA** (+ Fumadocs Vite / VitePress) | **Next.js Static Export (`output: 'export'`)** (+ Fumadocs / Nextra v4) |
| :--- | :--- | :--- | :--- |
| **Current Major / Status** | **Astro 6.0** (released Mar 2026; Node 22+, Vite 7, Shiki 4, Zod 4, built-in Fonts API, CSP API) + **Starlight 0.4x** (uses native HTML Popover API for lighter JS). ([Astro](https://docs.astro.build), [Starlight](https://starlight.astro.build)) | **Fumadocs** supports Vite via `fumadocs-mdx/vite` (React Router / TanStack Start / Waku). **VitePress** is **Vue-only** (not React/Svelte). ([Fumadocs](https://fumadocs.dev), [VitePress](https://vitepress.dev)) | **Next.js** App Router static export + **Nextra v4** or **Fumadocs** (Fumadocs' most mature host). ([Next.js](https://nextjs.org), [Nextra](https://nextra.site), [Fumadocs](https://fumadocs.dev)) |
| **Custom `/` Flagship Page** | First-class: arbitrary `.astro` page at `src/pages/index.astro` (zero forced docs chrome), shipping **zero framework JS by default** and hydrating React/Svelte/Solid islands selectively. | Good for React/Vue SPAs, but `/` ships the SPA framework runtime + router JS even for static sections. | Good with React Server Components pre-rendered at build time, though static export forces full React hydration bundle for interactive pages. |
| **Shared Design Tokens & Chrome** | One `src/styles/tokens.css` (CSS custom properties) imported by both `BaseLayout.astro` (`/`) and Starlight's `customCss` (`/docs`). Optional shared Header/Footer components; Starlight supports component overrides. | Shared naturally inside one React (or Vue) app tree and CSS theme file. | Shared naturally inside one Next.js App Router layout + CSS/Tailwind theme. |
| **Tailwind v4 Integration** | First-class via `@tailwindcss/vite` + `@astrojs/starlight-tailwind` with explicit CSS cascade layer order (`@layer base, starlight, theme, components, utilities;`). ([Starlight](https://starlight.astro.build)) | Native via `@tailwindcss/vite` (Fumadocs is Tailwind-first; VitePress uses CSS variables by default). | Native via PostCSS/Tailwind v4 plugin. |
| **Route Transitions (`/` ↔ `/docs`)** | Either **native MPA cross-document `@view-transition`** (zero router bugs) or **`<ClientRouter />`** (requires Starlight state-preservation glue — see §2.5). ([Astro](https://docs.astro.build), [vtbag](https://vtbag.dev)) | Native SPA client routing (persistent layouts, zero full-page reload; good for uninterrupted canvas/audio state). | Native App Router client navigation (soft transitions between `/` and `/docs`). |
| **Search (Zero-Backend)** | **Pagefind** built into Starlight (WASM, static index, `Ctrl+K` modal, zero runtime service). ([Starlight](https://starlight.astro.build)) | **Fumadocs:** built-in static search index or Orama/Orama Cloud (Pagefind requires custom client dialog). **VitePress:** built-in **MiniSearch** local fuzzy search. ([Fumadocs](https://fumadocs.dev), [VitePress](https://vitepress.dev)) | **Nextra v4:** built-in **Pagefind** via `postbuild` (`pagefind --site .next/server/app --output-path out/_pagefind`). **Fumadocs:** static index / Orama. ([Nextra](https://nextra.site), [Fumadocs](https://fumadocs.dev)) |
| **Syntax Highlighting & MDX** | **Expressive Code** (built on Shiki): copy button, file frames, line markers, auto light/dark theme sync + built-in MDX callouts/tabs/steps. ([Starlight](https://starlight.astro.build)) | **Shiki** built in for both Fumadocs and VitePress; MDX callouts/tabs native in Fumadocs. | **Shiki** built in for both Nextra v4 and Fumadocs; full MDX components. |
| **Versioning Readiness** | Community plugin **`starlight-versions`** (archives version snapshots via `docsVersionsLoader`). ([Starlight](https://starlight.astro.build)) | **Fumadocs:** folder-based / layout-tab multi-docs loaders (`content/docs/v1`, `v2`). **VitePress:** no built-in versioning (requires subpaths/CI builds). | Same as Fumadocs (folder/tab multi-docs) or Nextra subpath/branch deployments. |
| **Static Export Caveats** | Static-first (`output: 'static'`) is the default. Built-in Fonts API & image optimization work at build time. | Pure static build (note: Fumadocs is server-first by default; Vite/TanStack Start static prerendering needs explicit config). | `output: 'export'` disables default `next/image` loader (`unoptimized: true` or external loader required), Middleware, ISR, Server Actions, and `next.config` redirects/headers. ([Next.js](https://nextjs.org)) |

### 1.2 Subtle Architecture Notes for Astro + Starlight
- **Splitting Tailwind configs if needed:** If `/` wants full Tailwind Preflight while `/docs` relies on `@astrojs/starlight-tailwind` (which disables conflicting resets), Starlight recommends two small entry stylesheets (`src/styles/starlight.css` passed to `starlight({ customCss: [...] })` and `src/styles/site.css` imported only by the custom `/` layout), both importing a single shared `src/styles/tokens.css`. ([Starlight](https://starlight.astro.build))
- **Fonts & zero-layout-shift:** Astro 6's built-in Fonts API handles self-hosted font downloads, caching, and fallback metric generation natively without extra plugins. ([Astro](https://docs.astro.build))
- **Zero-JS floor on `/docs`:** Starlight uses native HTML primitives (e.g., Popover API for mobile nav), keeping documentation reading fast on low-end mobile devices while allowing rich choreography on `/` only.

---

## 2. Motion, Scroll & Graphics Stack

### 2.1 Motion & Smooth Scroll Libraries

| Library | License & Pricing (Dec 2026) | Key Capabilities | Trade-offs / Caveats |
| :--- | :--- | :--- | :--- |
| **GSAP 3.13+** (`gsap`) | **100% Free** (post-Webflow acquisition) under the **GSAP Standard "No Charge" License** — **NOT OSI MIT**. Source-available; free for personal, OSS, and commercial sites. ([GSAP](https://gsap.com), [Webflow](https://webflow.com)) | Core + **every previously paid Club plugin** is free: **ScrollTrigger**, **SplitText** (rewritten ~50% smaller, native a11y + masking), **ScrollSmoother**, **Flip**, MorphSVG, DrawSVG, Draggable, Observer, ScrambleText. ([GSAP](https://gsap.com), [Webflow](https://webflow.com)) | **Anti-competition clause:** prohibits using GSAP to build a *no-code visual animation builder* competing with Webflow. Fine for Lomus's website, but note in `web/NOTICE` / license docs since the repo itself is open source. ([GSAP](https://gsap.com)) |
| **Motion** (`motion`, formerly Framer Motion) | **MIT License** (fully open-source). ([Motion](https://motion.dev)) | Hybrid WAAPI + spring engine for **vanilla JS**, React (`motion/react`), and Vue. Scroll-linked `scroll()` / `useScroll`, `whileInView`, layout animations, gestures. Bundle starts at **~3.1–3.3 KB gzip** (mini `useAnimate` WAAPI), **~5 KB** (`LazyMotion` + `m`), or **~33 KB** (full `<motion>`). ([Motion](https://motion.dev)) | Smaller ecosystem for complex pinned multi-step scrollytelling timelines or SVG morphing/text splitting than GSAP. |
| **Lenis** (`lenis`) | **MIT License** (`darkroomengineering/lenis`). ([GitHub](https://github.com/darkroomengineering/lenis)) | Smooth inertia scrolling that plays nicely with native sticky elements, `data-lenis-prevent` opt-out containers (critical for `/docs` sidebars & code blocks!), and **official GSAP ScrollTrigger sync** (`autoRaf: false` + `gsap.ticker`). ([GitHub](https://github.com/darkroomengineering/lenis)) | **Recommendation:** Restrict Lenis to `/` only (never hijack scrolling on `/docs` reading surfaces). Automatically forces `lerp: 1` (instant 1:1 native feel) live when OS `prefers-reduced-motion: reduce` is active. ([GitHub](https://github.com/darkroomengineering/lenis)) |

> **Why not `ScrollSmoother`?** While `ScrollSmoother` is now free with GSAP, it wraps page content in a fixed viewport container which complicates sticky elements, anchor jumps, and browser find-in-page. **Lenis** preserves native scroll container semantics and integrates cleanly with ScrollTrigger.

### 2.2 Native CSS / Platform Animation Primitives (Zero-JS Baseline)

| Feature | Browser Support / Baseline (Dec 2026) | Best Fit on Lomus Website |
| :--- | :--- | :--- |
| **CSS Scroll-Driven Animations** (`animation-timeline`, `scroll()`, `view()`) | **Baseline 2026 (Newly Available)** — Chrome/Edge 115+, Safari 26+, Firefox 159+. ([MDN](https://developer.mozilla.org), [Can I Use](https://caniuse.com)) | Progress bars, subtle parallax, and off-main-thread reveal effects that keep running at 120fps with zero JS cost. Progressive enhancement for older engines. |
| **View Transitions API** (`::view-transition`, `@view-transition`, `document.startViewTransition`) | **Baseline 2025 (Newly Available)** — Chrome/Edge 111+, Safari 18+, Firefox 144+. ([MDN](https://developer.mozilla.org), [web.dev](https://web.dev), [Can I Use](https://caniuse.com)) | Cross-document MPA morphs between `/` ↔ `/docs` (shared brand mark, header underline, background tint) **without needing SPA router JS** on Starlight! |
| **`@starting-style`** | **Baseline 2024 (Newly Available)** — Chrome/Edge 117+, Safari 17.5+, Firefox 129+. ([MDN](https://developer.mozilla.org), [Can I Use](https://caniuse.com)) | Clean CSS-only entry/exit transitions for popovers, modals, drawers, and the quiet reduced-motion toggle panel. |

### 2.3 WebGL / Canvas / Graphics Options

| Option | Approx. Min+Gzip Size | License | Shader / Graphics Fit | Mobile & Battery Impact |
| :--- | :--- | :--- | :--- | :--- |
| **Pure SVG + CSS** | **0 KB** JS lib | N/A | Crisp vector diagrams (LAN P2P vs. R2 flow, architectural marks), CSS keyframes, `stroke-dashoffset`, filters. | **Lowest** — compositor-accelerated, negligible battery drain. |
| **Raw WebGL2 GLSL Fragment Shader** | **~1–2 KB** custom glue | N/A | Full-bleed atmospheric backdrop (subtle grain, waveform/aurora gradient, reactive field) with zero dependency weight. | **Low–Moderate** (if capped at `dpr <= 1.5`, paused when offscreen via `IntersectionObserver`, and disabled on reduced motion). |
| **OGL** (`oframe/ogl`) | **~14 KB** (minimal scene) | **Unlicense** (public domain) | Minimal zero-dep WebGL helper (`Renderer`, `Program`, `Mesh`, `Transform`) designed for custom GLSL shaders without heavy scene abstractions. ([OGL](https://github.com/oframe/ogl)) | **Low–Moderate** — same GPU caveats as raw WebGL; far smaller parse/compile cost than Three.js. |
| **PixiJS v8** (`pixijs/pixijs`) | **~100–110 KB** | **MIT** | High-throughput 2D sprite/canvas pipelines with WebGL/WebGPU backends. Overkill unless building a particle-heavy 2D interactive canvas. ([PixiJS](https://github.com/pixijs/pixijs)) | **Moderate–High** — heavier download & GPU shader compile time. |
| **Three.js** (`mrdoob/three.js`) | **~120–140 KB** (basic scene) | **MIT** | Full 3D scenes, PBR lighting, glTF models. Justified **only** if `/` features an actual 3D hero object (e.g., interactive vinyl/hardware model). ([Three.js](https://github.com/mrdoob/three.js)) | **Highest** — heavy JS parse, GPU memory, and thermal/battery draw on mid-range mobile devices. |

### 2.4 Astro `<ClientRouter />` & Starlight Lifecycle Cleanup

Astro's `<ClientRouter />` (replacing `<ViewTransitions />`) runs navigations in order:
`astro:before-preparation` → `astro:after-preparation` → `astro:before-swap` → `astro:after-swap` → `astro:page-load` (which also fires on hard initial load). ([Astro](https://docs.astro.build))

**Critical Starlight Compatibility Trap:** Enabling `<ClientRouter />` across Starlight pages breaks three built-in MPA assumptions unless handled explicitly:
1. **Sidebar scroll/expansion state** resets on every swap.
2. **Pagefind search modal bindings** (`Ctrl+K` / trigger button) go stale after DOM replacement.
3. **Theme toggle / FOUC script** needs re-sync on `astro:after-swap`.

Two clean ways to handle this:
- **Option 1 (Simplest / Zero Plugin Bugs):** Do **not** mount `<ClientRouter />` on Starlight `/docs`. Use **native CSS cross-document `@view-transition { navigation: auto; }`** (Baseline 2025) for smooth `/` ↔ `/docs` transitions while keeping Starlight's native MPA scripts untouched.
- **Option 2 (Full `<ClientRouter />`):** Install **`astro-vtbot`**'s Starlight plugin (`astro-vtbot/starlight-plugin`), which patches sidebar persistence and Pagefind re-initialization automatically. ([vtbag](https://vtbag.dev))

**Required cleanup pattern on `/` (prevents leaked `ScrollTrigger`s, Lenis listeners, and RAF loops across navigations):**

```ts
import gsap from "gsap";
import { ScrollTrigger } from "gsap/ScrollTrigger";
import Lenis from "lenis";

gsap.registerPlugin(ScrollTrigger);

let teardown: (() => void) | null = null;

function mountShowcase() {
  teardown?.();
  if (!document.querySelector("[data-showcase-root]")) return; // skip on /docs

  const lenis = new Lenis({ autoRaf: false });
  const tick = (time: number) => lenis.raf(time * 1000);
  lenis.on("scroll", ScrollTrigger.update);
  gsap.ticker.add(tick);
  gsap.ticker.lagSmoothing(0);

  const ctx = gsap.context(() => {
    // all ScrollTriggers, SplitText instances, and timelines scoped here
  });

  teardown = () => {
    gsap.ticker.remove(tick);
    lenis.destroy();
    ctx.revert(); // kills all scoped ScrollTriggers & restores SplitText DOM
    teardown = null;
  };
}

document.addEventListener("astro:page-load", mountShowcase);
document.addEventListener("astro:before-swap", () => teardown?.());
```

### 2.5 Reduced-Motion Toggle Pattern (Quiet Footer/Settings Control)

Because the project owner wants **no prominent banner or hero clutter** — only a quiet toggle tucked into footer/settings — the cleanest single-source-of-truth pattern is a `data-motion` attribute on `<html>` (`"full"` | `"reduced"`), resolved before first paint in an inline `<head>` script:

1. **Resolution order:** `localStorage.getItem("lomus-motion")` if explicitly set by the user → otherwise OS `window.matchMedia("(prefers-reduced-motion: reduce)")` → default `"full"`.
2. **CSS gating:** Gate transitions/scroll-driven animations on `:root:not([data-motion="reduced"])` (never rely *only* on `@media (prefers-reduced-motion: reduce)`, because a user who toggles "reduced" in the footer expects it to take effect even if their OS says `"no-preference"`, and vice versa if they explicitly opt back in).
3. **JS engine gating:** Emit a `lomus:motion-change` CustomEvent when toggled:
   - **GSAP:** Revert active scroll timelines and call `gsap.set(..., { clearProps: "transform" })` or switch to instant/opacity-only states (pair with `gsap.matchMedia()`).
   - **Lenis:** Pause/destroy smooth inertia (force immediate `lerp: 1` or stop RAF when reduced).
   - **WebGL / Canvas:** Cancel `requestAnimationFrame` loop and draw one static frame (or swap to static CSS gradient/SVG fallback).
4. **Live OS sync:** Attach a `change` listener to `matchMedia("(prefers-reduced-motion: reduce)")` that updates `data-motion` only when the user has **no** explicit `localStorage` override.

---

## 3. `$0/month` Static Hosting & CI Comparison

| Provider | Free Bandwidth / Requests | Free Build Quota & Limits | Custom Domain & HTTPS | Path-Filtered Monorepo (`web/**`) | PR Preview Deploys | OSS / Policy Notes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Cloudflare Workers Static Assets** *(Cloudflare's recommended path for new projects)* ([Cloudflare](https://developers.cloudflare.com)) | **Unlimited** static bandwidth & requests (free static asset delivery; does not count against 100k/day Worker reqs). ([Cloudflare](https://developers.cloudflare.com)) | **3,000 build mins/mo**, 1 concurrent build, 20-min timeout, 2 vCPU / 8 GB RAM. Max **20,000 files**, **25 MiB/file**. ([Cloudflare](https://developers.cloudflare.com)) | Free apex & subdomain Custom Domains + auto TLS. | Native **Build watch paths** (`includes: ["web/**"]`) + Root Directory in Workers Builds — or deploy via GitHub Actions + `wrangler`. ([Cloudflare](https://developers.cloudflare.com)) | Built-in Preview URLs on `*.workers.dev` (with auto `X-Robots-Tag: noindex`) or custom preview domains. ([Cloudflare](https://developers.cloudflare.com)) | Commercial & OSS allowed. Unifies cleanly with existing **Cloudflare R2** used by Lomus (see [devops-hosting-and-ci.md](devops-hosting-and-ci.md)). |
| **Cloudflare Pages** *(legacy/supported for existing Jamstack)* | **Unlimited** static bandwidth & requests. ([Cloudflare](https://developers.cloudflare.com)) | **500 builds/mo**, 1 concurrent build, 20-min timeout. Max **20,000 files**, **25 MiB/file**. ([Cloudflare](https://developers.cloudflare.com)) | Free Custom Domains + auto TLS. | Supports Root Directory / branch controls; cleaner path filtering via **GitHub Actions + `wrangler pages deploy`**. ([Cloudflare](https://developers.cloudflare.com)) | Automatic immutable PR preview URLs (`<hash>.<project>.pages.dev`). ([Cloudflare](https://developers.cloudflare.com)) | Fully supported, though Cloudflare directs new projects and feature work to **Workers Static Assets**. ([Cloudflare](https://developers.cloudflare.com)) |
| **GitHub Pages** | **100 GB/mo** soft limit. ([GitHub Docs](https://docs.github.com)) | **1 GB** max published site. 10 builds/hr soft limit for Jekyll (**no limit** via custom GitHub Actions workflow). Public repos get **unlimited** Actions minutes. ([GitHub Docs](https://docs.github.com)) | Free apex/subdomain + enforced HTTPS. | Trivial via `on.push.paths: ["web/**"]` in GitHub Actions. | **No native PR previews** (only 1 live artifact per repo; requires workarounds like subfolder deploys or another host). | Simplest zero-vendor-account setup if PR previews aren't required. |
| **Vercel Hobby** | **100 GB/mo** Fast Data Transfer (hard cap — pauses site on overrun), 10 GB Fast Origin Transfer. ([Vercel](https://vercel.com)) | 45-min max build, 1 concurrent build, 4 CPU-hrs/mo, 360 GB-hrs memory/mo. ([Vercel](https://vercel.com)) | Free Custom Domains + auto TLS. | Root Directory + **Ignored Build Step** (`git diff HEAD^ HEAD --quiet ./web/`) or workspace auto-skip. ([Vercel](https://vercel.com)) | Automatic PR preview URLs. | **Strictly non-commercial / personal use only** (fine for non-commercial personal OSS, must upgrade to Pro if monetized/company-backed). ([Vercel](https://vercel.com)) |

**Hosting takeaway:** **Cloudflare Workers Static Assets** is the strongest `$0/month` static host overall (unlimited static bandwidth, 3,000 build mins/mo, native `web/**` watch paths, automatic `noindex` PR previews, and unified Cloudflare dashboard with R2). **GitHub Pages** is the zero-extra-account fallback if PR previews aren't needed. Avoid Vercel Hobby if the project might ever accept commercial sponsorship/monetization.

---

## 4. Package Manager for Isolated `web/` in a Rust Monorepo

| Manager | Subdirectory Isolation & Lockfile | CI Speed & Disk | Supply-Chain Security | Hosting / Tooling Compatibility |
| :--- | :--- | :--- | :--- | :--- |
| **`pnpm`** | Creates a self-contained `web/pnpm-lock.yaml` with `node_modules/.pnpm` strict store (prevents phantom dependencies). | Fast, low disk footprint (content-addressable store). | **Strongest defaults:** native **`minimumReleaseAge`** (defaults to 1 day / 1440 min in modern versions) quarantines newly published packages to block supply-chain takeovers, plus strict build-script allowlists. ([pnpm](https://pnpm.io)) | First-class in Astro, Starlight, GitHub Actions (`pnpm/action-setup`), and Cloudflare Workers Builds (auto-detected via `pnpm-lock.yaml`). |
| **`npm`** | Self-contained `web/package-lock.json` (run only inside `web/`). Hoisted tree allows phantom deps. | Slowest cold install. | Standard (`npm audit`, lifecycle script flags); lacks built-in `minimumReleaseAge` quarantine policy. | Universal; ships with Node 22+. |
| **`bun`** | Fast `web/bun.lock`, hoisted resolution similar to npm. | Fastest install. | Improving (`trustedDependencies`), though less strict than pnpm's `minimumReleaseAge` defaults. | Works with Astro, though occasional edge-case Node API differences in Vite/Starlight/Pagefind plugins make Node 22 + pnpm safer for CI parity. |

**Recommendation for `web/`:** **`pnpm`** (pinned via `"packageManager": "pnpm@..."` in `web/package.json`) with **Node 22+** (required by Astro 6). Its strict isolation and `minimumReleaseAge` supply-chain default fit well beside a Rust repo that already emphasizes reproducible lockfiles and `cargo-deny`.

---

## 5. Option Packages for Grilling Ticket #154

These three packages are ready for `#154` to pick from or mix:

- **Option A — Balanced Flagship + Best-in-Class Docs (Recommended Baseline)**
  - **Stack:** **Astro 6 + Starlight** + Tailwind v4 (`@tailwindcss/vite` + `@astrojs/starlight-tailwind` + shared `tokens.css`) + **`pnpm`** (Node 22+)
  - **Motion:** **GSAP 3.13+** (ScrollTrigger, SplitText, Flip — free under Standard License, noting non-MIT anti-competition clause) + **Lenis** (`/` only, synced via `gsap.ticker`) + **native CSS cross-document `@view-transition`** (`/` ↔ `/docs`, avoiding Starlight `<ClientRouter />` breakage) + CSS `@starting-style` / Scroll-Driven Animations
  - **Graphics:** Pure **SVG + CSS** diagrams, plus optional **raw WebGL2 GLSL shader or OGL (~14 KB)** hero backdrop (gated on `data-motion` & offscreen pause)
  - **Hosting:** **Cloudflare Workers Static Assets** (with `web/**` watch paths & PR previews)

- **Option B — Strictly OSI/MIT Open-Source Motion Stack**
  - Same as Option A, **replacing GSAP with `motion` (MIT, ~3.3–5 KB mini/lazy)** + native **CSS Scroll-Driven Animations** (Baseline 2026). Avoids any source-available licensing caveat inside an OSS repository, at the cost of fewer built-in scrollytelling/text-splitting primitives.

- **Option C — Persistent SPA / Heavy WebGL Hero**
  - **Stack:** **Vite + React** (+ Fumadocs Vite) or **Next.js static export + Fumadocs** — only worth choosing if `/` requires an uninterrupted persistent WebGL/3D (**Three.js**) or live WebAudio context that must *never* tear down while navigating into `/docs`. Higher JS floor and static-export complexity than Astro + Starlight.
