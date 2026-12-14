import { defineConfig } from 'vitest/config'
import { ENGINE_NODE_SETUP } from '../engine-wasm/src/vitest'

export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts'],
    setupFiles: [ENGINE_NODE_SETUP],
    testTimeout: 20000,
  },
})
