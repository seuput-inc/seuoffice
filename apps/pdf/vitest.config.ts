import { ENGINE_NODE_SETUP } from '../../packages/engine-wasm/src/vitest'
import { defaultClientConditions, defaultServerConditions } from 'vite'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  resolve: { conditions: ['seuoffice-source', ...defaultClientConditions] },
  ssr: { resolve: { conditions: ['seuoffice-source', ...defaultServerConditions] } },
  test: {
    include: ['tests/**/*.test.ts'],
    setupFiles: [ENGINE_NODE_SETUP],
    environment: 'jsdom',
    testTimeout: 20000,
  },
})
