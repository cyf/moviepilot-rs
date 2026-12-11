import { Button, Checkbox } from '@fluentui/react-components'
import { DeleteRegular } from '@fluentui/react-icons'
import './plan-approval.css'

export function PlanApproval({
  discard,
  approved,
  locked,
  ready,
  confirmation,
  label,
  setApproved,
  apply,
}: {
  discard?: boolean
  approved: boolean
  locked: boolean
  ready: boolean
  confirmation: string
  label: string
  setApproved: (value: boolean) => void
  apply: () => void
}) {
  return (
    <div className="music-plan-approval">
      <Checkbox
        label={confirmation}
        checked={approved}
        disabled={locked}
        onChange={(_, { checked }) => setApproved(checked === true)}
      />
      <Button
        appearance={discard ? 'secondary' : 'primary'}
        icon={discard ? <DeleteRegular /> : undefined}
        disabled={!ready}
        onClick={apply}
      >
        {label}
      </Button>
    </div>
  )
}
