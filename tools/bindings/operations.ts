import { spawnSync } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import ts from 'typescript-api'

const require = createRequire(import.meta.url)
const sourcePath = new URL('../../apps/desktop/src/shared/api/generated.ts', import.meta.url)
const outputPath = new URL('../../packages/core/src/operations/catalog.json', import.meta.url)
const metadataPath = new URL('./serde-metadata.json', import.meta.url)
const source = ts.createSourceFile(
  fileURLToPath(sourcePath),
  readFileSync(sourcePath, 'utf8'),
  ts.ScriptTarget.Latest,
  true,
)
const declarations = new Map(
  source.statements.filter(ts.isTypeAliasDeclaration).map((node) => [node.name.text, node.type]),
)

type Schema = {
  [key: string]: unknown
  $ref?: string
  $defs?: Record<string, Schema>
  anyOf?: Schema[]
  type?: string
  properties?: Record<string, Schema>
  required?: string[]
  additionalProperties?: boolean | Schema
}

type SerdeMetadata = {
  optional?: string[]
  tag?: string
  content?: string
  variants?: Record<string, SerdeMetadata>
}

const metadata: Record<string, SerdeMetadata> = JSON.parse(
  readFileSync(process.argv.includes('--metadata-stdin') ? 0 : metadataPath, 'utf8'),
)

function nullable(node: TypeScript.TypeNode): boolean {
  return (
    ts.isUnionTypeNode(node) &&
    node.types.some((item) => ts.isLiteralTypeNode(item) && item.literal.kind === ts.SyntaxKind.NullKeyword)
  )
}

function object(members: TypeScript.NodeArray<TypeScript.TypeElement>, context?: SerdeMetadata): Schema {
  const properties: Record<string, Schema> = {}
  const required: string[] = []
  let fieldContext = context
  let contentContext: SerdeMetadata | undefined
  if (context?.tag && context.variants) {
    const tag = members.find(
      (member) => ts.isPropertySignature(member) && member.name.getText(source).replaceAll('"', '') === context.tag,
    )
    if (
      tag &&
      ts.isPropertySignature(tag) &&
      tag.type &&
      ts.isLiteralTypeNode(tag.type) &&
      ts.isStringLiteral(tag.type.literal)
    ) {
      const variant = context.variants[tag.type.literal.text]
      if (context.content) contentContext = variant
      else fieldContext = variant
    }
  }
  for (const member of members) {
    if (!ts.isPropertySignature(member) || !member.type || !member.name) {
      throw new Error(`Unsupported object member: ${member.getText(source)}`)
    }
    const name = ts.isIdentifier(member.name) || ts.isStringLiteral(member.name) ? member.name.text : undefined
    if (name === undefined) throw new Error(`Unsupported property: ${member.name.getText(source)}`)
    properties[name] = schema(member.type, name === context?.content ? contentContext : undefined)
    // Rust Option<T> accepts an absent field as well as explicit null. ts-rs uses
    // a nullable property for this, so the command schema permits both forms.
    if (!member.questionToken && !nullable(member.type) && !fieldContext?.optional?.includes(name)) required.push(name)
  }
  return { type: 'object', properties, required, additionalProperties: false }
}

function schema(node: TypeScript.TypeNode, context?: SerdeMetadata): Schema {
  switch (node.kind) {
    case ts.SyntaxKind.StringKeyword:
      return { type: 'string' }
    case ts.SyntaxKind.NumberKeyword:
      return { type: 'number' }
    case ts.SyntaxKind.BooleanKeyword:
      return { type: 'boolean' }
    case ts.SyntaxKind.UnknownKeyword:
      return {}
  }
  if (ts.isParenthesizedTypeNode(node)) return schema(node.type, context)
  if (ts.isLiteralTypeNode(node)) {
    if (node.literal.kind === ts.SyntaxKind.NullKeyword) return { type: 'null' }
    if (ts.isStringLiteral(node.literal)) return { type: 'string', const: node.literal.text }
    if (ts.isNumericLiteral(node.literal)) return { type: 'number', const: Number(node.literal.text) }
    if (node.literal.kind === ts.SyntaxKind.TrueKeyword) return { type: 'boolean', const: true }
    if (node.literal.kind === ts.SyntaxKind.FalseKeyword) return { type: 'boolean', const: false }
  }
  if (ts.isUnionTypeNode(node)) return { anyOf: node.types.map((item) => schema(item, context)) }
  if (ts.isTypeLiteralNode(node)) return object(node.members, context)
  if (ts.isArrayTypeNode(node)) return { type: 'array', items: schema(node.elementType) }
  if (ts.isTypeReferenceNode(node)) {
    const name = node.typeName.getText(source)
    if (name === 'Array' && node.typeArguments?.length === 1) {
      return { type: 'array', items: schema(node.typeArguments[0]) }
    }
    if (name === 'Record' && node.typeArguments?.length === 2) {
      return mapSchema(node.typeArguments[0], node.typeArguments[1], false)
    }
    if (!declarations.has(name)) throw new Error(`Unresolved type: ${name}`)
    return { $ref: `#/$defs/${name}` }
  }
  if (ts.isMappedTypeNode(node) && node.typeParameter.constraint && node.type) {
    return mapSchema(node.typeParameter.constraint, node.type, Boolean(node.questionToken))
  }
  throw new Error(`Unsupported type ${ts.SyntaxKind[node.kind]}: ${node.getText(source)}`)
}

function mapSchema(key: TypeScript.TypeNode, value: TypeScript.TypeNode, optional: boolean): Schema {
  if (ts.isTypeReferenceNode(key)) {
    const declaration = declarations.get(key.typeName.getText(source))
    if (!declaration) throw new Error(`Unresolved map key: ${key.getText(source)}`)
    return mapSchema(declaration, value, optional)
  }
  if (key.kind === ts.SyntaxKind.StringKeyword) return { type: 'object', additionalProperties: schema(value) }
  const names = ts.isUnionTypeNode(key) ? key.types : [key]
  if (!names.every((name) => ts.isLiteralTypeNode(name) && ts.isStringLiteral(name.literal))) {
    throw new Error(`Unsupported map keys: ${key.getText(source)}`)
  }
  const keys = names.map((name) => ((name as TypeScript.LiteralTypeNode).literal as TypeScript.StringLiteral).text)
  return {
    type: 'object',
    properties: Object.fromEntries(keys.map((name) => [name, schema(value)])),
    required: optional ? [] : keys,
    additionalProperties: false,
  }
}

function standalone(node: TypeScript.TypeNode | undefined, context?: SerdeMetadata): Schema {
  let root = node
    ? schema(node, context)
    : { type: 'object', properties: {}, required: [], additionalProperties: false }
  if (root.$ref) {
    const name = root.$ref.slice('#/$defs/'.length)
    root = schema(declarations.get(name) as TypeScript.TypeNode, metadata[name])
  }
  if (root.type !== 'object') throw new Error('Command arguments must be an object')
  const definitions: Record<string, Schema> = {}
  function collect(value: unknown): void {
    if (Array.isArray(value)) {
      value.forEach(collect)
    } else if (value && typeof value === 'object') {
      const ref = (value as Schema).$ref
      if (ref) {
        const name = ref.slice('#/$defs/'.length)
        if (!Object.hasOwn(definitions, name)) {
          definitions[name] = schema(declarations.get(name) as TypeScript.TypeNode, metadata[name])
          collect(definitions[name])
        }
      }
      Object.values(value).forEach(collect)
    }
  }
  collect(root)
  if (Object.keys(definitions).length) {
    root.$defs = Object.fromEntries(Object.entries(definitions).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
  }
  return root
}

// Reads are deliberately explicit. Preview creation, discovery/cache updates,
// network reconciliation and scheduler ticks remain actions, even if their
// names resemble queries. Newly added commands default to actions.
const readOnly = new Set([
  'telegram_status',
  'telegram_history',
  'media_episode_groups',
  'media_episode_group',
  'douban_comments',
  'storage_roots',
  'storage_usage',
  'find_tmdb_identity',
  'community_subscriptions',
  'community_subscription_draft',
  'system_summary',
  'system_activity',
  'system_processes',
  'storage_connections',
  'storage_list',
  'storage_remote_list',
  'download_storage_remote_file',
  'preview_storage_delete',
  'preview_storage_transfer',
  'review_storage_organization',
  'recommend_storage_episode_pattern',
  'intake_sources',
  'intake_entries',
  'intake_entry',
  'music_processing_policy',
  'music_processing_tasks',
  'music_processing_task',
  'music_server_presence',
  'music_server_album_status',
  'music_server_recording_presence',
  'music_server_recording_status',
  'music_recording_subscriptions',
  'music_recording_subscription_progress',
  'music_recording_subscription_progresses',
  'music_recording_subscription_runs',
  'music_recording_subscription_history',
  'music_subscriptions',
  'music_subscription_progress',
  'music_subscription_runs',
  'music_subscription_history',
  'music_recording_acquisitions',
  'music_acquisitions',
  'music_album_coverage',
  'music_download_source',
  'music_tagging_destinations',
  'music_tagging_plans',
  'music_tagging_plan',
  'music_organization_plans',
  'music_organization_plan',
  'music_recognition',
  'music_batch_recognition',
  'music_batch_recognitions',
  'music_library',
  'site_statistics',
  'site_statistics_policy',
  'source_directories',
  'torrent_settings_history',
  'media_server_connections',
  'server_library_status_on',
  'downloader_connections',
  'database_backup_state',
  'database_backups',
  'cookiecloud',
  'mcp_clients',
  'mcp_client_tools',
  'model_providers',
  'agent_sessions',
  'agent_session',
  'mcp_state',
  'service_tool_history',
  'service_tools',
  'classification_library',
  'library_classification_plans',
  'library_classification_history',
  'get_settings',
  'secret_status',
  'release_rule_library',
  'sites',
  'download_removals',
  'download_history',
  'dashboard',
  'jobs',
  'subscriptions',
  'subscription_order',
  'export_subscriptions',
  'subscription_progress',
  'subscription_files',
  'subscription_activity',
  'subscription_search_log',
  'subscription_search_batches',
  'subscription_calendar',
  'subscription_history',
  'acquisitions',
  'rss_feeds',
  'recognize',
  'postprocess_tasks',
  'postprocess_detail',
  'library',
  'library_inventory',
  'remote_library_inventory',
  'remote_library_watch',
  'nfo_import_plans',
  'nfo_import_history',
  'library_match_plans',
  'library_match_history',
  'scrape_plans',
  'scrape_history',
  'scrape_batches',
  'scrape_batch_history',
  'server_library_status',
  'server_library_items',
  'server_media_availability',
  'server_media_playback_link',
  'server_media_artwork',
  'server_continue_watching',
  'server_recently_added',
  'server_playback_for_user',
  'server_media_counts',
  'organization_history',
  'organization_history_sources',
  'downloader_statistics',
  'server_media_counts',
  'notifications',
  'notification_channels',
  'notification_deliveries',
  'webhooks',
  'media_server_callbacks',
  'media_server_callback_receipts',
  'webhook_receipts',
  'workflows',
  'export_workflows',
  'community_workflows',
  'workflow_runs',
  'workflow_run',
  'workflow_runtime',
  'plugins',
  'plugin_catalog',
  'plugin_event_history',
  'plugin_configuration',
])

// Never expose access escalation or raw credential writes through an agent's
// tools. These remain available through the locally authenticated CLI and GUI.
const localOnly = new Set([
  'save_telegram_config',
  'test_telegram_connection',
  'save_intake_source',
  'delete_intake_source',
  'rotate_mcp_token',
  'save_mcp_config',
  'export_profile',
  'preview_profile_import',
  'import_profile',
  'set_secret',
  'save_settings',
  'save_storage_connection',
  'begin_alipan_authorization',
  'poll_alipan_authorization',
  'begin_u115_authorization',
  'begin_u115_browser_authorization',
  'poll_u115_authorization',
  'delete_storage_connection',
  'test_storage_connection',
  'reset_plugin_configuration',
  'save_plugin_ui',
  'save_cookiecloud',
  'save_site',
  'save_site_cookie',
  'save_rss_feed',
  'save_mcp_client',
  'save_model_provider',
  'save_notification_channel',
  'save_webhook',
  'save_media_server_callbacks',
  'rotate_media_server_callback_token',
  'rotate_webhook_token',
  'delete_webhook',
  'save_downloader_connection',
  'save_media_server_connection',
  'service_tools',
  'call_service_tool',
  'test_mcp_server',
  'create_agent_session',
  'set_agent_provider',
  'send_agent_message',
  'transcribe_agent_audio',
  'speak_agent_message',
  'review_agent_tool',
])

const request = declarations.get('CommandRequest')
const results = declarations.get('CommandResults')
if (!request || !ts.isUnionTypeNode(request) || !results || !ts.isTypeLiteralNode(results)) {
  throw new Error('Missing typed CommandRequest/CommandResults boundary')
}
const resultNames = new Set(
  results.members.map((member) => {
    if (!member.name) throw new Error('Unnamed command result')
    return member.name.getText(source)
  }),
)
const catalog = request.types
  .map((node) => {
    if (!ts.isTypeLiteralNode(node)) throw new Error('Command variant must be an object')
    const members = node.members.filter(ts.isPropertySignature)
    const tag = members.find((member) => member.name.getText(source).replaceAll('"', '') === 'type')?.type
    const args = members.find((member) => member.name.getText(source).replaceAll('"', '') === 'args')?.type
    if (!tag || !ts.isLiteralTypeNode(tag) || !ts.isStringLiteral(tag.literal)) {
      throw new Error('Command variant must have a literal type')
    }
    const name = tag.literal.text
    if (!resultNames.delete(name)) throw new Error(`Missing or duplicate result for ${name}`)
    return {
      name,
      description: `${name[0].toUpperCase()}${name.slice(1).replaceAll('_', ' ')}.`,
      input_schema: standalone(args, metadata.CommandRequest?.variants?.[name]),
      read_only: readOnly.has(name),
      mcp_exposed: !localOnly.has(name),
      has_args: args !== undefined,
    }
  })
  .sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
if (resultNames.size) throw new Error(`Command results without requests: ${[...resultNames].join(', ')}`)
for (const name of [...readOnly, ...localOnly]) {
  if (!catalog.some((operation) => operation.name === name)) throw new Error(`Stale operation metadata: ${name}`)
}
// Use the workspace formatter so regeneration and pnpm format are identical.
function formatJson(value: unknown, path: URL): string {
  const formatted = spawnSync(
    process.execPath,
    [require.resolve('@biomejs/biome/bin/biome'), 'format', '--stdin-file-path', fileURLToPath(path)],
    {
      input: `${JSON.stringify(value, null, 2)}\n`,
      encoding: 'utf8',
      maxBuffer: 4 * 1024 * 1024,
      cwd: fileURLToPath(new URL('../../', import.meta.url)),
    },
  )
  if (formatted.status !== 0) throw new Error(formatted.stderr || 'Could not format generated operation schemas')
  return formatted.stdout
}
const generatedMetadata = formatJson(metadata, metadataPath)
if (readFileSync(metadataPath, 'utf8') !== generatedMetadata) {
  if (process.argv.includes('--check')) throw new Error('Serde metadata is stale. Run pnpm bindings.')
  writeFileSync(metadataPath, generatedMetadata)
}
const generated = formatJson(catalog, outputPath)
const current = readFileSync(outputPath, 'utf8')
if (current !== generated) {
  if (process.argv.includes('--check'))
    throw new Error('Operation schemas are stale. Run node tools/bindings/operations.ts.')
  writeFileSync(outputPath, generated)
}
process.stdout.write(
  `Operation schemas: ${catalog.length} commands (${catalog.filter((item) => item.mcp_exposed).length} MCP tools).\n`,
)
