// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for the package check: the repository's own packages pass, and
 * each rule catches what it is for, on a copy of a real package in a
 * temporary repository with a stand-in checkout of the intakes repository,
 * in the layout it has as mesher-hooks or as mesher-intakes.
 */

import { test } from 'node:test'
import assert from 'node:assert/strict'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

import {
  LAYOUTS,
  REPO,
  cargoVersion,
  checkCatalog,
  checkPackage,
  checkRepository,
  iconProblem,
  intakesCheckout,
  isCron,
  isJsonPointer,
  isSafePath,
  localFetchers,
  main,
  pointer,
  schemaHas,
  secretProblems,
  unsupportedKeywords,
  validateSchema,
} from '../scripts/check-packages.mjs'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const NAME = 'pr-ci-loop'

const [INTAKES, HOOKS] = LAYOUTS

/**
 * Writes a checkout at `dir` in `layout`, of intakes with the events `sent`
 * names, each described by a `file`: mesher-intakes keeps the name hook.json.
 */
function writeIntakes(dir, layout, sent, file = 'hook.json') {
  const manifests = Object.entries(sent).map(([name, events]) => {
    const manifest = `${layout.key}/${name}/${file}`
    mkdirSync(dirname(join(dir, manifest)), { recursive: true })
    writeFileSync(join(dir, manifest), JSON.stringify({ name, events: events.map((event) => ({ name: event })) }))
    return { manifest }
  })
  writeFileSync(join(dir, layout.index), JSON.stringify({ manifestVersion: 1, [layout.key]: manifests }))
}

const SENT = { github: ['ci.failed', 'issue.opened'], buildkite: ['build.failed'], circleci: ['workflow.failed'] }

/** A repository with one package (a copy of pr-ci-loop) and, in `layout`, the intakes it triggers on. */
function fixture(layout = HOOKS) {
  const root = mkdtempSync(join(tmpdir(), 'check-packages-'))
  const dir = join(root, 'workflows', NAME)
  const from = join(ROOT, 'workflows', NAME)
  cpSync(from, dir, {
    recursive: true,
    filter: (src) => !['src', 'fixtures'].includes(src.slice(from.length + 1).split('/')[0]),
  })
  writeFileSync(join(root, 'mesher-workflows.json'), JSON.stringify({
    manifestVersion: 1,
    workflows: [{ package: `workflows/${NAME}/workflow.json` }],
  }))
  const intakesDir = join(root, 'checkout')
  writeIntakes(intakesDir, layout, SENT)
  const file = join(dir, 'workflow.json')
  return {
    root,
    dir,
    file,
    intakesDir,
    connectorsDir: fakeConnectors(root),
    pkg: () => JSON.parse(readFileSync(file, 'utf8')),
    manifest: () => JSON.parse(readFileSync(join(dir, 'manifest.json'), 'utf8')),
    write: (path, value) => writeFileSync(join(dir, path), typeof value === 'string' ? value : JSON.stringify(value)),
    rules: () => checkRepository(root, { intakesDir }).map((p) => `${p.rule} ${p.path}`),
    done: () => rmSync(root, { recursive: true, force: true }),
  }
}

/**
 * A stand-in for a mesher-connectors checkout in `root`: a catalog builder
 * whose `readWorkflow` reads the package and its manifest through the
 * fetchers it is given, at the tag they answer, and refuses a manifest
 * with no icons, as catalog-rules.mjs does.
 */
function fakeConnectors(root) {
  const dir = join(root, 'connectors')
  mkdirSync(join(dir, 'scripts'), { recursive: true })
  writeFileSync(join(dir, 'catalog.json'), JSON.stringify({ repositories: [{ full_name: 'meshersh/mesher-connectors' }] }))
  writeFileSync(join(dir, 'hooks-catalog.json'), JSON.stringify({ repositories: [{ full_name: 'meshersh/mesher-hooks' }] }))
  writeFileSync(join(dir, 'scripts', 'workflow-rules.mjs'), `
export function parseWorkflowIndex(source) {
  const doc = JSON.parse(source)
  if (!Array.isArray(doc.workflows)) return { ok: false, violations: [{ path: '/workflows', rule: 'index-shape', message: 'no workflows' }] }
  return { ok: true, workflows: doc.workflows.map((entry) => entry.package) }
}
export const describeViolation = ({ path, rule, message }) => \`\${path || '/'}: \${message} [\${rule}]\`
`)
  writeFileSync(join(dir, 'scripts', 'build-workflows-catalog.mjs'), `
export const connectorIndex = (catalog) => new Map(catalog.repositories.map((row) => [row.full_name, new Map()]))
export const hookIndex = (catalog) => new Map(catalog.repositories.map((row) => [row.full_name, new Map()]))
export async function readWorkflow(repo, path, { fetchJson, fetchText }, catalogs) {
  if (catalogs.connectors.size !== 1 || catalogs.hooks.size !== 1) throw new Error('no catalogs')
  const pkg = JSON.parse(await fetchText(\`https://raw.githubusercontent.com/\${repo.fullName}/main/\${path}\`))
  const [{ ref }] = await fetchJson(\`https://api.github.com/repos/\${repo.fullName}/git/matching-refs/tags/\${pkg.name}-v\`)
  const tag = ref.slice('refs/tags/'.length)
  const release = await fetchJson(\`https://api.github.com/repos/\${repo.fullName}/releases/tags/\${encodeURIComponent(tag)}\`)
  if (release.assets[0].name !== \`\${pkg.name}.wasm\`) throw new Error('no asset')
  const at = path.split('/').slice(0, -1).join('/')
  const manifest = JSON.parse(await fetchText(\`https://raw.githubusercontent.com/\${repo.fullName}/refs/tags/\${tag}/\${at}/\${pkg.manifest}\`))
  if (!Array.isArray(manifest.icons)) return { ok: false, tag, violations: [{ path: '/manifest', rule: 'package-manifest', message: '"icons" is required' }] }
  return { ok: true, workflow: { name: pkg.name, tag } }
}
`)
  return dir
}

/** Runs `change` on a fresh fixture's package and returns the rules broken. */
function broken(change, layout) {
  const f = fixture(layout)
  try {
    const pkg = f.pkg()
    const manifest = f.manifest()
    change({ pkg, manifest, f })
    f.write('workflow.json', pkg)
    f.write('manifest.json', manifest)
    return f.rules()
  } finally {
    f.done()
  }
}

test('the repository passes', () => {
  const intakesDir = intakesCheckout([], process.env, ROOT)
  const f = fixture()
  try {
    assert.deepEqual(f.rules(), [])
    // Every real package passes the rules that need no intakes checkout.
    const rules = checkRepository(ROOT, { intakesDir }).map((p) => p.rule)
    assert.deepEqual(rules.filter((rule) => rule !== 'package-unknown-hook'), [])
  } finally {
    f.done()
  }
})

test('the package shape', () => {
  assert.deepEqual(broken(({ pkg }) => { pkg.extra = 1; pkg.manifestVersion = 2 }), [
    'package-shape /extra', 'package-shape /manifestVersion',
  ])
  assert.deepEqual(broken(({ f }) => f.write('workflow.json', '{')), [])
  const f = fixture()
  try {
    f.write('workflow.json', '{')
    assert.deepEqual(checkPackage(f.file, { intakesDir: f.intakesDir }).map((p) => p.rule), ['package-shape'])
  } finally {
    f.done()
  }
})

test('paths, files, the manifest and the name', () => {
  assert.deepEqual(broken(({ pkg }) => { pkg.readme = '../README.md'; pkg.icon = 'nope.svg' }), [
    'package-path /readme', 'package-file /icon',
  ])
  assert.deepEqual(broken(({ pkg }) => { pkg.manifest = 'none.json' }), ['package-file /manifest'])
  assert.deepEqual(broken(({ f }) => f.write('manifest.json', '{"name": "pr-ci-loop", "group": "software", "category": "developer-tools"}')), [])
  const rules = broken(({ manifest }) => { delete manifest.workflow })
  assert.ok(rules.includes('package-manifest /manifest'))
  assert.ok(rules.includes('package-uses /connectors') === false)
  assert.deepEqual(broken(({ pkg }) => { pkg.name = 'other' }), ['package-name /name'])
  assert.deepEqual(broken(({ manifest }) => { manifest.version = '9.9.9' }), ['package-manifest /manifest'])
})

test('texts, classification, the README and the icon', () => {
  assert.deepEqual(broken(({ pkg }) => { pkg.title = ' '; pkg.summary = 'x'.repeat(513) }), [
    'package-text /title', 'package-text /summary',
  ])
  assert.deepEqual(broken(({ pkg }) => { pkg.group = 'other'; pkg.category = '' }), [
    'package-classification /group', 'package-classification /category',
  ])
  assert.deepEqual(broken(({ f }) => f.write('README.md', 'x'.repeat(64 * 1024 + 1))), ['package-readme /readme'])
  assert.deepEqual(broken(({ f }) => f.write('icon.svg', '<svg><script>alert(1)</script></svg>')), ['package-icon /icon'])
})

test('connectors, choices and uses', () => {
  assert.deepEqual(broken(({ manifest }) => { manifest.workflow.uses.push('slack', 'time') }), ['package-uses /connectors'])
  assert.deepEqual(broken(({ pkg }) => { pkg.connectors.push({ ...pkg.connectors[0] }) }), ['package-connector /connectors/5/name'])
  assert.deepEqual(broken(({ pkg }) => { pkg.connectors[0].repo = 'nope'; pkg.connectors[0].why = '' }), [
    'package-text /connectors/0/why', 'package-repo /connectors/0/repo',
  ])
  assert.deepEqual(broken(({ pkg }) => { pkg.connectors = Array.from({ length: 33 }, () => pkg.connectors[0]) })[0], 'package-connectors /connectors')
  const choice = (change) => broken(({ pkg }) => change(pkg.connectors[4]))
  assert.deepEqual(choice((c) => { c.choice = 'Bad Name' }), ['package-choice /connectors/4/choice'])
  assert.deepEqual(choice((c) => { c.options = c.options.slice(0, 1) }).slice(0, 1), ['package-choice-options /connectors/4/options'])
  assert.deepEqual(choice((c) => { c.setting = '/nowhere' }), ['package-choice-setting /connectors/4/setting'])
  assert.deepEqual(choice((c) => { c.setting = 'llm' }), ['package-choice-setting /connectors/4/setting'])
  assert.deepEqual(broken(({ pkg }) => { pkg.connectors[3].choice = 'llm' }), ['package-choice /connectors/4/choice'])
  assert.deepEqual(broken(({ pkg }) => { pkg.settingsExample.llm.provider = 'mistral' }), [
    'package-choice-setting /connectors/4/setting', 'package-settings-example /settingsExample',
  ])
  // A choice with its setting left out of the example is fine.
  assert.deepEqual(broken(({ pkg }) => { delete pkg.settingsExample.llm }), [])
})

test('triggers and the intakes they name', () => {
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers[0].events.push('push') }), ['package-hook-event /triggers/0/events/1'])
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers[1].hook = 'jenkins' }), ['package-unknown-hook /triggers/1/hook'])
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers[1].repo = 'acme/hooks' }), ['package-unknown-hook /triggers/1/repo'])
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers[2] = { ...pkg.triggers[0] } }), ['package-trigger /triggers/2/hook'])
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers[0].events = [] }), ['package-trigger-events /triggers/0/events'])
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers = Array.from({ length: 9 }, () => pkg.triggers[0]) })[0], 'package-triggers /triggers')
})

for (const layout of LAYOUTS) {
  test(`triggers against a checkout with ${layout.index}`, () => {
    assert.deepEqual(broken(() => {}, layout), [])
    assert.deepEqual(broken(({ pkg }) => { pkg.triggers[0].events.push('push') }, layout), ['package-hook-event /triggers/0/events/1'])
    const f = fixture(layout)
    try {
      const problems = () => checkPackage(f.file, { intakesDir: f.intakesDir }).map((p) => `${p.path} ${p.message}`)
      rmSync(join(f.intakesDir, layout.key, 'buildkite'), { recursive: true })
      assert.deepEqual(problems(), [
        `/triggers/1/hook no ${layout.key}/buildkite/hook.json in ${f.intakesDir}, which its ${layout.index} lists`,
      ])
      const { buildkite, ...rest } = SENT
      writeIntakes(f.intakesDir, layout, rest)
      assert.deepEqual(problems(), [`/triggers/1/hook ${layout.index} in ${f.intakesDir} lists no intake buildkite`])
    } finally {
      f.done()
    }
  })
}

test('an intake is read from the file the index lists, intake.json or hook.json', () => {
  const f = fixture(INTAKES)
  try {
    // The hook.json files stay, now unlisted: only what the index names is read.
    writeIntakes(f.intakesDir, INTAKES, { ...SENT, github: ['issue.opened'] }, 'intake.json')
    assert.deepEqual(f.rules(), ['package-hook-event /triggers/0/events/0'])
    writeIntakes(f.intakesDir, INTAKES, SENT, 'intake.json')
    assert.deepEqual(f.rules(), [])
  } finally {
    f.done()
  }
})

test('a checkout with both indexes is read in the new layout', () => {
  const f = fixture(HOOKS)
  try {
    writeIntakes(f.intakesDir, INTAKES, { ...SENT, github: ['issue.opened'] })
    assert.deepEqual(f.rules(), ['package-hook-event /triggers/0/events/0'])
  } finally {
    f.done()
  }
})

test('a trigger names its intake in hook, not in intake', () => {
  const f = fixture()
  try {
    const pkg = f.pkg()
    const { hook, ...rest } = pkg.triggers[0]
    pkg.triggers[0] = { ...rest, intake: hook }
    f.write('workflow.json', pkg)
    const problems = checkPackage(f.file, { intakesDir: f.intakesDir })
    assert.deepEqual(problems.map((p) => `${p.rule} ${p.path}`), ['package-shape /triggers/0/intake'])
    assert.match(problems[0].message, /released mesher servers refuse a key they do not know/)
  } finally {
    f.done()
  }
  // Also beside a hook that agrees; a trigger needs a hook, and a good one.
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers[0].intake = pkg.triggers[0].hook }), ['package-shape /triggers/0/intake'])
  assert.deepEqual(broken(({ pkg }) => { pkg.triggers[1].hook = 'Bad Name' }), ['package-trigger /triggers/1/hook', 'package-unknown-hook /triggers/1/hook'])
  assert.deepEqual(broken(({ pkg }) => { delete pkg.triggers[0].hook }), ['package-trigger /triggers/0/hook', 'package-unknown-hook /triggers/0/hook'])
})

test('the intakes repository has two names', () => {
  const rename = (trigger) => { trigger.repo = 'meshersh/mesher-intakes' }
  for (const layout of LAYOUTS) assert.deepEqual(broken(({ pkg }) => pkg.triggers.forEach(rename), layout), [])
  // The same intake under the other name is the same trigger.
  assert.deepEqual(broken(({ pkg }) => {
    pkg.triggers[2] = { ...pkg.triggers[0] }
    rename(pkg.triggers[2])
  }), ['package-trigger /triggers/2/hook'])
})

test('where the intakes checkout is', () => {
  const root = mkdtempSync(join(tmpdir(), 'intakes-checkout-'))
  try {
    const repo = join(root, 'mesher-workflows')
    const at = (argv, env = {}) => intakesCheckout(argv, env, repo).slice(root.length + 1)
    assert.equal(at([]), 'mesher-hooks')
    mkdirSync(join(root, 'mesher-intakes'))
    assert.equal(at([]), 'mesher-intakes')
    assert.equal(at([], { MESHER_HOOKS_DIR: '../old' }), 'old')
    assert.equal(at([], { MESHER_HOOKS_DIR: '../old', MESHER_INTAKES_DIR: '../new' }), 'new')
    assert.equal(at(['--hooks', '../flag'], { MESHER_INTAKES_DIR: '../new' }), 'flag')
    assert.equal(at(['--hooks', '../flag', '--intakes', '../newflag']), 'newflag')
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test('schedules', () => {
  const good = { title: 'Weekly', schedule: '0 9 * * mon', timeZone: 'Europe/Istanbul', input: { event: 'ci.failed', payload: {} } }
  assert.deepEqual(broken(({ pkg }) => { pkg.schedules = [good] }), [])
  assert.deepEqual(broken(({ pkg }) => { pkg.schedules = [{ ...good, schedule: '* *', timeZone: 3, input: { event: 1 } }] }), [
    'package-cron /schedules/0/schedule', 'package-time-zone /schedules/0/timeZone',
    'package-schedule-input /schedules/0/input', 'package-schedule-input /schedules/0/input',
  ])
  assert.deepEqual(broken(({ pkg }) => { pkg.schedules = Array.from({ length: 9 }, () => good) }), ['package-schedules /schedules'])
})

test('settings and examples', () => {
  assert.deepEqual(broken(({ pkg }) => { pkg.settingsExample.maxReruns = 9 }), ['package-settings-example /settingsExample'])
  assert.deepEqual(broken(({ manifest }) => { delete manifest.workflow.settings }).includes('package-settings-example /settingsExample'), true)
  assert.deepEqual(broken(({ manifest }) => { manifest.workflow.settings.properties.apiToken = { type: 'string' } }), ['package-manifest /manifest'])
  assert.deepEqual(broken(({ manifest }) => { manifest.workflow.settings.properties.maxReruns.oneOf = [] }), [
    'package-manifest /manifest', 'package-settings-example /settingsExample',
  ])
  assert.deepEqual(broken(({ manifest }) => { manifest.workflow.settings.description = 'x'.repeat(32 * 1024) }), ['package-manifest /manifest'])
  assert.deepEqual(broken(({ f }) => f.write('examples/ci-failed.json', '{"event": "ci.failed"}')), ['package-example-input /examples/0/input'])
  assert.deepEqual(broken(({ f }) => f.write('examples/ci-failed.json', '{')), ['package-example-input /examples/0/input'])
  assert.deepEqual(broken(({ f }) => f.write('examples/ci-failed.json', JSON.stringify({ event: 'x', payload: { x: 'x'.repeat(256 * 1024) } }))), ['package-examples /examples/0/input'])
  assert.deepEqual(broken(({ pkg }) => { pkg.examples[0].input = '/etc/passwd'; pkg.examples[1].input = 'examples/none.json'; pkg.examples[2].title = '' }), [
    'package-path /examples/0/input', 'package-file /examples/1/input', 'package-text /examples/2/title',
  ])
  assert.deepEqual(broken(({ pkg }) => { pkg.examples = Array.from({ length: 9 }, () => pkg.examples[0]) }), ['package-examples /examples'])
})

test('the index', () => {
  const f = fixture()
  try {
    const write = (index) => writeFileSync(join(f.root, 'mesher-workflows.json'), JSON.stringify(index))
    write({ manifestVersion: 2, workflows: [] })
    assert.deepEqual(f.rules(), ['index-shape /manifestVersion', 'index-workflows /workflows'])
    const entry = { package: `workflows/${NAME}/workflow.json` }
    write({ manifestVersion: 1, workflows: [entry, entry, { package: '../x/workflow.json' }, { package: 'workflows/x/workflow.json' }] })
    assert.deepEqual(f.rules(), ['index-duplicate /workflows/1/package', 'index-path /workflows/2/package', 'package-file /workflows/3/package'])
    writeFileSync(join(f.root, 'mesher-workflows.json'), '{')
    assert.deepEqual(f.rules(), ['index-shape '])
  } finally {
    f.done()
  }
})

test('the command line', async () => {
  const f = fixture()
  try {
    const lines = []
    for (const flag of ['--intakes', '--hooks']) {
      lines.length = 0
      assert.equal(await main([flag, f.intakesDir, '--connectors', f.connectorsDir], {}, f.root, (line) => lines.push(line)), 0)
      assert.deepEqual(lines, ['check-packages: every package passes.'])
    }
    lines.length = 0
    const env = { MESHER_INTAKES_DIR: f.intakesDir, MESHER_CONNECTORS_DIR: join(f.root, 'none') }
    assert.equal(await main([], env, f.root, (line) => lines.push(line)), 1)
    assert.match(lines[0], /mesher-workflows\.json: \[catalog-builder\] no mesher-connectors checkout at .*none/)
    lines.length = 0
    assert.equal(await main([], { MESHER_INTAKES_DIR: join(f.root, 'none') }, f.root, (line) => lines.push(line)), 1)
    assert.match(lines[0], /workflow\.json \/triggers\/0\/hook: \[package-unknown-hook\] no mesher-intakes or mesher-hooks checkout at .*none: set MESHER_INTAKES_DIR or --intakes/)
    assert.equal(lines.at(-1), 'check-packages: 3 problems.')
  } finally {
    f.done()
  }
})

test('the catalog builder', async () => {
  const f = fixture()
  try {
    const rules = async () => (await checkCatalog(f.root, { connectorsDir: f.connectorsDir })).map((p) => `${p.rule} ${p.message}`)
    assert.deepEqual(await rules(), [])
    const manifest = f.manifest()
    delete manifest.icons
    f.write('manifest.json', manifest)
    assert.deepEqual(await rules(), ['catalog package-manifest /manifest: "icons" is required [package-manifest]'])
    writeFileSync(join(f.root, 'mesher-workflows.json'), '{}')
    assert.deepEqual(await rules(), ['index-shape /workflows: no workflows [index-shape]'])
  } finally {
    f.done()
  }
})

test('the catalog builder of a mesher-connectors checkout', async (t) => {
  const connectorsDir = process.env.MESHER_CONNECTORS_DIR ?? join(ROOT, '..', 'mesher-connectors')
  if (!existsSync(join(connectorsDir, 'scripts', 'build-workflows-catalog.mjs'))) {
    t.skip(`no mesher-connectors checkout at ${connectorsDir}`)
    return
  }
  assert.deepEqual(await checkCatalog(ROOT, { connectorsDir: resolve(ROOT, connectorsDir) }), [])
})

test('the local fetchers', async () => {
  const fetchers = localFetchers(ROOT, new Map([[NAME, '9.9.9']]))
  const raw = `https://raw.githubusercontent.com/${REPO.fullName}`
  const api = `https://api.github.com/repos/${REPO.fullName}`
  const pkg = await fetchers.fetchText(`${raw}/main/workflows/${NAME}/workflow.json`)
  assert.equal(JSON.parse(pkg).name, NAME)
  const icon = await fetchers.fetchBytes(`${raw}/refs/tags/${NAME}-v9.9.9/workflows/${NAME}/icon%2Esvg`)
  assert.ok(Buffer.isBuffer(icon) && icon.length > 0)
  assert.equal(await fetchers.fetchText(`${raw}/main/workflows/${NAME}/none.json`), null)
  assert.equal(await fetchers.fetchBytes('https://example.com/icon.svg'), null)
  assert.deepEqual(await fetchers.fetchJson(`${api}/git/matching-refs/tags/${NAME}-v`), [{ ref: `refs/tags/${NAME}-v9.9.9` }])
  assert.deepEqual(await fetchers.fetchJson(`${api}/git/matching-refs/tags/other-v`), [])
  const release = await fetchers.fetchJson(`${api}/releases/tags/${encodeURIComponent(`${NAME}-v9.9.9`)}`)
  assert.equal(release.tag_name, `${NAME}-v9.9.9`)
  assert.deepEqual(release.assets.map((asset) => asset.name), [`${NAME}.wasm`, `${NAME}.wasm.sha256`])
})

test('the helpers', () => {
  assert.ok(isSafePath('a/b.json'))
  for (const path of ['', '/a', 'a/../b', './a', 'a//b', 'a\\b', 'C:/a', 'x'.repeat(256), 7]) assert.ok(!isSafePath(path), String(path))
  assert.ok(isJsonPointer('') && isJsonPointer('/a/b~1c'))
  assert.ok(!isJsonPointer('a') && !isJsonPointer('/a~2'))
  assert.equal(pointer({ a: { 'b/c': 1 } }, '/a/b~1c'), 1)
  assert.equal(pointer({ a: 1 }, '/a/b'), undefined)
  assert.deepEqual(pointer({ a: 1 }, ''), { a: 1 })
  const schema = { properties: { repos: { additionalProperties: { properties: { id: {} } } } } }
  assert.ok(schemaHas(schema, '/repos/a~1b/id'))
  assert.ok(!schemaHas(schema, '/repos/a~1b/name') && !schemaHas(schema, '/other') && !schemaHas({ properties: { a: 1 } }, '/a/b'))
  assert.ok(isCron('*/5 0-6 1,15 jan-mar mon') && !isCron('* * * *') && !isCron(5))
  assert.equal(cargoVersion('[package]\nname = "x"\nversion = "1.2.3"\n[dependencies]\nversion = "0"\n'), '1.2.3')
  assert.equal(cargoVersion('[workspace]\n'), undefined)

  assert.equal(iconProblem('a.png', Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0])), null)
  assert.equal(iconProblem('a.png', Buffer.from('<svg>')), 'not a PNG')
  assert.equal(iconProblem('a.gif', Buffer.from('')), 'an icon is .svg or .png')
  assert.equal(iconProblem('a.svg', Buffer.from('<html>')), 'not an SVG')
  assert.equal(iconProblem('a.svg', Buffer.from('<svg onload="x()">')), 'an SVG icon has no event handlers')
  assert.equal(iconProblem('a.svg', Buffer.from('<svg><a xlink:title="javascript:x">')), 'an SVG icon has no javascript: links')
  assert.equal(iconProblem('a.svg', Buffer.from('<svg><foreignObject/>')), 'an SVG icon has no foreignObject')
  assert.equal(iconProblem('a.svg', Buffer.from('<svg><image href="https://x/y.png"/>')), 'an SVG icon refers to nothing outside itself')
  assert.equal(iconProblem('a.svg', Buffer.from('<svg><use href="#a"/><image href="data:image/png;base64,AA"/></svg>')), null)

  assert.deepEqual(secretProblems({ properties: { a: { writeOnly: true, format: 'password' } }, additionalProperties: { items: { properties: { secretKey: {} } } } }), [
    '/properties/a/writeOnly: settings hold no secrets',
    '/properties/a/format: settings hold no passwords',
    '/additionalProperties/items/properties/secretKey: a setting is never a token, secret or password',
  ])
  assert.deepEqual(secretProblems(null), [])

  const v = (schema, value) => validateSchema(schema, value)
  assert.deepEqual(v(true, 1), [])
  assert.deepEqual(v(false, 1), [': nothing is allowed here'])
  assert.deepEqual(v({ type: ['string', 'null'] }, null), [])
  assert.deepEqual(v({ type: 'number' }, 1), [])
  assert.deepEqual(v({ type: 'integer' }, 1.5), [': number is not integer'])
  assert.deepEqual(v({ type: 'object' }, []), [': array is not object'])
  assert.deepEqual(v({ enum: ['a'] }, 'b'), [': "b" is not one of ["a"]'])
  assert.deepEqual(v({ const: 1 }, 2), [': is not 1'])
  assert.deepEqual(v({ minLength: 2, maxLength: 3, pattern: '^a' }, 'b'), [': shorter than 2', ': does not match ^a'])
  assert.deepEqual(v({ maxLength: 1 }, 'ab'), [': longer than 1'])
  assert.deepEqual(v({ minimum: 1, maximum: 2 }, 0), [': under 1'])
  assert.deepEqual(v({ maximum: 2 }, 3), [': over 2'])
  assert.deepEqual(v({ minItems: 2, uniqueItems: true, items: { type: 'string' } }, [1, 1]), [
    ': items repeat', '/0: integer is not string', '/1: integer is not string',
  ])
  assert.deepEqual(v({ minItems: 2 }, [1]), [': fewer than 2 items'])
  assert.deepEqual(v({ maxItems: 0 }, [1]), [': more than 0 items'])
  assert.deepEqual(v({ required: ['a'], properties: { 'b/c': { type: 'string' } }, additionalProperties: false }, { 'b/c': 1, d: 1 }), [
    '/a: is required', '/b~1c: integer is not string', '/d: nothing is allowed here',
  ])
  assert.deepEqual(v({ properties: {} }, { a: 1 }), [])
  assert.deepEqual(v({ oneOf: [] }, 1), [': the schema keyword oneOf is not supported'])
  assert.deepEqual(unsupportedKeywords({ items: { anyOf: [] }, additionalProperties: true, properties: { a: { not: {} } } }), [
    '/properties/a/not: the schema keyword not is not supported',
    '/items/anyOf: the schema keyword anyOf is not supported',
  ])
})
