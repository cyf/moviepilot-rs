import { Badge, Button, Field, Input, MessageBar, MessageBarBody, Select, Textarea } from '@fluentui/react-components'
import { ArrowDownloadRegular, DocumentArrowUpRegular, SearchRegular } from '@fluentui/react-icons'
import { useCallback, useRef } from 'react'
import type { CommunityWorkflow, Workflow, WorkflowImportPreview, WorkflowImportResult } from '@/shared/api/generated'
import type { Translate } from './WorkflowList'
import './sharing.css'

export type Publication = { id: string; title: string; author: string; comment: string }

export function WorkflowSharing({
  workflows,
  available,
  busy,
  error,
  payload,
  exported,
  preview,
  result,
  catalog,
  publication,
  actions,
  t,
}: {
  workflows: Workflow[]
  available: boolean
  busy: boolean
  error: string
  payload: string
  exported: string
  preview: WorkflowImportPreview | null
  result: WorkflowImportResult | null
  catalog: { query: string; page: number; entries: CommunityWorkflow[] | null }
  publication: Publication & { done: boolean }
  actions: {
    export: () => void
    download: () => void
    read: (input: HTMLInputElement) => void
    setPayload: (value: string) => void
    review: () => void
    confirm: () => void
    setQuery: (value: string) => void
    search: () => void
    page: (value: number) => void
    reviewCommunity: (item: CommunityWorkflow) => void
    withdraw: (item: CommunityWorkflow) => void
    publish: () => void
    editPublication: (patch: Partial<Publication>) => void
  }
  t: Translate
}) {
  const disabled = busy || !available
  const shareInput = useRef<HTMLInputElement>(null)
  const focusPreview = useCallback((heading: HTMLHeadingElement | null) => {
    heading?.focus()
  }, [])
  return (
    <details className="workflow-transfer">
      <summary>{t('workflowTransfer')}</summary>
      <div className="workflow-sharing-body">
        {error && (
          <MessageBar intent="error" role="alert">
            <MessageBarBody>{error}</MessageBarBody>
          </MessageBar>
        )}
        <section className="workflow-share-section" aria-label={t('workflowExport')}>
          <div className="workflow-controls">
            <Button icon={<ArrowDownloadRegular />} disabled={disabled || !workflows.length} onClick={actions.export}>
              {t('workflowExport')}
            </Button>
          </div>
          {exported && (
            <>
              <Field label={t('workflowExportData')} hint={t('workflowExportHint')}>
                <Textarea value={exported} readOnly rows={5} spellCheck={false} resize="vertical" />
              </Field>
              <div className="workflow-controls">
                <Button size="small" onClick={actions.download}>
                  {t('workflowDownloadShare')}
                </Button>
              </div>
            </>
          )}
        </section>
        <form
          className="workflow-share-section"
          onSubmit={(event) => {
            event.preventDefault()
            actions.review()
          }}
        >
          <h3>{t('workflowImport')}</h3>
          <div className="workflow-controls">
            <input
              ref={shareInput}
              aria-label={t('workflowChooseShare')}
              hidden
              type="file"
              accept=".json,application/json"
              disabled={disabled}
              onChange={(event) => actions.read(event.currentTarget)}
            />
            <Button disabled={disabled} onClick={() => shareInput.current?.click()}>
              {t('workflowChooseShare')}
            </Button>
          </div>
          <Field label={t('workflowImportData')} required>
            <Textarea
              value={payload}
              disabled={disabled}
              rows={5}
              spellCheck={false}
              resize="vertical"
              onChange={(_, data) => actions.setPayload(data.value)}
            />
          </Field>
          <div className="workflow-controls">
            <Button type="submit" icon={<DocumentArrowUpRegular />} disabled={disabled || !payload.trim()}>
              {t('workflowReviewImport')}
            </Button>
          </div>
        </form>
        {preview && (
          <section className="workflow-share-section" aria-label={t('workflowImportReview')}>
            <h3 ref={focusPreview} tabIndex={-1}>
              {t('workflowImportReview')}
            </h3>
            <p>{t('workflowImportCounts', { count: preview.new_count, duplicates: preview.duplicate_count })}</p>
            {!!preview.new_count && <p className="workflow-muted">{t('workflowImportPaused')}</p>}
            <div className="workflow-share-entries">
              {preview.entries.map(({ workflow, duplicate }, index) => {
                const kind = workflow.trigger.kind === 'filtered_event' ? 'event' : workflow.trigger.kind
                return (
                  <details className="workflow-share-entry" key={`${workflow.id}-${index}`}>
                    <summary>
                      {workflow.name}
                      <Badge size="small" appearance="tint" color="subtle">
                        {t(duplicate ? 'workflowShareDuplicate' : 'workflowShareNew')}
                      </Badge>
                    </summary>
                    <dl>
                      <dt>{t('workflowTrigger')}</dt>
                      <dd>
                        {t(
                          kind === 'manual'
                            ? 'workflowManual'
                            : kind === 'interval'
                              ? 'workflowInterval'
                              : kind === 'cron'
                                ? 'workflowCron'
                                : kind === 'webhook'
                                  ? 'workflowWebhook'
                                  : 'workflowEvent',
                        )}
                      </dd>
                      <dt>{t('workflowActions')}</dt>
                      <dd>{workflow.nodes.length}</dd>
                      <dt>{t('workflowConnections')}</dt>
                      <dd>{workflow.edges.length}</dd>
                    </dl>
                  </details>
                )
              })}
            </div>
            <div className="workflow-controls">
              <Button appearance="primary" disabled={busy || !preview.new_count} onClick={actions.confirm}>
                {t('workflowConfirmImport')}
              </Button>
            </div>
          </section>
        )}
        {result && (
          <MessageBar intent="success" role="status">
            <MessageBarBody>
              {t('workflowImportDone', { count: result.imported, duplicates: result.skipped })}
            </MessageBarBody>
          </MessageBar>
        )}
        <details className="workflow-community">
          <summary>{t('workflowCommunity')}</summary>
          <form
            className="workflow-controls workflow-share-search"
            onSubmit={(event) => {
              event.preventDefault()
              actions.search()
            }}
          >
            <Input
              type="search"
              contentBefore={<SearchRegular />}
              aria-label={t('workflowName')}
              placeholder={t('workflowName')}
              value={catalog.query}
              maxLength={100}
              disabled={disabled}
              onChange={(_, data) => actions.setQuery(data.value)}
            />
            <Button type="submit" disabled={disabled}>
              {t('searchAction')}
            </Button>
          </form>
          {catalog.entries && !catalog.entries.length && <p className="workflow-muted">{t('noResults')}</p>}
          {catalog.entries?.map((item) => (
            <article className="workflow-community-result" key={item.id}>
              <div>
                <h3>{item.title}</h3>
                {item.author && (
                  <p className="workflow-muted">{t('subscriptionCommunityAuthor', { author: item.author })}</p>
                )}
                {item.comment && <p>{item.comment}</p>}
              </div>
              <div className="workflow-controls">
                <span className="workflow-muted">{t('subscriptionCommunityUses', { count: item.uses })}</span>
                {item.payload ? (
                  <Button size="small" disabled={busy} onClick={() => actions.reviewCommunity(item)}>
                    {t('workflowReviewImport')}
                  </Button>
                ) : (
                  <span className="workflow-muted">{t('workflowCommunityUnsupported')}</span>
                )}
                {item.owned && (
                  <Button appearance="subtle" size="small" disabled={busy} onClick={() => actions.withdraw(item)}>
                    {t('subscriptionWithdraw')}
                  </Button>
                )}
              </div>
            </article>
          ))}
          {catalog.entries && (catalog.page > 1 || catalog.entries.length === 30) && (
            <nav className="workflow-controls workflow-share-search" aria-label={t('workflowCommunity')}>
              <Button size="small" disabled={busy || catalog.page <= 1} onClick={() => actions.page(catalog.page - 1)}>
                {t('previousPage')}
              </Button>
              <Button
                size="small"
                disabled={busy || catalog.page >= 500 || catalog.entries.length < 30}
                onClick={() => actions.page(catalog.page + 1)}
              >
                {t('nextPage')}
              </Button>
            </nav>
          )}
          {!!workflows.length && (
            <details className="workflow-community">
              <summary>{t('workflowPublish')}</summary>
              <form
                className="workflow-share-publish"
                onSubmit={(event) => {
                  event.preventDefault()
                  actions.publish()
                }}
              >
                <Field label={t('workflowName')} required>
                  <Select
                    value={publication.id}
                    disabled={disabled}
                    onChange={(_, data) => actions.editPublication({ id: data.value })}
                  >
                    <option value="" disabled>
                      {t('workflowPublishChoose')}
                    </option>
                    {workflows.map(({ id, name }) => (
                      <option value={id} key={id}>
                        {name}
                      </option>
                    ))}
                  </Select>
                </Field>
                <Field label={t('subscriptionPublishTitle')} required>
                  <Input
                    value={publication.title}
                    maxLength={200}
                    disabled={disabled}
                    onChange={(_, data) => actions.editPublication({ title: data.value })}
                  />
                </Field>
                <Field label={t('subscriptionPublishAuthor')} required>
                  <Input
                    value={publication.author}
                    maxLength={100}
                    disabled={disabled}
                    onChange={(_, data) => actions.editPublication({ author: data.value })}
                  />
                </Field>
                <Field label={t('subscriptionPublishComment')}>
                  <Input
                    value={publication.comment}
                    maxLength={1000}
                    disabled={disabled}
                    onChange={(_, data) => actions.editPublication({ comment: data.value })}
                  />
                </Field>
                <p className="workflow-muted">{t('workflowPublishNotice')}</p>
                <div className="workflow-controls">
                  <Button type="submit" appearance="primary" disabled={disabled}>
                    {t('workflowPublish')}
                  </Button>
                </div>
                {publication.done && (
                  <MessageBar intent="success" role="status">
                    <MessageBarBody>{t('workflowPublished')}</MessageBarBody>
                  </MessageBar>
                )}
              </form>
            </details>
          )}
        </details>
      </div>
    </details>
  )
}
