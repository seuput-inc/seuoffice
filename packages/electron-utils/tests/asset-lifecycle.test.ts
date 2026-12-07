import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import {
  createAssetLifecycle,
  extractDocumentImageSources,
  extractHtmlAssetReferences,
  extractImageSources,
  isInDocDir,
  rewriteDocumentImageSources,
  rewriteImageSources,
  scanCssUrls,
  sweepExpiredTempFiles,
} from '../src/asset-lifecycle'

const tempDirs: string[] = []

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'seuoffice-asset-lc-'))
  tempDirs.push(dir)
  return dir
}

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true })
  }
})

describe('asset-lifecycle pure helpers', () => {
  it('checks document directory containment including filesystem roots', () => {
    expect(isInDocDir('/docs/assets/a.png', '/docs', '/')).toBe(true)
    expect(isInDocDir('/docs', '/docs', '/')).toBe(false)
    expect(isInDocDir('/docs-other/a.png', '/docs', '/')).toBe(false)
    expect(isInDocDir('/a.png', '/', '/')).toBe(true)
    expect(isInDocDir('C:\\a.png', 'C:\\', '\\')).toBe(true)
  })

  it('extracts and rewrites markdown + html image sources while ignoring code blocks', () => {
    const md = [
      '![hero](assets/hero.png "title")',
      '```md',
      '![ignored](assets/code.png)',
      '```',
      '`<img src="assets/inline.png">`',
      '<img src="assets/pic.png" alt="x">',
    ].join('\n')

    expect(extractImageSources(md)).toEqual(['assets/hero.png', 'assets/pic.png'])

    const rewritten = rewriteImageSources(
      md,
      new Map([
        ['assets/hero.png', 'assets/hero-1.png'],
        ['assets/pic.png', 'assets/pic-1.png'],
      ]),
    )
    expect(rewritten).toContain('![hero](assets/hero-1.png "title")')
    expect(rewritten).toContain('![ignored](assets/code.png)')
    expect(rewritten).toContain('<img src="assets/pic-1.png" alt="x">')
  })

  it('extracts indented HTML <img> and CSS url(...) references', () => {
    const html = `
      <style>.bg { background: url("assets/bg.png"); }</style>
      <div style="background: url(&quot;assets/inline-bg.png&quot;)">
        <img src="assets/indented.png" />
      </div>
    `
    expect(extractDocumentImageSources(html)).toEqual(['assets/indented.png'])
    expect(scanCssUrls(html).map((m) => m.source)).toEqual([
      'assets/bg.png',
      'assets/inline-bg.png',
    ])
    expect(extractHtmlAssetReferences(html)).toContain('assets/bg.png')
    expect(extractHtmlAssetReferences(html)).toContain('assets/inline-bg.png')

    const rewritten = rewriteDocumentImageSources(
      html,
      new Map([['assets/indented.png', 'assets/new.png']]),
    )
    expect(rewritten).toContain('src="assets/new.png"')
  })
})

describe('createAssetLifecycle', () => {
  it('writes owned assets, preserves user-modified files, and GCs unreferenced ones', async () => {
    const dir = makeTempDir()
    const doc = join(dir, 'note.md')
    writeFileSync(doc, '# Note\n')

    const lc = createAssetLifecycle({
      label: 'markdown',
      siblingFilePattern: /\.(?:md|markdown)$/i,
    })

    const refA = await lc.writeImageIntoOwnedAssets(doc, 'pic.png', Buffer.from('bytes-a'))
    const refB = await lc.writeImageIntoOwnedAssets(doc, 'pic.png', Buffer.from('bytes-b'))
    expect(refA).toBe('assets/pic.png')
    expect(refB).toBe('assets/pic-1.png')
    expect(await lc.pendingOwnedAssetsForDocument(doc)).toEqual(['pic-1.png', 'pic.png'])

    // User externally modifies pic-1.png: GC must preserve and relinquish it
    writeFileSync(join(dir, 'assets', 'pic-1.png'), Buffer.from('user-edited'))

    // Reconcile keeping neither reference -> pic.png deleted, pic-1.png preserved
    const res = await lc.reconcileOwnedAssets(doc, [])
    expect(res.deleted).toEqual(['pic.png'])
    expect(res.preserved).toEqual(['pic-1.png'])
    expect(existsSync(join(dir, 'assets', 'pic.png'))).toBe(false)
    expect(existsSync(join(dir, 'assets', 'pic-1.png'))).toBe(true)
  })

  it('preserves assets referenced by sibling HTML CSS url() when scanCssUrlReferences is enabled', async () => {
    const dir = makeTempDir()
    const docA = join(dir, 'a.html')
    const docB = join(dir, 'b.html')
    writeFileSync(docA, '<p>a</p>')

    const lc = createAssetLifecycle({
      label: 'html',
      siblingFilePattern: /\.html?$/i,
      scanCssUrlReferences: true,
    })

    const ref = await lc.writeImageIntoOwnedAssets(docA, 'bg.png', Buffer.from('bg-bytes'))
    writeFileSync(docB, `<style>body { background: url("${ref}"); }</style>`)

    const res = await lc.reconcileOwnedAssets(docA, [])
    expect(res.deleted).toEqual([])
    expect(existsSync(join(dir, 'assets', 'bg.png'))).toBe(true)
  })

  it('prepares Save As assets across folders and rolls back cleanly on cancel', async () => {
    const srcDir = makeTempDir()
    const dstDir = makeTempDir()
    const srcDoc = join(srcDir, 'src.md')
    const dstDoc = join(dstDir, 'dst.md')
    writeFileSync(srcDoc, '')

    const lc = createAssetLifecycle({
      label: 'markdown',
      siblingFilePattern: /\.(?:md|markdown)$/i,
    })

    const ref = await lc.writeImageIntoOwnedAssets(srcDoc, 'chart.png', Buffer.from('chart-data'))
    const text = `![chart](${ref})\n`

    const plan = await lc.prepareAssetsForSaveAs(srcDoc, dstDoc, text, [ref])
    expect(plan.created).toHaveLength(1)
    expect(plan.text).toContain('assets/chart.png')
    expect(readFileSync(join(dstDir, 'assets', 'chart.png')).toString()).toBe('chart-data')

    await lc.rollbackPreparedSaveAsAssets(plan)
    expect(existsSync(join(dstDir, 'assets', 'chart.png'))).toBe(false)
  })

  it('sweeps only expired temp files matching the pattern', async () => {
    const dir = makeTempDir()
    const oldFile = join(dir, 'pasted-20200101-000000-1.png')
    const freshFile = join(dir, 'pasted-20261207-000000-2.png')
    const otherFile = join(dir, 'keep.txt')
    writeFileSync(oldFile, 'old')
    writeFileSync(freshFile, 'fresh')
    writeFileSync(otherFile, 'other')

    const now = Date.now()
    const oldTime = new Date(now - 10 * 24 * 60 * 60 * 1000)
    utimesSync(oldFile, oldTime, oldTime)
    utimesSync(otherFile, oldTime, oldTime)

    mkdirSync(join(dir, 'pasted-subdir.png'))

    const removed = await sweepExpiredTempFiles({
      dir,
      namePattern: /^pasted-.*\.png$/,
      maxAgeMs: 7 * 24 * 60 * 60 * 1000,
      now,
    })

    expect(removed).toEqual(['pasted-20200101-000000-1.png'])
    expect(existsSync(oldFile)).toBe(false)
    expect(existsSync(freshFile)).toBe(true)
    expect(existsSync(otherFile)).toBe(true)
  })
})
