/**
 * The html editor's owned `assets/` folder: the shared lifecycle in
 * electron-utils, set up for HTML documents. Sibling `.htm(l)` files keep an
 * asset alive through `<img src>` and CSS `url(...)` alike, since a style rule
 * holds a picture as firmly as an image tag (single-file-html.ts inlines both).
 */
import {
  ASSET_MANIFEST_FILENAME,
  createAssetLifecycle,
} from '@seuoffice/electron-utils/asset-lifecycle'
import { ASSET_MANIFEST_FILENAME_WRITTEN, OLD_ASSET_MANIFEST_FILENAMES } from './old-names'

export {
  ASSET_MANIFEST_FILENAME,
  extractDocumentImageSources,
  extractHtmlAssetReferences,
  extractImageSources as extractHtmlImageSources,
  isInDocDir,
  resolveSafeRelativeImagePath,
  rewriteDocumentImageSources,
  rewriteImageSources as rewriteHtmlImageSources,
  scanCssUrls,
} from '@seuoffice/electron-utils/asset-lifecycle'
export type {
  AssetRewrite,
  CssUrlMatch,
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
  label: 'html',
  siblingFilePattern: /\.html?$/i,
  scanCssUrlReferences: true,
  manifestNames: {
    current: ASSET_MANIFEST_FILENAME,
    legacy: OLD_ASSET_MANIFEST_FILENAMES,
    writtenForNewDir: ASSET_MANIFEST_FILENAME_WRITTEN,
  },
})
