import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { MindMapTreeNode } from '@seuoffice/agent-core'
import {
  countMindMapNodes,
  layoutMindMap,
  MIND_MAP_EXPORT_COLORS,
  MIND_MAP_METRICS,
  type MindMapOrientation,
} from '@seuoffice/agent-core/mind-map'
import type { Lang } from '@seuoffice/i18n'
import {
  IconDocInsert,
  IconDownload,
  IconMindMapLeftRight,
  IconMindMapTopDown,
  IconRegenerate,
  IconVectorExport,
} from './icons'
import { MIND_MAP_CARD_LABELS, type MindMapCardLabels } from './strings-mind-map'

const ZOOM_MIN = 0.3
const ZOOM_MAX = 2.5
const EXPORT_FONT = "'Arial', 'Inter', -apple-system, 'PingFang SC', 'Microsoft YaHei', sans-serif"

export interface MindMapCardProps {
  readonly tree: MindMapTreeNode
  readonly lang?: Lang
  /** Override any subset of card labels; defaults to `MIND_MAP_CARD_LABELS[lang ?? 'en']`. */
  readonly labels?: Partial<MindMapCardLabels>
  /** Click a node: ask the assistant about that topic. */
  readonly onAsk: (label: string) => void
  /** Click a node's block badge: jump to the cited document block. */
  readonly onJumpBlock: (index: number) => void
  /** Optional insert button handing over the palette-baked export SVG and layout size. */
  readonly onInsert?: (svg: string, size: { width: number; height: number }) => void
  /** Default orientation (defaults to `'top-down'`). */
  readonly initialOrientation?: MindMapOrientation
  /** When true (default), wheel zoom requires Ctrl/Cmd so plain scroll scrolls the chat log. */
  readonly wheelZoomRequiresModifier?: boolean
}

/**
 * Serialize a live mind-map `<svg>` into a standalone export SVG with white
 * background, inline font stack, and baked `MIND_MAP_EXPORT_COLORS`.
 */
export function serializeMindMapExportSvg(
  svg: SVGSVGElement,
  size: { readonly width: number; readonly height: number },
): string {
  const clone = svg.cloneNode(true) as SVGSVGElement
  clone.setAttribute('xmlns', 'http://www.w3.org/2000/svg')
  clone.setAttribute('font-family', EXPORT_FONT)
  const bg = document.createElementNS('http://www.w3.org/2000/svg', 'rect')
  bg.setAttribute('x', '0')
  bg.setAttribute('y', '0')
  bg.setAttribute('width', String(size.width))
  bg.setAttribute('height', String(size.height))
  bg.setAttribute('fill', MIND_MAP_EXPORT_COLORS.background)
  clone.insertBefore(bg, clone.firstChild)

  const c = MIND_MAP_EXPORT_COLORS
  for (const el of Array.from(clone.querySelectorAll('[data-export]'))) {
    const kind = el.getAttribute('data-export')
    const tag = el.tagName.toLowerCase()
    const set = (attrs: Record<string, string>) => {
      for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v)
    }
    if (kind === 'edge' && tag === 'path') {
      set({ fill: 'none', stroke: c.edge, 'stroke-width': '1.5' })
    } else if (kind === 'node-box') {
      set({ fill: c.nodeFill, stroke: c.nodeStroke, 'stroke-width': '1' })
    } else if (kind === 'root-box') {
      set({ fill: c.rootFill, stroke: c.rootStroke, 'stroke-width': '1' })
    } else if (kind === 'node-text') {
      set({ fill: c.nodeText, 'font-size': '12.5' })
    } else if (kind === 'root-text') {
      set({ fill: c.rootText, 'font-size': '12.5' })
    } else if (kind === 'badge') {
      set({ fill: c.badgeFill })
    } else if (kind === 'badge-text') {
      set({ fill: c.badgeText, 'font-size': '10' })
    } else if (kind === 'toggle') {
      set({ fill: c.toggleFill, stroke: c.toggleStroke, 'stroke-width': '1' })
    } else if (kind === 'toggle-text') {
      set({ fill: c.toggleText, 'font-size': '10' })
    }
  }
  return new XMLSerializer().serializeToString(clone)
}

/**
 * Interactive tidy-tree SVG mind-map card rendered inside an assistant turn:
 * collapsible branches, zoom/pan viewport, node click-to-ask, block citation
 * jumps, PNG/SVG export, and optional document insertion.
 */
export function MindMapCard({
  tree,
  lang = 'en',
  labels: labelOverrides,
  onAsk,
  onJumpBlock,
  onInsert,
  initialOrientation = 'top-down',
  wheelZoomRequiresModifier = true,
}: MindMapCardProps) {
  const labels = useMemo<MindMapCardLabels>(
    () => ({ ...(MIND_MAP_CARD_LABELS[lang] ?? MIND_MAP_CARD_LABELS.en), ...labelOverrides }),
    [lang, labelOverrides],
  )
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(() => new Set())
  const [orientation, setOrientation] = useState<MindMapOrientation>(initialOrientation)
  const [zoom, setZoom] = useState(1)
  const [pan, setPan] = useState({ x: 8, y: 8 })
  const viewportRef = useRef<HTMLDivElement>(null)
  const svgRef = useRef<SVGSVGElement>(null)
  const zoomRef = useRef(1)
  const dragRef = useRef<{ id: number; x: number; y: number } | null>(null)

  const layout = useMemo(
    () => layoutMindMap(tree, collapsed, { orientation }),
    [tree, collapsed, orientation],
  )
  const totalNodes = useMemo(() => countMindMapNodes(tree), [tree])

  const fitView = useCallback(() => {
    const vp = viewportRef.current
    zoomRef.current = 1
    setZoom(1)
    setPan({ x: 8, y: vp ? Math.max(8, (vp.clientHeight - layout.height) / 2) : 8 })
  }, [layout.height])

  const lastTreeRef = useRef<MindMapTreeNode | null>(null)
  useEffect(() => {
    if (lastTreeRef.current === tree) return
    lastTreeRef.current = tree
    fitView()
  }, [tree, fitView])

  useEffect(() => {
    const vp = viewportRef.current
    if (!vp) return
    const onWheel = (e: WheelEvent) => {
      if (wheelZoomRequiresModifier && !e.ctrlKey && !e.metaKey) return
      e.preventDefault()
      const rect = vp.getBoundingClientRect()
      const ox = e.clientX - rect.left
      const oy = e.clientY - rect.top
      const next = Math.min(
        ZOOM_MAX,
        Math.max(ZOOM_MIN, zoomRef.current * Math.exp(-e.deltaY * 0.0015)),
      )
      const k = next / zoomRef.current
      zoomRef.current = next
      setZoom(next)
      setPan((p) => ({ x: ox - (ox - p.x) * k, y: oy - (oy - p.y) * k }))
    }
    vp.addEventListener('wheel', onWheel, { passive: false })
    return () => vp.removeEventListener('wheel', onWheel)
  }, [wheelZoomRequiresModifier])

  const toggleCollapse = (id: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if ((e.target as Element).closest('.ai-mindmap-node')) return
    dragRef.current = { id: e.pointerId, x: e.clientX, y: e.clientY }
    try {
      e.currentTarget.setPointerCapture(e.pointerId)
    } catch {
      // Synthetic pointer events in unit tests.
    }
  }
  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current
    if (!d || d.id !== e.pointerId) return
    setPan((p) => ({ x: p.x + (e.clientX - d.x), y: p.y + (e.clientY - d.y) }))
    dragRef.current = { ...d, x: e.clientX, y: e.clientY }
  }
  const onPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (dragRef.current?.id === e.pointerId) dragRef.current = null
  }

  const downloadBlob = (blob: Blob, filename: string) => {
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = filename
    a.click()
    URL.revokeObjectURL(url)
  }

  const exportSvg = () => {
    const svg = svgRef.current
    if (!svg) return
    downloadBlob(
      new Blob([serializeMindMapExportSvg(svg, layout)], { type: 'image/svg+xml;charset=utf-8' }),
      'mindmap.svg',
    )
  }

  const exportPng = () => {
    const svg = svgRef.current
    if (!svg) return
    const svgUrl = URL.createObjectURL(
      new Blob([serializeMindMapExportSvg(svg, layout)], { type: 'image/svg+xml;charset=utf-8' }),
    )
    const img = new Image()
    img.onload = () => {
      URL.revokeObjectURL(svgUrl)
      const scale = 2
      const canvas = document.createElement('canvas')
      canvas.width = Math.round(layout.width * scale)
      canvas.height = Math.round(layout.height * scale)
      const ctx = canvas.getContext('2d')
      if (!ctx) return
      ctx.scale(scale, scale)
      ctx.drawImage(img, 0, 0)
      canvas.toBlob((blob) => {
        if (blob) downloadBlob(blob, 'mindmap.png')
      }, 'image/png')
    }
    img.onerror = () => URL.revokeObjectURL(svgUrl)
    img.src = svgUrl
  }

  const { nodeWidth: W, nodeHeight: H } = MIND_MAP_METRICS

  return (
    <div className="ai-mindmap">
      <div className="ai-mindmap-head">
        <span className="ai-mindmap-title">{labels.title}</span>
        <span className="ai-mindmap-count">{labels.nodeCount(totalNodes)}</span>
        <span className="ai-mindmap-actions">
          <button
            type="button"
            className="ai-mindmap-btn ai-mindmap-layout-btn"
            onClick={() =>
              setOrientation((prev) => (prev === 'top-down' ? 'left-right' : 'top-down'))
            }
            data-tip={orientation === 'top-down' ? labels.layoutLeftRight : labels.layoutTopDown}
            aria-label={labels.toggleLayout}
          >
            {orientation === 'top-down' ? (
              <IconMindMapTopDown size={14} />
            ) : (
              <IconMindMapLeftRight size={14} />
            )}
          </button>
          <button
            type="button"
            className="ai-mindmap-btn"
            onClick={fitView}
            data-tip={labels.resetView}
            aria-label={labels.resetView}
          >
            <IconRegenerate size={14} />
          </button>
          <button
            type="button"
            className="ai-mindmap-btn"
            onClick={exportPng}
            data-tip={labels.exportPng}
            aria-label={labels.exportPng}
          >
            <IconDownload size={14} />
          </button>
          <button
            type="button"
            className="ai-mindmap-btn"
            onClick={exportSvg}
            data-tip={labels.exportSvg}
            aria-label={labels.exportSvg}
          >
            <IconVectorExport size={14} />
          </button>
          {onInsert && (
            <button
              type="button"
              className="ai-mindmap-btn"
              onClick={() => {
                const svg = svgRef.current
                if (svg) {
                  onInsert(serializeMindMapExportSvg(svg, layout), {
                    width: layout.width,
                    height: layout.height,
                  })
                }
              }}
              data-tip={labels.insert}
              aria-label={labels.insert}
            >
              <IconDocInsert size={14} />
            </button>
          )}
        </span>
      </div>
      <div
        ref={viewportRef}
        className="ai-mindmap-viewport"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
      >
        <div
          className="ai-mindmap-canvas"
          style={{
            width: layout.width,
            height: layout.height,
            transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
          }}
        >
          <svg
            ref={svgRef}
            width={layout.width}
            height={layout.height}
            viewBox={`0 0 ${layout.width} ${layout.height}`}
            role="img"
            aria-label={labels.title}
          >
            <g className="ai-mindmap-edges">
              {layout.edges.map((edge) => (
                <path key={edge.id} d={edge.d} data-export="edge" />
              ))}
            </g>
            {layout.nodes.map((n) => {
              const isRoot = n.depth === 0
              const labelX = n.block !== undefined ? 38 : 12
              const firstY = n.lines.length > 1 ? 12 : H / 2
              return (
                <g
                  key={n.id}
                  className={`ai-mindmap-node${isRoot ? ' root' : ''}${n.collapsed ? ' collapsed' : ''}`}
                  transform={`translate(${n.x} ${n.y})`}
                  role="button"
                  tabIndex={0}
                  aria-label={n.label}
                  onClick={() => onAsk(n.label)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault()
                      onAsk(n.label)
                    }
                  }}
                >
                  <rect
                    width={W}
                    height={H}
                    rx={8}
                    data-export={isRoot ? 'root-box' : 'node-box'}
                  />
                  {n.block !== undefined && (
                    <g
                      className="ai-mindmap-badge"
                      role="button"
                      tabIndex={0}
                      aria-label={labels.jumpToBlock}
                      data-tip={labels.jumpToBlock}
                      onClick={(e) => {
                        e.stopPropagation()
                        onJumpBlock(n.block as number)
                      }}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault()
                          e.stopPropagation()
                          onJumpBlock(n.block as number)
                        }
                      }}
                    >
                      <rect
                        x={10}
                        y={H / 2 - 8}
                        width={22}
                        height={16}
                        rx={8}
                        data-export="badge"
                      />
                      <text
                        x={21}
                        y={H / 2}
                        textAnchor="middle"
                        dominantBaseline="central"
                        data-export="badge-text"
                      >
                        {n.block}
                      </text>
                    </g>
                  )}
                  <text
                    className="ai-mindmap-label"
                    x={labelX}
                    y={firstY}
                    dominantBaseline="central"
                    data-export={isRoot ? 'root-text' : 'node-text'}
                  >
                    {n.lines.map((line, i) => (
                      <tspan key={i} x={labelX} dy={i === 0 ? 0 : 15}>
                        {line}
                      </tspan>
                    ))}
                  </text>
                  {n.hasChildren && (
                    <g
                      className="ai-mindmap-toggle"
                      role="button"
                      tabIndex={0}
                      aria-label={n.collapsed ? labels.expand : labels.collapse}
                      onClick={(e) => {
                        e.stopPropagation()
                        toggleCollapse(n.id)
                      }}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault()
                          e.stopPropagation()
                          toggleCollapse(n.id)
                        }
                      }}
                    >
                      {n.collapsed ? (
                        <>
                          <rect
                            x={W - 34}
                            y={H / 2 - 8}
                            width={28}
                            height={16}
                            rx={8}
                            data-export="toggle"
                          />
                          <text
                            x={W - 20}
                            y={H / 2}
                            textAnchor="middle"
                            dominantBaseline="central"
                            data-export="toggle-text"
                          >
                            {`+${n.descendants}`}
                          </text>
                        </>
                      ) : (
                        <>
                          <circle cx={W - 15} cy={H / 2} r={7} data-export="toggle" />
                          <text
                            x={W - 15}
                            y={H / 2}
                            textAnchor="middle"
                            dominantBaseline="central"
                            data-export="toggle-text"
                          >
                            −
                          </text>
                        </>
                      )}
                    </g>
                  )}
                </g>
              )
            })}
          </svg>
        </div>
      </div>
    </div>
  )
}
