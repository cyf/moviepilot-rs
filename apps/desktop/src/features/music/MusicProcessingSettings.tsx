import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MusicProcessingPolicy, MusicProcessingSettings, MusicTagPolicy } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { musicProcessingErrorKeys } from './locales/processing'
import { ProcessingSettingsView } from './ProcessingSettingsView'

const MusicProcessingSettingsPanel = component<{ revision: number } & { onChanged?: (...args: []) => unknown }>(
  (scope, props) => {
    const { t, locale } = desktopStrings()
    const saved = observableState<MusicProcessingSettings | null>(null)
    const draft = observableState<MusicProcessingPolicy>({
      enabled: false,
      source_roots: [],
      destination_root: '',
      template: '',
      include_companions: true,
      tag_policy: 'skip',
      refresh_media_servers: true,
    })
    const roots = observableState('')
    const approved = observableState(false)
    const loading = observableState(false)
    const saving = observableState(false)
    const failure = observableState<unknown>(null)
    const savedNotice = observableState(false)
    const remoteChanged = observableState(false)
    const tagPolicies: MusicTagPolicy[] = ['skip', 'missing_only', 'overwrite']
    let generation = 0
    let disposed = false
    const policy = derived<MusicProcessingPolicy>(() => ({
      ...draft.value,
      source_roots: [
        ...new Set(
          roots.value
            .split(/\r?\n/)
            .map((path) => path.trim())
            .filter(Boolean),
        ),
      ],
      destination_root: draft.value.destination_root.trim(),
    }))
    const draftKey = derived(() => JSON.stringify(policy.value))
    const dirty = derived(() => saved.value != null && draftKey.value !== JSON.stringify(saved.value.policy))
    const enabling = derived(() => policy.value.enabled && !saved.value?.policy.enabled)
    const valid = derived(
      () =>
        !policy.value.enabled ||
        (policy.value.source_roots.length > 0 && !!policy.value.destination_root && !!policy.value.template.trim()),
    )
    const canSave = derived(
      () =>
        desktop &&
        saved.value != null &&
        dirty.value &&
        valid.value &&
        !saving.value &&
        !loading.value &&
        !remoteChanged.value &&
        (!enabling.value || approved.value),
    )
    function message(reason: unknown) {
      const code = reason && typeof reason === 'object' && 'code' in reason ? String(reason.code) : ''
      return musicProcessingErrorKeys[code] ? t(musicProcessingErrorKeys[code]) : errorMessage(reason)
    }
    function validSettings(value: MusicProcessingSettings): boolean {
      return (
        !!value?.revision &&
        typeof value.policy?.enabled === 'boolean' &&
        Array.isArray(value.policy.source_roots) &&
        typeof value.policy.destination_root === 'string' &&
        typeof value.policy.template === 'string' &&
        tagPolicies.includes(value.policy.tag_policy)
      )
    }
    function adopt(value: MusicProcessingSettings) {
      saved.value = value
      draft.value = { ...value.policy, source_roots: [...value.policy.source_roots] }
      roots.value = value.policy.source_roots.join('\n')
      approved.value = false
      remoteChanged.value = false
    }
    async function load(replace = false) {
      if (!desktop || saving.value || disposed) return
      const current = ++generation
      const draftAtStart = draftKey.value
      loading.value = true
      failure.value = null
      if (replace) savedNotice.value = false
      try {
        const response = await api({ type: 'music_processing_policy' })
        if (disposed || current !== generation) return
        if (!validSettings(response)) {
          if (saved.value) throw new Error(t('musicProcessingUnavailable'))
          return
        }
        if (!saved.value || (draftAtStart === draftKey.value && (replace || !dirty.value))) adopt(response)
        else if (saved.value.revision !== response.revision) remoteChanged.value = true
      } catch (reason) {
        if (!disposed && current === generation) failure.value = reason
      } finally {
        if (!disposed && current === generation) loading.value = false
      }
    }
    async function save() {
      if (!canSave.value || !saved.value) return
      const submitted = { ...policy.value, source_roots: [...policy.value.source_roots] }
      const submittedKey = draftKey.value
      const expectedRevision = saved.value.revision
      const current = ++generation
      saving.value = true
      loading.value = false
      failure.value = null
      savedNotice.value = false
      try {
        const response = await api({
          type: 'save_music_processing_policy',
          args: { policy: submitted, expected_revision: expectedRevision },
        })
        if (disposed || current !== generation) return
        if (!validSettings(response)) throw new Error(t('musicProcessingUnavailable'))
        if (draftKey.value === submittedKey) adopt(response)
        else {
          saved.value = response
          remoteChanged.value = false
        }
        savedNotice.value = true
        props.onChanged?.()
      } catch (reason) {
        if (disposed || current !== generation) return
        failure.value = reason
        if (reason && typeof reason === 'object' && 'code' in reason && reason.code === 'music_processing_revision')
          remoteChanged.value = true
      } finally {
        if (!disposed && current === generation) saving.value = false
      }
    }
    scope.watch(
      () => props.revision,
      () => void load(),
      { immediate: true },
    )
    scope.watch(enabling, () => {
      approved.value = false
    })
    scope.dispose(() => {
      disposed = true
      generation++
    })
    const renderContent = () => {
      const language = locale.value
      return createElement(ProcessingSettingsView, {
        policy: saved.value ? { ...draft.value } : null,
        revision: saved.value?.revision ?? '',
        roots: roots.value,
        setRoots: (value) => {
          roots.value = value
        },
        update: (values) => {
          draft.value = { ...draft.value, ...values }
        },
        tagPolicies,
        enabling: enabling.value,
        approved: approved.value,
        setApproved: (value) => {
          approved.value = value
        },
        error: failure.value ? message(failure.value) : remoteChanged.value ? t('musicProcessingPolicyChanged') : '',
        notice: savedNotice.value ? t(dirty.value ? 'musicProcessingNewerDraft' : 'musicProcessingSaved') : '',
        canSave: canSave.value,
        saving: saving.value,
        loading: loading.value,
        save,
        reload: () => void load(true),
        t: (key, params = {}) => t(key, params, { locale: language }),
      })
    }
    return () => {
      return <div>{renderContent()}</div>
    }
  },
)
export default MusicProcessingSettingsPanel
