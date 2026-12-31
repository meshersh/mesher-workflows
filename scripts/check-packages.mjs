#!/usr/bin/env node
// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

/**
 * Checks every workflow package the index lists, as an import would:
 *
 *   node scripts/check-packages.mjs [--intakes <mesher-intakes checkout>]
 *                                   [--connectors <mesher-connectors checkout>]
 *
 * The intakes repository was renamed from mesher-hooks to mesher-intakes and
 * its files are moving with it, so a checkout of it is read in either layout
 * (`LAYOUTS`), and `--hooks` still works for `--intakes`.
 *
 * The rules are the package rules of the spec (workflow.json, §2), which
 * mesher-manifest's `validate_package` also runs (see
 * crates/mesher-workflow-kit/tests/packages.rs), plus what that needs a
 * JSON Schema validator or the intakes for:
 *
 * - the index: shape, paths, no package twice;
 * - each package: shape, name = the manifest's, paths, files, README size,
 *   a safe icon, the text lengths;
 * - connectors: at most 32, names, repos, choices (2 to 8 options, a
 *   setting the settings schema has), and every name in the manifest's
 *   `workflow.uses` listed (directly or as an option) or built in;
 * - triggers: at most 8, the intake named in `hook` (not yet in `intake`,
 *   which released mesher servers refuse), 1 to 8 events each, every one
 *   declared by the intake's manifest in the mesher-intakes checkout;
 * - schedules: at most 8, a cron of five fields, an input that fits;
 * - the settings schema: at most 32 KiB, no secrets; the settings example
 *   fits it, and each choice's value in it is one of its options;
 * - examples: at most 8, each a JSON input that fits `workflow.input`;
 * - the release: the manifest's version is the crate's (tags are
 *   `<name>-v<manifest version>`).
 *
 * JSON Schemas are checked with a small validator that knows the keywords
 * these packages use and refuses any other, so a schema never passes
 * unchecked.
 *
 * Then every package goes through the workflows catalog builder itself:
 * mesher-connectors' `readWorkflow` (scripts/build-workflows-catalog.mjs,
 * with its catalog-rules.mjs and workflow-rules.mjs), from a checkout of
 * that repository, against its catalog.json and hooks-catalog.json. It
 * reads this working tree where it would read the release tag, and is
 * given a release with the assets the release workflow publishes, so what
 * fails here is what would keep the package out of the catalog: a manifest
 * with no data: icon or no instructions, a connector or intake event the
 * catalogs do not list, and every package rule again.
 */

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

export const BUILT_IN_CONNECTORS = ['cron', 'workflows', 'time', 'math', 'hash', 'strings', 'slices', 'manage']
export const MAX_CONNECTORS = 32
export const MAX_TRIGGERS = 8
export const MAX_TRIGGER_EVENTS = 8
export const MAX_SCHEDULES = 8
export const MAX_EXAMPLES = 8
export const README_MAX_BYTES = 64 * 1024
export const EXAMPLE_MAX_BYTES = 256 * 1024
export const SETTINGS_SCHEMA_MAX_BYTES = 32 * 1024

/** The repository of the intakes, by its former name, which published packages keep, and its name today. */
export const INTAKES_REPOS = ['meshersh/mesher-hooks', 'meshersh/mesher-intakes']

/**
 * How a checkout of that repository is laid out: its index, and the key the
 * index lists its intakes under. Each entry's `manifest` is the path of an
 * `<intake name>/intake.json` or `<intake name>/hook.json`. The newer layout
 * is first: it is the one read when a checkout has both indexes.
 */
export const LAYOUTS = [
  { index: 'mesher-intakes.json', key: 'intakes' },
  { index: 'mesher-hooks.json', key: 'hooks' },
]

const ID_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/
const REPO_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/
const CHOICE_RE = /^[a-z0-9_-]{1,64}$/
const SECRET_NAME_RE = /token|secret|password/i

const PACKAGE_KEYS = new Set([
  '$schema', 'manifestVersion', 'name', 'manifest', 'title', 'summary', 'readme', 'icon', 'group',
  'category', 'connectors', 'triggers', 'schedules', 'settingsExample', 'examples',
])

/** A violation: where, which rule, and what is wrong. */
function violation(file, path, rule, message) {
  return { file, path, rule, message }
}

/**
 * Whether `path` is a package path: relative, no empty, `.` or `..`
 * segment, no backslash, at most 255 characters.
 */
export function isSafePath(path) {
  if (typeof path !== 'string' || path.length === 0 || path.length > 255) return false
  if (path.startsWith('/') || path.includes('\\') || /^[A-Za-z]:/.test(path)) return false
  return path.split('/').every((segment) => segment !== '' && segment !== '.' && segment !== '..')
}

/** Whether `text` is a JSON Pointer (RFC 6901). */
export function isJsonPointer(text) {
  return typeof text === 'string' && (text === '' || /^(\/([^~]|~[01])*)+$/.test(text))
}

/** The value at a JSON Pointer, or undefined. */
export function pointer(value, path) {
  if (path === '') return value
  let at = value
  for (const raw of path.slice(1).split('/')) {
    const key = raw.replaceAll('~1', '/').replaceAll('~0', '~')
    if (at === null || typeof at !== 'object' || !(key in at)) return undefined
    at = at[key]
  }
  return at
}

/**
 * Whether `bytes` are a safe icon: a PNG, or an SVG with no script, event
 * handler, `javascript:`, foreign object or reference outside itself.
 */
export function iconProblem(name, bytes) {
  if (name.endsWith('.png')) {
    const png = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
    return bytes.subarray(0, 8).equals(png) ? null : 'not a PNG'
  }
  if (!name.endsWith('.svg')) return 'an icon is .svg or .png'
  const text = bytes.toString('utf8')
  if (!/<svg[\s>]/.test(text)) return 'not an SVG'
  if (/<script/i.test(text)) return 'an SVG icon has no script'
  if (/\son[a-z]+\s*=/i.test(text)) return 'an SVG icon has no event handlers'
  if (/javascript:/i.test(text)) return 'an SVG icon has no javascript: links'
  if (/<foreignObject/i.test(text)) return 'an SVG icon has no foreignObject'
  if (/(?:href|src)\s*=\s*["'](?!#|data:image\/)/i.test(text)) return 'an SVG icon refers to nothing outside itself'
  return null
}

/** What in a settings schema could hold a secret. */
export function secretProblems(schema, path = '') {
  const found = []
  if (schema === null || typeof schema !== 'object') return found
  if (schema.writeOnly === true) found.push(`${path}/writeOnly: settings hold no secrets`)
  if (schema.format === 'password') found.push(`${path}/format: settings hold no passwords`)
  for (const [name, sub] of Object.entries(schema.properties ?? {})) {
    if (SECRET_NAME_RE.test(name)) found.push(`${path}/properties/${name}: a setting is never a token, secret or password`)
    found.push(...secretProblems(sub, `${path}/properties/${name}`))
  }
  if (schema.additionalProperties && typeof schema.additionalProperties === 'object') {
    found.push(...secretProblems(schema.additionalProperties, `${path}/additionalProperties`))
  }
  if (schema.items && typeof schema.items === 'object') {
    found.push(...secretProblems(schema.items, `${path}/items`))
  }
  return found
}

const ANNOTATIONS = new Set(['$schema', 'title', 'description', 'default', 'examples'])
const KEYWORDS = new Set([
  'type', 'properties', 'required', 'additionalProperties', 'enum', 'const', 'items', 'minimum',
  'maximum', 'minLength', 'maxLength', 'minItems', 'maxItems', 'pattern', 'uniqueItems', 'writeOnly', 'format',
])

function typeOf(value) {
  if (value === null) return 'null'
  if (Array.isArray(value)) return 'array'
  if (typeof value === 'number') return Number.isInteger(value) ? 'integer' : 'number'
  return typeof value
}

function fitsType(value, type) {
  const actual = typeOf(value)
  return actual === type || (type === 'number' && actual === 'integer')
}

/**
 * Checks `instance` against `schema`, a JSON Schema in the subset these
 * packages use; no defaults applied.
 *
 * @returns {string[]} each problem as `<pointer into instance>: <what>`.
 */
export function validateSchema(schema, instance, path = '') {
  if (schema === true || schema === undefined) return []
  if (schema === false) return [`${path}: nothing is allowed here`]
  const problems = []
  for (const key of Object.keys(schema)) {
    if (!KEYWORDS.has(key) && !ANNOTATIONS.has(key)) problems.push(`${path}: the schema keyword ${key} is not supported`)
  }
  if (schema.type !== undefined) {
    const types = Array.isArray(schema.type) ? schema.type : [schema.type]
    if (!types.some((type) => fitsType(instance, type))) {
      return [...problems, `${path}: ${typeOf(instance)} is not ${types.join(' or ')}`]
    }
  }
  if (schema.enum && !schema.enum.some((option) => JSON.stringify(option) === JSON.stringify(instance))) {
    problems.push(`${path}: ${JSON.stringify(instance)} is not one of ${JSON.stringify(schema.enum)}`)
  }
  if ('const' in schema && JSON.stringify(schema.const) !== JSON.stringify(instance)) {
    problems.push(`${path}: is not ${JSON.stringify(schema.const)}`)
  }
  if (typeof instance === 'string') {
    if (schema.minLength !== undefined && [...instance].length < schema.minLength) problems.push(`${path}: shorter than ${schema.minLength}`)
    if (schema.maxLength !== undefined && [...instance].length > schema.maxLength) problems.push(`${path}: longer than ${schema.maxLength}`)
    if (schema.pattern !== undefined && !new RegExp(schema.pattern, 'u').test(instance)) problems.push(`${path}: does not match ${schema.pattern}`)
  }
  if (typeof instance === 'number') {
    if (schema.minimum !== undefined && instance < schema.minimum) problems.push(`${path}: under ${schema.minimum}`)
    if (schema.maximum !== undefined && instance > schema.maximum) problems.push(`${path}: over ${schema.maximum}`)
  }
  if (Array.isArray(instance)) {
    if (schema.minItems !== undefined && instance.length < schema.minItems) problems.push(`${path}: fewer than ${schema.minItems} items`)
    if (schema.maxItems !== undefined && instance.length > schema.maxItems) problems.push(`${path}: more than ${schema.maxItems} items`)
    if (schema.uniqueItems && new Set(instance.map((item) => JSON.stringify(item))).size !== instance.length) problems.push(`${path}: items repeat`)
    if (schema.items !== undefined) instance.forEach((item, i) => problems.push(...validateSchema(schema.items, item, `${path}/${i}`)))
  }
  if (typeOf(instance) === 'object') {
    for (const name of schema.required ?? []) {
      if (!(name in instance)) problems.push(`${path}/${name}: is required`)
    }
    const properties = schema.properties ?? {}
    for (const [name, value] of Object.entries(instance)) {
      const at = `${path}/${name.replaceAll('~', '~0').replaceAll('/', '~1')}`
      if (name in properties) problems.push(...validateSchema(properties[name], value, at))
      else if (schema.additionalProperties !== undefined) problems.push(...validateSchema(schema.additionalProperties, value, at))
    }
  }
  return problems
}

/** The keywords of `schema`, at any depth, that validateSchema does not know. */
export function unsupportedKeywords(schema, path = '') {
  if (schema === null || typeof schema !== 'object') return []
  const found = Object.keys(schema)
    .filter((key) => !KEYWORDS.has(key) && !ANNOTATIONS.has(key))
    .map((key) => `${path}/${key}: the schema keyword ${key} is not supported`)
  for (const [name, sub] of Object.entries(schema.properties ?? {})) found.push(...unsupportedKeywords(sub, `${path}/properties/${name}`))
  for (const key of ['additionalProperties', 'items']) found.push(...unsupportedKeywords(schema[key], `${path}/${key}`))
  return found
}

/** Whether the settings schema has a place for the JSON Pointer `path`. */
export function schemaHas(schema, path) {
  let at = schema
  for (const raw of path.slice(1).split('/')) {
    const key = raw.replaceAll('~1', '/').replaceAll('~0', '~')
    if (!at || typeof at !== 'object') return false
    if (at.properties && key in at.properties) at = at.properties[key]
    else if (at.additionalProperties && typeof at.additionalProperties === 'object') at = at.additionalProperties
    else return false
  }
  return true
}

/** A cron expression of five fields. */
export function isCron(text) {
  const field = /^(\*|\d+(-\d+)?|[a-z]{3}(-[a-z]{3})?)(\/\d+)?(,(\*|\d+(-\d+)?|[a-z]{3}(-[a-z]{3})?)(\/\d+)?)*$/i
  const fields = typeof text === 'string' ? text.trim().split(/\s+/) : []
  return fields.length === 5 && fields.every((f) => field.test(f))
}

/** The `version` of a Cargo.toml's [package]. */
export function cargoVersion(text) {
  const pkg = text.split(/^\[/m).find((section) => section.startsWith('package]'))
  return pkg?.match(/^version\s*=\s*"([^"]+)"/m)?.[1]
}

function readJson(file, problems, path, rule) {
  try {
    return JSON.parse(readFileSync(file, 'utf8'))
  } catch (err) {
    problems.push(violation(file, path, rule, `not JSON: ${err.message}`))
    return undefined
  }
}

function text(problems, file, path, value, max) {
  if (typeof value !== 'string' || value.trim() === '' || [...value].length > max) {
    problems.push(violation(file, path, 'package-text', `1 to ${max} characters, not blank`))
  }
}

/** One key for a repository: the intakes repository's two names are the same one. */
function repoKey(repo) {
  return INTAKES_REPOS.includes(repo) ? INTAKES_REPOS[0] : repo
}

/**
 * The events the intake `name` declares in the checkout at `intakesDir`, as
 * `{ events }`, or as `{ problem }` why they cannot be read.
 */
export function intakeEvents(intakesDir, name) {
  const layout = LAYOUTS.find(({ index }) => existsSync(join(intakesDir, index)))
  if (!layout) return { problem: `no mesher-intakes or mesher-hooks checkout at ${intakesDir}: set MESHER_INTAKES_DIR or --intakes` }
  const index = JSON.parse(readFileSync(join(intakesDir, layout.index), 'utf8'))
  const path = index[layout.key].map((entry) => entry.manifest).find((listed) => listed.split('/').at(-2) === name)
  if (path === undefined) return { problem: `${layout.index} in ${intakesDir} lists no intake ${name}` }
  const file = join(intakesDir, path)
  if (!existsSync(file)) return { problem: `no ${path} in ${intakesDir}, which its ${layout.index} lists` }
  const manifest = JSON.parse(readFileSync(file, 'utf8'))
  return { events: (manifest.events ?? []).map((event) => event.name) }
}

/** Every violation of the package at `file`. */
export function checkPackage(file, { intakesDir }) {
  const problems = []
  const dir = dirname(file)
  const pkg = readJson(file, problems, '', 'package-shape')
  if (pkg === undefined) return problems
  for (const key of Object.keys(pkg)) {
    if (!PACKAGE_KEYS.has(key)) problems.push(violation(file, `/${key}`, 'package-shape', 'not a package field'))
  }
  if (pkg.manifestVersion !== 1) problems.push(violation(file, '/manifestVersion', 'package-shape', 'manifestVersion is 1'))

  const files = {}
  for (const key of ['manifest', 'readme', 'icon']) {
    if (!isSafePath(pkg[key])) {
      problems.push(violation(file, `/${key}`, 'package-path', `${JSON.stringify(pkg[key])} is not a relative path inside the package`))
    } else if (!existsSync(join(dir, pkg[key]))) {
      problems.push(violation(file, `/${key}`, 'package-file', `there is no file ${pkg[key]}`))
    } else {
      files[key] = join(dir, pkg[key])
    }
  }
  const manifest = files.manifest ? readJson(files.manifest, problems, '/manifest', 'package-manifest') : undefined
  const workflow = manifest?.workflow
  if (manifest && !workflow) problems.push(violation(file, '/manifest', 'package-manifest', 'the manifest has no workflow block'))
  if (typeof pkg.name !== 'string' || !ID_RE.test(pkg.name) || (manifest && pkg.name !== manifest.name)) {
    problems.push(violation(file, '/name', 'package-name', `${JSON.stringify(pkg.name)} is not the manifest's name`))
  }
  text(problems, file, '/title', pkg.title, 128)
  text(problems, file, '/summary', pkg.summary, 512)
  if (files.readme && readFileSync(files.readme).length > README_MAX_BYTES) {
    problems.push(violation(file, '/readme', 'package-readme', `over ${README_MAX_BYTES} bytes`))
  }
  if (files.icon) {
    const problem = iconProblem(pkg.icon, readFileSync(files.icon))
    if (problem) problems.push(violation(file, '/icon', 'package-icon', problem))
  }
  for (const key of ['group', 'category']) {
    if (typeof pkg[key] !== 'string' || pkg[key] === '' || (manifest && manifest[key] !== pkg[key])) {
      problems.push(violation(file, `/${key}`, 'package-classification', `the manifest's ${key}`))
    }
  }

  // Connectors, and the manifest's uses.
  const settingsSchema = workflow?.settings
  const listed = new Set()
  const connectors = Array.isArray(pkg.connectors) ? pkg.connectors : []
  if (connectors.length > MAX_CONNECTORS) problems.push(violation(file, '/connectors', 'package-connectors', `at most ${MAX_CONNECTORS}`))
  const choices = new Set()
  connectors.forEach((entry, i) => {
    const at = `/connectors/${i}`
    text(problems, file, `${at}/why`, entry.why, 256)
    const names = entry.choice !== undefined ? (entry.options ?? []) : [entry]
    if (entry.choice !== undefined) {
      if (!CHOICE_RE.test(entry.choice) || choices.has(entry.choice)) problems.push(violation(file, `${at}/choice`, 'package-choice', 'a distinct choice name of a-z, 0-9, - and _'))
      choices.add(entry.choice)
      if (names.length < 2 || names.length > 8) problems.push(violation(file, `${at}/options`, 'package-choice-options', 'a choice has 2 to 8 options'))
      if (!isJsonPointer(entry.setting) || entry.setting === '' || (settingsSchema && !schemaHas(settingsSchema, entry.setting))) {
        problems.push(violation(file, `${at}/setting`, 'package-choice-setting', `${JSON.stringify(entry.setting)} is not a setting the settings schema has`))
      } else if (pkg.settingsExample !== undefined) {
        const chosen = pointer(pkg.settingsExample, entry.setting)
        if (chosen !== undefined && !names.some((option) => option.name === chosen)) {
          problems.push(violation(file, `${at}/setting`, 'package-choice-setting', `the settings example's ${JSON.stringify(chosen)} is not an option`))
        }
      }
    }
    names.forEach((ref, j) => {
      const refAt = entry.choice !== undefined ? `${at}/options/${j}` : at
      if (typeof ref.name !== 'string' || !ID_RE.test(ref.name) || listed.has(ref.name)) {
        problems.push(violation(file, `${refAt}/name`, 'package-connector', `${JSON.stringify(ref.name)} is not a connector name, or is listed twice`))
      }
      if (typeof ref.repo !== 'string' || !REPO_RE.test(ref.repo)) problems.push(violation(file, `${refAt}/repo`, 'package-repo', 'owner/name'))
      listed.add(ref.name)
    })
  })
  for (const [i, used] of (workflow?.uses ?? []).entries()) {
    if (!listed.has(used) && !BUILT_IN_CONNECTORS.includes(used)) {
      problems.push(violation(file, '/connectors', 'package-uses', `the manifest's workflow.uses/${i}, ${used}, is not listed`))
    }
  }

  // Triggers.
  const triggers = Array.isArray(pkg.triggers) ? pkg.triggers : []
  if (triggers.length > MAX_TRIGGERS) problems.push(violation(file, '/triggers', 'package-triggers', `at most ${MAX_TRIGGERS}`))
  const intakes = new Set()
  triggers.forEach((trigger, i) => {
    const at = `/triggers/${i}`
    if ('intake' in trigger) {
      problems.push(violation(file, `${at}/intake`, 'package-shape', 'name the intake in `hook`: released mesher servers refuse a key they do not know, and `intake` is one'))
      return
    }
    const name = trigger.hook
    const id = `${repoKey(trigger.repo)}/${name}`
    if (typeof name !== 'string' || !ID_RE.test(name) || intakes.has(id)) {
      problems.push(violation(file, `${at}/hook`, 'package-trigger', 'an intake name, once per repository'))
    }
    intakes.add(id)
    const events = Array.isArray(trigger.events) ? trigger.events : []
    if (events.length < 1 || events.length > MAX_TRIGGER_EVENTS) {
      problems.push(violation(file, `${at}/events`, 'package-trigger-events', `1 to ${MAX_TRIGGER_EVENTS} events`))
    }
    if (!INTAKES_REPOS.includes(trigger.repo)) {
      problems.push(violation(file, `${at}/repo`, 'package-unknown-hook', `only the intakes of ${INTAKES_REPOS.join(' or ')} are checked here`))
      return
    }
    const declared = intakeEvents(intakesDir, String(name))
    if (declared.problem) {
      problems.push(violation(file, `${at}/hook`, 'package-unknown-hook', declared.problem))
      return
    }
    events.forEach((event, j) => {
      if (!declared.events.includes(event)) problems.push(violation(file, `${at}/events/${j}`, 'package-hook-event', `the ${name} intake does not send ${event}`))
    })
  })

  // Schedules.
  const schedules = Array.isArray(pkg.schedules) ? pkg.schedules : []
  if (schedules.length > MAX_SCHEDULES) problems.push(violation(file, '/schedules', 'package-schedules', `at most ${MAX_SCHEDULES}`))
  schedules.forEach((schedule, i) => {
    const at = `/schedules/${i}`
    text(problems, file, `${at}/title`, schedule.title, 128)
    if (!isCron(schedule.schedule)) problems.push(violation(file, `${at}/schedule`, 'package-cron', 'a cron expression of five fields'))
    if (schedule.timeZone !== undefined && typeof schedule.timeZone !== 'string') problems.push(violation(file, `${at}/timeZone`, 'package-time-zone', 'an IANA time zone'))
    if (schedule.input !== undefined) {
      for (const problem of validateSchema(workflow?.input, schedule.input)) {
        problems.push(violation(file, `${at}/input`, 'package-schedule-input', problem))
      }
    }
  })

  // Settings.
  if (settingsSchema !== undefined) {
    if (JSON.stringify(settingsSchema).length > SETTINGS_SCHEMA_MAX_BYTES) {
      problems.push(violation(file, '/manifest', 'package-manifest', `workflow.settings is over ${SETTINGS_SCHEMA_MAX_BYTES} bytes`))
    }
    for (const problem of secretProblems(settingsSchema)) problems.push(violation(file, '/manifest', 'package-manifest', `workflow.settings${problem}`))
    for (const problem of unsupportedKeywords(settingsSchema)) {
      problems.push(violation(file, '/manifest', 'package-manifest', `workflow.settings${problem}`))
    }
  }
  if (pkg.settingsExample !== undefined && workflow) {
    const found = settingsSchema === undefined
      ? ['the manifest has no workflow.settings']
      : validateSchema(settingsSchema, pkg.settingsExample)
    for (const problem of found) problems.push(violation(file, '/settingsExample', 'package-settings-example', problem))
  }

  // Examples.
  const examples = Array.isArray(pkg.examples) ? pkg.examples : []
  if (examples.length > MAX_EXAMPLES) problems.push(violation(file, '/examples', 'package-examples', `at most ${MAX_EXAMPLES}`))
  examples.forEach((example, i) => {
    const at = `/examples/${i}`
    text(problems, file, `${at}/title`, example.title, 128)
    if (!isSafePath(example.input)) {
      problems.push(violation(file, `${at}/input`, 'package-path', `${JSON.stringify(example.input)} is not a relative path inside the package`))
      return
    }
    const input = join(dir, example.input)
    if (!existsSync(input)) {
      problems.push(violation(file, `${at}/input`, 'package-file', `there is no file ${example.input}`))
      return
    }
    if (readFileSync(input).length > EXAMPLE_MAX_BYTES) {
      problems.push(violation(file, `${at}/input`, 'package-examples', `over ${EXAMPLE_MAX_BYTES} bytes`))
    }
    const value = readJson(input, problems, `${at}/input`, 'package-example-input')
    if (value === undefined) return
    for (const problem of validateSchema(workflow?.input, value)) {
      problems.push(violation(file, `${at}/input`, 'package-example-input', problem))
    }
  })

  // The release tag carries the manifest's version: the crate builds it.
  const cargo = join(dir, 'Cargo.toml')
  if (manifest && existsSync(cargo) && cargoVersion(readFileSync(cargo, 'utf8')) !== manifest.version) {
    problems.push(violation(file, '/manifest', 'package-manifest', `the manifest's version ${manifest.version} is not Cargo.toml's`))
  }
  return problems
}

/** Every violation of the index at `root` and the packages it lists. */
export function checkRepository(root, { intakesDir }) {
  const file = join(root, 'mesher-workflows.json')
  const problems = []
  const index = readJson(file, problems, '', 'index-shape')
  if (index === undefined) return problems
  if (index.manifestVersion !== 1) problems.push(violation(file, '/manifestVersion', 'index-shape', 'manifestVersion is 1'))
  const entries = Array.isArray(index.workflows) ? index.workflows : []
  if (entries.length < 1 || entries.length > 256) problems.push(violation(file, '/workflows', 'index-workflows', '1 to 256 workflows'))
  const seen = new Set()
  entries.forEach((entry, i) => {
    const at = `/workflows/${i}/package`
    if (!isSafePath(entry.package) || !entry.package.endsWith('workflow.json')) {
      problems.push(violation(file, at, 'index-path', 'a relative path to a workflow.json'))
      return
    }
    if (seen.has(entry.package)) {
      problems.push(violation(file, at, 'index-duplicate', `${entry.package} is listed twice`))
      return
    }
    seen.add(entry.package)
    const pkg = join(root, entry.package)
    if (!existsSync(pkg)) {
      problems.push(violation(file, at, 'package-file', `there is no file ${entry.package}`))
      return
    }
    problems.push(...checkPackage(pkg, { intakesDir }))
  })
  return problems
}

/** The repository the catalog builder is shown, by the name it reads files under. */
export const REPO = { fullName: 'meshersh/mesher-workflows', defaultBranch: 'main' }

/**
 * Fetchers for the catalog builder that read the working tree at `root`
 * for any ref of `REPO`, and answer every package's tag with a release
 * that has the `<name>.wasm` and `<name>.wasm.sha256` assets release.yml
 * publishes. `versions` maps a package name to its manifest's version.
 */
export function localFetchers(root, versions) {
  const raw = `https://raw.githubusercontent.com/${REPO.fullName}/`
  const api = `https://api.github.com/repos/${REPO.fullName}/`
  const read = (url) => {
    if (!url.startsWith(raw)) return null
    const rest = url.slice(raw.length)
    const path = rest.startsWith('refs/tags/') ? rest.split('/').slice(3) : rest.split('/').slice(1)
    const file = join(root, ...path.map(decodeURIComponent))
    return existsSync(file) ? readFileSync(file) : null
  }
  const fetchJson = async (url) => {
    const prefix = `${api}git/matching-refs/tags/`
    if (url.startsWith(prefix)) {
      const name = url.slice(prefix.length).replace(/-v$/, '')
      return versions.has(name) ? [{ ref: `refs/tags/${name}-v${versions.get(name)}` }] : []
    }
    const tag = decodeURIComponent(url.slice(`${api}releases/tags/`.length))
    const name = tag.replace(/-v[^-]*$/, '')
    const assets = [
      { name: `${name}.wasm`, size: 1, digest: 'sha256:local' },
      { name: `${name}.wasm.sha256`, size: 1, digest: 'sha256:local' },
    ]
    return { tag_name: tag, published_at: '', prerelease: false, assets }
  }
  return {
    fetchJson,
    fetchText: async (url) => read(url)?.toString('utf8') ?? null,
    fetchBytes: async (url) => read(url),
  }
}

/**
 * Every violation the workflows catalog builder of the mesher-connectors
 * checkout at `connectorsDir` finds in the packages at `root`: what would
 * leave a package out of `workflows-catalog.json` once it is released.
 */
export async function checkCatalog(root, { connectorsDir }) {
  const file = join(root, 'mesher-workflows.json')
  const builderFile = join(connectorsDir, 'scripts', 'build-workflows-catalog.mjs')
  if (!existsSync(builderFile)) {
    return [violation(file, '', 'catalog-builder', `no mesher-connectors checkout at ${connectorsDir}: set MESHER_CONNECTORS_DIR or --connectors`)]
  }
  const builder = await import(pathToFileURL(builderFile).href)
  const rules = await import(pathToFileURL(join(connectorsDir, 'scripts', 'workflow-rules.mjs')).href)
  const catalogs = {
    connectors: builder.connectorIndex(JSON.parse(readFileSync(join(connectorsDir, 'catalog.json'), 'utf8'))),
    hooks: builder.hookIndex(JSON.parse(readFileSync(join(connectorsDir, 'hooks-catalog.json'), 'utf8'))),
  }
  const index = rules.parseWorkflowIndex(readFileSync(file, 'utf8'))
  if (!index.ok) return index.violations.map((found) => violation(file, '', found.rule, rules.describeViolation(found)))
  const versions = new Map()
  for (const path of index.workflows) {
    const pkg = JSON.parse(readFileSync(join(root, path), 'utf8'))
    const manifest = JSON.parse(readFileSync(join(root, dirname(path), pkg.manifest), 'utf8'))
    versions.set(pkg.name, manifest.version)
  }
  const fetchers = localFetchers(root, versions)
  const problems = []
  for (const path of index.workflows) {
    const read = await builder.readWorkflow(REPO, path, fetchers, catalogs)
    if (read.ok) continue
    for (const found of read.violations) problems.push(violation(join(root, path), '', `catalog ${found.rule}`, rules.describeViolation(found)))
  }
  return problems
}

/** The value after `flag` in `argv`, or undefined without the flag. */
function flagValue(argv, flag) {
  const at = argv.indexOf(flag)
  return at >= 0 ? argv[at + 1] : undefined
}

/**
 * The checkout of the intakes repository: `--intakes <dir>` or `--hooks
 * <dir>`, else MESHER_INTAKES_DIR or MESHER_HOOKS_DIR, else
 * ../mesher-intakes when there is one, else ../mesher-hooks. The new name
 * wins where both are given.
 */
export function intakesCheckout(argv, env, root) {
  const given = flagValue(argv, '--intakes') ?? flagValue(argv, '--hooks') ?? env.MESHER_INTAKES_DIR ?? env.MESHER_HOOKS_DIR
  if (given !== undefined) return resolve(root, given)
  const renamed = resolve(root, '../mesher-intakes')
  return existsSync(renamed) ? renamed : resolve(root, '../mesher-hooks')
}

/**
 * The command line: the intakes checkout as `intakesCheckout` finds it;
 * `--connectors <dir>`, else MESHER_CONNECTORS_DIR, else
 * ../mesher-connectors.
 */
export async function main(argv, env, root, log = console.log) {
  const intakesDir = intakesCheckout(argv, env, root)
  const connectorsDir = resolve(root, flagValue(argv, '--connectors') ?? env.MESHER_CONNECTORS_DIR ?? '../mesher-connectors')
  const problems = checkRepository(root, { intakesDir })
  if (problems.length === 0) problems.push(...(await checkCatalog(root, { connectorsDir })))
  for (const p of problems) log(`${p.file}${p.path ? ` ${p.path}` : ''}: [${p.rule}] ${p.message}`)
  log(problems.length === 0 ? 'check-packages: every package passes.' : `check-packages: ${problems.length} problems.`)
  return problems.length === 0 ? 0 : 1
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = await main(process.argv.slice(2), process.env, resolve(dirname(fileURLToPath(import.meta.url)), '..'))
}
