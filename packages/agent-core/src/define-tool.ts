/**
 * Typed tool builder (`defineTool`) and skill composer (`createToolSkill`) that
 * couple each tool's JSON Schema definition directly to its TypeScript handler
 * arguments, abort guard, validation, and error wrapping.
 */
import {
  TOOL_ABORTED_OUTPUT,
  coerceArgumentFields,
  invalidArgumentFields,
  missingRequiredFields,
} from './loop'
import type { AgentSkill } from './skill'
import type { AgentToolCall, AgentToolDef, ToolDisplay, ToolExecution } from './types'

export interface ParamBase {
  readonly description?: string
  /** When true, omitted from JSON Schema `required` and typed as optional. */
  readonly optional?: boolean
  /** When true, emits `nullable: true` and widens the inferred TS type with `| null`. */
  readonly nullable?: boolean
}

export interface StringParamSchema extends ParamBase {
  readonly type: 'string'
  readonly minLength?: number
  readonly maxLength?: number
  readonly default?: string
}

export interface NumberParamSchema extends ParamBase {
  readonly type: 'number' | 'integer'
  readonly minimum?: number
  readonly maximum?: number
  readonly exclusiveMinimum?: boolean
  readonly exclusiveMaximum?: boolean
  readonly default?: number
}

export interface BooleanParamSchema extends ParamBase {
  readonly type: 'boolean'
  readonly default?: boolean
}

export interface EnumParamSchema<
  TValues extends readonly (string | number | boolean | null)[] = readonly (
    string | number | boolean | null
  )[],
> extends ParamBase {
  readonly type: 'string' | 'number' | 'integer'
  readonly enum: TValues
  readonly default?: TValues[number]
}

export interface ArrayParamSchema<TItem extends ParamSchema = ParamSchema> extends ParamBase {
  readonly type: 'array'
  readonly items: TItem
  readonly minItems?: number
  readonly maxItems?: number
}

export interface ObjectParamSchema<
  TProps extends Record<string, ParamSchema> = Record<string, ParamSchema>,
> extends ParamBase {
  readonly type: 'object'
  readonly properties: TProps
}

export interface RawParamSchema extends ParamBase {
  /** Escape hatch for pre-built or polymorphic JSON Schema subtrees. */
  readonly rawSchema: Record<string, unknown>
}

export type ParamSchema =
  | EnumParamSchema
  | StringParamSchema
  | NumberParamSchema
  | BooleanParamSchema
  | ArrayParamSchema
  | ObjectParamSchema
  | RawParamSchema

type InferCoreParam<S extends ParamSchema> =
  S extends EnumParamSchema<infer V>
    ? V[number]
    : S extends StringParamSchema
      ? string
      : S extends NumberParamSchema
        ? number
        : S extends BooleanParamSchema
          ? boolean
          : S extends ArrayParamSchema<infer Item>
            ? InferParamValue<Item>[]
            : S extends ObjectParamSchema<infer Props>
              ? InferParams<Props>
              : unknown

export type InferParamValue<S extends ParamSchema> = S extends { readonly nullable: true }
  ? InferCoreParam<S> | null
  : InferCoreParam<S>

type RequiredParamKeys<T extends Record<string, ParamSchema>> = {
  [K in keyof T]: T[K] extends { readonly optional: true } ? never : K
}[keyof T]

type OptionalParamKeys<T extends Record<string, ParamSchema>> = {
  [K in keyof T]: T[K] extends { readonly optional: true } ? K : never
}[keyof T]

/** Exact compile-time argument map inferred from a `params` schema record. */
export type InferParams<T extends Record<string, ParamSchema>> = {
  [K in RequiredParamKeys<T>]: InferParamValue<T[K]>
} & {
  [K in OptionalParamKeys<T>]?: InferParamValue<T[K]>
}

/** Concise typed parameter schema constructors. */
export const param = {
  string<const TOpts extends Omit<StringParamSchema, 'type'> = Record<never, never>>(
    opts?: TOpts,
  ): { readonly type: 'string' } & TOpts {
    return { type: 'string', ...opts } as { readonly type: 'string' } & TOpts
  },
  number<const TOpts extends Omit<NumberParamSchema, 'type'> = Record<never, never>>(
    opts?: TOpts,
  ): { readonly type: 'number' } & TOpts {
    return { type: 'number', ...opts } as { readonly type: 'number' } & TOpts
  },
  integer<const TOpts extends Omit<NumberParamSchema, 'type'> = Record<never, never>>(
    opts?: TOpts,
  ): { readonly type: 'integer' } & TOpts {
    return { type: 'integer', ...opts } as { readonly type: 'integer' } & TOpts
  },
  boolean<const TOpts extends Omit<BooleanParamSchema, 'type'> = Record<never, never>>(
    opts?: TOpts,
  ): { readonly type: 'boolean' } & TOpts {
    return { type: 'boolean', ...opts } as { readonly type: 'boolean' } & TOpts
  },
  enum<
    const TValues extends readonly (string | number | boolean | null)[],
    const TOpts extends Omit<EnumParamSchema<TValues>, 'type' | 'enum'> & {
      readonly type?: 'string' | 'number' | 'integer'
    } = Record<never, never>,
  >(
    values: TValues,
    opts?: TOpts,
  ): { readonly type: 'string' | 'number' | 'integer'; readonly enum: TValues } & TOpts {
    const inferredType = opts?.type ?? (typeof values[0] === 'number' ? 'number' : 'string')
    return { type: inferredType, enum: values, ...opts } as {
      readonly type: 'string' | 'number' | 'integer'
      readonly enum: TValues
    } & TOpts
  },
  array<
    const TItem extends ParamSchema,
    const TOpts extends Omit<ArrayParamSchema<TItem>, 'type' | 'items'> = Record<never, never>,
  >(items: TItem, opts?: TOpts): { readonly type: 'array'; readonly items: TItem } & TOpts {
    return { type: 'array', items, ...opts } as {
      readonly type: 'array'
      readonly items: TItem
    } & TOpts
  },
  object<
    const TProps extends Record<string, ParamSchema>,
    const TOpts extends Omit<ObjectParamSchema<TProps>, 'type' | 'properties'> = Record<
      never,
      never
    >,
  >(
    properties: TProps,
    opts?: TOpts,
  ): { readonly type: 'object'; readonly properties: TProps } & TOpts {
    return { type: 'object', properties, ...opts } as {
      readonly type: 'object'
      readonly properties: TProps
    } & TOpts
  },
  raw<const TOpts extends ParamBase = Record<never, never>>(
    rawSchema: Record<string, unknown>,
    opts?: TOpts,
  ): { readonly rawSchema: Record<string, unknown> } & TOpts {
    return { rawSchema, ...opts } as { readonly rawSchema: Record<string, unknown> } & TOpts
  },
}

function toJsonSchema(schema: ParamSchema): Record<string, unknown> {
  if ('rawSchema' in schema) {
    const out: Record<string, unknown> = { ...schema.rawSchema }
    if (schema.description !== undefined && out.description === undefined) {
      out.description = schema.description
    }
    if (schema.nullable) out.nullable = true
    return out
  }

  const out: Record<string, unknown> = { type: schema.type }
  if (schema.description !== undefined) out.description = schema.description
  if (schema.nullable) out.nullable = true

  if ('enum' in schema) {
    out.enum = [...schema.enum]
    if (schema.default !== undefined) out.default = schema.default
  } else if (schema.type === 'string') {
    if (schema.minLength !== undefined) out.minLength = schema.minLength
    if (schema.maxLength !== undefined) out.maxLength = schema.maxLength
    if (schema.default !== undefined) out.default = schema.default
  } else if (schema.type === 'number' || schema.type === 'integer') {
    if (schema.minimum !== undefined) out.minimum = schema.minimum
    if (schema.maximum !== undefined) out.maximum = schema.maximum
    if (schema.exclusiveMinimum !== undefined) out.exclusiveMinimum = schema.exclusiveMinimum
    if (schema.exclusiveMaximum !== undefined) out.exclusiveMaximum = schema.exclusiveMaximum
    if (schema.default !== undefined) out.default = schema.default
  } else if (schema.type === 'boolean') {
    if (schema.default !== undefined) out.default = schema.default
  } else if (schema.type === 'array') {
    out.items = toJsonSchema(schema.items)
    if (schema.minItems !== undefined) out.minItems = schema.minItems
    if (schema.maxItems !== undefined) out.maxItems = schema.maxItems
  } else if (schema.type === 'object') {
    const properties: Record<string, unknown> = {}
    const required: string[] = []
    for (const [key, prop] of Object.entries(schema.properties)) {
      properties[key] = toJsonSchema(prop)
      if (!prop.optional) required.push(key)
    }
    out.properties = properties
    if (required.length > 0) out.required = required
  }

  return out
}

function buildInputSchema(params: Record<string, ParamSchema>): Record<string, unknown> {
  const properties: Record<string, unknown> = {}
  const required: string[] = []
  for (const [key, spec] of Object.entries(params)) {
    properties[key] = toJsonSchema(spec)
    if (!spec.optional) required.push(key)
  }
  return required.length > 0
    ? { type: 'object', properties, required }
    : { type: 'object', properties }
}

function applyDefaults(
  params: Record<string, ParamSchema>,
  input: Record<string, unknown>,
): Record<string, unknown> {
  const out: Record<string, unknown> = { ...input }
  for (const [key, spec] of Object.entries(params)) {
    if (out[key] === undefined && 'default' in spec && spec.default !== undefined) {
      out[key] = spec.default
    }
  }
  return out
}

export interface ToolContext {
  readonly call: AgentToolCall
  readonly signal?: AbortSignal | undefined
  /** Return a structured error result with automatic summary fallback. */
  fail(message: string, summary?: string): ToolExecution
  /** Return a structured success result with automatic summary fallback. */
  ok(
    output: string,
    opts?: { summary?: string; mutated?: boolean; display?: ToolDisplay },
  ): ToolExecution
}

export interface DefineToolConfig<TParams extends Record<string, ParamSchema>> {
  readonly name: string
  readonly description: string
  readonly params?: TParams
  /** Optional dynamic capability predicate; when false, excluded from `skill.tools`. */
  readonly enabled?: () => boolean
  /** Default human-readable summary used on ok/fail/abort/throw. */
  readonly summary?: string | ((args: InferParams<TParams>) => string)
  /** Optional custom validation run after JSON Schema checks; return error text to fail. */
  readonly validate?: (args: InferParams<TParams>) => string | null | undefined
  execute(args: InferParams<TParams>, ctx: ToolContext): ToolExecution | Promise<ToolExecution>
}

export interface DefinedTool<
  _TParams extends Record<string, ParamSchema> = Record<string, ParamSchema>,
> {
  readonly name: string
  readonly def: AgentToolDef
  isEnabled(): boolean
  run(call: AgentToolCall, signal?: AbortSignal): Promise<ToolExecution> | ToolExecution
}

/**
 * Define a single typed agent tool whose JSON Schema (`def`) and runtime
 * execution (`run`) share one source of truth.
 */
export function defineTool<
  const TParams extends Record<string, ParamSchema> = Record<string, never>,
>(config: DefineToolConfig<TParams>): DefinedTool<TParams> {
  const params = (config.params ?? {}) as Record<string, ParamSchema>
  const def: AgentToolDef = {
    name: config.name,
    description: config.description,
    inputSchema: buildInputSchema(params),
  }

  const resolveSummary = (args: InferParams<TParams>): string => {
    if (typeof config.summary === 'function') {
      try {
        return config.summary(args)
      } catch {
        return config.name
      }
    }
    return config.summary ?? config.name
  }

  return {
    name: config.name,
    def,
    isEnabled: () => (config.enabled ? config.enabled() : true),
    run(call, signal) {
      const coerced = coerceArgumentFields(def, call.input ?? {})
      const rawArgs = applyDefaults(params, coerced) as InferParams<TParams>
      const defaultSummary = resolveSummary(rawArgs)

      if (signal?.aborted) {
        return { output: TOOL_ABORTED_OUTPUT, isError: true, summary: defaultSummary }
      }

      const missing = missingRequiredFields(def, rawArgs as Record<string, unknown>)
      if (missing.length > 0) {
        return {
          output: `Missing required parameter(s): ${missing.join(', ')}`,
          isError: true,
          summary: defaultSummary,
        }
      }

      const invalid = invalidArgumentFields(def, rawArgs as Record<string, unknown>)
      if (invalid.length > 0) {
        return {
          output: `Invalid parameter(s): ${invalid.join('; ')}`,
          isError: true,
          summary: defaultSummary,
        }
      }

      if (config.validate) {
        const validationError = config.validate(rawArgs)
        if (validationError) {
          return { output: validationError, isError: true, summary: defaultSummary }
        }
      }

      const ctx: ToolContext = {
        call,
        signal,
        fail: (message, summary) => ({
          output: message,
          isError: true,
          mutated: false,
          summary: summary ?? defaultSummary,
        }),
        ok: (output, opts) => ({
          output,
          summary: opts?.summary ?? defaultSummary,
          ...(opts?.mutated !== undefined ? { mutated: opts.mutated } : {}),
          ...(opts?.display !== undefined ? { display: opts.display } : {}),
        }),
      }

      try {
        const result = config.execute(rawArgs, ctx)
        if (result && typeof (result as Promise<ToolExecution>).then === 'function') {
          return (result as Promise<ToolExecution>).catch((err) => ({
            output: err instanceof Error ? err.message : String(err),
            isError: true,
            summary: defaultSummary,
          }))
        }
        return result
      } catch (err) {
        return {
          output: err instanceof Error ? err.message : String(err),
          isError: true,
          summary: defaultSummary,
        }
      }
    },
  }
}

export interface ToolSkillConfig {
  readonly id: string
  readonly systemPrompt: string | (() => string)
  readonly tools: readonly DefinedTool<any>[]
  readonly buildContext?: () => string
  readonly verifyResponse?: AgentSkill['verifyResponse']
}

/**
 * Assemble an `AgentSkill` from `DefinedTool` entries, with live `tools` and
 * `systemPrompt` getters that reflect each tool's `enabled()` state.
 */
export function createToolSkill(config: ToolSkillConfig): AgentSkill {
  const byName = new Map<string, DefinedTool<any>>()
  for (const tool of config.tools) {
    if (byName.has(tool.name)) throw new Error(`duplicate tool name: ${tool.name}`)
    byName.set(tool.name, tool)
  }

  return {
    id: config.id,
    get systemPrompt(): string {
      return typeof config.systemPrompt === 'function' ? config.systemPrompt() : config.systemPrompt
    },
    get tools(): AgentToolDef[] {
      return config.tools.filter((t) => t.isEnabled()).map((t) => t.def)
    },
    ...(config.buildContext ? { buildContext: config.buildContext } : {}),
    ...(config.verifyResponse ? { verifyResponse: config.verifyResponse } : {}),
    executeTool(call, signal) {
      const tool = byName.get(call.name)
      if (!tool || !tool.isEnabled()) {
        return { output: `Unknown tool: ${call.name}`, isError: true, summary: call.name }
      }
      return tool.run(call, signal)
    },
  }
}
