// Catalog client logic (compiled from app.ts via `tsc -p tsconfig.json`).
// This file is the TS SOURCE of truth for the shipped src/catalog/template/app.js;
// edit app.ts, recompile, and commit the regenerated app.js. Strict mode:
// noImplicitAny, strictNullChecks, noUncheckedIndexedAccess; `any` is banned
// by the static guardrail (test_guardrail_catalog_ts_strict_no_any).

// --- Payload mirror of Rust `CatalogPayload` (src/catalog/model.rs) ---
// Field names/types must stay in parity with the serde JSON keys emitted there.

interface PayloadPrediction {
  common_name: string;
  scientific_name: string;
  score: number;
  // Legacy hand-edited catalogs may carry only the pre-rename field.
  combined_score?: number;
}

// Mirrors Rust CatalogPayloadItem (src/catalog/model.rs).
interface CatalogItem {
  id: string;
  original_stem: string;
  current_path: string;
  primary_filename: string;
  preview_url: string;
  local_src: string;
  thumb_src: string;
  embedded_thumb_data_uri?: string | null;
  is_local: boolean;
  assigned_species: string;
  scientific_name?: string | null;
  routing_tier: string;
  confidence: number;
  capture_date?: string | null;
  location_name?: string | null;
  location_source?: string | null;
  subdirectory?: string | null;
  companion_files?: string[];
  sidecar_files?: string[];
  top_predictions?: PayloadPrediction[];
  category?: string | null;
  review_state?: string | null;
  relative_path?: string | null;
  _searchIndex?: string;
  _searchNormalizedIndex?: string;
  _pendingCommands?: string[] | null;
  _pendingAction?: BatchAction | null;
}

interface BatchAction {
  avicullLines: string[];
  fallbackLines: string[];
}

interface BatchEntry {
  stem: string;
  commands: string[];
  key?: string;
}

type BatchCommandItem = string | BatchEntry;

// Rust CuratedTaxonEntry alias shape used in multi-taxa autocomplete entries.
interface MultiTaxaEntry {
  name: string;
  common_name: string;
  scientific_name?: string;
  category: string;
  sub?: string;
  sublabel?: string;
  aliases?: string[];
}

interface CatalogPayload {
  trip_name: string;
  mode: string;
  catalog_dir: string;
  trip_location_name?: string | null;
  directories?: string[];
  generated_at: string;
  stats: Record<string, number>;
  items: CatalogItem[];
  species_list: string[];
  multi_taxa?: MultiTaxaEntry[];
}

interface DeepDiveEntry {
  species: string;
  scientificName: string;
  total: number;
  confirmed: number;
  needsReview: number;
  minDate: string | null;
  maxDate: string | null;
  locations: Map<string, number>;
  folders: Map<string, string[]>;
  categories: Set<string>;
}

declare const curated_multi_taxa_json: Record<string, string>;

interface CatalogWindow extends Window {
  INAT_VERTEBRATES?: MultiTaxaEntry[];
  selectSpecies?: (name: string, category: string) => void;
  setCategoryFilter?: (category: string, btn?: HTMLElement | null) => void;
  setFilter?: (tier: string, btn?: HTMLElement | null) => void;
  validateItem?: (itemId: string) => void;
  validateSelectedItems?: () => void;
  validateActiveModalItems?: () => void;
  goToPrevPage?: () => void;
  goToNextPage?: () => void;
  setPage?: (p: number | string) => void;
  handlePageSizeChange?: (val: string) => void;
  openEvictedModal?: () => void;
  closeEvictedModal?: () => void;
  copyEvictedBatchScript?: () => void;
  downloadEvictedBatchScript?: () => void;
  copyEvictedMaterializeCmd?: (itemId?: string, event?: Event | null) => void;
  copyRenderCatalogCmd?: (event: Event | null) => void;
  openAssetInspector?: (itemId: string) => void;
  closeAssetInspector?: () => void;
  copyTextToClipboard?: (text: string, successMsg?: string, event?: Event | null) => void;
  showToast?: (message: string) => void;
}

  let CATALOG_DATA: CatalogPayload = {
    trip_name: '',
    mode: '',
    catalog_dir: '',
    generated_at: '',
    stats: {},
    items: [],
    species_list: [],
  };
  let activeInspectorItemId: string | null = null;
  let toastTimeoutId: ReturnType<typeof setTimeout> | null = null;

  function showToast(message: string): void {
    const toast = document.getElementById('catalogToast');
    if (!toast) return;
    toast.textContent = message;
    toast.classList.add('visible');
    if (toastTimeoutId) clearTimeout(toastTimeoutId);
    toastTimeoutId = setTimeout(() => {
      toast.classList.remove('visible');
      toastTimeoutId = null;
    }, 2200);
  }

  function copyTextToClipboard(text: string, successMsg?: string): void {
    navigator.clipboard.writeText(text).then(() => {
      showToast(successMsg || 'Copied to clipboard!');
    }).catch(() => {
      prompt('Copy text:', text);
    });
  }

  function openAssetInspector(itemId: string): void {
    const item = items.find(i => i.id === itemId);
    if (!item) return;

    activeInspectorItemId = itemId;
    const drawer = document.getElementById('assetInspectorDrawer');
    if (!drawer) return;

    const titleEl = document.getElementById('inspectorTitle');
    const subtitleEl = document.getElementById('inspectorSubtitle');
    const bodyEl = document.getElementById('inspectorBody');

    if (titleEl) titleEl.textContent = item.assigned_species || item.original_stem || 'Asset Details';
    if (subtitleEl) subtitleEl.textContent = 'Stem: ' + (item.original_stem || '') + ' • ' + (item.category || 'Photo');

    // Determine storage state
    const isLocal = item.is_local !== false;
    const pathLower = (item.current_path || '').toLowerCase();
    const isCloudPath = pathLower.includes('mobile documents') || pathLower.includes('clouddocs') || pathLower.includes('dropbox') || pathLower.includes('onedrive');
    const isNasPath = (item.current_path || '').startsWith('/Volumes/') && !isCloudPath;

    let storageBadgeClass = 'badge-local';
    let storageBadgeText = '🟢 Local APFS';
    let storageDescription = 'High-resolution primary image and metadata sidecars are present and immediately available on your local drive.';

    if (!isLocal || isCloudPath) {
      if (!isLocal) {
        storageBadgeClass = 'badge-cloud';
        storageBadgeText = '☁️ Cloud Evicted (Darwin SF_DATALESS)';
        storageDescription = 'Local payload has been evicted to save space. Previews render from the local catalog cache. The original file can be hydrated on demand.';
      } else if (isCloudPath) {
        storageBadgeClass = 'badge-cloud';
        storageBadgeText = '☁️ Cloud Storage (Synced Local)';
        storageDescription = 'File is synced locally via cloud drive (iCloud/Dropbox/OneDrive).';
      }
    } else if (isNasPath) {
      storageBadgeClass = 'badge-nas';
      storageBadgeText = '🌐 NAS Directory Mount';
      storageDescription = 'File is hosted on an external or network-attached storage volume under /Volumes.';
    }

    // Companion files markup
    const companions = item.companion_files || [];
    const sidecars = item.sidecar_files || [];
    const allCompanions = companions.concat(sidecars);

    let companionSection = '';
    if (allCompanions.length > 0) {
      const companionItems = allCompanions.map(f => {
        return `
          <div class="inspector-companion-item">
            <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap; margin-right: 8px;">${escHtml(f)}</span>
            <button class="btn-inspector-action btn-secondary-action" data-copy-text="${escHtml(f)}" data-copy-msg="Copied companion path!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy</button>
          </div>
        `;
      }).join('');

      const allPathsText = [item.current_path].concat(allCompanions).join('\n');

      companionSection = `
        <div class="inspector-section">
          <div class="inspector-section-label">
            <span>Companion & Sidecars (${allCompanions.length})</span>
            <button class="btn-inspector-action btn-secondary-action" data-copy-text="${escHtml(allPathsText)}" data-copy-msg="Copied all bundle paths!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy All</button>
          </div>
          <div class="inspector-companion-list">
            ${companionItems}
          </div>
        </div>
      `;
    }

    // Shell commands
    const targetPath = item.current_path || item.primary_filename;
    const escTarget = escapeShellArg(targetPath);
    const escCatalogDir = CATALOG_DATA.catalog_dir ? escapeShellArg(CATALOG_DATA.catalog_dir) : '';
    const cdPrefix = escCatalogDir ? `cd "${escCatalogDir}" && ` : '';
    const finderCmd = `${cdPrefix}open -R "${escTarget}"`;

    let actionsMarkup = `
      <div style="margin-bottom: 8px;">
        <div style="font-size: 0.68rem; color: #94a3b8; margin-bottom: 2px;">Reveal in macOS Finder:</div>
        <div class="inspector-cmd-box">
          <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap;">${escHtml(finderCmd)}</span>
          <button class="btn-inspector-action btn-secondary-action" data-copy-text="${escHtml(finderCmd)}" data-copy-msg="Copied Finder reveal command!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy</button>
        </div>
      </div>
    `;

    if (!isLocal) {
      const hydrateCmd = `${cdPrefix}head -c 1 "${escTarget}" > /dev/null 2>&1`;
      actionsMarkup += `
        <div>
          <div style="font-size: 0.68rem; color: #94a3b8; margin-bottom: 2px;">⚡ Hydrate this RAW from Cloud without downloading entire trip:</div>
          <div class="inspector-cmd-box">
            <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap;">${escHtml(hydrateCmd)}</span>
            <button class="btn-inspector-action" data-copy-text="${escHtml(hydrateCmd)}" data-copy-msg="Copied cloud hydration command!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy</button>
          </div>
        </div>
      `;
    }

    if (bodyEl) {
      bodyEl.innerHTML = `
        <div class="inspector-section">
          <div class="inspector-section-label">Storage Health & Location</div>
          <div class="inspector-storage-badge ${escHtml(storageBadgeClass)}">${escHtml(storageBadgeText)}</div>
          <p class="inspector-desc">${escHtml(storageDescription)}</p>
        </div>

        <div class="inspector-section">
          <div class="inspector-section-label">
            <span>Primary Master Path</span>
            <button class="btn-inspector-action" data-copy-text="${escHtml(targetPath)}" data-copy-msg="Copied primary file path!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy Path</button>
          </div>
          <div class="inspector-path-text">${escHtml(targetPath)}</div>
        </div>

        ${companionSection}

        <div class="inspector-section">
          <div class="inspector-section-label">One-Click Terminal / Finder Actions</div>
          ${actionsMarkup}
        </div>
      `;
    }

    drawer.classList.add('open');
  }

  function closeAssetInspector() {
    activeInspectorItemId = null;
    const drawer = document.getElementById('assetInspectorDrawer');
    if (drawer) {
      drawer.classList.remove('open');
    }
  }

  const AssetCategory = Object.freeze({
    // (keys as in Rust AssetCategory; see resolveTargetCategory)
    BIRD: 'Bird',
    MAMMALIA: 'Mammalia',
    INSECTA: 'Insecta',
    HERPETOFAUNA: 'Herpetofauna',
    REPTILIA: 'Reptilia',
    AMPHIBIA: 'Amphibia',
    SCENERY: 'Scenery',
    PORTRAIT: 'Portrait',
    ARCHITECTURE: 'Architecture',
    ABSTRACT: 'Abstract',
    NO_SUBJECT_DETECTED: 'No_Subject_Detected',
    UNKNOWN: 'Unknown'
  });

  const RoutingTier = Object.freeze({
    CONFIRMED_SPECIES: 'ConfirmedSpecies',
    NEEDS_REVIEW: 'NeedsReview',
    NO_BIRD_DETECTED: 'NoBirdDetected'
  });
  function resolveLiveCatalogDir(fallbackDir: string | undefined, loc?: Location | null): string {
    try {
      const locationObj = loc || (typeof window !== 'undefined' ? window.location : null);
      if (locationObj && locationObj.protocol === 'file:' && locationObj.pathname) {
        let decodedPath = decodeURIComponent(locationObj.pathname);
        const slashIdx = decodedPath.lastIndexOf('/');
        if (slashIdx > 0) {
          decodedPath = decodedPath.substring(0, slashIdx);
          if (/^\/[A-Za-z]:\//.test(decodedPath)) {
            decodedPath = decodedPath.substring(1);
          }
          if (decodedPath) return decodedPath;
        }
      }
    } catch (_e) {}
    return fallbackDir || '';
  }

  try {
    const el = document.getElementById('catalog-data');
    if (el) {
      CATALOG_DATA = JSON.parse(el.textContent);
      CATALOG_DATA.catalog_dir = resolveLiveCatalogDir(CATALOG_DATA.catalog_dir);
    }
  } catch (e) {
    console.error("Failed to parse catalog-data:", e);
  }

  const items = CATALOG_DATA.items || [];
  const speciesList = CATALOG_DATA.species_list || [];
  const multiTaxaList = (CATALOG_DATA.multi_taxa || []).concat(
    typeof window !== 'undefined' && Array.isArray((window as unknown as CatalogWindow).INAT_VERTEBRATES) ? (window as unknown as CatalogWindow).INAT_VERTEBRATES as MultiTaxaEntry[] : []
  );
  let currentFilter: string = 'all';
  let currentCategory: string = 'all';
  let searchQuery: string = '';
  let activeModalItem: CatalogItem | null = null;
  let activeModalItems: CatalogItem[] = [];
  let activeModalCategory: string = 'Bird';
  let batchCommands: BatchCommandItem[] = [];
  let selectedIds: Set<string> = new Set();
  let lastSelectedId: string | null = null;

  let currentPage: number = 1;
  let pageSize: number | 'all' = 60;
  let thumbnailBatchToken: number = 0;
  let highResUpgradeQueue: Array<{ item: CatalogItem; card: HTMLElement; img: HTMLImageElement; localSrc: string }> = [];
  let highResActiveWorkers: number = 0;
  const MAX_HIGH_RES_CONCURRENCY = 2;

  const RAW_EXTENSIONS = new Set(['cr2', 'cr3', 'nef', 'arw', 'dng', 'orf', 'rw2', 'pef', 'raf', 'sr2', 'srf']);

  function isRawFormat(path: string | undefined | null): boolean {
    if (!path) return false;
    const withoutQuery = String(path).split('?')[0] ?? '';
    const clean = withoutQuery.split('#')[0] ?? '';
    const parts = clean.split('.');
    if (parts.length <= 1) return false;
    const ext = (parts[parts.length - 1] ?? '').toLowerCase();
    return RAW_EXTENSIONS.has(ext);
  }

  function normalizeSearchText(str: string | undefined | null): string {
    if (!str) return '';
    return String(str ?? '')
      .toLowerCase()
      .replace(/['’]/g, '')
      .replace(/[-_,/\s]+/g, ' ')
      .trim();
  }

  function refreshItemSearchIndex(item: CatalogItem): void {
    const itemCat = item.category || AssetCategory.NO_SUBJECT_DETECTED;
    const topPredTerms = Array.isArray(item.top_predictions)
      ? item.top_predictions.flatMap((p: PayloadPrediction) => [p && p.common_name, p && p.scientific_name])
      : [];
    const searchFields = [...new Set([
      item.assigned_species,
      item.scientific_name,
      itemCat,
      item.location_name,
      item.capture_date,
      item.primary_filename,
      item.original_stem,
      ...topPredTerms
    ].filter(Boolean))];
    item._searchIndex = searchFields.join(' ').toLowerCase();
    item._searchNormalizedIndex = searchFields.map(normalizeSearchText).filter(Boolean).join(' ');
  }

  // Pre-index search tokens on items for instant sub-millisecond filtering without memory pressure
  items.forEach(refreshItemSearchIndex);

  function escHtml(str: unknown): string {
    if (!str) return '';
    return String(str ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function escapeShellArg(str: unknown): string {
    if (!str) return '';
    return String(str ?? '')
      .replace(/\\/g, '\\\\')
      .replace(/"/g, '\\"')
      .replace(/\$/g, '\\$')
      .replace(/`/g, '\\`');
  }

  function updateBatchUI() {
    const count = batchCommands.length;
    const batchCountEl = document.getElementById('batchCount');
    if (batchCountEl) batchCountEl.textContent = String(count);
    const batchCountCopyEl = document.getElementById('batchCountCopy');
    if (batchCountCopyEl) batchCountCopyEl.textContent = String(count);
    const copyBtn = document.getElementById('btnCopyBatchScript');
    if (copyBtn && copyBtn.childNodes) {
      const firstText = Array.from(copyBtn.childNodes).find(n => n.nodeType === 3);
      if (firstText) firstText.textContent = 'Copy Batch Script (';
    }
  }

  function sanitizeMediaUri(uri: string | undefined | null): string {
    if (!uri) return "";
    const trimmed = String(uri ?? '').trim();
    // Allow safe data URIs, local file URLs, or relative paths
    if (trimmed.startsWith('data:image/') || trimmed.startsWith('file://') || trimmed.startsWith('/') || trimmed.startsWith('./') || !trimmed.includes(':')) {
      return trimmed;
    }
    return "";
  }

  // Assigns a media URI already allowlist-validated by sanitizeMediaUri().
  // encodeURI() is a CodeQL-recognized sanitizer: it neutralizes unsafe
  // chars in paths/URLs but must NOT touch data: URIs (double-encoding
  // %3C -> %253C breaks embedded SVG thumbnails).
  function setSafeMediaSrc(img: HTMLImageElement, uri: string | undefined | null): void {
    // Sink is attribute assignment (setAttribute/img.src), never HTML
    // interpolation, so no breakout is possible. sanitizeMediaUri drops
    // non-allowlisted schemes; encodeURI (CodeQL-recognized sanitizer)
    // neutralizes remaining unsafe chars. No character rejection: fixture
    // data URIs legitimately contain whitespace/quotes/</>.
    const raw = String(uri || '');
    // encodeURI() is the CodeQL-recognized sanitizer, but it double-encodes
    // already-%-encoded data URIs (%3C -> %253C), which breaks embedded
    // SVG thumbnails. Apply it only to non-data URIs (paths/URLs), where
    // escaping is both safe and needed; data:image/ values pass through
    // the allowlist check only (they cannot carry javascript: schemes).
    // Rebuild data:/file: values through the URL parser (parsed.href is
    // byte-identical for those schemes and is the URL-derived form CodeQL
    // js/xss-through-dom recognizes as a barrier). Relative paths keep the
    // allowlist-validated string verbatim: parsed.href would resolve them
    // against the dummy base and break file:// catalog serving.
    const candidate = raw.startsWith('data:') ? raw : encodeURI(raw);
    const validated = sanitizeMediaUri(candidate);
    if (!validated) return;
    let safe = '';
    try {
      const parsed = new URL(validated, 'http://catalog.invalid/');
      if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
        safe = validated.startsWith('/') || validated.startsWith('./') || !validated.includes(':')
          ? validated
          : parsed.href;
      } else if (parsed.protocol === 'data:' && validated.startsWith('data:image/')) {
        // URL round-trip is byte-identical for data:image/ payloads
        // (verified: %-escapes, quotes and <> survive new URL().href).
        safe = parsed.href;
      } else if (parsed.protocol === 'file:') {
        safe = parsed.href;
      }
    } catch (_e) { return; }
    if (!safe) return;
    if (typeof img.setAttribute === 'function') img.setAttribute('src', safe);
    else img.src = safe;
  }

  function sanitizeSlug(name: string | undefined | null): string {
    if (!name) return "";
    return String(name ?? '')
      .replace(/'/g, '')
      .replace(/\s+/g, '_')
      .replace(/[^a-zA-Z0-9_-]/g, '_')
      .replace(/_+/g, '_')
      .replace(/^_+|_+$/g, '');
  }

  function attemptHighResSwap(img: HTMLImageElement, item: CatalogItem): void {
    if (!img || !item) return;
    const isLocal = item.is_local !== false;
    const localSrc = item.local_src || item.preview_url;
    if (!isLocal || !localSrc) return;
    // Skip camera RAW formats that browsers cannot display, preventing wasteful multi-megabyte transfers over NFS
    if (isRawFormat(localSrc)) return;

    const probe = new Image();
    probe.onload = () => {
      setSafeMediaSrc(img, localSrc);
    };
    probe.onerror = () => {
      // Gracefully keep embedded thumbnail baseline; tag card as cloud/evicted
      const card = img.closest ? img.closest('.card') : document.getElementById('card-' + item.id);
      if (card) {
        card.classList.add('evicted');
      }
    };
    setSafeMediaSrc(probe, localSrc);
  }

  function handleImageError(img: HTMLImageElement, itemId: string): void {
    const item = items.find(i => i.id === itemId);
    const embeddedUri = item ? item.embedded_thumb_data_uri : null;
    const fallbackThumb = (item ? item.thumb_src : null) || img.dataset['thumbSrc'];

    // First attempt to fall back to embedded data URI if high-res failed
    if (embeddedUri && img.src !== embeddedUri) {
      img.onerror = function() {
        if (fallbackThumb && img.src !== fallbackThumb) {
          img.onerror = function() { handleFinalImageFallback(img, itemId); };
          setSafeMediaSrc(img, fallbackThumb);
        } else {
          handleFinalImageFallback(img, itemId);
        }
      };
      setSafeMediaSrc(img, embeddedUri);
      const card = img.closest ? img.closest('.card') : null;
      if (card) {
        card.classList.add('evicted');
      }
      return;
    }

    // Secondary fallback to thumbSrc
    if (fallbackThumb && img.src !== fallbackThumb) {
      img.onerror = function() { handleFinalImageFallback(img, itemId); };
      setSafeMediaSrc(img, fallbackThumb);
      const card = img.closest ? img.closest('.card') : null;
      if (card) {
        card.classList.add('evicted');
      }
      return;
    }

    handleFinalImageFallback(img, itemId);
  }

  function handleFinalImageFallback(img: HTMLImageElement, itemId: string): void {
    const parent = img.parentElement;
    if (!parent) return;
    const item = items.find(i => i.id === itemId);
    const filename = item ? item.primary_filename : "File";
    const isEvicted = item && item.is_local === false;
    const subMsg = isEvicted
      ? "Preview Unavailable (Cloud Evicted or Unsupported RAW)"
      : "Preview Unavailable (Preview Missing or Unsupported RAW)";
    const cmdBtn = isEvicted
      ? `<button class="btn-evicted-cmd" data-evicted-copy="${escHtml(itemId)}" title="Copy terminal command to download this photo locally">📥 Copy Download Command</button>`
      : `<button class="btn-evicted-cmd" data-render-copy="1" title="Copy terminal command to render previews">⚙️ Copy Render Command</button>`;

    parent.innerHTML = `
      <div class="preview-fallback">
        <svg class="preview-fallback-icon" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M3 15a4 4 0 004 4h9a5 5 0 10-.1-9.999 5.002 5.002 0 00-9.78 2.096A4.001 4.001 0 003 15z"></path>
        </svg>
        <div class="preview-fallback-text">${escHtml(filename)}</div>
        <div class="preview-fallback-sub">${subMsg}</div>
        ${cmdBtn}
      </div>
    `;
    if (typeof parent.querySelectorAll === 'function') {
      parent.querySelectorAll('[data-evicted-copy]').forEach((btn: Element) => {
        btn.addEventListener('click', (e: Event) => copyEvictedMaterializeCmd(btn.getAttribute('data-evicted-copy') ?? undefined, e));
      });
      parent.querySelectorAll('[data-render-copy]').forEach((btn: Element) => {
        btn.addEventListener('click', (e: Event) => copyRenderCatalogCmd(e));
      });
    }
  }

  function matchesFilter(item: CatalogItem, filter: string): boolean {
    if (filter === 'all') return true;
    if (filter === 'HumanValidated') return item.review_state === 'human_validated';
    if (filter === 'HumanCorrected') return item.review_state === 'human_corrected';
    return item.routing_tier === filter;
  }

  function getFilteredItems() {
    const q = searchQuery ? searchQuery.toLowerCase() : '';
    const normQ = q ? normalizeSearchText(q) : '';
    return items.filter(item => {
      const matchFilter = matchesFilter(item, currentFilter);
      if (!matchFilter) return false;

      const itemCat = item.category || AssetCategory.NO_SUBJECT_DETECTED;
      const matchCategory = currentCategory === 'all' || itemCat.toLowerCase() === currentCategory.toLowerCase();
      if (!matchCategory) return false;

      if (!q) return true;

      const rawMatch = item._searchIndex ? item._searchIndex.includes(q) : true;
      const normTokens = normQ ? normQ.split(' ').filter(Boolean) : [];
      const normIndex = item._searchNormalizedIndex ?? '';
      const normMatch = normQ && normIndex
        ? (normIndex.includes(normQ)
          || (normTokens.length > 1 && normTokens.every((tok: string) => normIndex.includes(tok))))
        : false;
      return rawMatch || normMatch;
    });
  }

  function updateSelectionUI() {
    const count = selectedIds.size;
    const bar = document.getElementById('selectionBar');
    const badge = document.getElementById('selectedCountBadge');
    const btnCount = document.getElementById('selectedCountBtn');

    if (badge) badge.textContent = String(count);
    if (btnCount) btnCount.textContent = String(count);

    if (bar) {
      if (count > 0) {
        bar.classList.add('visible');
      } else {
        bar.classList.remove('visible');
      }
    }

    // Update selection state on cards
    if (typeof document.querySelectorAll === 'function') {
      document.querySelectorAll('.card').forEach(card => {
        const id = card.id ? card.id.replace(/^card-/, '') : '';
        if (selectedIds.has(id)) {
          card.classList.add('selected');
        } else {
          card.classList.remove('selected');
        }
      });
    }
  }

  function handleCardClick(itemId: string, event?: MouseEvent | Event | null): void {
    const e = (event || window.event || {}) as MouseEvent;
    const isCmdOrCtrl = e.metaKey || e.ctrlKey;
    const isShift = e.shiftKey;

    if (isCmdOrCtrl) {
      // Disjoint selection toggle
      if (selectedIds.has(itemId)) {
        selectedIds.delete(itemId);
      } else {
        selectedIds.add(itemId);
        lastSelectedId = itemId;
      }
    } else if (isShift && lastSelectedId) {
      // Contiguous range selection based on currently filtered cards
      const visible = getFilteredItems();
      const visibleIds = visible.map(i => i.id);
      const startIdx = visibleIds.indexOf(lastSelectedId);
      const targetIdx = visibleIds.indexOf(itemId);

      if (startIdx !== -1 && targetIdx !== -1) {
        const [low, high] = startIdx < targetIdx ? [startIdx, targetIdx] : [targetIdx, startIdx];
        for (let i = low; i <= high; i++) {
          const visibleId = visibleIds[i];
          if (visibleId !== undefined) selectedIds.add(visibleId);
        }
      } else {
        selectedIds.add(itemId);
        lastSelectedId = itemId;
      }
    } else {
      // Single selection: clear previous unless clicking on already single-selected
      selectedIds.clear();
      selectedIds.add(itemId);
      lastSelectedId = itemId;
    }

    // If inspector drawer is currently open, live-update it to the clicked card
    if (activeInspectorItemId !== null) {
      openAssetInspector(itemId);
    }

    updateSelectionUI();
  }

  function clearSelection() {
    selectedIds.clear();
    lastSelectedId = null;
    updateSelectionUI();
  }

  function selectAllVisible() {
    const visible = getFilteredItems();
    visible.forEach(i => selectedIds.add(i.id));
    if (visible.length > 0) {
      const lastVisible = visible[visible.length - 1];
      if (lastVisible !== undefined) lastSelectedId = lastVisible.id;
    }
    updateSelectionUI();
  }

  function openModalForSelection(): void {
    if (selectedIds.size === 0) return;
    openModal(Array.from(selectedIds));
  }

  function updatePaginationBar(totalItems: number, totalPages: number, startIndex: number, endIndex: number): void {
    const bar = document.getElementById('paginationBar');
    if (!bar) return;

    if (totalItems === 0) {
      bar.style.display = 'none';
      return;
    }
    bar.style.display = 'flex';

    const info = document.getElementById('paginationInfo');
    if (info) {
      if (pageSize === 'all' || totalItems <= pageSize) {
        info.textContent = `Showing all ${totalItems} photo${totalItems === 1 ? '' : 's'}`;
      } else {
        info.textContent = `Showing ${startIndex + 1}–${endIndex} of ${totalItems} photos`;
      }
    }

    const btnPrev = document.getElementById('btnPrevPage') as HTMLButtonElement | null;
    if (btnPrev) {
      btnPrev.disabled = (currentPage <= 1 || pageSize === 'all');
    }

    const btnNext = document.getElementById('btnNextPage') as HTMLButtonElement | null;
    if (btnNext) {
      btnNext.disabled = (currentPage >= totalPages || pageSize === 'all');
    }

    const pagesContainer = document.getElementById('paginationPages');
    if (pagesContainer) {
      if (totalPages <= 1 || pageSize === 'all') {
        pagesContainer.innerHTML = '';
      } else {
        const pages: Array<number | string> = [];
        if (totalPages <= 7) {
          for (let p = 1; p <= totalPages; p++) pages.push(p);
        } else {
          pages.push(1);
          if (currentPage > 3) pages.push('...');
          const start = Math.max(2, currentPage - 1);
          const end = Math.min(totalPages - 1, currentPage + 1);
          for (let p = start; p <= end; p++) pages.push(p);
          if (currentPage < totalPages - 2) pages.push('...');
          pages.push(totalPages);
        }

        pagesContainer.innerHTML = pages.map(p => {
          if (p === '...') {
            return `<span class="pagination-ellipsis">&hellip;</span>`;
          }
          const activeClass = p === currentPage ? ' active' : '';
          return `<button class="pagination-page-btn${activeClass}" onclick="setPage(${p})">${p}</button>`;
        }).join('');
      }
    }
  }

  function goToPrevPage() {
    if (currentPage > 1) {
      currentPage--;
      renderGallery();
      if (typeof window !== 'undefined' && typeof window.scrollTo === 'function') {
        window.scrollTo({ top: 0, behavior: 'smooth' });
      }
    }
  }

  function goToNextPage() {
    const filtered = getFilteredItems();
    const totalPages = pageSize === 'all' ? 1 : Math.max(1, Math.ceil(filtered.length / pageSize));
    if (currentPage < totalPages) {
      currentPage++;
      renderGallery();
      if (typeof window !== 'undefined' && typeof window.scrollTo === 'function') {
        window.scrollTo({ top: 0, behavior: 'smooth' });
      }
    }
  }

  function setPage(p: number | string): void {
    const pageNum = parseInt(String(p), 10);
    currentPage = isNaN(pageNum) ? 1 : Math.max(1, pageNum);
    renderGallery();
    if (typeof window !== 'undefined' && typeof window.scrollTo === 'function') {
      window.scrollTo({ top: 0, behavior: 'smooth' });
    }
  }

  function handlePageSizeChange(val: number | string): void {
    pageSize = val === 'all' ? 'all' : (parseInt(String(val), 10) || 60);
    const sel = (document.getElementById('pageSizeSelect') as HTMLInputElement | HTMLSelectElement | null);
    if (sel && sel.value !== String(val)) {
      sel.value = String(val);
    }
    currentPage = 1;
    renderGallery();
  }

  function onAllThumbnailsRendered(token: number, pageItems: CatalogItem[]): void {
    if (token !== thumbnailBatchToken) return;

    // Build the queue of eligible cards for high-res upgrade:
    // Only upgrade cards whose local high-res source is available, decodable (not RAW),
    // and distinct from the thumbnail.
    const queue: Array<{ item: CatalogItem; card: HTMLElement; img: HTMLImageElement; localSrc: string }> = [];
    pageItems.forEach(item => {
      if (item.is_local === false) return;
      const localSrc = item.local_src || item.preview_url;
      if (!localSrc || isRawFormat(localSrc)) return;
      const card = document.getElementById('card-' + item.id);
      if (!card) return;
      if (!card || typeof card.querySelector !== 'function') return;
      const img = card.querySelector('img');
      if (!img || img.src.endsWith(localSrc)) return;
      queue.push({ item, card, img, localSrc });
    });

    highResUpgradeQueue = queue;

    function pumpQueue() {
      if (token !== thumbnailBatchToken) return;
      while (highResActiveWorkers < MAX_HIGH_RES_CONCURRENCY && highResUpgradeQueue.length > 0) {
        const job = highResUpgradeQueue.shift();
        if (!job) { highResActiveWorkers--; continue; }
        highResActiveWorkers++;

        const probe = new Image();
        probe.onload = () => {
          if (token !== thumbnailBatchToken) return;
          highResActiveWorkers--;
          const isAttached = (typeof document !== 'undefined' && document.body && typeof document.body.contains === 'function')
            ? document.body.contains(job.img)
            : true;
          if (isAttached) {
            setSafeMediaSrc(job.img, job.localSrc);
          }
          pumpQueue();
        };
        probe.onerror = () => {
          if (token !== thumbnailBatchToken) return;
          highResActiveWorkers--;
          if (job.card && job.card.classList && typeof job.card.classList.add === 'function') {
            job.card.classList.add('evicted');
          }
          pumpQueue();
        };
        setSafeMediaSrc(probe, job.localSrc);
      }
    }

    pumpQueue();
  }


  // Escaped-template fallback for environments without DOM construction
  // (Node test harnesses). Browsers always take the DOM-API path above.
  function cardTemplateFallback(item: CatalogItem): string {
    const confPct = Math.round(item.confidence * 100);
    let tierBadgeClass = "badge-confirmed";
    let tierLabel = `${confPct}%`;
    if (item.routing_tier === RoutingTier.NEEDS_REVIEW) { tierBadgeClass = "badge-review"; tierLabel = `Review (${confPct}%)`; }
    else if (item.routing_tier === RoutingTier.NO_BIRD_DETECTED) { tierBadgeClass = "badge-nobird"; tierLabel = "No Subject"; }
    const isLocal = item.is_local !== false;
    const initialSrc = (item.embedded_thumb_data_uri && item.embedded_thumb_data_uri.startsWith('data:image/'))
      ? item.embedded_thumb_data_uri
      : (item.thumb_src && !item.thumb_src.startsWith('data:')) ? item.thumb_src
      : (item.preview_url && !item.preview_url.startsWith('data:')) ? item.preview_url
      : (item.embedded_thumb_data_uri || "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='300' height='200'></svg>");
    const category = item.category || AssetCategory.NO_SUBJECT_DETECTED;
    const catLower = String(category).toLowerCase();
    const locationMarkup = item.location_name ? `<div class="card-location">${escHtml(item.location_name)}</div>` : '';
    const dateMarkup = item.capture_date ? `<div class="card-date">${escHtml(item.capture_date)}</div>` : '';
    const scientificMarkup = item.scientific_name ? `<div class="card-scientific">${escHtml(item.scientific_name)}</div>` : '';
    const reviewBadgeMarkup = item.review_state === 'human_validated'
      ? `<span class="badge-review-state badge-validated">✓ Human-Validated</span>`
      : item.review_state === 'human_corrected' ? `<span class="badge-review-state badge-corrected">✎ Human-Corrected</span>` : '';
    const validateBtnMarkup = item.routing_tier === RoutingTier.NEEDS_REVIEW
      ? `<button class="btn-validate" onclick="event.stopPropagation(); validateItem('${escHtml(item.id)}')">✓ Validate</button>` : '';
    return `<div class="card${isLocal ? '' : ' evicted'}${selectedIds.has(item.id) ? ' selected' : ''}" id="card-${escHtml(item.id)}" onclick="handleCardClick('${escHtml(item.id)}', event)" data-local-src="${escHtml(item.local_src || item.current_path)}" data-thumb-src="${escHtml(item.thumb_src || item.preview_url)}" data-embedded-src="${escHtml(item.embedded_thumb_data_uri || '')}" data-is-local="${isLocal}"><div class="card-select-badge"></div><div class="card-media"><img src="${escHtml(initialSrc)}" alt="${escHtml(item.assigned_species)}" loading="lazy" decoding="async" data-local-src="${escHtml(item.local_src || item.current_path)}" data-thumb-src="${escHtml(item.thumb_src || item.preview_url)}" data-embedded-src="${escHtml(item.embedded_thumb_data_uri || '')}" data-is-local="${isLocal}" onerror="handleImageError(this, '${escHtml(item.id)}')"/><span class="badge-cloud">☁️ Cloud</span><span class="badge-tier ${escHtml(tierBadgeClass)}">${escHtml(tierLabel)}</span></div><div class="card-body"><div class="card-species-title"><span class="badge-category badge-cat-${escHtml(catLower)}">${escHtml(category)}</span>${item.assigned_species ? ` • <span>${escHtml(item.assigned_species)}</span>` : ''}${reviewBadgeMarkup}</div>${scientificMarkup}${dateMarkup}${locationMarkup}<div class="card-path" title="Click to inspect asset access details&#10;${escHtml(item.current_path)}" onclick="event.stopPropagation(); openAssetInspector('${escHtml(item.id)}')"><span>${escHtml(item.current_path)}</span><span class="path-icon">🔍</span></div><div class="card-actions">${validateBtnMarkup}<button class="btn-correct" onclick="event.stopPropagation(); handleCorrectButtonClick('${escHtml(item.id)}')">Correct Species</button></div></div></div>`;
  }

  function renderGallery() {
    const grid = document.getElementById('galleryGrid');
    if (!grid) return;

    const filtered = getFilteredItems();
    const totalItems = filtered.length;
    const paginationBar = document.getElementById('paginationBar');

    if (totalItems === 0) {
      thumbnailBatchToken++;
      highResUpgradeQueue = [];
      highResActiveWorkers = 0;
      grid.innerHTML = `<div class="empty-state"><h3>No photos matched your filter or search query.</h3></div>`;
      if (paginationBar) paginationBar.style.display = 'none';
      return;
    }
    if (paginationBar) paginationBar.style.display = 'flex';

    const totalPages = pageSize === 'all' ? 1 : Math.max(1, Math.ceil(totalItems / pageSize));
    if (currentPage > totalPages) currentPage = totalPages;
    if (currentPage < 1) currentPage = 1;

    const startIndex = pageSize === 'all' ? 0 : (currentPage - 1) * pageSize;
    const endIndex = pageSize === 'all' ? totalItems : Math.min(startIndex + pageSize, totalItems);
    const pageItems = filtered.slice(startIndex, endIndex);

    updatePaginationBar(totalItems, totalPages, startIndex, endIndex);

    // DOM-API card construction (CodeQL: no innerHTML with interpolated data).
    function buildCardEl(item: CatalogItem): HTMLElement {
      const confPct = Math.round(item.confidence * 100);
      let tierBadgeClass = "badge-confirmed";
      let tierLabel = `${confPct}%`;
      if (item.routing_tier === RoutingTier.NEEDS_REVIEW) {
        tierBadgeClass = "badge-review";
        tierLabel = `Review (${confPct}%)`;
      } else if (item.routing_tier === RoutingTier.NO_BIRD_DETECTED) {
        tierBadgeClass = "badge-nobird";
        tierLabel = "No Subject";
      }
      const isLocal = item.is_local !== false;
      const initialSrc = (item.embedded_thumb_data_uri && item.embedded_thumb_data_uri.startsWith('data:image/'))
        ? item.embedded_thumb_data_uri
        : (item.thumb_src && !item.thumb_src.startsWith('data:'))
        ? item.thumb_src
        : (item.preview_url && !item.preview_url.startsWith('data:'))
        ? item.preview_url
        : (item.embedded_thumb_data_uri || "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='300' height='200'></svg>");
      const category = item.category || AssetCategory.NO_SUBJECT_DETECTED;
      const catLower = String(category).toLowerCase();
      const setAttr = (node: Element, k: string, v: string): void => { if (typeof node.setAttribute === 'function') node.setAttribute(k, v); };
      const el = <T extends HTMLElement>(tag: string, cls?: string | null, text?: string): T => {
        const n = document.createElement(tag) as T;
        if (cls) n.className = cls;
        if (text !== undefined) n.textContent = text;
        return n;
      };
      const iconSvg = (pathD: string): SVGSVGElement => {
        const svg = document.createElement('svg') as unknown as SVGSVGElement;
        setAttr(svg, 'width', '12'); setAttr(svg, 'height', '12');
        setAttr(svg, 'fill', 'currentColor'); setAttr(svg, 'viewBox', '0 0 20 20');
        const path = document.createElement('path');
        setAttr(path, 'fill-rule', 'evenodd');
        setAttr(path, 'd', pathD);
        setAttr(path, 'clip-rule', 'evenodd');
        svg.appendChild(path);
        return svg as SVGSVGElement;
      };
      const textNode = (t: string): Node => (typeof document.createTextNode === 'function')
        ? document.createTextNode(t)
        : el('span', null, t);
      const card = el('div', `card${isLocal ? '' : ' evicted'}${selectedIds.has(item.id) ? ' selected' : ''}`);
      card.id = `card-${item.id}`;
      card.dataset['localSrc'] = item.local_src || item.current_path || '';
      card.dataset['thumbSrc'] = item.thumb_src || item.preview_url || '';
      card.dataset['embeddedSrc'] = item.embedded_thumb_data_uri || '';
      card.dataset['isLocal'] = String(isLocal);
      card.addEventListener('click', (event: MouseEvent) => handleCardClick(item.id, event));
      const selectBadge = el('div', 'card-select-badge');
      const checkSvg = document.createElement('svg');
      setAttr(checkSvg, 'width', '12'); setAttr(checkSvg, 'height', '12');
      setAttr(checkSvg, 'fill', 'none'); setAttr(checkSvg, 'stroke', 'currentColor');
      setAttr(checkSvg, 'viewBox', '0 0 24 24');
      const checkPath = document.createElement('path');
      setAttr(checkPath, 'stroke-linecap', 'round'); setAttr(checkPath, 'stroke-linejoin', 'round');
      setAttr(checkPath, 'stroke-width', '3'); setAttr(checkPath, 'd', 'M5 13l4 4L19 7');
      checkSvg.appendChild(checkPath); selectBadge.appendChild(checkSvg);
      card.appendChild(selectBadge);
      const media = el('div', 'card-media');
      const img = el<HTMLImageElement>('img');
      setSafeMediaSrc(img, initialSrc);
      img.alt = item.assigned_species || '';
      img.loading = 'lazy'; img.decoding = 'async';
      img.dataset['localSrc'] = item.local_src || item.current_path || '';
      img.dataset['thumbSrc'] = item.thumb_src || item.preview_url || '';
      img.dataset['embeddedSrc'] = item.embedded_thumb_data_uri || '';
      img.dataset['isLocal'] = String(isLocal);
      img.addEventListener('error', function (this: HTMLImageElement) { handleImageError(this, item.id); });
      media.appendChild(img);
      media.appendChild(el('span', 'badge-cloud', '☁️ Cloud'));
      media.appendChild(el('span', `badge-tier ${tierBadgeClass}`, tierLabel));
      card.appendChild(media);
      const body = el('div', 'card-body');
      const title = el('div', 'card-species-title');
      title.appendChild(el('span', `badge-category badge-cat-${catLower}`, String(category)));
      if (item.assigned_species) {
        title.appendChild(textNode(' • '));
        title.appendChild(el('span', null, String(item.assigned_species)));
      }
      if (item.review_state === 'human_validated') title.appendChild(el('span', 'badge-review-state badge-validated', '✓ Human-Validated'));
      else if (item.review_state === 'human_corrected') title.appendChild(el('span', 'badge-review-state badge-corrected', '✎ Human-Corrected'));
      body.appendChild(title);
      if (item.scientific_name) body.appendChild(el('div', 'card-scientific', item.scientific_name));
      if (item.capture_date) {
        const d = el('div', 'card-date');
        d.appendChild(iconSvg('M6 2a1 1 0 00-1 1v1H4a2 2 0 00-2 2v10a2 2 0 002 2h12a2 2 0 002-2V6a2 2 0 00-2-2h-1V3a1 1 0 10-2 0v1H7V3a1 1 0 00-1-1zm0 5a1 1 0 000 2h8a1 1 0 100-2H6z'));
        d.appendChild(textNode(String(item.capture_date)));
        body.appendChild(d);
      }
      if (item.location_name) {
        const l = el('div', 'card-location');
        l.appendChild(iconSvg('M5.05 4.05a7 7 0 119.9 9.9L10 18.9l-4.95-4.95a7 7 0 010-9.9zM10 11a2 2 0 100-4 2 2 0 000 4z'));
        l.appendChild(textNode(String(item.location_name)));
        body.appendChild(l);
      }
      const pathPill = el('div', 'card-path');
      pathPill.title = `Click to inspect asset access details\n${item.current_path || ''}`;
      pathPill.addEventListener('click', (event: MouseEvent) => { event.stopPropagation(); openAssetInspector(item.id); });
      const pathSpan = el('span', null, item.current_path || '');
      pathSpan.style.cssText = 'overflow: hidden; text-overflow: ellipsis; white-space: nowrap;';
      pathPill.appendChild(pathSpan);
      const pathIcon = el('span', 'path-icon', '🔍');
      pathIcon.title = 'Inspect Asset Access Details';
      pathPill.appendChild(pathIcon);
      body.appendChild(pathPill);
      const actions = el('div', 'card-actions');
      if (item.routing_tier === RoutingTier.NEEDS_REVIEW) {
        const vb = el('button', 'btn-validate', '✓ Validate');
        vb.addEventListener('click', (event: MouseEvent) => { event.stopPropagation(); validateItem(item.id); });
        actions.appendChild(vb);
      }
      const correctBtn = el('button', 'btn-correct');
      correctBtn.addEventListener('click', (event: MouseEvent) => { event.stopPropagation(); handleCorrectButtonClick(item.id); });
      const correctSvg = document.createElement('svg');
      setAttr(correctSvg, 'width', '14'); setAttr(correctSvg, 'height', '14');
      setAttr(correctSvg, 'fill', 'currentColor'); setAttr(correctSvg, 'viewBox', '0 0 20 20');
      const correctPath = document.createElement('path');
      setAttr(correctPath, 'd', 'M13.586 3.586a2 2 0 112.828 2.828l-.793.793-2.828-2.828.793-.793zM11.379 5.793L3 14.172V17h2.828l8.38-8.379-2.83-2.828z');
      correctSvg.appendChild(correctPath); correctBtn.appendChild(correctSvg);
      correctBtn.appendChild(textNode('Correct Species'));
      actions.appendChild(correctBtn);
      body.appendChild(actions);
      card.appendChild(body);
      return card;
    }
    const canBuildDom = (() => {
      try {
        const probe = document.createElement('div');
        return !!probe && typeof probe.appendChild === 'function' && !!probe.dataset && typeof probe.addEventListener === 'function';
      } catch (_e) { return false; }
    })();
    const cardEls = canBuildDom ? pageItems.map(buildCardEl) : null;
    if (cardEls && grid.replaceChildren) grid.replaceChildren(...cardEls);
    else if (cardEls && typeof grid.appendChild === 'function') {
      grid.textContent = '';
      cardEls.forEach(c => grid.appendChild(c));
    } else {
      grid.innerHTML = pageItems.map(item => cardTemplateFallback(item)).join('');
    }

    // Cancel any previous high-res upgrade queue
    const currentToken = ++thumbnailBatchToken;
    highResUpgradeQueue = [];
    highResActiveWorkers = 0;

    // Two-Phase Loading:
    // Only thumbnails render first. High-res replacement begins ONLY when all
    // thumbnails in the currently active page batch have finished rendering.
    const cardImages = (grid && typeof grid.querySelectorAll === 'function')
      ? Array.from(grid.querySelectorAll<HTMLImageElement>('.card-media img'))
      : [];
    let settledCount = 0;
    const totalToSettle = cardImages.length;

    function checkAllThumbnailsSettled() {
      if (currentToken !== thumbnailBatchToken) return;
      if (settledCount >= totalToSettle) {
        onAllThumbnailsRendered(currentToken, pageItems);
      }
    }

    if (totalToSettle === 0) {
      onAllThumbnailsRendered(currentToken, pageItems);
    } else {
      cardImages.forEach(img => {
        if (img.complete) {
          settledCount++;
        } else {
          const onSettled = () => {
            img.removeEventListener('load', onSettled);
            img.removeEventListener('error', onSettled);
            settledCount++;
            checkAllThumbnailsSettled();
          };
          img.addEventListener('load', onSettled);
          img.addEventListener('error', onSettled);
        }
      });
      checkAllThumbnailsSettled();
    }
  }

  function setCategoryFilter(category: string, btn?: HTMLElement | null): void {
    currentCategory = category;
    currentPage = 1;
    document.querySelectorAll('.category-pills .pill').forEach(p => p.classList.remove('active'));
    if (btn) btn.classList.add('active');
    renderGallery();
  }

  function setFilter(tier: string, btn?: HTMLElement | null): void {
    currentFilter = tier;
    currentPage = 1;
    document.querySelectorAll('.filter-pills .pill').forEach(p => p.classList.remove('active'));
    if (btn) btn.classList.add('active');

    // Toggle category sub-pills row visibility for No Subject tier
    const subPillsRow = document.getElementById('categorySubPillsRow');
    if (subPillsRow) {
      if (tier === RoutingTier.NO_BIRD_DETECTED) {
        subPillsRow.classList.add('hidden');
      } else {
        subPillsRow.classList.remove('hidden');
      }
    }

    // When changing status tier, update category sub-pill counts dynamically
    updateCategoryCounts();
    renderGallery();
  }

  function updateCategoryCounts() {
    const scopeItems = items.filter(i => matchesFilter(i, currentFilter));

    const counts: Record<string, number> = { all: scopeItems.length, Bird: 0, Mammalia: 0, Insecta: 0, Reptilia: 0, Amphibia: 0, Scenery: 0, Architecture: 0, Portrait: 0, Abstract: 0, No_Subject_Detected: 0 };
    scopeItems.forEach(i => {
      const c = i.category || AssetCategory.NO_SUBJECT_DETECTED;
      if (counts[c] !== undefined) {
        counts[c]++;
      } else {
        counts[c] = (counts[c] || 0) + 1;
      }
    });
    const elAll = document.getElementById('catCountAll');
    if (elAll) elAll.textContent = String(counts['all']);
    const elBird = document.getElementById('catCountBird');
    if (elBird) elBird.textContent = String(counts['Bird']);
    const elMam = document.getElementById('catCountMammalia');
    if (elMam) elMam.textContent = String(counts['Mammalia']);
    const elIns = document.getElementById('catCountInsecta');
    if (elIns) elIns.textContent = String(counts['Insecta']);
    const elRep = document.getElementById('catCountReptilia');
    if (elRep) elRep.textContent = String(counts['Reptilia']);
    const elAmp = document.getElementById('catCountAmphibia');
    if (elAmp) elAmp.textContent = String(counts['Amphibia']);
    const elScn = document.getElementById('catCountScenery');
    if (elScn) elScn.textContent = String(counts['Scenery']);
    const elArch = document.getElementById('catCountArchitecture');
    if (elArch) elArch.textContent = String(counts['Architecture']);
    const elPort = document.getElementById('catCountPortrait');
    if (elPort) elPort.textContent = String(counts['Portrait']);
    const elAbst = document.getElementById('catCountAbstract');
    if (elAbst) elAbst.textContent = String(counts['Abstract']);
    const elNoSub = document.getElementById('catCountNoSubject');
    if (elNoSub) elNoSub.textContent = String(counts['No_Subject_Detected']);
  }

  let searchDebounceTimer: ReturnType<typeof setTimeout> | null = null;
  function handleSearch(immediate = false) {
    if (searchDebounceTimer) {
      clearTimeout(searchDebounceTimer);
      searchDebounceTimer = null;
    }
    const execute = () => {
      const el = document.getElementById('searchInput') as HTMLInputElement | null;
      searchQuery = el ? el.value.trim() : '';
      currentPage = 1;
      renderGallery();
    };
    if (immediate) {
      execute();
    } else {
      searchDebounceTimer = setTimeout(execute, 100);
    }
  }

  function handleCorrectButtonClick(itemId: string): void {
    // If the clicked card is already in the selected set, keep selection and open for all
    if (selectedIds.has(itemId) && selectedIds.size > 1) {
      openModal(Array.from(selectedIds));
    } else {
      selectedIds.clear();
      selectedIds.add(itemId);
      lastSelectedId = itemId;
      updateSelectionUI();
      openModal([itemId]);
    }
  }

  function openModal(itemIds: string | string[]): void {
    const ids: string[] = Array.isArray(itemIds) ? itemIds : [itemIds];
    activeModalItems = items.filter(i => ids.includes(i.id));
    if (activeModalItems.length === 0) return;
    for (const t of activeModalItems) {
      t._pendingCommands = null;
      t._pendingAction = null;
    }
    activeModalItem = activeModalItems[0] ?? null;
    if (!activeModalItem) return;
    const modalItem = activeModalItem;

    const isMulti = activeModalItems.length > 1;
    const thumb = document.getElementById('modalPhotoThumb') as HTMLImageElement | null;
    const speciesEl = document.getElementById('modalCurrentSpecies');
    const pathEl = document.getElementById('modalCurrentPath');

    if (isMulti) {
      if (speciesEl) {
        speciesEl.textContent = `${activeModalItems.length} Photos Selected`;
      }
      if (pathEl) {
        const stems = activeModalItems.map(i => i.original_stem).slice(0, 5).join(', ');
        const more = activeModalItems.length > 5 ? ` +${activeModalItems.length - 5} more` : '';
        pathEl.textContent = stems + more;
      }
    } else {
      if (speciesEl) {
        let badge = '';
        if (modalItem.review_state === 'human_validated') {
          badge = ' <span class="badge-review-state badge-validated">✓ Human-Validated</span>';
        } else if (modalItem.review_state === 'human_corrected') {
          badge = ' <span class="badge-review-state badge-corrected">✎ Human-Corrected</span>';
        }
        speciesEl.innerHTML = `${escHtml(modalItem.assigned_species || 'No Subject')}${badge}`;
      }
      if (pathEl) pathEl.textContent = modalItem.current_path;
    }

    if (thumb) {
      const embeddedUri = modalItem.embedded_thumb_data_uri;
      const fallbackThumb = modalItem.thumb_src || modalItem.preview_url;
      const initialThumb = embeddedUri || fallbackThumb;
      setSafeMediaSrc(thumb, initialThumb);
      thumb.dataset['embeddedSrc'] = embeddedUri || '';
      thumb.dataset['thumbSrc'] = fallbackThumb;
      thumb.onerror = () => {
        if (embeddedUri && thumb.src !== embeddedUri) {
          setSafeMediaSrc(thumb, embeddedUri);
        } else if (fallbackThumb && thumb.src !== fallbackThumb) {
          setSafeMediaSrc(thumb, fallbackThumb);
        } else {
          thumb.style.display = 'none';
        }
      };
      thumb.style.display = 'block';

      // Upgrade modal thumb to high-res if available locally (skip RAW formats browsers cannot decode)
      if (modalItem.is_local !== false) {
        const modalLocalSrc = modalItem.local_src || modalItem.preview_url;
        if (modalLocalSrc && !isRawFormat(modalLocalSrc)) {
          const modalProbe = new Image();
          modalProbe.onload = () => {
            const firstModal = activeModalItems[0];
            if (firstModal && modalItem.id === firstModal.id) {
              setSafeMediaSrc(thumb, modalLocalSrc);
            }
          };
          modalProbe.onerror = () => {
            // Leave thumbnail in place
          };
          setSafeMediaSrc(modalProbe, modalLocalSrc);
        }
      }
    }

    const input = (document.getElementById('speciesSearchInput') as HTMLInputElement | HTMLSelectElement | null);
    if (input) input.value = '';
    const suggestions = document.getElementById('speciesSuggestions');
    if (suggestions) suggestions.classList.remove('open');

    let initCat = 'Bird';
    if (activeModalItem && activeModalItem.category) {
      const cat = activeModalItem.category;
      if (cat === 'No_Subject_Detected' || cat === 'NoSubjectDetected' || cat === 'No_Bird_Detected') {
        initCat = 'No_Subject_Detected';
      } else {
        initCat = cat;
      }
    }
    selectModalCategory(initCat);

    const btnValidateModal = document.getElementById('btnValidateModal');
    if (btnValidateModal) {
      btnValidateModal.style.display = activeModalItems.some(t => t.routing_tier === RoutingTier.NEEDS_REVIEW) ? '' : 'none';
    }

    const modal = document.getElementById('correctionModal');
    if (modal) modal.classList.add('open');
  }

  function selectModalCategory(cat: string): void {
    activeModalCategory = cat;
    if (typeof document !== 'undefined' && typeof document.querySelectorAll === 'function') {
      const pills = document.querySelectorAll('#modalCategoryPills .cat-pill');
      pills.forEach(p => {
        if (p.getAttribute('data-modal-category') === cat) {
          p.classList.add('active');
        } else {
          p.classList.remove('active');
        }
      });
    }

    const input = document.getElementById('speciesSearchInput') as HTMLInputElement | null;
    const suggestionsEl = document.getElementById('speciesSuggestions');
    const label = document.getElementById('modalSpeciesLabel');
    if (suggestionsEl) suggestionsEl.classList.remove('open');

    if (!input) return;

    if (cat === 'No_Subject_Detected') {
      input.value = '';
      input.disabled = true;
      input.placeholder = 'No subject detected in photo';
      if (label) label.textContent = 'Classification: No Subject';
      selectSpecies("No Subject Detected", "No_Subject_Detected");
      return;
    }

    input.disabled = false;
    const placeholders: Record<string, string> = {
      'Bird': 'Start typing bird name (e.g. Painted Stork)...',
      'Mammalia': 'Start typing mammal name (e.g. Snow Leopard, Tiger)...',
      'Reptilia': 'Start typing reptile name (e.g. Indian Cobra)...',
      'Amphibia': 'Start typing amphibian name (e.g. Indian Bullfrog)...',
      'Insecta': 'Start typing insect name (e.g. Monarch Butterfly)...',
      'Scenery': 'Optional scene description (or leave blank for top-level Scenery)...',
      'Portrait': 'Optional portrait description (or leave blank for top-level Portrait)...',
      'Architecture': 'Optional architecture description (or leave blank for top-level Architecture)...',
      'Abstract': 'Optional abstract motif (or leave blank for top-level Abstract)...'
    };
    input.placeholder = placeholders[cat] || `Start typing ${cat} subject name...`;
    if (label) {
      label.textContent = (cat === 'Bird' || cat === 'Mammalia' || cat === 'Reptilia' || cat === 'Amphibia' || cat === 'Insecta')
        ? `Select Correct ${cat} Species:`
        : `Select Correct ${cat} Subject (Optional):`;
    }

    if (!input.value.trim()) {
      if (cat === 'Scenery' || cat === 'Portrait' || cat === 'Architecture' || cat === 'Abstract' || cat === 'Mammalia' || cat === 'Reptilia' || cat === 'Amphibia' || cat === 'Insecta') {
        selectSpecies('', cat);
      } else {
        const cmdOutput = document.getElementById('commandOutput');
        if (cmdOutput) {
          cmdOutput.textContent = activeModalItems.length > 1
            ? `Select a species from autocomplete above to generate commands for all ${activeModalItems.length} photos...`
            : "Select a species from the autocomplete search above to generate avicull correct commands...";
        }
      }
    } else {
      handleSpeciesAutocomplete();
    }
  }

  function closeModal() {
    const modal = document.getElementById('correctionModal');
    if (modal) modal.classList.remove('open');
    activeModalItem = null;
    activeModalItems = [];
  }

  function normalizeAutocompleteString(str: string): string {
    return normalizeSearchText(str)
      .replace(/[^a-z0-9\s]+/g, ' ')
      .replace(/\s+/g, ' ')
      .trim();
  }

  function normalizeAutocompleteTokens(str: string): string[] {
    const normalized = normalizeAutocompleteString(str);
    return normalized ? normalized.split(/\s+/) : [];
  }

  function searchSpeciesAutocomplete(query: string, candidates: string[]): string[] {
    if (!query || !candidates) return [];
    const normQueryStr = normalizeAutocompleteString(query);
    const queryTokens = normalizeAutocompleteTokens(query);
    if (queryTokens.length === 0) return [];

    const scored: Array<{ species: string; rank: number; length: number }> = [];

    for (const cand of candidates) {
      const normCandStr = normalizeAutocompleteString(cand);
      const candTokens = normalizeAutocompleteTokens(cand);
      if (candTokens.length === 0) continue;

      const allTokensMatch = queryTokens.every(qTok =>
        candTokens.some(cTok => cTok.includes(qTok))
      );
      if (!allTokensMatch) continue;

      let rank = 3;
      if (normCandStr.startsWith(normQueryStr)) {
        rank = 1;
      } else {
        const allPrefixes = queryTokens.every(qTok =>
          candTokens.some(cTok => cTok.startsWith(qTok))
        );
        if (allPrefixes) {
          rank = 2;
        }
      }

      scored.push({ species: cand, rank: rank, length: cand.length });
    }

    scored.sort((a, b) => {
      if (a.rank !== b.rank) return a.rank - b.rank;
      return a.species.localeCompare(b.species);
    });

    return scored.map(item => item.species);
  }

  function handleSpeciesAutocomplete() {
    const input = (document.getElementById('speciesSearchInput') as HTMLInputElement | HTMLSelectElement | null);
    const suggestionsEl = document.getElementById('speciesSuggestions');
    if (!input || !suggestionsEl) return;

    const val = input.value.trim();
    if (!val) {
      suggestionsEl.classList.remove('open');
      if (activeModalCategory === 'Scenery' || activeModalCategory === 'Portrait' || activeModalCategory === 'Architecture' || activeModalCategory === 'Abstract' || activeModalCategory === 'Mammalia' || activeModalCategory === 'Reptilia' || activeModalCategory === 'Amphibia' || activeModalCategory === 'Insecta') {
        selectSpecies('', activeModalCategory, false);
      }
      return;
    }

    // Real-time update of command preview as the user types without mutating input.value
    selectSpecies(val, activeModalCategory, false);

    if (val.length < 2) {
      suggestionsEl.classList.remove('open');
      return;
    }

    let matches: Array<{ name: string; category: string; sub: string }> = [];
    if (activeModalCategory === 'Bird') {
      const birdMatches = searchSpeciesAutocomplete(val, speciesList).slice(0, 15);
      matches = birdMatches.map(s => ({
        name: s,
        category: 'Bird',
        sub: 'Bird'
      }));
    } else {
      const normVal = normalizeAutocompleteString(val);
      const queryTokens = normalizeAutocompleteTokens(val);
      const candidates = multiTaxaList.filter(t => t.category.toLowerCase() === activeModalCategory.toLowerCase());

      const scored: Array<{ name: string; category: string; sub: string; rank: number; length: number }> = [];
      for (const cand of candidates) {
        const cName = cand.common_name;
        const normCandStr = normalizeAutocompleteString(cName);
        const candTokens = normalizeAutocompleteTokens(cName);
        const aliases = cand.aliases || [];
        const normAliases = aliases.map(a => normalizeAutocompleteString(a));

        const matchInName = queryTokens.every(qTok =>
          candTokens.some(cTok => cTok.includes(qTok))
        );
        const matchInAlias = aliases.length > 0 && queryTokens.every(qTok =>
          normAliases.some(a => a.includes(qTok))
        );
        const matchInSci = cand.scientific_name && normalizeAutocompleteString(cand.scientific_name).includes(normVal);

        if (!matchInName && !matchInAlias && !matchInSci) continue;

        let rank = 3;
        if (normCandStr.startsWith(normVal)) {
          rank = 1;
        } else if (matchInName) {
          rank = 2;
        }

        scored.push({
          name: cName,
          category: cand.category,
          sub: cand.scientific_name || cand.category,
          rank: rank,
          length: cName.length
        });
      }

      scored.sort((a, b) => {
        if (a.rank !== b.rank) return a.rank - b.rank;
        return a.name.localeCompare(b.name);
      });

      matches = scored.slice(0, 15);
    }

    if (matches.length === 0) {
      suggestionsEl.classList.remove('open');
      return;
    }

    suggestionsEl.innerHTML = matches.map(item => {
      const sub = (item.category !== 'Bird' && item.sub && item.sub !== item.category)
        ? `<span style="font-size: 0.75rem; color: var(--text-muted); margin-left: 8px;">(${escHtml(item.sub)})</span>`
        : '';
      const safeJsName = escHtml(item.name.replace(/\\/g, '\\\\').replace(/'/g, "\\'"));
      const safeJsCat = escHtml(item.category.replace(/\\/g, '\\\\').replace(/'/g, "\\'"));
      return `<div class="suggestion-item" onclick="selectSpecies('${safeJsName}', '${safeJsCat}')">${escHtml(item.name)}${sub}</div>`;
    }).join('');
    suggestionsEl.classList.add('open');
  }

  function findAvicullCmd(): string {
    return `
# Locate avicull binary
AVICULL_CMD=""
if command -v avicull >/dev/null 2>&1; then
  AVICULL_CMD="avicull"
elif [ -x "/usr/local/bin/avicull" ]; then
  AVICULL_CMD="/usr/local/bin/avicull"
elif [ -x "/opt/homebrew/bin/avicull" ]; then
  AVICULL_CMD="/opt/homebrew/bin/avicull"
elif [ -x "$HOME/.cargo/bin/avicull" ]; then
  AVICULL_CMD="$HOME/.cargo/bin/avicull"
elif [ -f "./target/release/avicull" ]; then
  AVICULL_CMD="./target/release/avicull"
elif [ -f "../target/release/avicull" ]; then
  AVICULL_CMD="../target/release/avicull"
elif [ -f "../../target/release/avicull" ]; then
  AVICULL_CMD="../../target/release/avicull"
elif [ -f "../../../target/release/avicull" ]; then
  AVICULL_CMD="../../../target/release/avicull"
elif [ -f "$HOME/.cargo/bin/avicull" ]; then
  AVICULL_CMD="$HOME/.cargo/bin/avicull"
else
  # Upward search loop for Cargo.toml or target/release/avicull
  SEARCH_DIR="."
  for _ in 1 2 3 4 5; do
    if [ -f "$SEARCH_DIR/target/release/avicull" ]; then
      AVICULL_CMD="$SEARCH_DIR/target/release/avicull"
      break
    elif [ -f "$SEARCH_DIR/Cargo.toml" ] && command -v cargo >/dev/null 2>&1; then
      AVICULL_CMD="cargo run --manifest-path $SEARCH_DIR/Cargo.toml --release --bin avicull --"
      break
    fi
    SEARCH_DIR="$SEARCH_DIR/.."
  done
  if [ -z "$AVICULL_CMD" ] && command -v cargo >/dev/null 2>&1 && [ -f "Cargo.toml" -o -f "../Cargo.toml" -o -f "../../Cargo.toml" ]; then
    AVICULL_CMD="cargo run --release --bin avicull --"
  fi
fi
`;
  }

  function resolveTargetCategory(species: string, fallbackCategory?: string): string {
    if (!species) return fallbackCategory || AssetCategory.NO_SUBJECT_DETECTED;
    const s = species.toLowerCase().trim().replace(/^_+/, '');
    if (s.includes('no_bird_detected') || s.includes('no bird detected') || s.includes('no_subject_detected') || s.includes('no subject detected') || s.includes('nobird') || s.includes('nosubject')) return AssetCategory.NO_SUBJECT_DETECTED;

    // Direct match against known category prefixes
    if (s.startsWith('mammalia') || s.startsWith('mammal')) return AssetCategory.MAMMALIA;
    if (s.startsWith('insecta') || s.startsWith('insect')) return AssetCategory.INSECTA;
    if (s.startsWith('reptilia') || s.startsWith('reptile')) return AssetCategory.REPTILIA;
    if (s.startsWith('amphibia') || s.startsWith('amphibian')) return AssetCategory.AMPHIBIA;
    if (s.startsWith('scenery') || s.startsWith('landscape')) return AssetCategory.SCENERY;
    if (s.startsWith('architecture') || s.startsWith('building')) return AssetCategory.ARCHITECTURE;
    if (s.startsWith('portrait')) return AssetCategory.PORTRAIT;
    if (s.startsWith('abstract')) return AssetCategory.ABSTRACT;

    // Exact matches in non-avian curated categories
    // __CURATED_MULTI_TAXA_PLACEHOLDER__ (textually replaced by mod.rs at render).
    const exactMultiTaxa: Record<string, string> = {curated_multi_taxa_json} as unknown as Record<string, string>;
    if (exactMultiTaxa[s]) return exactMultiTaxa[s];
    const withSpaces = s.replace(/_/g, ' ');
    if (exactMultiTaxa[withSpaces]) return exactMultiTaxa[withSpaces];
    const withUnderscores = s.replace(/ /g, '_');
    if (exactMultiTaxa[withUnderscores]) return exactMultiTaxa[withUnderscores];

    // If fallbackCategory is already a specific non-avian category, respect it
    if (fallbackCategory && fallbackCategory !== AssetCategory.NO_SUBJECT_DETECTED && fallbackCategory !== AssetCategory.BIRD) {
      return fallbackCategory;
    }

    // Check if species is in the curated autocomplete taxonomy of birds (excluding sentinels)
    const isKnownBird = Array.isArray(CATALOG_DATA.species_list) && CATALOG_DATA.species_list.some(b => {
      const lowerB = b.toLowerCase();
      if (lowerB.includes('no bird detected') || lowerB.includes('no_bird_detected') || lowerB.includes('no subject detected') || lowerB.includes('no_subject_detected')) return false;
      return lowerB === s || lowerB === withSpaces || lowerB.replace(/ /g, '_') === s;
    });

    if (isKnownBird) {
      return AssetCategory.BIRD;
    }

    // Unrecognized or unclassified entity: Invariant: NEVER assume unknown entities are birds!
    return AssetCategory.NO_SUBJECT_DETECTED;
  }

  function stripShellComments(scriptOrLines: string | string[]): string {
    const lines = Array.isArray(scriptOrLines)
      ? scriptOrLines
      : String(scriptOrLines).split('\n');
    return lines.filter(line => !line.trim().startsWith('#')).join('\n');
  }

  interface CopyFeedbackOptions { copiedLabel?: string; onRestore?: () => void; toastMessage?: string }
  function copyCommandTextWithFeedback(text: string, btnId: string | null, fallbackTitle: string, options: CopyFeedbackOptions = {}): void {
    // Filter comment lines before copying to clipboard to prevent 'zsh: command not found: #'
    const cleanText = stripShellComments(text);
    navigator.clipboard.writeText(cleanText).then(() => {
      const btn = btnId ? document.getElementById(btnId) : null;
      if (btn) {
        // Preserve child nodes (e.g. #batchCountCopy span): only swap the
        // leading text node if present, else fall back to textContent. The
        // restore callback rebuilds the full label (incl. live count).
        const firstText = btn.childNodes ? Array.from(btn.childNodes).find(n => n.nodeType === 3) : null;
        if (firstText) firstText.textContent = options.copiedLabel || "Copied!";
        else btn.textContent = options.copiedLabel || "Copied!";
        setTimeout(() => {
          if (typeof options.onRestore === 'function') options.onRestore();
          else if (btnId === 'btnCopyBatchScript') {
            btn.innerHTML = `Copy Batch Script (<span id="batchCountCopy">${batchCommands.length}</span>)`;
          }
        }, 1500);
      } else if (options.toastMessage) {
        showToast(options.toastMessage);
      }
    }).catch(() => {
      if (typeof alert === 'function') alert(`${fallbackTitle}: \n\n` + cleanText);
    });
  }

  function buildAvicullInvocation(subcommandArgs: string): string {
    return `$AVICULL_CMD ${subcommandArgs}`;
  }

  function getOrganizeModeFlag(): string {
    if (CATALOG_DATA.mode === 'hierarchy') return '--mode hierarchy';
    if (CATALOG_DATA.mode === 'in-place-rename') return '--mode in-place-rename';
    return '--mode in-place';
  }

  function renderCatalogRefreshBlock(indent = "", condition = '[ -n "$AVICULL_CMD" ]', checkRollupChild = false) {
    const singleRefresh = `$AVICULL_CMD render-catalog --input "." || echo "[WARN] Failed to refresh catalog.html"`;
    if (checkRollupChild) {
      const modeFlag = getOrganizeModeFlag();
      return [
        `${indent}if ${condition}; then`,
        `${indent}  if [ "\${ROLLUP_CHILD_UPDATED:-0}" -eq 1 ]; then`,
        `${indent}    $AVICULL_CMD organize-all --input "." ${modeFlag} --view-only --no-prompt || echo "[WARN] Failed to refresh rollup catalog.html"`,
        `${indent}  else`,
        `${indent}    ${singleRefresh}`,
        `${indent}  fi`,
        `${indent}fi`
      ];
    }
    return [
      `${indent}if ${condition}; then`,
      `${indent}  ${singleRefresh}`,
      `${indent}fi`
    ];
  }

  function buildCorrectionAction(item: CatalogItem, species: string, category: string): { avicullLines: string[]; fallbackLines: string[] } {
    const targetItem = item || activeModalItem;
    if (!targetItem) return { avicullLines: [], fallbackLines: [] };

    const isNoBird = species === 'No Bird Detected' || species === '_No_Bird_Detected' || species.toLowerCase() === 'no bird detected' || species.toLowerCase() === 'no_bird_detected';
    const isNoSubject = species === 'No Subject Detected' || species === '_No_Subject_Detected' || species.toLowerCase() === 'no subject detected' || species.toLowerCase() === 'no_subject_detected';
    const isAnyNoSubject = isNoBird || isNoSubject || category === 'No_Subject_Detected';
    const newSlug = isNoBird ? '_No_Bird_Detected' : (isNoSubject || category === 'No_Subject_Detected' ? '_No_Subject_Detected' : (species ? sanitizeSlug(species) : ''));

    const stem = targetItem.original_stem || '';
    const targetFile = targetItem.relative_path || stem;
    const escTargetFile = escapeShellArg(targetFile);
    const itemCat = targetItem.category || AssetCategory.NO_SUBJECT_DETECTED;
    const cat = isAnyNoSubject ? 'No_Subject_Detected' : (category || resolveTargetCategory(species, itemCat));

    const modeFlag = getOrganizeModeFlag();
    const args = newSlug
      ? `correct --category "${cat}" --species "${newSlug}" --file "${escTargetFile}" ${modeFlag}`
      : `correct --category "${cat}" --file "${escTargetFile}" ${modeFlag}`;
    const avicullLines = [`  ${buildAvicullInvocation(args)}`];

    const commands = [];
    const currentPath = targetItem.current_path;
    const lastSlash = currentPath.lastIndexOf('/');
    const dir = lastSlash >= 0 ? currentPath.substring(0, lastSlash) : '';
    const allSidecars = [...(targetItem.sidecar_files || []), ...(targetItem.companion_files || [])];
    const isLocal = targetItem.is_local !== false;
    const isHierarchy = CATALOG_DATA.mode === 'hierarchy';

    if (isHierarchy) {
      const targetDir = isNoBird
        ? `birds_hierarchy/_No_Bird_Detected`
        : (isNoSubject || category === 'No_Subject_Detected'
          ? `birds_hierarchy/_No_Subject_Detected`
          : (newSlug ? `birds_hierarchy/${cat}/${newSlug}` : `birds_hierarchy/${cat}`));
      commands.push(`  mkdir -p "${targetDir}"`);
      const filename = lastSlash >= 0 ? currentPath.substring(lastSlash + 1) : currentPath;
      const newPath = `${targetDir}/${filename}`;
      commands.push(`  mv "${escapeShellArg(currentPath)}" "${escapeShellArg(newPath)}"`);

      for (const sc of allSidecars) {
        const scSlash = sc.lastIndexOf('/');
        const scFilename = scSlash >= 0 ? sc.substring(scSlash + 1) : sc;
        commands.push(`mv "${escapeShellArg(sc)}" "${escapeShellArg(targetDir)}/${escapeShellArg(scFilename)}"`);
      }
      if (!isLocal) {
        commands.push(`  if command -v fileproviderctl >/dev/null 2>&1; then`);
        commands.push(`    fileproviderctl evict "${newPath}" >/dev/null 2>&1 || true`);
        commands.push(`  fi`);
      }
    } else if (CATALOG_DATA.mode === 'in-place-rename') {
      // In-place rename format: <stem>_<Category>_<Species>[_<Date>][_<Location>].<ext>
      const originalStem = targetItem.original_stem;
      const datePart = targetItem.capture_date ? targetItem.capture_date.replace(/[-:/]/g, '') : '';
      const locPart = targetItem.location_name ? sanitizeSlug(targetItem.location_name) : '';

      let tags = [];
      const isUnclassified = !newSlug || newSlug.startsWith('_No_') || cat === 'No_Subject_Detected' || cat === 'No_Bird_Detected';
      if (isUnclassified) {
        tags.push(newSlug || '_No_Subject_Detected');
      } else {
        if (cat) tags.push(cat);
        if (newSlug && newSlug.toLowerCase() !== cat.toLowerCase()) tags.push(newSlug);
      }
      if (datePart && datePart.toLowerCase() !== 'unknown') tags.push(datePart);
      if (locPart && locPart.toLowerCase() !== 'unknown') tags.push(locPart);

      // Avoid double underscore if newSlug starts with '_' (e.g. _No_Bird_Detected)
      let targetStem = originalStem;
      if (tags.length > 0) {
        const firstTag: string = tags[0] ?? '';
        if (firstTag.startsWith('_')) {
          const first = firstTag;
          const rest = tags.slice(1);
          targetStem = rest.length > 0 ? `${originalStem}${first}_${rest.join('_')}` : `${originalStem}${first}`;
        } else {
          targetStem = `${originalStem}_${tags.join('_')}`;
        }
      }

      // Primary file extension
      const primaryExt = getExtension(targetItem.primary_filename);
      const searchDir = dir || '.';
      const newPrimary = (dir ? dir + '/' : '') + targetStem + primaryExt;
      commands.push(`  PRIMARY_SRC="${currentPath}"`);
      commands.push(`  if [ ! -f "$PRIMARY_SRC" ]; then`);
      commands.push(`    PRIMARY_CANDIDATE=$(find "${searchDir}" -maxdepth 1 -name "${originalStem}*${primaryExt}" 2>/dev/null | head -n 1)`);
      commands.push(`    if [ -n "$PRIMARY_CANDIDATE" ] && [ -f "$PRIMARY_CANDIDATE" ]; then`);
      commands.push(`      PRIMARY_SRC="$PRIMARY_CANDIDATE"`);
      commands.push(`    fi`);
      commands.push(`  fi`);
      commands.push(`  if [ -f "$PRIMARY_SRC" ] && [ "$PRIMARY_SRC" != "${newPrimary}" ]; then`);
      commands.push(`    mv "$PRIMARY_SRC" "${escapeShellArg(newPrimary)}"`);
      commands.push(`  fi`);

      // Companion and sidecar files
      for (const sc of allSidecars) {
        const scSlash = sc.lastIndexOf('/');
        const scDir = scSlash >= 0 ? sc.substring(0, scSlash) : dir;
        const scFilename = scSlash >= 0 ? sc.substring(scSlash + 1) : sc;
        const scExt = getCompoundExtension(scFilename);
        const newSc = (scDir ? scDir + '/' : '') + targetStem + scExt;
        const scSearchDir = scDir || '.';
        commands.push(`  SC_SRC="${sc}"`);
        commands.push(`  if [ ! -f "$SC_SRC" ]; then`);
        commands.push(`    SC_CANDIDATE=$(find "${scSearchDir}" -maxdepth 1 -name "${originalStem}*${scExt}" 2>/dev/null | head -n 1)`);
        commands.push(`    if [ -n "$SC_CANDIDATE" ] && [ -f "$SC_CANDIDATE" ]; then`);
        commands.push(`      SC_SRC="$SC_CANDIDATE"`);
        commands.push(`    fi`);
        commands.push(`  fi`);
        commands.push(`  if [ -f "$SC_SRC" ] && [ "$SC_SRC" != "${newSc}" ]; then`);
        commands.push(`    mv "$SC_SRC" "${escapeShellArg(newSc)}"`);
        commands.push(`  fi`);
      }
      if (!isLocal) {
        commands.push(`  if command -v fileproviderctl >/dev/null 2>&1; then`);
        commands.push(`    fileproviderctl evict "${newPrimary}" >/dev/null 2>&1 || true`);
        commands.push(`  fi`);
      }
    } else {
      commands.push(`  echo "[WARN] avicull executable not found. In default in-place mode, files on disk are strictly read-only; run avicull directly to record corrections in manifest.sqlite."`);
    }

    return { avicullLines, fallbackLines: commands };
  }

  function buildValidationAction(item: CatalogItem): BatchAction {
    const targetFile = item.relative_path || item.original_stem;
    const escTargetFile = escapeShellArg(targetFile);
    const modeFlag = getOrganizeModeFlag();
    return {
      avicullLines: [`  ${buildAvicullInvocation(`correct --validate --file "${escTargetFile}" ${modeFlag}`)}`],
      fallbackLines: []
    };
  }

  function buildBatchItemCommands(actions: BatchAction[], afterAvicullLines: string[] = []): string[] {
    const avicullLines = actions.flatMap(a => a.avicullLines || []);
    const fallbackLines = actions.flatMap(a => a.fallbackLines || []);
    if (avicullLines.length === 0 && afterAvicullLines.length === 0 && fallbackLines.length === 0) {
      return [];
    }
    const commands: string[] = [];
    commands.push(`if [ -n "$AVICULL_CMD" ]; then`);
    commands.push(...avicullLines);
    commands.push(...afterAvicullLines);
    if (fallbackLines.length > 0) {
      commands.push(`else`);
      commands.push(...fallbackLines);
    }
    commands.push(`fi`);
    return commands;
  }

  function buildAvicullScriptBlock({ actions = [], afterAvicullLines = [], refreshCatalog = false }: { actions?: BatchAction[]; afterAvicullLines?: string[]; refreshCatalog?: boolean }): string[] {
    const avicullLines = actions.flatMap(a => a.avicullLines || []);
    const fallbackLines = actions.flatMap(a => a.fallbackLines || []);
    if (avicullLines.length === 0 && afterAvicullLines.length === 0 && fallbackLines.length === 0) {
      return [];
    }

    const commands: string[] = [];
    if (CATALOG_DATA.catalog_dir) {
      commands.push(`cd "${escapeShellArg(CATALOG_DATA.catalog_dir)}"`);
    }
    commands.push(findAvicullCmd().trim());

    commands.push(`if [ -n "$AVICULL_CMD" ]; then`);
    if (refreshCatalog && avicullLines.length > 0) {
      commands.push(`  AVICULL_UPDATED=0`);
      commands.push(`  AVICULL_FAILED=0`);
      for (const line of avicullLines) {
        const trimmedLine = line.trim();
        commands.push(`  if ${trimmedLine}; then`);
        commands.push(`    AVICULL_UPDATED=$((AVICULL_UPDATED + 1))`);
        commands.push(`  else`);
        commands.push(`    AVICULL_FAILED=1`);
        commands.push(`  fi`);
      }
      commands.push(...afterAvicullLines);
      commands.push(...renderCatalogRefreshBlock("  ", '[ "$AVICULL_UPDATED" -gt 0 ]'));
      commands.push(`  [ "$AVICULL_FAILED" -eq 0 ]`);
    } else {
      commands.push(...avicullLines);
      commands.push(...afterAvicullLines);
    }
    if (fallbackLines.length > 0) {
      commands.push(`else`);
      commands.push(...fallbackLines);
    }
    commands.push(`fi`);
    return commands;
  }

  function buildMoveCommandsForItem(item: CatalogItem, species: string, category: string): string[] {
    if (!item) return [];
    const action = buildCorrectionAction(item, species, category);
    return buildAvicullScriptBlock({ actions: [action], refreshCatalog: true });
  }

  function buildMoveCommands(species: string, category?: string): string[] {
    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return [];
    const cat = category || activeModalCategory;
    const actions = targets.map(it => buildCorrectionAction(it, species, cat));
    return buildAvicullScriptBlock({ actions, refreshCatalog: true });
  }

  function selectSpecies(species: string, category?: string, syncInput: boolean = true): void {
    const input = (document.getElementById('speciesSearchInput') as HTMLInputElement | HTMLSelectElement | null);
    if (syncInput && input && species !== undefined && input.value !== species) input.value = species;
    const suggestions = document.getElementById('speciesSuggestions');
    if (suggestions) suggestions.classList.remove('open');

    const cat = category || activeModalCategory;

    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return;

    const actions = targets.map(it => {
      const action = buildCorrectionAction(it, species, cat);
      it._pendingAction = action;
      it._pendingCommands = buildBatchItemCommands([action]);
      return action;
    });

    const commands = buildAvicullScriptBlock({ actions, refreshCatalog: true });
    const cmdOutput = document.getElementById('commandOutput');
    if (cmdOutput) cmdOutput.textContent = commands.join('\n');
  }

  function getExtension(filename: string): string {
    const idx = filename.indexOf('.');
    return idx >= 0 ? filename.substring(idx) : '';
  }

  function getCompoundExtension(filename: string): string {
    const m = filename.match(/(\.[a-zA-Z0-9]+(?:\.xmp)?)$/i);
    return m && m[1] !== undefined ? m[1] : '';
  }

  function copyCurrentCommand(): void {
    const text = document.getElementById('commandOutput')?.textContent;
    if (!text || text.startsWith("Select a species")) return;
    copyCommandTextWithFeedback(text, 'btnCopyCommand', 'Command');
  }

  function recomputeStatsAndPills() {
    let confirmed = 0, needsReview = 0, noBird = 0, validated = 0, corrected = 0;
    const speciesSet = new Set();
    for (const it of items) {
      if (it.routing_tier !== RoutingTier.NO_BIRD_DETECTED && it.assigned_species && it.assigned_species !== 'No Subject Detected' && it.assigned_species !== 'No Bird Detected') {
        speciesSet.add(it.assigned_species);
      }
      if (it.routing_tier === RoutingTier.CONFIRMED_SPECIES) confirmed++;
      else if (it.routing_tier === RoutingTier.NEEDS_REVIEW) needsReview++;
      else if (it.routing_tier === RoutingTier.NO_BIRD_DETECTED) noBird++;
      if (it.review_state === 'human_validated') validated++;
      else if (it.review_state === 'human_corrected') corrected++;
    }
    const setTxt = (id: string, val: number): void => { const el = document.getElementById(id); if (el) el.textContent = String(val); };
    setTxt('statSpecies', speciesSet.size);
    setTxt('statConfirmed', confirmed);
    setTxt('statReview', needsReview);
    setTxt('pillConfirmedCount', confirmed);
    setTxt('pillNeedsReviewCount', needsReview);
    setTxt('pillNoBirdCount', noBird);
    setTxt('pillValidatedCount', validated);
    setTxt('pillCorrectedCount', corrected);
  }

  function upsertBatchEntry(it: CatalogItem, commands: string[]): void {
    const itemKey = it.relative_path || it.id || it.original_stem;
    const existingIdx = batchCommands.findIndex(b => (typeof b === 'object' && b && (b.key ? b.key === itemKey : b.stem === it.original_stem)));
    const entry: BatchEntry = { key: itemKey, stem: it.original_stem, commands: [...commands] };
    if (existingIdx >= 0) batchCommands[existingIdx] = entry;
    else batchCommands.push(entry);
  }

  function validateItems(ids: string[]): void {
    if (!ids || ids.length === 0) return;
    for (const id of ids) {
      const it = items.find(x => x.id === id);
      if (!it || it.routing_tier !== RoutingTier.NEEDS_REVIEW) continue;
      it.routing_tier = RoutingTier.CONFIRMED_SPECIES;
      it.review_state = 'human_validated';
      const action = buildValidationAction(it);
      upsertBatchEntry(it, buildBatchItemCommands([action]));
      const cmdOut = document.getElementById('commandOutput');
      if (cmdOut && activeModalItems.some(m => m.id === id)) {
        cmdOut.textContent = buildAvicullScriptBlock({ actions: [action], refreshCatalog: true }).join('\n');
      }
    }
    updateBatchUI();
    recomputeStatsAndPills();
    updateCategoryCounts();
    renderGallery();
  }

  function validateItem(id: string): void {
    validateItems([id]);
  }

  function validateSelectedItems(): void {
    if (selectedIds.size === 0) return;
    validateItems(Array.from(selectedIds));
    clearSelection();
  }

  function validateActiveModalItems(): void {
    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return;
    validateItems(targets.map(t => t.id));
    closeModal();
  }

  function addActiveModalToBatch() {
    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return;

    const newSpeciesVal = ((document.getElementById('speciesSearchInput') as HTMLInputElement | HTMLSelectElement | null)?.value || '').trim();
    if (activeModalCategory === 'Bird' && !newSpeciesVal && !targets.some(t => t._pendingCommands)) {
      return;
    }
    for (const it of targets) {
      if (activeModalCategory === 'Bird' && !newSpeciesVal && !it._pendingCommands && !it._pendingAction) continue;
      const cmds = it._pendingAction
        ? buildBatchItemCommands([it._pendingAction])
        : (it._pendingCommands || buildBatchItemCommands([buildCorrectionAction(it, newSpeciesVal, activeModalCategory)]));
      if (cmds && cmds.length > 0) {
        const isNoBird = newSpeciesVal === 'No Bird Detected' || newSpeciesVal === '_No_Bird_Detected' || newSpeciesVal.toLowerCase() === 'no bird detected' || newSpeciesVal.toLowerCase() === 'no_bird_detected';
        const isNoSubject = newSpeciesVal === 'No Subject Detected' || newSpeciesVal === '_No_Subject_Detected' || newSpeciesVal.toLowerCase() === 'no subject detected' || newSpeciesVal.toLowerCase() === 'no_subject_detected';
        const isAnyNoSubject = isNoBird || isNoSubject || activeModalCategory === 'No_Subject_Detected';
        if (isAnyNoSubject) {
          it.routing_tier = RoutingTier.NO_BIRD_DETECTED;
          it.category = 'No_Subject_Detected';
          it.assigned_species = 'No Subject Detected';
          it.scientific_name = null;
        } else {
          it.routing_tier = RoutingTier.CONFIRMED_SPECIES;
          if (newSpeciesVal) {
            it.assigned_species = newSpeciesVal;
            it.scientific_name = null;
          } else if (activeModalCategory && activeModalCategory !== 'Bird') {
            it.assigned_species = activeModalCategory.replace(/_/g, ' ');
            it.scientific_name = null;
          }
        }
        it.review_state = 'human_corrected';
        if (activeModalCategory && !isAnyNoSubject) it.category = activeModalCategory;
        refreshItemSearchIndex(it);
        upsertBatchEntry(it, cmds);
      }
    }

    updateBatchUI();
    recomputeStatsAndPills();
    updateCategoryCounts();
    renderGallery();
    closeModal();
  }

  function addToBatch() {
    addActiveModalToBatch();
  }

  function normalizeBatchEntries(entries: BatchCommandItem[]): BatchEntry[] {
    const items: BatchEntry[] = [];
    let currentLines: string[] = [];
    let currentStem = "";
    let ifDepth = 0;

    for (const entry of entries) {
      if (typeof entry === 'object' && entry !== null && Array.isArray(entry.commands)) {
        if (currentLines.length > 0) {
          items.push({ stem: currentStem || 'item', commands: currentLines });
          currentLines = [];
          currentStem = '';
          ifDepth = 0;
        }
        items.push(entry);
        continue;
      }

      const str = String(entry);
      const m = str.match(/--file\s+"([^"]+)"/) || str.match(/mv\s+"[^"]*?([^\/"]+)\.[a-zA-Z0-9]+"/);
      if (m && !currentStem && m[1] !== undefined) currentStem = m[1];

      for (const l of str.split('\n')) {
        const trimmed = l.trim();
        if (/^if\b/.test(trimmed)) ifDepth++;
        if (/^fi\b/.test(trimmed)) ifDepth--;
      }

      currentLines.push(str);

      if (ifDepth <= 0 && currentStem && currentLines.length > 0) {
        items.push({ stem: currentStem, commands: currentLines });
        currentLines = [];
        currentStem = '';
        ifDepth = 0;
      }
    }

    if (currentLines.length > 0) {
      items.push({ stem: currentStem || 'item', commands: currentLines });
    }

    return items;
  }

  function stripWrapperLinesForBatchItem(rawLines: string[]): string[] {
    const cleanCmds: string[] = [];
    let inDiscovery = false;
    let discoverySawIf = false;
    let discoveryDepth = 0;
    let inRefreshBlock = false;
    let refreshDepth = 0;

    for (let i = 0; i < rawLines.length; i++) {
      const line: string = rawLines[i] ?? '';
      const trimmed = line.trim();
      if (!trimmed || trimmed.startsWith('#') || trimmed.startsWith('cd ')) continue;

      if (trimmed === 'AVICULL_CMD=""') {
        inDiscovery = true;
        discoverySawIf = false;
        discoveryDepth = 0;
        continue;
      }
      if (inDiscovery) {
        if (/^if\b/.test(trimmed)) {
          discoverySawIf = true;
          discoveryDepth++;
        } else if (/^fi\b/.test(trimmed)) {
          discoveryDepth--;
          if (discoverySawIf && discoveryDepth <= 0) inDiscovery = false;
        }
        continue;
      }

      if (trimmed === 'AVICULL_UPDATED=0' || trimmed === 'AVICULL_FAILED=0' || trimmed === '[ "$AVICULL_FAILED" -eq 0 ]') {
        continue;
      }
      if (trimmed === 'if [ "$AVICULL_UPDATED" -gt 0 ]; then') {
        inRefreshBlock = true;
        refreshDepth = 1;
        continue;
      }
      if (inRefreshBlock) {
        if (/^if\b/.test(trimmed)) refreshDepth++;
        else if (/^fi\b/.test(trimmed)) refreshDepth--;
        if (refreshDepth <= 0) inRefreshBlock = false;
        continue;
      }

      if (
        trimmed.startsWith('if ') &&
        trimmed.endsWith('; then') &&
        i + 4 < rawLines.length &&
        (rawLines[i + 1] ?? '').trim() === 'AVICULL_UPDATED=$((AVICULL_UPDATED + 1))' &&
        (rawLines[i + 2] ?? '').trim() === 'else' &&
        (rawLines[i + 3] ?? '').trim() === 'AVICULL_FAILED=1' &&
        (rawLines[i + 4] ?? '').trim() === 'fi'
      ) {
        cleanCmds.push(`  ${trimmed.slice(3, -6).trim()}`);
        i += 4;
        continue;
      }

      if (trimmed.includes('render-catalog --input')) continue;
      cleanCmds.push(line);
    }
    return cleanCmds;
  }

  function rewriteBatchCorrectLine(line: string): string | null {
    const trimmedStart = line.trimStart();
    if (!trimmedStart.startsWith('$AVICULL_CMD correct ')) return null;
    const lead = line.slice(0, line.length - trimmedStart.length);
    const rest = trimmedStart.slice('$AVICULL_CMD correct '.length);
    const fileFlag = '--file "';
    const filePos = rest.startsWith(fileFlag) ? 0 : rest.indexOf(` ${fileFlag}`);
    if (filePos < 0) return null;

    const beforeFile = rest.slice(0, filePos).trim();
    const valueStart = filePos + (filePos === 0 ? fileFlag.length : fileFlag.length + 1);
    let i = valueStart;
    while (i < rest.length) {
      const ch = rest[i];
      if (ch === '\\') {
        i += 2;
        continue;
      }
      if (ch === '"') break;
      i++;
    }
    if (i >= rest.length) return null;

    const relFile = rest.slice(valueStart, i);
    const afterFile = rest.slice(i + 1).trim();
    if (/(?:^|\s)--input(?:\s|=|$)/.test(`${beforeFile} ${afterFile}`)) {
      return null;
    }
    if (/[;#]|(?:\|\||&&)$/.test(afterFile)) {
      return null;
    }
    const extraArgs = [beforeFile, afterFile].filter(Boolean).join(' ');
    return `${lead}run_correct_line "${relFile}"${extraArgs ? ' ' + extraArgs : ''}`;
  }

  function renderBatchItemBlock(entry: BatchEntry, indent: string): string[] {
    const stem = entry.stem || 'item';
    const escStem = escapeShellArg(stem);
    const rawLines = (entry.commands || []).flatMap(cmd => String(cmd).split('\n'));
    const stripped = stripWrapperLinesForBatchItem(rawLines);
    let hasRoutedCorrect = false;
    const rewritten = stripped.map(line => {
      const next = rewriteBatchCorrectLine(line);
      if (next !== null) {
        hasRoutedCorrect = true;
        return `${next} || ITEM_RC=$?`;
      }
      return line;
    });

    if (hasRoutedCorrect) {
      const guarded = rewritten.map(line => {
        const t = line.trim();
        if (
          !t ||
          t.endsWith('|| ITEM_RC=$?') ||
          /^(?:if|elif|else|fi|then)\b/.test(t) ||
          /(?:;|then|&&|\|\|)$/.test(t) ||
          t.startsWith('echo ')
        ) {
          return `${indent}  ${line}`;
        }
        return `${indent}  ${line} || ITEM_RC=$?`;
      });
      return [
        `${indent}  ITEM_RC=0`,
        ...guarded,
        `${indent}  if [ "$ITEM_RC" -eq 0 ]; then`,
        `${indent}    SUCCESS_COUNT=$((SUCCESS_COUNT + 1))`,
        `${indent}  else`,
        `${indent}    echo "[WARN] Correction failed or file missing for: ${escStem} (skipping)"`,
        `${indent}    FAILED_COUNT=$((FAILED_COUNT + 1))`,
        `${indent}  fi`
      ];
    }

    const cleanCmds = stripped.map(cmd => `${indent}    ${cmd}`);
    return [
      `${indent}  if run_correction "${escStem}" <<'AVICULL_ITEM_EOF'`,
      ...cleanCmds,
      `AVICULL_ITEM_EOF`,
      `${indent}  then`,
      `${indent}    SUCCESS_COUNT=$((SUCCESS_COUNT + 1))`,
      `${indent}  else`,
      `${indent}    echo "[WARN] Correction failed or file missing for: ${escStem} (skipping)"`,
      `${indent}    FAILED_COUNT=$((FAILED_COUNT + 1))`,
      `${indent}  fi`
    ];
  }

  function generateBatchScriptContent(forDownload?: boolean): string {
    const normalizedItems = normalizeBatchEntries(batchCommands);
    const indent = forDownload ? "" : "  ";
    let bodyLines = [];
    if (forDownload) {
      bodyLines.push("#!/usr/bin/env bash");
      bodyLines.push("# Avicull Mislabel Corrections Batch Script");
      bodyLines.push("# Generated automatically by avicull standalone catalog");
      bodyLines.push("set -u");
      bodyLines.push("");
      bodyLines.push('SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"');
      bodyLines.push('if [ -d "$SCRIPT_DIR/avicull_catalog_files" ] || [ -d "$SCRIPT_DIR/.avicull" ]; then');
      bodyLines.push('  cd "$SCRIPT_DIR"');
      bodyLines.push('else');
      bodyLines.push(`  cd "${escapeShellArg(CATALOG_DATA.catalog_dir || '.')}"`);
      bodyLines.push('fi');
      bodyLines.push("");
      bodyLines.push(findAvicullCmd().trim());
    } else {
      bodyLines.push("(");
      bodyLines.push(`  cd "${escapeShellArg(CATALOG_DATA.catalog_dir || '.')}"`);
      bodyLines.push("");
      const cleanFindCmds = stripShellComments(findAvicullCmd().trim())
        .split('\n')
        .map(line => "  " + line);
      bodyLines.push(...cleanFindCmds);
    }

    bodyLines.push(`${indent}export AVICULL_CMD`);
    if (forDownload) bodyLines.push("");
    bodyLines.push(`${indent}SUCCESS_COUNT=0`);
    bodyLines.push(`${indent}FAILED_COUNT=0`);
    bodyLines.push(`${indent}ROLLUP_CHILD_UPDATED=0`);
    bodyLines.push("");
    bodyLines.push(`${indent}run_correct_line() {`);
    bodyLines.push(`${indent}  local rel_file="$1"`);
    bodyLines.push(`${indent}  shift`);
    bodyLines.push(`${indent}  local prefix="$rel_file"`);
    bodyLines.push(`${indent}  local last_rc=1`);
    bodyLines.push(`${indent}  local tried_child=0`);
    bodyLines.push(`${indent}  while [ "$prefix" != "\${prefix%/*}" ]; do`);
    bodyLines.push(`${indent}    prefix="\${prefix%/*}"`);
    bodyLines.push(`${indent}    if [ -n "$prefix" ] && [ "$prefix" != "." ] && { [ -f "$prefix/avicull_catalog_files/manifest.sqlite" ] || [ -f "$prefix/.avicull/manifest.sqlite" ]; }; then`);
    bodyLines.push(`${indent}      local child_file="\${rel_file#"$prefix"/}"`);
    bodyLines.push(`${indent}      tried_child=1`);
    bodyLines.push(`${indent}      if sh -c 'exec $AVICULL_CMD "$@"' _ correct --input "$prefix" "$@" --file="$child_file"; then`);
    bodyLines.push(`${indent}        ROLLUP_CHILD_UPDATED=1`);
    bodyLines.push(`${indent}        return 0`);
    bodyLines.push(`${indent}      else`);
    bodyLines.push(`${indent}        last_rc=$?`);
    bodyLines.push(`${indent}      fi`);
    bodyLines.push(`${indent}    fi`);
    bodyLines.push(`${indent}  done`);
    bodyLines.push(`${indent}  if sh -c 'exec $AVICULL_CMD "$@"' _ correct "$@" --file="$rel_file"; then`);
    bodyLines.push(`${indent}    return 0`);
    bodyLines.push(`${indent}  else`);
    bodyLines.push(`${indent}    local root_rc=$?`);
    bodyLines.push(`${indent}    if [ "$tried_child" -eq 1 ]; then`);
    bodyLines.push(`${indent}      return "$last_rc"`);
    bodyLines.push(`${indent}    fi`);
    bodyLines.push(`${indent}    return "$root_rc"`);
    bodyLines.push(`${indent}  fi`);
    bodyLines.push(`${indent}}`);
    bodyLines.push("");
    bodyLines.push(`${indent}run_correction() {`);
    bodyLines.push(`${indent}  local item_label="$1"`);
    bodyLines.push(`${indent}  bash -e`);
    bodyLines.push(`${indent}}`);
    bodyLines.push("");

    for (const item of normalizedItems) {
      bodyLines.push(...renderBatchItemBlock(item, indent));
      bodyLines.push("");
    }

    bodyLines.push(...renderCatalogRefreshBlock(indent, '[ -n "$AVICULL_CMD" ] && [ "$SUCCESS_COUNT" -gt 0 ]', true), "");

    bodyLines.push(`${indent}echo ""`);
    bodyLines.push(`${indent}if [ "$FAILED_COUNT" -gt 0 ]; then`);
    bodyLines.push(`${indent}  echo "⚠️ Completed with $SUCCESS_COUNT succeeded, $FAILED_COUNT failed/skipped."`);
    bodyLines.push(forDownload ? `  exit 1` : `    return 1 2>/dev/null || exit 1`);
    bodyLines.push(`${indent}else`);
    bodyLines.push(`${indent}  echo '✓ All avicull mislabel corrections applied successfully!'`);
    bodyLines.push(`${indent}fi`);
    if (!forDownload) bodyLines.push(")");
    bodyLines.push("");

    return bodyLines.join('\n');
  }

  function copyBatchScript() {
    if (batchCommands.length === 0) {
      alert("No mislabel corrections have been added to the batch yet. Click 'Correct Species' on any photo and select 'Add to Batch Script'.");
      return;
    }
    const scriptContent = generateBatchScriptContent(false);
    copyCommandTextWithFeedback(scriptContent, 'btnCopyBatchScript', 'Batch Script', {
      copiedLabel: 'Copied! Run in terminal',
      onRestore: updateBatchUI
    });
  }

  function downloadBatchScript() {
    if (batchCommands.length === 0) {
      alert("No mislabel corrections have been added to the batch yet. Click 'Correct Species' on any photo and select 'Add to Batch Script'.");
      return;
    }

    const scriptContent = generateBatchScriptContent(true);

    const blob = new Blob([scriptContent], { type: 'text/x-sh' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'apply_corrections.sh';
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  }

  function getAllSubdirectories(): string[] {
    const dirSet = new Set<string>();
    if (Array.isArray(CATALOG_DATA.directories)) {
      CATALOG_DATA.directories.forEach(d => dirSet.add(d));
    }
    items.forEach(item => {
      if (item.subdirectory) {
        const parts: string[] = (item.subdirectory ?? '').split('/');
        let accum = '';
        parts.forEach(p => {
          accum = accum ? accum + '/' + p : p;
          dirSet.add(accum);
        });
      }
    });
    return Array.from(dirSet).sort();
  }

  function populateSubdirectories(): void {
    const select = document.getElementById('locationSubdirSelect') as HTMLSelectElement | null;
    if (!select) return;

    // Preserve existing selection if possible
    const currentVal = select.value;
    select.innerHTML = '<option value="">-- Choose Subdirectory --</option>';

    const sortedDirs = getAllSubdirectories();
    sortedDirs.forEach(dir => {
      const opt = document.createElement('option');
      opt.value = dir;
      // Indent based on nesting level for visual hierarchy
      const depth = (dir.match(/\//g) || []).length;
      const indent = '\u00A0\u00A0\u00A0\u00A0'.repeat(depth);
      const prefix = depth > 0 ? '\u2514\u2500 ' : '\uD83D\uDCC1 ';
      opt.textContent = indent + prefix + dir;
      select.appendChild(opt);
    });

    if (currentVal && sortedDirs.includes(currentVal)) {
      select.value = currentVal;
    }
  }

  function handleLocationScopeChange() {
    const scopeSelect = (document.getElementById('locationScopeSelect') as HTMLInputElement | HTMLSelectElement | null);
    const subdirRow = document.getElementById('locationSubdirRow');
    if (!scopeSelect || !subdirRow) return;

    if (scopeSelect.value === 'directory') {
      subdirRow.style.display = 'block';
      populateSubdirectories();
    } else {
      subdirRow.style.display = 'none';
    }
    handleLocationInput();
  }

  function openLocationModal() {
    const modal = document.getElementById('locationModal');
    if (modal) modal.classList.add('open');
    switchLocationTab('single');
    const input = (document.getElementById('locationInput') as HTMLInputElement | HTMLSelectElement | null);
    const scopeSelect = (document.getElementById('locationScopeSelect') as HTMLInputElement | HTMLSelectElement | null);
    if (scopeSelect) {
      scopeSelect.value = selectedIds.size > 0 ? 'selection' : 'trip';
      handleLocationScopeChange();
    }
    if (input) {
      input.value = CATALOG_DATA.trip_location_name || '';
      handleLocationInput();
    }
  }

  function closeLocationModal() {
    const modal = document.getElementById('locationModal');
    if (modal) modal.classList.remove('open');
  }

  // --- Bulk Location Override by Subdirectory ---

  let bulkLocationRowsData: Array<{ subdir: string; location: string }> = [];
  let activeLocationTab: string = 'single';

  function switchLocationTab(tab: string): void {
    activeLocationTab = tab;
    const singlePanel = document.getElementById('locationSinglePanel');
    const bulkPanel = document.getElementById('bulkLocationPanel');
    const tabSingle = document.getElementById('tabSingle');
    const tabBulk = document.getElementById('tabBulk');
    const modalFooter = document.getElementById('locationModalFooter');
    if (tab === 'bulk') {
      if (singlePanel) singlePanel.style.display = 'none';
      if (bulkPanel) bulkPanel.style.display = 'block';
      if (tabBulk) tabBulk.style.background = 'var(--accent-blue)';
      if (tabSingle) tabSingle.style.background = '';
      if (modalFooter) modalFooter.style.display = 'none';
      if (bulkLocationRowsData.length === 0) addBulkLocationRow();
    } else {
      if (singlePanel) singlePanel.style.display = 'block';
      if (bulkPanel) bulkPanel.style.display = 'none';
      if (tabSingle) tabSingle.style.background = 'var(--accent-blue)';
      if (tabBulk) tabBulk.style.background = '';
      if (modalFooter) modalFooter.style.display = 'flex';
    }
  }

  function addBulkLocationRow() {
    bulkLocationRowsData.push({ subdir: '', location: '' });
    renderBulkLocationRows();
  }

  function removeBulkLocationRow(idx: number): void {
    bulkLocationRowsData.splice(idx, 1);
    renderBulkLocationRows();
  }

  function updateBulkRow(idx: number, field: 'subdir' | 'location', value: string): void {
    const row = bulkLocationRowsData[idx];
    if (row) {
      row[field] = value;
      renderBulkLocationPreview();
    }
  }

  function renderBulkLocationRows() {
    const container = document.getElementById('bulkLocationRows');
    if (!container) return;

    const sortedDirs: string[] = getAllSubdirectories().map(d => String(d));

    container.innerHTML = bulkLocationRowsData.map((row, idx) => {
      const opts = sortedDirs.map(d => {
        const depth = (d.match(/\//g) || []).length;
        const indent = '\u00A0\u00A0'.repeat(depth);
        const prefix = depth > 0 ? '\u2514\u2500 ' : '\uD83D\uDCC1 ';
        const sel = row.subdir === d ? ' selected' : '';
        return `<option value="${escHtml(d)}"${sel}>${indent}${prefix}${escHtml(d)}</option>`;
      }).join('');

      return `
        <div class="bulk-loc-row" style="display:flex;gap:8px;align-items:center;margin-bottom:8px;">
          <select style="flex:0 0 200px;" onchange="updateBulkRow(${idx},'subdir',this.value)">
            <option value="">-- Subdirectory --</option>
            ${opts}
          </select>
          <input type="text" style="flex:1;" placeholder="Location (place name or lat,lon)"
                 value="${escHtml(row.location)}" oninput="updateBulkRow(${idx},'location',this.value)"/>
          <button class="btn btn-secondary" style="padding:4px 8px;font-size:0.8rem;"
                  onclick="removeBulkLocationRow(${idx})">&#x2715;</button>
        </div>
      `;
    }).join('');

    renderBulkLocationPreview();
  }

  function buildBulkLocationActionLines(): { avicullLines: string[]; afterAvicullLines: string[]; refreshCatalog: boolean } | null {
    const validRows = bulkLocationRowsData.filter(r => r.subdir && r.location.trim());
    if (validRows.length === 0) return null;

    const bulkReclassToggle = document.getElementById('bulkReclassifyOnLocationChange') as HTMLInputElement | null;
    const isReclass = !bulkReclassToggle || bulkReclassToggle.checked;
    const reclassFlag = isReclass ? ' --reclassify' : '';

    const modeFlag = getOrganizeModeFlag();

    const avicullLines = validRows.map(r => {
      const safeDir = escapeShellArg(r.subdir);
      const safeLoc = escapeShellArg(r.location.trim());
      return `  ${buildAvicullInvocation(`location --dir "${safeDir}" --location "${safeLoc}"${reclassFlag}`)}`;
    });
    const afterAvicullLines = isReclass
      ? [`  $AVICULL_CMD organize --input "." ${modeFlag} --no-prompt || true`]
      : [];
    return { avicullLines, afterAvicullLines, refreshCatalog: !isReclass };
  }

  function buildBulkLocationCommands() {
    const plan = buildBulkLocationActionLines();
    if (!plan) return [];
    return buildAvicullScriptBlock({
      actions: [{ avicullLines: plan.avicullLines, fallbackLines: [] }],
      afterAvicullLines: plan.afterAvicullLines,
      refreshCatalog: plan.refreshCatalog
    });
  }

  function renderBulkLocationPreview() {
    const box = document.getElementById('bulkLocationCommandOutput');
    if (!box) return;

    const lines = buildBulkLocationCommands();
    if (lines.length === 0) {
      box.textContent = 'Add rows above to generate commands\u2026';
      return;
    }
    box.textContent = lines.join('\n');
  }

  function copyBulkLocationCommands() {
    const box = document.getElementById('bulkLocationCommandOutput');
    if (!box || !box.textContent || box.textContent.startsWith("Add rows above")) return;
    copyCommandTextWithFeedback(box.textContent, null, 'Commands', {
      toastMessage: 'Copied location commands to clipboard!'
    });
  }

  function applyBulkLocationBatch() {
    const plan = buildBulkLocationActionLines();
    if (!plan) return;
    const cmds = buildBatchItemCommands([{ avicullLines: plan.avicullLines, fallbackLines: [] }], plan.afterAvicullLines);
    batchCommands.push({
      stem: 'bulk_location_overrides',
      commands: cmds
    });
    updateBatchUI();
    closeLocationModal();
  }

  function buildLocationActionLines(locStr: string) {
    const reclassToggle = document.getElementById('reclassifyOnLocationChange') as HTMLInputElement | null;
    const isReclass = !reclassToggle || reclassToggle.checked;
    const reclassFlag = isReclass ? ' --reclassify' : '';

    const modeFlag = getOrganizeModeFlag();

    const escLoc = escapeShellArg(locStr);
    const scopeSelectEl = (document.getElementById('locationScopeSelect') as HTMLInputElement | HTMLSelectElement | null) as HTMLSelectElement | null;
    const scope = scopeSelectEl ? scopeSelectEl.value : 'trip';
    const avicullLines: string[] = [];
    if (scope === 'selection' && selectedIds.size > 0) {
      for (const id of selectedIds) {
        const item = items.find(i => i.id === id);
        if (item) {
          const targetFile = item.relative_path || item.original_stem;
          const escTargetFile = escapeShellArg(targetFile);
          avicullLines.push(`  ${buildAvicullInvocation(`location --file "${escTargetFile}" --location "${escLoc}"${reclassFlag}`)}`);
        }
      }
    } else if (scope === 'directory') {
      const subdirSelect = document.getElementById('locationSubdirSelect') as HTMLSelectElement | null;
      const chosenDir = subdirSelect ? subdirSelect.value.trim() : '';
      if (chosenDir) {
        const escDir = escapeShellArg(chosenDir);
        avicullLines.push(`  ${buildAvicullInvocation(`location --dir "${escDir}" --location "${escLoc}"${reclassFlag}`)}`);
      } else {
        avicullLines.push(`  ${buildAvicullInvocation(`location --location "${escLoc}"${reclassFlag}`)}`);
      }
    } else {
      avicullLines.push(`  ${buildAvicullInvocation(`location --location "${escLoc}"${reclassFlag}`)}`);
    }
    const afterAvicullLines = isReclass
      ? [`  $AVICULL_CMD organize --input "." ${modeFlag} --no-prompt || true`]
      : [];
    return { avicullLines, afterAvicullLines, refreshCatalog: !isReclass };
  }

  function buildLocationCommands(locStr: string) {
    const plan = buildLocationActionLines(locStr);
    return buildAvicullScriptBlock({
      actions: [{ avicullLines: plan.avicullLines, fallbackLines: [] }],
      afterAvicullLines: plan.afterAvicullLines,
      refreshCatalog: plan.refreshCatalog
    });
  }

  // Reclassification Review & Diff State
  interface ReclassificationScopeContext { scope: string; location: string; dir: string; rows?: Array<{ subdir: string; location: string }>; selectedIds?: string[]; }
  interface ReclassifyDiffItem { item: CatalogItem; currentSpecies: string; proposedSpecies: string; choice: 'take' | 'keep'; customSpecies: string; firstPred?: PayloadPrediction; secondPred?: PayloadPrediction; altSpecies?: string; willChange?: boolean; }
  let reclassifyDiffItems: ReclassifyDiffItem[] = [];
  let reclassifyScopeContext: ReclassificationScopeContext = { scope: 'trip', location: '', dir: '' };

  function openReclassifyReviewModal() {
    closeLocationModal();
    const modal = document.getElementById('reclassifyModal');
    if (!modal) return;

    // Detect scope from location modal:
    const isBulkTab = (activeLocationTab === 'bulk');
    let targetItems: CatalogItem[] = [];
    let locValue = '';
    let chosenDir = '';
    let scopeDesc = '';

    if (isBulkTab) {
      const activeRows = bulkLocationRowsData.filter(r => r.subdir && r.location && r.location.trim());
      if (activeRows.length > 0) {
        const subdirsSet = new Set(activeRows.map(r => r.subdir));
        targetItems = items.filter(i => {
          if (!i.subdirectory) return false;
          for (const s of subdirsSet) {
            if (i.subdirectory === s || i.subdirectory.startsWith(s + '/')) return true;
          }
          return false;
        });
        reclassifyScopeContext = { scope: 'bulk', rows: activeRows, location: '', dir: '' };
        scopeDesc = `Directory Overrides (${activeRows.length} directories)`;
      } else {
        targetItems = [];
        reclassifyScopeContext = { scope: 'bulk', rows: [], location: '', dir: '' };
        scopeDesc = 'Directory Overrides';
      }
    } else {
      const scopeSelect = (document.getElementById('locationScopeSelect') as HTMLInputElement | HTMLSelectElement | null) as HTMLSelectElement | null;
      const scope = scopeSelect ? scopeSelect.value : 'trip';
      const locInput = (document.getElementById('locationInput') as HTMLInputElement | HTMLSelectElement | null) as HTMLInputElement | null;
      locValue = locInput ? locInput.value.trim() : '';

      if (scope === 'selection' && selectedIds.size > 0) {
        targetItems = items.filter(i => selectedIds.has(i.id));
        reclassifyScopeContext = { scope: 'selection', location: locValue, dir: '', selectedIds: Array.from(selectedIds) };
        scopeDesc = `Selected Photos (${targetItems.length})`;
      } else if (scope === 'directory') {
        const subdirSelect = document.getElementById('locationSubdirSelect') as HTMLSelectElement | null;
        chosenDir = subdirSelect ? subdirSelect.value.trim() : '';
        if (chosenDir) {
          targetItems = items.filter(i => i.subdirectory && (i.subdirectory === chosenDir || i.subdirectory.startsWith(chosenDir + '/')));
        } else {
          targetItems = items;
        }
        reclassifyScopeContext = { scope: 'directory', dir: chosenDir, location: locValue };
        scopeDesc = chosenDir ? `Subdirectory "${chosenDir}"` : 'All Subdirectories';
      } else {
        targetItems = items;
        reclassifyScopeContext = { scope: 'trip', location: locValue, dir: '' };
        scopeDesc = 'Entire Trip';
      }
    }

    const scopeDescEl = document.getElementById('reclassifyScopeDesc');
    if (scopeDescEl) {
      scopeDescEl.textContent = scopeDesc ? ` (${scopeDesc})` : '';
    }

    // Look for top predictions or alternative candidates
    reclassifyDiffItems = targetItems.map(item => {
      let altSpecies = item.assigned_species;
      let altConf = item.confidence;
      if (item.top_predictions && item.top_predictions.length > 1) {
        const firstPred = item.top_predictions[0];
        const secondPred = item.top_predictions[1];
        const firstScore = firstPred ? (firstPred.score || firstPred.combined_score || 0) : 0;
        const secondScore = secondPred ? (secondPred.score || secondPred.combined_score || 0) : 0;
        if (!firstPred || !secondPred) {
          return {
            item,
            currentSpecies: item.assigned_species,
            proposedSpecies: altSpecies,
            choice: 'keep' as const,
            customSpecies: altSpecies,
          };
        }

        if (item.assigned_species === firstPred.common_name && firstScore >= 0.85) {
          altSpecies = firstPred.common_name;
        } else {
          altSpecies = (item.assigned_species === firstPred.common_name) ? secondPred.common_name : firstPred.common_name;
          altConf = secondScore;
        }
      } else if (item.routing_tier === RoutingTier.NEEDS_REVIEW) {
        altSpecies = item.assigned_species;
      }

      const willChange = altSpecies !== item.assigned_species;
      return {
        item,
        currentSpecies: item.assigned_species,
        proposedSpecies: altSpecies,
        choice: willChange ? 'take' : 'keep',
        customSpecies: altSpecies,
      };
    });

    renderReclassifyDiffTable();
    modal.classList.add('open');
  }

  function closeReclassifyModal() {
    const modal = document.getElementById('reclassifyModal');
    if (modal) modal.classList.remove('open');
  }

  function setAllReclassifyChoices(choice: 'take' | 'keep'): void {
    for (const d of reclassifyDiffItems) {
      d.choice = choice;
    }
    renderReclassifyDiffTable();
  }

  function setReclassifyChoice(idx: number, choice: 'take' | 'keep'): void {
    if (reclassifyDiffItems[idx]) {
      reclassifyDiffItems[idx].choice = choice;
      renderReclassifyDiffTable();
    }
  }

  function renderReclassifyDiffTable() {
    const tbody = document.getElementById('reclassifyDiffTableBody');
    if (!tbody) return;

    const countEl = document.getElementById('reclassifyChangeCount');
    const takeCount = reclassifyDiffItems.filter(d => d.choice === 'take' && d.currentSpecies !== d.proposedSpecies).length;
    if (countEl) countEl.textContent = String(takeCount);

    tbody.textContent = '';

    if (reclassifyDiffItems.length === 0) {
      const tr = document.createElement('tr');
      const td = document.createElement('td');
      td.colSpan = 4;
      td.style.textAlign = 'center';
      td.style.padding = '36px 16px';
      td.style.color = 'var(--text-muted)';
      td.textContent = 'No photos found matching the selected location scope.';
      tr.appendChild(td);
      tbody.appendChild(tr);
      updateReclassifyCommandOutput();
      return;
    }

    reclassifyDiffItems.forEach((d, idx) => {
      const isTake = d.choice === 'take';
      const isKeep = d.choice === 'keep';
      const thumb = d.item.embedded_thumb_data_uri || d.item.thumb_src || d.item.preview_url;

      const tr = document.createElement('tr');

      // Col 1: Thumbnail
      const tdThumb = document.createElement('td');
      const safeThumb = sanitizeMediaUri(thumb);
      if (safeThumb) {
        const img = document.createElement('img');
        setSafeMediaSrc(img, safeThumb);
        img.className = 'diff-thumb';
        img.alt = d.item.original_stem || '';
        img.loading = 'lazy';
        img.decoding = 'async';
        tdThumb.appendChild(img);
      } else {
        const placeholder = document.createElement('div');
        placeholder.className = 'diff-thumb';
        placeholder.style.background = 'var(--border-color)';
        tdThumb.appendChild(placeholder);
      }
      tr.appendChild(tdThumb);

      // Col 2: Current Species & filename
      const tdCurr = document.createElement('td');
      const currSpeciesDiv = document.createElement('div');
      currSpeciesDiv.style.fontWeight = '600';
      currSpeciesDiv.textContent = d.currentSpecies || '';
      const currFileDiv = document.createElement('div');
      currFileDiv.style.fontSize = '0.75rem';
      currFileDiv.style.color = 'var(--text-muted)';
      currFileDiv.textContent = d.item.primary_filename || '';
      tdCurr.appendChild(currSpeciesDiv);
      tdCurr.appendChild(currFileDiv);
      tr.appendChild(tdCurr);

      // Col 3: Proposed Species
      const tdProp = document.createElement('td');
      const propSpeciesDiv = document.createElement('div');
      propSpeciesDiv.style.fontWeight = '600';
      propSpeciesDiv.style.color = '#38bdf8';
      propSpeciesDiv.textContent = d.proposedSpecies || '';
      const propDescDiv = document.createElement('div');
      propDescDiv.style.fontSize = '0.75rem';
      propDescDiv.style.color = 'var(--text-muted)';
      propDescDiv.textContent = 'Recalculated with updated location';
      tdProp.appendChild(propSpeciesDiv);
      tdProp.appendChild(propDescDiv);
      tr.appendChild(tdProp);

      // Col 4: Action pills
      const tdAction = document.createElement('td');
      tdAction.style.textAlign = 'right';
      const pillGroup = document.createElement('div');
      pillGroup.className = 'choice-pill-group';

      const btnTake = document.createElement('button');
      btnTake.type = 'button';
      btnTake.className = `choice-pill ${isTake ? 'active-take' : ''}`;
      btnTake.textContent = 'Take';
      btnTake.onclick = (e) => {
        e.stopPropagation();
        setReclassifyChoice(idx, 'take');
      };

      const btnKeep = document.createElement('button');
      btnKeep.type = 'button';
      btnKeep.className = `choice-pill ${isKeep ? 'active-keep' : ''}`;
      btnKeep.textContent = 'Keep';
      btnKeep.onclick = (e) => {
        e.stopPropagation();
        setReclassifyChoice(idx, 'keep');
      };

      pillGroup.appendChild(btnTake);
      pillGroup.appendChild(btnKeep);
      tdAction.appendChild(pillGroup);
      tr.appendChild(tdAction);

      tbody.appendChild(tr);
    });

    updateReclassifyCommandOutput();
  }

  function buildReclassifyActionLines() {
    const avicullLines: string[] = [];
    if (reclassifyScopeContext.scope === 'bulk' && reclassifyScopeContext.rows) {
      for (const row of reclassifyScopeContext.rows) {
        if (row.subdir && row.location && row.location.trim()) {
          const escSub = escapeShellArg(row.subdir);
          const escLoc = escapeShellArg(row.location.trim());
          avicullLines.push(`  ${buildAvicullInvocation(`location --dir "${escSub}" --location "${escLoc}" --reclassify`)}`);
        }
      }
    } else if (reclassifyScopeContext.scope === 'directory' && reclassifyScopeContext.dir) {
      const escDir = escapeShellArg(reclassifyScopeContext.dir);
      const escLoc = escapeShellArg(reclassifyScopeContext.location || '');
      const locArg = escLoc ? ` --location "${escLoc}"` : '';
      avicullLines.push(`  ${buildAvicullInvocation(`location --dir "${escDir}"${locArg} --reclassify`)}`);
    } else if (reclassifyScopeContext.scope === 'selection') {
      const escLoc = escapeShellArg(reclassifyScopeContext.location || '');
      for (const id of (reclassifyScopeContext.selectedIds || [])) {
        const item = items.find(i => i.id === id);
        if (item) {
          const targetFile = item.relative_path || item.original_stem;
          const escTargetFile = escapeShellArg(targetFile);
          if (escLoc) {
            avicullLines.push(`  ${buildAvicullInvocation(`location --file "${escTargetFile}" --location "${escLoc}" --reclassify`)}`);
          }
        }
      }
    } else {
      const escLoc = escapeShellArg(reclassifyScopeContext.location || '');
      const locArg = escLoc ? ` --location "${escLoc}"` : '';
      avicullLines.push(`  ${buildAvicullInvocation(`location${locArg} --reclassify`)}`);
    }

    const modeFlag = getOrganizeModeFlag();
    for (const d of reclassifyDiffItems) {
      if (d.choice === 'take' && d.currentSpecies !== d.proposedSpecies) {
        const targetFile = d.item.relative_path || d.item.original_stem;
        const escTargetFile = escapeShellArg(targetFile);
        const escSpec = escapeShellArg(d.proposedSpecies);
        const cat = d.item.category || AssetCategory.NO_SUBJECT_DETECTED;
        avicullLines.push(`  ${buildAvicullInvocation(`correct --category "${cat}" --species "${escSpec}" --file "${escTargetFile}" ${modeFlag}`)}`);
      }
    }
    return { avicullLines, fallbackLines: [] };
  }

  function buildReclassifyCommands() {
    const action = buildReclassifyActionLines();
    return buildAvicullScriptBlock({ actions: [action], refreshCatalog: true });
  }

  function updateReclassifyCommandOutput() {
    const out = document.getElementById('reclassifyCommandOutput');
    if (!out) return;
    const cmds = buildReclassifyCommands();
    out.textContent = cmds.join('\n');
  }

  function copyReclassifyCommand() {
    const text = document.getElementById('reclassifyCommandOutput')?.textContent ?? '';
    if (!text) return;
    copyCommandTextWithFeedback(text, 'btnCopyReclassifyCommand', 'Commands');
  }

  function applyReclassifyBatch() {
    const action = buildReclassifyActionLines();
    const cmds = buildBatchItemCommands([action]);
    batchCommands.push({
      stem: 'reclassify_updates',
      commands: cmds
    });
    updateBatchUI();
    closeReclassifyModal();
  }

  function handleLocationInput() {
    const input = (document.getElementById('locationInput') as HTMLInputElement | HTMLSelectElement | null) as HTMLInputElement | null;
    const out = document.getElementById('locationCommandOutput');
    if (!input || !out) return;
    const val = input.value.trim();
    if (!val) {
      out.textContent = "Enter a location name or coordinates above to generate location command...";
      return;
    }
    const cmds = buildLocationCommands(val);
    out.textContent = cmds.join('\n');
  }

  function copyLocationCommand() {
    const text = document.getElementById('locationCommandOutput')?.textContent ?? '';
    if (!text || text.startsWith("Enter a location")) return;
    copyCommandTextWithFeedback(text, 'btnCopyLocationCommand', 'Command');
  }

  function addLocationToBatch() {
    const input = (document.getElementById('locationInput') as HTMLInputElement | HTMLSelectElement | null) as HTMLInputElement | null;
    const val = input ? input.value.trim() : '';
    if (!val) return;
    const plan = buildLocationActionLines(val);
    const cmds = buildBatchItemCommands([{ avicullLines: plan.avicullLines, fallbackLines: [] }], plan.afterAvicullLines);
    batchCommands.push({
      stem: 'location_update',
      commands: cmds
    });
    updateBatchUI();
    closeLocationModal();
  }

  // Keyboard shortcuts for selection
  document.addEventListener('keydown', (e) => {
    // Escape clears selection, closes inspector, or closes modal
    if (e.key === 'Escape') {
      const drawer = document.getElementById('assetInspectorDrawer');
      if (drawer && drawer.classList.contains('open')) {
        closeAssetInspector();
        return;
      }
      const locModal = document.getElementById('locationModal');
      if (locModal && locModal.classList.contains('open')) {
        closeLocationModal();
        return;
      }
      const evictedModal = document.getElementById('evictedModal');
      if (evictedModal && evictedModal.classList.contains('open')) {
        closeEvictedModal();
        return;
      }
      const deepDiveModal = document.getElementById('speciesDeepDiveModal');
      if (deepDiveModal && deepDiveModal.classList.contains('open')) {
        closeSpeciesDeepDiveModal();
        return;
      }
      const reclassifyModal = document.getElementById('reclassifyModal');
      if (reclassifyModal && reclassifyModal.classList.contains('open')) {
        closeReclassifyModal();
        return;
      }
      const modal = document.getElementById('correctionModal');
      if (modal && modal.classList.contains('open')) {
        closeModal();
      } else if (selectedIds.size > 0) {
        clearSelection();
      }
    }
    // Cmd+A or Ctrl+A (when not typing in an input) selects all visible photos
    if ((e.metaKey || e.ctrlKey) && (e.key === 'a' || e.key === 'A')) {
      const tag = document.activeElement ? document.activeElement.tagName.toLowerCase() : '';
      if (tag !== 'input' && tag !== 'textarea') {
        e.preventDefault();
        selectAllVisible();
      }
    }
  });

  function updateEvictedButton() {
    const evictedCount = items.filter(i => i.is_local === false).length;
    const btn = document.getElementById('btnEvictedFiles');
    if (btn) {
      if (evictedCount > 0) {
        btn.style.display = 'inline-flex';
        const span = document.getElementById('evictedFilesCount');
        if (span) span.textContent = String(evictedCount);
      } else {
        btn.style.display = 'none';
      }
    }
  }

  function openEvictedModal() {
    const modal = document.getElementById('evictedModal');
    if (!modal) return;
    const evictedItems = items.filter(i => i.is_local === false);
    const countSpan = document.getElementById('evictedModalCount');
    if (countSpan) countSpan.textContent = String(evictedItems.length);

    const container = document.getElementById('evictedListContainer');
    if (container) {
      if (evictedItems.length === 0) {
        container.innerHTML = '<div style="color:var(--text-secondary);padding:12px;">All photos are fully downloaded and locally available!</div>';
      } else {
        container.innerHTML = evictedItems.map(i => {
          const path = i.current_path || i.primary_filename;
          return `<div style="padding:4px 0;border-bottom:1px solid rgba(0,0,0,0.05);display:flex;justify-content:space-between;align-items:center;">
            <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:540px;" title="${escHtml(path)}">${escHtml(path)}</span>
            <button class="btn-evicted-cmd" style="margin-top:0;" data-evicted-copy="${escHtml(i.id)}">Copy</button>
          </div>`;
        }).join('');
      }
    }

    if (container && typeof container.querySelectorAll === 'function') {
      container.querySelectorAll('[data-evicted-copy]').forEach(btn => {
        btn.addEventListener('click', (e) => copyEvictedMaterializeCmd(btn.getAttribute('data-evicted-copy') ?? undefined, e));
      });
    }
    const outputBox = document.getElementById('evictedCommandOutput');
    if (outputBox) {
      outputBox.textContent = generateEvictedBatchScriptContent(evictedItems);
    }
    modal.classList.add('open');
  }

  function closeEvictedModal() {
    const modal = document.getElementById('evictedModal');
    if (modal) modal.classList.remove('open');
  }

  let speciesDeepDiveIndex: DeepDiveEntry[] = [];
  let speciesDeepDiveSort: string = 'count';
  let speciesDeepDiveCategory: string = 'all';
  let selectedDeepDiveSpecies: string | null = null;

  function parentFolderPath(filePath: string): string {
    if (!filePath) return '(Unknown Folder)';
    const normalized = String(filePath).replace(/\\/g, '/');
    const idx = normalized.lastIndexOf('/');
    if (idx <= 0) return idx === 0 ? '/' : '.';
    return normalized.slice(0, idx);
  }

  function buildSpeciesDeepDiveIndex(): DeepDiveEntry[] {
    const map = new Map<string, DeepDiveEntry>();
    for (const item of items) {
      const sp = item.assigned_species;
      if (!sp || sp.startsWith('_')) continue;
      let entry = map.get(sp);
      if (!entry) {
        entry = {
          species: sp,
          scientificName: item.scientific_name || '',
          total: 0,
          confirmed: 0,
          needsReview: 0,
          minDate: null,
          maxDate: null,
          locations: new Map<string, number>(),
          folders: new Map<string, string[]>(),
          categories: new Set<string>()
        };
        map.set(sp, entry);
      }
      if (item.category) {
        entry.categories.add(item.category);
      }
      if (!entry.scientificName && item.scientific_name) {
        entry.scientificName = item.scientific_name;
      }
      entry.total += 1;
      if (item.routing_tier === 'ConfirmedSpecies') entry.confirmed += 1;
      else if (item.routing_tier === 'NeedsReview') entry.needsReview += 1;

      if (item.capture_date) {
        const d = String(item.capture_date).slice(0, 10);
        if (!entry.minDate || d < entry.minDate) entry.minDate = d;
        if (!entry.maxDate || d > entry.maxDate) entry.maxDate = d;
      }

      const loc = item.location_name || 'Unknown Location';
      entry.locations.set(loc, (entry.locations.get(loc) || 0) + 1);

      const filePath = item.current_path || item.primary_filename || '';
      const folder = parentFolderPath(filePath);
      const folderFiles = entry.folders.get(folder);
      if (folderFiles) folderFiles.push(filePath);
      else entry.folders.set(folder, [filePath]);
    }
    return Array.from(map.values());
  }

  function openSpeciesDeepDiveModal() {
    const modal = document.getElementById('speciesDeepDiveModal');
    if (!modal) return;
    speciesDeepDiveIndex = buildSpeciesDeepDiveIndex();
    speciesDeepDiveCategory = 'all';
    const totalEl = document.getElementById('speciesDdTotalCount');
    if (totalEl) totalEl.textContent = String(speciesDeepDiveIndex.length);
    const searchEl = document.getElementById('speciesDdSearchInput') as HTMLInputElement | null;
    if (searchEl) searchEl.value = '';
    if (!selectedDeepDiveSpecies || !speciesDeepDiveIndex.some(e => e.species === selectedDeepDiveSpecies)) {
      const firstEntry = speciesDeepDiveIndex[0];
      selectedDeepDiveSpecies = firstEntry ? firstEntry.species : null;
    }
    renderSpeciesDeepDiveCategoryPills();
    renderSpeciesDeepDiveList();
    modal.classList.add('open');
  }

  function renderSpeciesDeepDiveCategoryPills() {
    const container = document.getElementById('speciesDdCategoryPills');
    if (!container) return;
    const counts = new Map<string, number>();
    for (const entry of speciesDeepDiveIndex) {
      for (const cat of entry.categories) {
        counts.set(cat, (counts.get(cat) || 0) + 1);
      }
    }
    const order = ['Bird', 'Mammalia', 'Insecta', 'Reptilia', 'Amphibia'];
    const cats = Array.from(counts.keys()).sort((a, b) => {
      const ia = order.indexOf(a);
      const ib = order.indexOf(b);
      if (ia !== -1 && ib !== -1) return ia - ib;
      if (ia !== -1) return -1;
      if (ib !== -1) return 1;
      return a.localeCompare(b);
    });

    container.innerHTML = '';
    const allBtn = document.createElement('button');
    allBtn.type = 'button';
    allBtn.className = 'pill' + (speciesDeepDiveCategory === 'all' ? ' active' : '');
    allBtn.textContent = `All (${speciesDeepDiveIndex.length})`;
    allBtn.addEventListener('click', () => setSpeciesDeepDiveCategory('all'));
    container.appendChild(allBtn);

    for (const cat of cats) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'pill' + (speciesDeepDiveCategory === cat ? ' active' : '');
      btn.textContent = `${cat} (${counts.get(cat)})`;
      btn.addEventListener('click', () => setSpeciesDeepDiveCategory(cat));
      container.appendChild(btn);
    }
  }

  function setSpeciesDeepDiveCategory(cat: string): void {
    speciesDeepDiveCategory = cat;
    renderSpeciesDeepDiveCategoryPills();
    renderSpeciesDeepDiveList();
  }

  function closeSpeciesDeepDiveModal() {
    const modal = document.getElementById('speciesDeepDiveModal');
    if (modal) modal.classList.remove('open');
  }

  function toggleSpeciesDeepDiveSort() {
    speciesDeepDiveSort = speciesDeepDiveSort === 'count' ? 'name' : 'count';
    const btn = document.getElementById('speciesDdSortBtn');
    if (btn) btn.textContent = speciesDeepDiveSort === 'count' ? 'Count ↓' : 'Name A–Z';
    renderSpeciesDeepDiveList();
  }

  function renderSpeciesDeepDiveList() {
    const listEl = document.getElementById('speciesDdList');
    if (!listEl) return;
    const q = ((document.getElementById('speciesDdSearchInput') as HTMLInputElement | null)?.value || '').trim().toLowerCase();
    const filtered = speciesDeepDiveIndex
      .filter(e => (speciesDeepDiveCategory === 'all' || e.categories.has(speciesDeepDiveCategory)) && (!q || e.species.toLowerCase().includes(q) || (e.scientificName && e.scientificName.toLowerCase().includes(q))))
      .sort((a, b) => {
        if (speciesDeepDiveSort === 'name') return a.species.localeCompare(b.species);
        return (b.total - a.total) || a.species.localeCompare(b.species);
      });

    if (filtered.length === 0) {
      listEl.innerHTML = '<div style="color: var(--text-secondary); font-size: 0.85rem; padding: 12px;">No species match your filter.</div>';
      renderSpeciesDeepDiveDetail(null);
      return;
    }

    if (!selectedDeepDiveSpecies || !filtered.some(e => e.species === selectedDeepDiveSpecies)) {
      const firstFiltered = filtered[0];
      if (firstFiltered) selectedDeepDiveSpecies = firstFiltered.species;
    }

    listEl.innerHTML = '';
    for (const entry of filtered) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'species-dd-item' + (entry.species === selectedDeepDiveSpecies ? ' active' : '');
      btn.innerHTML = `
        <span class="species-dd-item-names">
          <span class="species-dd-item-common">${escHtml(entry.species)}</span>
          ${entry.scientificName ? `<span class="species-dd-item-sci">${escHtml(entry.scientificName)}</span>` : ''}
        </span>
        <span class="species-dd-item-count">${entry.total}</span>
      `;
      btn.addEventListener('click', () => selectSpeciesDeepDive(entry.species));
      listEl.appendChild(btn);
    }

    const activeEntry = filtered.find(e => e.species === selectedDeepDiveSpecies) ?? filtered[0] ?? null;
    renderSpeciesDeepDiveDetail(activeEntry);
  }

  function selectSpeciesDeepDive(speciesName: string): void {
    selectedDeepDiveSpecies = speciesName;
    renderSpeciesDeepDiveList();
  }

  function renderSpeciesDeepDiveDetail(entry: DeepDiveEntry | null): void {
    const detailEl = document.getElementById('speciesDdDetail');
    if (!detailEl) return;
    if (!entry) {
      detailEl.innerHTML = '<div style="color: var(--text-secondary); font-size: 0.9rem; padding: 24px 0;">Select a species to view image stats, locations, and file paths.</div>';
      return;
    }

    const dateRange = entry.minDate
      ? (entry.minDate === entry.maxDate ? entry.minDate : `${entry.minDate} – ${entry.maxDate}`)
      : 'Unknown';

    const locationsSorted: Array<[string, number]> = Array.from(entry.locations.entries()).sort((a: [string, number], b: [string, number]) => (b[1] - a[1]) || a[0].localeCompare(b[0]));
    const foldersSorted: Array<[string, string[]]> = Array.from(entry.folders.entries()).sort((a: [string, string[]], b: [string, string[]]) => (b[1].length - a[1].length) || a[0].localeCompare(b[0]));

    const locationsHtml = locationsSorted.map(([loc, count]: [string, number]) =>
      `<span class="species-dd-chip">${escHtml(loc)} <strong>(${count})</strong></span>`
    ).join('');

    const foldersHtml = foldersSorted.map(([folder, files]: [string, string[]], idx: number) => {
      const fileItems = files.map((f: string) => `<div class="species-dd-file-item">${escHtml(f)}</div>`).join('');
      return `
        <details class="species-dd-folder"${idx === 0 ? ' open' : ''}>
          <summary>
            <span>${escHtml(folder)}</span>
            <span class="species-dd-item-count">${files.length}</span>
          </summary>
          <div class="species-dd-file-list">${fileItems}</div>
        </details>
      `;
    }).join('');

    detailEl.innerHTML = `
      <div class="species-dd-detail-header">
        <div>
          <h3 style="margin: 0; font-size: 1.15rem;">${escHtml(entry.species)}</h3>
          ${entry.scientificName ? `<div style="font-style: italic; font-size: 0.85rem; color: var(--text-secondary); margin-top: 2px;">${escHtml(entry.scientificName)}</div>` : ''}
        </div>
        <button type="button" class="btn btn-primary" id="btnSpeciesDdSearchGallery">Search in Gallery</button>
      </div>
      <div class="species-dd-stats-row">
        <div class="species-dd-stat"><span class="species-dd-stat-label">Total Photos</span><span class="species-dd-stat-val">${entry.total}</span></div>
        <div class="species-dd-stat"><span class="species-dd-stat-label">Confirmed</span><span class="species-dd-stat-val">${entry.confirmed}</span></div>
        <div class="species-dd-stat"><span class="species-dd-stat-label">Needs Review</span><span class="species-dd-stat-val">${entry.needsReview}</span></div>
        <div class="species-dd-stat"><span class="species-dd-stat-label">Date Range</span><span class="species-dd-stat-val" style="font-size: 0.85rem;">${escHtml(dateRange)}</span></div>
      </div>
      <div class="species-dd-section">
        <h4>Locations Seen (${locationsSorted.length})</h4>
        <div class="species-dd-chip-list">${locationsHtml}</div>
      </div>
      <div class="species-dd-section">
        <h4>Folders &amp; File Paths (${foldersSorted.length} folders, ${entry.total} files)</h4>
        ${foldersHtml}
      </div>
    `;

    const searchBtn = document.getElementById('btnSpeciesDdSearchGallery');
    if (searchBtn) {
      searchBtn.addEventListener('click', () => searchSpeciesInGallery(entry.species));
    }
  }

  function searchSpeciesInGallery(speciesName: string): void {
    closeSpeciesDeepDiveModal();
    currentFilter = 'all';
    document.querySelectorAll<HTMLElement>('.filter-pills .pill').forEach(p => {
      p.classList.toggle('active', p.dataset['filter'] === 'all');
    });
    currentCategory = 'all';
    document.querySelectorAll<HTMLElement>('.category-pills .pill').forEach(p => {
      p.classList.toggle('active', p.dataset['category'] === 'all');
    });
    const searchInput = document.getElementById('searchInput') as HTMLInputElement | null;
    if (searchInput) {
      searchInput.value = speciesName;
    }
    handleSearch(true);
  }

  function generateEvictedBatchScriptContent(evictedItems?: CatalogItem[]): string {
    if (!evictedItems) evictedItems = items.filter(i => i.is_local === false);
    const lines = [
      '#!/usr/bin/env bash',
      '# Avicull Cloud-Evicted / Dataless Photos Download Script',
      '# Triggers macOS FileProvider / iCloud to download and materialize full payloads',
      'set -euo pipefail',
      ''
    ];
    lines.push('SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"');
    lines.push('if [ -d "$SCRIPT_DIR/avicull_catalog_files" ] || [ -d "$SCRIPT_DIR/.avicull" ]; then');
    lines.push('  cd "$SCRIPT_DIR"');
    if (CATALOG_DATA.catalog_dir) {
      lines.push('else');
      lines.push(`  cd "${escapeShellArg(CATALOG_DATA.catalog_dir)}"`);
    }
    lines.push('fi');
    lines.push('echo "Materializing cloud-evicted photos..."');
    lines.push('while IFS= read -r file; do');
    lines.push('  if [ -n "$file" ] && [ -e "$file" ]; then');
    lines.push('    echo "Downloading: $file"');
    lines.push('    head -c 1 "$file" > /dev/null 2>&1 || true');
    lines.push('  fi');
    lines.push('done << "EOF"');
    for (const item of evictedItems) {
      const p = item.current_path || item.primary_filename;
      lines.push(p);
    }
    lines.push('EOF');
    lines.push('echo "Done! Run: cargo run -- render-catalog to refresh catalog."');
    return lines.join('\n');
  }

  function copyEvictedBatchScript() {
    const script = generateEvictedBatchScriptContent();
    navigator.clipboard.writeText(script).then(() => {
      showToast('Copied download script to clipboard!');
    }).catch(() => {
      showToast('Failed to copy to clipboard.');
    });
  }

  function downloadEvictedBatchScript() {
    const script = generateEvictedBatchScriptContent();
    const blob = new Blob([script], { type: 'text/x-shellscript;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'materialize_evicted.sh';
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
    showToast('Downloaded materialize_evicted.sh');
  }

  function copyEvictedMaterializeCmd(itemId?: string, event?: Event | null): void {
    if (event) event.stopPropagation();
    const item = items.find(i => i.id === itemId);
    if (!item) return;
    const targetPath = item.current_path || item.primary_filename;
    const escDir = CATALOG_DATA.catalog_dir ? escapeShellArg(CATALOG_DATA.catalog_dir) : '';
    const cdPrefix = escDir ? `cd "${escDir}" && ` : '';
    // On macOS, reading the first byte triggers Apple FileProvider / iCloud to download/materialize the dataless file
    const cmd = `${cdPrefix}head -c 1 "${escapeShellArg(targetPath)}" > /dev/null 2>&1`;
    navigator.clipboard.writeText(cmd).then(() => {
      showToast(`Copied download command for ${item.primary_filename} to clipboard!`);
    }).catch(() => {
      showToast(`Command: ${cmd}`);
    });
  }

  function copyRenderCatalogCmd(event?: Event | null): void {
    if (event) event.stopPropagation();
    const cmd = "cargo run -- render-catalog";
    navigator.clipboard.writeText(cmd).then(() => {
      showToast("Copied 'cargo run -- render-catalog' to clipboard!");
    }).catch(() => {
      showToast(`Command: ${cmd}`);
    });
  }

  if (typeof window !== 'undefined') {
    const cw = window as unknown as CatalogWindow;
    cw.selectSpecies = selectSpecies;
    cw.setCategoryFilter = setCategoryFilter;
    cw.setFilter = setFilter;
    cw.validateItem = validateItem;
    cw.validateSelectedItems = validateSelectedItems;
    cw.validateActiveModalItems = validateActiveModalItems;
    cw.goToPrevPage = goToPrevPage;
    cw.goToNextPage = goToNextPage;
    cw.setPage = setPage;
    cw.handlePageSizeChange = handlePageSizeChange;
    cw.openEvictedModal = openEvictedModal;
    cw.closeEvictedModal = closeEvictedModal;
    cw.copyEvictedBatchScript = copyEvictedBatchScript;
    cw.downloadEvictedBatchScript = downloadEvictedBatchScript;
    cw.copyEvictedMaterializeCmd = copyEvictedMaterializeCmd;
    cw.copyRenderCatalogCmd = copyRenderCatalogCmd;
    cw.openAssetInspector = openAssetInspector;
    cw.closeAssetInspector = closeAssetInspector;
    cw.copyTextToClipboard = copyTextToClipboard;
    cw.showToast = showToast;
  }

  // Initialize on load
  document.addEventListener('DOMContentLoaded', () => {
    updateCategoryCounts();
    updateEvictedButton();
    renderGallery();
  });
