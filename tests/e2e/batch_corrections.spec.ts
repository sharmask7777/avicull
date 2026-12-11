import { test, expect } from '@playwright/test';
import path from 'path';

const FIXTURE_PATH = `file://${path.resolve(__dirname, '../../fixtures/test_bird_catalog.html')}`;

test.describe('Batch Corrections Queue & Sequential Updates (Issue #20 & #25)', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(FIXTURE_PATH);
    await page.waitForLoadState('domcontentloaded');
  });

  test('consecutive corrections update batchCount, copy button, and batch script correctly', async ({ page }) => {
    // 1. Initially batch count is 0
    await expect(page.locator('#batchCount')).toHaveText('0');
    await expect(page.locator('#batchCountCopy')).toHaveText('0');

    // 2. Open first card (bundle-1)
    await page.locator('#card-bundle-1 .btn-correct').click();
    await expect(page.locator('#correctionModal')).toHaveClass(/open/);

    // Select "Painted Stork"
    await page.locator('#speciesSearchInput').fill('Painted Stork');
    await page.locator('#speciesSuggestions .suggestion-item:has-text("Painted Stork")').click();
    await page.locator('#btnAddToBatch').click();
    await expect(page.locator('#correctionModal')).not.toHaveClass(/open/);

    // Batch count should now be 1
    await expect(page.locator('#batchCount')).toHaveText('1');
    await expect(page.locator('#batchCountCopy')).toHaveText('1');

    // Click Copy Batch Script and wait for it to restore, then add another correction
    await page.evaluate(() => {
      navigator.clipboard.writeText = async () => {};
    });
    await page.locator('#btnCopyBatchScript').click();
    await expect(page.locator('#btnCopyBatchScript')).toContainText('Copied!');
    await expect(page.locator('#batchCountCopy')).toHaveText('1', { timeout: 3000 });

    // 3. Open second card (bundle-2)
    await page.locator('#card-bundle-2 .btn-correct').click();
    await expect(page.locator('#correctionModal')).toHaveClass(/open/);

    // Select "House Sparrow"
    await page.locator('#speciesSearchInput').fill('Sparrow');
    await page.locator('#speciesSuggestions .suggestion-item:has-text("House Sparrow")').click();
    await page.locator('#btnAddToBatch').click();
    await expect(page.locator('#correctionModal')).not.toHaveClass(/open/);

    // Batch count should now be 2
    await expect(page.locator('#batchCount')).toHaveText('2');
    await expect(page.locator('#batchCountCopy')).toHaveText('2');
    await expect(page.locator('#btnDownloadBatch')).toContainText('Download apply_corrections.sh (2)');
    await expect(page.locator('#btnCopyBatchScript')).toContainText('Copy Batch Script (2)');
  });

  test('single photo command copy does not contain raw comment lines starting with #', async ({ page }) => {
    await page.locator('#card-bundle-1 .btn-correct').click();
    await expect(page.locator('#correctionModal')).toHaveClass(/open/);

    await page.locator('#speciesSearchInput').fill('Painted Stork');
    await page.locator('#speciesSuggestions .suggestion-item:has-text("Painted Stork")').click();

    // Verify commandOutput has comments
    const cmdText = await page.locator('#commandOutput').textContent();
    expect(cmdText).toContain('# Locate avicull binary');

    // Call copyCurrentCommand and intercept clipboard
    const copiedText = await page.evaluate(async () => {
      let clipboard = '';
      const origWrite = navigator.clipboard.writeText;
      navigator.clipboard.writeText = async (text) => {
        clipboard = text;
        return Promise.resolve();
      };
      // @ts-ignore
      copyCurrentCommand();
      navigator.clipboard.writeText = origWrite;
      return clipboard;
    });

    // The copied command MUST NOT have lines starting with '#'
    const lines = copiedText.split('\n').map(l => l.trim());
    const commentLines = lines.filter(l => l.startsWith('#'));
    expect(commentLines.length).toBe(0);
    expect(copiedText).toContain('avicull correct');
    expect(copiedText).toContain('--file');
    expect(copiedText).toContain('render-catalog --input "."');
    expect(copiedText).toContain('[WARN] Failed to refresh catalog.html');
  });

  test('multi-select correct species command deduplicates preamble and refreshes catalog.html once', async ({ page }) => {
    const cmdModifier = process.platform === 'darwin' ? 'Meta' : 'Control';
    await page.locator('#card-bundle-1').click();
    await page.locator('#card-bundle-2').click({ modifiers: [cmdModifier] });
    await page.locator('#btnCorrectSelected').click();
    await expect(page.locator('#correctionModal')).toHaveClass(/open/);

    await page.locator('#speciesSearchInput').fill('Painted Stork');
    await page.locator('#speciesSuggestions .suggestion-item:has-text("Painted Stork")').click();

    const cmdText = await page.locator('#commandOutput').textContent();
    expect(cmdText).not.toBeNull();
    expect((cmdText!.match(/AVICULL_CMD=""/g) || []).length).toBe(1);
    expect((cmdText!.match(/avicull correct /g) || []).length).toBe(2);
    expect((cmdText!.match(/render-catalog --input "\."/g) || []).length).toBe(1);
  });

  test('batch scripts implicitly refresh catalog.html when AVICULL_CMD is non-empty and SUCCESS_COUNT -gt 0', async ({ page }) => {
    await page.locator('#card-bundle-1 .btn-correct').click();
    await expect(page.locator('#correctionModal')).toHaveClass(/open/);

    await page.locator('#speciesSearchInput').fill('Painted Stork');
    await page.locator('#speciesSuggestions .suggestion-item:has-text("Painted Stork")').click();
    await page.locator('#btnAddToBatch').click();
    await expect(page.locator('#correctionModal')).not.toHaveClass(/open/);

    const scripts = await page.evaluate(() => {
      return {
        // @ts-ignore
        copied: generateBatchScriptContent(false),
        // @ts-ignore
        downloaded: generateBatchScriptContent(true),
      };
    });

    for (const [label, script] of Object.entries(scripts)) {
      expect(script, `${label} script should guard on AVICULL_CMD and SUCCESS_COUNT`).toContain('if [ -n "$AVICULL_CMD" ] && [ "$SUCCESS_COUNT" -gt 0 ]; then');
      expect(script, `${label} script should invoke render-catalog --input`).toContain('render-catalog --input "."');
      expect(script, `${label} script should fall back to $AVICULL_CMD`).toContain('$AVICULL_CMD render-catalog --input "."');
      expect(script, `${label} script should warn on render-catalog failure`).toContain('[WARN] Failed to refresh catalog.html');
    }
  });
});
