import { execFileSync } from 'node:child_process'
import { randomBytes } from 'node:crypto'

const suite = process.argv[2]
const desktop = 'moviepilot-desktop'
process.env.MOVIEPILOT_VAULT_KEY = randomBytes(32).toString('hex')

function test(...targets: string[]) {
  execFileSync('cargo', ['test', '--locked', '--workspace', '--exclude', desktop, '--no-fail-fast', ...targets], {
    stdio: 'inherit',
  })
}

if (suite === 'unit') {
  test('--lib', '--bins', '--examples')
  test('--doc')
} else {
  const [index, count] = suite.split('/').map(Number)
  if (!Number.isInteger(index) || !Number.isInteger(count) || index < 1 || index > count) {
    throw new Error('Expected unit or a one-based shard such as 1/3')
  }
  // Select targets before compilation so each runner links only its own integration binaries.
  const { packages }: { packages: { name: string; targets: { kind: string[]; name: string }[] }[] } = JSON.parse(
    execFileSync('cargo', ['metadata', '--locked', '--no-deps', '--format-version', '1'], { encoding: 'utf8' }),
  )
  const names = packages
    .filter((pkg) => pkg.name !== desktop)
    .flatMap((pkg) => pkg.targets.filter((target) => target.kind.includes('test')).map((target) => target.name))
  // Cargo selects matching targets across all workspace packages by name.
  const selected = [...new Set(names)].sort().filter((_, i) => i % count === index - 1)
  if (!selected.length) throw new Error('Empty integration test shard')
  test(...selected.flatMap((name) => ['--test', name]))
}
