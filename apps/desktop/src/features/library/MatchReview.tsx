import { Button, Checkbox, Field, Input, Select } from '@fluentui/react-components'
import { errorMessage } from '@/shared/api/client'
import type { LibraryMatchPlan } from '@/shared/api/generated'
import { displayPath } from '@/shared/path'
import { BatchFeedback, SelectionLabel, type Translate } from './LibraryBatch'
import { LibraryReview } from './LibraryReview'

export type MatchDraft = { approved: boolean; media: number; season: number | null; episodes: string }

export function MatchReview({
  plan,
  drafts,
  change,
  busy,
  doneCount,
  approvedCount,
  valid,
  error,
  close,
  execute,
  runningJobs,
  cancel,
  t,
}: {
  plan: LibraryMatchPlan
  drafts: Record<string, MatchDraft>
  change: (id: string, draft: Partial<MatchDraft>) => void
  busy: boolean
  doneCount?: number
  approvedCount: number
  valid: boolean
  error: string
  close: () => void
  execute: () => void
  runningJobs: string[]
  cancel: (id: string) => void
  t: Translate
}) {
  const done = doneCount !== undefined
  return (
    <LibraryReview
      title={t('onlineMatchReview')}
      busy={busy}
      close={close}
      actions={
        <>
          {runningJobs.map((id) => (
            <Button key={id} appearance="subtle" onClick={() => cancel(id)}>
              {t('cancelJob')}
            </Button>
          ))}
          <Button disabledFocusable={busy} onClick={close}>
            {t('close')}
          </Button>
          {!done && (
            <Button appearance="primary" disabledFocusable={busy} disabled={!valid} onClick={execute}>
              {busy ? t('working') : t('onlineMatchConfirm', { count: approvedCount })}
            </Button>
          )}
        </>
      }
    >
      <div className="library-review-muted">
        <p>{displayPath(plan.root)}</p>
        <p>
          {t('metadataLanguage')} · {plan.language === 'zh-Hans' ? '简体中文' : 'English'}
        </p>
      </div>
      <BatchFeedback error={error} success={done ? t('onlineMatchDone', { count: doneCount }) : undefined} />
      <div>
        {plan.entries.map((entry) => {
          const draft = drafts[entry.file_id]
          const path = { path: entry.path }
          const id = entry.file_id
          const title = entry.query && (entry.year ? `${entry.query} (${entry.year})` : entry.query)
          return (
            <article className="library-review-entry library-batch-entry" key={id}>
              <Checkbox
                aria-label={t('onlineMatchApprove', path)}
                label={<SelectionLabel title={title} path={entry.path} />}
                checked={draft.approved}
                disabled={busy || done || !!entry.error || !draft.media}
                onChange={(_, data) => change(id, { approved: data.checked === true })}
              />
              <div className="library-entry-fields">
                {entry.replaces && (
                  <p className="library-review-warning">
                    {t('onlineMatchReplacing', { title: `${entry.replaces.title} (${entry.replaces.year})` })}
                  </p>
                )}
                {entry.error ? (
                  <p className="library-review-error">{errorMessage(entry.error)}</p>
                ) : (
                  <>
                    {entry.truncated && <p className="library-review-warning">{t('onlineMatchTruncated')}</p>}
                    {!entry.truncated && !entry.recommended_id && (
                      <p className="library-review-muted">
                        {t(entry.candidates.length ? 'onlineMatchAmbiguous' : 'onlineMatchEmpty')}
                      </p>
                    )}
                    {!!entry.candidates.length && (
                      <Select
                        aria-label={t('onlineMatchCandidate', path)}
                        value={String(draft.media)}
                        disabled={busy || done}
                        onChange={(_, data) => change(id, { media: Number(data.value), approved: data.value !== '0' })}
                      >
                        <option value="0">{t('onlineMatchChoose')}</option>
                        {entry.candidates.map((media) => (
                          <option key={media.id} value={media.id}>
                            {media.title} ({media.year}) · {media.original_title} · TMDB {media.id}
                          </option>
                        ))}
                      </Select>
                    )}
                    {entry.kind === 'tv' && !!entry.candidates.length && (
                      <div className="library-identify-episodes">
                        <Field label={t('season')}>
                          <Input
                            type="number"
                            min={0}
                            max={99}
                            aria-label={t('onlineMatchSeason', path)}
                            value={draft.season === null ? '' : String(draft.season)}
                            disabled={busy || done}
                            onChange={(_, data) =>
                              change(id, { season: data.value === '' ? null : Number(data.value) })
                            }
                          />
                        </Field>
                        <Field label={t('fileEpisodes')} hint={t('fileEpisodesHint')}>
                          <Input
                            aria-label={t('onlineMatchEpisodes', path)}
                            value={draft.episodes}
                            placeholder="1,2,3"
                            disabled={busy || done}
                            onChange={(_, data) => change(id, { episodes: data.value })}
                          />
                        </Field>
                      </div>
                    )}
                  </>
                )}
              </div>
            </article>
          )
        })}
      </div>
    </LibraryReview>
  )
}
