import { Button, MessageBar, MessageBarBody } from '@fluentui/react-components'
import { AddRegular } from '@fluentui/react-icons'
import { createElement, Fragment, createElement as h } from 'react'
import { connections, loadConnections } from '@/features/downloads/connections'
import { api, desktop, errorMessage, invokeServer } from '@/shared/api/client'
import type { Site, SiteConfig, SiteSearchBudgetStatus } from '@/shared/api/generated'
import { component, derived, desktopStrings, elementRef, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import CookieCloudPanel from './CookieCloudPanel'
import { SiteDialog, SiteError } from './SiteDialog'
import { SiteEditor } from './SiteEditor'
import SiteRow from './SiteRow'
import SiteStatisticsPanel from './SiteStatisticsPanel'

const SitesPanel = component<
  { sites: Site[]; budgets: SiteSearchBudgetStatus[] } & { onRefresh?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const draft = observableState<SiteConfig | null>(null),
    credential = observableState(''),
    clearCredential = observableState(false)
  const statistics = elementRef<import('./SiteStatisticsPanel').SiteStatisticsPanelHandle | null>(null)
  const signingIn = observableState('')
  const removal = observableState<Site | null>(null)
  const downloaderFailure = observableState<unknown>(null)
  const savedCredential = observableState(false),
    busy = observableState(''),
    errorDetail = observableState<unknown>(null),
    notice = observableState(false)
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  const apiKeyKinds = new Set(['mtorrent', 'milkie', 'yema', 'hddolby', 'rousi', 'sunnypt', 'unit3d'])
  const apiUrlKinds = new Set(['mtorrent', 'milkie', 'yema', 'sunnypt'])
  const messageUnsupportedKinds = new Set(['torrent_leech', 'milkie', 'yema', 'tnode', 'haidan', 'hddolby'])
  const singlePageKinds = new Set(['torrent_leech', 'haidan'])
  scope.watch(
    () => draft.value?.kind,
    (kind) => {
      if (kind && messageUnsupportedKinds.has(kind) && draft.value) draft.value.collect_messages = false
    },
  )
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const budgetFor = (site: Site) => props.budgets.find((value) => value.site_id === site.config.id)
  const budgetLabel = (budget: SiteSearchBudgetStatus) =>
    budget.busy
      ? t('siteSearchBudgetBusy')
      : budget.retry_at
        ? t('siteSearchBudgetCooldown')
        : t('siteSearchBudgetReady')
  const budgetLabelFor = (site: Site) => {
    const budget = budgetFor(site)
    return budget ? budgetLabel(budget) : ''
  }
  const budgetRetryFor = (site: Site) => {
    const value = budgetFor(site)?.retry_at
    return value ? date(value) : ''
  }
  const budgetFailuresFor = (site: Site) => budgetFor(site)?.consecutive_failures ?? 0
  const siteNames = {
    nexus_php: 'NexusPHP',
    mtorrent: 'M-Team / mTorrent',
    torrent_leech: 'TorrentLeech',
    milkie: 'Milkie',
    yema: 'YemaPT',
    tnode: 'TNode',
    haidan: 'HaiDan',
    hddolby: 'HDDolby',
    rousi: 'Rousi',
    sunnypt: 'SunnyPT',
    gazelle: 'Gazelle',
    unit3d: 'UNIT3D',
    iptorrents: 'IPTorrents',
  } as const
  const siteHints = {
    nexus_php: 'siteNexusHint',
    mtorrent: 'siteMteamHint',
    torrent_leech: 'siteTorrentLeechHint',
    milkie: 'siteMilkieHint',
    yema: 'siteYemaHint',
    tnode: 'siteTnodeHint',
    haidan: 'siteHaidanHint',
    hddolby: 'siteHddolbyHint',
    rousi: 'siteRousiHint',
    sunnypt: 'siteSunnyptHint',
    gazelle: 'siteGazelleHint',
    unit3d: 'siteUnit3dHint',
    iptorrents: 'siteIptorrentsHint',
  } as const
  const usesApiKey = (kind: string) => apiKeyKinds.has(kind)
  const usesApiUrl = (kind: string) => apiUrlKinds.has(kind)
  const disablesMessages = (kind: string) => messageUnsupportedKinds.has(kind)
  const disablesPages = (kind: string) => singlePageKinds.has(kind)
  const supportsRss = (site: Site) =>
    ['nexus_php', 'mtorrent', 'torrent_leech', 'hddolby'].includes(site.config.kind) ||
    (site.config.kind === 'unit3d' && /^https?:\/\/(www\.)?monikadesign\.uk(?=[:/]|$)/i.test(site.config.url))
  const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  async function task(id: string, action: () => Promise<void>) {
    if (busy.value) return
    busy.value = id
    errorDetail.value = null
    notice.value = false
    try {
      await action()
    } catch (error) {
      errorDetail.value = error
    } finally {
      busy.value = ''
    }
  }
  function edit(site?: Site) {
    draft.value = site
      ? {
          ...clone(site.config),
          collect_messages: site.config.collect_messages ?? false,
          warn_low_ratio: site.config.warn_low_ratio ?? true,
          account_template: site.config.account_template ?? 'auto',
          downloader_id: site.config.downloader_id ?? null,
        }
      : {
          collect_messages: false,
          warn_low_ratio: true,
          account_template: 'auto',
          downloader_id: null,
          imdb_search_area: null,
          id: '',
          name: '',
          url: '',
          kind: 'nexus_php',
          enabled: true,
          priority: 0,
          user_agent: '',
          timeout_seconds: 15,
          max_pages: 1,
        }
    savedCredential.value = site?.credential_saved ?? false
    credential.value = ''
    clearCredential.value = false
    errorDetail.value = null
    notice.value = false
    if (desktop) void loadDownloaders()
  }
  function closed() {
    draft.value = null
    credential.value = ''
    clearCredential.value = false
    errorDetail.value = null
  }
  async function save() {
    if (!draft.value) return
    const config = clone(draft.value),
      secret = clearCredential.value ? '' : credential.value.trim() || null
    if (disablesMessages(config.kind)) config.collect_messages = false
    await task('save', async () => {
      await api({ type: 'save_site', args: { config, credential: secret } })
      credential.value = ''
      closed()
      notice.value = true
      props.onRefresh?.()
    })
  }
  async function test(site: Site) {
    await task(site.config.id, async () => {
      try {
        await api({ type: 'test_site', args: { id: site.config.id } })
      } finally {
        props.onRefresh?.()
      }
    })
  }
  async function toggle(site: Site) {
    await task(site.config.id, async () => {
      await api({
        type: 'save_site',
        args: { config: { ...clone(site.config), enabled: !site.config.enabled }, credential: null },
      })
      props.onRefresh?.()
    })
  }
  async function openLogin(site: Site) {
    await task(site.config.id, async () => {
      await invokeServer('open_site_login', { id: site.config.id, revision: site.revision })
      signingIn.value = site.config.id
    })
  }
  async function saveLogin(site: Site) {
    await task(site.config.id, async () => {
      await invokeServer('save_site_login', { id: site.config.id, revision: site.revision })
      signingIn.value = ''
      notice.value = true
      props.onRefresh?.()
    })
  }
  async function remove(site: Site) {
    await task(site.config.id, async () => {
      try {
        await api({ type: 'delete_site', args: { id: site.config.id } })
      } finally {
        props.onRefresh?.()
      }
    })
  }

  async function loadDownloaders() {
    try {
      await loadConnections()
      downloaderFailure.value = null
    } catch (reason) {
      downloaderFailure.value = reason
    }
  }

  const renderContent = () => {
    const config = draft.value
    const removing = removal.value
    const disabled = !!busy.value
    return createElement(
      Fragment,
      null,
      createElement(
        'div',
        { className: 'fluent-site-actions' },
        createElement('h2', { id: 'site-connections-title' }, t('siteConnections')),
        createElement(
          Button,
          { appearance: 'primary', icon: createElement(AddRegular), disabled, onClick: () => edit() },
          t('siteAdd'),
        ),
      ),
      notice.value &&
        createElement(
          MessageBar,
          { intent: 'success', role: 'status' },
          createElement(MessageBarBody, null, t('siteSaved')),
        ),
      error.value && !config && createElement(SiteError, { children: error.value }),
      config &&
        createElement(SiteEditor, {
          draft: { ...config },
          names: siteNames,
          hint: t(siteHints[config.kind]),
          apiUrl: usesApiUrl(config.kind),
          apiKey: usesApiKey(config.kind),
          messagesDisabled: disablesMessages(config.kind),
          pagesDisabled: disablesPages(config.kind),
          busy: disabled,
          error: error.value,
          credential: credential.value,
          savedCredential: savedCredential.value,
          clearCredential: clearCredential.value,
          downloaders: connections.value.instances,
          downloaderFailure: downloaderFailure.value,
          loadDownloaders,
          change: (patch) => {
            if (draft.value) Object.assign(draft.value, patch)
          },
          changeCredential: (value) => {
            credential.value = value
          },
          changeClear: (value) => {
            clearCredential.value = value
          },
          close: closed,
          save,
          t,
        }),
      removing &&
        createElement(SiteDialog, {
          alert: true,
          title: t('siteRemove', { name: removing.config.name }),
          close: () => {
            removal.value = null
          },
          children: t('siteRemoveConfirm', { name: removing.config.name }),
          actions: createElement(
            Fragment,
            null,
            createElement(
              Button,
              {
                onClick: () => {
                  removal.value = null
                },
              },
              t('cancel'),
            ),
            createElement(
              Button,
              {
                appearance: 'primary',
                onClick: () => {
                  removal.value = null
                  void remove(removing)
                },
              },
              t('remove'),
            ),
          ),
          t,
        }),
    )
  }
  const SiteRows = () =>
    props.sites.length
      ? h(
          'div',
          { className: 'fluent-site-list' },
          props.sites.map((site) =>
            h(SiteRow, {
              key: site.config.id,
              site,
              busy: busy.value,
              loginAvailable: desktop && !usesApiKey(site.config.kind) && site.config.url.startsWith('https://'),
              signingIn: signingIn.value === site.config.id,
              rssAvailable: supportsRss(site),
              typeName: siteNames[site.config.kind],
              budgetLabel: budgetLabelFor(site),
              retryDate: budgetRetryFor(site),
              failures: budgetFailuresFor(site),
              checkedAt: site.last_checked ? date(site.last_checked) : '',
              failure: site.last_error ? localizedError(site.last_error, t('errorSiteResponse')) : '',
              onLogin: () => openLogin(site),
              onSaveLogin: () => saveLogin(site),
              onStatistics: () => statistics.value?.open(site),
              onTest: () => test(site),
              onEdit: () => edit(site),
              onToggle: () => toggle(site),
              onRemove: () => {
                removal.value = site
              },
              onRefresh: () => props.onRefresh?.(),
            }),
          ),
        )
      : h('p', { className: 'helper' }, t('siteEmpty'))
  return () => {
    const renderedSites = props.sites
    return (
      <>
        <section className="site-connections" aria-labelledby="site-connections-title">
          <div className={'shell-component'}>{renderContent()}</div>
          {SiteRows()}
        </section>
        <SiteStatisticsPanel ref={statistics.attach} sites={renderedSites} />
        <CookieCloudPanel
          sites={renderedSites}
          onRefresh={() => {
            props.onRefresh?.()
          }}
        />
      </>
    )
  }
})
export default SitesPanel
