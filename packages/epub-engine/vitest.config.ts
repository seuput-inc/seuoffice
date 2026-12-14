import { defineConfig } from 'vitest/config'
import { ENGINE_NODE_SETUP, engineWasmEnv } from '../engine-wasm/src/vitest'

export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts'],
    environment: 'node',
    // the tests import src/ directly, past the package's `node` entry that starts the engine
    env: engineWasmEnv(),
    setupFiles: [ENGINE_NODE_SETUP],
    testTimeout: 20000,
  },
})
