import assert from 'node:assert/strict'
import { test } from 'node:test'
import { clean, retention } from '../release-assets.ts'

function release(id: number, tag = `v0.0.1-beta.${id}`) {
  return {
    id,
    tag_name: tag,
    draft: false,
    prerelease: true,
    published_at: new Date(Date.UTC(2026, 0, id)).toISOString(),
    immutable: false,
  }
}

const betas = [3, 1, 6, 4, 5, 2].map((id) => release(id))

test('keeps five published Betas by publication date across versions and ignores repeated pages', () => {
  const releases = [...betas, ...betas, release(7, 'v1.0.0-beta'), release(8, 'v1.0.0-beta.2')]
  const plan = retention(releases, 'v1.0.0-beta.2')
  assert.deepEqual(
    plan?.keep.map((item) => item.id),
    [8, 7, 6, 5, 4],
  )
  assert.deepEqual(
    plan?.prune.map((item) => item.id),
    [3, 2, 1],
  )
  assert.deepEqual(retention(betas.slice(0, 5))?.prune, [])
})

test('excludes stable releases, drafts, other prereleases, unpublished and immutable assets', () => {
  const releases = [
    ...betas,
    { ...release(1), immutable: true },
    { ...release(7), prerelease: false },
    { ...release(8), draft: true },
    { ...release(9), published_at: null },
    release(10, 'v1.0.0'),
    release(11, 'v1.0.0-rc.1'),
    release(12, 'v1.0.0-beta.other'),
  ]
  assert.deepEqual(retention(releases)?.prune, [])
  assert.equal(retention(releases, 'v1.0.0'), null)
  assert.equal(retention(releases, 'v0.0.1-beta.8'), null)
})

test('preview is read only and cleanup deletes only asset IDs after rechecking the release', () => {
  const deleted: string[] = []
  const base = 'repos/example/project/releases'
  const current = release(1)
  function api(...args: string[]) {
    if (args[0] === '--paginate') {
      if (args[1] === `${base}?per_page=100`) return betas.map((item) => JSON.stringify(item)).join('\n')
      assert.equal(args[1], `${base}/1/assets?per_page=100`)
      return '123\n456\n'
    }
    if (args[0] === `${base}/1`) return JSON.stringify(current)
    assert.deepEqual(args.slice(0, 2), ['--method', 'DELETE'])
    deleted.push(args[2])
    return ''
  }
  clean('example/project', true, undefined, api)
  clean('example/project', false, 'v1.0.0', api)
  assert.deepEqual(deleted, [])
  clean('example/project', false, release(6).tag_name, api)
  assert.deepEqual(deleted, [`${base}/assets/123`, `${base}/assets/456`])
  current.prerelease = false
  assert.throws(() => clean('example/project', false, undefined, api), /Release changed/)
  assert.equal(deleted.length, 2)
})
