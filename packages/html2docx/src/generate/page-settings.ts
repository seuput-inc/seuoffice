import { html, type Images } from './binding'

export function parsePageBgColor(color: unknown) {
  return html<string | null>('color', { color })
}
export function addPageBackgroundFloat(
  generator: { images: Images; context: object; pageBackgroundFloat: unknown },
  node: unknown,
) {
  const image = html('background', { node, context: generator.context }, generator.images)
  if (image) generator.pageBackgroundFloat = image
}
