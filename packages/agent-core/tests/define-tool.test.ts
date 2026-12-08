import { describe, expect, it } from 'vitest'
import { TOOL_ABORTED_OUTPUT, createToolSkill, defineTool, param } from '../src/index'

describe('defineTool & createToolSkill', () => {
  it('generates JSON Schema, applies defaults, validates fields, and passes typed args', async () => {
    const greet = defineTool({
      name: 'greet',
      description: 'Greet a person',
      params: {
        name: param.string({ minLength: 1, description: 'Person name' }),
        times: param.integer({ minimum: 1, maximum: 5, default: 2, optional: true }),
        tone: param.enum(['formal', 'casual'], { optional: true }),
      },
      summary: (args) => `Greet ${args.name}`,
      execute(args, ctx) {
        return ctx.ok(`${args.tone ?? 'neutral'}:${args.name.repeat(args.times ?? 1)}`)
      },
    })

    expect(greet.def).toEqual({
      name: 'greet',
      description: 'Greet a person',
      inputSchema: {
        type: 'object',
        properties: {
          name: { type: 'string', minLength: 1, description: 'Person name' },
          times: { type: 'integer', minimum: 1, maximum: 5, default: 2 },
          tone: { type: 'string', enum: ['formal', 'casual'] },
        },
        required: ['name'],
      },
    })

    const ok = await greet.run({ id: '1', name: 'greet', input: { name: 'Ada' } })
    expect(ok).toEqual({ output: 'neutral:AdaAda', summary: 'Greet Ada' })

    const missing = await greet.run({ id: '2', name: 'greet', input: {} })
    expect(missing.isError).toBe(true)
    expect(missing.output).toContain('name')

    const badEnum = await greet.run({
      id: '3',
      name: 'greet',
      input: { name: 'Ada', tone: 'loud' },
    })
    expect(badEnum.isError).toBe(true)
  })

  it('catches async/sync throws, respects AbortSignal, and honors dynamic enabled()', async () => {
    let available = false
    const dynamicTool = defineTool({
      name: 'dynamic_op',
      description: 'Conditional op',
      enabled: () => available,
      summary: 'Dynamic op',
      async execute() {
        throw new Error('upstream boom')
      },
    })

    const skill = createToolSkill({
      id: 'demo',
      systemPrompt: () => (available ? 'ENABLED' : 'DISABLED'),
      tools: [dynamicTool],
    })

    expect(skill.tools).toEqual([])
    expect(skill.systemPrompt).toBe('DISABLED')
    const unknown = await skill.executeTool({ id: '1', name: 'dynamic_op', input: {} })
    expect(unknown.isError).toBe(true)
    expect(unknown.output).toContain('Unknown tool')

    available = true
    expect(skill.tools.map((t) => t.name)).toEqual(['dynamic_op'])
    expect(skill.systemPrompt).toBe('ENABLED')

    const ac = new AbortController()
    ac.abort()
    const aborted = await skill.executeTool({ id: '2', name: 'dynamic_op', input: {} }, ac.signal)
    expect(aborted).toEqual({
      output: TOOL_ABORTED_OUTPUT,
      isError: true,
      summary: 'Dynamic op',
    })

    const failed = await skill.executeTool({ id: '3', name: 'dynamic_op', input: {} })
    expect(failed).toEqual({
      output: 'upstream boom',
      isError: true,
      summary: 'Dynamic op',
    })
  })
})
