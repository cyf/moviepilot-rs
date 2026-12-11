import type { TranslationKey } from '@/shared/i18n'

export const musicProcessingErrorKeys: Record<string, TranslationKey> = {
  music_processing_policy: 'musicProcessingPolicyInvalid',
  music_processing_revision: 'musicProcessingPolicyChanged',
  music_processing_disabled: 'musicProcessingDisabled',
  music_processing_scope: 'musicProcessingScope',
  music_processing_changed: 'musicProcessingStale',
  music_processing_identity: 'musicProcessingIdentity',
  music_processing_confirmation: 'musicProcessingConfirmation',
  music_processing_state: 'musicProcessingStateError',
  music_processing_partial: 'musicProcessingPartial',
  music_processing_interrupted: 'musicProcessingInterrupted',
  music_processing_not_found: 'musicProcessingNotFound',
}
