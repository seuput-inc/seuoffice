import assert from 'node:assert/strict'
import { test } from 'node:test'

// Importing node-runtime.mjs must not execute CLI download/extraction side effects.
const mod = await import('./node-runtime.mjs')

test('tarCommand selects Windows System32 bsdtar over Git Bash GNU tar', () => {
  assert.equal(typeof mod.tarCommand, 'function')
  assert.equal(
    mod.tarCommand(
      'win32',
      { SystemRoot: 'C:\\Windows' },
      (path) => path === 'C:\\Windows\\System32\\tar.exe',
    ),
    'C:\\Windows\\System32\\tar.exe',
  )
  assert.equal(
    mod.tarCommand(
      'win32',
      { SYSTEMROOT: 'D:\\Win' },
      (path) => path === 'D:\\Win\\System32\\tar.exe',
    ),
    'D:\\Win\\System32\\tar.exe',
  )
  assert.equal(
    mod.tarCommand('win32', {}, (path) => path === 'C:\\Windows\\System32\\tar.exe'),
    'C:\\Windows\\System32\\tar.exe',
  )
})

test('tarCommand falls back to bare tar on non-Windows or when System32 tar.exe is absent', () => {
  assert.equal(typeof mod.tarCommand, 'function')
  assert.equal(
    mod.tarCommand('win32', { SystemRoot: 'C:\\Windows' }, () => false),
    'tar',
  )
  assert.equal(
    mod.tarCommand('darwin', { SystemRoot: 'C:\\Windows' }, () => true),
    'tar',
  )
  assert.equal(
    mod.tarCommand('linux', {}, () => true),
    'tar',
  )
})
