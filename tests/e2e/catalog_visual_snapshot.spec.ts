import { test, expect } from '@playwright/test';
import fs from 'fs';
import path from 'path';

// Load the committed reference snapshot (.snap format to prevent CodeQL false positives)
const SNAPSHOT_CATALOG_FILE = path.resolve(__dirname, '../fixtures/snapshots/bird_catalog_reference.snap');

test.describe('Avicull Catalog Visual & Layout Regression Tests', () => {
  test.beforeEach(async ({ page }) => {
    // Read html content from snapshot file and set content directly
    const htmlContent = fs.readFileSync(SNAPSHOT_CATALOG_FILE, 'utf-8');
    await page.setContent(htmlContent, { waitUntil: 'domcontentloaded' });
    await page.waitForLoadState('domcontentloaded');

    // Deterministic rasterization before capture. Modals animate open via
    // CSS transitions (which Playwright's screenshot stabilizer does not
    // disable), and a focused input's caret can be captured mid-blink.
    await page.addStyleTag({
      content: `*, *::before, *::after {
        transition: none !important;
        animation: none !important;
        caret-color: transparent !important;
      }`,
    });
    await page.evaluate(() => document.fonts?.ready);
  });

  test('matches visual snapshot for main catalog header and controls', async ({ page }) => {
    // Assert visual snapshot of the header region (title, stats, location, buttons)
    const header = page.locator('header');
    await expect(header).toBeVisible();
    await expect(header).toHaveScreenshot('catalog-header-layout.png');
  });

  test('matches visual snapshot for bird cards grid', async ({ page }) => {
    // Assert visual snapshot of gallery grid
    const grid = page.locator('#galleryGrid');
    await expect(grid).toBeVisible();
    await expect(grid).toHaveScreenshot('catalog-gallery-grid-layout.png');
  });

  test('matches visual snapshot for review classifications modal', async ({ page }) => {
    // Open classification review modal
    const reviewBtn = page.locator('#btnMainReviewClassifications');
    await reviewBtn.click();

    const modalBox = page.locator('#reclassifyModal .modal-box');
    await expect(modalBox).toBeVisible();
    await expect(modalBox).toHaveScreenshot('catalog-review-modal-layout.png');
  });

  test('matches visual snapshot for location modal', async ({ page }) => {
    // Open location modal
    const modifyBtn = page.locator('#btnModifyLocations');
    await modifyBtn.click();

    const modalBox = page.locator('#locationModal .modal-box');
    await expect(modalBox).toBeVisible();
    await expect(modalBox).toHaveScreenshot('catalog-location-modal-layout.png');
  });
});
