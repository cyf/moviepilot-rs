import {
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Select,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import { DismissRegular } from '@fluentui/react-icons'
import { useId } from 'react'
import { CategoryPicker } from '@/features/classification/CategoryPicker'
import { DestinationDirectory, DownloaderTarget } from '@/features/downloads/DestinationFields'
import { ReleaseTextEditor } from '@/features/filters/ReleaseTextEditor'
import { RuleGroupPicker } from '@/features/filters/RuleGroupPicker'
import { Words } from '@/features/recognition/Words'
import { ImdbOption } from '@/features/search/ImdbOption'
import type { DownloaderConnections, ReleaseSource, Subscription } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { EpisodeScope } from './EpisodeScope'
import { ScheduleFields } from './ScheduleFields'
import { SourceFields } from './SourceFields'
import './subscription-editor.css'

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string
type Update = (update: (current: Subscription) => Subscription) => void
const resolutions = [0, 480, 576, 720, 1080, 2160, 4320]
const releaseSources: ReleaseSource[] = ['unknown', 'cam', 'dvd', 'hdtv', 'webrip', 'webdl', 'bluray', 'remux']
const sources = ['search', 'rss', 'both'] as const
const completionPolicies = ['keep_watching', 'archive_acquired', 'archive_available'] as const

function ResolutionPicker({
  label,
  fallback,
  value,
  change,
}: {
  label: string
  fallback: string
  value: number
  change: (value: number) => void
}) {
  return (
    <Field label={label}>
      <Select value={value} onChange={(_, { value }) => change(Number(value))}>
        {resolutions.map((resolution) => (
          <option key={resolution} value={resolution}>
            {resolution ? `${resolution}p` : fallback}
          </option>
        ))}
      </Select>
    </Field>
  )
}

function EditorFields({
  draft,
  inherited,
  routedDefault,
  instances,
  registryFailure,
  retry,
  systemHours,
  saving,
  update,
  setReady,
  t,
}: {
  draft: Subscription
  inherited?: string | null
  routedDefault: boolean
  instances: DownloaderConnections['instances']
  registryFailure: unknown
  retry: () => void
  systemHours?: number
  saving: boolean
  update: Update
  setReady: (ready: boolean) => void
  t: Translate
}) {
  const followHint = useId()
  const upgradesHint = useId()
  const { quality } = draft
  const tv = draft.media.kind === 'tv'
  const set = (patch: Partial<Subscription>) => update((current) => ({ ...current, ...patch }))
  const setQuality = (patch: Partial<Subscription['quality']>) =>
    update((current) => ({ ...current, quality: { ...current.quality, ...patch } }))

  return (
    <fieldset className="subscription-editor-sections" disabled={saving}>
      <section className="subscription-editor-section">
        <h3>{t('subscriptionEditorMatch')}</h3>
        <Field label={t('query')}>
          <Input required value={draft.query} onChange={(_, { value }) => set({ query: value })} />
        </Field>
        {tv && <EpisodeScope subscription={draft} disabled={saving} change={update} setReady={setReady} t={t} />}
        {draft.source !== 'rss' && (
          <ImdbOption
            value={draft.search_imdb}
            label={t('searchPreferImdb')}
            hint={t('searchPreferImdbHint')}
            change={(value) => set({ search_imdb: value })}
          />
        )}
        <ReleaseTextEditor
          mode={draft.text_match_mode}
          required={draft.required}
          excluded={draft.excluded}
          changeMode={(value) => set({ text_match_mode: value })}
          changeRequired={(value) => set({ required: value })}
          changeExcluded={(value) => set({ excluded: value })}
          t={t}
        />
        <Words
          words={(draft.custom_words ?? []).join('\n')}
          groups=""
          updateGroups={() => {}}
          updateWords={(text) => set({ custom_words: text ? text.split(/\r?\n/) : [] })}
          t={t}
        />
      </section>
      <section className="subscription-editor-section">
        <h3>{t('subscriptionEditorSources')}</h3>
        <div className="subscription-editor-columns">
          <Field label={t('subscriptionSource')}>
            <Select
              value={draft.source}
              onChange={(_, { value }) => {
                const source = sources.find((option) => option === value)
                if (source) set({ source })
              }}
            >
              {sources.map((source) => (
                <option value={source} key={source}>
                  {t(`source_${source}`)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('minSeeders')}>
            <Input
              required
              min={0}
              type="number"
              value={String(draft.min_seeders)}
              onChange={(_, { value }) => set({ min_seeders: Number(value) })}
            />
          </Field>
        </div>
        <ScheduleFields
          value={draft.interval_minutes}
          systemHours={systemHours}
          change={(value) => set({ interval_minutes: value })}
          t={t}
        />
        <SourceFields
          source={draft.source}
          value={draft.source_policy}
          change={(value) => set({ source_policy: value })}
          t={t}
        />
      </section>
      <section className="subscription-editor-section">
        <h3>{t('subscriptionEditorQuality')}</h3>
        <div className="subscription-editor-columns">
          <ResolutionPicker
            label={t('minResolution')}
            fallback={t('any')}
            value={quality.min_resolution}
            change={(value) => setQuality({ min_resolution: value })}
          />
          <ResolutionPicker
            label={t('maxResolution')}
            fallback={t('any')}
            value={quality.max_resolution}
            change={(value) => setQuality({ max_resolution: value })}
          />
        </div>
        <RuleGroupPicker
          selected={quality.rule_groups ?? []}
          change={(value) => setQuality({ rule_groups: value })}
          t={t}
        />
        <fieldset className="subscription-release-options">
          <legend>{t('releaseSources')}</legend>
          <div>
            {releaseSources.map((source) => (
              <Checkbox
                key={source}
                label={t(`releaseSource_${source}`)}
                checked={quality.sources.includes(source)}
                onChange={(_, { checked }) =>
                  setQuality({
                    sources: checked
                      ? [...quality.sources, source]
                      : quality.sources.filter((value) => value !== source),
                  })
                }
              />
            ))}
          </div>
          <small>{t('releaseSourcesHint')}</small>
        </fieldset>
        <div>
          <Checkbox
            label={t('allowUpgrades')}
            checked={quality.allow_upgrades}
            onChange={(_, { checked }) =>
              setQuality(
                checked === true ? { allow_upgrades: true } : { allow_upgrades: false, full_season_upgrades: false },
              )
            }
          />
          {tv && quality.allow_upgrades && (
            <>
              <Checkbox
                label={t('fullSeasonUpgrades')}
                checked={!!quality.full_season_upgrades}
                aria-describedby={upgradesHint}
                onChange={(_, { checked }) => setQuality({ full_season_upgrades: checked === true })}
              />
              <p id={upgradesHint} className="subscription-editor-hint">
                {t('fullSeasonUpgradesHint')}
              </p>
            </>
          )}
        </div>
        {quality.allow_upgrades && (
          <ResolutionPicker
            label={t('upgradeCutoff')}
            fallback={t('noCutoff')}
            value={quality.upgrade_until}
            change={(value) => setQuality({ upgrade_until: value })}
          />
        )}
      </section>
      <section className="subscription-editor-section">
        <h3>{t('subscriptionEditorDestination')}</h3>
        <CategoryPicker
          value={draft.category_id}
          kind={draft.media.kind}
          change={(value) => set({ category_id: value })}
          t={t}
        />
        <DownloaderTarget
          selected={draft.downloader_id}
          instances={instances}
          siteRouting
          failure={registryFailure}
          change={(value) => set({ downloader_id: value })}
          retry={retry}
          t={t}
        />
        <DestinationDirectory
          directory={draft.download_directory}
          inherited={inherited}
          routedDefault={routedDefault}
          change={(value) => set({ download_directory: value })}
          t={t}
        />
        <Field label={t('subscriptionCompletionPolicy')} hint={t('subscriptionCompletionHint')}>
          <Select
            value={draft.completion_policy}
            onChange={(_, { value }) => {
              const policy = completionPolicies.find((option) => option === value)
              if (policy) set({ completion_policy: policy })
            }}
          >
            {completionPolicies.map((policy) => (
              <option value={policy} key={policy}>
                {t(`subscriptionCompletion_${policy}`)}
              </option>
            ))}
          </Select>
        </Field>
        {tv && draft.season != null && draft.season > 0 && (
          <div>
            <Checkbox
              label={t('followNewSeasons')}
              checked={!!draft.follow_new_seasons}
              aria-describedby={followHint}
              onChange={(_, { checked }) => set({ follow_new_seasons: checked === true })}
            />
            <p id={followHint} className="subscription-editor-hint">
              {t('followNewSeasonsHint')}
            </p>
          </div>
        )}
        <p className="subscription-editor-hint">{t('subscriptionArchiveScopeHint')}</p>
      </section>
    </fieldset>
  )
}

export function SubscriptionEditor({
  draft,
  ready,
  failure,
  submit,
  close,
  ...fields
}: {
  draft: Subscription | null
  ready: boolean
  failure: string
  submit: () => void
  close: () => void
} & Omit<Parameters<typeof EditorFields>[0], 'draft'>) {
  const formId = useId()
  const restore = useRestoreFocusSource()
  const { t, saving } = fields
  return (
    <Dialog
      open={!!draft}
      onOpenChange={(_, { open }) => {
        if (!open && !saving) close()
      }}
    >
      <DialogSurface
        {...restore}
        className="subscription-editor-dialog"
        backdrop={{ className: 'subscription-editor-backdrop' }}
      >
        <DialogBody>
          <DialogTitle
            action={
              <Button
                appearance="subtle"
                icon={<DismissRegular />}
                aria-label={t('close')}
                disabledFocusable={saving}
                onClick={close}
              />
            }
          >
            {t('subscribe')} · {draft?.media.title}
          </DialogTitle>
          <DialogContent className="subscription-editor-content">
            {draft && (
              <form
                id={formId}
                aria-label={t('subscribe')}
                onSubmit={(event) => {
                  event.preventDefault()
                  if (ready && !saving) submit()
                }}
              >
                <EditorFields {...fields} draft={draft} />
              </form>
            )}
          </DialogContent>
          <DialogActions fluid className="subscription-editor-actions">
            {failure && (
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{failure}</MessageBarBody>
              </MessageBar>
            )}
            <Button disabledFocusable={saving} onClick={close}>
              {t('cancel')}
            </Button>
            <Button type="submit" form={formId} appearance="primary" disabled={saving || !ready}>
              {t(saving ? 'working' : 'addSubscription')}
            </Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
