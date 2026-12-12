import { defineConfig } from '@playwright/test'

const devServer = !process.env.CI || process.env.MOVIEPILOT_UI_DEV === '1'

export default defineConfig({
  tsconfig: './tsconfig.json',
  testDir: './tests/ui',
  outputDir: './test-results/ui',
  // The dev server optimizes dependencies on the first page load; slower
  // machines can exceed the 5s default before the first screen renders.
  expect: { timeout: 15_000 },
  // Authorization polling can refresh the browser for a frame while a test
  // is acting on it; one retry absorbs that race on slower machines.
  retries: 1,
  fullyParallel: true,
  use: {
    baseURL: 'http://127.0.0.1:1420',
    viewport: { width: 1440, height: 1000 },
  },
  webServer: {
    // CI serves the production bundle: the dev server's on-demand transform of
    // the large UI vendor chunks has crashed V8 under full-suite load. The few
    // tests that inspect dev module URLs run with MOVIEPILOT_UI_DEV=1.
    command: devServer ? 'pnpm dev' : 'pnpm build && pnpm preview',
    url: 'http://127.0.0.1:1420',
    reuseExistingServer: devServer && !process.env.CI,
  },
  reporter: 'list',
})
