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
import type { Site, WorkflowResourceSearch } from '@/shared/api/generated'
import type { Translate } from './WorkflowList'

export function WorkflowResourceQuery({
  request,
  mediaMode,
  mediaBound,
  source,
  producers,
  dataJson,
  sites,
  error,
  setMode,
  chooseSource,
  setData,
  change,
  retry,
  t,
}: {
  request: WorkflowResourceSearch
  mediaMode: boolean
  mediaBound: boolean
  source: string
  producers: { id: string; name: string }[]
  dataJson: string
  sites: Site[]
  error: string
  setMode: (mode: string) => void
  chooseSource: (source: string) => void
  setData: (json: string) => void
  change: (patch: Partial<WorkflowResourceSearch>) => void
  retry: () => void
  t: Translate
}) {
  return (
    <div className="workflow-node-fields">
      <Field label={t('workflowResourceMode')}>
        <Select value={mediaMode ? 'media' : 'keyword'} onChange={(_, data) => setMode(data.value)}>
          <option value="keyword">{t('workflowResourceKeyword')}</option>
          <option value="media">{t('workflowResourceMedia')}</option>
        </Select>
      </Field>
      {mediaMode ? (
        <>
          <Field label={t('workflowMediaSource')}>
            <Select value={source} onChange={(_, data) => chooseSource(data.value)}>
              <option value="">{t('workflowMediaInline')}</option>
              {producers.map(({ id, name }) => (
                <option value={id} key={id}>
                  {name || id}
                </option>
              ))}
            </Select>
          </Field>
          {!mediaBound && (
            <Field className="workflow-field-wide" label={t('workflowMediaJson')}>
              <Textarea value={dataJson} rows={4} spellCheck={false} onChange={(_, data) => setData(data.value)} />
            </Field>
          )}
          <Checkbox
            label={t('workflowResourceMatch')}
            checked={request.match_media}
            onChange={(_, data) => change({ match_media: data.checked === true })}
          />
        </>
      ) : (
        <>
          <Field label={t('query')} required>
            <Input value={request.query} maxLength={500} onChange={(_, data) => change({ query: data.value })} />
          </Field>
          <Field label={t('year')}>
            <Input
              type="number"
              min={1000}
              max={9999}
              value={request.year == null ? '' : String(request.year)}
              onChange={(event) =>
                change({ year: event.currentTarget.value === '' ? undefined : event.currentTarget.valueAsNumber })
              }
            />
          </Field>
          <Field label={t('workflowMediaType')}>
            <Select value={request.kind ?? ''} onChange={(_, data) => change({ kind: data.value || undefined })}>
              <option value="">{t('workflowAnyType')}</option>
              <option value="movie">{t('movies')}</option>
              <option value="tv">{t('tv')}</option>
            </Select>
          </Field>
          <Checkbox
            label={t('workflowResourceMatch')}
            checked={request.match_keyword_media}
            onChange={(_, data) => change({ match_keyword_media: data.checked === true })}
          />
        </>
      )}
      <Field label={t('workflowTvSeason')}>
        <Input
          type="number"
          min={0}
          max={99}
          value={request.season == null ? '' : String(request.season)}
          onChange={(event) =>
            change({ season: event.currentTarget.value === '' ? null : event.currentTarget.valueAsNumber })
          }
        />
      </Field>
      <Field label={t('workflowResourceMax')} required>
        <Input
          type="number"
          min={1}
          max={100}
          value={Number.isNaN(request.max_items) ? '' : String(request.max_items)}
          onChange={(event) => change({ max_items: event.currentTarget.valueAsNumber })}
        />
      </Field>
      <div className="workflow-field-wide workflow-query-sources">
        <Checkbox
          label={t('workflowResourceAllSites')}
          checked={request.site_ids === null}
          onChange={(_, data) => change({ site_ids: data.checked ? null : [] })}
        />
        {request.site_ids !== null && (
          <fieldset className="workflow-control-group workflow-query-sites">
            <legend>{t('workflowResourceSites')}</legend>
            {sites.map(({ config }) => {
              const ids = request.site_ids ?? []
              const selected = ids.includes(config.id)
              const label = config.enabled ? config.name : `${config.name} (${t('statusPaused')})`
              return (
                <Checkbox
                  key={config.id}
                  label={label}
                  checked={selected}
                  disabled={!config.enabled && !selected}
                  onChange={(_, data) =>
                    change({
                      site_ids: data.checked === true ? [...ids, config.id] : ids.filter((id) => id !== config.id),
                    })
                  }
                />
              )
            })}
            {!sites.length && !error && <p className="workflow-muted">{t('workflowResourceNoSites')}</p>}
          </fieldset>
        )}
        {error && (
          <MessageBar intent="error" role="alert">
            <MessageBarBody>
              {error}{' '}
              <Button size="small" appearance="subtle" onClick={retry}>
                {t('browseRetry')}
              </Button>
            </MessageBarBody>
          </MessageBar>
        )}
        <Checkbox
          label={t('workflowResourceProwlarr')}
          checked={request.include_prowlarr}
          onChange={(_, data) => change({ include_prowlarr: data.checked === true })}
        />
        <Checkbox
          label={t('workflowResourcePartial')}
          checked={request.allow_partial}
          onChange={(_, data) => change({ allow_partial: data.checked === true })}
        />
      </div>
    </div>
  )
}
