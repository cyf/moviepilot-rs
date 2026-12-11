import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { ProfileImportPreview, ProfileImportResult } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { ProfileTransfer } from './ProfileTransfer'

const ProfileTransferPanel = component<{ onImported?: (...args: []) => unknown }>((scope, props) => {
  const { t } = desktopStrings()
  const MAX_PROFILE_BYTES = 8 * 1024 * 1024
  const payload = observableState('')
  const exported = observableState('')
  const preview = observableState<ProfileImportPreview | null>(null)
  const result = observableState<ProfileImportResult | null>(null)
  const confirmed = observableState(false)
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const selectedFile = observableState('')
  const failureText = derived(() => (failure.value ? errorMessage(failure.value) : ''))
  const payloadBytes = derived(() => new Blob([payload.value]).size)
  let generation = 0
  let reviewedPayload: string | null = null

  scope.watch(
    payload,
    () => {
      generation++
      preview.value = null
      result.value = null
      confirmed.value = false
      reviewedPayload = null
      failure.value = null
    },
    { flush: 'sync' },
  )
  scope.dispose(() => {
    generation++
  })

  async function run(action: (request: number) => Promise<void>) {
    if (busy.value) return
    const request = ++generation
    busy.value = true
    failure.value = null
    try {
      await action(request)
    } catch (reason) {
      if (request === generation) failure.value = reason
    } finally {
      busy.value = false
    }
  }

  async function exportProfile() {
    await run(async (request) => {
      const value = await api({ type: 'export_profile' })
      if (request === generation) exported.value = value
    })
  }

  function downloadProfile() {
    const url = URL.createObjectURL(new Blob([exported.value], { type: 'application/json' }))
    const link = document.createElement('a')
    link.href = url
    link.download = 'moviepilot-profile.json'
    link.click()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  }

  async function readFile(file: File) {
    if (busy.value) return
    payload.value = ''
    selectedFile.value = file.name
    await run(async (request) => {
      if (file.size > MAX_PROFILE_BYTES) {
        throw { code: 'profile_export', message: t('profileFileTooLarge') }
      }
      const value = await file.text()
      if (request === generation) payload.value = value
    })
  }

  async function review() {
    const value = payload.value
    preview.value = null
    result.value = null
    confirmed.value = false
    reviewedPayload = null
    await run(async (request) => {
      const response = await api({ type: 'preview_profile_import', args: { payload: value } })
      if (request === generation) {
        preview.value = response
        reviewedPayload = value
      }
    })
  }

  async function confirm() {
    const value = reviewedPayload
    const response = preview.value
    if (!value || !response || value !== payload.value || !confirmed.value) return
    await run(async (request) => {
      const imported = await api({
        type: 'import_profile',
        args: { payload: value, revision: response.revision, confirmed: true },
      })
      if (request === generation) {
        result.value = imported
        preview.value = null
        reviewedPayload = null
        confirmed.value = false
        props.onImported?.()
      }
    })
  }

  const renderContent = () =>
    createElement(ProfileTransfer, {
      payload: payload.value,
      exported: exported.value,
      preview: preview.value,
      result: result.value,
      confirmed: confirmed.value,
      busy: busy.value,
      error: failureText.value,
      desktop,
      selectedFile: selectedFile.value,
      payloadBytes: payloadBytes.value,
      changePayload: (value) => {
        payload.value = value
        selectedFile.value = ''
      },
      setConfirmed: (value) => {
        confirmed.value = value
      },
      read: readFile,
      exportProfile,
      download: downloadProfile,
      review,
      apply: confirm,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default ProfileTransferPanel
