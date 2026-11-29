import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

const workflowPath = join(
  import.meta.dirname,
  '../../../.github/workflows/seuoffice-rust-bundle.yml',
)
const workflow = readFileSync(workflowPath, 'utf8')

function extractProfilePreflight() {
  const start = workflow.indexOf('profile_preflight() {')
  assert.notEqual(start, -1, 'profile_preflight() not found')
  const end = workflow.indexOf('\n          for v in ', start)
  assert.notEqual(end, -1, 'end of profile_preflight() not found')
  return workflow.slice(start, end)
}

test('Windows profile_preflight guards missing HKCU Uninstall key and reads DisplayName safely', () => {
  const fn = extractProfilePreflight()
  assert.match(
    fn,
    /if\s*\(\s*Test-Path\s+-LiteralPath\s+\$root\s*\)/,
    'profile_preflight must check Test-Path -LiteralPath $root before Get-ChildItem on clean Windows runners',
  )
  assert.match(
    fn,
    /\$_\.GetValue\("DisplayName",\s*""\)\s+-like\s+"SeuOffice\*"/,
    'profile_preflight must read DisplayName safely via RegistryKey.GetValue',
  )
  assert.match(
    fn,
    /BLOCKED: existing Electron installation may be taken over/,
    'profile_preflight must still block if an existing Electron Uninstall entry exists',
  )
})

test('Windows Authenticode verification passes canonical Windows paths via cygpath -w', () => {
  assert.match(workflow, /FILE_TO_VERIFY="\$\(cygpath -w "\$file"\)"/)
})
