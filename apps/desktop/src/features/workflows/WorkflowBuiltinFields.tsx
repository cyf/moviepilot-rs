import {
  Button,
  Checkbox,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Select,
  Textarea,
} from '@fluentui/react-components'
import type { PluginManifest, StorageListRequest, StorageRoot, WorkflowAction } from '@/shared/api/generated'
import type { Translate } from './WorkflowList'

export const builtinFields = new Set<WorkflowAction['kind']>([
  'notify',
  'wait',
  'invoke_plugin',
  'fetch_rss',
  'scan_storage',
  'scan_storage_changes',
  'organize_storage',
  'scrape_webdav',
])

export function WorkflowBuiltinFields({
  action,
  params,
  plugins,
  roots,
  rootsError,
  sources,
  source,
  targetBound,
  setAction,
  setParams,
  setSource,
  retry,
  t,
}: {
  action: WorkflowAction
  params: string
  plugins: PluginManifest[]
  roots: StorageRoot[]
  rootsError: string
  sources: { id: string; name: string }[]
  source: string
  targetBound: boolean
  setAction: (action: WorkflowAction) => void
  setParams: (value: string) => void
  setSource: (value: string) => void
  retry: () => void
  t: Translate
}) {
  switch (action.kind) {
    case 'notify':
      return (
        <Field className="workflow-builtin-fields" label={t('workflowNotifyText')} required>
          <Textarea
            value={action.message}
            maxLength={4000}
            rows={3}
            onChange={(_, data) => setAction({ ...action, message: data.value })}
          />
        </Field>
      )
    case 'wait':
      return (
        <div className="workflow-node-fields workflow-builtin-fields">
          <Field label={t('workflowWaitSeconds')} required>
            <Input
              type="number"
              min={1}
              max={3600}
              value={Number.isNaN(action.seconds) ? '' : String(action.seconds)}
              onChange={(event) => setAction({ ...action, seconds: event.currentTarget.valueAsNumber })}
            />
          </Field>
        </div>
      )
    case 'invoke_plugin': {
      const capabilities = plugins.find((plugin) => plugin.id === action.plugin_id)?.capabilities ?? []
      return (
        <div className="workflow-node-fields workflow-builtin-fields">
          <Field label={t('workflowPlugin')} required>
            <Select
              value={action.plugin_id}
              onChange={(_, data) => {
                const plugin = plugins.find((plugin) => plugin.id === data.value)
                setAction({ ...action, plugin_id: data.value, method: plugin?.capabilities[0] ?? '' })
              }}
            >
              <option value="" disabled>
                {t('workflowNoPlugins')}
              </option>
              {plugins.map(({ id, name }) => (
                <option value={id} key={id}>
                  {name}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('workflowCapability')} required>
            <Select value={action.method} onChange={(_, data) => setAction({ ...action, method: data.value })}>
              {capabilities.map((value) => (
                <option value={value} key={value}>
                  {value}
                </option>
              ))}
            </Select>
          </Field>
          <Field className="workflow-field-wide" label={t('workflowParams')} hint={t('workflowPluginHint')} required>
            <Textarea rows={4} spellCheck={false} value={params} onChange={(_, data) => setParams(data.value)} />
          </Field>
        </div>
      )
    }
    case 'fetch_rss': {
      const { request } = action
      const edit = (patch: Partial<typeof request>) => setAction({ ...action, request: { ...request, ...patch } })
      return (
        <div className="workflow-builtin-fields">
          <Checkbox
            label={t('workflowRssMatchMedia')}
            checked={action.match_media}
            onChange={(_, data) => setAction({ ...action, match_media: data.checked === true })}
          />
          <details className="workflow-data-editor">
            <summary>{t('workflowRssRequest')}</summary>
            <div className="workflow-node-fields workflow-builtin-fields">
              <Field label={t('workflowRssTimeout')}>
                <Input
                  type="number"
                  min={1}
                  max={120}
                  value={request.timeout_seconds === null ? '' : String(request.timeout_seconds)}
                  onChange={(event) =>
                    edit({
                      timeout_seconds: event.currentTarget.value === '' ? null : event.currentTarget.valueAsNumber,
                    })
                  }
                />
              </Field>
              <Field label={t('workflowRssContentType')}>
                <Input
                  value={request.content_type ?? ''}
                  maxLength={1024}
                  onChange={(_, data) => edit({ content_type: data.value })}
                />
              </Field>
              <Field label={t('workflowRssReferer')}>
                <Input
                  value={request.referer ?? ''}
                  type="url"
                  maxLength={1024}
                  onChange={(_, data) => edit({ referer: data.value })}
                />
              </Field>
              <Field label={t('workflowRssUserAgent')}>
                <Input
                  value={request.user_agent ?? ''}
                  maxLength={1024}
                  onChange={(_, data) => edit({ user_agent: data.value })}
                />
              </Field>
              <Field label={t('workflowRssConnection')}>
                <Select
                  value={request.use_proxy ? 'configured' : request.direct ? 'direct' : 'system'}
                  onChange={(_, data) => {
                    const next = { ...request, direct: data.value === 'direct' }
                    if (data.value === 'configured') next.use_proxy = true
                    else delete next.use_proxy
                    setAction({ ...action, request: next })
                  }}
                >
                  <option value="system">{t('workflowRssSystemProxy')}</option>
                  <option value="direct">{t('workflowRssDirect')}</option>
                  <option value="configured">{t('workflowRssConfiguredProxy')}</option>
                </Select>
              </Field>
            </div>
          </details>
        </div>
      )
    }
    case 'scan_storage':
    case 'scan_storage_changes':
    case 'organize_storage': {
      const organizing = action.kind === 'organize_storage'
      const directory = organizing ? action.target : action.request
      const update = (value: StorageListRequest | null) => {
        if (action.kind === 'organize_storage') setAction({ ...action, target: value })
        else setAction({ ...action, request: value })
      }
      return (
        <fieldset
          disabled={organizing && targetBound}
          className="workflow-node-fields workflow-builtin-fields workflow-control-group"
        >
          {organizing && (
            <Field label={t('workflowOrganizationSource')}>
              <Select value={source} onChange={(_, data) => setSource(data.value)}>
                <option value="">{t('workflowSelectStorageSource')}</option>
                {sources.map(({ id, name }) => (
                  <option key={id} value={`outputs[${JSON.stringify(id)}].files`}>
                    {name || id}
                  </option>
                ))}
              </Select>
            </Field>
          )}
          <Field label={t(organizing ? 'workflowOrganizationRoot' : 'storageRoot')}>
            <Select
              value={directory?.root_id ?? ''}
              onChange={(_, data) =>
                update(data.value ? { root_id: data.value, path: '', show_hidden: organizing } : null)
              }
            >
              <option value="">{t('workflowSelectStorageRoot')}</option>
              {directory && !roots.some((root) => root.id === directory.root_id) && (
                <option value={directory.root_id}>{directory.root_id}</option>
              )}
              {roots.map(({ id, name, path, available }) => (
                <option value={id} disabled={!available} key={id}>
                  {name || path}
                </option>
              ))}
            </Select>
          </Field>
          {directory && (
            <Field label={t(organizing ? 'workflowOrganizationDirectory' : 'storageDirectory')}>
              <Input
                value={directory.path}
                maxLength={2048}
                placeholder={t('storageRemotePathPlaceholder')}
                onChange={(_, data) => update({ ...directory, path: data.value })}
              />
            </Field>
          )}
          {rootsError && (
            <MessageBar className="workflow-field-wide" intent="error" role="alert">
              <MessageBarBody>
                {rootsError}{' '}
                <Button size="small" appearance="subtle" onClick={retry}>
                  {t('browseRetry')}
                </Button>
              </MessageBarBody>
            </MessageBar>
          )}
        </fieldset>
      )
    }
    case 'scrape_webdav':
      return (
        <div className="workflow-builtin-fields">
          <Checkbox
            label={t('workflowWebdavArtwork')}
            checked={action.artwork}
            onChange={(_, data) => setAction({ ...action, artwork: data.checked === true })}
          />
        </div>
      )
    default:
      return null
  }
}
