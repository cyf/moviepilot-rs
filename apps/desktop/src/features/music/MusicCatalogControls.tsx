import { Button, Input, Select, Spinner } from '@fluentui/react-components'
import { HistoryRegular, MusicNote2Regular, SearchRegular } from '@fluentui/react-icons'
import { createElement, Fragment } from 'react'
import './music-controls.css'
import { component, controlled, desktopStrings } from '@/shared/controller'

const MusicCatalogControls = component<
  { mode: 'albums' | 'recordings'; onModeChange?: (value: 'albums' | 'recordings') => void } & {
    query: string
    onQueryChange?: (value: string) => void
  } & { busy: boolean; desktop: boolean } & { onSearch?: (...args: []) => unknown } & {
    onExplore?: (...args: []) => unknown
  } & { onHistory?: (...args: []) => unknown }
>((_scope, props) => {
  const mode = controlled<'albums' | 'recordings'>(
    () => props.mode,
    (value) => props.onModeChange?.(value),
    props.mode,
  )
  const query = controlled<string>(
    () => props.query,
    (value) => props.onQueryChange?.(value),
    props.query,
  )

  const { t } = desktopStrings()

  const renderContent = () =>
    createElement(
      'div',
      { className: 'music-catalog-controls' },
      createElement(
        Select,
        {
          className: 'music-catalog-mode',
          'aria-label': t('musicCatalogMode'),
          value: mode.value,
          onChange: (_, { value }) => {
            mode.value = value === 'recordings' ? 'recordings' : 'albums'
          },
        },
        createElement('option', { value: 'albums' }, t('musicAlbumsArtists')),
        createElement('option', { value: 'recordings' }, t('musicRecordings')),
      ),
      mode.value === 'albums' &&
        createElement(
          Fragment,
          null,
          createElement(
            'div',
            { className: 'music-search-actions' },
            createElement(
              'form',
              {
                onSubmit: (event) => {
                  event.preventDefault()
                  props.onSearch?.()
                },
              },
              createElement(Input, {
                value: query.value,
                'aria-label': t('musicSearch'),
                placeholder: t('musicSearch'),
                maxLength: 200,
                onChange: (_, { value }) => {
                  query.value = value
                },
              }),
              createElement(Button, {
                type: 'submit',
                appearance: 'subtle',
                icon: props.busy ? createElement(Spinner, { size: 'extra-tiny' }) : createElement(SearchRegular),
                disabled: props.busy || !props.desktop,
                'aria-label': t('searchAction'),
              }),
            ),
            createElement(
              Button,
              {
                appearance: 'subtle',
                icon: createElement(MusicNote2Regular),
                disabled: props.busy || !props.desktop,
                onClick: () => props.onExplore?.(),
              },
              t('musicExplore'),
            ),
            createElement(
              Button,
              {
                appearance: 'subtle',
                icon: createElement(HistoryRegular),
                disabled: !props.desktop,
                onClick: () => props.onHistory?.(),
              },
              t('musicAcquisitionHistory'),
            ),
          ),
        ),
    )
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default MusicCatalogControls
