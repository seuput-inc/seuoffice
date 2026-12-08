/** Insert tab of the slides ribbon. Extracted from Ribbon.tsx. */
import type { InsertKind } from '../../shared/ipc'
import { WORDART_PRESETS, wordArtStrokePx } from '@seuoffice/ui'
import {
  CHART_GALLERY,
  ICON_COLORS,
  ICON_GALLERY,
  SHAPE_GALLERY,
  SMARTART_GALLERY,
} from '../insert-presets'
import type { StringKey } from '../i18n/locale'
import { ChartKindThumb } from './ChartTypeDialog'
import { TableInsertDialog } from './InsertDialogs'
import { ShapePreview, SmartArtPreview } from './gallery-previews'
import {
  Icon3d,
  IconAudio,
  IconChart,
  IconComment,
  IconDateTime,
  IconEquation,
  IconFooter,
  IconIconLib,
  IconLink,
  IconPageNumber,
  IconPicture,
  IconScreenRec,
  IconShapes,
  IconSmartArt,
  IconTable,
  IconTextBox,
  IconVideo,
  IconWordArt,
  IconZoomJump,
} from './icons'
import { saveEditSelection } from '../TextEditOverlay'
import { desktopOnly, desktopOnlyButton } from '../web-support'
import {
  BIG,
  Group,
  RbBig,
  NewSlideSplitBtn,
  closeSiblingPanels,
  type RibbonTabCtx,
} from './ribbon-shared'

/** The bridge members each command needs; the web page dims those it leaves to the desktop app */
const NEEDS = {
  table: desktopOnly('addTable'),
  picture: desktopOnly('insertImage'),
  icons: desktopOnly('addImageBytes'),
  model3d: desktopOnly('pickModel3d', 'addModel3d'),
  shapes: desktopOnly('addElement'),
  smartArt: desktopOnly('addSmartArt'),
  chart: desktopOnly('addChart'),
  /** a shape's link; a link on selected text is written by the text edit */
  link: desktopOnly('setLink'),
  zoom: desktopOnly('addImageBytes', 'setLink'),
  comment: desktopOnly('addComment'),
  headerFooter: desktopOnly('applyHeaderFooter'),
  media: desktopOnly('insertMedia'),
  screenRecord: desktopOnly('addMediaBytes'),
} as const

const ZOOM_LABEL = {
  summary: 'ribbonZoomSummary',
  section: 'ribbonZoomSection',
  slide: 'ribbonZoomSlide',
} as const

export function RibbonInsertTab({ rb }: { rb: RibbonTabCtx }) {
  const {
    closePanels,
    editing,
    hasDoc,
    hasSelection,
    onPickShape,
    onInsertChart,
    onInsertField,
    onInsertIcon,
    onInsertImage,
    onInsertMedia,
    onInsertModel3d,
    onInsertSmartArt,
    onInsertTable,
    onInsertWordArt,
    onOpenZoom,
    hasSections,
    onNewComment,
    onOpenEquation,
    onOpenHeaderFooter,
    onOpenLink,
    onToggleScreenRecord,
    recording,
    dropBig,
    iconColor,
    setIconColor,
    setInsertDrop,
    setTableDialogOpen,
    setTableHover,
    setTableOpen,
    t,
    tableDialogOpen,
    tableHover,
    tableOpen,
  } = rb
  // a link on selected text goes in with the text edit; only a whole shape's link needs setLink
  const shapeLinkOff = NEEDS.link && !editing
  return (
    <>
      <Group label={t('ribbonGroupSlides')}>
        <NewSlideSplitBtn rb={rb} />
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonGroupTable')}>
        <div className="rb-drop-wrap">
          <RbBig
            icon={<IconTable size={BIG} />}
            label={t('ribbonGroupTable')}
            active={tableOpen}
            caret
            disabled={!hasDoc}
            tip={t('ribbonInsertTableTip')}
            onMouseDown={(e) => {
              e.stopPropagation()
              closeSiblingPanels(e, closePanels, 'table')
            }}
            onClick={() => setTableOpen((v) => !v)}
            {...desktopOnlyButton(NEEDS.table)}
          />
          {tableOpen && (
            <div className="rb-drop rb-table-picker" onMouseDown={(e) => e.stopPropagation()}>
              <div className="rb-table-picker-label">
                {tableHover.r > 0
                  ? t('ribbonTableSize', { r: tableHover.r, c: tableHover.c })
                  : t('ribbonTablePickerHint')}
              </div>
              <div className="rb-table-grid" onMouseLeave={() => setTableHover({ r: 0, c: 0 })}>
                {Array.from({ length: 8 }, (_, r) =>
                  Array.from({ length: 10 }, (_, c) => (
                    <button
                      key={`${r}-${c}`}
                      className={`rb-table-cell ${r < tableHover.r && c < tableHover.c ? 'on' : ''}`}
                      onMouseEnter={() => setTableHover({ r: r + 1, c: c + 1 })}
                      onClick={() => {
                        setTableOpen(false)
                        onInsertTable(r + 1, c + 1)
                      }}
                    />
                  )),
                )}
              </div>
              <button
                className="rb-table-custom"
                onClick={() => {
                  setTableOpen(false)
                  setTableDialogOpen(true)
                }}
              >
                {t('ribbonTableInsertDialog')}
              </button>
            </div>
          )}
          {tableDialogOpen && (
            <TableInsertDialog
              onInsert={(rows, cols) => {
                setTableDialogOpen(false)
                onInsertTable(rows, cols)
              }}
              onClose={() => setTableDialogOpen(false)}
            />
          )}
        </div>
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonGroupImages')}>
        <RbBig
          icon={<IconPicture size={BIG} />}
          label={t('ribbonPicture')}
          disabled={!hasDoc}
          onClick={onInsertImage}
          tip={t('ribbonPictureTip')}
          {...desktopOnlyButton(NEEDS.picture)}
        />
        {dropBig(
          'icons',
          <IconIconLib size={BIG} />,
          t('ribbonIcons'),
          t('ribbonIconsTip'),
          <div className="rb-icon-gallery">
            <div className="rb-icon-colors">
              {ICON_COLORS.map((c) => (
                <button
                  key={c}
                  className={`rb-swatch ${iconColor === c ? 'on' : ''}`}
                  style={{ background: c }}
                  data-tip={c}
                  aria-label={c}
                  onClick={() => setIconColor(c)}
                />
              ))}
            </div>
            <div className="rb-icon-grid">
              {ICON_GALLERY.map((def) => (
                <button
                  key={def.name}
                  className="rb-icon-cell"
                  data-tip={def.name}
                  aria-label={def.name}
                  onClick={() => {
                    setInsertDrop(null)
                    onInsertIcon(def, iconColor)
                  }}
                >
                  <svg
                    viewBox="0 0 24 24"
                    width={22}
                    height={22}
                    fill="none"
                    stroke={iconColor}
                    strokeWidth={1.5}
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    dangerouslySetInnerHTML={{ __html: def.body }}
                  />
                </button>
              ))}
            </div>
          </div>,
          !hasDoc,
          NEEDS.icons,
        )}
        <RbBig
          icon={<Icon3d size={BIG} />}
          label={t('ribbon3dModel')}
          disabled={!hasDoc}
          onClick={onInsertModel3d}
          tip={t('ribbon3dModelTip')}
          {...desktopOnlyButton(NEEDS.model3d)}
        />
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonGroupIllustrations')}>
        {dropBig(
          'shapes',
          <IconShapes size={BIG} />,
          t('ribbonShapes'),
          t('ribbonShapesTip'),
          <div className="rb-shape-gallery">
            {SHAPE_GALLERY.map((group) => (
              <div key={group.group}>
                <div className="rb-drop-title">{group.group}</div>
                <div className="rb-shape-grid">
                  {group.shapes.map((s) => (
                    <button
                      key={s.prst}
                      className="rb-shape-cell"
                      data-tip={s.label}
                      aria-label={s.label}
                      onClick={() => {
                        setInsertDrop(null)
                        onPickShape(s.prst as InsertKind)
                      }}
                    >
                      <ShapePreview prst={s.prst} size={18} />
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>,
          !hasDoc,
          NEEDS.shapes,
        )}
        {dropBig(
          'smartart',
          <IconSmartArt size={BIG} />,
          'SmartArt',
          t('ribbonSmartArtTip'),
          <div className="rb-menu rb-menu-wide">
            {SMARTART_GALLERY.map((def) => (
              <button
                key={def.layout}
                onClick={() => {
                  setInsertDrop(null)
                  onInsertSmartArt(def)
                }}
              >
                <span className="rb-menu-glyph rb-menu-thumb">
                  <SmartArtPreview layout={def.layout} width={40} />
                </span>
                {def.label}
              </button>
            ))}
          </div>,
          !hasDoc,
          NEEDS.smartArt,
        )}
        {dropBig(
          'chart',
          <IconChart size={BIG} />,
          t('ribbonChart'),
          t('ribbonChartTip'),
          <div className="rb-menu rb-menu-wide">
            {CHART_GALLERY.map((def) => (
              <button
                key={def.kind}
                onClick={() => {
                  setInsertDrop(null)
                  onInsertChart(def.kind)
                }}
              >
                <span className="rb-menu-glyph rb-menu-thumb">
                  <ChartKindThumb kind={def.kind} width={40} />
                </span>
                {def.label}
              </button>
            ))}
          </div>,
          !hasDoc,
          NEEDS.chart,
        )}
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonGroupLinks')}>
        <RbBig
          icon={<IconLink size={BIG} />}
          label={t('ribbonLink')}
          data-keep-edit=""
          disabled={!hasDoc || (!hasSelection && !editing)}
          onMouseDown={(e) => {
            // While editing, keep the editor selection alive so the link applies to it (run-level)
            if (editing) {
              e.preventDefault()
              saveEditSelection()
            }
          }}
          onClick={onOpenLink}
          title={
            shapeLinkOff
              ? undefined
              : hasSelection || editing
                ? t('ribbonLinkTip')
                : t('ribbonLinkTipDisabled')
          }
          {...desktopOnlyButton(shapeLinkOff)}
        />
        {dropBig(
          'zoom',
          <IconZoomJump size={BIG} />,
          t('ribbonZoomJump'),
          t('ribbonZoomJumpTip'),
          <div className="rb-menu">
            {(['summary', 'section', 'slide'] as const).map((mode) => (
              <button
                key={mode}
                disabled={mode === 'section' && !hasSections}
                onClick={() => {
                  setInsertDrop(null)
                  onOpenZoom(mode)
                }}
              >
                {t(ZOOM_LABEL[mode])}
              </button>
            ))}
          </div>,
          !hasDoc,
          NEEDS.zoom,
        )}
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonGroupComments')}>
        <RbBig
          icon={<IconComment size={BIG} />}
          label={t('ribbonComment')}
          disabled={!hasDoc}
          onClick={onNewComment}
          tip={t('ribbonNewCommentTip')}
          {...desktopOnlyButton(NEEDS.comment)}
        />
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonShapeGroupText')}>
        <RbBig
          icon={<IconTextBox size={BIG} />}
          label={t('ribbonTextBox')}
          disabled={!hasDoc}
          onClick={() => onPickShape('textbox')}
          tip={t('ribbonInsertTextBoxTip')}
          {...desktopOnlyButton(NEEDS.shapes)}
        />
        {dropBig(
          'wordart',
          <IconWordArt size={BIG} />,
          t('ribbonWordArt'),
          t('ribbonWordArtTip'),
          <div className="rb-wordart-grid">
            {WORDART_PRESETS.map((p) => (
              <button
                key={p.id}
                className="rb-wordart-cell"
                data-tip={t(p.nameKey as StringKey)}
                style={{
                  color: p.fill,
                  WebkitTextStroke: p.outline
                    ? `${wordArtStrokePx(p.outline.widthEmu)}px ${p.outline.color}`
                    : undefined,
                  fontWeight: p.bold ? 800 : 400,
                  fontStyle: p.italic ? 'italic' : undefined,
                }}
                onClick={() => {
                  setInsertDrop(null)
                  onInsertWordArt(p)
                }}
              >
                {t('ribbonWordArtPreviewChar')}
              </button>
            ))}
          </div>,
          !hasDoc,
          NEEDS.shapes,
        )}
        <RbBig
          icon={<IconFooter size={BIG} />}
          label={t('ribbonHeaderFooter')}
          disabled={!hasDoc}
          onClick={onOpenHeaderFooter}
          tip={t('ribbonHeaderFooterTip')}
          {...desktopOnlyButton(NEEDS.headerFooter)}
        />
        <RbBig
          icon={<IconDateTime size={BIG} />}
          label={t('ribbonDateTime')}
          disabled={!hasDoc}
          onClick={() => onInsertField('datetime')}
          tip={t('ribbonDateTimeTip')}
          {...desktopOnlyButton(NEEDS.shapes)}
        />
        <RbBig
          icon={<IconPageNumber size={BIG} />}
          label={t('ribbonSlideNumber')}
          disabled={!hasDoc}
          onClick={() => onInsertField('slidenum')}
          tip={t('ribbonSlideNumberTip')}
          {...desktopOnlyButton(NEEDS.shapes)}
        />
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonGroupSymbols')}>
        <RbBig
          icon={<IconEquation size={BIG} />}
          label={t('ribbonEquation')}
          disabled={!hasDoc}
          onClick={onOpenEquation}
          tip={t('ribbonEquationTip')}
          {...desktopOnlyButton(NEEDS.shapes)}
        />
      </Group>
      <div className="ribbon-sep" />
      <Group label={t('ribbonGroupMedia')}>
        <RbBig
          icon={<IconVideo size={BIG} />}
          label={t('ribbonVideo')}
          disabled={!hasDoc}
          onClick={() => onInsertMedia('video')}
          tip={t('ribbonVideoTip')}
          {...desktopOnlyButton(NEEDS.media)}
        />
        <RbBig
          icon={<IconAudio size={BIG} />}
          label={t('ribbonAudio')}
          disabled={!hasDoc}
          onClick={() => onInsertMedia('audio')}
          tip={t('ribbonAudioTip')}
          {...desktopOnlyButton(NEEDS.media)}
        />
        <button
          className={`rb-big ${recording ? 'active rb-recording' : ''}`}
          disabled={!hasDoc}
          onClick={onToggleScreenRecord}
          data-tip={recording ? t('ribbonStopRecTip') : t('ribbonScreenRecTip')}
          {...desktopOnlyButton(NEEDS.screenRecord)}
        >
          <span className="rb-big-icon">
            <IconScreenRec size={BIG} />
          </span>
          <span>{recording ? t('ribbonStopRec') : t('ribbonScreenRec')}</span>
        </button>
      </Group>
    </>
  )
}
