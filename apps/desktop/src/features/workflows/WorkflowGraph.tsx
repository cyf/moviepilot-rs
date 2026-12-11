import type { Workflow, WorkflowNodeRun } from '@/shared/api/generated'
import type { Translate } from './WorkflowList'

export function WorkflowGraph({
  workflow,
  states,
  t,
}: {
  workflow: Workflow
  states?: WorkflowNodeRun[]
  t: Translate
}) {
  const levels = new Map(workflow.nodes.map((node) => [node.id, 0]))
  // Bounded layout also remains usable while an incomplete graph is being edited.
  for (let pass = 0; pass < workflow.nodes.length; pass++) {
    let changed = false
    for (const edge of workflow.edges) {
      if (!levels.has(edge.source) || !levels.has(edge.target)) continue
      const level = Math.min((levels.get(edge.source) ?? 0) + 1, workflow.nodes.length - 1)
      if (level > (levels.get(edge.target) ?? 0)) {
        levels.set(edge.target, level)
        changed = true
      }
    }
    if (!changed) break
  }
  const rows = new Map<number, number>()
  const nodes = workflow.nodes.map((node, index) => {
    const level = levels.get(node.id) ?? 0,
      row = rows.get(level) ?? 0
    rows.set(level, row + 1)
    const label = node.name || t(`action_${node.action.kind}`)
    return {
      ...node,
      label,
      index,
      x: 20 + level * 235,
      y: 20 + row * 100,
      state: states?.find((state) => state.node_id === node.id)?.state,
    }
  })
  const graph = {
    nodes,
    width: Math.max(260, ...nodes.map((node) => node.x + 220)),
    height: Math.max(110, ...nodes.map((node) => node.y + 90)),
    edges: workflow.edges.flatMap((edge, index) => {
      const from = nodes.find((node) => node.id === edge.source),
        to = nodes.find((node) => node.id === edge.target)
      return from && to ? [{ ...edge, index, from, to }] : []
    }),
  }
  return (
    <div className="workflow-graph" role="img" aria-label={t('workflowGraph')}>
      <svg aria-hidden="true" viewBox={`0 0 ${graph.width} ${graph.height}`} width={graph.width} height={graph.height}>
        <title>{t('workflowGraph')}</title>
        {graph.edges.map(({ index, from, to, condition }) => (
          <g key={index} className="workflow-edge">
            <path
              d={`M ${from.x + 190} ${from.y + 32} C ${from.x + 218} ${from.y + 32}, ${to.x - 28} ${to.y + 32}, ${to.x} ${to.y + 32}`}
            />
            <text x={from.x + 196} y={from.y + 22}>
              {condition === 'failure' ? '!' : condition === 'always' ? '±' : '✓'}
            </text>
            <title>
              {t(
                condition === 'failure'
                  ? 'workflowFailure'
                  : condition === 'always'
                    ? 'workflowAlways'
                    : 'workflowSuccess',
              )}
            </title>
          </g>
        ))}
        {graph.nodes.map((node) => (
          <g
            key={node.id}
            className={node.state ? `workflow-graph-node ${node.state}` : 'workflow-graph-node'}
            transform={`translate(${node.x},${node.y})`}
          >
            <rect width="190" height="65" rx="7" />
            <text x="12" y="25">
              {node.index + 1}. {node.label.length > 22 ? `${node.label.slice(0, 21)}…` : node.label}
            </text>
            {(node.state || node.name) && (
              <text x="12" y="48" className="graph-state">
                {node.state ? t(`nodeState_${node.state}`) : t(`action_${node.action.kind}`)}
              </text>
            )}
            <title>{node.label}</title>
          </g>
        ))}
      </svg>
    </div>
  )
}
