import type { MusicRecordingResourceCandidate, MusicResourceCandidate } from '@/shared/api/generated'
import { useTranslation } from '@/shared/i18n/useTranslation'
import { AcquireResults } from './AcquireResults'

type Candidate = MusicResourceCandidate | MusicRecordingResourceCandidate
type Props<C extends Candidate> = {
  candidates: readonly C[]
  selectable: (candidate: C) => boolean
  size: (bytes: number) => string
  matchStatus: (status: C['matching']['status']) => string
  matchReason: (reason: C['matching']['reasons'][number]) => string
  policyReason: (reason: C['policy_evaluation']['reasons'][number]) => string
  audioConflict: (conflict: C['audio']['conflicts'][number]) => string
  onSelect?: (candidate: C) => void
}

export default function AcquireResultRows<C extends Candidate>({ onSelect, ...props }: Props<C>) {
  const { t } = useTranslation()
  return (
    <div className="shell-component">
      <AcquireResults<C> {...props} select={(candidate) => onSelect?.(candidate)} t={t} />
    </div>
  )
}
