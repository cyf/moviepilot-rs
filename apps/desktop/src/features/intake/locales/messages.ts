import type { TranslationKey } from '@/shared/i18n'

export const intakeErrorKeys: Record<string, TranslationKey> = {
  validation: 'intakeErrorPolicy',
  intake_changed: 'intakeErrorChanged',
  intake_source_changed: 'intakeErrorFileChanged',
  intake_root_changed: 'intakeErrorRoot',
  intake_path: 'intakeErrorScope',
  intake_state: 'intakeErrorState',
  intake_identity: 'intakeErrorCandidate',
  intake_confirmation: 'intakeErrorConfirmation',
  intake_overlap: 'intakeErrorOverlap',
  intake_limit: 'intakeErrorLimit',
  intake_ambiguous: 'intakeErrorAmbiguous',
  intake_baseline: 'intakeBaselineHint',
  intake_generic_execution: 'intakeErrorGeneric',
  intake_scrape_owned: 'intakeErrorGeneric',
  collision: 'intakeErrorCollision',
  not_found: 'intakeErrorMissing',
  intake_interrupted: 'intakeErrorInterrupted',
}
