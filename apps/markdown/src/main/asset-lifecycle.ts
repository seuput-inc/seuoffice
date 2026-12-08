/**
 * The Markdown editor's owned `assets/` folder: the shared lifecycle in
 * electron-utils, set up for notes. Sibling `.md` / `.markdown` notes keep an
 * asset alive through their image references (Markdown and embedded `<img>`).
 */
import {
  ASSET_MANIFEST_FILENAME,
  createAssetLifecycle,
} from '@seuoffice/electron-utils/asset-lifecycle'
import { ASSET_MANIFEST_FILENAME_WRITTEN, OLD_ASSET_MANIFEST_FILENAMES } from './old-names'

export {
  ASSET_MANIFEST_FILENAME,
  extractImageSources as extractMarkdownImageSources,
  isInDocDir,
  resolveSafeRelativeImagePath,
  resolveSafeVaultImagePath,
  rewriteImageSources as rewriteMarkdownImageSources,
} from '@seuoffice/electron-utils/asset-lifecycle'
export type {
  AssetRewrite,
  OwnedAssetManifest,
  OwnedAssetRecord,
  PreparedSaveAsAssets,
  ReconcileResult,
} from '@seuoffice/electron-utils/asset-lifecycle'

export const {
  copyImageIntoOwnedAssets,
  writeImageIntoOwnedAssets,
  prepareAssetsForSaveAs,
  rollbackPreparedSaveAsAssets,
  pendingOwnedAssetsForDocument,
  discardPendingOwnedAssets,
  resolveSourcePendingAfterSaveAs,
  reconcileOwnedAssets,
  renameOwnedAssetDocument,
  readOwnedAssetManifest,
} = createAssetLifecycle({
  label: 'markdown',
  siblingFilePattern: /\.(?:md|markdown)$/i,
  manifestNames: {
    current: ASSET_MANIFEST_FILENAME,
    legacy: OLD_ASSET_MANIFEST_FILENAMES,
    writtenForNewDir: ASSET_MANIFEST_FILENAME_WRITTEN,
  },
})
