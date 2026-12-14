import { defineConfig } from 'vitest/config'
import { ENGINE_NODE_SETUP, engineWasmEnv } from '../engine-wasm/src/vitest'

export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts'],
    environment: 'node',
    testTimeout: 20000,
    // the save planner runs in the wasm engine (crates/office-wasm)
    env: engineWasmEnv(),
    setupFiles: [ENGINE_NODE_SETUP],
  },
})
