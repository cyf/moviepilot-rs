import { defineConfig } from '@playwright/test'

export default defineConfig({
  tsconfig: './tsconfig.json',
  testDir: './tests/ui',
  outputDir: './test-results/ui',
  fullyParallel: true,
  use: {
    baseURL: 'http://127.0.0.1:1420',
    viewport: { width: 1440, height: 1000 },
  },
  webServer: {
    command: 'pnpm dev',
    url: 'http://127.0.0.1:1420',
    reuseExistingServer: !process.env.CI,
  },
  reporter: 'list',
})
