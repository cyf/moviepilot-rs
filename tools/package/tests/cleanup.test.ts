import assert from 'node:assert/strict'
import { test } from 'node:test'
import { findDeletions } from '../cleanup.ts'

function digest(id: number) {
  return `sha256:${id.toString(16).padStart(64, '0')}`
}

function version(id: number, tags: string[] = []) {
  return { id, name: digest(id), metadata: { container: { tags } } }
}

test('retains release tags and the manifests that their indexes reference', async () => {
  const versions = [
    version(1, ['nightly', 'sha-current']),
    version(2, ['v1.0.0']),
    version(3, ['v1.0.1-beta.2']),
    version(4, ['sha-old']),
    version(5),
    version(6),
    version(7),
    version(8, ['v1.0.1-beta']),
  ]
  const children = new Map([
    [digest(1), [digest(5)]],
    [digest(5), [digest(6)]],
    [digest(8), [digest(5)]],
  ])
  const deleted = await findDeletions(versions, [], async (digest) => ({
    digest,
    children: children.get(digest) ?? [],
  }))
  assert.deepEqual(
    deleted.map(({ id }) => id),
    [4, 7],
  )
})

test('retains the live nightly even if the package API has not yet updated its tags', async () => {
  const deleted = await findDeletions([version(1, ['sha-current']), version(2)], ['nightly'], async () => ({
    digest: digest(1),
    children: [],
  }))
  assert.deepEqual(
    deleted.map(({ id }) => id),
    [2],
  )
})

test('fails the plan if a retained manifest cannot be inspected', async () => {
  await assert.rejects(
    findDeletions([version(1, ['nightly']), version(2)], [], async () => {
      throw new Error('Registry unavailable')
    }),
    /Registry unavailable/,
  )
})
