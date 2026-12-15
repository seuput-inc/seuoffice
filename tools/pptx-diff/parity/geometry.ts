import * as presets from '../reference/render/preset-geometry'
import * as scene from '../reference/render/scene3d'
import * as bevel from '../reference/render/cell-bevel'
import type { ParityCase } from './gate-host'

const reference = { ...presets, ...scene, ...bevel }
const shapes = [
  'triangle',
  'rtTriangle',
  'diamond',
  'flowChartDecision',
  'parallelogram',
  'trapezoid',
  'pentagon',
  'hexagon',
  'octagon',
  'mathPlus',
  'mathNotEqual',
  'plus',
  'rightArrow',
  'notchedRightArrow',
  'leftArrow',
  'upArrow',
  'downArrow',
  'upArrowCallout',
  'downArrowCallout',
  'leftArrowCallout',
  'rightArrowCallout',
  'leftRightArrow',
  'upDownArrow',
  'chevron',
  'homePlate',
  'snip1Rect',
  'snip2SameRect',
  'snip2DiagRect',
  'halfFrame',
  'corner',
  'diagStripe',
  'lightningBolt',
  'flowChartPreparation',
  'flowChartManualInput',
  'flowChartManualOperation',
  'flowChartOffpageConnector',
  'flowChartExtract',
  'flowChartMerge',
  'flowChartCollate',
  'gear6',
  'gear9',
  'quadArrow',
  'bentArrow',
  'wedgeRectCallout',
  'irregularSeal1',
  'irregularSeal2',
  'star4',
  'star5',
  'star6',
  'star7',
  'star8',
  'star10',
  'star12',
  'star16',
  'star24',
  'star32',
  'arc',
  'chord',
  'pie',
  'blockArc',
  'circularArrow',
  'leftCircularArrow',
  'donut',
  'frame',
  'round1Rect',
  'round2SameRect',
  'round2DiagRect',
  'snipRoundRect',
  'mathEqual',
  'funnel',
  'heart',
  'moon',
  'sun',
  'cloud',
  'cloudCallout',
  'teardrop',
  'plaque',
  'cube',
  'can',
  'flowChartMagneticDisk',
  'flowChartMagneticDrum',
  'bevel',
  'foldedCorner',
  'smileyFace',
  'noSmoking',
  'ribbon',
  'ribbon2',
  'wave',
  'doubleWave',
  'uturnArrow',
  'curvedDownArrow',
  'curvedUpArrow',
  'curvedRightArrow',
  'stripedRightArrow',
  'swooshArrow',
  'wedgeRoundRectCallout',
  'wedgeEllipseCallout',
  'flowChartPredefinedProcess',
  'flowChartInternalStorage',
  'flowChartDocument',
  'flowChartMultidocument',
  'flowChartConnector',
  'flowChartOr',
  'flowChartSummingJunction',
  'flowChartSort',
  'flowChartDelay',
  'flowChartDisplay',
  'flowChartPunchedTape',
  'leftBracket',
  'rightBracket',
  'leftBrace',
  'rightBrace',
  'line',
  'straightConnector',
  'straightConnector2',
  'bentConnector5',
  'curvedConnector3',
  'flowChartTerminator',
  'other',
  undefined,
]
const cameras = [
  'isometricBottomDown',
  'isometricBottomUp',
  'isometricLeftDown',
  'isometricLeftUp',
  'isometricOffAxis1Left',
  'isometricOffAxis1Right',
  'isometricOffAxis1Top',
  'isometricOffAxis2Left',
  'isometricOffAxis2Right',
  'isometricOffAxis2Top',
  'isometricOffAxis3Bottom',
  'isometricOffAxis3Left',
  'isometricOffAxis3Right',
  'isometricOffAxis4Bottom',
  'isometricOffAxis4Left',
  'isometricOffAxis4Right',
  'isometricRightDown',
  'isometricRightUp',
  'isometricTopDown',
  'isometricTopUp',
  'legacyObliqueBottom',
  'legacyObliqueBottomLeft',
  'legacyObliqueBottomRight',
  'legacyObliqueFront',
  'legacyObliqueLeft',
  'legacyObliqueRight',
  'legacyObliqueTop',
  'legacyObliqueTopLeft',
  'legacyObliqueTopRight',
  'legacyPerspectiveBottom',
  'legacyPerspectiveBottomLeft',
  'legacyPerspectiveBottomRight',
  'legacyPerspectiveFront',
  'legacyPerspectiveLeft',
  'legacyPerspectiveRight',
  'legacyPerspectiveTop',
  'legacyPerspectiveTopLeft',
  'legacyPerspectiveTopRight',
  'obliqueBottom',
  'obliqueBottomLeft',
  'obliqueBottomRight',
  'obliqueLeft',
  'obliqueRight',
  'obliqueTop',
  'obliqueTopLeft',
  'obliqueTopRight',
  'orthographicFront',
  'perspectiveAbove',
  'perspectiveAboveLeftFacing',
  'perspectiveAboveRightFacing',
  'perspectiveBelow',
  'perspectiveContrastingLeftFacing',
  'perspectiveContrastingRightFacing',
  'perspectiveFront',
  'perspectiveHeroicExtremeLeftFacing',
  'perspectiveHeroicExtremeRightFacing',
  'perspectiveHeroicLeftFacing',
  'perspectiveHeroicRightFacing',
  'perspectiveLeft',
  'perspectiveRelaxed',
  'perspectiveRelaxedModerately',
  'perspectiveRight',
]
const rigs = [
  'balanced',
  'brightRoom',
  'chilly',
  'contrasting',
  'flat',
  'flood',
  'freezing',
  'glow',
  'harsh',
  'legacyFlat1',
  'legacyFlat2',
  'legacyFlat3',
  'legacyFlat4',
  'legacyHarsh1',
  'legacyHarsh2',
  'legacyHarsh3',
  'legacyHarsh4',
  'legacyNormal1',
  'legacyNormal2',
  'legacyNormal3',
  'legacyNormal4',
  'morning',
  'soft',
  'sunrise',
  'sunset',
  'threePt',
  'twoPt',
]
const materials = [
  'warmMatte',
  'matte',
  'flat',
  'legacyMatte',
  'plastic',
  'legacyPlastic',
  'metal',
  'legacyMetal',
  'softmetal',
  'dkEdge',
  'softEdge',
  'clear',
  'powder',
  'translucentPowder',
  'legacyWireframe',
  undefined,
]

export function cases(): ParityCase[] {
  const result: ParityCase[] = []
  function add(fn: keyof typeof reference, ...args: unknown[]) {
    const run = () => (reference[fn] as (...a: unknown[]) => unknown)(...args)
    result.push({ fn, args, run })
  }
  const sizes: [number, number, Record<string, number>?][] = [
    [100, 80],
    [213.54, 99.5, { adj: 22124, adj1: 12121, adj2: 25000, adj3: 10042 }],
    [17.9, 200, { adj: 110000, adj1: -12000, adj2: 123873, adj3: 1941234, adj4: -11734 }],
  ]
  for (const preset of shapes) {
    add('isPillPreset', preset)
    add('isConnectorPreset', preset)
    for (const size of sizes) {
      add('presetPolygon', preset, ...size)
      add('presetPath', preset, ...size)
      const path = presets.presetPath(preset, ...size)?.path
      if (path) add('flattenSvgPath', path, 8)
    }
  }
  const connectors = [
    'line',
    'straightConnector',
    'straightConnector2',
    ...['bentConnector', 'curvedConnector'].flatMap((prefix) =>
      Array.from({ length: 9 }, (_, i) => prefix + i),
    ),
  ]
  for (const name of connectors)
    for (const flipV of [false, true])
      for (const flipH of [false, true]) {
        const args = [
          name,
          111.221,
          232.119,
          flipH,
          flipV,
          { adj1: -500000, adj2: 90123, adj3: 129391 },
        ] as const
        add('connectorPoints', ...args)
        add('connectorBezier', presets.connectorPoints(...args))
      }
  for (const color of ['#FFFF42', '#a6b0c3', '#a912de54', '#ff00aa88']) {
    add('bevelFaceColor', color)
    for (const dir of ['t', 'r', 'l', 'b', 'tr', 'br', 'tl', 'bl'])
      for (const kind of ['angle', 'slope', 'circle']) add('buildCellBevel', color, 8.25, kind, dir)
  }
  const shape = {
    rings: [
      [0, 0, 100, 0, 100, 65, 0, 65],
      [5, 5, 19, 13, 14, 8],
    ],
    w: 100,
    h: 65,
    zPx: 3,
    depthPx: 20,
    bevelPx: 3.5,
    frontColor: '#992251aa',
    sideColor: '#FF23CB',
  }
  for (const [i, cameraPreset] of cameras.entries())
    for (const [j, material] of materials.entries()) {
      const settings = {
        cameraPreset,
        lightRig: rigs[(i + j) % rigs.length],
        material,
        lightDir: ['t', 'r', 'tl', 'bl'][i % 4],
        cameraRot: j === 2 ? { lat: 10800000, lon: 0, rev: 5400000 } : undefined,
        lightRot: j === 3 ? { lat: 1000000, lon: 530000, rev: 101235 } : undefined,
      }
      const input = {
        ...shape,
        scene: settings,
        frontUsesFill: j === 4,
        strokeColor: j === 5 ? '#AAAAAA' : undefined,
      }
      add('buildExtrusion', input)
      add('extrusionFrontFace', scene.buildExtrusion(input)?.faces)
      add('flatCameraMirror', settings)
      add('inPlaneRotationDeg', settings)
    }
  for (const lightRig of rigs)
    for (const material of materials) {
      const settings = {
        cameraPreset: 'orthographicFront',
        lightRig,
        material,
        bevelTop: { preset: 'circle' },
      }
      add('bevelMaterialFaceColor', shape.frontColor, settings)
      add('buildBevelFaces', { ...shape, scene: settings })
    }
  for (const steps of [1, 2, 3, 5, 32, 48, 50, 128]) {
    add('ellipseRing', 133.643, 52.23, steps)
    add('roundRectRing', 78, 51.3, 12.123, steps)
  }
  return result
}
