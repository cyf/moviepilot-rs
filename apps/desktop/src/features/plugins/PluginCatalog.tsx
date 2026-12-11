import { Badge, Button, Field, Input, Link, Select, Spinner, Textarea } from '@fluentui/react-components'
import {
  AddRegular,
  AppsRegular,
  DeleteRegular,
  DocumentRegular,
  PauseRegular,
  PlayRegular,
  SettingsRegular,
} from '@fluentui/react-icons'
import { useState } from 'react'
import type { PluginInfo, PluginInstallPreview, PluginManifest, PluginUiView } from '@/shared/api/generated'
import { PluginConfirmation, PluginDialog, PluginError, type Translate } from './PluginDialog'

function Hooks({ manifest, t }: { manifest: PluginManifest; t: Translate }) {
  if (!manifest.events?.length) return null
  return (
    <div className="plugin-hooks">
      <strong>{t('pluginEventHooks')}</strong>
      <ul>
        {manifest.events.map((hook) => (
          <li key={hook.event}>
            {t(`pluginEvent_${hook.event}`)} <span aria-hidden>→</span> <code>{hook.method}</code>
          </li>
        ))}
      </ul>
    </div>
  )
}

export function PluginCatalog({
  plugins,
  source,
  busy,
  desktop,
  error,
  preview,
  chosen,
  method,
  params,
  result,
  homepage,
  localizeError,
  size,
  changeSource,
  changeMethod,
  changeParams,
  contribution,
  configure,
  review,
  closePreview,
  install,
  run,
  closeRunner,
  invoke,
  toggle,
  remove,
  t,
}: {
  plugins: PluginInfo[]
  source: string
  busy: string
  desktop: boolean
  error: string
  preview: PluginInstallPreview | null
  chosen: PluginInfo | null
  method: string
  params: string
  result: string | null
  homepage: (value?: string) => string | null
  localizeError: (code: string) => string
  size: (bytes: number) => string
  changeSource: (value: string) => void
  changeMethod: (value: string) => void
  changeParams: (value: string) => void
  contribution: (plugin: PluginInfo, view: PluginUiView) => void
  configure: (plugin: PluginInfo) => void
  review: () => void
  closePreview: () => void
  install: () => void
  run: (plugin: PluginInfo) => void
  closeRunner: () => void
  invoke: () => void
  toggle: (plugin: PluginInfo) => void
  remove: (plugin: PluginInfo) => void
  t: Translate
}) {
  const [removing, setRemoving] = useState<PluginInfo | null>(null)
  const methods = chosen?.manifest?.capabilities ?? []
  return (
    <div className="fluent-plugin-catalog">
      <form
        className="plugin-import"
        onSubmit={(event) => {
          event.preventDefault()
          review()
        }}
      >
        <Field label={t('pluginPackagePath')}>
          <Input
            value={source}
            required
            placeholder={t('pluginPackagePlaceholder')}
            onChange={(_, { value }) => changeSource(value)}
          />
        </Field>
        <Button type="submit" appearance="primary" icon={<AddRegular />} disabled={!!busy || !desktop}>
          {t('pluginReviewPackage')}
        </Button>
      </form>
      {busy === 'preview' && <Spinner size="tiny" label={t('loading')} />}
      {error && !preview && !chosen && <PluginError text={error} />}
      {!plugins.length && <p className="plugin-secondary">{t('noPlugins')}</p>}
      {!!plugins.length && (
        <div className="plugin-list">
          {plugins.map((plugin) => {
            const { manifest } = plugin
            const python = manifest?.runtime?.kind === 'python'
            const metadata = manifest?.metadata
            const url = homepage(metadata?.homepage)
            const unavailable = !!busy || !!plugin.error_code
            return (
              <article key={plugin.id} className="plugin-card">
                <div className="plugin-row-heading">
                  <h3>{manifest?.name ?? plugin.id}</h3>
                  <Badge appearance="outline">{t(plugin.enabled ? 'pluginEnabled' : 'pluginDisabled')}</Badge>
                </div>
                {manifest && (
                  <p className="plugin-secondary">
                    v{manifest.version} · {t('sdk')} {manifest.sdk_version} ·{' '}
                    {t(python ? 'pluginRuntimePython' : 'pluginRuntimeNative')}
                  </p>
                )}
                {metadata?.description && <p>{metadata.description}</p>}
                {(metadata?.author || metadata?.license || url) && (
                  <div className="plugin-inline plugin-secondary">
                    {metadata?.author && (
                      <span>
                        {t('pluginAuthor')} · {metadata.author}
                      </span>
                    )}
                    {metadata?.license && (
                      <span>
                        {t('pluginLicense')} · {metadata.license}
                      </span>
                    )}
                    {url && (
                      <Link href={url} target="_blank" rel="noopener noreferrer">
                        {t('pluginHomepage')}
                      </Link>
                    )}
                  </div>
                )}
                {manifest && (
                  <p className="plugin-secondary">
                    <code>{plugin.id}</code>
                  </p>
                )}
                {plugin.error_code && <p role="status">{localizeError(plugin.error_code)}</p>}
                {!!manifest?.capabilities.length && (
                  <div className="plugin-inline">
                    {manifest.capabilities.map((capability) => (
                      <code key={capability}>{capability}</code>
                    ))}
                  </div>
                )}
                {manifest && <Hooks manifest={manifest} t={t} />}
                <div className="plugin-inline">
                  {(!!manifest?.configuration?.length || (python && !!manifest?.contributions?.form)) && (
                    <Button
                      size="small"
                      icon={<SettingsRegular />}
                      disabled={unavailable || (python && !plugin.enabled)}
                      onClick={() => configure(plugin)}
                    >
                      {t('pluginSettings')}
                    </Button>
                  )}
                  {python && !!manifest?.contributions?.page && (
                    <Button
                      size="small"
                      icon={<DocumentRegular />}
                      disabled={unavailable || !plugin.enabled}
                      onClick={() => contribution(plugin, 'page')}
                    >
                      {t('pluginPage')}
                    </Button>
                  )}
                  {python && !!manifest?.contributions?.dashboard && (
                    <Button
                      size="small"
                      icon={<AppsRegular />}
                      disabled={unavailable || !plugin.enabled}
                      onClick={() => contribution(plugin, 'dashboard')}
                    >
                      {t('pluginDashboard')}
                    </Button>
                  )}
                  <Button
                    size="small"
                    icon={<PlayRegular />}
                    disabled={unavailable || !plugin.enabled || (!manifest?.capabilities.length && !python)}
                    onClick={() => run(plugin)}
                  >
                    {t('pluginRun')}
                  </Button>
                  <Button
                    size="small"
                    icon={plugin.enabled ? <PauseRegular /> : <PlayRegular />}
                    disabled={!!busy || (!plugin.enabled && !!plugin.error_code)}
                    onClick={() => toggle(plugin)}
                  >
                    {t(plugin.enabled ? 'pluginDisable' : 'pluginEnable')}
                  </Button>
                  <Button
                    size="small"
                    appearance="subtle"
                    icon={<DeleteRegular />}
                    disabled={!!busy}
                    onClick={() => setRemoving(plugin)}
                  >
                    {t('remove')}
                  </Button>
                </div>
              </article>
            )
          })}
        </div>
      )}
      {preview && (
        <PluginDialog
          open
          title={t('pluginReviewTitle')}
          busy={!!busy}
          close={closePreview}
          t={t}
          actions={
            <>
              <Button disabled={!!busy} onClick={closePreview}>
                {t('cancel')}
              </Button>
              <Button appearance="primary" disabled={!!busy} onClick={install}>
                {t(preview?.replacing ? 'pluginUpdate' : 'pluginInstall')}
              </Button>
            </>
          }
        >
          {preview && (
            <>
              <h3>
                {preview.manifest.name} · v{preview.manifest.version}
              </h3>
              <p className="plugin-secondary">
                {preview.manifest.id} · {t('sdk')} {preview.manifest.sdk_version}
              </p>
              <p>
                {preview.replacing
                  ? t('pluginUpdateHint', { version: preview.installed_version ?? t('emptyValue') })
                  : t('pluginNewHint')}
              </p>
              <p>{t('pluginPackageSize', { files: preview.files, size: size(preview.bytes) })}</p>
              <p className="plugin-secondary">
                SHA-256: <code>{preview.sha256}</code>
              </p>
              {!!preview.manifest.capabilities.length && (
                <>
                  <h3>{t('capabilities')}</h3>
                  <div className="plugin-inline">
                    {preview.manifest.capabilities.map((capability) => (
                      <code key={capability}>{capability}</code>
                    ))}
                  </div>
                </>
              )}
              <Hooks manifest={preview.manifest} t={t} />
              <p className="plugin-secondary">{t('pluginReviewHint')}</p>
              {error && <PluginError text={error} />}
            </>
          )}
        </PluginDialog>
      )}
      {chosen && (
        <PluginDialog
          open
          title={t('pluginRun')}
          busy={!!busy}
          close={closeRunner}
          submit={invoke}
          t={t}
          actions={
            <>
              <Button disabled={!!busy} onClick={closeRunner}>
                {t('close')}
              </Button>
              <Button type="submit" appearance="primary" disabled={!!busy}>
                {t('pluginRun')}
              </Button>
            </>
          }
        >
          {chosen && <h3>{chosen.manifest?.name ?? chosen.id}</h3>}
          <Field label={t('workflowCapability')}>
            <Select value={method} required disabled={!!busy} onChange={(_, { value }) => changeMethod(value)}>
              {methods.length
                ? methods.map((option) => (
                    <option key={option} value={option}>
                      {option}
                    </option>
                  ))
                : method && <option value={method}>{method}</option>}
            </Select>
          </Field>
          <Field label={t('workflowParams')}>
            <Textarea
              value={params}
              required
              rows={6}
              spellCheck={false}
              disabled={!!busy}
              onChange={(_, { value }) => changeParams(value)}
            />
          </Field>
          {error && <PluginError text={error} />}
          {result !== null && (
            <>
              <h3>{t('pluginResult')}</h3>
              <pre className="plugin-code">{result}</pre>
            </>
          )}
        </PluginDialog>
      )}
      <PluginConfirmation
        label={t('remove')}
        message={removing ? t('pluginRemoveConfirm', { name: removing.manifest?.name ?? removing.id }) : ''}
        close={() => setRemoving(null)}
        confirm={() => {
          if (removing) remove(removing)
          setRemoving(null)
        }}
        t={t}
      />
    </div>
  )
}
