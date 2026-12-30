import { test, expect } from '@playwright/test';
import { MOCK_CATALOG_URL } from './fixtures';

// Validates the deterministic mock-dataset catalog rendered from a real
// SQLite manifest (see tests/test_suite/test_e2e_fixture_generation.rs).
// The Kelp Gull card is NeedsReview (6 confirmed / 1 review of 7 total),
// matching the production `create-mini-dataset` + organize pipeline output.
const DEMO_CATALOG_PATH = MOCK_CATALOG_URL;

test.describe('Mock Directory Structure Catalog Visual & Interaction Tests', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(DEMO_CATALOG_PATH);
    await page.waitForLoadState('domcontentloaded');
  });

  test('renders all 7 mock dataset photo cards across all trips and categories', async ({ page }) => {
    const cards = page.locator('#galleryGrid .card');
    await expect(cards).toHaveCount(7);

    // Verify stats header
    await expect(page.locator('#statTotal')).toHaveText('7');
    await expect(page.locator('#statConfirmed')).toHaveText('6');
    await expect(page.locator('#statReview')).toHaveText('1');
  });

  test('displays species name, date, and location on distinct lines', async ({ page }) => {
    const cards = page.locator('#galleryGrid .card');

    // Card 1: Rose-ringed Parakeet (K Gudi)
    const card1 = cards.nth(0);
    await expect(card1.locator('.card-species-title')).toContainText('Rose-ringed Parakeet');
    await expect(card1.locator('.card-date')).not.toBeEmpty();
    await expect(card1.locator('.card-location')).toContainText('K Gudi');

    // Card 2: Kelp Gull (New Zealand regional taxon)
    const card2 = cards.nth(1);
    await expect(card2.locator('.card-species-title')).toContainText('Kelp Gull');
    await expect(card2.locator('.card-date')).not.toBeEmpty();
    await expect(card2.locator('.card-location')).toContainText('New Zealand');

    // Mammalia card: Malabar Giant Squirrel
    const squirrelCard = page.locator('#galleryGrid .card').filter({ hasText: 'Malabar Giant Squirrel' });
    await expect(squirrelCard).toHaveCount(1);
    await expect(squirrelCard.locator('.badge-category')).toHaveText('Mammalia');

    // Insecta card: Peacock Butterfly
    const insectCard = page.locator('#galleryGrid .card').filter({ hasText: 'Peacock Butterfly' });
    await expect(insectCard).toHaveCount(1);
    await expect(insectCard.locator('.badge-category')).toHaveText('Insecta');

    // Scenery card: Mountain Landscape
    const sceneryCard = page.locator('#galleryGrid .card').filter({ hasText: 'Mountain Landscape' });
    await expect(sceneryCard).toHaveCount(1);
    await expect(sceneryCard.locator('.badge-category')).toHaveText('Scenery');
  });

  test('filters cards dynamically by location or species search', async ({ page }) => {
    const searchInput = page.locator('#searchInput');

    // Search by location "Ranthambore"
    await searchInput.fill('Ranthambore');
    let visibleCards = page.locator('#galleryGrid .card');
    await expect(visibleCards).toHaveCount(1);
    await expect(visibleCards.nth(0).locator('.card-species-title')).toContainText('Red-vented Bulbul');

    // Clear and search by "Parakeet"
    await searchInput.fill('Parakeet');
    visibleCards = page.locator('#galleryGrid .card');
    await expect(visibleCards).toHaveCount(1);
    await expect(visibleCards.nth(0).locator('.card-species-title')).toContainText('Rose-ringed Parakeet');
  });

  test('opens bulk location modal with hierarchical subdirectories and generates commands', async ({ page }) => {
    const locationBtn = page.locator('#headerLocationBadge');
    await locationBtn.click();

    const locModal = page.locator('#locationModal');
    await expect(locModal).toHaveClass(/open/);

    // Switch to Directory Overrides tab
    const bulkTab = page.locator('#tabBulk');
    await bulkTab.click();

    // Verify initial bulk row is created
    const rows = page.locator('#bulkLocationRows .bulk-loc-row');
    await expect(rows).toHaveCount(1);

    // Select subdirectory from options (first non-empty option)
    const select0 = rows.nth(0).locator('select');
    await select0.selectOption({ index: 1 });

    // Fill in location override for first row
    const input0 = rows.nth(0).locator('input[type="text"]');
    await input0.fill('11.9960, 77.1350');

    // Verify generated command block updates with avicull location command
    const commandText = page.locator('#bulkLocationCommandOutput');
    await expect(commandText).toContainText('$AVICULL_CMD location');
    await expect(commandText).toContainText('11.9960, 77.1350');
  });

  test('verifies all card images have lazy loading and async decoding attributes', async ({ page }) => {
    const images = page.locator('#galleryGrid .card img');
    const count = await images.count();
    expect(count).toBeGreaterThan(0);
    for (let i = 0; i < count; i++) {
      await expect(images.nth(i)).toHaveAttribute('loading', 'lazy');
      await expect(images.nth(i)).toHaveAttribute('decoding', 'async');
    }
  });
});
