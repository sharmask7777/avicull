import { test, expect } from '@playwright/test';
import path from 'path';

const FIXTURE_PATH = `file://${path.resolve(__dirname, '../../fixtures/test_bird_catalog.html')}`;

test.describe('Species Deep Dive Modal', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(FIXTURE_PATH);
    await page.waitForLoadState('domcontentloaded');
  });

  test('opens from Species Tally card, displays stats/locations/paths, and searches gallery', async ({ page }) => {
    // 1. Click Species Tally card to open modal
    const statCard = page.locator('#statSpeciesCard');
    await expect(statCard).toBeVisible();
    await statCard.click();

    const modal = page.locator('#speciesDeepDiveModal');
    await expect(modal).toHaveClass(/open/);

    // 2. Species list is populated
    const listItems = page.locator('#speciesDdList .species-dd-item');
    const count = await listItems.count();
    expect(count).toBeGreaterThan(0);

    // 3. Detail pane shows stats, locations, and folder + file paths
    const detail = page.locator('#speciesDdDetail');
    await expect(detail).toContainText('Total Photos');
    await expect(detail).toContainText('Confirmed');
    await expect(detail).toContainText('Needs Review');
    await expect(detail).toContainText('Locations Seen');
    await expect(detail).toContainText('Folders & File Paths');
    await detail.locator('.species-dd-folder').first().scrollIntoViewIfNeeded();
    await expect(detail.locator('.species-dd-folder').first()).toBeVisible();
    await expect(detail.locator('.species-dd-file-item').first()).toBeVisible();

    // 4. Filter species list and toggle sort
    const firstSpeciesName = (await detail.locator('h3').textContent())?.trim() || '';
    expect(firstSpeciesName.length).toBeGreaterThan(0);

    await page.locator('#speciesDdSortBtn').click();
    await expect(page.locator('#speciesDdSortBtn')).toHaveText('Name A–Z');

    await page.locator('#speciesDdSearchInput').fill(firstSpeciesName);
    await expect(page.locator('#speciesDdList .species-dd-item')).toHaveCount(1);

    // 5. Click "Search in Gallery" ingress
    await page.locator('#btnSpeciesDdSearchGallery').click();
    await expect(modal).not.toHaveClass(/open/);
    await expect(page.locator('#searchInput')).toHaveValue(firstSpeciesName);

    const visibleCards = page.locator('#galleryGrid .card');
    expect(await visibleCards.count()).toBeGreaterThan(0);
  });

  test('filters species list by category pills', async ({ page }) => {
    await page.locator('#statSpeciesCard').click();
    const modal = page.locator('#speciesDeepDiveModal');
    await expect(modal).toHaveClass(/open/);

    const pills = page.locator('#speciesDdCategoryPills .pill');
    const pillCount = await pills.count();
    expect(pillCount).toBeGreaterThanOrEqual(2);

    const allPill = pills.first();
    await expect(allPill).toHaveClass(/active/);
    await expect(allPill).toContainText('All (');

    const totalItems = await page.locator('#speciesDdList .species-dd-item').count();
    expect(totalItems).toBeGreaterThan(0);

    // Click the second pill (first specific category, e.g., Bird)
    const categoryPill = pills.nth(1);
    const pillText = (await categoryPill.textContent()) || '';
    const match = pillText.match(/\((\d+)\)/);
    const expectedCategoryCount = match ? Number(match[1]) : 0;
    expect(expectedCategoryCount).toBeGreaterThan(0);

    await categoryPill.click();
    await expect(categoryPill).toHaveClass(/active/);
    await expect(allPill).not.toHaveClass(/active/);
    await expect(page.locator('#speciesDdList .species-dd-item')).toHaveCount(expectedCategoryCount);

    // Click All pill to restore full list
    await allPill.click();
    await expect(allPill).toHaveClass(/active/);
    await expect(page.locator('#speciesDdList .species-dd-item')).toHaveCount(totalItems);
  });
});
