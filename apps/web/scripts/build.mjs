/**
 * `npm run build -w @seuoffice/web`: the static web bundle in apps/web/dist.
 *
 * Each suite app in APPS builds from its own apps/<app>/vite.web.config.ts
 * into dist/<app>/; the launcher page goes to dist/ last. Apps that need a
 * generated input build it first: sheets its xlsx engine for wasm, hwp the
 * rhwp studio (needs network for the first run).
 */
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { build } from 'vite'

const here = dirname(fileURLToPath(import.meta.url))
const web = resolve(here, '..')
const repo = resolve(web, '../..')

/** suite apps in the web bundle, in build order */
const APPS = ['pdf', 'hwp', 'docs', 'slides', 'sheets']

function run(command, args) {
  const result = spawnSync(command, args, {
    cwd: repo,
    stdio: 'inherit',
    shell: process.platform === 'win32',
  })
  if (result.status !== 0) throw new Error(`${command} ${args.join(' ')} failed (${result.status})`)
}

/**
 * Faces the studio loads from studio/fonts/. build-studio.mjs leaves rhwp's font folder out of its
 * checkout (not every font there may be redistributed), so these are read from the studio's own
 * pinned checkout, the files the studio was built against, and the build stops when one's hash
 * differs from the one rhwp records (assets/fonts/licenses/font-notices.json). All are SIL OFL 1.1;
 * each ships beside its license text, and font-notices.json beside them names every file's
 * copyright holder and source.
 *
 * - RHWPOldHangul: the old-Hangul face it loads at start. A subset of Adobe Source Han Serif K,
 *   renamed by rhwp to drop the Reserved Font Name (rhwp
 *   assets/font-rules/changes/issue-4969-oldhangul-license-webfont.json).
 * - The rest: the stand-ins the studio's font rules supply for the system and commercial faces
 *   Korean documents name, which a browser cannot read off the PC: Malgun Gothic (Pretendard),
 *   Batang and HY Shinmyeongjo (Noto Serif KR), HY Gyeonmyeongjo (Noto Serif KR Bold), Dotum and
 *   Gulim (Noto Sans KR ExtraLight), HY Graphic and HY Junggothic (Noto Sans KR), HY Headline and
 *   HY Gyeongothic (Noto Sans KR Bold), GulimChe (D2Coding) and Gungsuh (Gowun Batang). Without the
 *   file the request failed (a 404, or an OTS error when the host answers with its index page) and
 *   the text was drawn in a browser fallback, with other line breaks than on the desktop.
 * - Nanum Gothic, Nanum Myeongjo and Nanum Gothic Coding, regular weight: free faces Korean
 *   documents often name, which the studio fetches wherever the PC does not have them.
 *
 * Other faces a document can name only by their own free name (Spoqa, other weights and the like)
 * stay out: the studio falls back for them as for any face it lacks.
 */
const STUDIO_FONTS = [
  {
    font: 'RHWPOldHangul-Regular.woff2',
    license: 'SourceHanSerifK-OFL.txt',
    sha256: '1a45a61e9a320c1bc62ca1401f7b23ceffffe8133dc2a9650ad4e12524f8dcab',
  },
  {
    font: 'Pretendard-Regular.woff2',
    license: 'licenses/Pretendard-OFL.txt',
    sha256: 'fad853f7f47c6c8b103171e7193fa095708cdcd70850a71d93aa5379e8a61d63',
  },
  {
    font: 'NotoSerifKR-Regular.woff2',
    license: 'licenses/NotoCJKSerif-OFL.txt',
    sha256: 'c9a1e3ac69994d680883b53b1fd83d520733b704792522a932bfaa276117de45',
  },
  {
    font: 'NotoSerifKR-Bold.woff2',
    license: 'licenses/NotoCJKSerif-OFL.txt',
    sha256: '504d6af6abb882acd912d47bafa383c4512a6c8c33635e4e8fb37111d9310941',
  },
  {
    font: 'NotoSansKR-Regular.woff2',
    license: 'licenses/NotoSansKR-OFL.txt',
    sha256: 'd1bf8649914a4fe9477a8735bf056383e44e466141fb3d61897252e06d900c1a',
  },
  {
    font: 'NotoSansKR-Bold.woff2',
    license: 'licenses/NotoSansKR-OFL.txt',
    sha256: 'dab3d492daa687386292cff1499225db580f931f800ee0d124eb0636378c6020',
  },
  {
    font: 'NotoSansKR-ExtraLight.woff2',
    license: 'licenses/NotoSansKR-OFL.txt',
    sha256: '3b5cac6af73fd94fa91ded10f6cfc54c7ce52189986fe7ca6fd457208f1d3673',
  },
  {
    font: 'D2Coding-Regular.woff2',
    license: 'licenses/D2Coding-OFL.txt',
    sha256: '4d3fa8ed66fedcb1787f200bd75637b816b09057fc06da0aa783e3b305a726d8',
  },
  {
    font: 'GowunBatang-Regular.woff2',
    license: 'licenses/GowunBatang-OFL.txt',
    sha256: '0c6a288aa0c12081dccde769c312f71f290b353243747dd24fb8c57f94f01d72',
  },
  {
    font: 'NanumGothic-Regular.woff2',
    license: 'licenses/NanumGothic-OFL.txt',
    sha256: 'b2b25ce9c9179e0a4c867bd2610e1db5595965345aa1cdb857964ab802c4ee3e',
  },
  {
    font: 'NanumMyeongjo-Regular.woff2',
    license: 'licenses/NanumMyeongjo-OFL.txt',
    sha256: '52d27bf4ee205020a4aa9eb19ef4835e4aa04a94f7742b13e69e5c8b9a74072a',
  },
  {
    font: 'NanumGothicCoding-Regular.woff2',
    license: 'licenses/NanumGothicCoding-OFL.txt',
    sha256: '6bd0831252dc3bd96f3257ec4eaf794d88ffb185346eb5d3f889248a7a3c6239',
  },
]

function copyStudioFonts() {
  const require = createRequire(resolve(repo, 'apps/hwp/package.json'))
  const core = JSON.parse(
    readFileSync(join(dirname(require.resolve('@rhwp/core')), 'package.json'), 'utf8'),
  )
  const checkout = resolve(repo, 'apps/hwp/node_modules/.cache/rhwp-studio', core.rhwp.tag)
  const show = (file) =>
    execFileSync('git', ['show', `HEAD:assets/fonts/${file}`], {
      cwd: checkout,
      maxBuffer: 16 * 1024 * 1024,
    })
  const out = resolve(web, 'dist/hwp/studio/fonts')
  for (const { font, license, sha256 } of STUDIO_FONTS) {
    const bytes = show(font)
    const got = createHash('sha256').update(bytes).digest('hex')
    if (got !== sha256) throw new Error(`${font}: sha256 ${got}`)
    mkdirSync(dirname(join(out, license)), { recursive: true })
    writeFileSync(join(out, font), bytes)
    writeFileSync(join(out, license), show(license))
  }
  writeFileSync(join(out, 'licenses/font-notices.json'), show('licenses/font-notices.json'))
}

rmSync(resolve(web, 'dist'), { recursive: true, force: true })

if (APPS.includes('sheets')) run('node', ['apps/sheets/native/xlsx-wasm/build.mjs'])
if (APPS.includes('hwp')) run('npm', ['run', 'studio', '-w', '@seuoffice/hwp'])

// A same-origin classic script blocks the first paint even while the entry module downloads.
// Bundle the same initializer used by the editors, without relaxing their script CSP.
await build({
  configFile: false,
  publicDir: false,
  build: {
    lib: {
      entry: resolve(repo, 'packages/web-platform/src/theme-init.ts'),
      formats: ['iife'],
      name: 'SeuofficeTheme',
      fileName: () => 'theme.js',
    },
    outDir: resolve(web, 'dist'),
    emptyOutDir: false,
  },
})

function earlyTheme(src) {
  return {
    name: 'seuoffice:early-theme',
    transformIndexHtml() {
      return [{ tag: 'script', attrs: { src }, injectTo: 'head' }]
    },
  }
}

for (const app of APPS) {
  console.log(`\n[web] building ${app}`)
  await build({
    configFile: resolve(repo, `apps/${app}/vite.web.config.ts`),
    plugins: [earlyTheme('../theme.js')],
  })
}

console.log('\n[web] building the launcher')
await build({ configFile: resolve(web, 'vite.config.ts'), plugins: [earlyTheme('./theme.js')] })

// The design templates' fonts once for every app (templateFontUrl in
// packages/web-platform/src/template-fonts.ts), with their licenses and readme
cpSync(resolve(repo, 'packages/ui/template-fonts'), resolve(web, 'dist/template-fonts'), {
  recursive: true,
})

if (APPS.includes('hwp')) copyStudioFonts()
