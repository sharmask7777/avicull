import { test, expect } from '@playwright/test';
import { execFileSync } from 'child_process';
import fs from 'fs';
import os from 'os';
import path from 'path';

const FIXTURE_PATH = `file://${path.resolve(__dirname, '../../fixtures/test_bird_catalog.html')}`;

// Helper modifier: Mac uses 'Meta', other OSes can use 'Control' or 'Meta'
const CMD_MODIFIER = process.platform === 'darwin' ? 'Meta' : 'Control';

test.describe('Avicull Bird Photo Catalog E2E Tests', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(FIXTURE_PATH);
    await page.waitForLoadState('domcontentloaded');
  });

  test.describe('Initial Render & Statistics', () => {
    test('renders header title, mode badge, and batch action buttons with zero count', async ({ page }) => {
      await expect(page.locator('header h1')).toHaveText('Himalayan & Plains Birding 2026');
      await expect(page.locator('header .badge-mode')).toHaveText('In-Place Renamed');

      const batchCount = page.locator('#batchCount');
      await expect(batchCount).toHaveText('0');
      const batchCountCopy = page.locator('#batchCountCopy');
      await expect(batchCountCopy).toHaveText('0');

      await expect(page.locator('#btnDownloadBatch')).toContainText('Download apply_corrections.sh (0)');
      await expect(page.locator('#btnCopyBatchScript')).toContainText('Copy Batch Script (0)');
    });

    test('displays accurate summary stat cards', async ({ page }) => {
      await expect(page.locator('#statTotal')).toHaveText('8');
      await expect(page.locator('#statSpecies')).toHaveText('6');
      await expect(page.locator('#statConfirmed')).toHaveText('4');
      await expect(page.locator('#statReview')).toHaveText('2');
    });

    test('renders all 8 cards initially and keeps selection bar / modal hidden', async ({ page }) => {
      const cards = page.locator('#galleryGrid .card');
      await expect(cards).toHaveCount(8);

      const selectionBar = page.locator('#selectionBar');
      await expect(selectionBar).not.toHaveClass(/visible/);

      const modal = page.locator('#correctionModal');
      await expect(modal).not.toHaveClass(/open/);
    });
  });

  test.describe('Filter Pills Navigation', () => {
    test('filters to Confirmed cards only', async ({ page }) => {
      const confirmedPill = page.locator('.filter-pills button[data-filter="ConfirmedSpecies"]');
      await confirmedPill.click();
      await expect(confirmedPill).toHaveClass(/active/);

      const cards = page.locator('#galleryGrid .card');
      await expect(cards).toHaveCount(4);
      for (let i = 0; i < 4; i++) {
        await expect(cards.nth(i).locator('.badge-tier')).toHaveClass(/badge-confirmed/);
      }
    });

    test('filters to Needs Review cards only', async ({ page }) => {
      const reviewPill = page.locator('.filter-pills button[data-filter="NeedsReview"]');
      await reviewPill.click();
      await expect(reviewPill).toHaveClass(/active/);

      const cards = page.locator('#galleryGrid .card');
      await expect(cards).toHaveCount(2);
      for (let i = 0; i < 2; i++) {
        await expect(cards.nth(i).locator('.badge-tier')).toHaveClass(/badge-review/);
      }
    });

    test('filters to No Bird cards only', async ({ page }) => {
      const noBirdPill = page.locator('.filter-pills button[data-filter="NoBirdDetected"]');
      await noBirdPill.click();
      await expect(noBirdPill).toHaveClass(/active/);

      const cards = page.locator('#galleryGrid .card');
      await expect(cards).toHaveCount(2);
      for (let i = 0; i < 2; i++) {
        await expect(cards.nth(i).locator('.badge-tier')).toHaveClass(/badge-nobird/);
      }
    });

    test('resets filter back to All', async ({ page }) => {
      // First switch to No Bird
      await page.locator('.filter-pills button[data-filter="NoBirdDetected"]').click();
      await expect(page.locator('#galleryGrid .card')).toHaveCount(2);

      // Now click All
      const allPill = page.locator('.filter-pills button[data-filter="all"]');
      await allPill.click();
      await expect(allPill).toHaveClass(/active/);
      await expect(page.locator('#galleryGrid .card')).toHaveCount(8);
    });
  });

  test.describe('Search Input Filtering', () => {
    test('filters cards dynamically by species common name', async ({ page }) => {
      const searchInput = page.locator('#searchInput');
      await searchInput.fill('Sparrow');

      const cards = page.locator('#galleryGrid .card');
      await expect(cards).toHaveCount(2);
      await expect(cards.nth(0)).toContainText('House Sparrow');
      await expect(cards.nth(1)).toContainText('Eurasian Tree Sparrow');
    });

    test('filters cards dynamically by primary filename', async ({ page }) => {
      const searchInput = page.locator('#searchInput');
      await searchInput.fill('IMG_1003');

      const cards = page.locator('#galleryGrid .card');
      await expect(cards).toHaveCount(1);
      await expect(cards.first()).toContainText('Coppersmith Barbet');
    });

    test('displays empty state message when search yields no matches', async ({ page }) => {
      const searchInput = page.locator('#searchInput');
      await searchInput.fill('NonExistentPenguinXYZ');

      const cards = page.locator('#galleryGrid .card');
      await expect(cards).toHaveCount(0);
      const emptyState = page.locator('.empty-state');
      await expect(emptyState).toBeVisible();
      await expect(emptyState).toContainText('No photos matched your filter or search query.');

      // Clearing search restores items
      await searchInput.fill('');
      await expect(page.locator('#galleryGrid .card')).toHaveCount(8);
    });
  });

  test.describe('Card Selection & Multi-Select Flows', () => {
    test('single click selects 1 card and displays floating selection bar', async ({ page }) => {
      const firstCard = page.locator('#card-bundle-1');
      await firstCard.click();

      await expect(firstCard).toHaveClass(/selected/);
      const bar = page.locator('#selectionBar');
      await expect(bar).toHaveClass(/visible/);
      await expect(page.locator('#selectedCountBadge')).toHaveText('1');
      await expect(page.locator('#selectedCountBtn')).toHaveText('1');
    });

    test('Cmd/Ctrl+Click enables disjoint multi-selection with updated count', async ({ page }) => {
      const firstCard = page.locator('#card-bundle-1');
      const secondCard = page.locator('#card-bundle-2');

      // Click first card
      await firstCard.click();
      await expect(firstCard).toHaveClass(/selected/);

      // Cmd/Ctrl+Click second card
      await secondCard.click({ modifiers: [CMD_MODIFIER] });

      await expect(firstCard).toHaveClass(/selected/);
      await expect(secondCard).toHaveClass(/selected/);
      await expect(page.locator('#selectedCountBadge')).toHaveText('2');
      await expect(page.locator('#selectedCountBtn')).toHaveText('2');
    });

    test('Shift+Click selects contiguous range of cards and updates count', async ({ page }) => {
      // Click 1st card (bundle-1)
      await page.locator('#card-bundle-1').click();
      await expect(page.locator('#selectedCountBadge')).toHaveText('1');

      // Shift+Click 4th card (bundle-4) -> should select bundle-1, bundle-2, bundle-3, bundle-4
      await page.locator('#card-bundle-4').click({ modifiers: ['Shift'] });

      await expect(page.locator('#card-bundle-1')).toHaveClass(/selected/);
      await expect(page.locator('#card-bundle-2')).toHaveClass(/selected/);
      await expect(page.locator('#card-bundle-3')).toHaveClass(/selected/);
      await expect(page.locator('#card-bundle-4')).toHaveClass(/selected/);

      await expect(page.locator('#selectedCountBadge')).toHaveText('4');
      await expect(page.locator('#selectedCountBtn')).toHaveText('4');
    });

    test('Clear selection button clears all selected cards and hides floating bar', async ({ page }) => {
      // Select two cards
      await page.locator('#card-bundle-1').click();
      await page.locator('#card-bundle-2').click({ modifiers: [CMD_MODIFIER] });
      await expect(page.locator('#selectionBar')).toHaveClass(/visible/);

      // Click Clear button in floating bar
      await page.locator('#selectionBar button:has-text("Clear")').click();

      await expect(page.locator('#selectionBar')).not.toHaveClass(/visible/);
      await expect(page.locator('#card-bundle-1')).not.toHaveClass(/selected/);
      await expect(page.locator('#card-bundle-2')).not.toHaveClass(/selected/);
    });

    test('Escape key clears selection and hides floating bar', async ({ page }) => {
      await page.locator('#card-bundle-1').click();
      await expect(page.locator('#selectionBar')).toHaveClass(/visible/);

      // Press Escape key
      await page.keyboard.press('Escape');

      await expect(page.locator('#selectionBar')).not.toHaveClass(/visible/);
      await expect(page.locator('#card-bundle-1')).not.toHaveClass(/selected/);
    });

    test('Cmd+A / Ctrl+A selects all visible cards', async ({ page }) => {
      // Focus outside inputs (e.g. click body or container)
      await page.locator('.container').click();

      // Press Cmd+A or Ctrl+A
      await page.keyboard.press(`${CMD_MODIFIER}+a`);

      const cards = page.locator('#galleryGrid .card');
      const count = await cards.count();
      expect(count).toBe(8);

      for (let i = 0; i < count; i++) {
        await expect(cards.nth(i)).toHaveClass(/selected/);
      }

      await expect(page.locator('#selectedCountBadge')).toHaveText('8');
      await expect(page.locator('#selectionBar')).toHaveClass(/visible/);

      // Press Escape to clear
      await page.keyboard.press('Escape');
      await expect(page.locator('#selectionBar')).not.toHaveClass(/visible/);
    });
  });

  test.describe('Species Correction Modal', () => {
    test('opens modal from card "Correct Species" button for single card', async ({ page }) => {
      const correctBtn = page.locator('#card-bundle-1 .btn-correct');
      await correctBtn.click();

      const modal = page.locator('#correctionModal');
      await expect(modal).toHaveClass(/open/);

      await expect(page.locator('#modalCurrentSpecies')).toHaveText('House Sparrow');
      await expect(page.locator('#modalCurrentPath')).toContainText('IMG_1001_House_Sparrow');
    });

    test('autocomplete search suggests matches and clicking suggestion updates command preview', async ({ page }) => {
      // Open modal for card 1
      await page.locator('#card-bundle-1 .btn-correct').click();
      await expect(page.locator('#correctionModal')).toHaveClass(/open/);

      // Type "Barbet" in autocomplete input
      const speciesInput = page.locator('#speciesSearchInput');
      await speciesInput.fill('Barbet');

      const suggestionsList = page.locator('#speciesSuggestions');
      await expect(suggestionsList).toHaveClass(/open/);

      // Should suggest Coppersmith Barbet and Great Barbet
      const suggestionItems = suggestionsList.locator('.suggestion-item');
      await expect(suggestionItems).toHaveCount(2);
      await expect(suggestionItems.nth(0)).toHaveText('Coppersmith Barbet');
      await expect(suggestionItems.nth(1)).toHaveText('Great Barbet');

      // Click "Great Barbet"
      await suggestionItems.nth(1).click();

      await expect(speciesInput).toHaveValue('Great Barbet');
      await expect(suggestionsList).not.toHaveClass(/open/);

      // Command output preview should update with Great_Barbet
      const commandBox = page.locator('#commandOutput');
      await expect(commandBox).toContainText('Great_Barbet');
      await expect(commandBox).toContainText('IMG_1001');
    });

    test('"No Subject" category pill sets unclassified state and updates command preview', async ({ page }) => {
      // Open modal for card 1
      await page.locator('#card-bundle-1 .btn-correct').click();
      await expect(page.locator('#correctionModal')).toHaveClass(/open/);

      // Click "No Subject" category pill
      await page.locator('#modalCategoryPills button[data-modal-category="No_Subject_Detected"]').click();

      await expect(page.locator('#modalSpeciesLabel')).toHaveText('Classification: No Subject');
      const commandBox = page.locator('#commandOutput');
      await expect(commandBox).toContainText('No_Subject_Detected');
    });

    test('"Add to Batch Script" adds correction to batch, closes modal, and updates header counter', async ({ page }) => {
      // Ensure initial counter is 0
      await expect(page.locator('#batchCount')).toHaveText('0');

      // Open modal for card 1
      await page.locator('#card-bundle-1 .btn-correct').click();
      await expect(page.locator('#correctionModal')).toHaveClass(/open/);

      // Select a new species via autocomplete
      await page.locator('#speciesSearchInput').fill('Painted Stork');
      await page.locator('#speciesSuggestions .suggestion-item:has-text("Painted Stork")').click();

      // Click "Add to Batch Script"
      await page.locator('#btnAddToBatch').click();

      // Modal should be closed
      await expect(page.locator('#correctionModal')).not.toHaveClass(/open/);

      // Header batch counts should update to 1
      await expect(page.locator('#batchCount')).toHaveText('1');
      await expect(page.locator('#batchCountCopy')).toHaveText('1');
      await expect(page.locator('#btnDownloadBatch')).toContainText('Download apply_corrections.sh (1)');
    });

    test('multi-item modal displays selected count, stem summaries, and batch adds all', async ({ page }) => {
      // Select cards 1 and 2
      await page.locator('#card-bundle-1').click();
      await page.locator('#card-bundle-2').click({ modifiers: [CMD_MODIFIER] });

      await expect(page.locator('#selectedCountBadge')).toHaveText('2');

      // Click floating bar "Correct Selected (2)"
      await page.locator('#btnCorrectSelected').click();

      const modal = page.locator('#correctionModal');
      await expect(modal).toHaveClass(/open/);

      // Summary displays "2 Photos Selected" and stem list
      await expect(page.locator('#modalCurrentSpecies')).toHaveText('2 Photos Selected');
      await expect(page.locator('#modalCurrentPath')).toContainText('IMG_1001, IMG_1002');

      // Type "Sparrow" in autocomplete
      const speciesInput = page.locator('#speciesSearchInput');
      await speciesInput.fill('Sparrow');

      const suggestions = page.locator('#speciesSuggestions .suggestion-item');
      await expect(suggestions).toHaveCount(2);

      // Choose "House Sparrow"
      await suggestions.filter({ hasText: 'House Sparrow' }).first().click();

      // Command output preview contains instructions for both items
      const cmdBox = page.locator('#commandOutput');
      await expect(cmdBox).toContainText('IMG_1001');
      await expect(cmdBox).toContainText('IMG_1002');

      // Add to batch
      await page.locator('#btnAddToBatch').click();
      await expect(modal).not.toHaveClass(/open/);

      // Header count should increment by 2
      await expect(page.locator('#batchCount')).toHaveText('2');
      await expect(page.locator('#btnDownloadBatch')).toContainText('Download apply_corrections.sh (2)');
    });
  });

  test.describe('Trip Location Override Modal', () => {
    test('displays current trip location in header and opens location modal', async ({ page }) => {
      // Verify explicit location label
      const prefix = page.locator('.location-prefix');
      await expect(prefix).toBeVisible();
      await expect(prefix).toHaveText('Location of the current directory:');

      const locBadge = page.locator('#headerLocationBadge');
      await expect(locBadge).toBeVisible();
      await expect(page.locator('#headerLocationText')).toContainText('Leh, Ladakh');

      // Verify dedicated "modify locations of directory and subdirectory" button to the right
      const modifyBtn = page.locator('#btnModifyLocations');
      await expect(modifyBtn).toBeVisible();
      await expect(modifyBtn).toHaveText('modify locations of directory and subdirectory');

      // Verify dedicated "Review your classifications" button in header
      const mainReviewBtn = page.locator('#btnMainReviewClassifications');
      await expect(mainReviewBtn).toBeVisible();
      await expect(mainReviewBtn).toHaveText('Review your classifications');

      // Clicking modify locations button opens location modal
      await modifyBtn.click();
      const locModal = page.locator('#locationModal');
      await expect(locModal).toHaveClass(/open/);

      // Close modal
      await page.locator('#locationModal .modal-close').click();
      await expect(locModal).not.toHaveClass(/open/);

      // Clicking main "Review your classifications" button directly opens review modal
      await mainReviewBtn.click();
      const reclassModal = page.locator('#reclassifyModal');
      await expect(reclassModal).toHaveClass(/open/);
      await expect(reclassModal.locator('h2')).toHaveText('Review Your Classifications');
      await page.locator('#reclassifyModal .modal-close').click();
      await expect(reclassModal).not.toHaveClass(/open/);

      // Click location badge to open modal
      await locBadge.click();
      await expect(locModal).toHaveClass(/open/);

      // Input shows current location
      const locInput = page.locator('#locationInput');
      await expect(locInput).toHaveValue('Leh, Ladakh');

      // Update location to "Keoladeo, Bharatpur"
      await locInput.fill('Keoladeo, Bharatpur');

      const cmdBox = page.locator('#locationCommandOutput');
      await expect(cmdBox).toContainText('avicull location --location "Keoladeo, Bharatpur"');

      // Add to batch script
      await page.locator('#btnAddLocationToBatch').click();
      await expect(locModal).not.toHaveClass(/open/);

      // Header batch count increments by 1
      await expect(page.locator('#batchCount')).toHaveText('1');
      await expect(page.locator('#btnDownloadBatch')).toContainText('Download apply_corrections.sh (1)');
    });

    test('supports subdirectory location override scope and populates hierarchical options', async ({ page }) => {
      const locBadge = page.locator('#headerLocationBadge');
      await locBadge.click();
      const locModal = page.locator('#locationModal');
      await expect(locModal).toHaveClass(/open/);

      // Select "Subdirectory / Sub-folder..." scope
      const scopeSelect = page.locator('#locationScopeSelect');
      await scopeSelect.selectOption('directory');

      // Subdirectory selector row becomes visible
      const subdirRow = page.locator('#locationSubdirRow');
      await expect(subdirRow).toBeVisible();

      const subdirSelect = page.locator('#locationSubdirSelect');
      await expect(subdirSelect).toBeVisible();

      // Verify subdirectories from fixture are populated
      const options = await subdirSelect.locator('option').allTextContents();
      expect(options.some(opt => opt.includes('Leh Valley'))).toBe(true);
      expect(options.some(opt => opt.includes('Shey Marshes'))).toBe(true);

      // Choose "Leh Valley/Shey Marshes"
      await subdirSelect.selectOption('Leh Valley/Shey Marshes');

      // Fill in location
      const locInput = page.locator('#locationInput');
      await locInput.fill('Shey, Ladakh');

      // Verify generated command targets the subdirectory with --dir
      const cmdBox = page.locator('#locationCommandOutput');
      await expect(cmdBox).toContainText('avicull location --dir "Leh Valley/Shey Marshes" --location "Shey, Ladakh"');

      // Close modal
      await page.locator('#locationModal .modal-close').click();
      await expect(locModal).not.toHaveClass(/open/);
    });

    test('opens reclassification review diff modal from location dialog and supports Take/Keep toggles', async ({ page }) => {
      const locBadge = page.locator('#headerLocationBadge');
      await locBadge.click();

      const locModal = page.locator('#locationModal');
      await expect(locModal).toHaveClass(/open/);

      // Verify "Review your classifications" button exists and click it
      const reclassifyBtn = page.locator('#btnReclassifyModalTrigger');
      await expect(reclassifyBtn).toBeVisible();
      await expect(reclassifyBtn).toHaveText('Review your classifications');

      // Verify "Reclassify on location change" checkbox is visible and checked by default
      const toggle = page.locator('#reclassifyOnLocationChange');
      await expect(toggle).toBeVisible();
      await expect(toggle).toBeChecked();

      // Enter location and verify command contains --reclassify
      await page.fill('#locationInput', 'Leh, Ladakh');
      await expect(page.locator('#locationCommandOutput')).toContainText('--reclassify');

      // Uncheck toggle -> command omits --reclassify
      await toggle.uncheck();
      await expect(page.locator('#locationCommandOutput')).not.toContainText('--reclassify');

      // Check it back -> command contains --reclassify
      await toggle.check();
      await expect(page.locator('#locationCommandOutput')).toContainText('--reclassify');

      await reclassifyBtn.click();

      // Location modal closes, reclassification review modal opens
      await expect(locModal).not.toHaveClass(/open/);
      const reclassModal = page.locator('#reclassifyModal');
      await expect(reclassModal).toHaveClass(/open/);
      await expect(reclassModal.locator('h2')).toHaveText('Review Your Classifications');

      // Verify diff table rows exist
      const rows = page.locator('#reclassifyDiffTableBody tr');
      await expect(rows).toHaveCount(8);

      // Verify "Take All" and "Keep All" buttons
      const btnTakeAll = page.locator('#btnTakeAll');
      const btnKeepAll = page.locator('#btnKeepAll');
      await expect(btnTakeAll).toBeVisible();
      await expect(btnKeepAll).toBeVisible();

      // Click "Keep All" -> active-keep on all pills
      await btnKeepAll.click();
      await expect(page.locator('.choice-pill.active-keep')).toHaveCount(8);

      // Click "Take All" -> active-take on all pills
      await btnTakeAll.click();
      await expect(page.locator('.choice-pill.active-take')).toHaveCount(8);

      // Add to batch script
      await page.locator('#btnApplyReclassifyBatch').click();
      await expect(reclassModal).not.toHaveClass(/open/);

      // Batch counter increments
      await expect(page.locator('#batchCount')).not.toHaveText('0');
    });
  });

  test.describe('Pagination & Thumbnail-First Rendering', () => {
    test('renders pagination controls and displays initial showing count', async ({ page }) => {
      const paginationBar = page.locator('#paginationBar');
      await expect(paginationBar).toBeVisible();

      const paginationInfo = page.locator('#paginationInfo');
      await expect(paginationInfo).toContainText('Showing all 8 photos');

      // Default pageSize is 60; for 8 items, Prev and Next should be disabled
      await expect(page.locator('#btnPrevPage')).toBeDisabled();
      await expect(page.locator('#btnNextPage')).toBeDisabled();
    });

    test('supports changing page size and navigating pages', async ({ page }) => {
      // Switch page size to 4 items per page via handlePageSizeChange
      await page.evaluate(() => {
        (window as any).handlePageSizeChange('4');
      });

      // Page 1: shows 4 cards, Showing 1-4 of 8 photos
      await expect(page.locator('#galleryGrid .card')).toHaveCount(4);
      await expect(page.locator('#paginationInfo')).toContainText('Showing 1–4 of 8 photos');
      await expect(page.locator('#btnPrevPage')).toBeDisabled();
      await expect(page.locator('#btnNextPage')).toBeEnabled();

      // Navigate to Next page (Page 2)
      await page.locator('#btnNextPage').click();
      await expect(page.locator('#galleryGrid .card')).toHaveCount(4);
      await expect(page.locator('#paginationInfo')).toContainText('Showing 5–8 of 8 photos');
      await expect(page.locator('#btnPrevPage')).toBeEnabled();
      await expect(page.locator('#btnNextPage')).toBeDisabled();

      // Navigate back to Previous page (Page 1)
      await page.locator('#btnPrevPage').click();
      await expect(page.locator('#galleryGrid .card')).toHaveCount(4);
      await expect(page.locator('#paginationInfo')).toContainText('Showing 1–4 of 8 photos');
      await expect(page.locator('#btnPrevPage')).toBeDisabled();
    });

    test('search resets to page 1 and lazy loads filtered matches', async ({ page }) => {
      // Set page size to 4 and go to page 2
      await page.evaluate(() => {
        (window as any).handlePageSizeChange('4');
        (window as any).setPage(2);
      });
      await expect(page.locator('#paginationInfo')).toContainText('Showing 5–8 of 8 photos');

      // Now search for "House Sparrow" (matches exactly 1 card)
      const searchInput = page.locator('#searchInput');
      await searchInput.fill('House Sparrow');

      // Wait for debounce and rendering
      await expect(page.locator('#galleryGrid .card')).toHaveCount(1);
      await expect(page.locator('#paginationInfo')).toContainText('Showing all 1 photo');
    });

    test('renders cards with inline thumbnail data URIs first', async ({ page }) => {
      const cards = page.locator('#galleryGrid .card');
      const firstCardImg = cards.first().locator('img');
      const src = await firstCardImg.getAttribute('src');
      expect(src).toBeTruthy();
      // Verify initialSrc is either an embedded data URI or a thumbnail, not a raw camera file
      expect(src).not.toMatch(/\.cr2$/i);
      expect(src).not.toMatch(/\.nef$/i);
    });
  });

  test.describe('Asset Access Inspector Drawer', () => {
    test('opens inspector drawer on clicking card path pill and displays high-res access details', async ({ page }) => {
      const firstCard = page.locator('#galleryGrid .card').first();
      const pathPill = firstCard.locator('.card-path');
      await expect(pathPill).toBeVisible();

      // Click the path pill
      await pathPill.click();

      // Inspector drawer should be visible and have open class
      const drawer = page.locator('#assetInspectorDrawer');
      await expect(drawer).toBeVisible();
      await expect(drawer).toHaveClass(/open/);

      // Verify inspector sections exist
      await expect(drawer.locator('.inspector-storage-badge')).toBeVisible();
      await expect(drawer.locator('.inspector-path-text')).toBeVisible();
      await expect(drawer.locator('.inspector-cmd-box')).toBeVisible();

      // Verify clicking another card switches the inspector to that card
      const secondCard = page.locator('#galleryGrid .card').nth(1);
      const secondPath = await secondCard.locator('.card-path span').first().innerText();
      await secondCard.click();
      await expect(drawer.locator('.inspector-path-text')).toHaveText(secondPath.trim());

      // Verify closing with Escape key
      await page.keyboard.press('Escape');
      await expect(drawer).not.toHaveClass(/open/);
    });

    test('copies Finder reveal command and primary path from inspector actions without JS syntax errors', async ({ page }) => {
      const pageErrors: string[] = [];
      page.on('pageerror', (err) => pageErrors.push(err.message));

      await page.evaluate(() => {
        (window as unknown as { __copiedTexts: string[] }).__copiedTexts = [];
        Object.defineProperty(navigator, 'clipboard', {
          value: {
            writeText: async (text: string) => {
              (window as unknown as { __copiedTexts: string[] }).__copiedTexts.push(text);
            }
          },
          configurable: true
        });
      });

      const firstCard = page.locator('#galleryGrid .card').first();
      await firstCard.locator('.card-path').click();

      const drawer = page.locator('#assetInspectorDrawer');
      await expect(drawer).toHaveClass(/open/);

      const expectedCmd = (await drawer.locator('.inspector-cmd-box span').first().innerText()).trim();
      const finderCopyBtn = drawer.locator('.inspector-cmd-box button').first();
      await finderCopyBtn.click();

      const expectedPath = (await drawer.locator('.inspector-path-text').innerText()).trim();
      const pathCopyBtn = drawer.locator('button:has-text("Copy Path")');
      await pathCopyBtn.click();

      const copied = await page.evaluate(() => (window as unknown as { __copiedTexts: string[] }).__copiedTexts);
      expect(pageErrors).toEqual([]);
      expect(copied).toEqual([expectedCmd, expectedPath]);
    });
  });

  test.describe('Human Review State & Validate Flow', () => {
    let tmpDir: string;
    let catalogUrl: string;

    test.beforeAll(() => {
      tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'avicull-review-ui-'));
      const dbDir = path.join(tmpDir, 'avicull_catalog_files');
      fs.mkdirSync(dbDir, { recursive: true });
      const dbPath = path.join(dbDir, 'manifest.sqlite');

      const pyScript = `
import sqlite3, json
conn = sqlite3.connect(${JSON.stringify(dbPath)})
conn.executescript("""
CREATE TABLE IF NOT EXISTS runs (
    run_id TEXT PRIMARY KEY, started_at INTEGER NOT NULL, completed_at INTEGER,
    mode TEXT NOT NULL, input_root TEXT NOT NULL, output_root TEXT, status TEXT NOT NULL,
    config_json TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS bundles (
    bundle_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    source_inode INTEGER NOT NULL,
    trip_folder TEXT NOT NULL,
    original_stem TEXT NOT NULL,
    capture_timestamp_ms INTEGER,
    lat REAL,
    lon REAL,
    location_source TEXT,
    burst_id TEXT,
    detection_conf REAL,
    bbox_json TEXT,
    assigned_species_slug TEXT NOT NULL,
    frame_conf REAL NOT NULL,
    final_conf REAL NOT NULL,
    routing_tier TEXT NOT NULL,
    top5_predictions_json TEXT NOT NULL,
    bundle_json TEXT NOT NULL,
    is_user_override INTEGER NOT NULL DEFAULT 0,
    review_state TEXT NOT NULL DEFAULT 'none',
    relative_path TEXT,
    was_dataless INTEGER DEFAULT 0,
    category TEXT NOT NULL DEFAULT 'No_Subject_Detected',
    visual_embedding BLOB
);
CREATE TABLE IF NOT EXISTS bundle_thumbnails (
    bundle_id TEXT PRIMARY KEY,
    embedded_thumb_data_uri TEXT,
    updated_at INTEGER NOT NULL DEFAULT 0
);
""")
conn.execute("INSERT INTO runs (run_id, started_at, completed_at, mode, input_root, status) VALUES ('r1', 1000, 1001, 'in-place', ?, 'completed')", (${JSON.stringify(tmpDir)},))
rows = [
    ('b_review', 101, 'IMG_0001', 'himalayan_monal', 'NeedsReview', 'Himalayan Monal', 'Lophophorus impejanus', 0.62, 'none', 'IMG_0001.JPG'),
    ('b_corrected', 102, 'IMG_0002', 'kalij_pheasant', 'ConfirmedSpecies', 'Kalij Pheasant', 'Lophura leucomelanos', 1.0, 'human_corrected', 'IMG_0002.JPG'),
    ('b_unreviewed', 103, 'IMG_0003', 'rose_ringed_parakeet', 'ConfirmedSpecies', 'Rose-ringed Parakeet', 'Psittacula krameri', 0.95, 'none', 'IMG_0003.JPG'),
    ('b_nobird', 104, 'IMG_0004', '_No_Bird_Detected', 'NoBirdDetected', 'No Subject Detected', None, 0.0, 'none', 'IMG_0004.JPG'),
]
for bid, inode, stem, slug, tier, common, sci, conf, rev, rel in rows:
    bundle_obj = {
        "bundle_id": bid,
        "source_inode": inode,
        "trip_folder": "",
        "trip_folder_name": "",
        "original_stem": stem,
        "primary_image": rel,
        "companion_images": [],
        "sidecar_files": [],
        "capture_timestamp_ms": 1700000000000,
        "gps": None,
        "location_name": None,
        "location_source": None,
        "burst_id": None,
        "detection_conf": conf,
        "bbox": None,
        "assigned_species_slug": slug,
        "assigned_species": common,
        "scientific_name": sci,
        "frame_conf": conf,
        "final_conf": conf,
        "routing_tier": tier,
        "top5_predictions": [],
        "is_user_override": False,
        "review_state": rev,
        "relative_path": rel,
        "was_dataless": False,
        "category": "Bird"
    }
    conn.execute("""
        INSERT INTO bundles (
            bundle_id, run_id, source_inode, trip_folder, original_stem,
            detection_conf, bbox_json, assigned_species_slug, frame_conf, final_conf, routing_tier,
            top5_predictions_json, bundle_json, is_user_override, review_state,
            relative_path, was_dataless, category
        ) VALUES (?, 'r1', ?, '', ?, ?, 'null', ?, ?, ?, ?, '[]', ?, 0, ?, ?, 0, 'Bird')
    """, (bid, inode, stem, conf, slug, conf, conf, tier, json.dumps(bundle_obj), rev, rel))
conn.commit()
conn.close()
`;
      execFileSync('python3', ['-c', pyScript], { stdio: 'inherit' });

      const repoRoot = path.resolve(__dirname, '../..');
      const binPath = path.join(repoRoot, 'target/debug/avicull');
      if (fs.existsSync(binPath)) {
        execFileSync(binPath, ['render-catalog', '--input', tmpDir], { stdio: 'inherit' });
      } else {
        execFileSync('cargo', ['run', '--quiet', '--', 'render-catalog', '--input', tmpDir], {
          cwd: repoRoot,
          stdio: 'inherit',
        });
      }
      catalogUrl = `file://${path.join(tmpDir, 'catalog.html')}`;
    });

    test.afterAll(() => {
      if (tmpDir && fs.existsSync(tmpDir)) {
        fs.rmSync(tmpDir, { recursive: true, force: true });
      }
    });

    test('validating a NeedsReview card updates badges, pill counts, command box, and filters', async ({ page }) => {
      await page.goto(catalogUrl);
      await page.waitForLoadState('domcontentloaded');

      const needsReviewPill = page.locator('.filter-pills button[data-filter="NeedsReview"]');
      const validatedPill = page.locator('.filter-pills button[data-filter="HumanValidated"]');
      const correctedPill = page.locator('.filter-pills button[data-filter="HumanCorrected"]');

      await expect(page.locator('#pillNeedsReviewCount')).toHaveText('1');
      await expect(page.locator('#pillValidatedCount')).toHaveText('0');
      await expect(page.locator('#pillCorrectedCount')).toHaveText('1');

      // Click ✓ Validate on the NeedsReview card
      const reviewCard = page.locator('#galleryGrid .card', { hasText: /himalayan monal/i });
      await expect(reviewCard.locator('.btn-validate')).toBeVisible();
      await reviewCard.locator('.btn-validate').click();

      // Card badge immediately updates to Human-Validated and Validate button disappears
      await expect(reviewCard.locator('.badge-review-state.badge-validated')).toContainText('Human-Validated');
      await expect(reviewCard.locator('.btn-validate')).toHaveCount(0);

      // Pill counts update immediately
      await expect(page.locator('#pillValidatedCount')).toHaveText('1');
      await expect(page.locator('#pillNeedsReviewCount')).toHaveText('0');

      // Command box / batch script outputs avicull correct --validate --file "..."
      const batchScript = await page.evaluate(() => batchCommands.flatMap((b: any) => b.commands).join('\n'));
      expect(batchScript).toContain('avicull correct --validate --file "IMG_0001"');

      // Filtering by Human-Validated shows only the validated card
      await validatedPill.click();
      await expect(validatedPill).toHaveClass(/active/);
      await expect(page.locator('#galleryGrid .card')).toHaveCount(1);
      await expect(page.locator('#galleryGrid .card', { hasText: /himalayan monal/i })).toBeVisible();

      // Filtering by Human-Corrected shows only the human-corrected card
      await correctedPill.click();
      await expect(correctedPill).toHaveClass(/active/);
      await expect(page.locator('#galleryGrid .card')).toHaveCount(1);
      await expect(page.locator('#galleryGrid .card', { hasText: /kalij pheasant/i })).toBeVisible();
    });

    test('modal validate button and review badges behave correctly across tiers', async ({ page }) => {
      await page.goto(catalogUrl);
      await page.waitForLoadState('domcontentloaded');

      // ConfirmedSpecies card: #btnValidateModal is hidden, Human-Corrected badge is shown on Kalij Pheasant
      const confirmedCard = page.locator('#galleryGrid .card', { hasText: /kalij pheasant/i });
      await confirmedCard.locator('button', { hasText: 'Correct Species' }).click();
      await expect(page.locator('#correctionModal')).toHaveClass(/open/);
      await expect(page.locator('#modalCurrentSpecies')).toContainText('Human-Corrected');
      await expect(page.locator('#btnValidateModal')).toBeHidden();
      await page.locator('#correctionModal .modal-close').click();

      // NoBirdDetected card: #btnValidateModal is hidden
      const noBirdCard = page.locator('#galleryGrid .card', { hasText: /IMG_0004/ });
      await noBirdCard.locator('button', { hasText: 'Correct Species' }).click();
      await expect(page.locator('#correctionModal')).toHaveClass(/open/);
      await expect(page.locator('#btnValidateModal')).toBeHidden();
      await page.locator('#correctionModal .modal-close').click();

      // NeedsReview card: #btnValidateModal is visible and validates the item
      const reviewCard = page.locator('#galleryGrid .card', { hasText: /himalayan monal/i });
      await reviewCard.locator('button', { hasText: 'Correct Species' }).click();
      await expect(page.locator('#correctionModal')).toHaveClass(/open/);
      await expect(page.locator('#btnValidateModal')).toBeVisible();
      await page.locator('#btnValidateModal').click();

      await expect(page.locator('#correctionModal')).not.toHaveClass(/open/);
      await expect(page.locator('#pillValidatedCount')).toHaveText('1');
      await expect(reviewCard.locator('.badge-review-state.badge-validated')).toContainText('Human-Validated');
    });

    test('bulk Mark Validated in floating selection bar validates selected cards', async ({ page }) => {
      await page.goto(catalogUrl);
      await page.waitForLoadState('domcontentloaded');

      const reviewCard = page.locator('#galleryGrid .card', { hasText: /himalayan monal/i });
      await reviewCard.click();

      const selectionBar = page.locator('#selectionBar');
      await expect(selectionBar).toHaveClass(/visible/);
      await expect(page.locator('#btnValidateSelected')).toBeVisible();
      await page.locator('#btnValidateSelected').click();

      await expect(page.locator('#pillValidatedCount')).toHaveText('1');
      await expect(page.locator('#pillNeedsReviewCount')).toHaveText('0');
      await expect(reviewCard.locator('.badge-review-state.badge-validated')).toContainText('Human-Validated');
    });

    test('in-browser species override updates card to Human-Corrected and increments pillCorrectedCount', async ({ page }) => {
      await page.goto(catalogUrl);
      await page.waitForLoadState('domcontentloaded');

      await expect(page.locator('#pillCorrectedCount')).toHaveText('1');

      const reviewCard = page.locator('#galleryGrid .card', { hasText: /himalayan monal/i });
      await reviewCard.locator('button', { hasText: 'Correct Species' }).click();
      await expect(page.locator('#correctionModal')).toHaveClass(/open/);

      await page.locator('#speciesSearchInput').fill('Scarlet Minivet');
      await page.locator('#btnAddToBatch').click();

      await expect(page.locator('#correctionModal')).not.toHaveClass(/open/);
      await expect(page.locator('#pillCorrectedCount')).toHaveText('2');
      const updatedCard = page.locator('#galleryGrid .card', { hasText: /scarlet minivet/i });
      await expect(updatedCard.locator('.badge-review-state.badge-corrected')).toContainText('Human-Corrected');
    });
  });
});

