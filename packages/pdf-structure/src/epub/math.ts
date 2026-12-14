/** LaTeX → MathML through KaTeX (spec §5); failures keep the LaTeX as code. */
import katex from 'katex'
import { escapeAttr, xmlClean } from './xml'

const KATEX_WRAPPER = /^<span class="katex">(<math[\s\S]*<\/math>)<\/span>$/

/**
 * MathML for a formula, or null when KaTeX cannot parse it. `trust` stays
 * off (no \href / \includegraphics / \html*), so the output is plain MathML.
 * The LaTeX source rides along as `alttext` for reading systems without MathML.
 */
export function latexToMathMl(latex: string, display: boolean): string | null {
  try {
    const html = katex.renderToString(xmlClean(latex), {
      output: 'mathml',
      throwOnError: true,
      displayMode: display,
      strict: 'ignore',
    })
    const math = KATEX_WRAPPER.exec(html)?.[1] ?? html
    return math.replace(/^<math /, `<math alttext="${escapeAttr(latex)}" `)
  } catch {
    return null
  }
}
