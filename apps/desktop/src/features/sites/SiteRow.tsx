import type { Site } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { joinClasses } from '@/shared/form-controls'
import SiteActions from './SiteActions'
import SiteRssButton from './SiteRssButton'

const SiteRow = component<
  {
    site: Site
    busy: string
    loginAvailable: boolean
    signingIn: boolean
    rssAvailable: boolean
    typeName: string
    budgetLabel: string
    retryDate: string
    failures: number
    checkedAt: string
    failure: string
  } & { onLogin?: (...args: []) => unknown } & { onSaveLogin?: (...args: []) => unknown } & {
    onStatistics?: (...args: []) => unknown
  } & { onTest?: (...args: []) => unknown } & { onEdit?: (...args: []) => unknown } & {
    onToggle?: (...args: []) => unknown
  } & { onRemove?: (...args: []) => unknown } & { onRefresh?: (...args: []) => unknown }
>((_scope, props) => {
  const { t } = desktopStrings()
  return () => {
    const renderedSite = props.site
    const renderedTypeName = props.typeName
    const renderedBudgetLabel = props.budgetLabel
    const renderedRetryDate = props.retryDate
    const renderedFailures = props.failures
    const renderedCheckedAt = props.checkedAt
    const renderedFailure = props.failure
    const renderedBusy = props.busy
    const renderedLoginAvailable = props.loginAvailable
    const renderedSigningIn = props.signingIn
    const renderedRssAvailable = props.rssAvailable
    return (
      <article className={'site-card'}>
        <div className={'record-main'}>
          <div className={'section-heading'}>
            <h3>{renderedSite.config.name}</h3>
            <span className={joinClasses(['badge', renderedSite.config.enabled ? 'completed' : ''])}>
              {t(renderedSite.config.enabled ? 'enabled' : 'disabled')}
            </span>
          </div>
          <p className={'file-path'}>{renderedSite.config.url}</p>
          <p className={'helper'}>
            {renderedTypeName}
            {' · '}
            {t('sitePriorityValue', { priority: renderedSite.config.priority })}
          </p>
        </div>
        <div className="site-health">
          <p className={'helper'}>{t(renderedSite.credential_saved ? 'credentialSaved' : 'siteNoCredentials')}</p>
          {renderedBudgetLabel ? (
            <p className={'helper'}>
              <span className={'badge'}>{renderedBudgetLabel}</span>
              {renderedRetryDate ? (
                <>
                  {' · '}
                  {t('siteSearchBudgetRetry', { date: renderedRetryDate })}
                </>
              ) : null}
            </p>
          ) : null}
          {renderedFailures ? (
            <p className="helper site-failures">{t('siteSearchBudgetFailures', { count: renderedFailures })}</p>
          ) : null}
          {renderedCheckedAt ? <p className={'helper'}>{t('siteCheckedAt', { date: renderedCheckedAt })}</p> : null}
          {renderedFailure ? (
            <p className={'feed-error'}>{renderedFailure}</p>
          ) : renderedSite.last_results !== null ? (
            <p className={'helper'}>
              {t('siteResultCount', { count: renderedSite.last_results })}
              {renderedSite.truncated ? (
                <>
                  {' · '}
                  {t('siteMoreResults')}
                </>
              ) : null}
            </p>
          ) : null}
        </div>
        <div className={'site-row-actions'}>
          <SiteActions
            site={renderedSite}
            busy={renderedBusy}
            loginAvailable={renderedLoginAvailable}
            signingIn={renderedSigningIn}
            onLogin={() => {
              props.onLogin?.()
            }}
            onSaveLogin={() => {
              props.onSaveLogin?.()
            }}
            onStatistics={() => {
              props.onStatistics?.()
            }}
            onTest={() => {
              props.onTest?.()
            }}
            onEdit={() => {
              props.onEdit?.()
            }}
            onToggle={() => {
              props.onToggle?.()
            }}
            onRemove={() => {
              props.onRemove?.()
            }}
          />
          {renderedRssAvailable ? (
            <SiteRssButton
              site={renderedSite}
              disabled={!!renderedBusy}
              onRefresh={() => {
                props.onRefresh?.()
              }}
            />
          ) : null}
        </div>
      </article>
    )
  }
})
export default SiteRow
