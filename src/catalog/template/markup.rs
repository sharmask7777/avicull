//! HTML body markup rendering for the standalone offline photo catalog.

use super::super::CatalogPayload;

/// Renders the `<body>` HTML markup and embedded JSON/taxonomy script tags.
pub(super) fn render_body_markup(
    payload: &CatalogPayload,
    trip_name_escaped: &str,
    mode_display: &str,
    trip_location_display: &str,
    json_data: &str,
) -> String {
    format!(
        r##"</head>
<body>

<header>
  <div class="header-content">
    <div class="brand-title">
      <h1>{trip_name}</h1>
      <span class="badge-mode">{mode_display}</span>
      <div class="location-display-group">
        <span class="location-prefix">Location of the current directory:</span>
        <button class="badge-location" id="headerLocationBadge" onclick="openLocationModal()" title="View trip location for accurate regional bird classifications">
          📍 <span id="headerLocationText">{trip_location_display}</span>
        </button>
        <button class="btn-modify-locations" id="btnModifyLocations" onclick="openLocationModal()" title="Modify locations of directory and subdirectory">
          modify locations of directory and subdirectory
        </button>
      </div>
    </div>
    <div class="header-actions">
      <button class="btn btn-primary" id="btnMainReviewClassifications" onclick="openReclassifyReviewModal()" title="Review species classifications across photos" style="background: var(--accent-blue); color: #fff;">
        <svg width="15" height="15" fill="currentColor" viewBox="0 0 20 20" style="vertical-align: middle; margin-right: 4px;"><path d="M9 2a1 1 0 000 2h2a1 1 0 100-2H9z"/><path fill-rule="evenodd" d="M4 5a2 2 0 012-2 3 3 0 003 3h2a3 3 0 003-3 2 2 0 012 2v11a2 2 0 01-2 2H6a2 2 0 01-2-2V5zm9.707 5.707a1 1 0 00-1.414-1.414L9 12.586l-1.293-1.293a1 1 0 00-1.414 1.414l2 2a1 1 0 001.414 0l4-4z" clip-rule="evenodd"/></svg>
        Review your classifications
      </button>
      <button class="btn btn-secondary" id="btnCopyBatchScript" onclick="copyBatchScript()" title="Copy bash script for all queued mislabel corrections to clipboard. You must run this script in your terminal to sync the SQLite manifest, relink/rename files, and regenerate the catalog.">
        Copy Batch Script (<span id="batchCountCopy">0</span>)
      </button>
      <button class="btn btn-secondary" id="btnDownloadBatch" onclick="downloadBatchScript()" title="Download apply_corrections.sh for all queued mislabel corrections. You must run this script in your terminal (bash apply_corrections.sh) to sync the SQLite manifest, relink/rename files, and regenerate the catalog.">
        <svg width="16" height="16" fill="currentColor" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M3 17a1 1 0 011-1h12a1 1 0 110 2H4a1 1 0 01-1-1zm3.293-7.707a1 1 0 011.414 0L9 10.586V3a1 1 0 112 0v7.586l1.293-1.293a1 1 0 111.414 1.414l-3 3a1 1 0 01-1.414 0l-3-3a1 1 0 010-1.414z" clip-rule="evenodd"/></svg>
        Download apply_corrections.sh (<span id="batchCount">0</span>)
      </button>
      <button class="btn btn-secondary" id="btnEvictedFiles" onclick="openEvictedModal()" style="display:none;" title="View and download cloud-evicted photos">
        ☁️ Evicted Files (<span id="evictedFilesCount">0</span>)
      </button>
    </div>
  </div>
</header>

<div class="container">
  <div class="stats-grid">
    <div class="stat-card">
      <span class="stat-label">Total Photos</span>
      <span class="stat-val" id="statTotal">{total_photos}</span>
    </div>
    <div class="stat-card stat-species clickable" id="statSpeciesCard" role="button" tabindex="0" onclick="openSpeciesDeepDiveModal()" onkeydown="if(event.key==='Enter'||event.key===' '){{event.preventDefault();openSpeciesDeepDiveModal();}}" title="Click to explore species breakdown, locations, and photo paths">
      <span class="stat-label">Species Tally ↗</span>
      <span class="stat-val" id="statSpecies">{species_count}</span>
    </div>
    <div class="stat-card stat-confirmed">
      <span class="stat-label">Confirmed Species</span>
      <span class="stat-val" id="statConfirmed">{confirmed_count}</span>
    </div>
    <div class="stat-card stat-review">
      <span class="stat-label">Needs Review</span>
      <span class="stat-val" id="statReview">{needs_review_count}</span>
    </div>
  </div>

  <div class="controls-bar">
    <div class="controls-top-row">
      <div class="search-box">
        <svg class="search-icon" width="16" height="16" fill="currentColor" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M8 4a4 4 0 100 8 4 4 0 000-8zM2 8a6 6 0 1110.89 3.476l4.817 4.817a1 1 0 01-1.414 1.414l-4.816-4.816A6 6 0 012 8z" clip-rule="evenodd"/></svg>
        <input type="text" id="searchInput" placeholder="Search by species, category, location, date, or filename..." oninput="handleSearch()"/>
      </div>
      <div class="filter-section">
        <span class="pills-group-label">Status</span>
        <div class="filter-pills">
          <button class="pill active" data-filter="all" onclick="setFilter('all', this)">All</button>
          <button class="pill" data-filter="ConfirmedSpecies" onclick="setFilter('ConfirmedSpecies', this)">Confirmed (<span id="pillConfirmedCount">{confirmed_count}</span>)</button>
          <button class="pill" data-filter="NeedsReview" onclick="setFilter('NeedsReview', this)">Needs Review (<span id="pillNeedsReviewCount">{needs_review_count}</span>)</button>
          <button class="pill" data-filter="NoBirdDetected" onclick="setFilter('NoBirdDetected', this)">No Subject (<span id="pillNoBirdCount">{no_bird_count}</span>)</button>
          <button class="pill" data-filter="HumanValidated" onclick="setFilter('HumanValidated', this)">Human-Validated (<span id="pillValidatedCount">{human_validated_count}</span>)</button>
          <button class="pill" data-filter="HumanCorrected" onclick="setFilter('HumanCorrected', this)">Human-Corrected (<span id="pillCorrectedCount">{human_corrected_count}</span>)</button>
        </div>
      </div>
    </div>
    <div class="sub-pills-row" id="categorySubPillsRow">
      <span class="pills-group-label">Category</span>
      <div class="category-pills" id="categoryPills">
        <button class="pill category-pill active" data-category="all" onclick="setCategoryFilter('all', this)">All (<span id="catCountAll">{total_photos}</span>)</button>
        <button class="pill category-pill" data-category="Bird" onclick="setCategoryFilter('Bird', this)">Bird (<span id="catCountBird">{bird_count}</span>)</button>
        <button class="pill category-pill" data-category="Mammalia" onclick="setCategoryFilter('Mammalia', this)">Mammalia (<span id="catCountMammalia">{mammalia_count}</span>)</button>
        <button class="pill category-pill" data-category="Insecta" onclick="setCategoryFilter('Insecta', this)">Insecta (<span id="catCountInsecta">{insecta_count}</span>)</button>
        <button class="pill category-pill" data-category="Reptilia" onclick="setCategoryFilter('Reptilia', this)">Reptilia (<span id="catCountReptilia">{reptilia_count}</span>)</button>
        <button class="pill category-pill" data-category="Amphibia" onclick="setCategoryFilter('Amphibia', this)">Amphibia (<span id="catCountAmphibia">{amphibia_count}</span>)</button>
        <button class="pill category-pill" data-category="Scenery" onclick="setCategoryFilter('Scenery', this)">Scenery (<span id="catCountScenery">{scenery_count}</span>)</button>
        <button class="pill category-pill" data-category="Architecture" onclick="setCategoryFilter('Architecture', this)">Architecture (<span id="catCountArchitecture">{architecture_count}</span>)</button>
        <button class="pill category-pill" data-category="Portrait" onclick="setCategoryFilter('Portrait', this)">Portrait (<span id="catCountPortrait">{portrait_count}</span>)</button>
        <button class="pill category-pill" data-category="Abstract" onclick="setCategoryFilter('Abstract', this)">Abstract (<span id="catCountAbstract">{abstract_count}</span>)</button>
        <button class="pill category-pill" data-category="No_Subject_Detected" onclick="setCategoryFilter('No_Subject_Detected', this)">No Subject (<span id="catCountNoSubject">{no_subject_count}</span>)</button>
      </div>
    </div>
  </div>

  <div class="gallery-grid" id="galleryGrid">
    <!-- Populated by JavaScript -->
  </div>

  <!-- Pagination Controls Bar -->
  <div class="pagination-bar" id="paginationBar">
    <div class="pagination-info" id="paginationInfo">Showing 0 of 0 photos</div>
    <div class="pagination-controls" id="paginationControls">
      <button class="pagination-btn" id="btnPrevPage" onclick="goToPrevPage()">Previous</button>
      <div class="pagination-pages" id="paginationPages"></div>
      <button class="pagination-btn" id="btnNextPage" onclick="goToNextPage()">Next</button>
    </div>
    <div class="pagination-page-size">
      <label for="pageSizeSelect">Per page:</label>
      <select id="pageSizeSelect" class="pagination-select" onchange="handlePageSizeChange(this.value)">
        <option value="60" selected>60</option>
        <option value="120">120</option>
        <option value="240">240</option>
        <option value="all">All</option>
      </select>
    </div>
  </div>
</div>

<!-- Floating Multi-Selection Action Bar -->
<div class="selection-bar" id="selectionBar">
  <div class="selection-bar-count">
    Selected: <span id="selectedCountBadge">0</span>
  </div>
  <div class="selection-bar-actions">
    <button class="btn btn-secondary btn-sm" onclick="clearSelection()" title="Clear selection (Esc)" style="padding: 6px 12px; font-size: 0.8rem;">
      Clear
    </button>
    <button class="btn btn-primary btn-sm" id="btnValidateSelected" onclick="validateSelectedItems()" style="padding: 6px 14px; font-size: 0.8rem; background: #2563eb; color: #fff; font-weight: 600; border-radius: 9999px;">
      ✓ Mark Validated
    </button>
    <button class="btn btn-primary btn-sm" id="btnCorrectSelected" onclick="openModalForSelection()" style="padding: 6px 14px; font-size: 0.8rem; background: var(--accent-blue); color: #fff; font-weight: 600; border-radius: 9999px;">
      <svg width="14" height="14" fill="currentColor" viewBox="0 0 20 20" style="vertical-align: middle; margin-right: 4px;"><path d="M13.586 3.586a2 2 0 112.828 2.828l-.793.793-2.828-2.828.793-.793zM11.379 5.793L3 14.172V17h2.828l8.38-8.379-2.83-2.828z"/></svg>
      Correct Selected (<span id="selectedCountBtn">0</span>)
    </button>
  </div>
</div>

<!-- Mislabel Correction Modal -->
<div class="modal-backdrop" id="correctionModal">
  <div class="modal-box">
    <div class="modal-header">
      <h2>Correct Classification</h2>
      <button class="modal-close" onclick="closeModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div class="selected-photo-row" id="modalPhotoSummary">
        <img id="modalPhotoThumb" class="modal-thumb" src="" alt="Thumbnail"/>
        <div class="modal-photo-details">
          <div class="modal-photo-name" id="modalCurrentSpecies">-</div>
          <div class="modal-photo-sub" id="modalCurrentPath">-</div>
        </div>
      </div>

      <div style="margin-bottom: 12px;">
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Category:
        </label>
        <div class="category-pills" id="modalCategoryPills" style="display: flex; flex-wrap: wrap; gap: 6px;">
          <button type="button" class="cat-pill active" data-modal-category="Bird" onclick="selectModalCategory('Bird')">Bird</button>
          <button type="button" class="cat-pill" data-modal-category="Mammalia" onclick="selectModalCategory('Mammalia')">Mammalia</button>
          <button type="button" class="cat-pill" data-modal-category="Reptilia" onclick="selectModalCategory('Reptilia')">Reptilia</button>
          <button type="button" class="cat-pill" data-modal-category="Amphibia" onclick="selectModalCategory('Amphibia')">Amphibia</button>
          <button type="button" class="cat-pill" data-modal-category="Insecta" onclick="selectModalCategory('Insecta')">Insecta</button>
          <button type="button" class="cat-pill" data-modal-category="Scenery" onclick="selectModalCategory('Scenery')">Scenery</button>
          <button type="button" class="cat-pill" data-modal-category="Portrait" onclick="selectModalCategory('Portrait')">Portrait</button>
          <button type="button" class="cat-pill" data-modal-category="Architecture" onclick="selectModalCategory('Architecture')">Architecture</button>
          <button type="button" class="cat-pill" data-modal-category="Abstract" onclick="selectModalCategory('Abstract')">Abstract</button>
          <button type="button" class="cat-pill" data-modal-category="No_Subject_Detected" onclick="selectModalCategory('No_Subject_Detected')">No Subject</button>
        </div>
      </div>

      <div>
        <label id="modalSpeciesLabel" style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Select Correct Species / Subject:
        </label>
        <div class="autocomplete-wrap">
          <input type="text" id="speciesSearchInput" class="autocomplete-input" placeholder="Start typing bird name (e.g. Painted Stork)..." autocomplete="off" oninput="handleSpeciesAutocomplete()"/>
          <div class="suggestions-list" id="speciesSuggestions"></div>
        </div>
      </div>

      <div>
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Generated Correction Command (`avicull correct` / `mv`):
        </label>
        <div style="font-size: 0.78rem; color: var(--text-muted); margin-bottom: 6px;">
          Note: Run from the catalog directory or execute apply_corrections.sh to sync the SQLite manifest and relink/rename files.
        </div>
        <div class="command-box" id="commandOutput">Select a species above to compute destination filename and avicull correct command...</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" id="btnValidateModal" onclick="validateActiveModalItems()" style="border-color: rgba(59, 130, 246, 0.5); color: #60a5fa;">✓ Validate</button>
      <button class="btn btn-secondary" id="btnCopyCommand" onclick="copyCurrentCommand()">Copy Command</button>
      <button class="btn btn-primary" id="btnAddToBatch" onclick="addToBatch()">Add to Batch Script</button>
    </div>
  </div>
</div>

<!-- Trip Location Override Modal -->
<div class="modal-backdrop" id="locationModal">
  <div class="modal-box">
    <div class="modal-header">
      <h2>Update Trip Geographic Location</h2>
      <button class="modal-close" onclick="closeLocationModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div style="display:flex;gap:8px;margin-bottom:16px;border-bottom:1px solid var(--border-color);padding-bottom:8px;">
        <button id="tabSingle" class="btn btn-secondary" onclick="switchLocationTab('single')"
                style="font-size:0.8rem;padding:4px 12px;background:var(--accent-blue);">Single / Selection</button>
        <button id="tabBulk" class="btn btn-secondary" onclick="switchLocationTab('bulk')"
                style="font-size:0.8rem;padding:4px 12px;">Directory Overrides</button>
      </div>

      <div id="locationSinglePanel">
        <div style="font-size: 0.85rem; color: var(--text-secondary); margin-bottom: 12px; line-height: 1.5;">
          Assigning GPS coordinates or an eBird gazetteer region refines the Bayesian priors used during classification, elevating local species probabilities and suppressing non-native false positives.
        </div>

        <div>
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Location Scope / Target:
          </label>
          <select id="locationScopeSelect" class="autocomplete-input" style="margin-bottom: 12px;" onchange="handleLocationScopeChange()">
            <option value="trip">Whole Trip / Directory</option>
            <option value="directory">Subdirectory / Sub-folder...</option>
            <option value="selection">Selected Photos (<span id="locationScopeCount">0</span>)</option>
          </select>
        </div>

        <div id="locationSubdirRow" style="display: none; margin-bottom: 12px;">
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Select Subdirectory / Sub-folder:
          </label>
          <select id="locationSubdirSelect" class="autocomplete-input" onchange="handleLocationInput()">
            <option value="">-- Choose Subdirectory --</option>
          </select>
        </div>

        <div>
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Location (Place Name, Coordinates, DMS, or Google Maps URL):
          </label>
          <input type="text" id="locationInput" class="autocomplete-input" placeholder="e.g. 34.1526, 77.5771, 34°09'N 77°34'E, Google Maps URL, or Leh" autocomplete="off" oninput="handleLocationInput()"/>
        </div>

        <div style="margin-top: 10px; margin-bottom: 6px;">
          <label style="display: flex; align-items: center; gap: 8px; font-size: 0.85rem; color: var(--text-primary); cursor: pointer; user-select: none;">
            <input type="checkbox" id="reclassifyOnLocationChange" checked onchange="handleLocationInput()" style="cursor: pointer;"/>
            Reclassify on location change (--reclassify)
          </label>
        </div>

        <div>
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Generated Location Command (`avicull location`):
          </label>
          <div class="command-box" id="locationCommandOutput">Enter a location name or coordinates above to generate location command...</div>
        </div>
      </div>

      <div id="bulkLocationPanel" style="display:none;">
        <p style="font-size:0.82rem; color:var(--text-secondary); margin-bottom:8px;">
          Set a different location for each subdirectory. Each row generates an independent
          <code>avicull location --dir … --location …</code> command.
        </p>
        <div id="bulkLocationRows"></div>
        <button class="btn btn-secondary" style="margin-top:8px;" onclick="addBulkLocationRow()">+ Add Directory Row</button>
        <div style="margin-top: 10px; margin-bottom: 6px;">
          <label style="display: flex; align-items: center; gap: 8px; font-size: 0.85rem; color: var(--text-primary); cursor: pointer; user-select: none;">
            <input type="checkbox" id="bulkReclassifyOnLocationChange" checked onchange="renderBulkLocationPreview()" style="cursor: pointer;"/>
            Reclassify on location change (--reclassify)
          </label>
        </div>
        <div style="margin-top:14px;">
          <label style="font-size:0.85rem;font-weight:600;color:var(--text-secondary);margin-bottom:6px;display:block;">
            Generated Commands:
          </label>
          <div class="command-box" id="bulkLocationCommandOutput">Add rows above to generate commands…</div>
        </div>
        <div style="display:flex;gap:8px;margin-top:8px;">
          <button class="btn btn-secondary" onclick="copyBulkLocationCommands()">Copy Commands</button>
          <button class="btn btn-primary" onclick="openReclassifyReviewModal()">Review your classifications</button>
          <button class="btn btn-primary" onclick="applyBulkLocationBatch()">Add to Batch Script</button>
        </div>
      </div>
    </div>
    <div class="modal-footer" id="locationModalFooter">
      <button class="btn btn-secondary" id="btnCopyLocationCommand" onclick="copyLocationCommand()">Copy Command</button>
      <button class="btn btn-primary" id="btnReclassifyModalTrigger" onclick="openReclassifyReviewModal()">Review your classifications</button>
      <button class="btn btn-primary" id="btnAddLocationToBatch" onclick="addLocationToBatch()">Add to Batch Script</button>
    </div>
  </div>
</div>

<!-- Reclassification Review / Diff Modal -->
<div class="modal-backdrop" id="reclassifyModal">
  <div class="modal-box" style="max-width: 780px;">
    <div class="modal-header">
      <h2>Review Your Classifications</h2>
      <button class="modal-close" onclick="closeReclassifyModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div style="font-size: 0.85rem; color: var(--text-secondary); margin-bottom: 8px;">
        Location priors have recalculated potential species probabilities. Review proposed reclassifications below<span id="reclassifyScopeDesc" style="font-weight:600;color:var(--text-primary);"></span>:
      </div>

      <div class="diff-header-bar">
        <div>
          <button class="diff-bulk-btn" id="btnTakeAll" onclick="setAllReclassifyChoices('take')">✓ Take All</button>
          <button class="diff-bulk-btn" id="btnKeepAll" onclick="setAllReclassifyChoices('keep')" style="margin-left: 6px;">✕ Keep All</button>
        </div>
        <div style="font-size: 0.8rem; color: var(--text-muted);">
          Items to update: <span id="reclassifyChangeCount">0</span>
        </div>
      </div>

      <div class="diff-table-container">
        <table class="diff-table">
          <thead>
            <tr>
              <th style="width: 50px;">Photo</th>
              <th>Current Species</th>
              <th>Proposed Species</th>
              <th style="width: 140px; text-align: right;">Action</th>
            </tr>
          </thead>
          <tbody id="reclassifyDiffTableBody">
            <!-- Populated by JavaScript -->
          </tbody>
        </table>
      </div>

      <div style="margin-top: 14px;">
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Generated Batch Script Commands:
        </label>
        <div class="command-box" id="reclassifyCommandOutput">Review choices above to generate commands...</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" onclick="closeReclassifyModal()">Cancel</button>
      <button class="btn btn-secondary" id="btnCopyReclassifyCommand" onclick="copyReclassifyCommand()">Copy Commands</button>
      <button class="btn btn-primary" id="btnApplyReclassifyBatch" onclick="applyReclassifyBatch()">Add to Batch Script</button>
    </div>
  </div>
</div>

<!-- Cloud-Evicted Files Modal -->
<div class="modal-backdrop" id="evictedModal">
  <div class="modal-box" style="max-width: 760px;">
    <div class="modal-header">
      <h2>Cloud-Evicted Files (<span id="evictedModalCount">0</span>)</h2>
      <button class="modal-close" onclick="closeEvictedModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div style="font-size: 0.85rem; color: var(--text-secondary); margin-bottom: 12px; line-height: 1.4;">
        The following photos are marked as dataless faults on macOS FileProvider (iCloud Drive / cloud storage). Their metadata and classifications are cached locally, but full image payloads are currently offloaded to cloud storage.
      </div>
      <div id="evictedListContainer" style="max-height: 320px; overflow-y: auto; border: 1px solid var(--border-color); border-radius: 6px; padding: 8px; background: rgba(0,0,0,0.02); font-family: monospace; font-size: 0.8rem;">
      </div>
      <div style="margin-top: 14px;">
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Download / Materialize Command:
        </label>
        <div class="command-box" id="evictedCommandOutput">Select or view script below…</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" onclick="closeEvictedModal()">Close</button>
      <button class="btn btn-secondary" onclick="copyEvictedBatchScript()">Copy Download Script</button>
      <button class="btn btn-primary" onclick="downloadEvictedBatchScript()">Download materialize_evicted.sh</button>
    </div>
  </div>
</div>

<!-- Species Deep Dive Modal -->
<div class="modal-backdrop" id="speciesDeepDiveModal" onclick="if(event.target===this)closeSpeciesDeepDiveModal()">
  <div class="modal-box species-dd-box">
    <div class="modal-header">
      <h2>Species Deep Dive (<span id="speciesDdTotalCount">0</span>)</h2>
      <button class="modal-close" onclick="closeSpeciesDeepDiveModal()">&times;</button>
    </div>
    <div class="modal-body species-dd-body">
      <div class="species-dd-sidebar">
        <div class="species-dd-controls">
          <input type="text" id="speciesDdSearchInput" placeholder="Filter species..." oninput="renderSpeciesDeepDiveList()" />
          <button class="btn btn-secondary" id="speciesDdSortBtn" onclick="toggleSpeciesDeepDiveSort()" title="Toggle sort order" style="padding: 6px 10px; font-size: 0.78rem; white-space: nowrap;">Count ↓</button>
        </div>
        <div class="species-dd-pills" id="speciesDdCategoryPills"></div>
        <div class="species-dd-list" id="speciesDdList"></div>
      </div>
      <div class="species-dd-detail" id="speciesDdDetail">
        <div style="color: var(--text-secondary); font-size: 0.9rem; padding: 24px 0;">Select a species to view image stats, locations, and file paths.</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" onclick="closeSpeciesDeepDiveModal()">Close</button>
    </div>
  </div>
</div>

<!-- Asset Access Inspector Drawer -->
<div class="inspector-drawer" id="assetInspectorDrawer">
  <div class="inspector-header">
    <div class="inspector-header-info">
      <div class="inspector-title" id="inspectorTitle">Asset Access Details</div>
      <div class="inspector-subtitle" id="inspectorSubtitle">-</div>
    </div>
    <button class="inspector-close" onclick="closeAssetInspector()" title="Close Inspector (Esc)">&times;</button>
  </div>
  <div class="inspector-body" id="inspectorBody">
    <!-- Populated by JavaScript -->
  </div>
</div>

<!-- Global Toast Notification -->
<div class="catalog-toast" id="catalogToast">Copied to clipboard</div>

<!-- Embedded JSON Data for Offline Interactivity -->
<script src="avicull_catalog_files/inat_vertebrates.js"></script>
<script id="catalog-data" type="application/json">
{json_data}
</script>

"##,
        trip_name = trip_name_escaped,
        mode_display = mode_display,
        total_photos = payload.stats.total_photos,
        species_count = payload.stats.species_count,
        confirmed_count = payload.stats.confirmed_count,
        needs_review_count = payload.stats.needs_review_count,
        no_bird_count = payload.stats.no_bird_count,
        bird_count = payload.stats.bird_count,
        mammalia_count = payload.stats.mammalia_count,
        insecta_count = payload.stats.insecta_count,
        reptilia_count = payload.stats.reptilia_count,
        amphibia_count = payload.stats.amphibia_count,
        scenery_count = payload.stats.scenery_count,
        architecture_count = payload.stats.architecture_count,
        portrait_count = payload.stats.portrait_count,
        abstract_count = payload.stats.abstract_count,
        no_subject_count = payload.stats.no_subject_count,
        human_validated_count = payload.stats.human_validated_count,
        human_corrected_count = payload.stats.human_corrected_count,
        trip_location_display = trip_location_display,
        json_data = json_data
    )
}
