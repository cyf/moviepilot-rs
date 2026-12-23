import {
  Button,
  Card,
  Checkbox,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Spinner,
  Table,
  TableBody,
  TableCell,
  TableHeader,
  TableHeaderCell,
  TableRow,
} from '@fluentui/react-components'
import { ArrowClockwiseRegular, DeleteRegular, DismissRegular, SearchRegular } from '@fluentui/react-icons'
import { useEffect, useId, useState } from 'react'
import { storageRootLabel, storageTransferDestinations } from '@/features/storage/format'
import TransferDialog from '@/features/storage/TransferDialog'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { OrganizationHistory as History, OrganizationHistorySources, StorageRoot } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import './organization-history.css'

type Props = {
  day: string | null
  revision: number
  clearDay: () => void
  t: (key: TranslationKey, values?: Record<string, string | number>) => string
  locale: string
}
type Request = { day: string | null; page: number; query: string; attempt: number }
type Response = { request: Request; revision: number; value?: History; error?: unknown }

export function OrganizationHistory({ day, revision, clearDay, t, locale }: Props) {
  const heading = useId()
  const [query, setQuery] = useState('')
  const [request, setRequest] = useState<Request>({ day, query: '', page: 1, attempt: 0 })
  const [selected, setSelected] = useState<string[]>([])
  if (request.day !== day) {
    setRequest({ ...request, day, page: 1 })
    setSelected([])
  }
  const [response, setResponse] = useState<Response>()
  const [removing, setRemoving] = useState(false)
  const [removeError, setRemoveError] = useState<unknown>(null)
  const [opening, setOpening] = useState(false)
  const [transfer, setTransfer] = useState<{
    sources: OrganizationHistorySources
    destinations: StorageRoot[]
    historyIds: string[]
  }>()
  const [transferError, setTransferError] = useState<unknown>()
  const [queued, setQueued] = useState(false)

  useEffect(() => {
    if (!desktop || request.day !== day) return
    let active = true
    const args = { day, query: request.query || null, page: request.page }
    void api({ type: 'organization_history', args })
      .then((value) => {
        if (!Array.isArray(value?.items)) throw new Error('Invalid organization history')
        if (active) setResponse({ request, revision, value })
      })
      .catch((error: unknown) => {
        if (active) setResponse({ request, revision, error })
      })
    return () => {
      active = false
    }
  }, [day, request, revision])

  const ready = response?.request === request && response.revision === revision
  const loading = desktop && !ready
  const history = response?.request.day === day ? response?.value : undefined
  const selection = history?.items.filter((item) => selected.includes(item.id)) ?? []
  const ids = selection.map((item) => item.id)
  const canTransfer = !!selection.length && selection.every((item) => item.source && item.kind !== 'music')
  const busy = loading || removing || opening
  const date = new Intl.DateTimeFormat(locale, { dateStyle: 'short', timeStyle: 'short' })

  function show(next: Request) {
    setSelected([])
    setRemoveError(null)
    setTransferError(undefined)
    setQueued(false)
    setRequest(next)
  }

  async function organizeAgain() {
    if (busy || !canTransfer) return
    setOpening(true)
    setTransferError(undefined)
    setQueued(false)
    try {
      const [sources, roots] = await Promise.all([
        api({ type: 'organization_history_sources', args: { ids } }),
        api({ type: 'storage_roots' }),
      ])
      const destinations = storageTransferDestinations(roots)
      if (!destinations.length) throw { code: 'storage_unavailable' }
      setTransfer({ sources, destinations, historyIds: ids })
    } catch (error) {
      setTransferError(error)
    } finally {
      setOpening(false)
    }
  }

  async function removeRecords() {
    if (busy || !ids.length || !window.confirm(t('organizationHistoryRemoveConfirm'))) return
    setRemoving(true)
    setRemoveError(null)
    try {
      await api({ type: 'remove_organization_history', args: { ids, confirmed: true } })
      show({ ...request, attempt: request.attempt + 1 })
    } catch (error) {
      setRemoveError(error)
    } finally {
      setRemoving(false)
    }
  }

  return (
    <Card className="organization-history">
      <h2 id={heading}>{t('organizationHistory')}</h2>
      <form
        className="history-search"
        onSubmit={(event) => {
          event.preventDefault()
          if (!busy) show({ day, query: query.trim(), page: 1, attempt: request.attempt + 1 })
        }}
      >
        <Field label={t('organizationHistoryQuery')}>
          <Input type="search" maxLength={200} value={query} onChange={(_, { value }) => setQuery(value)} />
        </Field>
        <Button type="submit" icon={<SearchRegular />} disabled={busy}>
          {t('searchAction')}
        </Button>
        {!!history?.items.length && (
          <>
            <Button
              type="button"
              icon={<ArrowClockwiseRegular />}
              disabled={busy || !canTransfer}
              onClick={organizeAgain}
            >
              {t('organizationHistoryOrganizeAgain')}
            </Button>
            <Button type="button" icon={<DeleteRegular />} disabled={busy || !ids.length} onClick={removeRecords}>
              {t('organizationHistoryRemove')}
            </Button>
          </>
        )}
        {day && (
          <Button type="button" appearance="subtle" icon={<DismissRegular />} disabled={busy} onClick={clearDay}>
            {t('organizationHistoryClearDate', { day })}
          </Button>
        )}
      </form>
      {loading && !history && (
        <div role="status">
          <Spinner size="small" label={t('loading')} labelPosition="after" />
        </div>
      )}
      {ready && response?.error != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(response.error)}</MessageBarBody>
        </MessageBar>
      )}
      {removeError != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(removeError)}</MessageBarBody>
        </MessageBar>
      )}
      {transferError != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(transferError)}</MessageBarBody>
        </MessageBar>
      )}
      {queued && <p role="status">{t('statusQueued')}</p>}
      {history && !history.items.length && <p role="status">{t('organizationHistoryEmpty')}</p>}
      {history && history.items.length > 0 && (
        <div className="table-wrap">
          <Table aria-labelledby={heading}>
            <TableHeader>
              <TableRow>
                <TableHeaderCell className="history-select">
                  <Checkbox
                    aria-label={t('organizationHistorySelectPage')}
                    checked={ids.length === 0 ? false : ids.length === history.items.length ? true : 'mixed'}
                    disabled={busy}
                    onChange={(_, data) =>
                      setSelected(data.checked === true ? history.items.map((item) => item.id) : [])
                    }
                  />
                </TableHeaderCell>
                <TableHeaderCell>{t('organizationHistoryTitle')}</TableHeaderCell>
                <TableHeaderCell>{t('source')}</TableHeaderCell>
                <TableHeaderCell>{t('destination')}</TableHeaderCell>
                <TableHeaderCell>{t('organizationHistoryDate')}</TableHeaderCell>
              </TableRow>
            </TableHeader>
            <TableBody>
              {history.items.map((item) => (
                <TableRow key={item.id}>
                  <TableCell className="history-select">
                    <Checkbox
                      aria-label={t('organizationHistorySelect', { title: item.title })}
                      checked={selected.includes(item.id)}
                      disabled={busy}
                      onChange={(_, data) =>
                        setSelected((current) =>
                          data.checked === true ? [...current, item.id] : current.filter((id) => id !== item.id),
                        )
                      }
                    />
                  </TableCell>
                  <TableCell>{item.title}</TableCell>
                  <TableCell>{item.source ? displayPath(item.source) : '—'}</TableCell>
                  <TableCell>{displayPath(item.destination)}</TableCell>
                  <TableCell>
                    <time dateTime={item.organized_at}>{date.format(new Date(item.organized_at))}</time>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}
      {history && history.pages > 1 && (
        <nav className="library-pagination" aria-labelledby={heading}>
          <Button
            size="small"
            disabled={busy || history.page <= 1}
            onClick={() => show({ ...request, page: history.page - 1 })}
          >
            {t('previousPage')}
          </Button>
          <span>{t('organizationHistoryPage', { page: history.page, pages: history.pages })}</span>
          <Button
            size="small"
            disabled={busy || history.page >= history.pages}
            onClick={() => show({ ...request, page: history.page + 1 })}
          >
            {t('nextPage')}
          </Button>
        </nav>
      )}
      {transfer && (
        <TransferDialog
          source={transfer.sources.root}
          entry={transfer.sources.entries[0]}
          additionalEntries={transfer.sources.entries.length > 1 ? transfer.sources.entries.slice(1) : undefined}
          organizeByDefault
          historyIds={transfer.historyIds}
          destinations={transfer.destinations}
          rootLabel={(root) => storageRootLabel(root, t)}
          onClose={() => setTransfer(undefined)}
          onSaved={() => {
            setTransfer(undefined)
            setSelected([])
            setQueued(true)
          }}
        />
      )}
    </Card>
  )
}
