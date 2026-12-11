import { Button, MessageBar, MessageBarActions, MessageBarBody, Spinner } from '@fluentui/react-components'
import type { TranslationKey } from '@/shared/i18n'
import './music-details.css'

export type TranslateMusic = (key: TranslationKey, params?: Record<string, string | number>) => string

export function MusicFeedback({
  loading,
  error,
  retry,
  disabled,
  t,
}: {
  loading: boolean
  error: string
  retry: () => void
  disabled?: boolean
  t: TranslateMusic
}) {
  return (
    <>
      {loading && <Spinner className="music-detail-loading" size="tiny" label={t('loading')} />}
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
          <MessageBarActions>
            <Button size="small" disabled={disabled} onClick={retry}>
              {t('browseRetry')}
            </Button>
          </MessageBarActions>
        </MessageBar>
      )}
    </>
  )
}

export function MusicPagination({
  page,
  pages,
  label,
  disabled,
  change,
  t,
}: {
  page: number
  pages: number
  label: string
  disabled?: boolean
  change: (page: number) => void
  t: TranslateMusic
}) {
  if (pages <= 1) return null
  return (
    <nav className="music-detail-pagination" aria-label={label}>
      <Button size="small" disabled={disabled || page <= 1} onClick={() => change(page - 1)}>
        {t('previousPage')}
      </Button>
      <span>{t('browsePage', { page, pages })}</span>
      <Button size="small" disabled={disabled || page >= pages} onClick={() => change(page + 1)}>
        {t('nextPage')}
      </Button>
    </nav>
  )
}
