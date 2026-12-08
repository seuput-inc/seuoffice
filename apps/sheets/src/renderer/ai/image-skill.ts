import {
  attachedImageNote,
  formatImageSearchResult,
  param,
  type AgentSkill,
  type AgentToolDef,
} from '@seuoffice/agent-core'
import { ATTACHMENT_IMAGE_EXTS, type AttachmentMeta } from '../../shared/desktop-api'
import { t } from '../i18n/locale'

/**
 * Image acquisition AgentSkill: image_search (shared main-process channel, same
 * source as docs/slides) and generate_image (sheets-owned channel).
 * Both return a URL; placement happens through the normal propose_operations
 * add_image path, which downloads the URL in the main process on apply.
 */

const PLACEMENT_PROMPT = `- To place an image on a sheet, pass the URL to propose_operations {op:"add_image", sheetId, path:"<https url>", anchorCell} — field details in guide charts. The image anchors at that cell and is written into the file on save (imported xlsx only).
- To place an image the user attached to this chat, use {op:"add_image", sheetId, attachment:"<exact file name>", anchorCell} — no path; the app reads the attached file itself. Only pictures the user attached can be named.
- Only insert images the user asked for; data correctness always outranks decoration.`

const IMAGES_SYSTEM_PROMPT = `## Images
- image_search finds real web images (returns direct imageUrl entries); generate_image creates an illustration with AI when no suitable real image exists or the user explicitly wants generated art.
${PLACEMENT_PROMPT}`

const IMAGES_SYSTEM_PROMPT_NO_GEN = `## Images
- image_search finds real web images (returns direct imageUrl entries).
${PLACEMENT_PROMPT}`

const IMAGE_TOOLS: readonly AgentToolDef[] = [
  {
    name: 'image_search',
    description:
      'Search the web for images. Returns a numbered list of direct imageUrl entries with pixel sizes; ' +
      'pick one and insert it with propose_operations add_image (path = the URL). An image the user attached to this chat goes in with add_image.attachment (exact name) instead.',
    inputSchema: {
      type: 'object',
      properties: {
        query: param.string({ description: 'Image search keywords (English works better)' }),
        maxResults: param.integer({ description: 'Maximum number of results, default 8' }),
      },
      required: ['query'],
    },
  },
  {
    name: 'generate_image',
    description:
      'Generate an image with AI from a text prompt. Returns a URL to insert ' +
      'with propose_operations add_image. Use for illustrations/decorative art; prefer image_search for real-world subjects.',
    inputSchema: {
      type: 'object',
      properties: {
        prompt: param.string({
          description: 'What to draw — subject, style, composition (English works better)',
        }),
        aspectRatio: param.string({
          description: 'Aspect ratio like "1:1", "16:9", "4:3"; default 1:1',
        }),
      },
      required: ['prompt'],
    },
  },
]

const err = (output: string, summary: string) => ({ output, isError: true, summary })

export function createImageSkill(
  imageGen: () => boolean = () => true,
  getAttachments: () => readonly AttachmentMeta[] = () => [],
): AgentSkill {
  const attached = (): string =>
    attachedImageNote(
      getAttachments()
        .filter((attachment) => ATTACHMENT_IMAGE_EXTS.has(attachment.ext))
        .map((attachment) => attachment.name),
      'call add_image with attachment set to the name',
    )
  return {
    id: 'images',
    get systemPrompt() {
      return (imageGen() ? IMAGES_SYSTEM_PROMPT : IMAGES_SYSTEM_PROMPT_NO_GEN) + attached()
    },
    get tools() {
      return imageGen()
        ? [...IMAGE_TOOLS]
        : IMAGE_TOOLS.filter((tool) => tool.name !== 'generate_image')
    },
    executeTool: async (call) => {
      if (call.name === 'image_search') {
        const query = String(call.input.query ?? '').trim()
        if (!query) return err('query must not be empty', t('aiToolImageSearch'))
        const result = await window.desktopApi.imageSearch(
          query,
          Number(call.input.maxResults) || 8,
        )
        if (result.method === 'error') {
          return err(
            `image search failed (service error, not an empty result — you may retry): ${result.error ?? 'unknown error'}`,
            t('aiToolImageSearch'),
          )
        }
        return {
          output: formatImageSearchResult(result),
          mutated: false,
          summary: t('aiToolImageSearchDone', { query, count: result.images.length }),
        }
      }
      if (call.name === 'generate_image') {
        const prompt = String(call.input.prompt ?? '').trim()
        if (!prompt) return err('prompt must not be empty', t('aiToolGenImage'))
        const aspectRatio = String(call.input.aspectRatio ?? '').trim()
        const result = await window.desktopApi.generateImage({
          prompt,
          ...(aspectRatio ? { aspectRatio } : {}),
        })
        if (!result.url) {
          return err(
            `image generation failed: ${result.error ?? 'unknown error'}`,
            t('aiToolGenImage'),
          )
        }
        return {
          output: `Image generated: ${result.url}\nInsert it with propose_operations {op:"add_image", path:"${result.url}", ...}.`,
          mutated: false,
          summary: t('aiToolGenImageDone'),
        }
      }
      return err(`Unknown tool: ${call.name}`, call.name)
    },
  }
}
