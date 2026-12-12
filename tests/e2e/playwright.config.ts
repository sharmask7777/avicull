import { defineConfig, devices } from '@playwright/test';
import path from 'path';

export default defineConfig({
  testDir: '.',
  testMatch: /.*\.spec\.ts/,
  timeout: 30000,
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  workers: 1,
  reporter: [['list']],
  use: {
    headless: true,
    trace: 'on-first-retry',
    viewport: { width: 1280, height: 800 },
  },
  expect: {
    toHaveScreenshot: {
      // Glyph rasterization differs by a handful of anti-aliased pixels
      // between the macOS CI runner and local machines (observed: 18 px on
      // the location modal only). Keep the window tight enough that any real
      // layout, text, or spacing change still fails.
      maxDiffPixels: 60,
    },
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
});
