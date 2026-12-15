import { applyWebTheme, webTheme } from './theme'

// Run before any imports that wait for the engine or for the embed handshake.
applyWebTheme(webTheme())
