/* =====================================================================
   LOMUS #161 PROTOTYPE — APP CONTROLLER & THREE DISTINCT VARIANTS
   Switchable via ?v=patchbay|cantilever|specimen, ?theme=dark|light,
   ?motion=live|still, ?prompt=1, ?clean=1
   ===================================================================== */

import { createBraidedSpine } from "./spine.js";

const VARIANTS = ["patchbay", "cantilever", "specimen"];
const REPO_URL = "https://github.com/Owaisshaikh11/lomus";
const RELEASES_URL = `${REPO_URL}/releases/tag/v0.1.0`;

const PINCH_L_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">
  <path d="M 19 13 L 27 13 A 8 8 0 0 1 35 21 L 35 46 C 35 55 40 57 44.5 52 C 48 48.2 51.2 46.5 55 46.5 A 5 5 0 0 1 60 51.5 L 60 62 A 26 26 0 0 1 34 88 L 24 88 A 13 13 0 0 1 11 75 L 11 21 A 8 8 0 0 1 19 13 Z"/>
  <path d="M 60 62 L 82 62 A 7 7 0 0 1 89 69 L 89 81 A 7 7 0 0 1 82 88 L 67 88 A 7 7 0 0 1 60 81 L 60 62 Z"/>
</svg>`;

const CORNER_NOTCH_SVG = `<svg class="corner-notch" viewBox="0 0 10 10" aria-hidden="true">
  <path d="M 1 1 L 5 1 A 4 4 0 0 1 9 5 L 9 9" stroke="currentColor" stroke-width="1.6" fill="none"/>
</svg>`;

const PERIM_RECT_SVG = `<svg class="perim" viewBox="0 0 100 40" preserveAspectRatio="none" aria-hidden="true">
  <rect class="perim-stroke" x="0" y="0" width="100" height="40" pathLength="100"/>
</svg>`;

/* Custom geometric tangent schematic (NOT octocat) for Patchbay GitHub bay */
const SCHEMATIC_MARK_SVG = `<svg class="pb-bay-schematic" viewBox="0 0 56 56" fill="none" stroke="currentColor" stroke-width="1.25" aria-hidden="true">
  <rect x="2" y="2" width="52" height="52" stroke-opacity="0.35"/>
  <path d="M 12 44 L 12 22 A 10 10 0 0 1 22 12 L 44 12" stroke-opacity="0.45"/>
  <path d="M 12 44 V 28 C 12 20, 28 20, 28 28 V 44" stroke-width="1.6"/>
  <path d="M 28 44 V 28 C 28 18, 44 18, 44 28 V 44" stroke-width="1.6" stroke-dasharray="3 3"/>
  <circle cx="28" cy="28" r="4.5" fill="#0755b5" stroke="currentColor" stroke-width="1.5"/>
  <circle cx="12" cy="44" r="2.2" fill="currentColor"/>
  <circle cx="44" cy="12" r="2.2" fill="currentColor"/>
</svg>`;

const CLI_TABS = {
  linux: {
    label: "Linux",
    target: "SLSA · actions/attest@v4 · linux-musl",
    raw: `curl --proto '=https' --tlsv1.2 -fsSL https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.sh | sh`,
    lines: [
      `<span class="t-meta">$ </span><span class="t-cmd">curl</span> <span class="t-flag">--proto</span> <span class="t-str">'=https'</span> <span class="t-flag">--tlsv1.2</span> <span class="t-flag">-fsSL</span> \\`,
      `  <span class="t-str">https://github.com/Owaisshaikh11/lomus/</span>\\`,
      `  <span class="t-str">releases/latest/download/install.sh</span> | <span class="t-cmd">sh</span>`,
      `<span class="t-meta">  → target  </span> <span class="t-str">x86_64-unknown-linux-musl</span>`,
      `<span class="t-meta">  → archive </span> <span class="t-key">lomus-v0.1.0-linux-x86_64.tar.gz</span>`,
      `<span class="t-meta">  → verify  </span> <span class="t-str">SHA256SUMS.txt</span> · <span class="t-num">match OK</span>`,
      `<span class="t-meta">  → attest  </span> <span class="t-flag">actions/attest@v4</span> · <span class="t-num">SLSA OK</span>`,
      `<span class="t-meta">  ✓ install </span> <span class="t-str">~/.local/bin/lomus</span> <span class="t-meta">(v0.1.0)</span>`,
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">init</span>`,
      `<span class="t-meta">  ✓ catalog </span> <span class="t-str">~/Music/library.db</span> <span class="t-meta">(SQLite WAL)</span>`,
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">update --check</span>`,
      `<span class="t-meta">  ✓ </span><span class="t-key">v0.1.0</span>   <span class="t-meta">latest · MIT license</span>`,
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">devices list</span>`,
      `<span class="t-num">  01</span>  arch-ws       <span class="t-str">linux</span>    <span class="t-meta">lan · online</span>`,
      `<span class="t-num">  02</span>  thinkpad-win  <span class="t-str">windows</span>  <span class="t-meta">lan · idle</span>`,
      `<span class="t-num">  03</span>  android-app   <span class="t-flag">planned</span>  <span class="t-meta">not shipped</span>`,
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">sync --mode auto</span>`,
      `<span class="t-meta">  ✓ synced  </span> <span class="t-num">2,418</span> tracks · <span class="t-num">0</span> conflicts`
    ]
  },
  windows: {
    label: "Windows",
    target: "SLSA · actions/attest@v4 · windows-msvc",
    raw: `irm https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.ps1 | iex`,
    lines: [
      `<span class="t-meta">PS&gt; </span><span class="t-cmd">irm</span> <span class="t-str">https://github.com/Owaisshaikh11/</span>\\`,
      `    <span class="t-str">lomus/releases/latest/download/</span>\\`,
      `    <span class="t-str">install.ps1</span> | <span class="t-cmd">iex</span>`,
      `<span class="t-meta">  → target  </span> <span class="t-str">x86_64-pc-windows-msvc</span>`,
      `<span class="t-meta">  → archive </span> <span class="t-key">lomus-v0.1.0-win-x86_64.zip</span>`,
      `<span class="t-meta">  → verify  </span> <span class="t-str">SHA256SUMS.txt</span> · <span class="t-num">match OK</span>`,
      `<span class="t-meta">  → attest  </span> <span class="t-flag">actions/attest@v4</span> · <span class="t-num">SLSA OK</span>`,
      `<span class="t-meta">  ✓ path    </span> <span class="t-str">%LOCALAPPDATA%\\lomus\\bin</span>`,
      `<span class="t-meta">PS&gt; </span><span class="t-cmd">lomus</span> <span class="t-flag">init</span>`,
      `<span class="t-meta">  ✓ catalog </span> <span class="t-str">library.db</span> <span class="t-meta">(SQLite WAL)</span>`,
      `<span class="t-meta">PS&gt; </span><span class="t-cmd">lomus</span> <span class="t-flag">update --check</span>`,
      `<span class="t-meta">  ✓ </span><span class="t-key">v0.1.0</span>   <span class="t-meta">latest · MIT license</span>`,
      `<span class="t-meta">PS&gt; </span><span class="t-cmd">lomus</span> <span class="t-flag">devices list</span>`,
      `<span class="t-num">  01</span>  thinkpad-win  <span class="t-str">windows</span>  <span class="t-meta">lan · online</span>`,
      `<span class="t-num">  02</span>  arch-ws       <span class="t-str">linux</span>    <span class="t-meta">lan · idle</span>`,
      `<span class="t-num">  03</span>  android-app   <span class="t-flag">planned</span>  <span class="t-meta">not shipped</span>`,
      `<span class="t-meta">PS&gt; </span><span class="t-cmd">lomus</span> <span class="t-flag">sync --mode auto</span>`,
      `<span class="t-meta">  ✓ synced  </span> <span class="t-key">bit-exact</span> · <span class="t-num">0</span> conflicts`
    ]
  },
  sync: {
    label: "Sync",
    target: "auto · lan-p2p + r2-stage",
    raw: `lomus init && lomus sync --mode auto`,
    lines: [
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">init</span>`,
      `<span class="t-meta">  → root    </span> <span class="t-str">~/Music</span> · SQLite WAL <span class="t-num">ready</span>`,
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">sync --mode auto</span>`,
      `<span class="t-meta">  → scan    </span> <span class="t-num">2,418</span> tracks · <span class="t-num">0</span> errors`,
      `<span class="t-meta">  → hash    </span> FLAC MD5 + full-file SHA-256`,
      `<span class="t-meta">  → route   </span> direct LAN P2P peer link`,
      `<span class="t-meta">  → stage   </span> <span class="t-flag">R2 bucket</span> idle (0 pending)`,
      `<span class="t-meta">  → delta   </span> <span class="t-num">0</span> uploads · <span class="t-num">0</span> tombstones`,
      `<span class="t-meta">  → verify  </span> <span class="t-str">100%</span> digest match (2/2 peers)`,
      `<span class="t-meta">  → conflict</span> <span class="t-num">0</span> sync conflicts detected`,
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">devices list</span>`,
      `<span class="t-num">  01</span>  arch-ws       <span class="t-str">linux</span>    <span class="t-meta">lan · online</span>`,
      `<span class="t-num">  02</span>  thinkpad-win  <span class="t-str">windows</span>  <span class="t-meta">lan · online</span>`,
      `<span class="t-num">  03</span>  android-app   <span class="t-flag">planned</span>  <span class="t-meta">not shipped</span>`,
      `<span class="t-meta">$ </span><span class="t-cmd">lomus</span> <span class="t-flag">update --check</span>`,
      `<span class="t-meta">  ✓ </span><span class="t-key">v0.1.0</span>   <span class="t-meta">up to date · MIT</span>`
    ]
  }
};

const FAQ_HTML = `
<section class="faq-band" id="faq" data-section-polarity="faq" aria-labelledby="faqHeading">
  <div class="faq-inner">
    <div>
      <h2 class="faq-heading" id="faqHeading">Questions before you wire it up.</h2>
      <p class="faq-sub">Short answers on bit-exact verification, transport, and licensing — pulled straight from the CLI and source.</p>
    </div>
    <div class="faq-list">
      <details class="faq-item" name="lomus-faq" open>
        <summary>
          <span class="faq-num" aria-hidden="true">01</span>
          <span class="faq-q">How does Lomus guarantee tracks stay bit-exact?</span>
          <span class="faq-plus" aria-hidden="true"><svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M8 2v12M2 8h12"/></svg></span>
        </summary>
        <p class="faq-answer">Every track is fingerprinted with both its embedded <code>FLAC MD5</code> stream digest and a full-file <code>SHA-256</code> hash before entering your local SQLite catalog. Transfers are only committed after the receiving device verifies the digest byte-for-byte — never transcoded, never silently overwritten.</p>
      </details>
      <details class="faq-item" name="lomus-faq">
        <summary>
          <span class="faq-num" aria-hidden="true">02</span>
          <span class="faq-q">Does my library live on a third-party cloud server?</span>
          <span class="faq-plus" aria-hidden="true"><svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M8 2v12M2 8h12"/></svg></span>
        </summary>
        <p class="faq-answer">No. When devices share a network, <code>lomus sync --mode auto</code> transfers directly over LAN P2P. When a peer is offline, delta blobs stage transiently in your configured R2 bucket and clear once acknowledged by target devices.</p>
      </details>
      <details class="faq-item" name="lomus-faq">
        <summary>
          <span class="faq-num" aria-hidden="true">03</span>
          <span class="faq-q">What platforms ship in v0.1.0, and what is the license?</span>
          <span class="faq-plus" aria-hidden="true"><svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M8 2v12M2 8h12"/></svg></span>
        </summary>
        <p class="faq-answer">Release <code>v0.1.0</code> ships prebuilt binaries for Linux (<code>x86_64-unknown-linux-musl</code>) and Windows (<code>x86_64-pc-windows-msvc</code>), attested via <code>actions/attest@v4</code> and published with <code>SHA256SUMS.txt</code>. Android is <strong>Planned</strong>. Lomus is open source under the <strong>MIT</strong> license.</p>
      </details>
    </div>
  </div>
</section>`;

function renderActionButton(kind, label, href) {
  const cls = kind === "primary" ? "lm-btn lm-btn--primary btn-d0" : "lm-btn lm-btn--secondary btn-d0";
  return `<a href="${href}" class="${cls}"${href.startsWith("http") ? ' target="_blank" rel="noreferrer"' : ""}>
    ${PERIM_RECT_SVG}
    ${CORNER_NOTCH_SVG}
    <span class="lbl">${label}</span>
  </a>`;
}

function renderCliWindow(activeTab) {
  const tab = CLI_TABS[activeTab];
  return `
  <div class="cli-plate" data-cli-root>
    <div class="cli-window">
      <div class="cli-chrome">
        <div class="cli-dots" aria-hidden="true">
          <span class="cli-dot"></span>
          <span class="cli-dot"></span>
          <span class="cli-dot"></span>
        </div>
        <div class="cli-tabs" role="tablist" aria-label="Install and sync commands">
          ${Object.entries(CLI_TABS)
            .map(
              ([id, t]) =>
                `<button type="button" role="tab" class="cli-tab" data-cli-tab="${id}" aria-selected="${id === activeTab}">${t.label}</button>`
            )
            .join("")}
        </div>
        <button type="button" class="cli-copy-btn" data-cli-copy aria-label="Copy command">Copy</button>
      </div>
      <div class="cli-body" data-cli-body aria-live="off">
        ${tab.lines.map((l) => `<span class="cli-line">${l}</span>`).join("")}
      </div>
      <div class="cli-foot">
        <span data-cli-target>${tab.target}</span>
        <span>MIT · v0.1.0</span>
      </div>
    </div>
  </div>`;
}

function renderMotionControl03A(isReduced) {
  return `
  <button type="button" class="m-ctrl-03a" id="footerMotionBtn" aria-label="Toggle motion preference" aria-pressed="${isReduced}">
    <svg viewBox="0 0 58 18" aria-hidden="true">
      <path data-wave-path="footer" d="M 1 9 H 57" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="square" vector-effect="non-scaling-stroke"/>
    </svg>
    <span class="wave-cue" id="footerWaveCue">${isReduced ? "MOTION · STILL" : "MOTION · LIVE"}</span>
  </button>`;
}

function renderLaneButtons() {
  return `
  <button type="button" class="spine-lane-btn" data-lane="lnx"><svg class="spine-lane-swatch" viewBox="0 0 18 8" aria-hidden="true"><line x1="0" y1="4" x2="18" y2="4" stroke="currentColor" stroke-width="2.8"/></svg>LNX</button>
  <button type="button" class="spine-lane-btn" data-lane="win"><svg class="spine-lane-swatch" viewBox="0 0 18 8" aria-hidden="true"><line x1="0" y1="4" x2="18" y2="4" stroke="currentColor" stroke-width="2.1" stroke-dasharray="5 2.5"/></svg>WIN</button>
  <button type="button" class="spine-lane-btn" data-lane="and"><svg class="spine-lane-swatch" viewBox="0 0 18 8" aria-hidden="true"><line x1="1" y1="4" x2="17" y2="4" stroke="currentColor" stroke-width="1.9" stroke-dasharray="1.5 3.2" stroke-linecap="round"/></svg>AND · Planned</button>`;
}

function renderFooterLockup(extraClass = "") {
  return `<a href="#top" class="footer-lockup ${extraClass}" aria-label="Lomus back to top">
    ${PINCH_L_SVG}
    <span class="footer-lockup-word">Lomus</span>
  </a>`;
}

function renderFooterCols(titleCls, listCls) {
  return `
  <div>
    <h3 class="${titleCls}">Project</h3>
    <ul class="${listCls}">
      <li><a href="${REPO_URL}" target="_blank" rel="noreferrer">GitHub Repository</a></li>
      <li><a href="${RELEASES_URL}" target="_blank" rel="noreferrer">Releases · v0.1.0</a></li>
      <li><a href="${REPO_URL}/blob/main/LICENSE" target="_blank" rel="noreferrer">License · MIT</a></li>
      <li><span>Android · Planned</span></li>
    </ul>
  </div>
  <div>
    <h3 class="${titleCls}">Docs</h3>
    <ul class="${listCls}">
      <li><a href="#get-lomus">Quickstart CLI</a></li>
      <li><a href="#faq">Bit-Exact Hashing</a></li>
      <li><a href="#faq">LAN P2P + R2 Stage</a></li>
      <li><a href="${REPO_URL}#readme" target="_blank" rel="noreferrer">Architecture Notes</a></li>
    </ul>
  </div>
  <div>
    <h3 class="${titleCls}">Verify</h3>
    <ul class="${listCls}">
      <li><a href="${RELEASES_URL}" target="_blank" rel="noreferrer">SHA256SUMS.txt</a></li>
      <li><a href="${RELEASES_URL}" target="_blank" rel="noreferrer">release-manifest.json</a></li>
      <li><a href="${RELEASES_URL}" target="_blank" rel="noreferrer">actions/attest@v4</a></li>
      <li><a href="#get-lomus">lomus update --check</a></li>
    </ul>
  </div>`;
}

/* ---------------- VARIANT A: PATCHBAY ---------------- */
function renderPatchbay(cliTab, isReduced) {
  return `
  ${FAQ_HTML}
  <div class="v-patchbay cobalt-surface" data-variant-root="patchbay">
    <aside class="pb-spine-col" aria-label="Braided conduit spine">
      <div class="pb-spine-head">
        <span class="pb-spine-code">BIT-EXACT BUS</span>
        <div class="pb-spine-lanes">${renderLaneButtons()}</div>
      </div>
      <div class="pb-spine-canvas">
        <div class="spine-host" id="spineHost"></div>
      </div>
      <div class="pb-spine-foot">
        <span>SYNC</span>
        <span>v0.1.0</span>
      </div>
    </aside>

    <section class="pb-cta" id="get-lomus" data-section-polarity="cobalt" aria-labelledby="ctaHeading">
      <div class="pb-cta-left">
        <div class="pb-cta-copy">
          <h2 class="pb-cta-headline" id="ctaHeading">Keep every copy bit-exact.</h2>
          <p class="pb-cta-desc">Static musl and MSVC binaries with verified SHA-256 checksums, local SQLite catalogs, and SLSA provenance.</p>
          <div class="pb-cta-actions">
            ${renderActionButton("primary", "Install v0.1.0", RELEASES_URL)}
            ${renderActionButton("secondary", "Read the Docs", `${REPO_URL}#readme`)}
          </div>
        </div>

        <div>
          <div class="pb-keystone-rail">
            <span>PLATFORMS</span>
            <span>Linux · Windows · Android Planned</span>
          </div>
          <div class="pb-bays">
            <a class="pb-bay" href="${REPO_URL}" target="_blank" rel="noreferrer">
              <div class="pb-bay-top">
                <span class="pb-bay-title">GitHub</span>
                ${SCHEMATIC_MARK_SVG}
              </div>
              <div class="pb-bay-meta">
                <span>Owaisshaikh11/lomus</span>
                <span>↗</span>
              </div>
            </a>
            <a class="pb-bay" href="${REPO_URL}#readme" target="_blank" rel="noreferrer">
              <span class="pb-bay-title">Docs</span>
              <div class="pb-bay-meta">
                <span>CLI &amp; Sync Guide</span>
                <span>↗</span>
              </div>
            </a>
            <a class="pb-bay" href="${RELEASES_URL}" target="_blank" rel="noreferrer">
              <span class="pb-bay-title">Releases</span>
              <div class="pb-bay-meta">
                <span>v0.1.0 · MIT</span>
                <span>↗</span>
              </div>
            </a>
          </div>
        </div>
      </div>

      <div class="pb-cta-right">
        ${renderCliWindow(cliTab)}
      </div>
    </section>

    <footer class="pb-footer site-footer" id="realFooter" data-section-polarity="cobalt">
      <div class="pb-footer-cols">
        <div>
          <p class="pb-footer-tagline">Your music, bit-exact across every device.</p>
        </div>
        ${renderFooterCols("pb-col-title", "pb-col-links")}
      </div>
      <div class="pb-footer-void" aria-hidden="true"></div>
      <div class="pb-footer-bottom">
        ${renderFooterLockup("pb-footer-lockup")}
        <div class="pb-footer-meta-ctrl">
          <span class="footer-sync-note" id="footerSyncNote"><span class="sync-dot" aria-hidden="true"></span><span id="footerSyncText">Still mode on · Lives here</span></span>
          ${renderMotionControl03A(isReduced)}
          <span class="pb-footer-legal">MIT · v0.1.0 · SHA256SUMS.txt</span>
        </div>
      </div>
    </footer>
  </div>`;
}

/* ---------------- VARIANT B: CANTILEVER ---------------- */
function renderCantilever(cliTab, isReduced) {
  return `
  <div class="v-cantilever-wrap" data-variant-root="cantilever">
    <div class="cv-upper">
      <div class="cv-faq-bg" data-section-polarity="faq" aria-hidden="true"></div>
      <div class="cv-faq-slot">
        ${FAQ_HTML.replace('faq-band"', 'faq-band" style="background:transparent;border-bottom:0;"')}
      </div>

      <div class="cv-cli-cantilever">
        ${renderCliWindow(cliTab)}
      </div>

      <div class="cv-cobalt-bg cobalt-surface" data-section-polarity="cobalt" aria-hidden="true"></div>

      <section class="cv-cta-slot cobalt-surface" id="get-lomus" data-section-polarity="cobalt" aria-labelledby="ctaHeading">
        <div>
          <h2 class="cv-cta-headline" id="ctaHeading">Bit-exact across every device.</h2>
          <p class="cv-cta-desc">Verify every release against SHA256SUMS.txt and actions/attest@v4 provenance. No cloud lock-in.</p>
          <div class="cv-cta-actions">
            ${renderActionButton("primary", "Install v0.1.0", RELEASES_URL)}
            <a class="cv-cta-link" href="${REPO_URL}#readme" target="_blank" rel="noreferrer">Read the Docs →</a>
          </div>
        </div>

        <div>
          <div class="cv-register-strip">
            <span>CROSS-OS CONDUIT</span>
            <div style="display:flex;gap:6px;flex-wrap:wrap">${renderLaneButtons()}</div>
          </div>
          <div class="cv-tiles">
            <a class="cv-tile" href="${REPO_URL}" target="_blank" rel="noreferrer">
              <span class="cv-tile-k">Source ↗</span>
              <span class="cv-tile-v">GitHub</span>
            </a>
            <a class="cv-tile" href="${REPO_URL}#readme" target="_blank" rel="noreferrer">
              <span class="cv-tile-k">Manual ↗</span>
              <span class="cv-tile-v">Docs</span>
            </a>
            <a class="cv-tile" href="${RELEASES_URL}" target="_blank" rel="noreferrer">
              <span class="cv-tile-k">v0.1.0 ↗</span>
              <span class="cv-tile-v">Releases</span>
            </a>
            <a class="cv-tile" href="${REPO_URL}/blob/main/LICENSE" target="_blank" rel="noreferrer">
              <span class="cv-tile-k">Open Source</span>
              <span class="cv-tile-v">MIT</span>
            </a>
          </div>
        </div>
      </section>
    </div>

    <div class="cv-bridge-wrap">
      <div class="cv-horizon-cobalt cobalt-surface" id="cvHorizonCobalt" data-section-polarity="cobalt" aria-hidden="true"></div>
      <div class="cv-horizon-mono" id="cvHorizonMono" data-section-polarity="mono" aria-hidden="true"></div>

      <div class="cv-ruler-col" aria-hidden="true">
        <span class="cv-ruler-top">00</span>
        <span class="cv-ruler-top">25</span>
        <span class="cv-ruler-bot">50</span>
        <span class="cv-ruler-bot">75</span>
        <span class="cv-ruler-bot">100</span>
      </div>

      <div class="cv-spine-rail-top" aria-hidden="true"></div>
      <div class="cv-spine-rail-bot" aria-hidden="true"></div>
      <div class="cv-spine-bridge">
        <div class="spine-host" id="spineHost"></div>
      </div>

      <div class="cv-top-meta">
        <span class="cv-top-meta-note">SYNCS ACROSS · LNX · WIN · AND</span>
        <span class="cv-top-meta-note">VERIFY · v0.1.0</span>
      </div>

      <footer class="cv-footer-colophon site-footer" id="realFooter" data-section-polarity="mono">
        <div class="cv-footer-top-rail">
          <span class="font-mono" style="font-size:10.5px;letter-spacing:0.04em;color:var(--mono-muted)">MIT · v0.1.0 · ANDROID PLANNED</span>
          <div style="display:flex;align-items:center;gap:12px;flex-wrap:wrap">
            <span class="footer-sync-note" id="footerSyncNote"><span class="sync-dot" aria-hidden="true"></span><span id="footerSyncText">Still mode on · Lives here</span></span>
            ${renderMotionControl03A(isReduced)}
          </div>
        </div>

        <div class="cv-footer-index">
          ${renderFooterCols("cv-col-title", "cv-col-links")}
        </div>

        <div class="cv-footer-void" aria-hidden="true"></div>
      </footer>

      <div class="cv-footer-wordmark-band">
        ${renderFooterLockup("cv-footer-lockup")}
        <span class="cv-footer-colophon-tag">Your music, bit-exact across every device.</span>
      </div>
    </div>
  </div>`;
}

/* ---------------- VARIANT C: SPECIMEN ---------------- */
function renderSpecimen(cliTab, isReduced) {
  return `
  ${FAQ_HTML}
  <div class="v-specimen" data-variant-root="specimen">
    <div class="sp-cta-band">
      <section class="sp-cta" id="get-lomus" data-section-polarity="mono" aria-labelledby="ctaHeading">
        <div class="sp-spine-stage" aria-label="Braided conduit spine">
          <div class="sp-spine-coord">
            <span>BIT-EXACT BUS</span>
            <span>1:1</span>
          </div>
          <div class="sp-spine-canvas">
            <div class="spine-host" id="spineHost"></div>
          </div>
          <div class="sp-spine-legend">
            ${renderLaneButtons()}
          </div>
        </div>

        <div class="sp-center">
          <div class="sp-head-block">
            <div class="sp-coord-tag">SHA-256 · ATTESTED</div>
            <h2 class="sp-headline" id="ctaHeading">Every track, bit-exact.</h2>
            <p class="sp-desc">Zero transcoding, local SQLite catalog, and reproducible musl and MSVC builds.</p>
            <div class="sp-actions">
              ${renderActionButton("primary", "Install v0.1.0", RELEASES_URL)}
              ${renderActionButton("secondary", "Read the Docs", `${REPO_URL}#readme`)}
            </div>
          </div>

          <nav class="sp-ledger" aria-label="Destination ledger">
            <a class="sp-ledger-row" href="${REPO_URL}" target="_blank" rel="noreferrer">
              <span class="sp-leader" aria-hidden="true"></span>
              <span class="sp-ledger-num">01</span>
              <span class="sp-ledger-name">GitHub / Source ↗</span>
              <span class="sp-ledger-val">Owaisshaikh11/lomus</span>
            </a>
            <a class="sp-ledger-row" href="${REPO_URL}#readme" target="_blank" rel="noreferrer">
              <span class="sp-leader" aria-hidden="true"></span>
              <span class="sp-ledger-num">02</span>
              <span class="sp-ledger-name">Docs / Manual ↗</span>
              <span class="sp-ledger-val">CLI &amp; Sync Guide</span>
            </a>
            <a class="sp-ledger-row" href="${RELEASES_URL}" target="_blank" rel="noreferrer">
              <span class="sp-leader" aria-hidden="true"></span>
              <span class="sp-ledger-num">03</span>
              <span class="sp-ledger-name">Releases / v0.1.0 ↗</span>
              <span class="sp-ledger-val">SHA256SUMS.txt</span>
            </a>
            <a class="sp-ledger-row" href="${REPO_URL}/blob/main/LICENSE" target="_blank" rel="noreferrer">
              <span class="sp-leader" aria-hidden="true"></span>
              <span class="sp-ledger-num">04</span>
              <span class="sp-ledger-name">License / MIT</span>
              <span class="sp-ledger-val">Android · Planned</span>
            </a>
          </nav>
        </div>

        <div class="sp-right">
          ${renderCliWindow(cliTab)}
        </div>
      </section>
    </div>

    <div class="sp-footer-band" id="spFooterBand">
      <footer class="sp-footer site-footer" id="realFooter" data-section-polarity="mono">
        <div class="sp-footer-tier1">
          <p class="sp-footer-note">Your music, bit-exact across every device.</p>
          ${renderFooterCols("cv-col-title", "cv-col-links")}
          <div class="font-mono" style="font-size:10px;color:var(--mono-muted);letter-spacing:0.04em;white-space:nowrap">v0.1.0 · MIT</div>
        </div>

        <div class="sp-footer-void" aria-hidden="true"></div>

        <div class="sp-footer-tier2">
          ${renderFooterLockup("sp-footer-lockup")}
          <div class="sp-footer-right">
            <span class="footer-sync-note" id="footerSyncNote"><span class="sync-dot" aria-hidden="true"></span><span id="footerSyncText">Still mode on · Lives here</span></span>
            ${renderMotionControl03A(isReduced)}
            <span class="sp-footer-legal">MIT · Linux &amp; Windows · Android Planned</span>
          </div>
        </div>
      </footer>
    </div>
  </div>`;
}

/* =====================================================================
   RUNTIME STATE & SHARED CONTROLLERS
   ===================================================================== */
const params = new URLSearchParams(window.location.search);
const state = {
  variant: normalizeVariant(params.get("v")),
  theme: document.documentElement.getAttribute("data-surface") === "light" ? "light" : "dark",
  motion: document.documentElement.getAttribute("data-motion") === "reduced" ? "reduced" : "full",
  promptOpen: params.get("prompt") === "1",
  cliTab: "linux"
};

let spineCtrl = null;
let headerObs = null;
let headerScrollFn = null;
let waveRaf = null;
let waveAmp = state.motion === "full" ? 4.2 : 0;
let waveStart = performance.now();
let promptTimer = null;
let promptPaused = false;
let promptRemaining = 9000;
let promptTotal = 9000;
let promptAckMode = false;
let promptLastTs = 0;
let syncTimer = null;
let vtRunId = 0;
let cliTypeTimer = null;

function normalizeVariant(v) {
  const s = (v || "patchbay").toLowerCase();
  return VARIANTS.includes(s) ? s : "patchbay";
}

function isReduced() {
  return state.motion === "reduced";
}

function syncUrl() {
  const u = new URL(window.location.href);
  u.searchParams.set("v", state.variant);
  u.searchParams.set("theme", state.theme);
  u.searchParams.set("motion", isReduced() ? "still" : "live");
  if (state.promptOpen) u.searchParams.set("prompt", "1");
  else u.searchParams.delete("prompt");
  window.history.replaceState(null, "", u.toString());
}

function updateControlsUI() {
  document.documentElement.setAttribute("data-variant", state.variant);
  document.documentElement.setAttribute("data-surface", state.theme);
  document.documentElement.setAttribute("data-theme", state.theme);
  document.documentElement.setAttribute("data-motion", state.motion);
  document.documentElement.setAttribute("data-prompt", state.promptOpen ? "1" : "0");

  document.querySelectorAll("[data-var-btn]").forEach((btn) => {
    btn.setAttribute("aria-pressed", String(btn.dataset.varBtn === state.variant));
  });
  const thBtn = document.getElementById("headerThemeBtn");
  if (thBtn) thBtn.setAttribute("aria-pressed", String(state.theme === "light"));
  const pTh = document.getElementById("protoThemeBtn");
  if (pTh) {
    pTh.textContent = state.theme === "dark" ? "DK" : "LT";
    pTh.setAttribute("aria-pressed", String(state.theme === "light"));
  }
  const pMo = document.getElementById("protoMotionBtn");
  if (pMo) {
    pMo.textContent = isReduced() ? "STILL" : "LIVE";
    pMo.setAttribute("aria-pressed", String(isReduced()));
  }
  const pPr = document.getElementById("protoPromptBtn");
  if (pPr) pPr.setAttribute("aria-pressed", String(state.promptOpen));

  const fmBtn = document.getElementById("footerMotionBtn");
  const fmCue = document.getElementById("footerWaveCue");
  if (fmBtn) fmBtn.setAttribute("aria-pressed", String(isReduced()));
  if (fmCue) fmCue.textContent = isReduced() ? "MOTION · STILL" : "MOTION · LIVE";
}

function mountVariant() {
  if (spineCtrl) {
    spineCtrl.destroy();
    spineCtrl = null;
  }
  if (headerObs) {
    headerObs.disconnect();
    headerObs = null;
  }
  if (headerScrollFn) {
    window.removeEventListener("scroll", headerScrollFn);
    headerScrollFn = null;
  }
  clearInterval(cliTypeTimer);

  const mount = document.getElementById("appMount");
  if (state.variant === "cantilever") mount.innerHTML = renderCantilever(state.cliTab, isReduced());
  else if (state.variant === "specimen") mount.innerHTML = renderSpecimen(state.cliTab, isReduced());
  else mount.innerHTML = renderPatchbay(state.cliTab, isReduced());

  // Wire CLI tabs & copy
  mount.querySelectorAll("[data-cli-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.cliTab;
      if (!CLI_TABS[next]) return;
      state.cliTab = next;
      mount.querySelectorAll("[data-cli-tab]").forEach((b) => b.setAttribute("aria-selected", String(b.dataset.cliTab === next)));
      const targetEl = mount.querySelector("[data-cli-target]");
      if (targetEl) targetEl.textContent = CLI_TABS[next].target;
      playCliLines(next);
    });
  });

  const copyBtn = mount.querySelector("[data-cli-copy]");
  if (copyBtn) {
    copyBtn.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(CLI_TABS[state.cliTab].raw);
      } catch {
        // Ignore clipboard errors in headless/unfocused contexts
      }
      copyBtn.textContent = "Copied";
      setTimeout(() => { copyBtn.textContent = "Copy"; }, 1400);
    });
  }

  // Wire footer 03A button
  const fmBtn = document.getElementById("footerMotionBtn");
  if (fmBtn) {
    fmBtn.addEventListener("click", () => {
      applyMotion(isReduced() ? "full" : "reduced");
    });
  }

  // Mount 03C-1 spine
  const host = document.getElementById("spineHost");
  if (host) {
    const mode = state.variant === "patchbay" ? "cobalt" : state.variant === "cantilever" ? "split" : "mono";
    spineCtrl = createBraidedSpine(host, {
      mode,
      isReduced,
      getSplitPx: mode === "split"
        ? () => {
            const hc = document.getElementById("cvHorizonCobalt");
            if (!hc) return 140;
            return hc.getBoundingClientRect().bottom - host.getBoundingClientRect().top;
          }
        : null
    });
  }

  // Wire interactive LNX/WIN/AND strand focus tracing
  const laneBtns = mount.querySelectorAll(".spine-lane-btn");
  laneBtns.forEach((btn) => {
    const enter = () => {
      const lane = btn.dataset.lane;
      laneBtns.forEach((b) => b.classList.toggle("is-active", b.dataset.lane === lane));
      if (spineCtrl) spineCtrl.setActiveLane(lane);
    };
    const leave = () => {
      laneBtns.forEach((b) => b.classList.remove("is-active"));
      if (spineCtrl) spineCtrl.setActiveLane(null);
    };
    btn.addEventListener("mouseenter", enter);
    btn.addEventListener("mouseleave", leave);
    btn.addEventListener("focus", enter);
    btn.addEventListener("blur", leave);
  });

  // Navbar 400ms polarity flip via IntersectionObserver
  setupHeaderPolarityObserver();
  updateControlsUI();
}

function playCliLines(tabId) {
  clearInterval(cliTypeTimer);
  const body = document.querySelector("[data-cli-body]");
  if (!body) return;
  const lines = CLI_TABS[tabId].lines;
  if (isReduced()) {
    body.innerHTML = lines.map((l) => `<span class="cli-line">${l}</span>`).join("");
    return;
  }
  let idx = 1;
  body.innerHTML = `<span class="cli-line">${lines[0]}<span class="cli-cursor"></span></span>`;
  cliTypeTimer = setInterval(() => {
    if (idx >= lines.length) {
      clearInterval(cliTypeTimer);
      body.innerHTML = lines.map((l) => `<span class="cli-line">${l}</span>`).join("");
      return;
    }
    idx++;
    const shown = lines.slice(0, idx);
    body.innerHTML = shown
      .map((l, i) => `<span class="cli-line">${l}${i === shown.length - 1 ? '<span class="cli-cursor"></span>' : ""}</span>`)
      .join("");
  }, 85);
}

function setupHeaderPolarityObserver() {
  const header = document.getElementById("siteHeader");
  const sections = [...document.querySelectorAll("[data-section-polarity]")];
  if (!header || !sections.length) return;

  const updateFromViewport = () => {
    const hdrBottom = header.getBoundingClientRect().bottom + 2;
    let mode = "mono";
    for (const s of sections) {
      const r = s.getBoundingClientRect();
      if (r.top <= hdrBottom && r.bottom > hdrBottom) {
        mode = s.dataset.sectionPolarity || "mono";
        break;
      }
    }
    header.setAttribute("data-hdr-mode", mode);
  };

  headerScrollFn = updateFromViewport;
  headerObs = new IntersectionObserver(updateFromViewport, {
    rootMargin: "-48px 0px -85% 0px",
    threshold: [0, 0.1, 0.5, 1]
  });
  sections.forEach((s) => headerObs.observe(s));
  window.addEventListener("scroll", headerScrollFn, { passive: true });
  updateFromViewport();
}

/* 02E Pinch-Seam Split View Transition */
function applyTheme(nextTheme) {
  if (nextTheme === state.theme) return;
  const runId = ++vtRunId;
  const layer = document.getElementById("vtOverlayLayer");
  layer.innerHTML = "";

  const commit = () => {
    state.theme = nextTheme;
    updateControlsUI();
    syncUrl();
    if (spineCtrl) spineCtrl.rebuild();
  };

  if (isReduced()) {
    commit();
    return;
  }

  const spawnEdges = () => {
    const vh = window.innerHeight || 900;
    const top = document.createElement("div");
    const bot = document.createElement("div");
    top.className = "vt-seam-edge";
    bot.className = "vt-seam-edge";
    layer.appendChild(top);
    layer.appendChild(bot);
    top.animate(
      [
        { transform: "translateY(0)", opacity: 1 },
        { transform: `translateY(${-vh / 2}px)`, opacity: 0.2 }
      ],
      { duration: 480, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "forwards" }
    );
    bot.animate(
      [
        { transform: "translateY(0)", opacity: 1 },
        { transform: `translateY(${vh / 2}px)`, opacity: 0.2 }
      ],
      { duration: 480, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "forwards" }
    );
    setTimeout(() => { if (runId === vtRunId) layer.innerHTML = ""; }, 540);
  };

  if (document.startViewTransition) {
    try {
      const vt = document.startViewTransition(commit);
      vt.ready.then(() => {
        if (runId !== vtRunId) return;
        document.documentElement.animate(
          { clipPath: ["inset(50% 0 50% 0)", "inset(0 0 0 0)"] },
          { duration: 480, easing: "cubic-bezier(0.22, 1, 0.36, 1)", pseudoElement: "::view-transition-new(root)" }
        );
        spawnEdges();
      }).catch(() => {});
      vt.finished.finally(() => { if (runId === vtRunId) layer.innerHTML = ""; });
      setTimeout(() => { if (runId === vtRunId) layer.innerHTML = ""; }, 700);
      return;
    } catch {
      // fall through
    }
  }
  commit();
  spawnEdges();
}

function triggerFooterSync(text) {
  const footer = document.getElementById("realFooter");
  const spBand = document.getElementById("spFooterBand");
  const syncText = document.getElementById("footerSyncText");
  if (!footer || !syncText) return;
  syncText.textContent = text;
  footer.classList.add("is-synced");
  if (spBand) spBand.classList.add("is-synced");
  clearTimeout(syncTimer);
  syncTimer = setTimeout(() => {
    footer.classList.remove("is-synced");
    if (spBand) spBand.classList.remove("is-synced");
  }, 3200);
}

function applyMotion(nextMotion, opts = {}) {
  state.motion = nextMotion === "reduced" ? "reduced" : "full";
  if (isReduced()) waveAmp = 0;
  updateControlsUI();
  syncUrl();
  if (spineCtrl) spineCtrl.rebuild();
  if (opts.fromPrompt) {
    triggerFooterSync(isReduced() ? "Still mode on · Lives here" : "Restored · Lives here");
  }
}

/* 03A live waveform -> flatline loop (exact LOCKED_MOTION_SPEC math) */
function tickWave(now) {
  const reduced = isReduced();
  const targetAmp = reduced ? 0 : 4.2;
  waveAmp += (targetAmp - waveAmp) * (reduced ? 1 : 0.08);
  const t = (now - waveStart) / 1000;
  let d = "M 1 9 H 57";
  if (waveAmp >= 0.05) {
    const pts = [];
    for (let x = 1; x <= 57; x += 2) {
      const norm = (x - 1) / 56;
      const env = Math.sin(norm * Math.PI);
      const y = 9 + Math.sin(norm * Math.PI * 3.5 - t * 3.2) * waveAmp * env;
      pts.push(`${x === 1 ? "M" : "L"} ${x} ${y.toFixed(2)}`);
    }
    d = pts.join(" ");
  }
  document.querySelectorAll("[data-wave-path]").forEach((p) => {
    if (p.dataset.wavePath === "ack") return;
    p.setAttribute("d", d);
  });
  waveRaf = requestAnimationFrame(tickWave);
}

/* 04C Pinch-Corner Specimen Card + ACK-1 */
function mountPrompt04C(ack = false) {
  const root = document.getElementById("livePromptRoot");
  if (!root) return;
  cancelAnimationFrame(promptTimer);
  promptAckMode = ack;
  promptPaused = false;
  promptTotal = ack ? 2800 : 9000;
  promptRemaining = promptTotal;
  promptLastTs = performance.now();

  if (!ack) {
    root.innerHTML = `
    <aside class="lp-04c" role="status" aria-live="polite" data-prompt-code="04C">
      ${CORNER_NOTCH_SVG}
      <span class="lp-sub">MOTION</span>
      <p class="lp-copy">Short on time? Keep the page still.</p>
      <div class="lp-actions">
        <button type="button" class="lp-go" data-prompt-toggle aria-label="Turn on reduced motion (Go still)">
          <svg viewBox="0 0 58 18" aria-hidden="true">
            <path data-wave-path="prompt" d="M 1 9 H 57" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" vector-effect="non-scaling-stroke"/>
          </svg>
          <span>Go still</span>
        </button>
        <button type="button" class="lp-dismiss" data-prompt-dismiss aria-label="Keep moving and dismiss">Keep moving</button>
      </div>
      <div class="lp-progress" aria-hidden="true"><i id="lpBar"></i></div>
    </aside>`;
  } else {
    root.innerHTML = `
    <aside class="lp-04c is-ack" role="status" aria-live="polite" data-prompt-code="04C">
      ${CORNER_NOTCH_SVG}
      <div class="lp-ack-row">
        <div class="lp-ack-left">
          <svg width="42" height="16" viewBox="0 0 58 18" aria-hidden="true" style="flex-shrink:0;color:var(--mono-cobalt)">
            <path data-wave-path="ack" d="M 1 9 H 57" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="square" vector-effect="non-scaling-stroke"/>
          </svg>
          <span class="lp-ack-msg">STILL · Toggle anytime in footer</span>
        </div>
        <button type="button" class="lp-undo" data-prompt-undo aria-label="Undo reduced motion and restore full motion">Undo</button>
      </div>
      <div class="lp-progress" aria-hidden="true"><i id="lpBar"></i></div>
    </aside>`;
  }

  const card = root.querySelector(".lp-04c");
  card.addEventListener("mouseenter", () => { promptPaused = true; });
  card.addEventListener("mouseleave", () => { promptPaused = false; promptLastTs = performance.now(); });
  card.addEventListener("focusin", () => { promptPaused = true; });
  card.addEventListener("focusout", (e) => {
    if (!card.contains(e.relatedTarget)) { promptPaused = false; promptLastTs = performance.now(); }
  });

  const goBtn = card.querySelector("[data-prompt-toggle]");
  if (goBtn) {
    goBtn.addEventListener("click", () => {
      applyMotion("reduced", { fromPrompt: true });
      mountPrompt04C(true);
    });
  }
  const disBtn = card.querySelector("[data-prompt-dismiss]");
  if (disBtn) {
    disBtn.addEventListener("click", closePrompt04C);
  }
  const undoBtn = card.querySelector("[data-prompt-undo]");
  if (undoBtn) {
    undoBtn.addEventListener("click", () => {
      applyMotion("full", { fromPrompt: true });
      closePrompt04C();
    });
  }

  // Keep open during headless ?prompt=1 screenshot verification unless interacted with
  const autoCountdown = params.get("prompt") !== "1" || ack;
  if (autoCountdown) {
    const step = (now) => {
      const dt = Math.max(0, Math.min(80, now - promptLastTs));
      promptLastTs = now;
      if (!promptPaused) promptRemaining -= dt;
      const bar = document.getElementById("lpBar");
      if (bar) bar.style.transform = `scaleX(${Math.max(0, promptRemaining / promptTotal).toFixed(4)})`;
      if (promptRemaining <= 0) {
        closePrompt04C();
        return;
      }
      promptTimer = requestAnimationFrame(step);
    };
    promptTimer = requestAnimationFrame(step);
  }
}

function closePrompt04C() {
  cancelAnimationFrame(promptTimer);
  const root = document.getElementById("livePromptRoot");
  const card = root?.querySelector(".lp-04c");
  state.promptOpen = false;
  updateControlsUI();
  syncUrl();
  if (!card) return;
  card.classList.add("is-exiting");
  setTimeout(() => { root.innerHTML = ""; }, isReduced() ? 10 : 320);
}

/* Variant switcher & keyboard navigation */
function switchVariant(next) {
  const v = normalizeVariant(next);
  if (v === state.variant) return;
  state.variant = v;
  syncUrl();
  mountVariant();
  window.scrollTo({ top: 0, behavior: "instant" });
}

document.getElementById("headerThemeBtn")?.addEventListener("click", () => {
  applyTheme(state.theme === "dark" ? "light" : "dark");
});

document.querySelectorAll("[data-var-btn]").forEach((btn) => {
  btn.addEventListener("click", () => switchVariant(btn.dataset.varBtn));
});
document.getElementById("protoPrev")?.addEventListener("click", () => {
  const idx = VARIANTS.indexOf(state.variant);
  switchVariant(VARIANTS[(idx - 1 + VARIANTS.length) % VARIANTS.length]);
});
document.getElementById("protoNext")?.addEventListener("click", () => {
  const idx = VARIANTS.indexOf(state.variant);
  switchVariant(VARIANTS[(idx + 1) % VARIANTS.length]);
});
document.getElementById("protoThemeBtn")?.addEventListener("click", () => {
  applyTheme(state.theme === "dark" ? "light" : "dark");
});
document.getElementById("protoMotionBtn")?.addEventListener("click", () => {
  applyMotion(isReduced() ? "full" : "reduced");
});
document.getElementById("protoPromptBtn")?.addEventListener("click", () => {
  if (state.promptOpen) {
    closePrompt04C();
  } else {
    state.promptOpen = true;
    updateControlsUI();
    syncUrl();
    mountPrompt04C(false);
  }
});

document.addEventListener("keydown", (e) => {
  const tag = (e.target && e.target.tagName) || "";
  if (tag === "INPUT" || tag === "TEXTAREA" || (e.target && e.target.isContentEditable)) return;
  if (e.key === "ArrowLeft") {
    const idx = VARIANTS.indexOf(state.variant);
    switchVariant(VARIANTS[(idx - 1 + VARIANTS.length) % VARIANTS.length]);
  } else if (e.key === "ArrowRight") {
    const idx = VARIANTS.indexOf(state.variant);
    switchVariant(VARIANTS[(idx + 1) % VARIANTS.length]);
  }
});

/* Initial mount */
mountVariant();
if (state.promptOpen) mountPrompt04C(false);
waveRaf = requestAnimationFrame(tickWave);

window.addEventListener("beforeunload", () => {
  if (waveRaf !== null) cancelAnimationFrame(waveRaf);
  if (spineCtrl) spineCtrl.destroy();
});

/* Expose minimal inspection helper for capture.mjs telemetry */
window.__prefooter161Debug = () => {
  const spine = document.getElementById("spineHost");
  const prompt = document.querySelector(".lp-04c");
  const ctrl03a = document.getElementById("footerMotionBtn");
  const lockup = document.querySelector(".footer-lockup");
  const cliBody = document.querySelector(".cli-body");
  const cliLines = [...document.querySelectorAll(".cli-body .cli-line")];
  const header = document.getElementById("siteHeader");
  let cliDeadVoidPct = null;
  if (cliBody && cliLines.length) {
    const bodyRect = cliBody.getBoundingClientRect();
    const lastRect = cliLines[cliLines.length - 1].getBoundingClientRect();
    const padBottom = parseFloat(getComputedStyle(cliBody).paddingBottom) || 0;
    const emptyBottom = Math.max(0, bodyRect.bottom - padBottom - lastRect.bottom);
    cliDeadVoidPct = Number(((emptyBottom / Math.max(1, bodyRect.height)) * 100).toFixed(1));
  }
  let cvCobaltDeadVoidPct = null;
  const cvTiles = document.querySelector(".cv-tiles");
  const cvCli = document.querySelector(".cv-cli-cantilever .cli-window");
  const cvCobaltBg = document.querySelector(".cv-cobalt-bg");
  if (cvTiles && cvCli && cvCobaltBg) {
    const tilesRect = cvTiles.getBoundingClientRect();
    const cliRect = cvCli.getBoundingClientRect();
    const bgRect = cvCobaltBg.getBoundingClientRect();
    const belowCli = Math.max(0, bgRect.bottom - cliRect.bottom);
    cvCobaltDeadVoidPct = Number(((belowCli / Math.max(1, tilesRect.height + 96)) * 100).toFixed(1));
  }
  return {
    variant: state.variant,
    theme: state.theme,
    motion: state.motion,
    headerMode: header?.getAttribute("data-hdr-mode") || null,
    spineProgress: spine?.dataset.spineProgress || null,
    spineTarget: spine?.dataset.spineTarget || null,
    scrollY: Math.round(window.scrollY),
    maxScroll: Math.max(0, document.documentElement.scrollHeight - window.innerHeight),
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
    cliDeadVoidPct,
    cvCobaltDeadVoidPct,
    innerText: document.body.innerText,
    spineRect: spine ? spine.getBoundingClientRect().toJSON() : null,
    promptRect: prompt ? prompt.getBoundingClientRect().toJSON() : null,
    ctrl03aRect: ctrl03a ? ctrl03a.getBoundingClientRect().toJSON() : null,
    lockupRect: lockup ? lockup.getBoundingClientRect().toJSON() : null
  };
};
