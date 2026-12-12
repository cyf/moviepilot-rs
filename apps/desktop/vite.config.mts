import { fileURLToPath, URL } from 'node:url'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [react()],
  optimizeDeps: {
    include: [
      'react',
      'react-dom/client',
      'react-dom',
      '@fluentui/react-components',
      '@fluentui/react-icons',
      'i18next',
      'react-i18next',
    ],
  },
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/native/**', '**/test-results/**'] },
  },
  envPrefix: ['VITE_'],
  build: {
    target: ['es2022', 'chrome105', 'safari13'],
    rolldownOptions: {
      // fluent.html is dev-only: as a second entry rolldown links all entry CSS
      // into both pages, overriding the app shell with preview styles.
      input: {
        main: fileURLToPath(new URL('./index.html', import.meta.url)),
      },
      output: {
        strictExecutionOrder: true,
        codeSplitting: {
          minSize: 20 * 1024,
          maxSize: 450 * 1024,
          groups: [
            {
              name: 'vendor',
              test: /node_modules[\\/]/,
            },
            {
              name: 'application',
              test: /apps[\\/]desktop[\\/]src[\\/]/,
            },
          ],
        },
      },
    },
  },
})
