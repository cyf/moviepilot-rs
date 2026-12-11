import { createElement } from 'react'
import { createPortal } from 'react-dom'
import { api, errorMessage } from '@/shared/api/client'
import type {
  CommandResults,
  MusicAlbum,
  MusicAlbumDetails,
  MusicArtist,
  MusicCueTrackBinding,
  MusicLibraryFile,
  MusicRecognitionReview,
  MusicRelease,
  MusicTrack,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState, shallowState } from '@/shared/controller'
import AlbumEditions from './AlbumEditions'
import ArtistCatalog from './ArtistCatalog'
import MusicCueEvidence from './MusicCueEvidence'
import MusicEvidenceComparison from './MusicEvidenceComparison'
import { RecognitionView } from './RecognitionView'

const MusicRecognition = component<
  { file: MusicLibraryFile } & { onClose?: (...args: []) => unknown } & { onChanged?: (...args: []) => unknown }
>((scope, props) => {
  type Selection = { file_id: string; album_id: string; release_id: string; track_id: string }
  type Mutation =
    | { kind: 'save'; review_id: string; correction: boolean }
    | { kind: 'remove'; file_id: string; revision: string }

  const { t, locale } = desktopStrings()
  const cueHost = shallowState<HTMLDivElement | null>(null)
  const artistHost = shallowState<HTMLDivElement | null>(null)
  const editionsHost = shallowState<HTMLDivElement | null>(null)
  const comparisonHost = shallowState<HTMLDivElement | null>(null)
  const setCueHost = (element: HTMLDivElement | null) => {
    cueHost.value = element
  }
  const setArtistHost = (element: HTMLDivElement | null) => {
    artistHost.value = element
  }
  const setEditionsHost = (element: HTMLDivElement | null) => {
    editionsHost.value = element
  }
  const setComparisonHost = (element: HTMLDivElement | null) => {
    comparisonHost.value = element
  }
  const state = observableState<CommandResults['music_recognition'] | null>(null)
  const stateBusy = observableState(false)
  const stateFailure = observableState<unknown>(null)
  const query = observableState('')
  const results = observableState<CommandResults['music_recognition_candidates'] | null>(null)
  const appliedQuery = observableState<string | null>(null)
  const attemptedSearch = observableState({ query: null as string | null, page: 1, fingerprint: false })
  const appliedFingerprint = observableState(false)
  const resultTitle = derived(() =>
    appliedFingerprint.value
      ? t('musicRecognitionFingerprintResults')
      : appliedQuery.value
        ? t('musicRecognitionResults', { query: appliedQuery.value })
        : t('musicRecognitionTagResults'),
  )
  const searchBusy = observableState(false)
  const searchFailure = observableState<unknown>(null)
  const browsedArtist = observableState<MusicArtist | null>(null)
  const album = observableState<MusicAlbumDetails | null>(null)
  const albumBusy = observableState(false)
  const albumFailure = observableState<unknown>(null)
  const attemptedAlbum = observableState<{ item: MusicAlbum; releaseId: string | null } | null>(null)
  const target = observableState<Selection | null>(null)
  const selectedCueTrack = observableState<number | null>(null)
  const review = observableState<MusicRecognitionReview | null>(null)
  const reviewBusy = observableState(false)
  const reviewFailure = observableState<unknown>(null)
  const expired = observableState(false)
  const approved = observableState(false)
  const correction = observableState(false)
  const removeApproved = observableState(false)
  const mutating = observableState(false)
  const mutationFailure = observableState<unknown>(null)
  const attemptedMutation = observableState<Mutation | null>(null)
  const notice = observableState<'saved' | 'removed' | null>(null)
  let stateVersion = 0,
    searchVersion = 0,
    albumVersion = 0,
    reviewVersion = 0
  let disposed = false
  let expirationTimer: ReturnType<typeof setTimeout> | undefined
  const observed = derived(() => state.value?.file ?? props.file)
  const cueTracks = derived(() => {
    const cue = observed.value.evidence.cue
    if (!cue) return []
    const filename = observed.value.evidence.filename.name.toLowerCase()
    return cue.tracks.filter((track) => {
      const referenced = cue.files[track.file_index]?.name.split(/[\\/]/).at(-1)
      return referenced?.toLowerCase() === filename
    })
  })
  const cueSelectable = derived(() => cueTracks.value.length > 0)
  const cueSeparateBinding = derived(() => observed.value.evidence.cue?.kind === 'image' || cueTracks.value.length > 1)
  const cueBlocked = derived(
    () =>
      !cueSelectable.value &&
      observed.value.evidence.warnings.some((item) =>
        ['cue_not_supported', 'cue_invalid', 'cue_limit', 'cue_logical_tracks', 'cue_unmatched'].includes(item.code),
      ),
  )
  const cueWarning = derived(() => {
    const warning = observed.value.evidence.warnings.find((item) =>
      ['cue_not_supported', 'cue_invalid', 'cue_limit', 'cue_logical_tracks', 'cue_unmatched'].includes(item.code),
    )
    return warning ? `musicAudioWarning_${warning.code}` : null
  })
  const binding = derived(() => state.value?.binding ?? null)
  const sourceReady = derived(() => state.value != null && !stateBusy.value && !stateFailure.value)
  const observedTags = (key: 'title' | 'artists' | 'album') =>
    observed.value.evidence.tags
      .filter((tag) => tag.key === key)
      .flatMap((tag) => tag.values)
      .join(' · ') || t('musicUnknown')
  const selectedReview = derived(() => {
    const value = review.value,
      selection = target.value
    return (
      value != null &&
      selection != null &&
      value.file_id === props.file.id &&
      value.candidate.album.id === selection.album_id &&
      value.candidate.release.id === selection.release_id &&
      value.candidate.track.id === selection.track_id &&
      (value.cue_track_number ?? null) === selectedCueTrack.value &&
      value.source_signature === state.value?.file.signature
    )
  })
  const canSave = derived(
    () =>
      sourceReady.value &&
      selectedReview.value &&
      review.value?.can_confirm &&
      !expired.value &&
      !reviewBusy.value &&
      !albumBusy.value &&
      !mutating.value &&
      approved.value &&
      (!review.value?.requires_correction || correction.value),
  )
  const canRemove = derived(() => sourceReady.value && binding.value != null && removeApproved.value && !mutating.value)
  const discs = derived(() => {
    const grouped = new Map<number, MusicTrack[]>()
    for (const track of album.value?.tracks ?? [])
      grouped.set(track.disc_number, [...(grouped.get(track.disc_number) ?? []), track])
    return [...grouped.entries()]
      .sort(([a], [b]) => a - b)
      .map(([number, tracks]) => ({ number, tracks: tracks.sort((a, b) => a.position - b.position) }))
  })
  const diagnosticErrorKeys: Record<string, string> = {
    music_recognition_changed: 'musicRecognitionSourceChanged',
    music_recognition_review: 'musicRecognitionErrorReview',
    music_recognition_confirmation: 'musicRecognitionErrorConfirmation',
    music_recognition_blocked: 'musicRecognitionBlocked',
    music_recognition_limit: 'musicRecognitionErrorLimit',
  }
  function reasonText(reason: unknown) {
    const code = reason && typeof reason === 'object' && 'code' in reason ? String(reason.code) : ''
    return diagnosticErrorKeys[code] ? t(diagnosticErrorKeys[code]) : errorMessage(reason)
  }
  function discard(id: string) {
    void api({ type: 'discard_music_recognition', args: { review_id: id } }).catch(() => {})
  }
  function clearReview() {
    reviewVersion++
    if (expirationTimer !== undefined) clearTimeout(expirationTimer)
    expirationTimer = undefined
    if (review.value && !mutating.value) discard(review.value.id)
    review.value = null
    reviewBusy.value = false
    reviewFailure.value = null
    approved.value = false
    correction.value = false
    expired.value = false
    if (attemptedMutation.value?.kind === 'save') {
      attemptedMutation.value = null
      mutationFailure.value = null
    }
  }
  async function loadState(initial = false) {
    const current = ++stateVersion
    clearReview()
    removeApproved.value = false
    stateBusy.value = true
    stateFailure.value = null
    try {
      const response = await api({ type: 'music_recognition', args: { file_id: props.file.id } })
      if (disposed || current !== stateVersion) return
      state.value = response
      if (initial) {
        query.value = response.file.evidence.tags
          .filter((tag) => tag.key === 'album' || tag.key === 'artists')
          .flatMap((tag) => tag.values)
          .join(' ')
          .slice(0, 200)
        if (!response.binding) void search(null)
        selectedCueTrack.value = response.binding?.cue_track_number ?? cueTracks.value[0]?.number ?? null
      }
    } catch (reason) {
      if (!disposed && current === stateVersion) stateFailure.value = reason
    } finally {
      if (!disposed && current === stateVersion) stateBusy.value = false
    }
  }
  async function search(searchQuery: string | null, page = 1, fingerprint = false) {
    const current = ++searchVersion
    attemptedSearch.value = { query: searchQuery, page, fingerprint }
    searchBusy.value = true
    searchFailure.value = null
    try {
      const response = await api({
        type: 'music_recognition_candidates',
        args: { file_id: props.file.id, query: searchQuery, page, ...(fingerprint ? { fingerprint } : {}) },
      })
      if (disposed || current !== searchVersion) return
      results.value = response
      appliedQuery.value = searchQuery
      appliedFingerprint.value = fingerprint
    } catch (reason) {
      if (!disposed && current === searchVersion) searchFailure.value = reason
    } finally {
      if (!disposed && current === searchVersion) searchBusy.value = false
    }
  }
  function canReviewCatalog(source: MusicArtist['source'], id: string, kind: 'artist' | 'album') {
    if (source == null || source === 'musicbrainz') return true
    return kind === 'album' && source === 'doubanmusic' && /^\d{1,16}$/.test(id)
  }
  function chooseArtist(item: MusicArtist) {
    clearReview()
    target.value = null
    browsedArtist.value = item
    albumVersion++
    album.value = null
    albumBusy.value = false
    albumFailure.value = null
  }
  function chooseTaggedEdition(item: MusicAlbumDetails) {
    clearReview()
    target.value = null
    albumVersion++
    album.value = item
    albumBusy.value = false
    albumFailure.value = null
  }
  async function loadAlbum(item: MusicAlbum, releaseId: string | null = null) {
    clearReview()
    target.value = null
    const current = ++albumVersion
    attemptedAlbum.value = { item, releaseId }
    albumBusy.value = true
    albumFailure.value = null
    try {
      const response = releaseId
        ? await api({ type: 'music_album_edition', args: { id: item.id, release_id: releaseId } })
        : await api({ type: 'music_album', args: { id: item.id } })
      if (!disposed && current === albumVersion) album.value = response
    } catch (reason) {
      if (!disposed && current === albumVersion) albumFailure.value = reason
    } finally {
      if (!disposed && current === albumVersion) albumBusy.value = false
    }
  }
  function chooseEdition(item: MusicRelease) {
    if (album.value) void loadAlbum(album.value.album, item.id)
  }
  function chooseTrack(item: MusicTrack) {
    clearReview()
    if (album.value?.selected_release)
      target.value = {
        file_id: props.file.id,
        album_id: album.value.album.id,
        release_id: album.value.selected_release.id,
        track_id: item.id,
      }
  }
  async function preview(selection = target.value) {
    if (!selection || !sourceReady.value || mutating.value) return
    clearReview()
    target.value = selection
    const current = ++reviewVersion
    reviewBusy.value = true
    try {
      const response =
        selectedCueTrack.value == null
          ? await api({ type: 'preview_music_recognition', args: { ...selection } })
          : await api({
              type: 'preview_music_cue_recognition',
              args: { ...selection, cue_track_number: selectedCueTrack.value },
            })
      if (disposed || current !== reviewVersion) {
        discard(response.id)
        return
      }
      review.value = response
      const remaining = Date.parse(response.expires_at) - Date.now()
      expired.value = !Number.isFinite(remaining) || remaining <= 0
      if (!expired.value)
        expirationTimer = setTimeout(
          () => {
            expired.value = true
          },
          Math.min(remaining, 2147483647),
        )
    } catch (reason) {
      if (!disposed && current === reviewVersion) reviewFailure.value = reason
    } finally {
      if (!disposed && current === reviewVersion) reviewBusy.value = false
    }
  }
  function reviewProposal(candidate: MusicRecognitionReview['candidate']) {
    void preview({
      file_id: props.file.id,
      album_id: candidate.album.id,
      release_id: candidate.release.id,
      track_id: candidate.track.id,
    })
  }
  async function mutate(attempt: Mutation) {
    if (
      mutating.value ||
      (attempt.kind === 'save'
        ? !canSave.value || attempt.review_id !== review.value?.id
        : !canRemove.value || attempt.revision !== binding.value?.revision)
    )
      return
    attemptedMutation.value = attempt
    mutating.value = true
    mutationFailure.value = null
    notice.value = null
    try {
      if (attempt.kind === 'save') {
        if (cueSeparateBinding.value) {
          const response = await api({
            type: 'confirm_music_cue_track_recognition',
            args: { review_id: attempt.review_id, confirmed: true, correction: attempt.correction },
          })
          if (disposed || !state.value) return
          state.value = {
            ...state.value,
            cue_bindings: [
              ...(state.value.cue_bindings ?? []).filter(
                (item) => item.binding.cue_track_number !== response.cue_track_number,
              ),
              { binding: response, stale: false },
            ].sort((left, right) => left.binding.cue_track_number - right.binding.cue_track_number),
          }
        } else {
          const response = await api({
            type: 'confirm_music_recognition',
            args: { review_id: attempt.review_id, confirmed: true, correction: attempt.correction },
          })
          if (disposed || !state.value) return
          state.value = { ...state.value, binding: response, binding_stale: false, revision: response.revision }
        }
        notice.value = 'saved'
      } else {
        await api({
          type: 'delete_music_recognition',
          args: { file_id: attempt.file_id, revision: attempt.revision, confirmed: true },
        })
        if (disposed || !state.value) return
        state.value = { ...state.value, binding: null, binding_stale: false }
        notice.value = 'removed'
        await loadState()
      }
      clearReview()
      target.value = null
      removeApproved.value = false
      attemptedMutation.value = null
      props.onChanged?.()
    } catch (reason) {
      if (!disposed) mutationFailure.value = reason
    } finally {
      if (!disposed) mutating.value = false
    }
  }
  function save() {
    if (review.value) void mutate({ kind: 'save', review_id: review.value.id, correction: correction.value })
  }
  function remove() {
    if (binding.value) {
      clearReview()
      void mutate({ kind: 'remove', file_id: props.file.id, revision: binding.value.revision })
    }
  }
  async function removeCue(binding: MusicCueTrackBinding) {
    if (mutating.value || !window.confirm(t('musicCueTrackRemoveConfirm'))) return
    mutating.value = true
    mutationFailure.value = null
    try {
      await api({
        type: 'delete_music_cue_track_recognition',
        args: {
          file_id: binding.file_id,
          cue_track_number: binding.cue_track_number,
          revision: binding.revision,
          confirmed: true,
        },
      })
      if (state.value) {
        state.value = {
          ...state.value,
          cue_bindings: (state.value.cue_bindings ?? []).filter(
            (item) => item.binding.cue_track_number !== binding.cue_track_number,
          ),
        }
      }
      notice.value = 'removed'
      props.onChanged?.()
    } catch (reason) {
      mutationFailure.value = reason
    } finally {
      mutating.value = false
    }
  }
  function close() {
    props.onClose?.()
  }
  scope.mount(() => {
    void loadState(true)
  })
  scope.dispose(() => {
    disposed = true
    stateVersion++
    searchVersion++
    albumVersion++
    clearReview()
  })
  const renderContent = () => {
    const language = locale.value
    const translate = (key: Parameters<typeof t>[0], params: Record<string, string | number> = {}) =>
      t(key, params, { locale: language })
    const enabled = sourceReady.value && !mutating.value
    const currentAlbum = album.value
    const selected = target.value
    const attempt = attemptedMutation.value
    const retry = attemptedSearch.value
    const retryAlbum = attemptedAlbum.value
    return createElement(RecognitionView, {
      observed: observed.value,
      tags: { title: observedTags('title'), artists: observedTags('artists'), album: observedTags('album') },
      state: state.value,
      stateBusy: stateBusy.value,
      stateError: stateFailure.value ? reasonText(stateFailure.value) : '',
      notice: notice.value ? t(notice.value === 'saved' ? 'musicRecognitionSaved' : 'musicRecognitionRemoved') : '',
      cueTracks: cueTracks.value,
      cueWarning: cueBlocked.value ? t(cueWarning.value || 'musicAudioWarning_cue_logical_tracks') : '',
      selectedCueTrack: selectedCueTrack.value,
      selectedTrackId: selected && selected.release_id === currentAlbum?.selected_release?.id ? selected.track_id : '',
      setCueTrack: (number) => {
        if (number !== selectedCueTrack.value) {
          selectedCueTrack.value = number
          clearReview()
        }
      },
      cueHost: setCueHost,
      artistHost: setArtistHost,
      editionsHost: setEditionsHost,
      comparisonHost: setComparisonHost,
      browsedArtist: browsedArtist.value,
      album: currentAlbum,
      albumBusy: albumBusy.value,
      albumError: albumFailure.value ? reasonText(albumFailure.value) : '',
      discs: discs.value,
      chooseTrack,
      showPreview: !!selected,
      review: review.value,
      reviewBusy: reviewBusy.value,
      reviewError: reviewFailure.value ? reasonText(reviewFailure.value) : '',
      selectedReview: selectedReview.value,
      expired: expired.value,
      approved: approved.value,
      correction: correction.value,
      removeApproved: removeApproved.value,
      mutating: mutating.value,
      canRemove: canRemove.value,
      canSave: !!canSave.value,
      mutationError: mutationFailure.value ? reasonText(mutationFailure.value) : '',
      canRetryMutation: !!attempt && !!(attempt.kind === 'save' ? canSave.value : canRemove.value),
      setApproved: (value) => {
        approved.value = value
      },
      setCorrection: (value) => {
        correction.value = value
      },
      setRemoveApproved: (value) => {
        removeApproved.value = value
      },
      reload: () => void loadState(),
      retryState: () => void loadState(!state.value),
      retryAlbum: () => {
        if (retryAlbum) void loadAlbum(retryAlbum.item, retryAlbum.releaseId)
      },
      retryMutation: () => {
        if (attempt) void mutate(attempt)
      },
      preview: () => void preview(),
      save,
      remove,
      removeCue,
      close,
      date: (value) => new Date(value).toLocaleString(language),
      t: translate,
      candidates: {
        enabled,
        query: query.value,
        setQuery: (value) => {
          query.value = value
        },
        search,
        searchedQuery: appliedQuery.value,
        fingerprint: appliedFingerprint.value,
        allowFingerprint:
          !observed.value.evidence.cue && !cueWarning.value && !!observed.value.evidence.properties?.duration_ms,
        resultTitle: resultTitle.value,
        results: results.value,
        busy: searchBusy.value,
        error: searchFailure.value ? reasonText(searchFailure.value) : '',
        retry: () => void search(retry.query, retry.page, retry.fingerprint),
        review: reviewProposal,
        canBrowse: canReviewCatalog,
        artist: chooseArtist,
        album: loadAlbum,
        edition: chooseTaggedEdition,
        t: translate,
      },
    })
  }
  return () => {
    const renderedCueHost = cueHost.value
    const renderedObserved = observed.value
    const renderedSelectedCueTrack = selectedCueTrack.value
    const renderedArtistHost = artistHost.value
    const renderedBrowsedArtist = browsedArtist.value
    const renderedEditionsHost = editionsHost.value
    const renderedAlbum = album.value
    const renderedComparisonHost = comparisonHost.value
    const renderedReview = review.value
    return (
      <>
        <div>{renderContent()}</div>
        {renderedCueHost && renderedObserved.evidence.cue
          ? createPortal(
              <MusicCueEvidence cue={renderedObserved.evidence.cue} selectedTrackNumber={renderedSelectedCueTrack} />,
              renderedCueHost,
            )
          : null}
        {renderedArtistHost && renderedBrowsedArtist
          ? createPortal(
              <ArtistCatalog key={renderedBrowsedArtist.id} artistId={renderedBrowsedArtist.id} onAlbum={loadAlbum} />,
              renderedArtistHost,
            )
          : null}
        {renderedEditionsHost && renderedAlbum
          ? createPortal(
              <AlbumEditions
                key={renderedAlbum.album.id}
                albumId={renderedAlbum.album.id}
                selected={renderedAlbum.selected_release}
                onSelect={chooseEdition}
              />,
              renderedEditionsHost,
            )
          : null}
        {renderedComparisonHost && renderedReview
          ? createPortal(<MusicEvidenceComparison diagnostics={renderedReview.diagnostics} />, renderedComparisonHost)
          : null}
      </>
    )
  }
})
export default MusicRecognition
