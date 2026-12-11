import type { TranslationKey } from '@/shared/i18n'

export const recordingSubscriptionErrorKeys: Record<string, TranslationKey> = {
  music_recording_subscription_changed: 'recordingSubscriptionStale',
  music_recording_subscription_duplicate: 'recordingSubscriptionDuplicate',
  music_recording_subscription_policy: 'recordingSubscriptionError',
  music_recording_subscription_interrupted: 'recordingSubscriptionInterrupted',
  music_recording_subscription_search_disabled: 'recordingSubscriptionDisabled',
  music_recording_subscription_limit: 'recordingSubscriptionLimit',
  music_recording_subscription_pending: 'recordingSubscriptionPendingReview',
  music_recording_subscription_baseline_changed: 'recordingSubscriptionBaselineChanged',
  music_recording_subscription_history_changed: 'recordingSubscriptionAcceptanceStale',
  music_recording_subscription_history_not_found: 'recordingSubscriptionAcceptanceMissing',
  music_recording_subscription_restore_conflict: 'recordingSubscriptionRestoreConflict',
}
