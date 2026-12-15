import { html, type Images } from './binding'

export function makeNodeRuns(
  context: { settings: object; options: object },
  node: unknown,
  images: Images = {},
) {
  return html<unknown[]>(
    'runs',
    { settings: context.settings, options: context.options, node },
    images,
  )
}
export function tabStopsFor(context: { contentDxa: number }, runs: unknown[]) {
  return html<unknown[]>('tabs', { contentDxa: context.contentDxa, runs })
}
