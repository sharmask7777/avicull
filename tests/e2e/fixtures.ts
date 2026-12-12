import fs from 'fs';
import path from 'path';

// Stable fixture locations produced deterministically by:
//   cargo run --example generate_fixture_catalog
//   cargo test --test test_suite -- test_e2e_fixture_generation --include-ignored
// (seeds a real SQLite manifest via ManifestDb and renders through the
// production `render_catalog_standalone` path — no inline SQL DDL, no
// `cargo run` fallback inside specs).
const ROOT = path.resolve(__dirname, '../..');

export const FIXTURES_DIR = path.join(ROOT, 'target/e2e-fixtures');

export function fixtureUrl(rel: string): string {
  const abs = path.join(FIXTURES_DIR, rel);
  if (!fs.existsSync(abs)) {
    throw new Error(
      `E2E fixture missing: ${abs}\n` +
        'Regenerate with:\n' +
        '  cargo run --example generate_fixture_catalog\n' +
        '  cargo test --test test_suite -- test_e2e_fixture_generation --include-ignored',
    );
  }
  return `file://${abs}`;
}

export const BIRD_CATALOG_URL = fixtureUrl('test_bird_catalog.html');
export const TAXA_CATALOG_URL = fixtureUrl('test_taxa_catalog.html');
export const MOCK_CATALOG_URL = fixtureUrl('mock_directory/bird_catalog.html');
